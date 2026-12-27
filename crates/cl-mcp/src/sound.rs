//! Clean sound: who speaks, even loudness of the speakers, room tone, and what is really heard at a cut.

use crate::jobs::Job;
use crate::sense::{self, Cache, Section};
use cl_analyze::audio::{db, lufs, BLOCK, ENV_RATE};
use cl_core::*;
use std::path::{Path, PathBuf};
use std::result::Result;

/// Someone speaks, on the timeline
#[derive(Debug, Clone, PartialEq)]
pub struct Speech {
    pub from: Time,
    pub to: Time,
    pub who: usize,
}

pub fn name(who: usize) -> String {
    format!("S{}", who + 1)
}

/// Speaker of `from..to`: whoever talks most of it
pub fn speaker_of(speech: &[Speech], from: Time, to: Time) -> Option<usize> {
    let mut sum: Vec<(usize, i64)> = Vec::new();
    for s in speech.iter().filter(|s| s.from < to && s.to > from) {
        let len = (s.to.min(to) - s.from.max(from)).0;
        match sum.iter_mut().find(|x| x.0 == s.who) {
            Some(x) => x.1 += len,
            None => sum.push((s.who, len)),
        }
    }
    sum.into_iter().max_by_key(|x| x.1).map(|x| x.0)
}

/// Volume (dB) of a clip at `t` after its start
fn volume(c: &Clip, t: Time) -> f32 {
    c.keyframes.eval(Prop::Volume, t).unwrap_or(c.volume_db)
}

/// Loudness of each speaker as it sounds now (LUFS), from the moments where only one talks
pub fn loudness(cache: &Cache, p: &Project, parts: &[Section], speech: &[Speech], job: &Job) -> Result<Vec<(usize, Option<f32>)>, String> {
    let step = Time::from_secs_f64(BLOCK);
    let mut blocks: Vec<(usize, Vec<f32>)> = Vec::new();
    for (i, s) in parts.iter().enumerate() {
        job.progress(i as f32 / parts.len() as f32);
        if job.cancelled() {
            return Err("Canceled".into());
        }
        let track = p.timeline.tracks.iter().find(|t| t.clips.iter().any(|c| c.id == s.clip.id)).map_or(0.0, |t| t.volume_db);
        let mine: Vec<&Speech> = speech.iter().filter(|x| x.from < s.to && x.to > s.from).collect();
        let mut t = s.from;
        while t + step <= s.to {
            let mut talk = mine.iter().filter(|x| x.from < t + step && x.to > t);
            if let (Some(x), None) = (talk.next(), talk.next()) {
                let v = cache.power(&s.media.path, s.clip.source_time(t).as_secs_f64())? * 10f32.powf((volume(&s.clip, t - s.clip.start) + track) / 10.0);
                match blocks.iter_mut().find(|b| b.0 == x.who) {
                    Some(b) => b.1.push(v),
                    None => blocks.push((x.who, vec![v])),
                }
            }
            t = t + step;
        }
    }
    blocks.sort_by_key(|b| b.0);
    Ok(blocks.into_iter().map(|(w, b)| (w, lufs(&b))).collect())
}

/// Ranges of a clip (time after its start) and how much louder they get (dB)
type Gains = Vec<(Time, Time, f32)>;

