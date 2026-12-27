//! Looking at the finished edit: many frames at once, the film strip of the overview, comparing two
//! pictures, dark stretches and flicker.

use crate::jobs::Job;
use crate::{picture, tools};
use cl_core::*;
use image::{Rgb, RgbImage};
use serde_json::{json, Value};
use std::path::Path;
use std::result::Result;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// Narrower than this (pixels) a clip gets no picture of its own in the film strip
const NARROW: i32 = 24;
/// Width of the pictures that are compared
const SMALL: u32 = 160;
/// Block and search distance (pixels) for the motion
const BLOCK: i32 = 8;
const REACH: i32 = 24;

/// Time of the frame that is on the screen at `t`
pub fn frame_at(p: &Project, t: Time) -> Time {
    let fps = p.settings.fps;
    let n = t.first_frame_from(fps);
    let at = |n: i64| Time::from_secs_f64(n.max(0) as f64 / fps.as_f64());
    if at(n) > t { at(n - 1) } else { at(n) }
}

/// Places where the picture changes from one clip to another, also inside compound clips: of one
/// track or all, strictly between `from` and `to`
pub fn edges(p: &Project, track: Option<TrackId>, from: Time, to: Time) -> Vec<Time> {
    let mut v = edges_in(p, &p.timeline, track, MAX_NESTING);
    v.retain(|t| *t > from && *t < to);
    v.sort();
    // one µs apart is the same cut
    v.dedup_by(|a, b| (*a - *b).0.abs() <= 1);
    v
}

fn edges_in(p: &Project, tl: &Timeline, track: Option<TrackId>, depth: usize) -> Vec<Time> {
    let mut out = Vec::new();
    for t in tl.tracks.iter().filter(|t| !t.hidden && track.is_none_or(|x| x == t.id)) {
        for c in t.clips.iter().filter(|c| !c.disabled) {
            let ClipContent::Media { media, kind } = c.content else { continue };
            if kind == MediaKind::Audio {
                continue;
            }
            out.extend([c.start, c.end()]);
            if let Some(s) = p.compound_of(media).filter(|_| depth > 0) {
                let (a, b) = (c.source_time(c.start), c.source_time(c.end()));
                let inside = |e: &Time| *e > a.min(b) && *e < a.max(b);
                out.extend(edges_in(p, &s.timeline, None, depth - 1).into_iter().filter(inside).map(|e| crate::sense::to_timeline(c, e.as_secs_f64())));
            }
        }
    }
    out
}

/// A picture in the film strip: its place in pixels and the frame it shows
#[derive(Debug, Clone, PartialEq)]
pub struct Shot {
    pub x: (i32, i32),
    pub at: Time,
    /// Cuts lie closer together here than pictures fit: it shows only the moment in its middle
    pub dense: bool,
}

/// Film strip `w` pixels wide on the time axis `from..to`: between two cuts only pictures of what
/// plays there, at most `cw` wide each.
pub fn strip(p: &Project, (from, to): (Time, Time), edges: &[Time], w: i32, cw: i32) -> Vec<Shot> {
    let fps = p.settings.fps;
    let time = |n: i64| Time::from_secs_f64(n as f64 / fps.as_f64());
    let span = (to - from).0.max(1) as f64;
    let x_of = |t: Time| ((t.max(from) - from).0 as f64 / span * w as f64).round() as i32;
    // in frames: a clip that never gets one is not seen and gets no picture either
    let first = (frame_at(p, from).as_secs_f64() * fps.as_f64()).round() as i64;
    let end = to.first_frame_from(fps).max(first + 1);
    let mut cuts: Vec<i64> = edges.iter().map(|e| e.first_frame_from(fps)).filter(|n| *n > first && *n < end).collect();
    cuts.extend([first, end]);
    cuts.sort_unstable();
    cuts.dedup();
    // stretches of one clip, narrow neighbours taken together (narrow, number of clips)
    let mut parts: Vec<(i64, i64, bool, u32)> = Vec::new();
    for c in cuts.windows(2) {
        let narrow = x_of(time(c[1])) - x_of(time(c[0])) < NARROW;
        match parts.last_mut().filter(|l| l.2 && narrow) {
            Some(l) => (l.1, l.3) = (c[1], l.3 + 1),
            None => parts.push((c[0], c[1], narrow, 1)),
        }
    }
    let mut out = Vec::new();
    for (a, b, _, clips) in parts {
        let dense = clips > 1;
        let (xa, xb) = (x_of(time(a)), if b == end { w } else { x_of(time(b)) });
        let wide = xb - xa;
        let n = if dense { (wide / cw).max(1) } else { (wide + cw - 1) / cw };
        for k in 0..n {
            let x = (xa + wide * k / n, xa + wide * (k + 1) / n);
            let mid = Time(from.0 + ((x.0 + x.1) as f64 / 2.0 / w as f64 * span) as i64);
            out.push(Shot { x, at: frame_at(p, mid).max(time(a)).min(time(b - 1)), dense });
        }
    }
    out
}

