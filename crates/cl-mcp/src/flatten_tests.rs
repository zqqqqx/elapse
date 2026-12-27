//! `flatten` with real files: the finished export before and after must be the same.

use super::*;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

const W: usize = 320;
const H: usize = 180;

fn s(x: f64) -> Time {
    Time::from_secs_f64(x)
}

fn ffmpeg(args: &[&str], out: &Path) {
    let o = cl_media::ffmpeg_command().unwrap().args(["-v", "error", "-y", "-nostdin"]).args(args).arg(out).output().unwrap();
    assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
}

struct Rig {
    s: McpServer,
    dir: tempfile::TempDir,
    /// Clips: the two on the main track, picture, text, music
    ids: [ClipId; 5],
}

/// Main track: two pieces of a video with sound, cut at 4 s, the second one with a colour change.
/// Above: a half-transparent picture 2.5–5.5 s and a text 3.5–6 s; music under all of it, 0–8 s.
fn rig(fps: Rational) -> Option<Rig> {
    if !cl_media::test_tools() {
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    let f = |n: &str| dir.path().join(n);
    let rate = format!("{}/{}", fps.num, fps.den);
    ffmpeg(
        &["-f", "lavfi", "-i", &format!("testsrc2=s={W}x{H}:r={rate}:d=10"), "-f", "lavfi", "-i", "aevalsrc='0.2*sin(2*PI*333*t)|0.1*sin(2*PI*250*t)':s=48000:d=10", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "8", "-pix_fmt", "yuv420p", "-c:a", "pcm_s16le"],
        &f("talk.mov"),
    );
    ffmpeg(&["-f", "lavfi", "-i", "color=c=0xc83c28:s=100x100:d=1", "-frames:v", "1"], &f("logo.png"));
    ffmpeg(&["-f", "lavfi", "-i", "sine=f=440:r=48000:d=8", "-ac", "2"], &f("music.wav"));
    let [talk, logo, music] = ["talk.mov", "logo.png", "music.wav"].map(|n| cl_media::probe(&f(n)).unwrap());
    let mut p = Project::new("Flat");
    (p.settings.width, p.settings.height, p.settings.fps) = (W as u32, H as u32, fps);
    let clip = |m: &MediaRef, a: Time, b: Time| Clip::new(ClipContent::Media { media: m.id, kind: m.kind }, a, b - a);
    let cut = s(4.0).snap_to_frame(fps);
    let end = s(8.0).snap_to_frame(fps);
    let (a, mut b) = (clip(&talk, Time::ZERO, cut), clip(&talk, cut, end));
    b.source_in = s(5.0).snap_to_frame(fps);
    b.fx.adjust.brightness = 0.1;
    let mut logo_clip = clip(&logo, s(2.5), s(5.5));
    (logo_clip.opacity, logo_clip.transform.x) = (0.5, 60.0);
    let text = Clip::new(ClipContent::Text(TextStyle { text: "Title".into(), size: 40.0, ..Default::default() }), s(3.5), s(2.5));
    let mut sound = clip(&music, Time::ZERO, end);
    sound.volume_db = -6.0;
    let ids = [a.id, b.id, logo_clip.id, text.id, sound.id];
    let track = |kind, main, clips| {
        let mut t = Track::new(kind);
        (t.main, t.clips) = (main, clips);
        t
    };
    p.timeline.tracks = vec![track(TrackKind::Video, true, vec![a, b]), track(TrackKind::Video, false, vec![logo_clip]), track(TrackKind::Text, false, vec![text]), track(TrackKind::Audio, false, vec![sound])];
    p.media.extend([talk, logo, music]);
    let mut srv = McpServer::new(Arc::new(Mutex::new(Document::new(p))), None);
    srv.generated = Some(dir.path().join("made"));
    Some(Rig { s: srv, dir, ids })
}

impl Rig {
    fn project(&self) -> Project {
        self.s.project()
    }
    /// Change the project behind the client's back
    fn edit(&self, f: impl FnOnce(&mut Project)) {
        let mut p = self.project();
        f(&mut p);
        *self.s.lock() = Document::new(p);
    }
    fn clip(&self, i: usize, f: impl FnOnce(&mut Clip)) {
        let id = self.ids[i];
        self.edit(|p| f(p.timeline.tracks.iter_mut().flat_map(|t| &mut t.clips).find(|c| c.id == id).unwrap()));
    }
    /// Files the tool has written and not taken away again
    fn made(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.dir.path().join("made")).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default()
    }
    /// Refused for the reason `why`, with nothing changed and nothing left on disk
    fn refuses(&self, args: Value, why: &str) {
        let (before, n) = (self.project(), self.made().len());
        let e = fails(&self.s, args);
        assert!(e.contains(why), "{e}");
        assert!(e.contains("Nothing was changed"), "{e}");
        assert!(self.project() == before && self.made().len() == n);
    }
}

