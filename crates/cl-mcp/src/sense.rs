//! Seeing and hearing the timeline: everything is worked out from the source files and handed out in
//! TIMELINE time, so a client can cut at the numbers it reads. Results are cached per file (source
//! time), so a cut costs no second analysis.

use crate::jobs::Job;
use cl_analyze::asr::Word;
use cl_analyze::audio::ENV_RATE;
use cl_core::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::result::Result;
use std::sync::{Arc, Mutex};

/// Length of a cached loudness piece (s)
const CHUNK: f64 = 60.0;
/// Pieces kept (≈24 KB each)
const MAX_CHUNKS: usize = 2000;
/// Speech is recognized in blocks of this length (s): bounded memory, cancel and progress in between
const ASR_BLOCK: f64 = 300.0;

/// A file in the state it was read in
pub type FileKey = (PathBuf, u64);

pub fn key(p: &Path) -> FileKey {
    let m = std::fs::metadata(p).ok();
    let t = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    (p.to_path_buf(), t.map_or(0, |t| t.as_millis() as u64) ^ m.map_or(0, |m| m.len()).rotate_left(32))
}

/// Recognized speech of a file, source time
#[derive(Default, Clone)]
struct Heard {
    ranges: Vec<(f64, f64)>,
    words: Vec<Word>,
    /// Whisper gives whole lines only
    lines_only: bool,
    /// Placed by the second model, not in steps of 80 ms
    exact: bool,
}

/// Who speaks in a file, source time
#[derive(Clone)]
struct Voices {
    range: (f64, f64),
    turns: Vec<cl_analyze::speakers::Turn>,
    /// Number of its first speaker in the project (each file has its own)
    first: usize,
    count: usize,
}

#[derive(Default)]
pub struct Cache {
    env: Mutex<HashMap<(FileKey, u32), Arc<Vec<f32>>>>,
    heard: Mutex<HashMap<FileKey, Heard>>,
    power: Mutex<HashMap<(FileKey, u32), Arc<Vec<f32>>>>,
    voices: Mutex<Vec<(FileKey, Voices)>>,
}

/// Part of a clip inside the asked range, with its source range (s)
pub struct Section {
    pub clip: Clip,
    pub media: MediaRef,
    pub gain: f32,
    pub from: Time,
    pub to: Time,
    pub src: (f64, f64),
}

/// Source time → timeline time in clip `c` (also reversed and with a speed curve)
pub fn to_timeline(c: &Clip, src: f64) -> Time {
    let want = Time::from_secs_f64(src);
    let (mut lo, mut hi) = (c.start.0, c.end().0);
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if (c.source_time(Time(mid)) <= want) != c.fx.reverse {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    // the closer of the two: 1.0 s stays 1.0 s and does not become 0.999999
    let d = |t: i64| (c.source_time(Time(t)) - want).0.abs();
    Time(if d(hi) < d(lo) { hi } else { lo })
}

fn media_clip<'a>(p: &'a Project, c: &Clip) -> Option<(&'a MediaRef, MediaKind)> {
    match &c.content {
        ClipContent::Media { media, kind } => p.media(*media).map(|m| (m, *kind)),
        _ => None,
    }
}

pub fn audible(p: &Project, t: &Track, c: &Clip) -> bool {
    !c.disabled && !t.muted && c.volume_db > -60.0 && media_clip(p, c).is_some_and(|(m, k)| k != MediaKind::Image && (m.has_audio || k == MediaKind::Audio))
}

/// Track whose sound the speech tools use without a `track_id`: the main track, else the first with sound
pub fn speech_track(p: &Project) -> Option<TrackId> {
    let has = |t: &&Track| t.clips.iter().any(|c| audible(p, t, c));
    p.timeline.tracks.iter().find(|t| t.main && has(t)).or_else(|| p.timeline.tracks.iter().find(has)).map(|t| t.id)
}

/// Audible parts in `from..to`, of one track or all
pub fn sections(p: &Project, track: Option<TrackId>, from: Time, to: Time) -> Vec<Section> {
    parts(p, track, from, to, &|t, c| audible(p, t, c))
}