/// Render `from..to` small and without sound into `out`
fn pass(p: &Project, (from, to): (Time, Time), (w, h): (u32, u32), fonts: &picture::Fonts, out: &Path, job: &Job, share: f32) -> Result<(), String> {
    let mut s = cl_export::ExportSettings::from_project(p);
    (s.width, s.height) = (w, h);
    (s.include_audio, s.chapters) = (false, false);
    s.quality = cl_export::Quality::Higher;
    s.range = Some((from, to));
    tools::render(p, &s, fonts, out, job, share)
}

/// Frames of the finished edit at `times`. Close together they come out of one render, which is
/// much faster than one each.
pub fn frames(p: &Project, times: &[Time], wh: (u32, u32), fonts: &picture::Fonts, job: &Job) -> Result<Vec<Result<RgbImage, String>>, String> {
    // the end is not always on a frame: the last one is the last that begins before it
    let last = frame_at(p, p.duration() - Time(1));
    let times: Vec<Time> = times.iter().map(|t| (*t).min(last).max(Time::ZERO).snap_to_frame(p.settings.fps)).collect();
    let (Some(a), Some(b)) = (times.iter().min().copied(), times.iter().max().copied()) else { return Ok(Vec::new()) };
    if times.len() > 3 && (b - a).as_secs_f64() <= times.len() as f64 {
        match together(p, &times, (a, b), wh, fonts, job) {
            Err(_) if !job.cancelled() => {} // e.g. one missing file: the others can still be seen
            r => return r,
        }
    }
    let mut out = Vec::new();
    for (i, group) in times.chunks(3).enumerate() {
        if job.cancelled() {
            return Err("Canceled".into());
        }
        job.progress(i as f32 * 3.0 / times.len() as f32);
        out.extend(std::thread::scope(|s| {
            let h: Vec<_> = group.iter().map(|t| s.spawn(move || picture::finished(p, *t, wh, fonts, &job.cancel))).collect();
            h.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("Internal error".into()))).collect::<Vec<_>>()
        }));
    }
    Ok(out)
}

fn together(p: &Project, times: &[Time], (a, b): (Time, Time), wh: (u32, u32), fonts: &picture::Fonts, job: &Job) -> Result<Vec<Result<RgbImage, String>>, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let file = dir.path().join("f.mp4");
    let fps = p.settings.fps.as_f64();
    pass(p, (a, b.step_frames(p.settings.fps, 2)), wh, fonts, &file, job, 0.9)?;
    let number = |t: Time| ((t - a).as_secs_f64() * fps).round() as u32;
    let want: Vec<u32> = times.iter().map(|t| number(*t)).collect();
    let got = cl_media::decode_frames(&file, Time::ZERO, number(b) + 1, wh.0, wh.1, &|k| want.contains(&k), None).map_err(|e| e.to_string())?;
    want.iter()
        .map(|k| got.iter().find(|g| g.0 == *k).map(|g| picture::rgb(&g.1)).ok_or_else(|| "A frame is missing in the render".into()))
        .collect()
}

