//! Who speaks when: NVIDIA Nemotron 3 Diarization (streaming Sortformer), up to eight speakers per
//! file, steps of 10 ms. The network sees 27 s pieces; which voice is which it knows from a cache of
//! the most telling moments so far, which is kept here (as in `Nemotron3DiarizationSpeakerCache`).

use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};

use ort::value::Tensor;

use crate::{session, Models};

pub const MODEL_DIR: &str = "speakers";
pub const FILES: &[&str] = &["embed.onnx", "step_int8.onnx", "mel_filters.bin", "silence_embeds.bin"];
/// Speakers the model tells apart
pub const MAX: usize = 8;

const SR: usize = 16_000;
const HOP: usize = 160;
const FFT: usize = 512;
const WIN: usize = 400;
const BINS: usize = FFT / 2 + 1;
const MELS: usize = 128;
/// Spectrum frames per step of the network
const GROUP: usize = 8;
const DIM: usize = 512;
// piece, look-ahead, queue and cache in steps of 80 ms (the model's setting for whole recordings)
const CHUNK: usize = 340;
const AHEAD: usize = 40;
const FIFO: usize = 40;
const PERIOD: usize = 300;
const CACHE: usize = 264;
/// Frames per speaker in the cache, without the one of silence
const BUDGET: usize = CACHE / MAX - 1;

/// Someone speaks from `start` to `end` (s). Turns of different speakers may overlap.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Turn {
    pub start: f64,
    pub end: f64,
    /// 0 = who speaks first in the recording
    pub speaker: usize,
}

/// Turns in `start..start+dur` of a file, in source time.
pub fn diarize(models: &Models, path: &Path, start: f64, dur: f64, progress: &dyn Fn(f32), cancel: &AtomicBool) -> Result<Vec<Turn>, String> {
    let dir = models.speakers().ok_or("The model \"Speaker recognition\" is not installed (Settings → Models)")?;
    let mut net = Net::load(models, &dir)?;
    let mut child = cl_media::ffmpeg_command()
        .map_err(|e| e.to_string())?
        .args(["-v", "error", "-nostdin", "-ss", &format!("{start:.3}"), "-t", &format!("{dur:.3}")])
        .arg("-i")
        .arg(path)
        .args(["-vn", "-ac", "1", "-ar", "16000", "-f", "f32le", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut pipe = child.stdout.take().expect("piped");
    let r = net.run(
        &mut |buf| {
            let mut b = vec![0u8; SR * 4 * 10];
            let mut n = 0;
            while n < b.len() {
                match pipe.read(&mut b[n..]).map_err(|e| e.to_string())? {
                    0 => break,
                    k => n += k,
                }
            }
            buf.extend(b[..n].chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])));
            Ok(n > 0)
        },
        &|secs| progress((secs / dur.max(0.1)).min(1.0) as f32),
        cancel,
    );
    if r.is_err() {
        let _ = child.kill();
    }
    let ok = child.wait().map(|s| s.success()).unwrap_or(false);
    let active = r?;
    if active.is_empty() && !ok {
        return Err("Audio can't be read".into());
    }
    Ok(turns(&active).into_iter().map(|t| Turn { start: t.start + start, end: t.end + start, ..t }).collect())
}

/// Frames (10 ms, bit per speaker) → turns: breaths inside a sentence do not end one, and what is
/// shorter than a syllable is none.
fn turns(active: &[u8]) -> Vec<Turn> {
    const JOIN: usize = 30;
    const MIN: usize = 15;
    let mut out = Vec::new();
    for s in 0..MAX {
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for (i, _) in active.iter().enumerate().filter(|(_, a)| *a >> s & 1 == 1) {
            match runs.last_mut().filter(|r| i - r.1 <= JOIN) {
                Some(r) => r.1 = i + 1,
                None => runs.push((i, i + 1)),
            }
        }
        out.extend(runs.into_iter().filter(|r| r.1 - r.0 >= MIN).map(|r| Turn { start: r.0 as f64 / 100.0, end: r.1 as f64 / 100.0, speaker: s }));
    }
    out.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.speaker.cmp(&b.speaker)));
    out
}

struct Net {
    embed: ort::session::Session,
    step: ort::session::Session,
    mel: Mel,
    silence: Vec<f32>,
}

