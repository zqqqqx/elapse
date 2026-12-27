//! Detect scene changes (FFmpeg scene score per frame).

use std::collections::VecDeque;
use std::io::Read;
use std::path::Path;
use std::process::Stdio;

/// Two scene changes are at least this far apart (s); the first and last bit of the range of this
/// length is left out, a piece that short would only flash.
pub const MIN_GAP: f64 = 0.1;
/// Frames on each side a cut is compared with, and how far away (s) they may be
const AROUND: usize = 4;
const NEAR: f64 = 0.17;
/// Size of the grey pictures in which movement is looked for, and how far it is looked for
const SMALL: (usize, usize) = (96, 54);
const REACH: (i32, i32) = (20, 12);
/// Frames looked back for the picture before a flash (0.1 s at 60 fps)
const BACK: usize = 7;

/// Score from which a change counts by itself, and the lower one from which it counts if it stands
/// out clearly from the frames around it. Cuts between similar pictures (same place, same light)
/// score only 0.05–0.2, no more than fast motion does: one fixed limit missed most of them.
pub fn limits(sensitivity: f32) -> (f32, f32) {
    let s = sensitivity.clamp(0.0, 1.0);
    ((0.55 - 0.45 * s).max(0.05), 0.25 * 0.12f32.powf(s))
}

/// What is known of a frame that differs from the one before it
#[derive(Debug, Clone, Copy, Default)]
struct Frame {
    t: f64,
    score: f32,
    /// Difference to the frame before (levels)
    step: f32,
    /// Its score among all frames, if repeated ones were left out just before it
    still: Option<f32>,
    /// The same picture as before, only moved
    moved: bool,
    /// The picture of this many frames ago is back
    back: usize,
}

/// Times (s, relative to `start`) with a scene change, also between similar pictures and close
/// together. `sensitivity` 0…1 (higher = more cuts).
pub fn detect(path: &Path, start: f64, dur: f64, sensitivity: f32) -> Result<Vec<f64>, String> {
    let mut times = pick(&frames(path, start, dur, false)?, sensitivity, true);
    times.retain(|t| *t > MIN_GAP && *t < dur - MIN_GAP);
    Ok(times)
}

/// Only what is a scene change beyond doubt, at least 0.3 s apart: for splitting a clip without
/// asking, where a fast swing of the camera must not chop up the shot.
pub fn detect_sure(path: &Path, start: f64, dur: f64, sensitivity: f32) -> Result<Vec<f64>, String> {
    let mut times = pick(&frames(path, start, dur, true)?, sensitivity, false);
    times.retain(|t| *t > 0.2 && *t < dur - 0.2);
    times.dedup_by(|a, b| *a - *b < 0.3);
    Ok(times)
}