fn raw(s: &McpServer, name: &str, args: Value) -> Value {
    s.handle(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}})).unwrap()["result"].clone()
}
fn answer(r: &Value) -> Value {
    serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap()
}
/// Waits for the job, if it became one
fn done(s: &McpServer, mut r: Value) -> Result<Value, String> {
    loop {
        if r["isError"] == true {
            return Err(r["content"][0]["text"].as_str().unwrap().to_string());
        }
        let v = answer(&r);
        if v["status"] != "running" {
            return Ok(v);
        }
        r = raw(s, "job_status", json!({"job_id": v["job_id"], "wait": 25}));
    }
}
fn flatten(s: &McpServer, args: Value) -> Value {
    done(s, raw(s, "flatten", args)).unwrap_or_else(|e| panic!("{e}"))
}
fn fails(s: &McpServer, args: Value) -> String {
    done(s, raw(s, "flatten", args)).unwrap_err()
}

/// Every frame (RGB) and every sample (left and right in turn) of the finished edit
fn finished(p: &Project, dir: &Path) -> (Vec<Vec<u8>>, Vec<i16>) {
    let out = dir.join("export.mov");
    let mut set = cl_export::ExportSettings::from_project(p);
    (set.format, set.codec) = (cl_export::Format::Mov, cl_export::Codec::ProRes);
    let fonts = picture::Fonts::new();
    let r = picture::resolver(&fonts);
    cl_export::render_missing_compounds(p, &r, &AtomicBool::new(false), None).unwrap();
    let job = cl_export::build(p, &set, &r, &out).unwrap();
    cl_export::run(&job, Arc::new(AtomicBool::new(false)), |_| {}).unwrap();
    decoded(&out)
}
fn decoded(f: &Path) -> (Vec<Vec<u8>>, Vec<i16>) {
    let read = |args: &[&str]| {
        let o = cl_media::ffmpeg_command().unwrap().args(["-v", "error", "-nostdin", "-i"]).arg(f).args(args).arg("-").output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o.stdout
    };
    let px = read(&["-map", "0:v", "-fps_mode", "passthrough", "-vf", "scale=in_color_matrix=bt709:in_range=tv:flags=accurate_rnd+full_chroma_int,format=rgb24", "-f", "rawvideo"]);
    let au = read(&["-map", "0:a?", "-f", "s16le", "-ac", "2", "-ar", "48000"]);
    (px.chunks_exact(W * H * 3).map(<[u8]>::to_vec).collect(), au.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect())
}

/// Same number of frames, each one the same picture; same length of the sound, the same level in
/// every 50 ms on both sides.
fn assert_same(a: &(Vec<Vec<u8>>, Vec<i16>), b: &(Vec<Vec<u8>>, Vec<i16>)) {
    assert_close(a, b, 0.5);
}
fn assert_close(a: &(Vec<Vec<u8>>, Vec<i16>), b: &(Vec<Vec<u8>>, Vec<i16>), most: f64) {
    assert_eq!(a.0.len(), b.0.len(), "frames");
    for (n, (x, y)) in a.0.iter().zip(&b.0).enumerate() {
        let mean = x.iter().zip(y).map(|(x, y)| x.abs_diff(*y) as f64).sum::<f64>() / x.len() as f64;
        // the neighbouring frame of the test picture is farther off than this (asserted by the caller)
        assert!(mean < most, "frame {n}: {mean:.2} levels off on average");
        // a wrong range or matrix shows in the average brightness first
        let light = |v: &[u8]| v.iter().map(|x| *x as f64).sum::<f64>() / v.len() as f64;
        assert!((light(x) - light(y)).abs() < 0.5, "frame {n}: brightness {:.2} and {:.2}", light(x), light(y));
    }
    assert_eq!(a.1.len(), b.1.len(), "samples");
    for side in 0..2 {
        let level = |v: &[i16]| (v.iter().skip(side).step_by(2).map(|x| (*x as f64).powi(2)).sum::<f64>() / (v.len() as f64 / 2.0)).sqrt();
        for (n, (x, y)) in a.1.chunks_exact(4800).zip(b.1.chunks_exact(4800)).enumerate() {
            let db = 20.0 * ((level(x) + 1.0) / (level(y) + 1.0)).log10();
            assert!(db.abs() < 0.1, "sound at {:.2} s, side {side}: {db:.2} dB off", n as f64 * 0.05);
        }
    }
}

/// Clips outside the range with their places
fn places(p: &Project) -> Vec<(TrackId, Time, Time, Time)> {
    p.timeline.tracks.iter().flat_map(|t| t.clips.iter().map(|c| (t.id, c.start, c.end(), c.source_in))).collect()
}