impl Net {
    fn load(models: &Models, dir: &Path) -> Result<Self, String> {
        let floats = |f: &str, n: usize| -> Result<Vec<f32>, String> {
            let b = std::fs::read(dir.join(f)).map_err(|e| format!("{f}: {e}"))?;
            if b.len() != n * 4 {
                return Err(format!("{f}: unexpected size"));
            }
            Ok(b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
        };
        Ok(Self {
            embed: session(models, &dir.join("embed.onnx"))?,
            step: session(models, &dir.join("step_int8.onnx"))?,
            mel: Mel::new(floats("mel_filters.bin", MELS * BINS)?),
            silence: floats("silence_embeds.bin", DIM)?,
        })
    }

    /// `more` appends sound (16 kHz) and says whether there was any; result: a bit per speaker and 10 ms.
    fn run(&mut self, more: &mut dyn FnMut(&mut Vec<f32>) -> Result<bool, String>, progress: &dyn Fn(f64), cancel: &AtomicBool) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        let mut cache = SpeakerCache::default();
        let mut embeds: Vec<f32> = Vec::new();
        let mut frames = 0;
        let mut open = true;
        while open || !embeds.is_empty() {
            if cancel.load(Ordering::Relaxed) {
                return Err("Canceled".into());
            }
            while open && embeds.len() < (CHUNK + AHEAD) * DIM {
                let mut x = Vec::new();
                open = more(&mut x)?;
                let spec = self.mel.push(&x, !open);
                if !spec.is_empty() {
                    frames += spec.len() / MELS;
                    embeds.extend(self.embed(spec)?);
                }
            }
            let have = embeds.len() / DIM;
            if have == 0 {
                break;
            }
            let chunk = have.min(CHUNK);
            let input = cache.input(&embeds[..have.min(chunk + AHEAD) * DIM]);
            let steps = input.len() / DIM;
            let probs = self.step(input)?;
            let first = cache.len() * GROUP;
            out.extend(probs[first * MAX..(first + chunk * GROUP) * MAX].chunks_exact(MAX).map(|r| r.iter().enumerate().fold(0u8, |a, (i, p)| a | ((*p > 0.5) as u8) << i)));
            // back to the steps of the network
            let pooled: Vec<[f32; MAX]> = (0..steps).map(|t| std::array::from_fn(|s| (0..GROUP).map(|g| probs[(t * GROUP + g) * MAX + s]).sum::<f32>() / GROUP as f32)).collect();
            cache.update(&embeds[..chunk * DIM], &pooled, &self.silence);
            embeds.drain(..chunk * DIM);
            progress(out.len() as f64 / 100.0);
        }
        out.truncate(frames.min(self.mel.total()));
        Ok(out)
    }

    fn embed(&mut self, spec: Vec<f32>) -> Result<Vec<f32>, String> {
        let e = |e: ort::Error| e.to_string();
        let x = Tensor::from_array(([1usize, spec.len() / MELS, MELS], spec)).map_err(e)?;
        let out = self.embed.run(ort::inputs!["features" => x]).map_err(e)?;
        Ok(out["embeds"].try_extract_tensor::<f32>().map_err(e)?.1.to_vec())
    }

    /// Probability per frame and speaker
    fn step(&mut self, embeds: Vec<f32>) -> Result<Vec<f32>, String> {
        let e = |e: ort::Error| e.to_string();
        let x = Tensor::from_array(([1usize, embeds.len() / DIM, DIM], embeds)).map_err(e)?;
        let out = self.step.run(ort::inputs!["embeds" => x]).map_err(e)?;
        Ok(out["logits"].try_extract_tensor::<f32>().map_err(e)?.1.iter().map(|v| 1.0 / (1.0 + (-v).exp())).collect())
    }
}

/// Moments the network looks at besides the current piece: `kept` the most telling of each speaker,
/// `fifo` the latest ones.
#[derive(Default)]
struct SpeakerCache {
    kept: Vec<f32>,
    probs: Vec<[f32; MAX]>,
    fifo: Vec<f32>,
    /// Sorted by speaker instead of time: only the stored probabilities fit then
    compressed: bool,
}

impl SpeakerCache {
    fn len(&self) -> usize {
        (self.kept.len() + self.fifo.len()) / DIM
    }

    fn input(&self, chunk: &[f32]) -> Vec<f32> {
        [&self.kept[..], &self.fifo, chunk].concat()
    }

    /// `probs`: of the whole last input
    fn update(&mut self, chunk: &[f32], probs: &[[f32; MAX]], silence: &[f32]) {
        let (kept, all) = (self.kept.len() / DIM, self.len());
        self.fifo.extend(chunk);
        let queued = self.fifo.len() / DIM;
        if queued <= FIFO {
            return;
        }
        let pop = PERIOD.max(queued - FIFO).min(queued);
        if !self.compressed {
            self.probs = probs[..kept].to_vec();
        }
        debug_assert_eq!(kept + queued, all + chunk.len() / DIM);
        self.probs.extend(&probs[kept..kept + pop]);
        self.kept.extend(self.fifo.drain(..pop * DIM));
        if self.kept.len() / DIM > CACHE {
            let pick = select(&self.probs);
            let n = self.probs.len();
            self.kept = pick.iter().flat_map(|i| if *i < n { &self.kept[i * DIM..(i + 1) * DIM] } else { silence }).copied().collect();
            self.probs = pick.iter().map(|i| self.probs.get(*i).copied().unwrap_or_default()).collect();
            self.compressed = true;
        }
    }
}