/// The frames of the range; without `repeats` only those that differ from the one before
fn frames(path: &Path, start: f64, dur: f64, repeats: bool) -> Result<Vec<Frame>, String> {
    let (w, h) = SMALL;
    // repeated frames (24 pictures a second in a file with 30 or 60): next to one of them every step of
    // a steady pan looks like a jump. At most 2 in a row, a picture that stands still must stay: the
    // score compares with the change before, and between stills there would be nothing but cuts.
    // The score among all frames is printed first, by another filter.
    let score = "select='gte(scene\\,0)',metadata=print,";
    let skip = if repeats { String::new() } else { format!("mpdecimate=max=2,{score}") };
    let mut child = cl_media::ffmpeg_command()
        .map_err(|e| e.to_string())?
        .args(["-hide_banner", "-nostats", "-v", "level+info", "-nostdin", "-ss", &format!("{start:.6}"), "-t", &format!("{dur:.6}")])
        .arg("-i")
        .arg(path)
        // `select` lets every frame pass and only works out its score
        .args(["-an", "-vf", &format!("scale=320:-2,{score}{skip}scale={w}:{h}:flags=area,format=gray")])
        .args(["-fps_mode", "passthrough", "-f", "rawvideo", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut out = child.stdout.take().ok_or("no output")?;
    let mut log = child.stderr.take().ok_or("no output")?;
    // read alongside: a full buffer would stall FFmpeg
    let log = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = log.read_to_end(&mut s);
        String::from_utf8_lossy(&s).into_owned()
    });
    let (mut seen, mut last) = (Vec::new(), VecDeque::<Vec<u8>>::new());
    let mut buf = vec![0u8; w * h];
    while out.read_exact(&mut buf).is_ok() {
        let mut f = Frame::default();
        if let Some(before) = last.front() {
            let d = apart(before, &buf, (0, 0));
            // steady motion is no cut, and the sure ones (with `repeats`) don't ask for it
            if d >= 1.5 && !repeats && seen.last().is_none_or(|l: &Frame| (d - l.step).abs() >= 1.0) {
                f.moved = moved(before, &buf, d);
            }
            if d >= 1.5 {
                f.back = last.iter().enumerate().skip(1).find(|(k, p)| {
                    // the same picture, not just one less different than the flash (black between two
                    // shots): only as far off as the motion before it explains
                    let motion = seen.len().checked_sub(k + 1).map_or(0.0, |i| seen[i].step);
                    apart(p, &buf, (0, 0)) < (0.5 * d).min(10.0).min(3.0 + (k + 1) as f32 * motion)
                }).map_or(0, |(k, _)| k + 1);
            }
            f.step = d;
        }
        seen.push(f);
        last.push_front(buf.clone());
        last.truncate(BACK);
    }
    let ok = child.wait().map_err(|e| e.to_string())?.success();
    let log = log.join().unwrap_or_default();
    // a missing or broken file looked like one without any scene change
    if !ok {
        let e: Vec<&str> = log.lines().filter(|l| l.contains("[error]") || l.contains("[fatal]")).collect();
        return Err(if e.is_empty() { format!("{} can't be read", path.display()) } else { e.join("\n") });
    }
    let value = |l: &str, key: &str| l.split(key).nth(1)?.split_whitespace().next()?.parse::<f64>().ok();
    // (time, score) as one of the filters printed them
    let printed = |filter: &str| {
        let mut v: Vec<(f64, f32)> = Vec::new();
        for l in log.lines().filter(|l| l.contains(filter)) {
            if let Some(t) = value(l, "pts_time:") {
                v.push((t, 0.0));
            } else if let (Some(s), Some(f)) = (value(l, "scene_score="), v.last_mut()) {
                f.1 = s as f32;
            }
        }
        v
    };
    let all = printed("Parsed_metadata_2 ");
    let left = if repeats { all.clone() } else { printed("Parsed_metadata_5 ") };
    seen.truncate(left.len());
    let mut at = 0;
    for (f, (t, score)) in seen.iter_mut().zip(left) {
        (f.t, f.score) = (t, score);
        let before = at;
        while all.get(at).is_some_and(|a| a.0 < t) {
            at += 1;
        }
        f.still = all.get(at).filter(|_| at > before).map(|a| a.1);
        at += 1;
    }
    Ok(seen)
}

/// Mean difference of two grey pictures (levels), the first one moved by (dx, dy)
fn apart(a: &[u8], b: &[u8], (dx, dy): (i32, i32)) -> f32 {
    let (w, h) = (SMALL.0 as i32, SMALL.1 as i32);
    let (x0, x1) = (dx.max(0), w + dx.min(0));
    let mut sum = 0u32;
    for y in dy.max(0)..h + dy.min(0) {
        let row = |p: i32, x: i32| (p * w + x) as usize;
        let (ra, rb) = (&a[row(y - dy, x0 - dx)..row(y - dy, x1 - dx)], &b[row(y, x0)..row(y, x1)]);
        sum += ra.iter().zip(rb).map(|(p, q)| p.abs_diff(*q) as u32).sum::<u32>();
    }
    sum as f32 / ((x1 - x0) * (h - dy.abs())).max(1) as f32
}

/// Does moving the whole picture explain most of the difference `d`? Then the camera jolted or a page
/// was scrolled.
fn moved(a: &[u8], b: &[u8], d: f32) -> bool {
    (-REACH.1..=REACH.1).any(|dy| (-REACH.0..=REACH.0).any(|dx| apart(a, b, (dx, dy)) < 0.5 * d))
}