#[test]
fn the_finished_edit_stays_the_same() {
    // 29.97: frames lie beside whole µs
    for fps in [Rational::new(30, 1), Rational::new(30000, 1001)] {
        let Some(r) = rig(fps) else { return };
        let before = r.project();
        let was = finished(&before, r.dir.path());
        let step: f64 = was.0[90].iter().zip(&was.0[91]).map(|(x, y)| x.abs_diff(*y) as f64).sum::<f64>() / was.0[90].len() as f64;
        assert!(step > 1.0, "one frame off would not be noticed: {step:.2}");
        let steps = r.s.lock().undo_entries().len();

        let v = flatten(&r.s, json!({"from": 3.01, "to": 5.0}));
        let (a, b) = (s(3.01).snap_to_frame(fps), s(5.0).snap_to_frame(fps));
        let p = r.project();
        assert_eq!(r.s.lock().undo_entries().len(), steps + 1);
        assert_eq!(v["replaced_clips"], 5, "{v}");
        let (t, c) = p.find_clip(v["clip_id"].as_str().unwrap().parse().unwrap()).unwrap();
        assert!(t.main && c.start == a && c.end() == b && c.source_in == Time::ZERO, "{c:?}");
        // the rest: five clips cut off at the edges, to the µs
        let cut = s(4.0).snap_to_frame(fps);
        let end = s(8.0).snap_to_frame(fps);
        let spans = |i: usize| p.timeline.tracks[i].clips.iter().map(|c| (c.start, c.end())).collect::<Vec<_>>();
        assert_eq!(spans(0), [(Time::ZERO, a), (a, b), (b, end)]);
        assert_eq!(spans(1), [(s(2.5), a), (b, s(5.5))]);
        assert_eq!(spans(2), [(b, s(6.0))]);
        assert_eq!(spans(3), [(Time::ZERO, a), (b, end)]);
        assert!(p.settings == before.settings && before.media.iter().all(|m| p.media(m.id) == Some(m) && m.path.is_file()));
        assert_eq!(p.timeline.tracks[0].clips[2].source_in, s(5.0).snap_to_frame(fps) + (b - cut));

        // the file alone: whole length, every frame, tagged BT.709
        let file = PathBuf::from(v["path"].as_str().unwrap());
        assert!(file.starts_with(r.dir.path().join("made")) && r.made() == [file.clone()]);
        let frames = b.first_frame_from(fps) - a.first_frame_from(fps);
        assert_eq!(decoded(&file).0.len() as i64, frames);
        assert_eq!(p.media(v["media_id"].as_str().unwrap().parse().unwrap()).unwrap().fps, Some(fps));
        let o = cl_media::ffprobe_command().unwrap().args(["-v", "error", "-select_streams", "v", "-show_entries", "stream=color_space,color_transfer,color_primaries", "-of", "csv=p=0"]).arg(&file).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "bt709,bt709,bt709");

        assert_same(&was, &finished(&p, r.dir.path()));

        done(&r.s, raw(&r.s, "undo", json!({}))).unwrap();
        assert!(r.project() == before);
        done(&r.s, raw(&r.s, "redo", json!({}))).unwrap();
        assert!(r.project() == p && file.is_file(), "redo needs the file");
    }
}

#[test]
fn again_over_a_flattened_range_and_to_the_end() {
    let Some(r) = rig(Rational::new(30, 1)) else { return };
    let was = finished(&r.project(), r.dir.path());
    let first = flatten(&r.s, json!({"from": 3.0, "to": 5.0}));
    // over the edge of the first one, up to the end; the smaller file this time
    let second = flatten(&r.s, json!({"from": 2.0, "to": 99.0, "quality": "medium"}));
    assert_ne!(first["path"], second["path"]);
    assert_eq!(r.made().len(), 2);
    let p = r.project();
    assert_eq!((p.duration(), p.timeline.tracks[0].clips.len()), (s(8.0), 2));
    // twice through the codec, the second time with half the colour resolution
    assert_close(&was, &finished(&p, r.dir.path()), 2.0);
    // everything in one clip: the other tracks are gone, the main track stays
    flatten(&r.s, json!({"from": 0.0, "to": 8.0}));
    let p = r.project();
    assert_eq!(p.timeline.tracks.len(), 1);
    let now = finished(&p, r.dir.path());
    assert_eq!((was.0.len(), was.1.len()), (now.0.len(), now.1.len()));
}

/// The project ends between two frames, with a cut a µs beside one: no sliver, no shift, no new length.
#[test]
fn ends_and_cuts_beside_a_frame() {
    let Some(r) = rig(Rational::new(30, 1)) else { return };
    r.edit(|p| {
        let c = &mut p.timeline.tracks[0].clips;
        (c[0].duration, c[1].start) = (s(4.0) + Time(2), s(4.0) + Time(2));
        c[1].duration = Time(3_990_000);
        p.timeline.tracks[3].clips[0].duration = s(7.0);
    });
    let end = r.project().duration();
    let was = finished(&r.project(), r.dir.path());
    flatten(&r.s, json!({"from": 4.0, "to": 8.0}));
    let p = r.project();
    let t = &p.timeline.tracks[0].clips;
    assert!(t.len() == 2 && t[0].end() == t[1].start && t[1].end() == end, "{:?}", places(&p));
    let now = finished(&p, r.dir.path());
    assert_eq!(was.0.len(), now.0.len());
}