/// Brightness of every frame and the flicker of `from..to` of the finished edit
pub fn light(p: &Project, (from, to): (Time, Time), fonts: &picture::Fonts, job: &Job) -> Result<(Vec<f32>, Vec<cl_analyze::light::Risk>), String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let file = dir.path().join("light.mp4");
    pass(p, (from, to), picture::size(p, SMALL), fonts, &file, job, 0.8)?;
    let total = (to - from).as_secs_f64() * p.settings.fps.as_f64();
    let (mut values, mut flicker) = (Vec::new(), cl_analyze::light::Flicker::default());
    cl_analyze::light::read(&file, None, &job.cancel, &mut |n, px| {
        job.progress(0.8 + 0.2 * (n as f64 / total.max(1.0)) as f32);
        values.push(cl_analyze::light::brightness(px));
        flicker.push(px);
    })?;
    Ok((values, flicker.risks(p.settings.fps.as_f64())))
}

/// What the flicker search says about itself, wherever its result goes
pub const FLICKER_NOTE: &str = "A hint, not a medical test: simplified after WCAG 2.3.1 and Harding, general flashes of brightness only (no separate check for saturated red or for stripe patterns).";

/// Flicker as JSON; `time` turns a frame number into seconds on the timeline
pub fn flicker_json(risks: &[cl_analyze::light::Risk], time: impl Fn(usize) -> f64) -> Vec<Value> {
    let r2 = |v: f32| (v as f64 * 100.0).round() / 100.0;
    risks.iter().map(|r| json!({ "from": time(r.from), "to": time(r.to), "flashes_per_second": r.per_second, "area": r2(r.area) })).collect()
}

/// Longest time the export spends on looking for flicker in the finished file
pub const CHECK_LIMIT: Duration = Duration::from_secs(60);

/// Look for flicker in the finished export of `from..to` and put what was found into its answer `v`.
/// The file is there already: whatever goes wrong here, or takes too long, is no failure of it.
#[allow(clippy::too_many_arguments)]
pub fn check_export(v: &mut Value, file: &Path, fps: Option<f64>, (from, to): (Time, Time), limit: Duration, cancel: &AtomicBool, progress: &mut dyn FnMut(f32)) {
    let mut flicker = cl_analyze::light::Flicker::default();
    let secs = (to - from).as_secs_f64().max(0.001);
    let total = secs * fps.unwrap_or(30.0);
    let read = cl_analyze::light::read(file, Some(limit), cancel, &mut |n, px| {
        progress((n as f64 / total) as f32);
        flicker.push(px);
    });
    let (n, whole) = match read {
        Ok(r) => r,
        Err(e) => {
            v["flicker_check"] = json!(format!("not done: {e}"));
            return;
        }
    };
    // a GIF has another frame rate than the project, and none in its header
    let fps = fps.unwrap_or(n as f64 / secs);
    let at = |n: usize| (from.as_secs_f64() + n as f64 / fps).min(to.as_secs_f64());
    let r3 = |v: f64| (v * 1000.0).round() / 1000.0;
    let found = flicker_json(&flicker.risks(fps), |n| r3(at(n)));
    v["warnings"] = if found.is_empty() { json!([]) } else { json!([{
        "kind": "flicker", "ranges": found,
        "text": format!("The video flickers fast between light and dark. That can be dangerous for people with photosensitive epilepsy: tell the user, who may want to change it or put a warning in front. {FLICKER_NOTE}")
    }]) };
    if !whole {
        v["flicker_check"] = json!(format!("only {} to {} s of the timeline were checked for flicker, then the time for it was up; find_flicker with from and to looks at the rest", r3(from.as_secs_f64()), r3(at(n))));
    }
}