/// Ops that change the volume of `c` in `gains` (sorted, separate) and nowhere else.
/// `hold`: between two ranges the change glides from one to the other instead of going back.
pub fn change_volume(c: &Clip, gains: &Gains, hold: bool, ramp: Time) -> Option<EditOp> {
    if gains.iter().all(|g| g.2.abs() < 0.05) {
        return None;
    }
    let keys = c.keyframes.get(Prop::Volume);
    if hold && gains.iter().all(|g| (g.2 - gains[0].2).abs() < 0.05) {
        // one change for the whole clip
        let d = gains[0].2;
        if keys.is_empty() {
            return Some(EditOp::SetVolume { clip: c.id, volume_db: c.volume_db + d });
        }
        let mut k = c.keyframes.clone();
        k.0.get_mut(&Prop::Volume).into_iter().flatten().for_each(|k| k.v += d);
        return Some(EditOp::SetKeyframes { clip: c.id, keyframes: k });
    }
    // corners of the change over time
    let half = Time(ramp.0 / 2);
    let mut corners: Vec<(Time, f32)> = Vec::new();
    for (i, g) in gains.iter().enumerate() {
        if hold {
            // the ramp lies in the middle of the gap to the neighbour
            let edge = |a: Time, b: Time| {
                let mid = Time((a.0 + b.0) / 2);
                let h = Time(half.0.max((b - a).0 / 2).min(100_000));
                (mid - h, mid + h)
            };
            if i > 0 {
                corners.push((edge(gains[i - 1].1, g.0).1, g.2));
            }
            if let Some(n) = gains.get(i + 1) {
                corners.push((edge(g.1, n.0).0, g.2));
            }
        } else {
            corners.extend([(g.0 - ramp, 0.0), (g.0, g.2), (g.1, g.2), (g.1 + ramp, 0.0)]);
        }
    }
    // too close together (very short turns): keep them in order
    for i in 1..corners.len() {
        corners[i].0 = corners[i].0.max(corners[i - 1].0 + Time(1000));
    }
    let change = |t: Time| -> f32 {
        let i = corners.partition_point(|x| x.0 <= t);
        match (i.checked_sub(1).map(|i| corners[i]), corners.get(i)) {
            (Some(a), Some(b)) => a.1 + (b.1 - a.1) * ((t - a.0).0 as f32 / (b.0 - a.0).0.max(1) as f32),
            (Some(a), None) => a.1,
            (None, Some(b)) => b.1,
            (None, None) => 0.0,
        }
    };
    let mut times: Vec<Time> = corners.iter().map(|c| c.0).chain(keys.iter().map(|k| k.t)).filter(|t| *t >= Time::ZERO && *t <= c.duration).collect();
    times.sort();
    times.dedup_by(|a, b| (*a - *b).0 < 1000);
    let list = times.into_iter().map(|t| Keyframe { t, v: (volume(c, t) + change(t)).clamp(-60.0, 20.0), ease: Ease::Linear }).collect();
    let mut k = c.keyframes.clone();
    k.0.insert(Prop::Volume, list);
    Some(EditOp::SetKeyframes { clip: c.id, keyframes: k })
}

/// Ops that make each speaker `change` dB louder
pub fn level(parts: &[Section], speech: &[Speech], change: &[(usize, f32)]) -> Vec<EditOp> {
    let mut ops = Vec::new();
    for s in parts {
        let c = &s.clip;
        let mut mine: Vec<&Speech> = speech.iter().filter(|x| x.from < c.end() && x.to > c.start).collect();
        mine.sort_by_key(|x| x.from);
        let mut gains: Gains = Vec::new();
        let mut who = usize::MAX;
        for x in mine {
            let (a, b) = (x.from.max(c.start) - c.start, x.to.min(c.end()) - c.start);
            let d = change.iter().find(|y| y.0 == x.who).map_or(0.0, |y| y.1);
            match gains.last_mut() {
                // someone falls in: whoever talks keeps the volume
                Some(l) if x.who == who || b <= l.1 => l.1 = l.1.max(b),
                Some(l) => {
                    let a = a.max(l.1);
                    gains.push((a, b, d));
                    who = x.who;
                }
                None => {
                    gains.push((a, b, d));
                    who = x.who;
                }
            }
        }
        if !gains.is_empty() {
            ops.extend(change_volume(c, &gains, true, Time(40_000)));
        }
    }
    ops
}