/// Volume of the main track and sound on one side only: neither is applied a second time.
#[test]
fn track_volume_and_sides_are_not_applied_twice() {
    let Some(r) = rig(Rational::new(30, 1)) else { return };
    r.edit(|p| {
        p.timeline.tracks[0].volume_db = -9.0;
        p.timeline.tracks[3].clips.clear();
        for c in &mut p.timeline.tracks[0].clips {
            c.audio.channels = Some(Channels::Stereo);
        }
    });
    // right side silent in the file itself
    let left = r.dir.path().join("left.mov");
    ffmpeg(&["-i", &r.dir.path().join("talk.mov").to_string_lossy(), "-c:v", "copy", "-af", "pan=stereo|c0=c0|c1=0*c1", "-c:a", "pcm_s16le"], &left);
    r.edit(|p| p.media[0].path = left);
    let was = finished(&r.project(), r.dir.path());
    let v = flatten(&r.s, json!({"from": 1.0, "to": 3.0}));
    let p = r.project();
    assert_eq!(p.find_clip(v["clip_id"].as_str().unwrap().parse().unwrap()).unwrap().1.volume_db, 9.0);
    let now = finished(&p, r.dir.path());
    assert!(now.1.iter().skip(1).step_by(2).all(|x| x.abs() <= 1), "the silent side stays silent");
    assert_same(&was, &now);
}

#[test]
fn hidden_muted_and_disabled_clips_stay() {
    let Some(r) = rig(Rational::new(30, 1)) else { return };
    r.clip(2, |c| c.disabled = true);
    r.edit(|p| {
        p.timeline.tracks[2].hidden = true;
        // neither seen nor heard: also its file does not matter, and it may be locked
        (p.timeline.tracks[3].muted, p.timeline.tracks[3].locked) = (true, true);
        p.media[2].path = "gone.wav".into();
        // seen, but silent
        p.timeline.tracks[0].muted = true;
    });
    let before = r.project();
    let v = flatten(&r.s, json!({"from": 3.0, "to": 5.0}));
    let p = r.project();
    for i in 1..4 {
        assert_eq!(p.timeline.tracks[i], before.timeline.tracks[i]);
    }
    let why: Vec<&str> = v["left_alone"].as_array().unwrap().iter().map(|x| x["why"].as_str().unwrap()).collect();
    assert_eq!(why, ["disabled", "track hidden", "track muted"], "{v}");
    assert!(v["note"].as_str().unwrap().contains("left_alone"));
    assert_eq!(v["not_included"].as_array().unwrap().len(), 2, "sound of both muted video clips: {v}");
    assert!(!p.media(v["media_id"].as_str().unwrap().parse().unwrap()).unwrap().has_audio, "nothing is heard");
}

#[test]
fn what_would_change_around_the_range_is_refused() {
    let Some(r) = rig(Rational::new(30, 1)) else { return };
    let range = json!({"from": 3.0, "to": 5.0});
    let clean = r.project();
    let reset = || *r.s.lock() = Document::new(clean.clone());

    r.refuses(json!({"from": 5.0, "to": 5.0}), "empty");
    r.refuses(json!({"from": 5.0, "to": 3.0}), "empty");
    r.refuses(json!({"from": 50.0, "to": 60.0}), "empty");
    assert!(fails(&r.s, json!({"from": 1.0})).contains("'to'"));
    assert!(fails(&r.s, json!({"from": 1.0, "to": 2.0, "quality": "best"})).contains("high or medium"));
    r.refuses(json!({"from": 3.0, "to": 5.0, "expected_revision": 77}), "changed since");

    r.edit(|p| p.timeline.tracks[2].locked = true);
    r.refuses(range.clone(), "locked track");
    reset();
    r.edit(|p| p.timeline.tracks[0].locked = true);
    r.refuses(range.clone(), "main track is locked");
    reset();
    r.edit(|p| p.timeline.tracks[0].muted = true);
    r.refuses(range.clone(), "main track is muted");
    reset();
    r.clip(1, |c| c.disabled = true);
    r.refuses(range.clone(), "disabled clip");
    reset();
    r.edit(|p| p.media[2].path = "gone.wav".into());
    r.refuses(range.clone(), "missing: gone.wav");
    reset();

    // edges through something that a split would change
    r.clip(4, |c| c.fade_in = s(3.5));
    r.refuses(range.clone(), "fading or moving in");
    reset();
    r.clip(3, |c| c.anim.outro = Some(AnimRef { id: "fade".into(), duration: s(1.5) }));
    r.refuses(json!({"from": 4.8, "to": 6.0}), "fading or moving out");
    reset();
    r.clip(1, |c| c.fx.speed_curve = Some("ramp-up".into()));
    r.refuses(range.clone(), "speed curve");
    reset();
    r.clip(0, |c| c.audio.reverb = 0.5);
    r.refuses(json!({"from": 4.1, "to": 6.0}), "reverb");
    r.refuses(json!({"from": 1.0, "to": 4.0}), "reverb");
    reset();

    // the magnet would close the gap in front
    r.edit(|p| {
        p.timeline.tracks[0].clips.truncate(1);
        p.timeline.tracks[0].clips[0].duration = s(2.0);
    });
    r.refuses(range, "gap from 2 to 3 s");
    // from the end of the main track on it fits
    flatten(&r.s, json!({"from": 2.0, "to": 5.0}));

    // nothing there at all
    reset();
    r.edit(|p| p.timeline.tracks.iter_mut().for_each(|t| t.clips.retain(|c| c.start >= s(3.0) && !t.main)));
    r.refuses(json!({"from": 0.0, "to": 3.0}), "Nothing is seen or heard");
}