/// The `CACHE` most important frames, by speaker and then by time; `probs.len()` stands for silence.
fn select(probs: &[[f32; MAX]]) -> Vec<usize> {
    const LOW: f32 = 0.25;
    let n = probs.len();
    let ln2 = std::f32::consts::LN_2;
    let mut flat: Vec<(f32, usize)> = Vec::with_capacity((n + 1) * MAX);
    for s in 0..MAX {
        let mut score: Vec<f32> = probs
            .iter()
            .map(|p| {
                let not = |x: f32| (1.0 - x).max(LOW).ln();
                // speaks, and preferably alone
                if p[s] > 0.5 { p[s].max(LOW).ln() - not(p[s]) + p.iter().map(|x| not(*x)).sum::<f32>() + ln2 } else { f32::NEG_INFINITY }
            })
            .collect();
        if score.iter().filter(|v| **v > 0.0).count() >= BUDGET / 2 {
            score.iter_mut().filter(|v| **v <= 0.0).for_each(|v| *v = f32::NEG_INFINITY);
        }
        // the new ones first
        score.iter_mut().skip(CACHE).for_each(|v| *v += 0.05);
        // everyone keeps a share, and nobody takes it all
        for (count, boost) in [(BUDGET * 3 / 4, 2.0 * ln2), (BUDGET * 3 / 2, ln2)] {
            let mut order: Vec<usize> = (0..n).collect();
            order.sort_by(|a, b| score[*b].total_cmp(&score[*a]));
            order.iter().take(count).for_each(|i| score[*i] += boost);
        }
        score.push(f32::INFINITY);
        flat.extend(score.into_iter().enumerate().map(|(i, v)| (v, s * (n + 1) + i)));
    }
    let end = (n + 1) * MAX;
    flat.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut top: Vec<usize> = flat.iter().take(CACHE).map(|(v, i)| if *v == f32::NEG_INFINITY { end } else { *i }).collect();
    top.sort_unstable();
    top.into_iter().map(|i| if i == end { n } else { i % (n + 1) }).collect()
}

/// Log-mel spectrum of a stream, in groups of eight frames
struct Mel {
    filters: Vec<f32>,
    window: Vec<f32>,
    fft: Fft,
    /// Sound still needed; starts with half a window of zeros
    buf: Vec<f32>,
    last: f32,
    samples: usize,
    done: usize,
}

impl Mel {
    fn new(filters: Vec<f32>) -> Self {
        let window = (0..WIN).map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (WIN - 1) as f64).cos()) as f32).collect();
        Self { filters, window, fft: Fft::new(), buf: vec![0.0; FFT / 2], last: 0.0, samples: 0, done: 0 }
    }

    /// Frames of the whole stream so far
    fn total(&self) -> usize {
        self.samples / HOP
    }

    /// Finished frames; at the end filled up with zeros to a whole group
    fn push(&mut self, x: &[f32], end: bool) -> Vec<f32> {
        for v in x {
            // the very first sample stays as it is
            self.buf.push(if self.samples == 0 { *v } else { v - 0.97 * self.last });
            self.last = *v;
            self.samples += 1;
        }
        let mut n = if self.buf.len() >= FFT { (self.buf.len() - FFT) / HOP + 1 } else { 0 };
        if end {
            n = self.total() - self.done;
            self.buf.resize(self.buf.len().max(n * HOP + FFT), 0.0);
        } else {
            n -= n % GROUP;
        }
        let mut out = vec![0.0; n.div_ceil(GROUP) * GROUP * MELS];
        let mut power = [0f32; BINS];
        for i in 0..n {
            self.fft.power(&self.buf[i * HOP + (FFT - WIN) / 2..][..WIN], &self.window, &mut power);
            for (m, o) in out[i * MELS..(i + 1) * MELS].iter_mut().enumerate() {
                let v: f32 = self.filters[m * BINS..(m + 1) * BINS].iter().zip(&power).map(|(a, b)| a * b).sum();
                *o = (v + 2f32.powi(-24)).ln();
            }
        }
        self.buf.drain(..n * HOP);
        self.done += n;
        out
    }
}

/// Power spectrum of 512 values (radix 2)
struct Fft {
    twiddle: Vec<(f32, f32)>,
}

impl Fft {
    fn new() -> Self {
        Self { twiddle: (0..FFT / 2).map(|k| (-2.0 * std::f64::consts::PI * k as f64 / FFT as f64).sin_cos()).map(|(s, c)| (c as f32, s as f32)).collect() }
    }