/// Visible video parts of a track
pub fn pictures(p: &Project, track: Option<TrackId>, from: Time, to: Time) -> Vec<Section> {
    parts(p, track, from, to, &|t, c| !c.disabled && !t.hidden && media_clip(p, c).is_some_and(|(_, k)| k != MediaKind::Audio))
}

fn parts(p: &Project, track: Option<TrackId>, from: Time, to: Time, keep: &dyn Fn(&Track, &Clip) -> bool) -> Vec<Section> {
    let mut out = Vec::new();
    for t in p.timeline.tracks.iter().filter(|t| track.is_none_or(|x| x == t.id)) {
        for c in t.clips.iter().filter(|c| c.start < to && c.end() > from && keep(t, c)) {
            let Some((m, _)) = media_clip(p, c) else { continue };
            let (a, b) = (c.start.max(from), c.end().min(to));
            let (x, y) = (c.source_time(a).as_secs_f64(), c.source_time(b).as_secs_f64());
            out.push(Section {
                clip: c.clone(),
                media: m.clone(),
                gain: 10f32.powf((c.volume_db + t.volume_db) / 20.0),
                from: a,
                to: b,
                src: (x.min(y).max(0.0), x.max(y)),
            });
        }
    }
    out.sort_by_key(|s| s.from);
    out
}

impl Cache {
    fn chunk(&self, k: &FileKey, i: u32, len: f64) -> Result<Arc<Vec<f32>>, String> {
        let id = (k.clone(), i);
        if let Some(v) = self.env.lock().unwrap().get(&id) {
            return Ok(v.clone());
        }
        let start = i as f64 * CHUNK;
        let v = if len > 0.0 && start >= len { Vec::new() } else { cl_analyze::audio::envelope(&k.0, start, Some(CHUNK))? };
        let v = Arc::new(v);
        let mut g = self.env.lock().unwrap();
        if g.len() >= MAX_CHUNKS {
            g.clear();
        }
        g.insert(id, v.clone());
        Ok(v)
    }

    /// Loudness (linear, 100 values/s) of `from..to` on the timeline: the loudest of the audible clips,
    /// with their volume; 0 in gaps.
    pub fn envelope(&self, parts: &[Section], from: Time, to: Time, job: Option<&Job>) -> Result<Vec<f32>, String> {
        let step = 1_000_000 / ENV_RATE as i64;
        let mut out = vec![0f32; ((to - from).0.max(0) / step) as usize + 1];
        for (n, s) in parts.iter().enumerate() {
            let k = key(&s.media.path);
            let mut cur: Option<(u32, Arc<Vec<f32>>)> = None;
            let first = ((s.from - from).0 + step - 1) / step;
            let last = (((s.to - from).0 - 1) / step).min(out.len() as i64 - 1);
            for i in first..=last {
                let t = Time(from.0 + i * step);
                let src = s.clip.source_time(t).as_secs_f64().max(0.0);
                let c = (src / CHUNK) as u32;
                if cur.as_ref().is_none_or(|x| x.0 != c) {
                    if let Some(j) = job {
                        if j.cancelled() {
                            return Err("Canceled".into());
                        }
                        j.progress((n as f32 + (i - first) as f32 / (last - first).max(1) as f32) / parts.len() as f32);
                    }
                    cur = Some((c, self.chunk(&k, c, s.media.duration.as_secs_f64())?));
                }
                let v = cur.as_ref().and_then(|x| x.1.get(((src - c as f64 * CHUNK) * ENV_RATE as f64) as usize)).copied().unwrap_or(0.0) * s.gain;
                let o = &mut out[i as usize];
                *o = o.max(v);
            }
        }
        Ok(out)
    }