/// Without the magnet gaps stay gaps, also in front of the range.
#[test]
fn gaps_stay_without_the_magnet() {
    let Some(r) = rig(Rational::new(30, 1)) else { return };
    r.edit(|p| {
        p.settings.main_track_magnet = false;
        p.timeline.tracks[0].clips[0].duration = s(2.0);
        p.timeline.tracks[0].clips[1].start = s(6.0);
        p.timeline.tracks[0].clips[1].duration = s(2.0);
    });
    let was = finished(&r.project(), r.dir.path());
    flatten(&r.s, json!({"from": 3.0, "to": 5.0}));
    let p = r.project();
    let spans: Vec<_> = p.timeline.tracks[0].clips.iter().map(|c| (c.start, c.end())).collect();
    assert_eq!(spans, [(Time::ZERO, s(2.0)), (s(3.0), s(5.0)), (s(6.0), s(8.0))]);
    assert_same(&was, &finished(&p, r.dir.path()));
}

#[test]
fn a_transition_is_taken_whole_or_left() {
    let Some(r) = rig(Rational::new(30, 1)) else { return };
    r.clip(0, |c| c.transition_out = Some(TransitionRef { id: "fade".into(), duration: s(1.0), ..tr() }));
    // 3.5–4.5 s
    for (from, to) in [(3.8, 6.0), (4.0, 6.0), (2.0, 4.0), (2.0, 4.2)] {
        r.refuses(json!({"from": from, "to": to}), "transition");
    }
    // it needs a second of the clip behind it
    r.refuses(json!({"from": 4.6, "to": 6.0}), "transition");
    let was = finished(&r.project(), r.dir.path());
    flatten(&r.s, json!({"from": 3.0, "to": 5.0}));
    assert_same(&was, &finished(&r.project(), r.dir.path()));
    done(&r.s, raw(&r.s, "undo", json!({}))).unwrap();
    // beside it: the transition stays
    flatten(&r.s, json!({"from": 5.0, "to": 6.0}));
    let p = r.project();
    assert!(p.find_clip(r.ids[0]).unwrap().1.transition_out.is_some());
    assert_same(&was, &finished(&p, r.dir.path()));
}
fn tr() -> TransitionRef {
    serde_json::from_value(json!({"id": "fade", "duration": 1_000_000})).unwrap()
}

/// A transition without a partner does not join the new clip.
#[test]
fn an_idle_transition_stays_idle() {
    let Some(r) = rig(Rational::new(30, 1)) else { return };
    r.edit(|p| {
        p.timeline.tracks[0].clips.truncate(1);
        p.timeline.tracks[0].clips[0].transition_out = Some(tr());
    });
    let was = finished(&r.project(), r.dir.path());
    flatten(&r.s, json!({"from": 4.0, "to": 8.0}));
    let p = r.project();
    assert!(p.timeline.tracks[0].clips[0].transition_out.is_none());
    assert_same(&was, &finished(&p, r.dir.path()));
}

#[test]
fn compound_clips_go_in_and_an_open_one_is_refused() {
    let Some(r) = rig(Rational::new(30, 1)) else { return };
    r.s.lock().apply(EditOp::CreateCompound { clips: vec![r.ids[2], r.ids[3]], name: "Titles".into() }, OpSource::Ui).unwrap();
    let was = finished(&r.project(), r.dir.path());
    let seq = r.project().sequences[0].id;
    assert!(r.s.lock().enter(seq));
    r.refuses(json!({"from": 0.0, "to": 1.0}), "compound clip is open");
    assert!(r.s.lock().leave());
    flatten(&r.s, json!({"from": 3.0, "to": 5.0}));
    assert_eq!(r.project().sequences.len(), 1);
    assert_same(&was, &finished(&r.project(), r.dir.path()));
}

/// Starts the job and changes something before it is done
fn meanwhile(r: &Rig, f: impl FnOnce(u64)) -> Result<Value, String> {
    let held = r.s.jobs.hold();
    let j = raw(&r.s, "flatten", json!({"from": 1.0, "to": 3.0, "wait": 0}));
    let v = answer(&j);
    assert_eq!(v["status"], "running", "{v}");
    f(v["job_id"].as_u64().unwrap());
    drop(held);
    done(&r.s, j)
}