/// Different changes on both sides of a cut lift the room noise on one of them: fade there, as far
/// as the pause beside the words allows
pub fn soften(parts: &[Section], speech: &[Speech], change: &[(usize, f32)]) -> Vec<EditOp> {
    const FADE: Time = Time(120_000);
    let db = |s: &Speech| change.iter().find(|y| y.0 == s.who).map_or(0.0, |y| y.1);
    let mut fades: Vec<(ClipId, Time, Time)> = parts.iter().map(|s| (s.clip.id, s.clip.fade_in, s.clip.fade_out)).collect();
    for (i, l) in parts.iter().enumerate() {
        let Some(k) = parts.iter().position(|r| (r.clip.start - l.clip.end()).0.abs() <= 1 && !crate::check::same_take(&l.clip, &r.clip)) else { continue };
        let at = l.clip.end();
        let before = speech.iter().filter(|s| s.from < at && s.to > l.clip.start).max_by_key(|s| s.to);
        let after = speech.iter().filter(|s| s.to > at && s.from < parts[k].clip.end()).min_by_key(|s| s.from);
        let (Some(a), Some(b)) = (before, after) else { continue };
        if (db(a) - db(b)).abs() < 3.0 {
            continue;
        }
        fades[i].2 = fades[i].2.max((at - a.to).max(Time::ZERO).min(FADE));
        fades[k].1 = fades[k].1.max((b.from - at).max(Time::ZERO).min(FADE));
    }
    parts
        .iter()
        .zip(fades)
        .filter(|(s, f)| (f.1, f.2) != (s.clip.fade_in, s.clip.fade_out))
        .map(|(_, (clip, fade_in, fade_out))| EditOp::SetFades { clip, fade_in, fade_out })
        .collect()
}

// ---------------------------------------------------------------- Room tone

/// The steadiest quiet place of a loudness curve (100/s): start, end (s) and level (dB)
pub fn quiet_place(env: &[f32]) -> Result<(f64, f64, f32), &'static str> {
    // zeros are a gate or a gap, not a room
    let floor = 10f32.powf(-84.0 / 20.0);
    let mut sorted: Vec<f32> = env.iter().copied().filter(|v| *v > floor).collect();
    if sorted.len() < 50 {
        return Err("the recording is completely silent in its pauses: no room tone needed");
    }
    sorted.sort_by(f32::total_cmp);
    let loud = db(sorted[sorted.len() * 95 / 100]);
    let mut best: Option<(usize, usize, f32)> = None;
    for len in [200usize, 120, 60] {
        if env.len() < len {
            continue;
        }
        let place = (0..=env.len() - len)
            .step_by(5)
            .filter(|i| env[*i..i + len].iter().all(|v| *v > floor))
            .map(|i| (i, i + len, env[i..i + len].iter().copied().fold(0.0, f32::max)))
            .min_by(|a, b| a.2.total_cmp(&b.2));
        // a longer place repeats less, a shorter one has to be clearly quieter
        if let Some(p) = place.filter(|p| best.is_none_or(|b| db(p.2) < db(b.2) - 6.0)) {
            best = Some(p);
        }
    }
    let Some((a, b, max)) = best else { return Err("no quiet place of at least 0.6 s in this recording") };
    if db(max) > loud - 12.0 {
        return Err("no pause in this recording is quiet enough to take the room tone from");
    }
    let rate = ENV_RATE as f64;
    let mean = (env[a..b].iter().map(|v| v * v).sum::<f32>() / (b - a) as f32).sqrt();
    Ok((a as f64 / rate, b as f64 / rate, db(mean)))
}

/// `secs` of sound (stereo, interleaved) from pieces of `x` that blend into each other, so that no
/// loop is heard
pub fn weave(x: &[f32], sr: usize, secs: f64) -> Vec<f32> {
    let (frames, want) = (x.len() / 2, (secs * sr as f64) as usize);
    let fade = (sr / 10).min(frames / 4).max(1);
    let piece = (frames * 2 / 3).max(fade * 2 + 1).min(frames);
    let mut out = vec![0f32; (want + piece) * 2];
    // small fixed random generator: the same input gives the same file
    let mut seed = 0x9E37_79B9u32;
    let mut at = 0;
    while at < want {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let from = seed as usize % (frames - piece + 1);
        for i in 0..piece {
            // equal power: noise adds up in power, not in amplitude
            let up = if at == 0 { 1.0 } else { ((i as f32 / fade as f32).min(1.0) * std::f32::consts::FRAC_PI_2).sin() };
            let down = (((piece - i) as f32 / fade as f32).min(1.0) * std::f32::consts::FRAC_PI_2).sin();
            for ch in 0..2 {
                out[(at + i) * 2 + ch] += x[(from + i) * 2 + ch] * up * down;
            }
        }
        at += piece - fade;
    }
    out.truncate(want * 2);
    out
}

