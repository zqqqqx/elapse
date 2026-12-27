//! Light and dark over time: small pictures of a video, dark stretches, and flicker that can be
//! dangerous for people with photosensitive epilepsy. Pure numbers, nothing is kept of the pictures.

use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Size of the pictures looked at: coarse on purpose, fine patterns average out as they do for the eye
pub const GRID: (usize, usize) = (64, 36);
/// A flash counts from this change of relative luminance on (0..1) …
pub const FLASH_STEP: f32 = 0.1;
/// … if the darker side is below this …
pub const FLASH_DARK: f32 = 0.8;
/// … and at least this share of the picture does it at the same time
pub const FLASH_AREA: f32 = 0.25;
/// More flashes (there and back) than this within one second are a risk
pub const FLASH_MAX: usize = 3;
/// Frames in which the parts of the picture may change one after another and still are one flash
const TOGETHER: usize = 3;

/// How the reading of a file ended
#[derive(Clone, Copy, PartialEq)]
enum End {
    Whole,
    Broken,
    Late,
    Canceled,
}

/// Every frame of `path` as RGB of [`GRID`] size, in order. Returns how many there were and whether
/// that was the whole file: after `limit` it stops, whatever FFmpeg is doing.
pub fn read(path: &Path, limit: Option<Duration>, cancel: &AtomicBool, each: &mut dyn FnMut(usize, &[u8])) -> Result<(usize, bool), String> {
    let (w, h) = GRID;
    let started = Instant::now();
    let mut child = cl_media::ffmpeg_command()
        .map_err(|e| e.to_string())?
        // without the loop filter: saves a good part of the decoding and is invisible at this size
        .args(["-v", "error", "-nostdin", "-skip_loop_filter", "all", "-i"])
        .arg(path)
        .args(["-map", "0:v:0", "-vf", &format!("scale={w}:{h}:flags=area,format=rgb24")])
        .args(["-fps_mode", "passthrough", "-f", "rawvideo", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let out = child.stdout.take().ok_or("no output")?;
    let mut log = child.stderr.take().ok_or("no output")?;
    // read alongside: a full buffer would stall FFmpeg
    let log = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = log.read_to_end(&mut s);
        String::from_utf8_lossy(&s).trim().to_string()
    });
    let (n, end) = std::thread::scope(|s| {
        // watched from outside: waiting for a frame that never comes would miss cancel and limit
        let end = s.spawn(move || loop {
            match child.try_wait() {
                Ok(None) => {}
                Ok(Some(s)) if s.success() => return End::Whole,
                _ => return End::Broken,
            }
            let canceled = cancel.load(Ordering::Relaxed);
            if canceled || limit.is_some_and(|l| started.elapsed() >= l) {
                let _ = child.kill();
                let _ = child.wait();
                return if canceled { End::Canceled } else { End::Late };
            }
            std::thread::sleep(Duration::from_millis(20));
        });
        let (mut out, mut buf, mut n) = (out, vec![0u8; w * h * 3], 0);
        while out.read_exact(&mut buf).is_ok() {
            each(n, &buf);
            n += 1;
        }
        (n, end.join().unwrap_or(End::Broken))
    });
    let log = log.join().unwrap_or_default();
    match end {
        End::Canceled => Err("Canceled".into()),
        End::Late => Ok((n, false)),
        End::Whole if n > 0 => Ok((n, true)),
        // a file that breaks off must not pass as looked at
        _ => Err(if log.is_empty() { format!("No picture in {}", path.display()) } else { log }),
    }
}
/// Mean brightness of RGB bytes as displayed: 0 = black, 1 = white
pub fn brightness(rgb: &[u8]) -> f32 {
    let sum: f64 = rgb.chunks_exact(3).map(|c| 0.2126 * c[0] as f64 + 0.7152 * c[1] as f64 + 0.0722 * c[2] as f64).sum();
    (sum / (rgb.len() / 3).max(1) as f64 / 255.0) as f32
}

/// Stretches of at least `min` frames that are all darker than `threshold`: first frame, frame
/// after the last, mean brightness
pub fn dark(values: &[f32], threshold: f32, min: usize) -> Vec<(usize, usize, f32)> {
    let mut out = Vec::new();
    let mut start = None;
    for i in 0..=values.len() {
        let is = values.get(i).is_some_and(|v| *v < threshold);
        match (start, is) {
            (None, true) => start = Some(i),
            (Some(a), false) => {
                if i - a >= min.max(1) {
                    out.push((a, i, values[a..i].iter().sum::<f32>() / (i - a) as f32));
                }
                start = None;
            }
            _ => {}
        }
    }
    out
}

/// One part of the picture: the lowest and highest luminance since its last flash edge
#[derive(Clone, Copy)]
struct Part {
    low: f32,
    high: f32,
    /// Which way it went last (0 = not yet)
    dir: i8,
}

/// Counts flashes the way the usual guidelines do (WCAG 2.3.1, Harding), simplified: general
/// flashes of luminance only, the share of the whole picture instead of the field of view.
pub struct Flicker {
    parts: Vec<Part>,
    linear: [f32; 256],
    /// Share of the picture that got lighter / darker in the last frames
    recent: [[f32; TOGETHER]; 2],
    /// (frame, share of the picture) of each opposing change
    edges: Vec<(usize, f32)>,
    last: i8,
    frame: usize,
}

impl Default for Flicker {
    fn default() -> Self {
        let linear = std::array::from_fn(|i| {
            let v = i as f32 / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        });
        Self { parts: Vec::new(), linear, recent: [[0.0; TOGETHER]; 2], edges: Vec::new(), last: 0, frame: 0 }
    }
}