#[test]
fn canceled_or_overtaken_nothing_is_left() {
    let Some(r) = rig(Rational::new(30, 1)) else { return };
    let before = r.project();
    let e = meanwhile(&r, |id| {
        raw(&r.s, "cancel_job", json!({"job_id": id}));
    });
    assert_eq!(e.unwrap_err(), "Canceled");
    assert!(r.project() == before && r.made().is_empty());

    // the user changes how something in the range looks or sounds: places alone would not tell
    let user = |op| {
        r.s.lock().apply(op, OpSource::Ui).unwrap();
    };
    let e = meanwhile(&r, |_| user(EditOp::SetVolume { clip: r.ids[4], volume_db: -20.0 })).unwrap_err();
    assert!(e.contains("changed in this range"), "{e}");
    assert!(r.made().is_empty() && r.project().find_clip(r.ids[0]).unwrap().1.duration == s(4.0));

    // another project opens
    let e = meanwhile(&r, |_| r.s.closed.store(true, Ordering::Relaxed)).unwrap_err();
    assert!(e.contains("changed in this range") && r.made().is_empty(), "{e}");
    r.s.closed.store(false, Ordering::Relaxed);

    // far away from it the user may go on; their step stays
    let far = Clip::new(ClipContent::Text(TextStyle { text: "Later".into(), ..Default::default() }), s(20.0), s(2.0));
    let id = far.id;
    meanwhile(&r, |_| user(EditOp::AddClip { track: None, clip: far })).unwrap();
    assert!(r.project().find_clip(id).is_some() && r.made().len() == 1);

    // the client's times are old once the user has moved something
    raw(&r.s, "list_timeline", json!({}));
    user(EditOp::MoveClip { clip: id, track: None, start: s(30.0) });
    assert!(fails(&r.s, json!({"from": 1.0, "to": 2.0})).contains("list_timeline"));
}

/// Large size and few seconds, as an agent would: the live display knows the place at once.
#[test]
fn shown_at_its_place_and_beside_the_media_without_a_folder() {
    let Some(mut r) = rig(Rational::new(30, 1)) else { return };
    r.s.generated = None;
    let v = flatten(&r.s, json!({"from": 1.0, "to": 2.0}));
    assert_eq!(Path::new(v["path"].as_str().unwrap()).parent(), Some(r.dir.path()));
    let e = r.s.activity.since(0);
    let e = e.iter().find(|e| e.kind == Kind::Edit).unwrap();
    assert_eq!(e.range, Some((s(1.0), s(2.0))));
}