/// How alike two pictures of the same size are, and how the content moved from the first to the second
#[derive(Debug, Clone)]
pub struct Compared {
    pub structure: f32,
    pub color: f32,
    /// Share of the blocks with some texture that were found again nearby
    pub found: f32,
    /// Share of all blocks whose content moved
    pub moving: f32,
    /// Mean distance of the found blocks, and the middle movement (right, down): shares of the width
    pub distance: f32,
    pub shift: (f32, f32),
}

impl Compared {
    pub fn similarity(&self) -> f32 {
        (self.structure + self.color) / 2.0
    }
}

pub fn compare(a: &RgbImage, b: &RgbImage) -> Compared {
    // small: noise and compression average out, and the search stays quick
    let w = SMALL.min(a.width()).max(16);
    let h = (a.height() * w / a.width().max(1)).max(16);
    let small = |i: &RgbImage| image::imageops::thumbnail(i, w, h);
    let (a, b) = (small(a), small(b));
    let diff: f64 = a.as_raw().iter().zip(b.as_raw()).map(|(x, y)| x.abs_diff(*y) as f64).sum::<f64>() / a.as_raw().len() as f64 / 255.0;
    let grey = |i: &RgbImage| -> Vec<f32> { i.pixels().map(|p| 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32).collect() };
    let (ga, gb) = (grey(&a), grey(&b));
    let (w, h) = (w as i32, h as i32);
    let at = |g: &[f32], x: i32, y: i32| g[(y * w + x) as usize];
    let (mut ssim, mut blocks, mut textured, mut moves) = (0.0f64, 0, 0, Vec::new());
    for by in (0..=h - BLOCK).step_by(BLOCK as usize) {
        for bx in (0..=w - BLOCK).step_by(BLOCK as usize) {
            blocks += 1;
            let cells = || (0..BLOCK).flat_map(|y| (0..BLOCK).map(move |x| (bx + x, by + y)));
            let n = (BLOCK * BLOCK) as f64;
            let mean = |g: &[f32]| cells().map(|(x, y)| at(g, x, y) as f64).sum::<f64>() / n;
            let (ma, mb) = (mean(&ga), mean(&gb));
            let (mut va, mut vb, mut cov) = (0.0, 0.0, 0.0);
            for (x, y) in cells() {
                let (p, q) = (at(&ga, x, y) as f64 - ma, at(&gb, x, y) as f64 - mb);
                (va, vb, cov) = (va + p * p / n, vb + q * q / n, cov + p * q / n);
            }
            // SSIM with its usual constants for 8 bit
            let (c1, c2) = (6.5025, 58.5225);
            ssim += ((2.0 * ma * mb + c1) * (2.0 * cov + c2)) / ((ma * ma + mb * mb + c1) * (va + vb + c2));
            // in an even area every place fits as well as the next: it tells nothing about motion
            if va < 20.0 {
                continue;
            }
            textured += 1;
            let sad = |dx: i32, dy: i32, best: f32| -> f32 {
                let mut s = 0.0;
                for y in 0..BLOCK {
                    for x in 0..BLOCK {
                        s += (at(&ga, bx + x, by + y) - at(&gb, bx + x + dx, by + y + dy)).abs();
                    }
                    if s >= best {
                        return f32::MAX;
                    }
                }
                s
            };
            let mut best = (sad(0, 0, f32::MAX), 0, 0);
            for dy in (-REACH).max(-by)..=REACH.min(h - BLOCK - by) {
                for dx in (-REACH).max(-bx)..=REACH.min(w - BLOCK - bx) {
                    // staying in place wins unless moving is clearly better: noise is no motion
                    let far = 16.0 + ((dx * dx + dy * dy) as f32).sqrt();
                    let s = sad(dx, dy, best.0 - far);
                    if s < f32::MAX && (dx, dy) != (0, 0) && s + far < best.0 {
                        best = (s + far, dx, dy);
                    }
                }
            }
            // found again: the rest is small against the texture of the block itself
            if best.0 as f64 / n <= (va.sqrt() * 0.5).max(4.0) {
                moves.push((best.1, best.2));
            }
        }
    }
    let len = |m: &(i32, i32)| ((m.0 * m.0 + m.1 * m.1) as f32).sqrt();
    let middle = |f: &dyn Fn(&(i32, i32)) -> i32| {
        let mut v: Vec<i32> = moves.iter().map(f).collect();
        v.sort_unstable();
        v.get(v.len() / 2).copied().unwrap_or(0) as f32 / w as f32
    };
    Compared {
        structure: (ssim / blocks.max(1) as f64).clamp(0.0, 1.0) as f32,
        color: (1.0 - 3.0 * diff).clamp(0.0, 1.0) as f32,
        found: if textured == 0 { 1.0 } else { moves.len() as f32 / textured as f32 },
        moving: moves.iter().filter(|m| len(m) >= 1.0).count() as f32 / blocks.max(1) as f32,
        distance: moves.iter().map(len).sum::<f32>() / moves.len().max(1) as f32 / w as f32,
        shift: (middle(&|m| m.0), middle(&|m| m.1)),
    }
}