    /// Loudness curve of a file itself, `a..b` in source time (whole pieces of it are kept)
    pub fn source_envelope(&self, path: &Path, a: f64, b: f64, job: &Job, progress: impl Fn(f32) -> f32) -> Result<Vec<f32>, String> {
        let (k, rate) = (key(path), ENV_RATE as f64);
        let mut out = Vec::new();
        let (first, last) = ((a / CHUNK) as u32, (b / CHUNK) as u32);
        for i in first..=last {
            if job.cancelled() {
                return Err("Canceled".into());
            }
            job.progress(progress((i - first) as f32 / (last - first + 1) as f32));
            let v = self.chunk(&k, i, 0.0)?;
            let at = i as f64 * CHUNK;
            let (x, y) = ((((a - at) * rate).max(0.0)) as usize, (((b - at) * rate).max(0.0)) as usize);
            // a piece that ends early would shift everything behind it
            out.extend((x..y.min((CHUNK * rate) as usize)).map(|n| v.get(n).copied().unwrap_or(0.0)));
        }
        Ok(out)
    }

    /// Loudness-weighted power around `src` (s) in a file
    pub fn power(&self, path: &Path, src: f64) -> Result<f32, String> {
        let src = src.max(0.0);
        let i = (src / CHUNK) as u32;
        let id = (key(path), i);
        let at = ((src - i as f64 * CHUNK) / cl_analyze::audio::BLOCK) as usize;
        if let Some(v) = self.power.lock().unwrap().get(&id) {
            return Ok(v.get(at).copied().unwrap_or(0.0));
        }
        let x = cl_analyze::decode_audio(path, 16_000, i as f64 * CHUNK, Some(CHUNK))?;
        let v = Arc::new(cl_analyze::audio::power(&x, 16_000));
        let mut g = self.power.lock().unwrap();
        if g.len() >= MAX_CHUNKS {
            g.clear();
        }
        g.insert(id, v.clone());
        Ok(v.get(at).copied().unwrap_or(0.0))
    }

    /// Find out who speaks in the files of `parts`. Always over all that the project uses of a file:
    /// only then S1 is the same person everywhere in it.
    pub fn recognize(&self, models: &cl_analyze::Models, all: &[Section], job: &Job) -> Result<(), String> {
        let mut todo: Vec<(FileKey, f64, f64, f64)> = Vec::new();
        for s in all {
            let k = key(&s.media.path);
            match todo.iter_mut().find(|t| t.0 == k) {
                Some(t) => (t.1, t.2) = (t.1.min(s.src.0), t.2.max(s.src.1)),
                None => todo.push((k, s.src.0, s.src.1, s.media.duration.as_secs_f64())),
            }
        }
        todo.retain(|t| !self.voices.lock().unwrap().iter().any(|(k, v)| *k == t.0 && v.range.0 <= t.1 + 0.02 && v.range.1 >= t.2 - 0.02));
        let total: f64 = todo.iter().map(|t| t.2 - t.1).sum::<f64>().max(0.1);
        let mut done = 0.0;
        for (k, a, b, len) in todo {
            let a = (a - 5.0).max(0.0);
            let b = if len > 0.0 { (b + 5.0).min(len.max(b)) } else { b + 5.0 };
            let turns = cl_analyze::speakers::diarize(models, &k.0, a, b - a, &|f| job.progress(((done + f as f64 * (b - a)) / total) as f32), &job.cancel)?;
            let count = turns.iter().map(|t| t.speaker + 1).max().unwrap_or(0);
            let mut g = self.voices.lock().unwrap();
            let next = g.iter().map(|(_, v)| v.first + v.count).max().unwrap_or(0);
            // the numbers of a file stay as long as they fit
            let first = g.iter().find(|(x, v)| *x == k && count <= v.count).map_or(next, |x| x.1.first);
            let count = g.iter().find(|(x, _)| *x == k).map_or(count, |x| if x.1.first == first { x.1.count } else { count });
            g.retain(|(x, _)| *x != k);
            g.push((k, Voices { range: (a, b), turns, first, count }));
            done += b - a;
        }
        Ok(())
    }