    /// `x` × `window`, centered in the 512 (where it lies does not change the power)
    fn power(&self, x: &[f32], window: &[f32], out: &mut [f32; BINS]) {
        let mut a = [(0f32, 0f32); FFT];
        for (i, (v, w)) in x.iter().zip(window).enumerate() {
            a[i.reverse_bits() >> (usize::BITS - FFT.trailing_zeros())].0 = v * w;
        }
        let mut len = 2;
        while len <= FFT {
            let step = FFT / len;
            for block in a.chunks_exact_mut(len) {
                let (l, r) = block.split_at_mut(len / 2);
                for (k, (p, q)) in l.iter_mut().zip(r).enumerate() {
                    let (c, s) = self.twiddle[k * step];
                    let t = (q.0 * c - q.1 * s, q.0 * s + q.1 * c);
                    *q = (p.0 - t.0, p.1 - t.1);
                    *p = (p.0 + t.0, p.1 + t.1);
                }
            }
            len *= 2;
        }
        for (o, v) in out.iter_mut().zip(&a) {
            *o = v.0 * v.0 + v.1 * v.1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_become_turns() {
        // speaker 0: 0–1 s with a breath of 0.2 s; speaker 1: 0.8–2 s, and a click of 50 ms
        let mut a = vec![0u8; 400];
        a[0..40].fill(1);
        a[60..100].fill(1);
        a[80..200].iter_mut().for_each(|x| *x |= 2);
        a[300..305].fill(2);
        assert_eq!(turns(&a), [Turn { start: 0.0, end: 1.0, speaker: 0 }, Turn { start: 0.8, end: 2.0, speaker: 1 }]);
        assert!(turns(&[]).is_empty());
    }

    #[test]
    fn fft_finds_the_tone() {
        let x: Vec<f32> = (0..WIN).map(|i| (2.0 * std::f32::consts::PI * 32.0 * i as f32 / FFT as f32).sin()).collect();
        let mut p = [0f32; BINS];
        Fft::new().power(&x, &[1.0; WIN], &mut p);
        let top = p.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
        assert_eq!(top.0, 32);
        assert!((top.1 - (WIN as f32 / 2.0).powi(2)).abs() < 200.0, "{}", top.1);
    }

    #[test]
    fn the_cache_keeps_every_speaker() {
        // 600 frames of speaker 0, 30 of speaker 1
        let mut p = vec![[0f32; MAX]; 630];
        p[..600].iter_mut().for_each(|p| p[0] = 0.95);
        p[600..].iter_mut().for_each(|p| p[1] = 0.9);
        let s = select(&p);
        assert_eq!(s.len(), CACHE);
        assert_eq!(s.iter().filter(|i| (600..630).contains(*i)).count(), 30);
        // at least one of silence per speaker
        assert!(s.iter().filter(|i| **i == 630).count() >= MAX);
    }

    /// Turns of recordings: ELAPSE_MODELS (model folder), ELAPSE_WAV_DIR; writes them as JSON lines
    #[test]
    #[ignore = "needs models and recordings"]
    fn turns_of_recordings() {
        let m = Models::new(std::env::var("ELAPSE_MODELS").unwrap());
        for f in std::fs::read_dir(std::env::var("ELAPSE_WAV_DIR").unwrap()).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "wav")) {
            let t = std::time::Instant::now();
            let v = diarize(&m, &f, 0.0, 36000.0, &|_| {}, &AtomicBool::new(false)).unwrap();
            println!("@{}", serde_json::json!([f.file_name().unwrap().to_string_lossy(), t.elapsed().as_secs_f64(), v.iter().map(|t| (t.start, t.end, t.speaker)).collect::<Vec<_>>()]));
        }
    }

    /// The same frames whether the sound comes at once or in pieces
    #[test]
    fn the_spectrum_does_not_depend_on_the_pieces() {
        let x: Vec<f32> = (0..20_000).map(|i| ((i * i) as f32 * 1e-4).sin() * 0.3).collect();
        let filters: Vec<f32> = (0..MELS * BINS).map(|i| ((i / BINS) == (i % BINS) / 2) as u8 as f32).collect();
        let mut m = Mel::new(filters.clone());
        let whole = m.push(&x, true);
        let mut m = Mel::new(filters);
        let mut parts = Vec::new();
        for c in x.chunks(3333) {
            parts.extend(m.push(c, false));
        }
        parts.extend(m.push(&[], true));
        assert_eq!(whole.len(), 128 * MELS); // 125 frames, filled up
        assert_eq!(whole, parts);
        assert_eq!(m.total(), 125);
    }
}