/// A stretch with too many flashes
#[derive(Debug, Clone, PartialEq)]
pub struct Risk {
    pub from: usize,
    pub to: usize,
    /// Most flashes (there and back) within one second
    pub per_second: f32,
    /// Largest share of the picture that flashes together
    pub area: f32,
}

impl Flicker {
    /// The next frame, RGB, always of the same size
    pub fn push(&mut self, rgb: &[u8]) {
        let linear = &self.linear;
        let lum = |c: &[u8]| 0.2126 * linear[c[0] as usize] + 0.7152 * linear[c[1] as usize] + 0.0722 * linear[c[2] as usize];
        if self.parts.is_empty() {
            self.parts = rgb.chunks_exact(3).map(|c| Part { low: lum(c), high: lum(c), dir: 0 }).collect();
        }
        let mut count = [0usize; 2];
        for (p, c) in self.parts.iter_mut().zip(rgb.chunks_exact(3)) {
            let v = lum(c);
            (p.low, p.high) = (p.low.min(v), p.high.max(v));
            // the darker one of the two decides: changes among bright pictures do no harm
            if p.dir <= 0 && v - p.low >= FLASH_STEP && p.low < FLASH_DARK {
                (p.dir, p.high) = (1, v);
                count[0] += 1;
            } else if p.dir >= 0 && p.high - v >= FLASH_STEP && v < FLASH_DARK {
                (p.dir, p.low) = (-1, v);
                count[1] += 1;
            }
        }
        for (r, n) in self.recent.iter_mut().zip(count) {
            r[self.frame % TOGETHER] = n as f32 / self.parts.len().max(1) as f32;
        }
        for (i, dir) in [(0, 1i8), (1, -1)] {
            let share: f32 = self.recent[i].iter().sum();
            if self.last != dir && share >= FLASH_AREA {
                self.edges.push((self.frame, share.min(1.0)));
                self.last = dir;
                // the same change is not counted again by its last parts
                self.recent = [[0.0; TOGETHER]; 2];
                break;
            }
        }
        self.frame += 1;
    }

    /// Where more than [`FLASH_MAX`] flashes fall within a second
    pub fn risks(&self, fps: f64) -> Vec<Risk> {
        let near = |a: usize, b: usize| ((b - a) as f64) < fps - 0.5;
        let mut out: Vec<Risk> = Vec::new();
        for (i, first) in self.edges.iter().enumerate() {
            // two edges are one flash
            let n = self.edges[i..].iter().take_while(|e| near(first.0, e.0)).count();
            if n <= 2 * FLASH_MAX {
                continue;
            }
            let seen = &self.edges[i..i + n];
            let r = Risk { from: first.0, to: seen[n - 1].0 + 1, per_second: n as f32 / 2.0, area: seen.iter().map(|e| e.1).fold(0.0, f32::max) };
            match out.last_mut().filter(|l| r.from <= l.to) {
                Some(l) => (l.to, l.per_second, l.area) = (l.to.max(r.to), l.per_second.max(r.per_second), l.area.max(r.area)),
                None => out.push(r),
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 3 s at 30 fps; `on(frame)` gives the grey value, on `share` of the picture, the rest is mid grey
    fn risks(share: f32, on: impl Fn(usize) -> u8) -> Vec<Risk> {
        let n = GRID.0 * GRID.1;
        let mut f = Flicker::default();
        for k in 0..90 {
            let px: Vec<u8> = (0..n).flat_map(|i| [if (i as f32) < share * n as f32 { on(k) } else { 90 }; 3]).collect();
            f.push(&px);
        }
        f.risks(30.0)
    }

    #[test]
    fn only_fast_strong_and_large_flicker_is_a_risk() {
        // 5 flashes per second, black and white
        let r = risks(1.0, |k| if (30..60).contains(&k) && k / 3 % 2 == 0 { 255 } else { 0 });
        assert_eq!(r.len(), 1, "{r:?}");
        assert!((29..=31).contains(&r[0].from) && (56..=60).contains(&r[0].to) && (r[0].per_second - 5.0).abs() <= 0.5 && r[0].area > 0.99, "{r:?}");
        // exactly 3 per second are allowed, 15 are not
        assert!(risks(1.0, |k| if k / 5 % 2 == 0 { 255 } else { 0 }).is_empty());
        assert!(!risks(1.0, |k| if k % 2 == 0 { 255 } else { 0 }).is_empty());
        // small, faint, or only among bright pictures
        assert!(risks(0.2, |k| if k / 3 % 2 == 0 { 255 } else { 0 }).is_empty());
        assert!(!risks(0.3, |k| if k / 3 % 2 == 0 { 255 } else { 0 }).is_empty());
        assert!(risks(1.0, |k| if k / 3 % 2 == 0 { 90 } else { 80 }).is_empty());
        assert!(risks(1.0, |k| if k / 3 % 2 == 0 { 255 } else { 235 }).is_empty());
        // getting lighter in many steps is no flicker
        assert!(risks(1.0, |k| (k * 255 / 90) as u8).is_empty());
    }

    #[test]
    fn dark_stretches_have_a_minimum_length() {
        let v = [0.5, 0.02, 0.04, 0.03, 0.5, 0.0, 0.5, 0.05, 0.05];
        assert_eq!(dark(&v, 0.1, 2).iter().map(|d| (d.0, d.1)).collect::<Vec<_>>(), [(1, 4), (7, 9)]);
        assert!((dark(&v, 0.1, 3)[0].2 - 0.03).abs() < 1e-6);
        assert!((brightness(&[255, 255, 255, 0, 0, 0]) - 0.5).abs() < 0.01);
    }

    #[test]
    fn an_unreadable_file_is_an_error() {
        if cl_media::test_tools() {
            assert!(read(Path::new("no-such-file.mp4"), None, &AtomicBool::new(false), &mut |_, _| {}).is_err());
        }
    }
}