    /// Who speaks in these parts, as far as it is known, in timeline time
    pub fn speech(&self, parts: &[Section]) -> Vec<crate::sound::Speech> {
        let g = self.voices.lock().unwrap();
        let mut out: Vec<crate::sound::Speech> = Vec::new();
        for s in parts {
            let k = key(&s.media.path);
            let Some((_, v)) = g.iter().find(|x| x.0 == k) else { continue };
            for t in v.turns.iter().filter(|t| t.end > s.src.0 && t.start < s.src.1) {
                let (x, y) = (to_timeline(&s.clip, t.start.max(s.src.0)), to_timeline(&s.clip, t.end.min(s.src.1)));
                let (from, to) = (x.min(y).max(s.from), x.max(y).min(s.to));
                // a rest of a sound next to a cut is no turn
                if (to - from).0 >= 100_000 {
                    out.push(crate::sound::Speech { from, to, who: v.first + t.speaker });
                }
            }
        }
        out.sort_by_key(|t| (t.from, t.who));
        // a turn goes on across a cut
        let mut merged: Vec<crate::sound::Speech> = Vec::new();
        for t in out {
            match merged.iter_mut().rev().take(8).find(|m| m.who == t.who && (t.from - m.to).0 <= 300_000) {
                Some(m) => m.to = m.to.max(t.to),
                None => merged.push(t),
            }
        }
        merged
    }

    fn covered(&self, k: &FileKey, (a, b): (f64, f64)) -> bool {
        self.heard.lock().unwrap().get(k).is_some_and(|h| h.ranges.iter().any(|r| r.0 <= a + 0.02 && r.1 >= b - 0.02))
    }

    /// Is the speech of these parts known with word times?
    pub fn words_known(&self, parts: &[Section]) -> bool {
        !parts.is_empty()
            && parts.iter().all(|s| {
                let k = key(&s.media.path);
                self.covered(&k, s.src) && !self.heard.lock().unwrap()[&k].lines_only
            })
    }

    /// Recognize what is still missing. Models come from the app's folder.
    pub fn listen(&self, models: &cl_analyze::Models, parts: &[Section], job: &Job) -> Result<(), String> {
        let mut todo: Vec<(FileKey, f64, f64, f64)> = Vec::new();
        for s in parts {
            let k = key(&s.media.path);
            if self.covered(&k, s.src) {
                continue;
            }
            // pieces of one take lie close together after cuts: one run over all of them
            match todo.iter_mut().find(|t| t.0 == k && s.src.0 <= t.2 + 5.0 && s.src.1 >= t.1 - 5.0) {
                Some(t) => (t.1, t.2) = (t.1.min(s.src.0), t.2.max(s.src.1)),
                None => todo.push((k, s.src.0, s.src.1, s.media.duration.as_secs_f64())),
            }
        }
        let total: f64 = todo.iter().map(|t| t.2 - t.1).sum::<f64>().max(0.1);
        let mut done = 0.0;
        for (k, a, b, len) in todo {
            let mut at = a;
            while at < b {
                let end = if b - at < ASR_BLOCK * 1.3 { b } else { at + ASR_BLOCK };
                // a second around it, so that a word at the edge is heard whole
                let (x, y) = ((at - 1.0).max(0.0), if len > 0.0 { (end + 1.0).min(len) } else { end + 1.0 });
                let prog = |f: f32| job.progress(((done + f as f64 * (end - at)) / total) as f32);
                let exact = (models.parakeet().is_some() && models.ort_dll().is_some()).then(|| cl_analyze::asr::parakeet(models, &k.0, x, y - x, &prog, &job.cancel));
                let (words, lines_only) = if let Some(Ok(words)) = exact {
                    (words, false)
                } else {
                    // Whisper gives lines only, but that is better than nothing when Parakeet fails
                    if let Some(Err(e)) = exact {
                        if job.cancelled() || models.whisper().is_none() {
                            return Err(e);
                        }
                        eprintln!("Parakeet failed, using Whisper: {e}");
                    }
                    let opt = cl_analyze::asr::Options { force: Some(cl_analyze::asr::Engine::Whisper), ..Default::default() };
                    let (_, segs) = cl_analyze::asr::transcribe(models, &k.0, x, y - x, &opt, &prog, &job.cancel)?;
                    (segs.into_iter().map(|s| Word { start: s.start, end: s.end, text: s.text }).collect(), true)
                };
                if job.cancelled() {
                    return Err("Canceled".into());
                }
                let inside = |w: &Word| ((w.start + w.end) / 2.0) >= at && ((w.start + w.end) / 2.0) < end;
                let mut g = self.heard.lock().unwrap();
                let h = g.entry(k.clone()).or_default();
                h.lines_only = lines_only;
                h.exact = !lines_only && models.word_timing().is_some() && cl_analyze::align::language(&words).is_some();
                h.words.retain(|w| !inside(w));
                h.words.extend(words.into_iter().map(|w| Word { start: w.start + x, end: w.end + x, text: w.text }).filter(|w| inside(w)));
                h.words.sort_by(|a, b| a.start.total_cmp(&b.start));
                h.ranges.push((at, end));
                h.ranges.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut merged: Vec<(f64, f64)> = Vec::new();
                for r in h.ranges.drain(..) {
                    match merged.last_mut().filter(|m| r.0 <= m.1 + 0.001) {
                        Some(m) => m.1 = m.1.max(r.1),
                        None => merged.push(r),
                    }
                }
                h.ranges = merged;
                drop(g);
                done += end - at;
                at = end;
            }
        }
        Ok(())
    }