/// Empty areas are black in the export, and what works on the colours below counts on that: an effect
/// element, a blend mode, a clip smaller than the picture. Both qualities.
#[test]
fn empty_areas_are_black_for_effects_and_blend_modes() {
    let Some(r) = rig(Rational::new(30, 1)) else { return };
    r.clip(0, |c| c.transform.scale = 0.5);
    r.edit(|p| {
        p.settings.main_track_magnet = false;
        // nothing below from 3 s on; the picture and the text still there
        p.timeline.tracks[0].clips[0].duration = s(3.0);
        p.timeline.tracks[0].clips.truncate(1);
    });
    let clean = r.project();
    let invert = |p: &mut Project| {
        let mut t = Track::new(TrackKind::Effect);
        t.clips.push(Clip::new(ClipContent::Effect(FxRef::new("invert")), s(1.0), s(4.0)));
        p.timeline.tracks.push(t);
    };
    let blend = |b: Blend| move |p: &mut Project| p.timeline.tracks[1].clips[0].fx.blend = b;
    let cases: [(&str, Box<dyn Fn(&mut Project)>); 5] = [
        ("scaled", Box::new(|_| {})),
        ("invert", Box::new(invert)),
        ("multiply", Box::new(blend(Blend::Multiply))),
        ("overlay", Box::new(blend(Blend::Overlay))),
        ("difference", Box::new(blend(Blend::Difference))),
    ];
    let mut bad = Vec::new();
    for (name, f) in &cases {
        *r.s.lock() = Document::new(clean.clone());
        r.edit(|p| f(p));
        let start = r.project();
        let was = finished(&start, r.dir.path());
        // half the colour resolution twice: more at the edges of the test picture
        for (quality, most) in [("high", 0.5), ("medium", 2.0)] {
            *r.s.lock() = Document::new(start.clone());
            flatten(&r.s, json!({"from": 2.0, "to": 4.0, "quality": quality}));
            let now = finished(&r.project(), r.dir.path());
            assert_eq!(was.0.len(), now.0.len());
            let off = was.0.iter().zip(&now.0).map(|(x, y)| x.iter().zip(y).map(|(x, y)| x.abs_diff(*y) as f64).sum::<f64>() / x.len() as f64).fold(0.0, f64::max);
            if off >= most {
                bad.push(format!("{name} {quality}: {off:.1} levels"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// Over 100 replaced clips are far more edits than the undo history has steps: still one step, and the
/// user's own steps before it stay.
#[test]
fn hundreds_of_clips_are_one_undo_step() {
    let Some(r) = rig(Rational::new(30, 1)) else { return };
    r.edit(|p| {
        let logo = p.media[1].clone();
        let clip = |i: i64, start: Time, len: Time| {
            let mut c = Clip::new(ClipContent::Media { media: logo.id, kind: logo.kind }, start, len);
            c.transform.x = i as f32;
            c
        };
        let frame = |n: i64| at_frame(n, Rational::new(30, 1));
        p.timeline.tracks.truncate(2);
        p.timeline.tracks[0].clips = (0..120).map(|i| clip(i, frame(i), frame(i + 1) - frame(i))).collect();
        p.timeline.tracks[1].clips = vec![clip(0, Time::ZERO, s(1.0))];
    });
    assert!(r.project().settings.main_track_magnet);
    let upper = r.project().timeline.tracks[1].clips[0].id;
    for i in 1..=5 {
        r.s.lock().apply(EditOp::SetVolume { clip: upper, volume_db: -(i as f32) }, OpSource::Ui).unwrap();
    }
    let (before, steps) = (r.project(), r.s.lock().undo_entries().len());
    assert_eq!(steps, 5);
    let v = flatten(&r.s, json!({"from": 0.0, "to": 4.0, "quality": "medium"}));
    assert_eq!(v["replaced_clips"], 121);
    let after = r.project();
    assert_eq!(after.timeline.tracks.iter().map(|t| t.clips.len()).collect::<Vec<_>>(), [1]);
    assert_eq!(r.s.lock().undo_entries().len(), steps + 1);
    done(&r.s, raw(&r.s, "undo", json!({}))).unwrap();
    let back = r.project();
    assert_eq!(back.timeline.tracks[0].clips.len(), 120);
    assert!(back == before && back.settings.main_track_magnet);
    assert_eq!(r.s.lock().undo_entries().len(), steps, "the steps before it are still there");
    done(&r.s, raw(&r.s, "redo", json!({}))).unwrap();
    assert!(r.project() == after);
}

/// What goes on over the whole clip starts anew in the part behind the range, what needs the frames or
/// the sound around the cut is another one beside it.
#[test]
fn what_runs_over_the_edge_is_refused() {
    let Some(r) = rig(Rational::new(30, 1)) else { return };
    let clean = r.project();
    let reset = || *r.s.lock() = Document::new(clean.clone());
    let (inside, start_only) = (json!({"from": 5.0, "to": 6.0}), json!({"from": 5.0, "to": 8.0}));
    let fx = |id: &'static str| move |c: &mut Clip| c.fx.effects = vec![FxRef::new(id)];

    // the loudness is measured over the whole clip
    r.clip(4, |c| c.audio.normalize = true);
    r.refuses(inside.clone(), "Normalize loudness");
    r.refuses(start_only.clone(), "Normalize loudness");
    reset();
    // the whole clip goes in, a silent one does not matter
    r.edit(|p| {
        p.timeline.tracks[3].clips[0].audio.normalize = true;
        p.timeline.tracks[3].muted = true;
    });
    flatten(&r.s, inside.clone());
    reset();

    // by the clip's time: only the part behind it would start again
    r.clip(1, fx("shake"));
    r.refuses(inside.clone(), "runs over time");
    let was = finished(&r.project(), r.dir.path());
    flatten(&r.s, start_only.clone());
    assert_same(&was, &finished(&r.project(), r.dir.path()));
    reset();
    // the frames before: Trails, and what looks at both sides
    let near: [fn(&mut Clip); 4] = [|c| c.fx.effects = vec![FxRef::new("echo")], |c| c.fx.deflicker = true, |c| c.fx.stabilize = 0.5, |c| (c.speed, c.fx.smooth_slowmo) = (0.5, true)];
    for f in near {
        r.clip(1, f);
        r.refuses(inside.clone(), "frames around");
        r.refuses(start_only.clone(), "frames around");
        reset();
    }
    // the same as elements on a track of their own
    for (id, why) in [("zoom-pulse", "runs over time"), ("echo", "frames around")] {
        r.edit(|p| {
            let mut t = Track::new(TrackKind::Effect);
            t.clips.push(Clip::new(ClipContent::Effect(FxRef::new(id)), Time::ZERO, s(8.0)));
            p.timeline.tracks.push(t);
        });
        r.refuses(inside.clone(), why);
        reset();
    }
    // plain ones are cut as before, also film grain (random anyway)
    for id in ["bw", "vignette", "grain"] {
        r.clip(1, fx(id));
        flatten(&r.s, inside.clone());
        reset();
    }

    // an animated image plays from its first frame
    let gif = r.dir.path().join("a.gif");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=100x100:r=10:d=1"], &gif);
    let m = cl_media::probe(&gif).unwrap();
    r.edit(|p| {
        p.timeline.tracks[1].clips[0] = Clip::new(ClipContent::Media { media: m.id, kind: m.kind }, Time::ZERO, s(8.0));
        p.media.push(m);
    });
    r.refuses(inside, "start again");
    flatten(&r.s, start_only);
}

/// Checked before the render: 100 hours fit on no disk here. Where the free space is not measured the
/// render starts, and canceling it leaves nothing behind either.
#[test]
fn no_space_is_told_before_the_render() {
    let Some(r) = rig(Rational::new(30, 1)) else { return };
    r.edit(|p| {
        (p.settings.width, p.settings.height) = (1920, 1080);
        p.timeline.tracks.truncate(2);
        p.timeline.tracks[0].clips.clear();
        p.timeline.tracks[1].clips[0].duration = s(360_000.0);
        p.settings.main_track_magnet = false;
    });
    let before = r.project();
    for quality in ["high", "medium"] {
        let start = |wait: u32| raw(&r.s, "flatten", json!({"from": 10.0, "to": 350_000.0, "quality": quality, "wait": wait}));
        let cancel = |j: &Value| raw(&r.s, "cancel_job", json!({"job_id": answer(j)["job_id"]}));
        // known shortcut in `cl_export::free_space`: it measures only on Windows
        #[cfg(windows)]
        {
            let j = start(20);
            if j["isError"] != true {
                cancel(&j);
                panic!("it renders: {j}");
            }
            let e = j["content"][0]["text"].as_str().unwrap();
            assert!(e.contains("Not enough free space") && e.contains("Nothing was changed"), "{e}");
            assert_eq!(e.contains("'medium'"), quality == "high", "{e}");
        }
        #[cfg(not(windows))]
        {
            let j = start(0);
            cancel(&j);
            assert_eq!(done(&r.s, j).unwrap_err(), "Canceled");
        }
    }
    assert!(r.project() == before && r.made().is_empty());
}

/// A render that breaks off (a source that can't be read; a full disk ends the same way) says why,
/// changes nothing and leaves no file.
#[test]
fn a_failed_render_changes_nothing() {
    let Some(r) = rig(Rational::new(30, 1)) else { return };
    std::fs::write(r.dir.path().join("talk.mov"), b"no video").unwrap();
    r.refuses(json!({"from": 1.0, "to": 3.0}), "FFmpeg");
}

/// Settings that only concern editing by hand do not touch the picture: the render counts.
#[test]
fn snapping_may_change_during_the_render() {
    let Some(r) = rig(Rational::new(30, 1)) else { return };
    let set = |f: fn(&mut ProjectSettings)| {
        let mut settings = r.project().settings;
        f(&mut settings);
        r.s.lock().apply(EditOp::SetSettings { settings }, OpSource::Ui).unwrap();
    };
    meanwhile(&r, |_| set(|x| (x.snapping, x.ripple_all_tracks) = (false, false))).unwrap();
    let now = r.project().settings;
    assert!(!now.snapping && !now.ripple_all_tracks && now.main_track_magnet, "the user's choice stays");
    // the size of the picture does
    let e = meanwhile(&r, |_| set(|x| x.width = 640)).unwrap_err();
    assert!(e.contains("changed in this range"), "{e}");
}

/// The advice for a gap works when followed: 'to' for one behind the range, 'from' for one before it.
#[test]
fn advice_for_gaps_can_be_followed() {
    let Some(r) = rig(Rational::new(30, 1)) else { return };
    r.edit(|p| (p.timeline.tracks[0].clips[0].duration, p.timeline.tracks[0].clips[1].start, p.timeline.tracks[0].clips[1].duration) = (s(3.0), s(6.0), s(2.0)));
    let clean = r.project();
    let e = fails(&r.s, json!({"from": 2.0, "to": 5.0}));
    assert!(e.contains("gap from 5 to 6 s") && e.contains("'to' from 6 s on") && !e.contains("'from'"), "{e}");
    flatten(&r.s, json!({"from": 2.0, "to": 6.0}));
    *r.s.lock() = Document::new(clean.clone());
    let e = fails(&r.s, json!({"from": 4.0, "to": 7.0}));
    assert!(e.contains("gap from 3 to 4 s") && e.contains("'from' up to 3 s") && !e.contains("'to'"), "{e}");
    flatten(&r.s, json!({"from": 3.0, "to": 7.0}));
    // one that does not touch the range: no edge helps
    *r.s.lock() = Document::new(clean);
    r.edit(|p| p.timeline.tracks[0].clips[1].duration = s(3.0));
    let e = fails(&r.s, json!({"from": 1.0, "to": 2.0}));
    assert!(e.contains("gap from 3 to 6 s") && !e.contains("'from'") && e.contains("'to' from 6 s on"), "{e}");
}

/// A render that the end of the app cut off leaves its half file: gone with the next one, others stay.
#[test]
fn half_files_of_an_earlier_run_are_removed() {
    let Some(r) = rig(Rational::new(30, 1)) else { return };
    let dir = r.dir.path().join("made");
    std::fs::create_dir_all(&dir).unwrap();
    let file = |name: &str, old: bool| {
        let f = std::fs::File::create(dir.join(name)).unwrap();
        if old {
            f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 86_400)).unwrap();
        }
    };
    file("Flattened 1.00-2.00 0123456789ab.part.mov", true);
    let stay = [
        // may belong to a second window that is rendering
        ("Flattened 1.00-2.00 ba9876543210.part.mov", false),
        // finished: projects use it
        ("Flattened 1.00-2.00 0123456789ab.mov", true),
        // not ours
        ("Flattened talk.part.mov", true),
        ("Holiday 1.00-2.00 0123456789ab.part.mov", true),
        ("Flattened 1.00-2.00 0123456789ab.part.mp4", true),
    ];
    stay.iter().for_each(|(n, old)| file(n, *old));
    let v = flatten(&r.s, json!({"from": 1.0, "to": 2.0}));
    let mut left: Vec<String> = r.made().iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    let mut want: Vec<String> = stay.iter().map(|x| x.0.to_string()).chain([Path::new(v["path"].as_str().unwrap()).file_name().unwrap().to_string_lossy().into_owned()]).collect();
    left.sort();
    want.sort();
    assert_eq!(left, want);
}