/// 24-bit stereo WAV
fn write_wav(path: &Path, x: &[f32], sr: u32) -> std::io::Result<()> {
    let n = (x.len() * 3) as u32;
    let mut b = Vec::with_capacity(44 + n as usize);
    b.extend(b"RIFF");
    b.extend((36 + n).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(sr.to_le_bytes());
    b.extend((sr * 6).to_le_bytes());
    b.extend(6u16.to_le_bytes());
    b.extend(24u16.to_le_bytes());
    b.extend(b"data");
    b.extend(n.to_le_bytes());
    for v in x {
        b.extend(&(((v.clamp(-1.0, 1.0) * 8_388_607.0).round()) as i32).to_le_bytes()[..3]);
    }
    // first complete, then in place
    let part = path.with_extension("part");
    std::fs::write(&part, b)?;
    std::fs::rename(&part, path)
}

/// Make the room tone file for `src` from its quiet place `a..b` (s)
pub fn tone_file(src: &Path, (a, b): (f64, f64), secs: f64, dir: &Path) -> Result<PathBuf, String> {
    const RATE: u32 = 48_000;
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let stem: String = stem.chars().take(60).collect();
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // recording and place are part of the name: the same one is not made twice, another one (also a
    // recording of the same name) replaces no file in use
    let id = {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        crate::sense::key(src).hash(&mut h);
        h.finish() as u32
    };
    let out = dir.join(format!("Room tone {stem} {}-{} {id:08x}.wav", (a * 1000.0) as u64, (secs * 1000.0) as u64));
    if out.is_file() {
        return Ok(out);
    }
    let r = cl_media::ffmpeg_command()
        .map_err(|e| e.to_string())?
        .args(["-v", "error", "-nostdin", "-ss", &format!("{:.3}", a + 0.03), "-t", &format!("{:.3}", b - a - 0.06), "-i"])
        .arg(src)
        .args(["-vn", "-ac", "2", "-ar", &RATE.to_string(), "-f", "f32le", "-"])
        .output()
        .map_err(|e| e.to_string())?;
    let x: Vec<f32> = r.stdout.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    if x.len() < RATE as usize / 5 {
        return Err("The sound of the quiet place can't be read".into());
    }
    write_wav(&out, &weave(&x, RATE as usize, secs), RATE).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(out)
}

/// Holes of a track between its first and last sound
pub fn holes(parts: &[Section], min: Time) -> Vec<(Time, Time)> {
    let mut out = Vec::new();
    let mut end: Option<Time> = None;
    for s in parts {
        if let Some(e) = end.filter(|e| s.from - *e >= min) {
            out.push((e, s.from));
        }
        end = Some(end.map_or(s.to, |e| e.max(s.to)));
    }
    out
}

// ---------------------------------------------------------------- What is heard at a cut

/// Rendered sound (16-bit stereo WAV), read piece by piece
pub struct Rendered {
    file: std::fs::File,
    data: u64,
    frames: u64,
    pub rate: u32,
    /// Timeline time of its first sample
    pub from: Time,
}

impl Rendered {
    pub fn open(path: &Path, from: Time) -> Result<Self, String> {
        use std::io::{Read, Seek, SeekFrom};
        let e = |e: std::io::Error| e.to_string();
        let mut file = std::fs::File::open(path).map_err(e)?;
        let len = file.metadata().map_err(e)?.len();
        let mut at = 12;
        let mut rate = 0;
        loop {
            let mut h = [0u8; 8];
            file.seek(SeekFrom::Start(at)).map_err(e)?;
            file.read_exact(&mut h).map_err(|_| "The rendered sound can't be read".to_string())?;
            let size = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as u64;
            if &h[..4] == b"fmt " {
                let mut f = [0u8; 16];
                file.read_exact(&mut f).map_err(e)?;
                if f[2] != 2 || f[14] != 16 {
                    return Err("The rendered sound has an unexpected format".into());
                }
                rate = u32::from_le_bytes([f[4], f[5], f[6], f[7]]);
            } else if &h[..4] == b"data" {
                let data = at + 8;
                return Ok(Self { file, data, frames: (len - data).min(size.max(1)) / 4, rate: rate.max(1), from });
            }
            at += 8 + size + (size & 1);
        }
    }

    /// Mono, `from..to` on the timeline (shorter at the ends)
    fn read(&mut self, from: Time, to: Time) -> Result<Vec<f32>, String> {
        use std::io::{Read, Seek, SeekFrom};
        let pos = |t: Time| (((t - self.from).as_secs_f64() * self.rate as f64).round().max(0.0) as u64).min(self.frames);
        let (a, b) = (pos(from), pos(to));
        let mut buf = vec![0u8; ((b - a) * 4) as usize];
        self.file.seek(SeekFrom::Start(self.data + a * 4)).and_then(|_| self.file.read_exact(&mut buf)).map_err(|e| e.to_string())?;
        Ok(buf.chunks_exact(4).map(|c| (i16::from_le_bytes([c[0], c[1]]) as f32 + i16::from_le_bytes([c[2], c[3]]) as f32) / 65536.0).collect())
    }

    /// Problems at a cut
    pub fn listen(&mut self, at: Time) -> Result<Vec<(&'static str, String)>, String> {
        let side = Time::from_secs_f64(3.0);
        let from = (at - side).max(self.from);
        let x = self.read(from, at + side)?;
        let mid = (((at - from).as_secs_f64() * self.rate as f64).round() as usize).min(x.len());
        Ok(problems(&x[..mid], &x[mid..], self.rate))
    }
}

/// What disturbs where `l` turns into `r`: its kind (see `check::KINDS`) and the details
fn problems(l: &[f32], r: &[f32], rate: u32) -> Vec<(&'static str, String)> {
    let ms = rate as usize / 1000;
    let mut out = Vec::new();
    // a click: a bend in the wave far beyond everything around it
    let near: Vec<f32> = l[l.len().saturating_sub(250 * ms)..].iter().chain(&r[..r.len().min(250 * ms)]).copied().collect();
    let mid = l.len().min(250 * ms);
    let bend: Vec<f32> = near.windows(3).map(|w| (w[2] - 2.0 * w[1] + w[0]).abs()).collect();
    let (a, b) = (mid.saturating_sub(3 * ms), (mid + 3 * ms).min(bend.len()));
    if a < b {
        let peak = bend[a..b].iter().copied().fold(0.0, f32::max);
        let around = bend[..a].iter().chain(&bend[b..]).copied().fold(0.0, f32::max);
        if peak > 0.01 && peak > around * 3.0 {
            out.push(("click", "clicks: add a 10–30 ms fade on both sides".to_string()));
        }
    }
    let env = |x: &[f32]| -> Vec<f32> { x.chunks(10 * ms).filter(|c| c.len() == 10 * ms).map(|c| db((c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt())).collect() };
    let (el, er) = (env(l), env(r));
    // a hole: nothing at all, although the recording has a room
    let edge: Vec<f32> = el.iter().rev().take(25).rev().chain(er.iter().take(25)).copied().collect();
    let hole = longest(&edge, |v| v < -85.0);
    let floor = |e: &[f32]| {
        let mut v: Vec<f32> = e.iter().copied().filter(|v| *v > -85.0).collect();
        v.sort_by(f32::total_cmp);
        (v.len() >= 30).then(|| v[v.len() / 10])
    };
    let (fl, fr) = (floor(&el), floor(&er));
    if hole >= 6 && fl.into_iter().chain(fr).any(|f| f > -72.0) {
        out.push(("room_sound", format!("the room sound stops for {} ms: use fill_room_tone", hole * 10)));
    }
    let speech = |e: &[f32]| {
        let mut v = e.to_vec();
        v.sort_by(f32::total_cmp);
        (v.len() >= 40).then(|| v[v.len() * 9 / 10]).filter(|v| *v > -45.0)
    };
    if let (Some(a), Some(b)) = (speech(&el), speech(&er)) {
        if (a - b).abs() > 6.0 {
            out.push(("loudness", format!("it goes on {:.0} dB {}: use level_speakers, or volume_db", (a - b).abs(), if b > a { "louder" } else { "quieter" })));
        }
    }
    if let (Some(a), Some(b)) = (fl, fr) {
        // only where a pause shows the room on both sides, not under continuous speech or music
        // (short dips between syllables are no pause)
        let quiet = |f: f32, e: &[f32]| speech(e).is_none_or(|s| s - f > 15.0) && longest(e, |v| (v - f).abs() < 4.0) >= 8;
        if (a - b).abs() > 8.0 && a.max(b) > -62.0 && quiet(a, &el) && quiet(b, &er) {
            out.push(("noise", format!("the background noise jumps by {:.0} dB: set_clip with fade_out 0.12 for left_clip and fade_in 0.12 for right_clip", (a - b).abs())));
        }
    }
    out
}

fn longest(v: &[f32], f: impl Fn(f32) -> bool) -> usize {
    let (mut run, mut best) = (0, 0);
    for x in v {
        run = if f(*x) { run + 1 } else { 0 };
        best = best.max(run);
    }
    best
}

/// Only this track is heard, without what the export adds at the end
pub fn solo(p: &Project, track: TrackId) -> Project {
    let mut p = p.clone();
    for t in &mut p.timeline.tracks {
        t.muted |= t.id != track;
    }
    p
}

/// Sections of the whole project that play one of the files in `parts`
pub fn same_files(p: &Project, parts: &[Section]) -> Vec<Section> {
    sense::sections(p, None, Time::ZERO, p.duration()).into_iter().filter(|s| parts.iter().any(|x| x.media.path == s.media.path)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 48_000;

    fn s(v: f64) -> Time {
        Time::from_secs_f64(v)
    }
    fn noise(n: usize, amp: f32) -> Vec<f32> {
        let mut x = 7u32;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x as f32 / u32::MAX as f32 * 2.0 - 1.0) * amp
            })
            .collect()
    }
    /// 3 s: speech-like bursts over room noise
    fn talk(amp: f32, room: f32, phase: f32) -> Vec<f32> {
        noise(3 * SR as usize, room).iter().enumerate().map(|(i, n)| n + if (i / 14_400) % 3 != 2 { amp * (i as f32 * 0.03 + phase).sin() } else { 0.0 }).collect()
    }

    #[test]
    fn a_clean_cut_has_no_problems() {
        let (mut l, mut r) = (talk(0.2, 0.002, 0.0), talk(0.17, 0.002, 1.0));
        // 15 ms fades as cut_ranges sets them
        let n = 720;
        let len = l.len();
        for i in 0..n {
            l[len - 1 - i] *= i as f32 / n as f32;
            r[i] *= i as f32 / n as f32;
        }
        assert_eq!(problems(&l, &r, SR), []);
    }

    #[test]
    fn problems_at_a_cut_are_heard() {
        let has = |l: &[f32], r: &[f32], what: &str| {
            let p = problems(l, r, SR);
            assert!(p.iter().any(|p| p.1.contains(what) && crate::check::KINDS.iter().any(|k| k.0 == p.0)), "{what}: {p:?}");
        };
        // in the middle of a wave: a step of 0.2
        let l: Vec<f32> = (0..SR).map(|i| 0.2 * (i as f32 * 0.03).cos()).collect();
        has(&l[..40_003], &l.iter().map(|v| -v).collect::<Vec<_>>(), "click");
        has(&talk(0.3, 0.002, 0.0), &talk(0.08, 0.002, 0.0), "quieter");
        has(&talk(0.2, 0.0005, 0.0), &talk(0.2, 0.01, 0.0), "background noise");
        let mut r = talk(0.2, 0.002, 0.0);
        r[..5000].fill(0.0);
        has(&talk(0.2, 0.002, 0.0), &r, "room sound stops");
    }

    #[test]
    fn room_tone_comes_from_the_steadiest_pause() {
        let mut env = vec![0.1f32; 1000];
        env[300..420].fill(0.002);
        env[600..900].fill(0.003);
        // the long one: 6 dB would have to separate them
        let (a, b, l) = quiet_place(&env).unwrap();
        assert!(a >= 6.0 && b <= 9.0 && (l - db(0.003)).abs() < 0.1, "{a} {b} {l}");
        assert!(quiet_place(&vec![0.1; 1000]).is_err());
        assert!(quiet_place(&vec![0.0; 1000]).unwrap_err().contains("silent"));
    }

    #[test]
    fn woven_noise_keeps_its_level() {
        let x = noise(SR as usize * 2, 0.01); // 1 s stereo
        let y = weave(&x, SR as usize, 5.0);
        assert_eq!(y.len(), SR as usize * 10);
        let rms = |v: &[f32]| (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt();
        for c in y.chunks(9600) {
            assert!((db(rms(c)) - db(rms(&x))).abs() < 1.0, "{}", db(rms(c)));
        }
    }

    #[test]
    fn volume_changes_keep_what_was_set() {
        let mut c = Clip::new(ClipContent::Media { media: MediaId::new(), kind: MediaKind::Audio }, s(5.0), s(10.0));
        c.volume_db = -3.0;
        let at = |op: &EditOp, t: f64| match op {
            EditOp::SetKeyframes { keyframes, .. } => keyframes.eval(Prop::Volume, s(t)).unwrap(),
            EditOp::SetVolume { volume_db, .. } => *volume_db,
            _ => unreachable!(),
        };
        // two speakers: each keeps the level through the turn, the ramp lies in the gap
        let g = vec![(s(0.5), s(4.0), 4.0), (s(5.0), s(9.0), -2.0)];
        let op = change_volume(&c, &g, true, s(0.04)).unwrap();
        for (t, v) in [(0.0, 1.0), (0.5, 1.0), (4.0, 1.0), (5.0, -5.0), (10.0, -5.0)] {
            assert!((at(&op, t) - v).abs() < 0.01, "{t}: {}", at(&op, t));
        }
        // the same for all: no keyframes
        let op = change_volume(&c, &vec![(s(0.5), s(4.0), 4.0), (s(5.0), s(9.0), 4.0)], true, s(0.04)).unwrap();
        assert!(matches!(op, EditOp::SetVolume { volume_db, .. } if volume_db == 1.0));
        // mute a spot in a clip with keyframes
        c.keyframes.set(Prop::Volume, s(0.0), 0.0);
        c.keyframes.set(Prop::Volume, s(10.0), -10.0);
        c.keyframes.0.get_mut(&Prop::Volume).unwrap()[0].ease = Ease::Linear;
        let op = change_volume(&c, &vec![(s(2.0), s(3.0), -60.0)], false, s(0.04)).unwrap();
        for (t, v) in [(0.0, 0.0), (1.9, -1.9), (2.0, -60.0), (3.0, -60.0), (3.1, -3.1), (10.0, -10.0)] {
            assert!((at(&op, t) - v).abs() < 0.1, "{t}: {}", at(&op, t));
        }
        assert!(change_volume(&c, &vec![(s(2.0), s(3.0), 0.0)], true, s(0.04)).is_none());
    }

    #[test]
    fn the_speaker_of_a_word_is_who_talks_most_of_it() {
        let v = [Speech { from: s(0.0), to: s(2.0), who: 0 }, Speech { from: s(1.8), to: s(4.0), who: 1 }];
        assert_eq!(speaker_of(&v, s(1.0), s(1.5)), Some(0));
        assert_eq!(speaker_of(&v, s(1.7), s(2.5)), Some(1));
        assert_eq!(speaker_of(&v, s(5.0), s(6.0)), None);
    }
}