    /// Known words of these parts in timeline time, in order
    pub fn words(&self, parts: &[Section]) -> Vec<Spoken> {
        let g = self.heard.lock().unwrap();
        let mut out = Vec::new();
        for s in parts {
            let Some(h) = g.get(&key(&s.media.path)) else { continue };
            for w in h.words.iter().filter(|w| w.end > s.src.0 && w.start < s.src.1) {
                let mid = (w.start + w.end) / 2.0;
                let (x, y) = (to_timeline(&s.clip, w.start), to_timeline(&s.clip, w.end));
                // how much of the word this part plays
                let heard = (w.end.min(s.src.1) - w.start.max(s.src.0)) / (w.end - w.start).max(0.01);
                if mid < s.src.0 || mid >= s.src.1 {
                    continue; // less than half of it: not a word anyone understands
                }
                out.push(Spoken { from: x.min(y).max(s.from), to: x.max(y).min(s.to), text: w.text.trim().to_string(), cut: heard < 0.75 });
            }
        }
        out.sort_by_key(|w| w.from);
        out
    }

    /// Known word that plays at `src` in the file of `c` (not merely touching its edge: without the
    /// model for exact times they are 80 ms steps)
    pub fn word_at(&self, p: &Project, c: &Clip, src: f64) -> Option<String> {
        let (m, _) = media_clip(p, c)?;
        let g = self.heard.lock().unwrap();
        let h = g.get(&key(&m.path)).filter(|h| !h.lines_only)?;
        let edge = if h.exact { 0.03 } else { 0.06 };
        h.words.iter().find(|w| w.start + edge < src && src < w.end - edge).map(|w| w.text.trim().to_string())
    }

    /// Words known from elsewhere (source time) for a file
    #[cfg(test)]
    pub fn learn_voices(&self, path: &Path, range: (f64, f64), turns: &[(f64, f64, usize)]) {
        let turns: Vec<_> = turns.iter().map(|t| cl_analyze::speakers::Turn { start: t.0, end: t.1, speaker: t.2 }).collect();
        let count = turns.iter().map(|t| t.speaker + 1).max().unwrap_or(0);
        self.voices.lock().unwrap().push((key(path), Voices { range, turns, first: 0, count }));
    }

    #[cfg(test)]
    pub fn learn(&self, path: &Path, range: (f64, f64), words: Vec<Word>) {
        self.heard.lock().unwrap().insert(key(path), Heard { ranges: vec![range], words, lines_only: false, exact: false });
    }
}

/// A word on the timeline
#[derive(Debug, Clone, PartialEq)]
pub struct Spoken {
    pub from: Time,
    pub to: Time,
    pub text: String,
    /// The clip ends or starts inside the word
    pub cut: bool,
}