pub fn compared_json(c: &Compared) -> Value {
    let r3 = |v: f32| (v as f64 * 1000.0).round() / 1000.0;
    // hardly anything found again: vectors of chance matches would only mislead
    let motion = if c.found < 0.5 {
        json!({ "known": false, "found_again": r3(c.found), "note": "Most of the first picture is not in the second: another shot, or moved too far to follow" })
    } else {
        let (x, y) = c.shift;
        let mut way = Vec::new();
        if y.abs() >= 0.005 && y.abs() * 2.0 > x.abs() {
            way.push(if y > 0.0 { "down" } else { "up" });
        }
        if x.abs() >= 0.005 && x.abs() * 2.0 > y.abs() {
            way.push(if x > 0.0 { "right" } else { "left" });
        }
        json!({
            "known": true, "amount": r3(c.distance), "moving_area": r3(c.moving), "found_again": r3(c.found),
            "shift": { "x": r3(x), "y": r3(y) }, "direction": if way.is_empty() { "none".into() } else { way.join("-") }
        })
    };
    json!({ "similarity": r3(c.similarity()), "structure": r3(c.structure), "color": r3(c.color), "motion": motion })
}

/// Lift a dark picture for looking: the shadows by `factor`, white stays white. `None`: as much as
/// this picture needs. Returns the factor used (1 = left as it is).
pub fn brighten(img: &mut RgbImage, factor: Option<f32>) -> f32 {
    const GOAL: f32 = 0.35;
    const MOST: f32 = 16.0;
    let table = |f: f32| -> [u8; 256] { std::array::from_fn(|i| ((1.0 - (1.0 - i as f32 / 255.0).powf(f)) * 255.0).round() as u8) };
    let f = factor.map(|f| f.clamp(1.0, MOST)).unwrap_or_else(|| {
        let mut f = 1.0f32;
        loop {
            let t = table(f);
            let px: Vec<u8> = img.as_raw().iter().map(|v| t[*v as usize]).collect();
            if f >= MOST || cl_analyze::light::brightness(&px) >= GOAL {
                break f;
            }
            f = (f * 1.25).min(MOST);
        }
    });
    if f > 1.0 {
        let t = table(f);
        for Rgb(c) in img.pixels_mut() {
            *c = c.map(|v| t[v as usize]);
        }
    }
    (f * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(v: f64) -> Time {
        Time::from_secs_f64(v)
    }

    /// Uneven pattern, moved by (dx, dy)
    fn pattern(dx: i32, dy: i32) -> RgbImage {
        RgbImage::from_fn(320, 180, |x, y| {
            let (x, y) = ((x as i32 - dx) as f32, (y as i32 - dy) as f32);
            let v = 128.0 + 60.0 * (x * 0.07).sin() * (y * 0.09).cos() + 50.0 * (x * 0.031 + y * 0.043).sin() + 15.0 * (x * 0.19 - y * 0.13).sin();
            Rgb([v as u8, (v * 0.8) as u8, 60])
        })
    }

    #[test]
    fn similarity_and_motion() {
        let a = pattern(0, 0);
        let same = compare(&a, &a);
        assert!(same.similarity() > 0.999 && same.distance == 0.0 && same.found > 0.99, "{same:?}");
        let v = compared_json(&compare(&a, &pattern(16, 0)));
        assert_eq!(v["motion"]["direction"], "right", "{v}");
        assert!((v["motion"]["shift"]["x"].as_f64().unwrap() - 0.05).abs() < 0.01, "{v}");
        assert_eq!(compared_json(&compare(&a, &pattern(0, -12)))["motion"]["direction"], "up");
        // another picture: not alike, and no made-up motion
        let other = RgbImage::from_fn(320, 180, |x, y| if (x / 23 + y / 17) % 2 == 0 { Rgb([250, 250, 250]) } else { Rgb([5, 5, 40]) });
        let v = compared_json(&compare(&a, &other));
        assert!(v["similarity"].as_f64().unwrap() < 0.4 && v["motion"]["known"] == false, "{v}");
        let flat = |c| RgbImage::from_pixel(320, 180, Rgb(c));
        assert!(compare(&flat([200, 20, 20]), &flat([20, 20, 200])).similarity() < 0.5);
        assert!(compare(&flat([0; 3]), &flat([255; 3])).similarity() < 0.05);
    }

    #[test]
    fn dark_pictures_are_lifted_and_bright_ones_left() {
        let mut dark = RgbImage::from_pixel(8, 8, Rgb([10, 12, 14]));
        let f = brighten(&mut dark, None);
        assert!(f > 5.0 && dark.get_pixel(0, 0)[1] > 80, "{f} {dark:?}");
        let mut bright = RgbImage::from_pixel(8, 8, Rgb([180, 180, 180]));
        assert!(brighten(&mut bright, None) == 1.0 && bright.get_pixel(0, 0)[0] == 180);
        let mut white = RgbImage::from_pixel(8, 8, Rgb([255, 20, 0]));
        assert!(brighten(&mut white, Some(3.0)) == 3.0);
        assert!(white.get_pixel(0, 0)[0] == 255 && white.get_pixel(0, 0)[1] > 50 && white.get_pixel(0, 0)[2] == 0);
    }

    #[test]
    fn the_strip_fills_the_axis_and_stays_between_cuts() {
        let p = Project::new("Strip");
        let cuts: Vec<Time> = (1..49).map(|i| t(i as f64 * 8.0 / 30.0)).collect();
        let end = t(49.0 * 8.0 / 30.0);
        for (from, to) in [(t(0.0), end), (t(1.013), t(9.77))] {
            let inside: Vec<Time> = cuts.iter().copied().filter(|c| *c > from && *c < to).collect();
            let s = strip(&p, (from, to), &inside, 1568, 130);
            assert!(s[0].x.0 == 0 && s[s.len() - 1].x.1 == 1568 && s.windows(2).all(|w| w[0].x.1 == w[1].x.0), "{s:?}");
            for shot in &s {
                assert!(!shot.dense && !inside.iter().any(|c| {
                    let x = ((*c - from).0 as f64 / (to - from).0 as f64 * 1568.0).round() as i32;
                    x > shot.x.0 + 6 && x < shot.x.1 - 6
                }), "{shot:?}");
            }
        }
        // a cut on every frame: fewer pictures than clips, and they say so
        let every: Vec<Time> = (1..300).map(|i| t(i as f64 / 30.0)).collect();
        let s = strip(&p, (t(0.0), t(10.0)), &every, 1568, 130);
        assert!(s.len() == 12 && s.iter().all(|s| s.dense), "{s:?}");
    }
}