/// Scene changes among `frames`; `fine`: also those that only stand out from the frames around them
fn pick(frames: &[Frame], sensitivity: f32, fine: bool) -> Vec<f64> {
    let (sure, low) = limits(sensitivity);
    // a picture that is back after a moment: neither its leaving nor its return is a new scene
    let mut flash = vec![false; frames.len()];
    for (j, f) in frames.iter().enumerate().filter(|(j, f)| f.back > 1 && f.back <= *j) {
        let i = j + 1 - f.back;
        if f.t - frames[i].t < MIN_GAP - 1e-6 {
            (flash[i], flash[j]) = (true, true);
        }
    }
    let mut out: Vec<f64> = Vec::new();
    for (i, f) in frames.iter().enumerate().filter(|(i, _)| !flash[*i]) {
        let t = f.t;
        // without the repeated frames the ones next to it can lie farther away, behind other cuts
        let near = (i.saturating_sub(AROUND)..(i + AROUND + 1).min(frames.len())).filter(|k| *k != i && (k.abs_diff(i) == 1 || (frames[*k].t - t).abs() < NEAR));
        let near: Vec<&Frame> = near.map(|k| &frames[k]).collect();
        // mean of the others without the largest: that may be the next cut
        let rest = |of: fn(&Frame) -> f32| {
            let (sum, most) = near.iter().fold((0.0, 0.0f32), |(s, m), n| (s + of(n), m.max(of(n))));
            (sum - most) / (near.len().max(2) - 1) as f32
        };
        // the picture stood still before this frame: compared with that, not with the cut before it.
        // Not if all frames around change as much, that is motion with repeated frames.
        let s = f.still.filter(|_| fine && f.step >= 4.0 * rest(|n| n.step)).map_or(f.score, |r| r.max(f.score));
        let stands_out = fine && s >= low && s >= 4.0 * rest(|n| n.score) && !f.moved;
        if (s > sure || stands_out) && out.last().is_none_or(|l| t - l >= MIN_GAP - 1e-6) {
            out.push(t);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_hard_cuts() {
        if !cl_media::test_tools() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let v = dir.path().join("cuts.mp4");
        // three scenes: red (0–1 s), test image (1–2 s), blue (2–3 s)
        let st = cl_media::ffmpeg_command()
            .unwrap()
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=red:s=320x180:r=25:d=1",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=320x180:r=25:d=1",
                "-f",
                "lavfi",
                "-i",
                "color=blue:s=320x180:r=25:d=1",
            ])
            .args([
                "-filter_complex",
                "[0][1][2]concat=n=3:v=1[v]",
                "-map",
                "[v]",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&v)
            .status()
            .unwrap();
        assert!(st.success());
        let t = detect(&v, 0.0, 3.0, 0.5).unwrap();
        assert_eq!(t.len(), 2, "{t:?}");
        assert!(
            (t[0] - 1.0).abs() < 0.08 && (t[1] - 2.0).abs() < 0.08,
            "{t:?}"
        );
    }

    /// Bug: of a video with a cut each 0.27 s every second one was dropped (minimum distance 0.3 s),
    /// and cuts between similar pictures were never found (one fixed limit, far above their score).
    #[test]
    fn finds_dense_cuts_between_similar_pictures() {
        if !cl_media::test_tools() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let (raw, v) = (dir.path().join("f.rgb"), dir.path().join("dense.mp4"));
        // 48 cuts, 8 frames apart, between greys only 30 levels apart
        let px: Vec<u8> = (0..49 * 8).flat_map(|k| vec![[90u8, 120, 150][k / 8 % 3]; 160 * 90 * 3]).collect();
        std::fs::write(&raw, px).unwrap();
        let st = cl_media::ffmpeg_command().unwrap().args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", "160x90", "-r", "30", "-i"]).arg(&raw).args(["-pix_fmt", "yuv420p"]).arg(&v).status().unwrap();
        assert!(st.success());
        let t = detect(&v, 0.0, 49.0 * 8.0 / 30.0, 0.5).unwrap();
        assert_eq!(t.len(), 48, "{t:?}");
        assert!(t.iter().enumerate().all(|(i, t)| (t - (i + 1) as f64 * 8.0 / 30.0).abs() < 0.02), "{t:?}");
        // without asking a clip is split only at the big steps, from 150 back to 90
        let t = detect_sure(&v, 0.0, 49.0 * 8.0 / 30.0, 0.5).unwrap();
        assert!(t.len() == 16 && t.iter().enumerate().all(|(i, t)| (t - (i + 1) as f64 * 0.8).abs() < 0.02), "{t:?}");
    }

    /// Steady motion scores high all the time, but no frame of it stands out.
    #[test]
    fn motion_is_no_cut() {
        let s: Vec<Frame> = (0..60).map(|k| Frame { t: k as f64 / 30.0, score: 0.1 + 0.03 * (k % 3) as f32, ..Default::default() }).collect();
        assert!(pick(&s, 0.5, true).is_empty());
    }

    /// Bug: a file FFmpeg cannot read gave an empty list, as if it had no scene changes.
    #[test]
    fn a_missing_file_is_an_error() {
        if cl_media::test_tools() {
            assert!(detect(Path::new("no-such-file.mp4"), 0.0, 1.0, 0.5).is_err());
        }
    }

    /// `secs` of grey video 640x360 out of an uneven still of 1280x720 (soft spots, as in a photo):
    /// `filter` makes the frames of it
    fn shot(dir: &Path, name: &str, rate: u32, secs: f64, filter: &str) -> std::path::PathBuf {
        let still = dir.join("still.pgm");
        if !still.is_file() {
            // smooth noise in three sizes
            let hash = |x: usize, y: usize, k: usize| ((x * 73 + y * 179 + k * 283 + x * y * 31).wrapping_mul(2654435761) >> 7) % 256;
            let soft = |x: usize, y: usize, size: usize| {
                let (i, j, u, v) = (x / size, y / size, (x % size) as f64 / size as f64, (y % size) as f64 / size as f64);
                let h = |a, b| hash(a, b, size) as f64;
                (h(i, j) * (1.0 - u) + h(i + 1, j) * u) * (1.0 - v) + (h(i, j + 1) * (1.0 - u) + h(i + 1, j + 1) * u) * v
            };
            let mut px = b"P5 1280 720 255\n".to_vec();
            px.extend((0..1280 * 720).map(|i| (0.4 * soft(i % 1280, i / 1280, 97) + 0.35 * soft(i % 1280, i / 1280, 29) + 0.25 * soft(i % 1280, i / 1280, 11)) as u8));
            std::fs::write(&still, px).unwrap();
        }
        let out = dir.join(name);
        let st = cl_media::ffmpeg_command()
            .unwrap()
            .args(["-v", "error", "-y", "-loop", "1", "-framerate", &rate.to_string(), "-t", &secs.to_string(), "-i"])
            .arg(&still)
            .args(["-vf", filter, "-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-pix_fmt", "yuv420p"])
            .arg(&out)
            .status()
            .unwrap();
        assert!(st.success(), "{name}");
        out
    }

    /// Bug: in a pan with repeated frames (24 pictures a second in a file with 30) every step after a
    /// repeat counted as a cut, and so did a jolt of the hand and each step of a scrolled page.
    #[test]
    fn motion_fades_and_flashes_are_no_cuts() {
        if !cl_media::test_tools() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let pan = |px: u32| format!("crop=640:360:x='{px}*n':y=200");
        let jolt = "crop=640:360:x='300+11*sin(n*0.9)+7*sin(n*2.3)+30*gte(mod(n\\,50)\\,47)':y='150+9*sin(n*1.1)+5*sin(n*2.7)'";
        let white = "drawbox=c=white:t=fill:enable='eq(n,40)+between(n,70,71)'";
        let cases = [
            ("24in30", 24, format!("{},fps=30", pan(5))),
            ("slow24in30", 24, format!("{},fps=30", pan(2))),
            ("25in30", 25, format!("{},fps=30", pan(5))),
            ("24in60", 24, format!("{},fps=60", pan(5))),
            // no shift of the whole picture explains a zoom
            ("zoom24in30", 24, "scale=w='2*trunc((700+14*n)/2)':h='2*trunc((394+8*n)/2)':eval=frame,crop=640:360,fps=30".into()),
            ("shake", 30, jolt.into()),
            ("shake24in30", 24, format!("{jolt},fps=30")),
            // jumps of 40 lines with pauses, then smooth
            ("scroll", 30, "crop=640:360:x=0:y='40*floor(n/25)+min(150\\,8*max(0\\,n-90))'".into()),
            ("fade", 30, "crop=640:360,fade=out:st=1:d=0.6,fade=in:st=1.8:d=0.6:enable='gte(t,1.7)'".into()),
            ("flash", 30, format!("crop=640:360,{white}")),
            // somebody moves in front of a still wall
            ("talk", 30, "split[a][b];[a]crop=640:360[w];[b]crop=200:260:600:300,eq=brightness=0.15[p];[w][p]overlay=x='220+14*sin(n*0.31)':y='100+9*sin(n*0.47)'".into()),
        ];
        for (name, rate, filter) in cases {
            let v = shot(dir.path(), &format!("{name}.mp4"), rate, 4.0, &filter);
            assert_eq!(detect(&v, 0.0, 4.0, 0.5).unwrap(), [0.0; 0], "{name}");
            assert_eq!(detect_sure(&v, 0.0, 4.0, 0.5).unwrap(), [0.0; 0], "{name}");
        }
        // cuts within such a pan are still found: to another place, and to the same one mirrored
        let v = shot(dir.path(), "cuts.mp4", 24, 4.0, "crop=640:360:x='3*n+300*mod(floor(t)\\,2)':y='100+200*mod(floor(t)\\,2)',hflip=enable='gte(t,3)',fps=30");
        let t = detect(&v, 0.0, 4.0, 0.5).unwrap();
        assert!(t.len() == 3 && t.iter().zip([1.0, 2.0, 3.0]).all(|(a, b)| (a - b).abs() < 0.05), "{t:?}");
    }

    /// Cuts between stills: without the repeated frames only the cuts would be left, all alike.
    #[test]
    fn a_slide_show_is_found() {
        if !cl_media::test_tools() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let v = shot(dir.path(), "slides.mp4", 30, 4.0, "crop=640:360:x='600*mod(floor(n/20)*7\\,5)/5':y='300*mod(floor(n/20)*3\\,4)/4'");
        let t = detect(&v, 0.0, 4.0, 0.5).unwrap();
        assert!(t.len() == 5 && t.iter().enumerate().all(|(i, t)| (t - (i + 1) as f64 * 20.0 / 30.0).abs() < 0.02), "{t:?}");
    }

    /// Bug: one or two black frames between two shots counted as a flash, although another picture
    /// came back, and the scene change was lost.
    #[test]
    fn black_frames_between_two_shots_are_a_cut() {
        if !cl_media::test_tools() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let v = shot(dir.path(), "black.mp4", 30, 4.0, "crop=640:360:x='600*between(n,41,81)':y='300*between(n,41,81)',drawbox=c=black:t=fill:enable='eq(n,40)+between(n,80,81)'");
        let t = detect(&v, 0.0, 4.0, 0.5).unwrap();
        assert!(t.len() == 2 && t.iter().zip([40.0, 80.0]).all(|(a, b)| (a - b / 30.0).abs() < 0.02), "{t:?}");
    }

    /// Bug: of two cuts close together between similar pictures each one hid the other.
    #[test]
    fn two_close_cuts_do_not_hide_each_other() {
        if !cl_media::test_tools() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        // the picture between two cuts stays for 4 frames, then for 3
        let v = shot(dir.path(), "close.mp4", 30, 4.0, "crop=640:360:x='600*between(n,30,33)+300*gte(n,34)+300*between(n,80,82)-300*gte(n,83)':y='300*between(n,30,33)+300*between(n,80,82)'");
        let t = detect(&v, 0.0, 4.0, 0.5).unwrap();
        assert!(t.len() == 4 && t.iter().zip([30.0, 34.0, 80.0, 83.0]).all(|(a, b)| (a - b / 30.0).abs() < 0.02), "{t:?}");
    }
}