/// Words → readable lines with their speaker: a new one after a pause, the end of a sentence,
/// 100 characters, or when someone else speaks
pub fn lines(words: &[Spoken], speech: &[crate::sound::Speech]) -> Vec<(Option<usize>, Vec<Spoken>)> {
    let mut out: Vec<(Option<usize>, Vec<Spoken>)> = Vec::new();
    let mut len = 0;
    for w in words {
        let who = crate::sound::speaker_of(speech, w.from, w.to).or(out.last().and_then(|l| l.0));
        let new = out.last().is_some_and(|l| l.0 != who) || match out.last().and_then(|l| l.1.last()) {
            None => true,
            Some(p) => (w.from - p.to).0 > 600_000 || len + w.text.len() > 100 || (p.text.ends_with(['.', '!', '?', '…']) && len > 20),
        };
        if new {
            out.push((who, Vec::new()));
            len = 0;
        }
        len += w.text.len() + 1;
        out.last_mut().expect("pushed").1.push(w.clone());
    }
    out
}

/// Quiet ranges (timeline) in a loudness curve that starts at `from`
pub fn pauses(env: &[f32], from: Time, thresh_db: f32, min: f64) -> Vec<(Time, Time)> {
    cl_analyze::audio::silences(env, thresh_db, min).into_iter().map(|(a, b)| (from + Time::from_secs_f64(a), from + Time::from_secs_f64(b))).collect()
}

/// Loud stretches of at least a second without a word; short breaks do not divide them
pub fn unheard(env: &[f32], from: Time, words: &[Spoken]) -> Vec<(Time, Time)> {
    let end = from + Time::from_secs_f64(env.len() as f64 / cl_analyze::audio::ENV_RATE as f64);
    let mut out: Vec<(Time, Time)> = Vec::new();
    let mut at = from;
    for q in pauses(env, from, crate::edit::QUIET_DB, 0.4).into_iter().chain([(end, end)]) {
        // what the words leave of this loud stretch
        let mut a = at;
        for w in words.iter().filter(|w| w.to > at && w.from < q.0) {
            out.push((a, w.from));
            a = a.max(w.to);
        }
        out.push((a, q.0));
        at = q.1;
    }
    out.retain(|r| (r.1 - r.0).0 >= 1_000_000);
    out
}

/// Scene changes (timeline time) inside the footage of video parts, block by block with progress,
/// and the files that could not be read
pub fn scenes(parts: &[Section], sensitivity: f32, job: &Job) -> Result<(Vec<Time>, Vec<String>), String> {
    // short clips out of one file lie close together: one run over all of them, not one each
    let mut todo: Vec<(&Path, f64, f64)> = parts.iter().filter(|s| s.media.kind == MediaKind::Video).map(|s| (s.media.path.as_path(), s.src.0, s.src.1)).collect();
    todo.sort_by(|a, b| a.0.cmp(b.0).then(a.1.total_cmp(&b.1)));
    todo.dedup_by(|b, a| {
        let near = a.0 == b.0 && b.1 <= a.2 + 5.0;
        if near {
            a.2 = a.2.max(b.2);
        }
        near
    });
    let total: f64 = todo.iter().map(|t| t.2 - t.1).sum::<f64>().max(0.1);
    let (mut done, mut out, mut unread) = (0.0, Vec::new(), Vec::new());
    for (path, first, last) in todo {
        let mut at = first;
        while at < last {
            if job.cancelled() {
                return Err("Canceled".into());
            }
            let end = (at + 120.0).min(last);
            // the detector skips a bit at its edges: overlap the blocks, and look a little beyond
            // the clip, where a leftover of the shot before or after makes a flash
            let (x, y) = ((at - 0.5).max(0.0), end + 0.5);
            let found = match cl_analyze::scenes::detect(path, x, y - x, sensitivity) {
                Ok(f) => f,
                Err(_) => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    if !unread.contains(&name) {
                        unread.push(name);
                    }
                    break;
                }
            };
            for t in found.into_iter().map(|t| x + t).filter(|t| (at..end).contains(t)) {
                // the first frame of a clip is its start, not a change inside it
                let plays = parts.iter().filter(|s| s.media.path == path && t > s.src.0 + 0.005 && t < s.src.1 - 0.005);
                out.extend(plays.map(|s| to_timeline(&s.clip, t)));
            }
            done += end - at;
            job.progress((done / total) as f32);
            at = end;
        }
    }
    out.sort();
    out.dedup();
    Ok((out, unread))
}
