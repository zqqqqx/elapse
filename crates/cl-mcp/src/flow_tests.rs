//! The way a client edits, with real files: perceive, cut, check, export.

use crate::*;
use cl_analyze::asr::Word;
use std::path::Path;

/// 6 s with tone 0–2 s, only room noise 2–3.5 s, tone 3.5–6 s; picture red, from 3 s on blue
fn sample(dir: &Path) -> PathBuf {
    let f = dir.join("talk.mp4");
    let ok = cl_media::ffmpeg_command()
        .unwrap()
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "color=red:s=320x180:r=30:d=3[a];color=blue:s=320x180:r=30:d=3[b];[a][b]concat=n=2"])
        .args(["-f", "lavfi", "-i", "aevalsrc='0.4*sin(2*PI*333*t)*(lt(t,2)+gt(t,3.5))+0.002*(random(0)-0.5)':s=48000:d=6"])
        .args(["-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"])
        .arg(&f)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    f
}

struct Rig {
    s: McpServer,
    dir: tempfile::TempDir,
    file: PathBuf,
}

/// Server with the sample on the main track; `None` without FFmpeg
fn rig() -> Option<Rig> {
    if !cl_media::test_tools() {
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    let file = sample(dir.path());
    let s = McpServer::new(Arc::new(Mutex::new(Document::new(Project::new("Flow")))), None);
    let m = ok(&s, "import_media", json!({ "path": file }));
    ok(&s, "set_format", json!({"width":320,"height":180,"fps":"30"}));
    ok(&s, "add_media_clip", json!({ "media_id": m["media_id"] }));
    Some(Rig { s, dir, file })
}

fn raw(s: &McpServer, name: &str, args: Value) -> Value {
    s.handle(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}})).unwrap()["result"].clone()
}
/// Result of a call that must work, waited for if it became a job
fn ok(s: &McpServer, name: &str, args: Value) -> Value {
    let mut r = raw(s, name, args);
    loop {
        assert_eq!(r["isError"], false, "{name}: {r}");
        let v: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
        if v["status"] != "running" {
            return v;
        }
        r = raw(s, "job_status", json!({"job_id": v["job_id"]}));
    }
}
/// Number of the job if the answer says it still runs
fn running(r: &Value) -> Option<Value> {
    let v: Value = serde_json::from_str(r["content"][0]["text"].as_str()?).ok()?;
    (v["status"] == "running").then(|| v["job_id"].clone())
}
/// The final answer, also an error: asks for the job as long as it runs (one call waits 25 s at
/// most, a busy machine needs longer). Until then no picture may come.
fn finished(s: &McpServer, mut r: Value) -> Value {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(300);
    while let Some(id) = running(&r) {
        assert!(r["content"].as_array().unwrap().iter().all(|c| c["type"] == "text"), "{r}");
        assert!(std::time::Instant::now() < until, "still running: {r}");
        r = raw(s, "job_status", json!({"job_id": id, "wait": 25}));
    }
    r
}
fn fails(s: &McpServer, name: &str, args: Value) -> String {
    let r = raw(s, name, args);
    assert_eq!(r["isError"], true, "{name}: {r}");
    r["content"][0]["text"].as_str().unwrap().to_string()
}
fn duration(s: &McpServer) -> f64 {
    s.doc.lock().unwrap().project().duration().as_secs_f64()
}
fn w(a: f64, b: f64, t: &str) -> Word {
    Word { start: a, end: b, text: t.into() }
}

#[test]
fn pauses_go_in_one_step_and_the_cut_is_clean() {
    let Some(r) = rig() else { return };
    let s = &r.s;
    let p = ok(s, "find_pauses", json!({}));
    let list = p["pauses"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{p}");
    let (a, b) = (list[0]["from"].as_f64().unwrap(), list[0]["to"].as_f64().unwrap());
    assert!((a - 2.12).abs() < 0.05 && (b - 3.38).abs() < 0.05, "{p}");
    let steps = s.doc.lock().unwrap().undo_entries().len();
    // dry run: only numbers
    let d = ok(s, "cut_ranges", json!({"ranges": list, "dry_run": true}));
    assert_eq!(d["dry_run"], true);
    assert_eq!(s.doc.lock().unwrap().undo_entries().len(), steps);
    let c = ok(s, "cut_ranges", json!({"ranges": list}));
    assert_eq!(s.doc.lock().unwrap().undo_entries().len(), steps + 1);
    assert_eq!(s.doc.lock().unwrap().undo_entries().last().unwrap().label, "Remove range");
    assert!((duration(s) - 4.74).abs() < 0.08, "{c}");
    assert_eq!(c["project_duration"].as_f64().unwrap(), duration(s));
    // on a frame, with fades on both sides
    {
        let d = s.doc.lock().unwrap();
        let t = &d.project().timeline.tracks[0];
        assert_eq!(t.clips.len(), 2);
        let f = t.clips[1].start.as_secs_f64() * 30.0;
        assert!((f - f.round()).abs() < 1e-3, "{f}");
        assert!(t.clips[0].fade_out.0 == 15_000 && t.clips[1].fade_in.0 == 15_000 && t.clips[0].fade_in.0 == 0);
    }
    let k = ok(s, "check_cuts", json!({}));
    assert!(k["checked"] == 1 && k["with_problems"] == 0, "{k}");
    ok(s, "undo", json!({}));
    assert!((duration(s) - 6.0).abs() < 0.05);
}

#[test]
fn a_hard_cut_in_the_tone_is_reported() {
    let Some(r) = rig() else { return };
    let s = &r.s;
    ok(s, "cut_ranges", json!({"ranges":[{"from":0.5,"to":1.0}],"snap":"frame","fade_ms":0}));
    let k = ok(s, "check_cuts", json!({}));
    assert!(k["cuts"][0]["problems"][0].as_str().unwrap().contains("click"), "{k}");
}

#[test]
fn words_stay_whole_and_the_transcript_moves_with_the_cut() {
    let Some(r) = rig() else { return };
    let s = &r.s;
    // the word is not known: strict asks for the transcript, nothing is cut
    assert!(fails(s, "cut_ranges", json!({"ranges":[[0.5,1.0]],"snap":"word"})).contains("get_transcript"));
    s.cache.learn(&r.file, (0.0, 6.0), vec![w(0.2, 0.9, "Hello"), w(1.0, 1.9, "um"), w(3.6, 4.2, "world"), w(4.3, 5.5, "again")]);
    // roughly around "um" up to the middle of the pause
    let c = ok(s, "cut_ranges", json!({"ranges":[{"from":0.85,"to":3.7}]}));
    let (a, b) = (c["removed"][0]["from"].as_f64().unwrap(), c["removed"][0]["to"].as_f64().unwrap());
    assert!((0.9..=1.0).contains(&a), "{c}");
    assert!(b > 1.9 && b <= 3.6, "{c}");
    let parts = {
        let d = s.doc.lock().unwrap();
        sense::sections(d.project(), None, Time::ZERO, d.project().duration())
    };
    let words = s.cache.words(&parts);
    assert_eq!(words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(), ["Hello", "world", "again"]);
    assert!((words[1].from.as_secs_f64() - (3.6 - (b - a))).abs() < 0.002, "{words:?}");
    // cut through a word on purpose: found, but the word itself only named with permission
    ok(s, "cut_ranges", json!({"ranges":[{"from":0.5,"to":0.7}],"snap":"frame"}));
    assert!(!ok(s, "check_cuts", json!({})).to_string().contains("Hello"));
    s.share.store(true, Ordering::Relaxed);
    assert!(ok(s, "check_cuts", json!({})).to_string().contains("inside the word"));
}

#[test]
fn music_in_keep_tracks_stays_in_one_piece() {
    let Some(r) = rig() else { return };
    let s = &r.s;
    let music = r.dir.path().join("music.wav");
    assert!(cl_media::ffmpeg_command().unwrap().args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=200:d=6"]).arg(&music).status().unwrap().success());
    let m = ok(s, "import_media", json!({ "path": music }));
    let c = ok(s, "add_media_clip", json!({"media_id": m["media_id"], "start": 0}));
    ok(s, "cut_ranges", json!({"ranges":[{"from":2.2,"to":3.2}],"snap":"frame","keep_tracks":[c["track_id"]]}));
    {
        let d = s.doc.lock().unwrap();
        let t = d.project().timeline.tracks.iter().find(|t| !t.main).unwrap();
        assert!(t.clips.len() == 1 && !t.locked && t.clips[0].duration == Time::from_secs_f64(6.0), "{t:?}");
        assert_eq!(d.project().timeline.tracks.iter().find(|t| t.main).unwrap().clips.len(), 2);
    }
    // without it both are cut together
    ok(s, "undo", json!({}));
    ok(s, "cut_ranges", json!({"ranges":[{"from":2.2,"to":3.2}],"snap":"frame"}));
    let d = s.doc.lock().unwrap();
    assert!(d.project().timeline.tracks.iter().all(|t| t.clips.len() == 2));
}

#[test]
fn a_stale_revision_changes_nothing_and_user_steps_are_safe() {
    let Some(r) = rig() else { return };
    let s = &r.s;
    let rev = ok(s, "project_info", json!({}))["revision"].as_u64().unwrap();
    s.doc.lock().unwrap().apply(EditOp::Rename { name: "User".into() }, OpSource::Ui).unwrap();
    for (tool, args) in [("cut_ranges", json!({"ranges":[[0.0,1.0]],"expected_revision":rev})), ("add_text", json!({"text":"x","start":0,"duration":1,"expected_revision":rev})), ("undo", json!({"expected_revision":rev}))] {
        assert!(fails(s, tool, args).contains("changed since"), "{tool}");
    }
    ok(s, "undo", json!({}));
    ok(s, "redo", json!({}));
    assert_eq!(s.doc.lock().unwrap().project().name, "User");
    for bad in [json!([]), json!([{"from":1}]), json!([{"from":2,"to":1}]), json!([[90, 95]]), json!([[0, 60]])] {
        fails(s, "cut_ranges", json!({"ranges": bad}));
    }
    assert!((duration(s) - 6.0).abs() < 0.05);
}

#[test]
fn pictures_only_with_permission_and_as_images() {
    let Some(r) = rig() else { return };
    let s = &r.s;
    let media = s.project().media[0].id.to_string();
    for (t, a) in [("look_at", json!({"times":[1]})), ("look_at", json!({"frames":[1], "media_id":media, "brighten":true})), ("overview", json!({})), ("get_transcript", json!({})), ("render_preview", json!({})), ("check_cuts", json!({"frames":true}))] {
        assert!(fails(s, t, a).contains("not allowed"), "{t}");
    }
    s.share.store(true, Ordering::Relaxed);
    let img = |r: &Value| -> image::RgbImage {
        assert_eq!(r["isError"], false, "{r}");
        assert!(r.get("structuredContent").is_none(), "some clients would drop the picture");
        let b = unbase64(r["content"][1]["data"].as_str().unwrap());
        image::load_from_memory(&b).unwrap().to_rgb8()
    };
    // the finished edit: red at 1 s, blue at 5 s
    let i = img(&finished(s, raw(s, "look_at", json!({"times":[1.0, 5.0], "wait": 25}))));
    let (a, b) = (i.get_pixel(i.width() / 4, i.height() / 2), i.get_pixel(i.width() * 3 / 4, i.height() / 2));
    assert!(a[0] > 200 && a[2] < 60 && b[2] > 200 && b[0] < 60, "{a:?} {b:?}");
    s.cache.learn(&r.file, (0.0, 6.0), vec![w(0.2, 0.9, "Hello")]);
    let i = img(&finished(s, raw(s, "overview", json!({"wait": 25}))));
    assert_eq!(i.width(), picture::MAX_W);
    if let Ok(d) = std::env::var("ELAPSE_SHOTS") {
        i.save(Path::new(&d).join("overview.png")).unwrap();
    }
    let e = s.activity.since(0);
    let last = e.last().unwrap();
    assert!(last.ended.is_some() && last.image.is_some() && last.kind == activity::Kind::Look);
}

/// The display shows a job as long as it runs, not only the call that started it.
#[test]
fn a_job_stays_visible_until_it_is_done() {
    let Some(r) = rig() else { return };
    let s = &r.s;
    let seq = s.activity.since(0).last().unwrap().seq;
    let held = s.jobs.hold();
    let j = raw(s, "export", json!({"path": r.dir.path().join("a.mp4"), "wait": 0}));
    let v: Value = serde_json::from_str(j["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(v["status"], "running", "{v}");
    assert!(s.activity.since(seq).iter().any(|e| e.kind == activity::Kind::Export && e.ended.is_none()));
    drop(held);
    ok(s, "job_status", json!({"job_id": v["job_id"]}));
    // the callback comes right after the result
    let until = std::time::Instant::now() + crate::tests::LIMIT;
    while s.activity.since(u64::MAX).iter().any(|e| e.ended.is_none()) {
        assert!(std::time::Instant::now() < until, "still shown");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(s.activity.since(seq).len(), 1, "asking for the job is no entry");
}

#[test]
fn export_writes_the_file_and_spares_others() {
    let Some(r) = rig() else { return };
    let s = &r.s;
    let out = r.dir.path().join("out.mp4");
    let e = ok(s, "export", json!({"path": out, "to": 2.0}));
    assert!((e["duration"].as_f64().unwrap() - 2.0).abs() < 0.1 && e["has_audio"] == true, "{e}");
    let size = std::fs::metadata(&out).unwrap().len();
    assert!(fails(s, "export", json!({"path": out})).contains("exists"));
    assert_eq!(std::fs::metadata(&out).unwrap().len(), size);
    assert!(fails(s, "export", json!({"path": r.file, "overwrite": true})).contains("part of the project"));
    assert!(fails(s, "export", json!({"path": r.dir.path().join("x.exe")})).contains("ending"));
    assert!(fails(s, "export", json!({"path": "rel.mp4"})).contains("absolute"));
    // canceled: no half file
    let long = r.dir.path().join("long.mp4");
    let j = raw(s, "export", json!({"path": long, "wait": 0}));
    let v: Value = serde_json::from_str(j["content"][0]["text"].as_str().unwrap()).unwrap();
    if v["status"] == "running" {
        ok(s, "cancel_job", json!({"job_id": v["job_id"]}));
        let end = raw(s, "job_status", json!({"job_id": v["job_id"], "wait": 25}));
        if end["isError"] == true {
            assert!(!long.exists());
        }
    }
}

#[test]
fn scenes_beats_and_loudness_in_timeline_time() {
    let Some(r) = rig() else { return };
    let s = &r.s;
    // half a second less in front: everything found moves along
    ok(s, "cut_ranges", json!({"ranges":[[0.0, 0.5]],"snap":"frame"}));
    let v = ok(s, "find_scenes", json!({}));
    assert!((v["scenes"][0].as_f64().unwrap() - 2.5).abs() < 0.05, "{v}");
    let l = ok(s, "get_loudness", json!({"from":1.0,"to":2.5,"step":0.1}));
    let v = l["values"].as_array().unwrap();
    assert!(v[2][1].as_f64().unwrap() > -20.0 && v[10][1].as_f64().unwrap() < -50.0, "{l}");
    let clip = s.doc.lock().unwrap().project().timeline.tracks[0].clips[0].id.to_string();
    assert!(ok(s, "find_beats", json!({"clip_id": clip}))["beats"].is_array());
}

#[test]
fn source_and_timeline_time_agree_with_speed_reverse_and_curve() {
    let m = MediaId::new();
    let t = |x: f64| Time::from_secs_f64(x);
    for (speed, reverse, curve) in [(1.0, false, None), (2.0, false, None), (0.5, true, None), (1.5, false, Some("ramp-up"))] {
        let mut c = Clip::new(ClipContent::Media { media: m, kind: MediaKind::Video }, t(3.0), t(4.0));
        (c.source_in, c.speed, c.fx.reverse) = (t(1.25), speed, reverse);
        c.fx.speed_curve = curve.map(str::to_string);
        for at in [3.0, 3.7, 5.123456, 6.9] {
            let back = sense::to_timeline(&c, c.source_time(t(at)).as_secs_f64());
            assert!((back.as_secs_f64() - at).abs() < 0.001, "{speed} {reverse} {curve:?} {at}: {back:?}");
        }
    }
}

fn unbase64(s: &str) -> Vec<u8> {
    let v = |c: u8| b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/".iter().position(|x| *x == c);
    let bits: Vec<usize> = s.bytes().filter_map(v).collect();
    bits.chunks(4).flat_map(|c| {
        let n = c.iter().fold(0usize, |n, b| n << 6 | b) << (6 * (4 - c.len()));
        (0..c.len() - 1).map(move |i| (n >> (16 - 8 * i)) as u8).collect::<Vec<_>>()
    }).collect()
}

#[test]
fn base64_matches_the_standard() {
    for (a, b) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
        assert_eq!(base64(a.as_bytes()), b);
        assert_eq!(unbase64(b), a.as_bytes());
    }
}

/// Two voices, the second 14 dB quieter, 2 s each in turn with 0.5 s of room noise between them
fn talk(dir: &Path) -> PathBuf {
    let f = dir.join("two.wav");
    let voice = "sin(2*PI*220*t)*(0.6+0.4*sin(2*PI*4*t))*lt(mod(t,2.5),2)*(0.5*lt(mod(t,5),2.5)+0.1*gte(mod(t,5),2.5))";
    let ok = cl_media::ffmpeg_command()
        .unwrap()
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", &format!("aevalsrc='{voice}+0.004*(random(0)-0.5)':s=48000:d=20"), "-ac", "2"])
        .arg(&f)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    f
}

/// Server with the talk on an audio track
fn talk_rig() -> Option<(Rig, Vec<(f64, f64, usize)>)> {
    let r = rig()?;
    let f = talk(r.dir.path());
    let s = McpServer::new(Arc::new(Mutex::new(Document::new(Project::new("Talk")))), None);
    let m = ok(&s, "import_media", json!({ "path": f }));
    ok(&s, "add_media_clip", json!({ "media_id": m["media_id"] }));
    let turns: Vec<(f64, f64, usize)> = (0..8).map(|i| (i as f64 * 2.5, i as f64 * 2.5 + 2.0, i % 2)).collect();
    s.cache.learn_voices(&f, (0.0, 20.0), &turns);
    Some((Rig { s, dir: r.dir, file: f }, turns))
}

fn speaker_loudness(s: &McpServer) -> Vec<(usize, Option<f32>)> {
    let p = s.doc.lock().unwrap().project().clone();
    let parts = sense::sections(&p, None, Time::ZERO, p.duration());
    sound::loudness(&s.cache, &p, &parts, &s.cache.speech(&parts), &jobs::Job::new("test")).unwrap()
}

#[test]
fn speakers_get_equally_loud_once() {
    let Some((r, _)) = talk_rig() else { return };
    let s = &r.s;
    let was = speaker_loudness(s);
    assert_eq!(was.len(), 2);
    let gap = was[0].1.unwrap() - was[1].1.unwrap();
    assert!((gap - 14.0).abs() < 1.0, "{was:?}");
    let level = |a: Value| {
        let (p, rev) = {
            let d = s.doc.lock().unwrap();
            (d.project().clone(), d.revision())
        };
        let parts = sense::sections(&p, None, Time::ZERO, p.duration());
        s.level(&a, rev, &parts, &s.cache.speech(&parts), &sound::loudness(&s.cache, &p, &parts, &s.cache.speech(&parts), &jobs::Job::new("test")).unwrap()).map(|_| ()).unwrap()
    };
    let steps = || s.doc.lock().unwrap().undo_entries().len();
    let n = steps();
    level(json!({"dry_run": true}));
    assert_eq!(steps(), n);
    level(json!({}));
    assert_eq!(steps(), n + 1);
    let now = speaker_loudness(s);
    assert!((now[0].1.unwrap() - now[1].1.unwrap()).abs() < 0.7, "{now:?}");
    // a second time finds nothing to do
    level(json!({}));
    assert_eq!(steps(), n + 1);
}

#[test]
fn room_tone_fills_holes_once_and_covers_a_noise() {
    let Some((r, _)) = talk_rig() else { return };
    let s = &r.s;
    let clip = s.doc.lock().unwrap().project().timeline.tracks.iter().flat_map(|t| &t.clips).next().unwrap().id.to_string();
    // a hole of 1 s in the sound
    let right = ok(s, "split_clip", json!({"clip_id": clip, "at": 4.6}))["right_clip_id"].as_str().unwrap().to_string();
    ok(s, "trim_clip", json!({"clip_id": right, "edge": "start", "to": 5.6}));
    let v = ok(s, "fill_room_tone", json!({}));
    assert_eq!(v["filled"].as_array().unwrap().len(), 1, "{v}");
    assert_eq!(ok(s, "fill_room_tone", json!({}))["filled"].as_array().unwrap().len(), 0);
    {
        let d = s.doc.lock().unwrap();
        let t = d.project().timeline.tracks.iter().find(|t| t.name.as_deref() == Some("Room tone")).unwrap();
        assert!(t.clips.len() == 1 && t.clips[0].start <= Time::from_secs_f64(4.6) && t.clips[0].end() >= Time::from_secs_f64(5.6), "{:?}", t.clips);
    }
    // in a pause: muted there, room instead
    let v = ok(s, "fill_room_tone", json!({"ranges":[{"from":9.55,"to":9.95}]}));
    assert_eq!(v["filled"].as_array().unwrap().len(), 1, "{v}");
    let p = s.doc.lock().unwrap().project().clone();
    let c = p.timeline.tracks.iter().flat_map(|t| &t.clips).find(|c| c.start <= Time::from_secs_f64(9.5) && c.end() > Time::from_secs_f64(10.0)).unwrap();
    let v = c.keyframes.eval(Prop::Volume, Time::from_secs_f64(9.75) - c.start).unwrap();
    assert!(v <= -59.0, "{v}");
}

/// Titles a, b, c … of 2 s in turn on the main track (stills need no file)
fn row() -> (McpServer, Vec<String>) {
    let mut p = Project::new("Row");
    let mut t = Track::new(TrackKind::Video);
    t.main = true;
    let m = MediaRef { id: MediaId::new(), path: "a.png".into(), kind: MediaKind::Image, duration: Time::ZERO, width: 64, height: 36, fps: None, has_audio: false, audio_streams: 0, video_codec: None, audio_codec: None, has_alpha: false };
    for i in 0..4 {
        t.clips.push(Clip::new(ClipContent::Media { media: m.id, kind: MediaKind::Image }, Time::from_secs_f64(i as f64 * 2.0), Time::from_secs_f64(2.0)));
    }
    p.media.push(m);
    p.timeline.tracks = vec![t];
    let ids = p.timeline.tracks[0].clips.iter().map(|c| c.id.to_string()).collect();
    (McpServer::new(Arc::new(Mutex::new(Document::new(p))), None), ids)
}

/// Clips per track, by their place in `ids`
fn order(s: &McpServer, ids: &[String]) -> Vec<Vec<usize>> {
    let d = s.doc.lock().unwrap();
    d.project().timeline.tracks.iter().map(|t| t.clips.iter().map(|c| ids.iter().position(|i| *i == c.id.to_string()).unwrap_or(99)).collect()).collect()
}

#[test]
fn clips_move_in_order_in_time_and_between_tracks() {
    let (s, i) = row();
    let steps = || s.doc.lock().unwrap().undo_entries().len();
    ok(&s, "move_clip", json!({"clip_id": i[0], "after_clip": i[2]}));
    assert_eq!(order(&s, &i), [[1, 2, 0, 3]]);
    ok(&s, "move_clip", json!({"clip_id": i[3], "before_clip": i[1]}));
    assert_eq!(order(&s, &i), [[3, 1, 2, 0]]);
    let n = steps();
    ok(&s, "move_clip", json!({"clip_ids": [i[0], i[1]], "before_clip": i[3]}));
    assert_eq!(order(&s, &i), [[0, 1, 3, 2]]);
    assert_eq!(steps(), n + 1);
    // up as an overlay, then along together, also into each other's old place
    let v = ok(&s, "move_clip", json!({"clip_ids": [i[1], i[3]], "new_track": true}));
    assert_eq!(order(&s, &i), [vec![0, 2], vec![1, 3]]);
    assert_eq!(v["clips"][0]["start"], 2.0);
    ok(&s, "move_clip", json!({"clip_ids": [i[1], i[3]], "by": 1.0}));
    ok(&s, "move_clip", json!({"clip_ids": [i[1], i[3]], "by": -0.5}));
    assert_eq!(order(&s, &i), [vec![0, 2], vec![1, 3]]);
    assert_eq!(ok(&s, "move_clip", json!({"clip_id": i[1], "by": 0.0}))["start"], 2.5);
    // side by side without the magnet
    ok(&s, "move_clip", json!({"clip_id": i[1], "after_clip": i[3]}));
    assert_eq!(order(&s, &i), [vec![0, 2], vec![3, 1]]);
    // a copy keeps the original
    ok(&s, "copy_clip", json!({"clip_id": i[3], "start": 20.0}));
    assert_eq!(order(&s, &i)[1], [3, 1, 99]);
    let c = ok(&s, "copy_clip", json!({"clip_id": i[0], "start": 1.0, "new_track": true}));
    assert!(c["start"] == 1.0 && order(&s, &i)[2] == [99], "{c}");
    assert!(ok(&s, "move_clip", json!({"clip_id": i[0], "by": 0.5}))["note"].as_str().unwrap().contains("order"));
    let n = steps();
    for bad in [json!({"clip_id": i[0]}), json!({"clip_id": i[0], "start": 1.0, "by": 2.0}), json!({"clip_id": i[0], "after_clip": i[0]})] {
        assert!(fails(&s, "move_clip", bad).contains("Nothing was moved"));
    }
    assert_eq!(steps(), n);
}

#[test]
fn a_clip_moves_in_the_picture() {
    let (s, i) = row();
    ok(&s, "animate_clip", json!({"clip_id": i[1], "points": [{"at": 2.0, "x": -640, "scale": 1.0}, {"at": 3.0, "x": 0, "ease": "linear"}, {"at": 4.0, "scale": 1.2}]}));
    let get = || s.doc.lock().unwrap().project().find_clip(i[1].parse().unwrap()).unwrap().1.clone();
    let at = |p, t| get().keyframes.eval(p, Time::from_secs_f64(t));
    assert!((at(Prop::X, 0.5).unwrap() + 320.0).abs() < 1.0);
    assert_eq!((at(Prop::X, 1.5), at(Prop::Scale, 2.0), at(Prop::Y, 1.0)), (Some(0.0), Some(1.2), None));
    assert!(fails(&s, "animate_clip", json!({"clip_id": i[1], "points": [{"at": 9.0, "x": 1}]})).contains("outside the clip"));
    // a fixed value replaces the motion of this property only
    ok(&s, "set_clip", json!({"clip_id": i[1], "x": 50, "crop": {"left": 0.2}, "flip_h": true}));
    let c = get();
    assert!(c.transform.x == 50.0 && c.crop.left == 0.2 && c.fx.flip_h);
    assert_eq!((at(Prop::X, 0.5), at(Prop::Scale, 2.0)), (None, Some(1.2)));
    let l = &ok(&s, "list_timeline", json!({}))["tracks"][0]["clips"];
    assert!(l[1]["place"]["x"] == 50.0 && l[1]["keyframes"] == json!(["Scale"]) && l[0].get("place").is_none(), "{l}");
    ok(&s, "animate_clip", json!({"clip_id": i[1], "points": []}));
    assert!(get().keyframes.is_empty());
}

/// Found by letting an agent rearrange a talk: it needed four calls where one does.
#[test]
fn a_range_moves_in_one_step() {
    let (s, i) = row();
    let steps = || s.doc.lock().unwrap().undo_entries().len();
    let starts = || {
        let d = s.doc.lock().unwrap();
        d.project().timeline.tracks[0].clips.iter().map(|c| (ms(c.start), ms(c.end()))).collect::<Vec<_>>()
    };
    fn ms(t: Time) -> f64 {
        (t.as_secs_f64() * 1000.0).round() / 1000.0
    }
    // the second half of b and the first of c to the front: a|b|b'c'|c|d → b'c' a b c d
    let n = steps();
    let v = ok(&s, "move_range", json!({"from": 3.0, "to": 5.0, "before": 0.0, "snap": "frame"}));
    assert_eq!(steps(), n + 1);
    assert_eq!(v["moved"].as_array().unwrap().len(), 2);
    assert_eq!((v["moved"][0]["start"].as_f64(), v["moved"][1]["end"].as_f64()), (Some(0.0), Some(2.0)));
    assert_eq!(starts(), [(0.0, 1.0), (1.0, 2.0), (2.0, 4.0), (4.0, 5.0), (5.0, 6.0), (6.0, 8.0)]);
    ok(&s, "undo", json!({}));
    assert_eq!(order(&s, &i), [[0, 1, 2, 3]]);
    // to the end
    ok(&s, "move_range", json!({"from": 0.0, "to": 2.0, "before": 8.0}));
    assert_eq!(order(&s, &i), [[1, 2, 3, 0]]);
    let n = steps();
    for bad in [json!({"from": 1.0, "to": 1.0, "before": 0.0}), json!({"from": 1.0, "to": 3.0, "before": 2.0}), json!({"from": 1.0, "to": 3.0, "before": 3.0})] {
        assert!(fails(&s, "move_range", bad).contains("Nothing was moved"));
    }
    assert_eq!(steps(), n);
}

#[test]
fn one_call_places_mutes_and_fills() {
    let (s, i) = row();
    let get = |n: usize| s.doc.lock().unwrap().project().find_clip(i[n].parse().unwrap()).unwrap().1.clone();
    let steps = || s.doc.lock().unwrap().undo_entries().len();
    let v = ok(&s, "split_clip", json!({"clip_id": i[0], "times": [1.5, 0.5]}));
    let ends: Vec<_> = v["parts"].as_array().unwrap().iter().map(|p| p["end"].as_f64().unwrap()).collect();
    assert_eq!((ends, &v["parts"][0]["clip_id"], &v["parts"][2]["clip_id"]), (vec![0.5, 1.5, 2.0], &json!(i[0]), &v["right_clip_id"]));

    let n = steps();
    let v = ok(&s, "set_clip", json!({"clip_ids": [i[1], i[2]], "muted": true, "corner": "top_right", "crop": {"left": 0.5}}));
    assert!(steps() == n + 1 && v["clips"].as_array().unwrap().len() == 2, "{v}");
    let (c, set) = (get(1), s.doc.lock().unwrap().project().settings.clone());
    let (w, h) = (set.width as f32, set.height as f32);
    let margin = h * 0.04;
    // the right half of a 16:9 picture touches the margins on top and on the right
    assert!((c.transform.x + 0.3 * w / 2.0 - (w / 2.0 - margin)).abs() < 1.5 && (c.transform.y - 0.3 * h / 2.0 + (h / 2.0 - margin)).abs() < 1.5, "{:?}", c.transform);
    assert!(c.volume_db == -60.0 && get(2).transform == c.transform);
    let left = ok(&s, "set_clip", json!({"clip_id": i[2], "corner": "bottom_left"}));
    // what is cut off on the left may lie outside
    assert!(left["ok"] == true && (get(2).transform.x + (w / 2.0 - margin) - 0.0).abs() < 1.5, "{:?}", get(2).transform);
    ok(&s, "set_clip", json!({"clip_id": i[1], "muted": false}));
    assert_eq!(get(1).volume_db, 0.0);
    assert!(fails(&s, "set_clip", json!({"clip_id": i[1], "corner": "middle"})).contains("top_left"));

    // portrait without bars; the small one stays small
    let n = steps();
    let v = ok(&s, "set_format", json!({"aspect": "9:16", "fill": true}));
    assert!(steps() == n + 1 && v["filled_clips"] == 4, "{v}");
    assert!((get(3).transform.scale - (16.0f32 / 9.0).powi(2)).abs() < 0.02 && get(1).transform.scale == 0.3);

    let t = ok(&s, "add_text", json!({"text": "Hi", "start": 0.0, "duration": 0.6, "position": "top", "animate_in": "slide_left", "color": "#ff0000"}));
    let c = s.doc.lock().unwrap().project().find_clip(t["clip_id"].as_str().unwrap().parse().unwrap()).unwrap().1.clone();
    let a = c.anim.intro.unwrap();
    assert!(c.transform.y < -400.0 && a.id == "slide-left" && a.duration == Time(300_000) && c.anim.outro.is_none());
    assert!(fails(&s, "add_text", json!({"text": "Hi", "start": 0.0, "duration": 1.0, "animate_in": "fly"})).contains("slide-left"));
}

#[test]
fn sound_without_words_is_named() {
    let s = |a: f64, b: f64| Spoken { from: Time::from_secs_f64(a), to: Time::from_secs_f64(b), text: "x".into(), cut: false };
    use sense::Spoken;
    // loud 0–4 and 5–8, quiet between; words up to 2.5 and in 5–8
    let env: Vec<f32> = (0..800).map(|i| if (400..500).contains(&i) { 0.0001 } else { 0.3 }).collect();
    let r = sense::unheard(&env, Time::from_secs_f64(10.0), &[s(10.0, 11.2), s(11.3, 12.5), s(15.1, 16.0), s(16.3, 17.8)]);
    assert!(r.len() == 1 && (r[0].0.as_secs_f64() - 12.5).abs() < 0.02 && (r[0].1.as_secs_f64() - 14.0).abs() < 0.05, "{r:?}");
}

/// An agent needed three more calls after level_speakers, only to hide the jump in the noise it made.
#[test]
fn levelling_softens_the_cut_between_two_speakers() {
    let Some((r, _)) = talk_rig() else { return };
    let s = &r.s;
    ok(s, "cut_ranges", json!({"ranges": [{"from": 2.1, "to": 2.4}, {"from": 5.5, "to": 6.0}], "snap": "frame"}));
    let (p, rev) = {
        let d = s.doc.lock().unwrap();
        (d.project().clone(), d.revision())
    };
    let parts = sense::sections(&p, None, Time::ZERO, p.duration());
    let speech = s.cache.speech(&parts);
    let loud = sound::loudness(&s.cache, &p, &parts, &speech, &jobs::Job::new("test")).unwrap();
    s.level(&json!({}), rev, &parts, &speech, &loud).map(|_| ()).unwrap();
    let d = s.doc.lock().unwrap();
    let c = &d.project().timeline.tracks.iter().find(|t| !t.clips.is_empty()).unwrap().clips;
    let near = |t: Time, want: f64| (t.as_secs_f64() - want).abs() < 0.012;
    // up to the words, not into them
    assert!(near(c[0].fade_out, 0.1) && near(c[1].fade_in, 0.1), "{:?} {:?}", c[0].fade_out, c[1].fade_in);
    // the same speaker goes on: as it was
    assert!(near(c[1].fade_out, 0.015) && near(c[2].fade_in, 0.015), "{:?} {:?}", c[1].fade_out, c[2].fade_in);
}

/// The user cuts in the window while the client works.
#[test]
fn user_and_client_edit_side_by_side() {
    let s = &McpServer::new(Arc::new(Mutex::new(Document::new(Project::new("Two")))), None);
    s.handle(json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{}}));
    let id = |v: Value| v["clip_id"].as_str().unwrap().parse::<ClipId>().unwrap();
    let a = id(ok(s, "add_text", json!({"text":"a","start":0,"duration":4})));
    let b = id(ok(s, "add_text", json!({"text":"b","start":5,"duration":4})));
    ok(s, "list_timeline", json!({}));
    let user = |op| s.doc.lock().unwrap().apply(op, OpSource::Ui).unwrap();
    let start = |c| s.doc.lock().unwrap().project().find_clip(c).unwrap().1.start.as_secs_f64();
    // looks only: times still fit; told once, with the offer
    user(EditOp::SetOpacity { clip: a, opacity: 0.5 });
    let r = ok(s, "split_clip", json!({"clip_id": b, "at": 7}));
    assert!(r["user_edited"].as_array().unwrap().len() == 1 && r["hint"].as_str().unwrap().contains("work_in_background"), "{r}");
    assert!(ok(s, "project_info", json!({})).get("user_edited").is_none());
    // moved: the client's times are old until it reads again
    user(EditOp::MoveClip { clip: a, track: None, start: Time::from_secs_f64(1.0) });
    assert!(fails(s, "split_clip", json!({"clip_id": b, "at": 6})).contains("list_timeline"));
    ok(s, "set_clip", json!({"clip_id": b, "opacity": 0.3}));
    fails(s, "split_clip", json!({"clip_id": b, "at": 6}));
    let r = ok(s, "list_timeline", json!({}));
    assert!(r.get("hint").is_none(), "offered once");
    ok(s, "split_clip", json!({"clip_id": b, "at": 6}));
    ok(s, "split_clip", json!({"clip_id": b, "at": 5.5}));
    // undo: its own step, the user's later one stays
    user(EditOp::MoveClip { clip: a, track: None, start: Time::from_secs_f64(0.5) });
    let n = s.project().timeline.tracks.iter().map(|t| t.clips.len()).sum::<usize>();
    ok(s, "undo", json!({}));
    assert_eq!(start(a), 0.5);
    assert_eq!(s.project().timeline.tracks.iter().map(|t| t.clips.len()).sum::<usize>(), n - 1);
    // what the user undid themselves stays undone
    s.doc.lock().unwrap().undo_own(|x| *x == OpSource::Ui).unwrap();
    assert_eq!(ok(s, "redo", json!({}))["redone"], "Split", "its own comes back all the same");
    assert!(fails(s, "redo", json!({})).contains("the user's"));
    // background until told otherwise or the next connection
    assert_eq!(ok(s, "work_in_background", json!({}))["background"], true);
    assert!(s.activity.background());
    s.handle(json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{}}));
    assert!(!s.activity.background());
}

#[test]
fn a_part_of_a_clip_is_copied_in_one_call() {
    let Some(r) = rig() else { return };
    let s = &r.s;
    let clip = ok(s, "list_timeline", json!({}))["tracks"][0]["clips"][0]["clip_id"].clone();
    let steps = s.doc.lock().unwrap().undo_entries().len();
    let v = ok(s, "copy_clip", json!({"clip_id": clip, "from": 2, "to": 3.5, "start": 1, "new_track": true}));
    assert_eq!((v["start"].as_f64(), v["end"].as_f64(), v["source_in"].as_f64()), (Some(1.0), Some(2.5), Some(2.0)), "{v}");
    assert_eq!(s.project().timeline.tracks.len(), 2);
    // on the main track it is inserted
    let v = ok(s, "copy_clip", json!({"clip_id": clip, "from": 4, "start": 0}));
    assert_eq!((v["start"].as_f64(), v["source_in"].as_f64()), (Some(0.0), Some(4.0)), "{v}");
    assert!((duration(s) - 8.0).abs() < 0.05);
    assert_eq!(s.doc.lock().unwrap().undo_entries().len(), steps + 2);
    fails(s, "copy_clip", json!({"clip_id": clip, "from": 30, "to": 40, "start": 0}));
}

/// Permission taken back while a job ran, or before its result was fetched
#[test]
fn a_finished_job_keeps_pictures_when_permission_is_gone() {
    let Some(r) = rig() else { return };
    let s = &r.s;
    for (tool, args) in [("overview", json!({"wait": 0})), ("look_at", json!({"frames": (0..48).collect::<Vec<_>>(), "brighten": true, "wait": 0}))] {
        s.share.store(true, Ordering::Relaxed);
        // a job that is already done in the first answer gives no number: ask for another one
        let until = std::time::Instant::now() + std::time::Duration::from_secs(300);
        let id = loop {
            if let Some(id) = running(&raw(s, tool, args.clone())) {
                break json!({"job_id": id, "wait": 25});
            }
            assert!(std::time::Instant::now() < until, "{tool}: never answered while running");
        };
        s.share.store(false, Ordering::Relaxed);
        let refused = finished(s, raw(s, "job_status", id.clone()));
        assert!(refused["isError"] == true && refused["content"][0]["text"].as_str().unwrap().contains("not allowed"), "{tool}: {refused}");
        s.share.store(true, Ordering::Relaxed);
        assert_eq!(finished(s, raw(s, "job_status", id))["content"][1]["type"], "image");
    }
}

/// Two recordings of the same name in different folders share no room tone.
#[test]
fn room_tone_belongs_to_its_recording() {
    let Some(r) = rig() else { return };
    let other = r.dir.path().join("b");
    std::fs::create_dir(&other).unwrap();
    let copy = other.join("talk.mp4");
    std::fs::copy(&r.file, &copy).unwrap();
    let out = r.dir.path().join("tone");
    let make = |f: &Path| sound::tone_file(f, (2.2, 3.3), 1.0, &out).unwrap();
    assert_ne!(make(&r.file), make(&copy));
    assert_eq!(make(&r.file), make(&r.file));
}

/// Stills of the given lengths (seconds) in turn on the main track, without its magnet
fn stills_of(lens: &[f64]) -> (McpServer, Vec<String>) {
    let (s, _) = row();
    let ids = {
        let mut d = s.doc.lock().unwrap();
        let mut p = d.project().clone();
        p.settings.main_track_magnet = false;
        let clip = p.timeline.tracks[0].clips[0].clone();
        let mut at = Time::ZERO;
        p.timeline.tracks[0].clips = lens
            .iter()
            .map(|l| {
                let c = Clip { id: ClipId::new(), start: at, duration: Time::from_secs_f64(*l), ..clip.clone() };
                at = c.end();
                c
            })
            .collect();
        let ids = p.timeline.tracks[0].clips.iter().map(|c| c.id.to_string()).collect();
        *d = Document::new(p);
        ids
    };
    (s, ids)
}

/// Bug: in a montage of short clips the same flash message came twice per cut and hid the one gap.
#[test]
fn a_fast_montage_gives_a_short_check_with_the_gap_first() {
    let mut lens = vec![0.1; 300];
    lens.extend([2.0, 0.1, 2.0, 1.0, 2.0]);
    let (s, i) = stills_of(&lens);
    ok(&s, "delete_clip", json!({"clip_id": i[303]}));
    let v = ok(&s, "check_cuts", json!({}));
    let f = v["findings"].as_array().unwrap();
    assert_eq!((f.len(), &f[0]["kind"], &f[1]["kind"]), (2, &json!("gap"), &json!("flash")), "{v}");
    // both ends of the gap are one finding
    assert_eq!((&f[0]["count"], &f[0]["at"]), (&json!(1), &json!([{"from": 34.1, "to": 35.1}])));
    // each clip once, neighbours together
    assert_eq!((&f[1]["count"], &f[1]["at"]), (&json!(301), &json!([{"from": 0.0, "to": 30.0, "count": 300}, 32.0])));
    assert!(v["cuts"].as_array().unwrap().len() == 1 && v["cuts"][0]["left_clip"] == i[302], "{v}");
    assert!(v["checked"] == 304 && v["with_problems"] == 303 && v.to_string().len() < 900, "{} {v}", v.to_string().len());

    let v = ok(&s, "check_cuts", json!({"ignore": ["flash"]}));
    assert!(v["findings"].as_array().unwrap().len() == 1 && v["with_problems"] == 1 && v["ignored"] == json!(["flash"]), "{v}");
    let e = fails(&s, "check_cuts", json!({"ignore": ["flash", "blink"]}));
    assert!(e.contains("\"blink\"") && e.contains("gap, word, click, room_sound, loudness, noise, flash"), "{e}");
    // only the second end of the gap in the range: still found
    let v = ok(&s, "check_cuts", json!({"from": 34.5}));
    assert_eq!(v["findings"][0]["at"], json!([{"from": 34.1, "to": 35.1}]), "{v}");
}

#[test]
fn ignored_sounds_are_not_reported() {
    let Some(r) = rig() else { return };
    let s = &r.s;
    ok(s, "cut_ranges", json!({"ranges":[{"from":0.5,"to":1.0}],"snap":"frame","fade_ms":0}));
    let v = ok(s, "check_cuts", json!({}));
    assert!(v["findings"][0]["kind"] == "click" && v["findings"][0]["at"] == json!([0.5]), "{v}");
    let v = ok(s, "check_cuts", json!({"ignore": ["click", "room_sound", "loudness", "noise"]}));
    assert!(v["findings"] == json!([]) && v["with_problems"] == 0, "{v}");
}

#[test]
fn several_clips_are_deleted_in_one_step_or_none() {
    let (s, i) = row();
    let steps = || s.doc.lock().unwrap().undo_entries().len();
    let none = ClipId::new().to_string();
    let e = fails(&s, "delete_clip", json!({"clip_ids": [i[0], none, i[1]]}));
    assert!(e.contains(&none) && e.contains("Nothing was deleted"), "{e}");
    assert!(fails(&s, "delete_clip", json!({"clip_ids": [i[0], "x"]})).contains("\"x\""));
    fails(&s, "delete_clip", json!({}));
    assert_eq!((order(&s, &i), steps()), (vec![vec![0, 1, 2, 3]], 0));
    // the magnet closes the gaps in between; the IDs still hit the right ones
    assert_eq!(ok(&s, "delete_clip", json!({"clip_ids": [i[0], i[2], i[0]]}))["deleted"], 2);
    assert_eq!((order(&s, &i), steps(), duration(&s)), (vec![vec![1, 3]], 1, 4.0));
    assert_eq!(ok(&s, "undo", json!({}))["undone"], "Delete clips");
    assert_eq!(order(&s, &i), [[0, 1, 2, 3]]);
}

#[test]
fn compounds_are_named_and_only_unused_media_goes() {
    let (s, i) = row();
    let extra = MediaRef { id: MediaId::new(), path: "b.png".into(), ..s.project().media[0].clone() };
    let still = s.project().media[0].id.to_string();
    s.doc.lock().unwrap().apply(EditOp::ImportMedia { media: extra.clone() }, OpSource::Ui).unwrap();
    ok(&s, "apply_ops", json!({"ops": [{"op": "create_compound", "clips": [i[0], i[1]], "name": "Scene"}]}));
    let l = ok(&s, "list_timeline", json!({}));
    let c = &l["tracks"][0]["clips"];
    assert!(c[0]["compound"] == true && c[0]["compound_name"] == "Scene" && c[0]["compound_clips"] == 2, "{l}");
    assert!(c[1].get("compound").is_none());
    let g = ok(&s, "get_clip", json!({"clip_id": c[0]["clip_id"]}));
    assert!(g["compound"] == true && g["compound_name"] == "Scene" && g["clip"].get("compound").is_none(), "{g}");
    assert!(ok(&s, "get_clip", json!({"clip_id": i[2]})).get("compound").is_none());

    let media = |s: &McpServer| ok(s, "list_media", json!({}))["media"].as_array().unwrap().iter().map(|m| (m["id"].as_str().unwrap().to_string(), m["used"] == true, m["compound"] == true)).collect::<Vec<_>>();
    let render = c[0]["media_id"].as_str().unwrap().to_string();
    assert_eq!(media(&s), [(still.clone(), true, false), (extra.id.to_string(), false, false), (render.clone(), true, true)]);

    // the still is only used inside the compound now, and no clip shows the compound
    ok(&s, "delete_clip", json!({"clip_ids": [i[2], i[3], c[0]["clip_id"]]}));
    let before = s.project();
    let e = fails(&s, "remove_media", json!({"media_ids": [extra.id.to_string(), still]}));
    assert!(e.contains(&i[0]) && e.contains("in the compound clip \"Scene\"") && !e.contains(&extra.id.to_string()), "{e}");
    assert!(fails(&s, "remove_media", json!({"media_ids": [render]})).contains("render of the compound clip"));
    assert!(fails(&s, "remove_media", json!({"media_ids": [MediaId::new().to_string()]})).contains("not found"));
    for bad in [json!({}), json!({"unused": true, "media_ids": [still]})] {
        assert!(fails(&s, "remove_media", bad).contains("either"));
    }
    fails(&s, "apply_ops", json!({"ops": [{"op": "remove_media", "media": [still]}]}));
    assert_eq!(s.project(), before);

    // the open compound counts as it is now, not as it was when it was opened
    let seq = before.sequences[0].id;
    assert!(s.doc.lock().unwrap().enter(seq));
    let e = fails(&s, "remove_media", json!({"media_ids": [still]}));
    assert!(e.contains(&i[0]) && e.contains("Scene"), "{e}");
    assert!(s.doc.lock().unwrap().leave());

    let steps = s.doc.lock().unwrap().undo_entries().len();
    let v = ok(&s, "remove_media", json!({"unused": true}));
    assert!(v["removed"].as_array().unwrap().len() == 1 && v["removed"][0]["path"] == "b.png", "{v}");
    assert_eq!((media(&s).len(), s.doc.lock().unwrap().undo_entries().len()), (2, steps + 1));
    // nothing left to do is no step
    assert_eq!(ok(&s, "remove_media", json!({"unused": true}))["removed"], json!([]));
    assert_eq!(ok(&s, "undo", json!({}))["undone"], "Remove media");
    assert_eq!(s.project().media, before.media);
}

#[test]
fn shuffling_is_random_repeatable_and_keeps_the_others() {
    let (s, i) = row();
    let steps = || s.doc.lock().unwrap().undo_entries().len();
    let all = json!(i);
    let v = ok(&s, "move_clip", json!({"clip_ids": all, "shuffle": true}));
    let seed = v["seed"].as_u64().unwrap();
    let ids = |s: &McpServer| s.project().timeline.tracks[0].clips.iter().map(|c| c.id.to_string()).collect::<Vec<_>>();
    // without a seed the order is always a new one
    assert!(json!(ids(&s)) == v["order"] && ids(&s) != i && steps() == 1, "{v}");
    let first = ids(&s);
    ok(&s, "undo", json!({}));
    let v = ok(&s, "move_clip", json!({"clip_ids": all, "shuffle": true, "seed": seed}));
    assert_eq!((ids(&s), v["seed"].as_u64()), (first, Some(seed)));
    ok(&s, "undo", json!({}));
    // every order turns up: 24 of them
    let list: Vec<ClipId> = i.iter().map(|c| c.parse().unwrap()).collect();
    assert_eq!((0..500).map(|n| tools::shuffled(&list, n)).collect::<std::collections::HashSet<_>>().len(), 24);

    // the first and the last change places around the middle ones
    let v = ok(&s, "move_clip", json!({"clip_ids": [i[0], i[3]], "shuffle": true}));
    assert_eq!(order(&s, &i), [[3, 1, 2, 0]], "{v}");
    ok(&s, "undo", json!({}));
    // together next to another one
    ok(&s, "move_clip", json!({"clip_ids": [i[0], i[1], i[2]], "shuffle": true, "after_clip": i[3]}));
    assert_eq!(order(&s, &i)[0][0], 3);
    ok(&s, "undo", json!({}));
    let n = steps();
    for bad in [json!({"clip_id": i[0], "shuffle": true}), json!({"clip_ids": all, "shuffle": true, "start": 1.0}), json!({"clip_ids": all, "shuffle": true, "before_clip": i[0]}), json!({"clip_ids": all, "shuffle": true, "seed": "a"})] {
        assert!(fails(&s, "move_clip", bad).contains("Nothing was moved"));
    }
    assert_eq!((steps(), order(&s, &i)), (n, vec![vec![0, 1, 2, 3]]));

    // without the magnet: different lengths, a gap, and what lies behind stays
    let (s, i) = stills_of(&[1.0, 2.0, 0.5, 4.0, 1.0]);
    ok(&s, "delete_clip", json!({"clip_id": i[2]}));
    ok(&s, "move_clip", json!({"clip_ids": [i[0], i[1], i[3]], "shuffle": true}));
    let p = s.project();
    let t = &p.timeline.tracks[0];
    assert!(p.timeline.tracks.len() == 1 && t.clips.len() == 4 && t.clips[3].id.to_string() == i[4] && t.clips[3].start == Time::from_secs_f64(7.5), "{t:?}");
    assert_eq!(gaps(&t.clips).len(), 1);
    // one between them that would have to make way
    let (s, i) = stills_of(&[1.0, 2.0, 3.0]);
    assert!(fails(&s, "move_clip", json!({"clip_ids": [i[0], i[2]], "shuffle": true})).contains(&i[1]));
}

/// Bug: with hundreds of clips the answer listed every one of them.
#[test]
fn many_clips_give_a_short_answer_and_one_step() {
    let (s, i) = stills_of(&[1.0; 150]);
    let start = s.project();
    let v = ok(&s, "set_clip", json!({"clip_ids": i, "opacity": 0.5, "x": 3}));
    assert!(v["count"] == 150 && v["more"] == 147 && v["clips"].as_array().unwrap().len() == 3 && v["changed"] == json!(["opacity", "x"]), "{v}");
    assert!(s.project().timeline.tracks[0].clips.iter().all(|c| c.opacity == 0.5));
    let v = ok(&s, "move_clip", json!({"clip_ids": i, "by": 1.0}));
    assert!(v.get("changed_track").is_none() && v["count"] == 150 && v["clips"][0]["start"] == 1.0 && v.to_string().len() < 900, "{v}");
    // the live display still knows all of them
    assert_eq!(s.activity.since(0).last().unwrap().clips.len(), 150);
    // more moves than the history has places: still back to the start
    ok(&s, "undo", json!({}));
    ok(&s, "undo", json!({}));
    assert_eq!(s.project(), start);
    let v = ok(&s, "set_clip", json!({"clip_ids": i[..5], "opacity": 0.5}));
    assert!(v["clips"].as_array().unwrap().len() == 5 && v.get("count").is_none(), "{v}");
}

/// Bug: the aspect ratio came as `Ratio(9, 16)`.
#[test]
fn the_aspect_ratio_reads_as_set_format_takes_it() {
    let s = McpServer::new(Arc::new(Mutex::new(Document::new(Project::new("Format")))), None);
    let aspect = || ok(&s, "project_info", json!({}))["aspect"].as_str().unwrap().to_string();
    for (name, _) in AspectPreset::PRESETS {
        ok(&s, "set_format", json!({"aspect": name}));
        assert_eq!(aspect(), name);
    }
    ok(&s, "set_format", json!({"width": 1000, "height": 700}));
    assert_eq!(aspect(), "Custom");
    let mut settings = s.project().settings;
    settings.aspect = AspectPreset::Ratio(21, 9);
    s.doc.lock().unwrap().apply(EditOp::SetSettings { settings }, OpSource::Ui).unwrap();
    assert_eq!(aspect(), "21:9");
}

#[test]
fn footage_that_does_not_fit_the_format_is_named() {
    if !cl_media::test_tools() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let video = |name: &str, size: &str, turn: Option<&str>| {
        let (raw, f) = (dir.path().join(format!("raw-{name}")), dir.path().join(name));
        let run = |c: &mut std::process::Command| assert!(c.status().unwrap().success());
        run(cl_media::ffmpeg_command().unwrap().args(["-v", "error", "-y", "-f", "lavfi", "-i", &format!("color=red:s={size}:r=30:d=1"), "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p"]).arg(&raw));
        match turn {
            Some(t) => run(cl_media::ffmpeg_command().unwrap().args(["-v", "error", "-y", "-display_rotation", t, "-i"]).arg(&raw).args(["-c", "copy"]).arg(&f)),
            None => std::fs::rename(&raw, &f).unwrap(),
        }
        f
    };
    // a phone video is stored lying and turned when shown: portrait
    let (phone, wide, square) = (video("phone.mp4", "320x180", Some("90")), video("wide.mp4", "320x180", None), video("square.mp4", "180x180", None));
    let s = &McpServer::new(Arc::new(Mutex::new(Document::new(Project::new("Format")))), None);
    let warning = |v: &Value| v["warning"].as_str().unwrap_or("").to_string();
    // nobody chose a format yet
    let p = ok(s, "import_media", json!({"path": phone}));
    assert_eq!(warning(&p), "");
    let v = ok(s, "add_media_clip", json!({"media_id": p["media_id"]}));
    assert!(warning(&v).starts_with("Video is portrait, project is landscape: set_format aspect 9:16 fits"), "{v}");
    assert!(!warning(&ok(s, "project_info", json!({}))).is_empty() && !warning(&ok(s, "import_media", json!({"path": phone}))).is_empty());
    let v = ok(s, "set_format", json!({"aspect": "9:16"}));
    assert_eq!((warning(&v), warning(&ok(s, "project_info", json!({})))), (String::new(), String::new()));
    let w = ok(s, "import_media", json!({"path": wide}));
    assert!(warning(&w).starts_with("Video is landscape, project is portrait: set_format aspect 16:9 fits"), "{w}");
    // square fits everywhere, and the other way round the format is the wrong one
    assert_eq!(warning(&ok(s, "import_media", json!({"path": square}))), "");
    assert!(warning(&ok(s, "set_format", json!({"aspect": "16:9"}))).contains("portrait, project is landscape"));
    assert_eq!(warning(&ok(s, "set_format", json!({"aspect": "1:1"}))), "");
    // filling the picture is a choice, no mistake
    assert_eq!(warning(&ok(s, "set_format", json!({"aspect": "16:9", "fill": true}))), "");
    assert_eq!(warning(&ok(s, "project_info", json!({}))), "");
}

/// Changes the project of a test server directly
fn alter(s: &McpServer, f: impl FnOnce(&mut Project)) {
    let mut d = s.doc.lock().unwrap();
    let mut p = d.project().clone();
    f(&mut p);
    *d = Document::new(p);
}

/// Stills of 1, 2, 3 and 4 s on the main track with magnet, each grouped with a caption that
/// starts 0.2 s after it
fn grouped() -> (McpServer, Vec<String>, Vec<String>) {
    let (s, i) = stills_of(&[1.0, 2.0, 3.0, 4.0]);
    alter(&s, |p| {
        p.settings.main_track_magnet = true;
        let mut t = Track::new(TrackKind::Text);
        for (n, c) in p.timeline.tracks[0].clips.iter_mut().enumerate() {
            c.group = Some(n as u64 + 1);
            let mut x = Clip::new(ClipContent::Text(TextStyle::default()), c.start + Time::from_secs_f64(0.2), Time::from_secs_f64(0.5));
            x.group = c.group;
            t.clips.push(x);
        }
        p.timeline.tracks.push(t);
    });
    let texts = s.project().timeline.tracks[1].clips.iter().map(|c| c.id.to_string()).collect();
    (s, i, texts)
}

fn start_of(s: &McpServer, c: &str) -> f64 {
    s.project().find_clip(c.parse().unwrap()).unwrap().1.start.as_secs_f64()
}

/// Bug: shuffling left the sound and the captions grouped with the clips at the old times.
#[test]
fn shuffling_takes_grouped_clips_along() {
    let together = |s: &McpServer, i: &[String], x: &[String]| i.iter().zip(x).all(|(a, b)| (start_of(s, b) - start_of(s, a) - 0.2).abs() < 1e-6);
    let (s, i, x) = grouped();
    let before = s.project();
    let v = ok(&s, "move_clip", json!({"clip_ids": i, "shuffle": true}));
    assert!(together(&s, &i, &x) && s.project() != before && s.project().timeline.tracks.len() == 2, "{v}");
    assert!(v["moved_along"]["count"].as_u64().unwrap() >= 2 && v["clips"].as_array().unwrap().len() == 4 && v["clips"][0]["start"] == 0.0, "{v}");
    assert_eq!(s.doc.lock().unwrap().undo_entries().len(), 1);
    ok(&s, "undo", json!({}));
    assert_eq!(s.project(), before);
    // two change places: what lies between makes way, together with its caption
    ok(&s, "move_clip", json!({"clip_ids": [i[0], i[3]], "shuffle": true}));
    assert_eq!((start_of(&s, &i[1]), together(&s, &i, &x)), (4.0, true));
    ok(&s, "undo", json!({}));
    ok(&s, "move_clip", json!({"clip_ids": [i[0], i[1]], "shuffle": true, "after_clip": i[3]}));
    assert!(start_of(&s, &i[2]) == 0.0 && together(&s, &i, &x));

    // real sound under the pictures, off the magnet
    let (s, i) = stills_of(&[1.0, 2.0]);
    alter(&s, |p| {
        let m = MediaRef { id: MediaId::new(), path: "a.wav".into(), kind: MediaKind::Audio, duration: Time::from_secs_f64(60.0), has_audio: true, ..p.media[0].clone() };
        let mut t = Track::new(TrackKind::Audio);
        for (n, c) in p.timeline.tracks[0].clips.iter_mut().enumerate() {
            c.group = Some(n as u64 + 1);
            t.clips.push(Clip { id: ClipId::new(), content: ClipContent::Media { media: m.id, kind: m.kind }, ..c.clone() });
        }
        p.media.push(m);
        p.timeline.tracks.push(t);
    });
    let sound: Vec<String> = s.project().timeline.tracks[1].clips.iter().map(|c| c.id.to_string()).collect();
    ok(&s, "move_clip", json!({"clip_ids": i, "shuffle": true}));
    assert_eq!([&i[0], &sound[0], &i[1], &sound[1]].map(|c| start_of(&s, c)), [2.0, 2.0, 0.0, 0.0]);
}

/// What can't go along is refused as a whole, with the reason.
#[test]
fn shuffling_is_refused_where_a_grouped_clip_cannot_follow() {
    let refused = |change: &dyn Fn(&mut Project), why: &str| {
        let (s, i, _) = grouped();
        alter(&s, change);
        let before = s.project();
        let e = fails(&s, "move_clip", json!({"clip_ids": [i[0], i[3]], "shuffle": true}));
        assert!(e.contains(why) && e.contains("Nothing was moved"), "{why}: {e}");
        assert!(s.project() == before && s.doc.lock().unwrap().undo_entries().is_empty(), "{why}");
    };
    refused(&|p| p.timeline.tracks[1].locked = true, "its track is locked");
    // one caption for the first two clips
    refused(&|p| {
        p.timeline.tracks[0].clips[1].group = Some(1);
        p.timeline.tracks[1].clips.remove(1);
    }, "several clips");
    // a caption of its own where one of the others has to go (the first clip goes to 9 s)
    refused(&|p| p.timeline.tracks[1].clips.push(Clip::new(ClipContent::Text(TextStyle::default()), Time::from_secs_f64(9.3), Time::from_secs_f64(1.0))), "in its way at 9.3 s");
    refused(&|p| p.timeline.tracks[0].locked = true, "Track is locked");
    // the sound of a picture on the main track can't be mixed without it
    let (s, _, x) = grouped();
    assert!(fails(&s, "move_clip", json!({"clip_ids": [x[0], x[1]], "shuffle": true})).contains("main track"));
}

/// Bug: without room the clips went onto a new track above, and the answer did not say so.
#[test]
fn shuffling_to_a_place_without_room_is_refused() {
    let (s, i) = stills_of(&[1.0, 1.0, 1.0, 5.0, 1.0]);
    let before = s.project();
    let e = fails(&s, "move_clip", json!({"clip_ids": [i[0], i[1], i[2]], "shuffle": true, "after_clip": i[3]}));
    assert!(e.contains("no room for all 3") && e.contains("Nothing was moved"), "{e}");
    assert_eq!(s.project(), before);
    // in front of it is exactly the room they leave themselves
    let v = ok(&s, "move_clip", json!({"clip_ids": [i[0], i[1], i[2]], "shuffle": true, "before_clip": i[3]}));
    assert!(s.project().timeline.tracks.len() == 1 && v["clips"].as_array().unwrap().iter().all(|c| c["track_id"] == json!(before.timeline.tracks[0].id.to_string())), "{v}");
}

#[test]
fn shuffling_keeps_transitions_on_their_clips() {
    let (s, i, _) = grouped();
    for c in &i[..3] {
        ok(&s, "set_transition", json!({"clip_id": c, "transition": "fade"}));
    }
    let start = s.project();
    ok(&s, "move_clip", json!({"clip_ids": i, "shuffle": true}));
    let p = s.project();
    let t = &p.timeline.tracks[0];
    for (n, c) in i.iter().enumerate() {
        let c = p.find_clip(c.parse().unwrap()).unwrap().1;
        assert_eq!(c.transition_out, start.timeline.tracks[0].clips[n].transition_out);
    }
    assert!(t.clips.windows(2).all(|w| w[0].end() == w[1].start) && t.end() == Time::from_secs_f64(10.0));
    ok(&s, "undo", json!({}));
    assert_eq!(s.project(), start);
}

#[test]
fn a_locked_track_keeps_all_clips() {
    let (s, i, x) = grouped();
    alter(&s, |p| p.timeline.tracks[1].locked = true);
    let before = s.project();
    let e = fails(&s, "delete_clip", json!({"clip_ids": [i[0], x[2], i[1]]}));
    assert!(e.contains(&x[2]) && e.contains("locked track") && e.contains("Nothing was deleted"), "{e}");
    assert!(s.project() == before && s.doc.lock().unwrap().undo_entries().is_empty());
}

/// Bug: of many moved clips the answer showed three and hid that others had landed elsewhere.
#[test]
fn clips_that_changed_track_are_named() {
    let (s, i) = stills_of(&[1.0; 10]);
    // two of them hit a clip that stays
    let v = ok(&s, "move_clip", json!({"clip_ids": i[..8], "by": 2.0}));
    let c = &v["changed_track"];
    let mut ids: Vec<&Value> = c["tracks"].as_array().unwrap().iter().flat_map(|t| t["clip_ids"].as_array().unwrap()).collect();
    ids.sort_by_key(|x| i.iter().position(|c| *x == c));
    assert!(c["count"] == 2 && ids == [&i[6], &i[7]], "{v}");
    // hundreds stay a short answer, for shuffling, too
    let (s, i) = stills_of(&[1.0; 300]);
    let v = ok(&s, "move_clip", json!({"clip_ids": i, "new_track": true}));
    assert!(v["changed_track"]["count"] == 300 && v["changed_track"]["tracks"][0]["clip_ids"].as_array().unwrap().len() == 20 && v.to_string().len() < 2000, "{v}");
    let v = ok(&s, "move_clip", json!({"clip_ids": i, "shuffle": true}));
    assert!(v["count"] == 300 && v["order"].as_array().unwrap().len() == 20 && v["order_left_out"] == 280 && v["clips"][0]["start"] == 0.0 && v.to_string().len() < 2000, "{v}");
}

/// Bug: of more than 20 cuts the first ones were described, whatever came later.
#[test]
fn the_serious_cuts_are_described_first() {
    let (s, i) = stills_of(&[1.0; 32]);
    alter(&s, |p| {
        (p.media[0].kind, p.media[0].duration, p.media[0].has_audio) = (MediaKind::Video, Time::from_secs_f64(60.0), true);
        for c in &mut p.timeline.tracks[0].clips {
            let ClipContent::Media { kind, .. } = &mut c.content else { continue };
            *kind = MediaKind::Video;
        }
        p.timeline.tracks[0].clips.remove(30);
    });
    let p = s.project();
    let t = &p.timeline.tracks[0];
    let cache = sense::Cache::default();
    // every clip ends inside this word
    cache.learn(Path::new("a.png"), (0.0, 60.0), vec![w(0.8, 1.2, "word")]);
    let v = check::check(&p, t.id, &check::cut_points(t), None, &cache, &[]).unwrap();
    let cuts = v["cuts"].as_array().unwrap();
    let at: Vec<f64> = cuts.iter().map(|c| c["at"].as_f64().unwrap()).collect();
    assert!(cuts.len() == 20 && cuts[19]["left_clip"] == i[29] && cuts[19]["problems"][0].as_str().unwrap().starts_with("gap"), "{v}");
    assert!(at.is_sorted() && v["cuts_left_out"] == 10, "{v}");
}

/// Bug: the note of a clip that changed track promised the same start, also for a sound that had
/// moved along with its picture.
#[test]
fn a_sound_that_moved_along_is_not_said_to_keep_its_start() {
    let (s, _) = stills_of(&[1.0]);
    alter(&s, |p| {
        p.settings.main_track_magnet = true;
        let mut m = MediaRef { id: MediaId::new(), path: "a.mp4".into(), kind: MediaKind::Video, duration: Time::from_secs_f64(100.0), has_audio: true, ..p.media[0].clone() };
        m.audio_streams = 1;
        let mut sound = Track::new(TrackKind::Audio);
        p.timeline.tracks[0].clips.clear();
        for n in 0..3 {
            let mut c = Clip::new(ClipContent::Media { media: m.id, kind: MediaKind::Video }, Time::from_secs_f64(n as f64 * 4.0), Time::from_secs_f64(4.0));
            c.group = Some(n + 1);
            sound.clips.push(Clip { id: ClipId::new(), content: ClipContent::Media { media: m.id, kind: MediaKind::Audio }, ..c.clone() });
            p.timeline.tracks[0].clips.push(c);
        }
        // on its own: it does not move along
        sound.clips[1].group = None;
        p.media.push(m);
        p.timeline.tracks.push(sound);
    });
    let row = |t: usize| s.project().timeline.tracks[t].clips.iter().map(|c| c.id.to_string()).collect::<Vec<_>>();
    let (v, a) = (row(0), row(1));
    // the first picture leaves the main track, the last one closes up and takes its sound along,
    // which finds the sound in the middle in its way
    let r = ok(&s, "set_clip", json!({"clip_ids": [v[0], v[2], a[2]], "speed": 0.5}));
    let c = r["clips"].as_array().unwrap();
    assert!(c[0]["note"].is_string() && c[0]["start"] == 0.0 && c[1].get("note").is_none() && c[1]["start"] == 4.0, "{r}");
    assert_eq!(c[2]["start"], 4.0, "{r}");
    assert!(c[2]["note"].as_str().is_some_and(|n| n.contains("track_id") && !n.contains("start")), "{r}");
}

/// A split video whose grouped sound is still whole: refused, and the message names the way out.
/// With the sound split at the same places each piece takes its own part along.
#[test]
fn shuffling_split_clips_asks_to_split_their_sound_first() {
    let (s, i) = stills_of(&[4.0]);
    alter(&s, |p| {
        p.settings.main_track_magnet = true;
        let m = MediaRef { id: MediaId::new(), path: "a.wav".into(), kind: MediaKind::Audio, duration: Time::from_secs_f64(60.0), has_audio: true, ..p.media[0].clone() };
        let c = &mut p.timeline.tracks[0].clips[0];
        c.group = Some(1);
        let mut t = Track::new(TrackKind::Audio);
        t.clips.push(Clip { id: ClipId::new(), content: ClipContent::Media { media: m.id, kind: m.kind }, ..c.clone() });
        p.media.push(m);
        p.timeline.tracks.push(t);
    });
    let row = |s: &McpServer, t: usize| s.project().timeline.tracks[t].clips.iter().map(|c| c.id.to_string()).collect::<Vec<_>>();
    let sound = row(&s, 1)[0].clone();
    ok(&s, "split_clip", json!({"clip_id": i[0], "times": [1.0, 2.5]}));
    let pieces = row(&s, 0);
    let before = s.project();
    let e = fails(&s, "move_clip", json!({"clip_ids": pieces, "shuffle": true}));
    assert!(e.contains(&sound) && e.contains("split_clip at the same times") && e.contains("Nothing was moved"), "{e}");
    assert_eq!(s.project(), before);

    ok(&s, "split_clip", json!({"clip_id": sound, "times": [1.0, 2.5]}));
    let sounds = row(&s, 1);
    assert_eq!((pieces.len(), sounds.len()), (3, 3));
    ok(&s, "move_clip", json!({"clip_ids": pieces, "shuffle": true}));
    assert_ne!(row(&s, 0), pieces);
    let p = s.project();
    let clip = |id: &String| p.find_clip(id.parse().unwrap()).unwrap().1.clone();
    for (a, b) in pieces.iter().zip(&sounds) {
        let (a, b) = (clip(a), clip(b));
        assert_eq!((a.start, a.duration), (b.start, b.duration));
    }
}

/// Colour that tells the segments of [`dense_file`] apart, also after compression
fn segment_color(i: usize) -> [u8; 3] {
    [i % 4, i / 4 % 4, i / 16 % 4].map(|v| (v * 85) as u8)
}

/// Order in which the segments are put on the timeline
fn shuffled(k: usize) -> usize {
    k * 37 % 49
}

/// 49 segments of 8 frames (0.267 s) at 30 fps, each in its own colour
fn dense_file(dir: &Path, name: &str, segment: impl Fn(usize) -> usize) -> PathBuf {
    let (raw, f) = (dir.join("frames.rgb"), dir.join(name));
    let px: Vec<u8> = (0..49 * 8).flat_map(|k| segment_color(segment(k / 8)).repeat(320 * 180)).collect();
    std::fs::write(&raw, px).unwrap();
    let mut run = cl_media::ffmpeg_command().unwrap();
    run.args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", "320x180", "-r", "30", "-i"]).arg(&raw);
    let ok = run.args(["-c:v", "libx264", "-preset", "ultrafast", "-crf", "12", "-pix_fmt", "yuv420p"]).arg(&f).status().unwrap().success();
    assert!(ok);
    let _ = std::fs::remove_file(raw);
    f
}

/// Server with `file` in the project (320×180, 30 fps); returns its media ID too
fn picture_rig(file: &Path) -> (McpServer, Value) {
    let s = McpServer::new(Arc::new(Mutex::new(Document::new(Project::new("Pictures")))), None);
    s.share.store(true, Ordering::Relaxed);
    let m = ok(&s, "import_media", json!({ "path": file }));
    ok(&s, "set_format", json!({"width":320,"height":180,"fps":"30"}));
    (s, m["media_id"].clone())
}

/// The case of a user: 49 clips of 0.267 s on the main track, in another order than in the file
fn dense_rig(dir: &Path) -> McpServer {
    let (s, m) = picture_rig(&dense_file(dir, "dense.mp4", |i| i));
    let (doc, media) = (s.doc.clone(), m.as_str().unwrap().parse::<MediaId>().unwrap());
    let ops = (0..49).map(|k| {
        let at = |n: usize| Time::from_secs_f64(n as f64 * 8.0 / 30.0);
        let mut c = Clip::new(ClipContent::Media { media, kind: MediaKind::Video }, at(k), at(k + 1) - at(k));
        c.source_in = at(shuffled(k));
        EditOp::AddClip { track: None, clip: c }
    });
    doc.lock().unwrap().apply(EditOp::Batch { label: String::new(), ops: ops.collect() }, OpSource::Ui).unwrap();
    assert_eq!(doc.lock().unwrap().project().timeline.tracks[0].clips.len(), 49);
    s
}

fn result(s: &McpServer, name: &str, args: Value) -> (Value, Vec<image::RgbImage>) {
    let mut r = raw(s, name, args);
    loop {
        assert_eq!(r["isError"], false, "{name}: {r}");
        let v: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
        if v["status"] != "running" {
            let pics = r["content"].as_array().unwrap()[1..].iter().map(|c| image::load_from_memory(&unbase64(c["data"].as_str().unwrap())).unwrap().to_rgb8()).collect();
            return (v, pics);
        }
        r = raw(s, "job_status", json!({"job_id": v["job_id"]}));
    }
}

/// Segment whose colour is closest
fn segment_of(p: &image::Rgb<u8>) -> usize {
    (0..49).min_by_key(|i| segment_color(*i).iter().zip(p.0).map(|(a, b)| (*a as i32 - b as i32).pow(2)).sum::<i32>()).unwrap()
}

/// Everywhere in the film strip lies the picture that plays at that time.
fn strip_is_true(s: &McpServer, (from, to): (f64, f64), plays: impl Fn(f64) -> usize) -> Value {
    let (v, pics) = result(s, "overview", json!({"from": from, "to": to}));
    let img = &pics[0];
    let mut wrong = Vec::new();
    for x in (3..img.width() - 3).step_by(4) {
        let t = |x: u32| from + x as f64 / img.width() as f64 * (to - from);
        // next to a cut the lines and the compression mix two pictures; two pictures of the same
        // clip have a gap of a pixel between them
        let shown = |x: u32| segment_of(img.get_pixel(x, 50)) == plays(t(x));
        if plays(t(x - 3)) == plays(t(x + 3)) && !shown(x) && !shown(x + 2) {
            wrong.push((t(x), plays(t(x)), segment_of(img.get_pixel(x, 50))));
        }
    }
    assert!(wrong.len() < 3, "{} places show something else (time, plays, shown): {wrong:?}", wrong.len());
    v
}

/// Bug: with cuts every 0.27 s a cell of the film strip showed the frame of its middle across the
/// clips next to it: at 3.3 s there was a picture of another place.
#[test]
fn overview_shows_what_plays_at_its_time() {
    if !cl_media::test_tools() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let s = dense_rig(dir.path());
    let end = 49.0 * 8.0 / 30.0;
    let plays = |t: f64| shuffled(((t * 30.0 / 8.0 + 1e-6) as usize).min(48));
    let v = strip_is_true(&s, (0.0, end), plays);
    let times = v["pictures"].as_array().unwrap();
    assert!(times.len() == 49 && v["cuts"] == 48 && v.get("dense").is_none(), "{v}");
    strip_is_true(&s, (2.9, 5.0), plays);
    // packed into a compound clip: the cuts inside still count
    let ids: Vec<String> = s.doc.lock().unwrap().project().timeline.tracks[0].clips.iter().map(|c| c.id.to_string()).collect();
    ok(&s, "apply_ops", json!({"ops":[{"op":"create_compound","clips":ids,"name":"Scene"}]}));
    let v = strip_is_true(&s, (0.0, end), plays);
    assert!(v["pictures"].as_array().unwrap().len() == 49 && v["cuts"] == 0, "{v}");
    let v = ok(&s, "find_scenes", json!({}));
    assert!(v["clip_cuts"].as_array().unwrap().len() == 48 && v["scenes"] == json!([]), "{v}");
    // a clip on a track above covers what is below
    let media = s.doc.lock().unwrap().project().media[0].id;
    let mut c = Clip::new(ClipContent::Media { media, kind: MediaKind::Video }, Time::from_secs_f64(4.0), Time::from_secs_f64(8.0 / 30.0));
    c.source_in = Time::from_secs_f64(5.0 * 8.0 / 30.0);
    s.doc.lock().unwrap().transaction(|d| {
        d.apply(EditOp::InsertTrack { index: 1, kind: TrackKind::Video }, OpSource::Ui)?;
        let track = d.project().timeline.tracks[1].id;
        d.apply(EditOp::AddClip { track: Some(track), clip: c }, OpSource::Ui)
    }).unwrap();
    strip_is_true(&s, (3.0, 6.0), |t| if (4.0..4.0 + 8.0 / 30.0).contains(&t) { 5 } else { plays(t) });
}

/// Where not every clip gets a picture the result says so and gives the exact times.
#[test]
fn overview_admits_what_it_cannot_show() {
    if !cl_media::test_tools() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let s = dense_rig(dir.path());
    // the first ten clips cut into single frames
    let clips: Vec<(String, f64)> = s.doc.lock().unwrap().project().timeline.tracks[0].clips.iter().take(10).map(|c| (c.id.to_string(), c.start.as_secs_f64())).collect();
    for (id, start) in clips {
        ok(&s, "split_clip", json!({"clip_id": id, "times": (1..8).map(|k| start + k as f64 / 30.0).collect::<Vec<_>>()}));
    }
    let (v, pics) = result(&s, "overview", json!({}));
    assert!(v["dense"].as_array().unwrap().len() == 1 && v["dense"][0][0] == 0.0 && (v["dense"][0][1].as_f64().unwrap() - 80.0 / 30.0).abs() < 0.01, "{v}");
    let times: Vec<f64> = v["pictures"].as_array().unwrap().iter().map(|t| t.as_f64().unwrap()).collect();
    assert_eq!(times.len(), 2 + 39, "{v}");
    for t in times {
        // in the middle of the frame, at its place on the axis
        let x = ((t + 1.0 / 60.0) / (49.0 * 8.0 / 30.0) * picture::MAX_W as f64) as u32;
        assert_eq!(segment_of(pics[0].get_pixel(x, 50)), shuffled((t * 30.0 / 8.0 + 0.01) as usize), "{t}");
    }
}

/// Bug: 0 of 48 cuts were found and nothing said why. Cuts baked into one file are found, those
/// between clips are named separately, a file that cannot be read is no file without cuts.
#[test]
fn scenes_name_every_kind_of_cut() {
    if !cl_media::test_tools() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let wants: Vec<f64> = (1..49).map(|k| k as f64 * 8.0 / 30.0).collect();
    let fits = |v: &Value| {
        let v = v.as_array().unwrap();
        v.len() == 48 && v.iter().zip(&wants).all(|(a, b)| (a.as_f64().unwrap() - b).abs() < 0.04)
    };
    let s = dense_rig(dir.path());
    let v = ok(&s, "find_scenes", json!({}));
    assert!(fits(&v["clip_cuts"]) && v["scenes"] == json!([]) && v["limits"]["min_distance"] == 0.1 && v["limits"]["sensitivity"] == 0.5, "{v}");
    let baked = dense_file(dir.path(), "baked.mp4", shuffled);
    let (s, m) = picture_rig(&baked);
    ok(&s, "add_media_clip", json!({"media_id": m}));
    let v = ok(&s, "find_scenes", json!({}));
    assert!(fits(&v["scenes"]) && v["clip_cuts"] == json!([]), "{v}");
    std::fs::remove_file(&baked).unwrap();
    assert_eq!(ok(&s, "find_scenes", json!({}))["unreadable"], json!(["baked.mp4"]));
}

#[test]
fn frames_by_number_on_several_sheets_and_brightened() {
    if !cl_media::test_tools() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let s = dense_rig(dir.path());
    // the 48 first clips, one frame of each: the first one and the last one in turn
    let frames: Vec<usize> = (0..48).map(|k| k * 8 + if k % 2 == 0 { 0 } else { 7 }).collect();
    let (v, pics) = result(&s, "look_at", json!({"frames": frames}));
    assert!(pics.len() == 4 && v["sheets"] == 4 && v["times"][1] == 0.5, "{v}");
    let cell = |k: usize| {
        let p = &pics[k / 12];
        *p.get_pixel(p.width() / 4 * (k as u32 % 4) + p.width() / 8, p.height() / 3 * (k as u32 % 12 / 4) + p.height() / 6)
    };
    for k in 0..48 {
        assert_eq!(segment_of(&cell(k)), shuffled(k), "{k}");
    }
    // the same numbers in the file: first and last frame of a segment, also between two frames
    let media = s.doc.lock().unwrap().project().media[0].id.to_string();
    let (_, pics) = result(&s, "look_at", json!({"media_id": media, "frames": [79, 80]}));
    let at = |p: &image::RgbImage, k: u32| segment_of(p.get_pixel(p.width() / 4 + p.width() / 2 * k, p.height() / 2));
    assert_eq!((at(&pics[0], 0), at(&pics[0], 1)), (9, 10));
    let (_, pics) = result(&s, "look_at", json!({"media_id": media, "times": [79.6 / 30.0, 80.1 / 30.0]}));
    assert_eq!((at(&pics[0], 0), at(&pics[0], 1)), (9, 10));
    for bad in [json!({}), json!({"frames": []}), json!({"frames": [-1]}), json!({"frames": [0], "times": [0]}), json!({"times": vec![0; 49]}), json!({"times": [0], "brighten": 40})] {
        fails(&s, "look_at", bad);
    }
    // segment 1 is dark red: lifted on request, and the result says so
    let k = (0..49).find(|k| shuffled(*k) == 1).unwrap();
    let t = json!([(k as f64 + 0.5) * 8.0 / 30.0]);
    let (plain, dark) = result(&s, "look_at", json!({"times": t}));
    let (v, light) = result(&s, "look_at", json!({"times": t, "brighten": true}));
    let red = |p: &image::RgbImage| p.get_pixel(p.width() / 2, p.height() / 2)[0];
    assert!(plain.get("brightened").is_none() && v["brightened"][0].as_f64().unwrap() > 2.0 && red(&light[0]) > red(&dark[0]) + 50, "{v}");
}

/// Dark stretches, flicker and comparing need no permission: they give away numbers only.
#[test]
fn dark_flicker_and_comparison_in_numbers() {
    if !cl_media::test_tools() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    // grey 0–2 s, black 2–3 s, black and white in turn every 3 frames 3–5 s, grey 5–6 s
    let f = dir.path().join("light.mp4");
    let lum = "if(lt(T,2)+gte(T,5),120,if(lt(T,3),16,if(mod(floor(N/3),2),235,16)))";
    let run = cl_media::ffmpeg_command().unwrap().args(["-v", "error", "-y", "-f", "lavfi", "-i", &format!("color=gray:s=160x90:r=30:d=6,format=yuv420p,geq=lum='{lum}':cb=128:cr=128"), "-c:v", "libx264", "-preset", "ultrafast"]).arg(&f).status().unwrap();
    assert!(run.success());
    let (s, m) = picture_rig(&f);
    s.share.store(false, Ordering::Relaxed);
    ok(&s, "add_media_clip", json!({"media_id": m}));
    let num = |v: &Value| v.as_f64().unwrap();
    let v = ok(&s, "find_dark", json!({}));
    assert!(v["dark"].as_array().unwrap().len() == 1 && (num(&v["dark"][0]["from"]) - 2.0).abs() < 0.04 && (3.0..3.15).contains(&num(&v["dark"][0]["to"])) && num(&v["dark"][0]["brightness"]) < 0.02, "{v}");
    // times stay those of the timeline in a part of it
    let v = ok(&s, "find_dark", json!({"from": 2.5, "to": 4.0, "min": 0.05}));
    assert!(num(&v["dark"][0]["from"]) == 2.5 && v["dark"].as_array().unwrap().len() > 3, "{v}");
    let v = ok(&s, "find_flicker", json!({}));
    let r = &v["flicker"][0];
    assert!(v["flicker"].as_array().unwrap().len() == 1 && (num(&r["from"]) - 3.05).abs() < 0.15 && (num(&r["to"]) - 5.0).abs() < 0.15 && num(&r["flashes_per_second"]) >= 4.5 && num(&r["area"]) > 0.9, "{v}");
    assert!(v["note"].as_str().unwrap().contains("not a medical test"));
    assert_eq!(ok(&s, "find_flicker", json!({"to": 3.0}))["flicker"], json!([]));
    // the export warns with the same places in timeline time, and only then
    let e = ok(&s, "export", json!({"path": dir.path().join("out.mp4"), "from": 1.0}));
    let w = &e["warnings"][0];
    assert!(w["kind"] == "flicker" && (num(&w["ranges"][0]["from"]) - 3.05).abs() < 0.15 && w["text"].as_str().unwrap().contains("not a medical test"), "{e}");
    assert_eq!(ok(&s, "export", json!({"path": dir.path().join("calm.mp4"), "to": 2.0}))["warnings"], json!([]));
    assert!(ok(&s, "export", json!({"path": dir.path().join("calm.wav"), "to": 2.0})).get("warnings").is_none());
    let v = ok(&s, "compare_frames", json!({"a": 0.5, "b": 1.5}));
    assert!(num(&v["similarity"]) > 0.98 && v["motion"]["direction"] == "none", "{v}");
    assert!(num(&ok(&s, "compare_frames", json!({"a": 0.5, "b": 2.5}))["similarity"]) < 0.4);
    assert!(num(&ok(&s, "compare_frames", json!({"a": 2.2, "b": 2.8, "media_id": m}))["similarity"]) > 0.98);
    fails(&s, "compare_frames", json!({"a": 0.5}));
    fails(&s, "compare_frames", json!({"a": 0.5, "b": 99}));
}

/// Video of `n` grey frames 320×180: all dark, the last but one lighter, the last one white. Its
/// sound goes on for `sound` seconds.
fn last_frame_file(dir: &Path, name: &str, rate: &str, n: usize, sound: f64) -> PathBuf {
    let (raw, f) = (dir.join("last.rgb"), dir.join(name));
    let px: Vec<u8> = (0..n).flat_map(|k| vec![if k + 1 == n { 235u8 } else if k + 2 == n { 140 } else { 40 }; 320 * 180 * 3]).collect();
    std::fs::write(&raw, px).unwrap();
    let mut run = cl_media::ffmpeg_command().unwrap();
    run.args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", "320x180", "-r", rate, "-i"]).arg(&raw);
    run.args(["-f", "lavfi", "-i", &format!("sine=f=300:d={sound}"), "-c:v", "libx264", "-preset", "ultrafast", "-crf", "12", "-pix_fmt", "yuv420p", "-c:a", "aac"]);
    assert!(run.arg(&f).status().unwrap().success());
    f
}

/// Bug: asking for the last frame of a file gave the one before it (0.05 s before the end is two or
/// three frames early), and a number behind the end gave some other frame without a word.
#[test]
fn the_last_frame_can_be_seen_and_none_behind_it() {
    if !cl_media::test_tools() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let light = |p: &image::RgbImage| p.get_pixel(p.width() / 2, p.height() / 2)[0] as i32;
    for (rate, n) in [("30", 60), ("30000/1001", 61), ("60", 90)] {
        let fps = Rational::parse(rate).unwrap();
        let f = last_frame_file(dir.path(), &format!("{n}.mp4"), rate, n, n as f64 / fps.as_f64() - 0.1);
        let (s, m) = picture_rig(&f);
        s.doc.lock().unwrap().transaction(|d| {
            let settings = ProjectSettings { fps, ..d.project().settings.clone() };
            d.apply(EditOp::SetSettings { settings }, OpSource::Ui)
        }).unwrap();
        ok(&s, "add_media_clip", json!({"media_id": m}));
        let end = s.doc.lock().unwrap().project().media[0].duration.as_secs_f64();
        // of the file and of the timeline, by number and by time
        for args in [json!({"media_id": m, "frames": [n - 1]}), json!({"media_id": m, "times": [end]}), json!({"frames": [n - 1]}), json!({"times": [end]})] {
            let (_, pics) = result(&s, "look_at", args.clone());
            assert!(light(&pics[0]) > 210, "{rate} {args}: {}", light(&pics[0]));
        }
        let (_, pics) = result(&s, "look_at", json!({"media_id": m, "frames": [n - 2]}));
        assert!((light(&pics[0]) - 140).abs() < 20, "{rate}: {}", light(&pics[0]));
        let v = ok(&s, "compare_frames", json!({"media_id": m, "a": (n - 2) as f64 / fps.as_f64() + 0.001, "b": end}));
        assert!(v["similarity"].as_f64().unwrap() < 0.8, "{rate}: {v}");
        for (bad, args) in [(n as i64, json!({"media_id": m, "frames": [0, n]})), (n as i64, json!({"frames": [n]})), (-1, json!({"media_id": m, "frames": [-1]})), (-1, json!({"frames": [0, -1]}))] {
            let e = fails(&s, "look_at", args);
            assert!(e.contains(&format!("no frame {bad}.")) && e.contains(&format!("{n} frames")), "{e}");
        }
    }
    // the sound is longer than the picture
    let (s, m) = picture_rig(&last_frame_file(dir.path(), "long.mp4", "30", 30, 2.0));
    let (_, pics) = result(&s, "look_at", json!({"media_id": m, "times": [1.9]}));
    assert!(light(&pics[0]) > 210);
    fails(&s, "look_at", json!({"media_id": m, "frames": [30]}));
}

/// Bug: one compound clip that cannot be rendered cost the scenes of the whole timeline.
#[test]
fn a_broken_compound_does_not_hide_the_other_scenes() {
    if !cl_media::test_tools() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (baked, gone) = (dense_file(dir.path(), "baked.mp4", shuffled), last_frame_file(dir.path(), "gone.mp4", "30", 30, 1.0));
    let (s, m) = picture_rig(&baked);
    let bad = ok(&s, "import_media", json!({ "path": gone }))["media_id"].clone();
    ok(&s, "add_media_clip", json!({"media_id": m}));
    let c = ok(&s, "add_media_clip", json!({"media_id": bad}))["clip_id"].clone();
    ok(&s, "apply_ops", json!({"ops":[{"op":"create_compound","clips":[c],"name":"Broken scene"}]}));
    std::fs::remove_file(&gone).unwrap();
    let v = ok(&s, "find_scenes", json!({}));
    assert!(v["scenes"].as_array().unwrap().len() == 48 && v["unreadable"] == json!(["Broken scene"]), "{v}");
    // canceling still ends it, and is not taken for a clip that cannot be rendered. Canceled from its
    // first moment on, like every job of a canceled one: later it could be done already.
    let (tx, rx) = std::sync::mpsc::channel();
    let _outer = jobs::Job::start("outer", move |job| {
        job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        tx.send(raw(&s, "find_scenes", json!({"wait": 25}))).unwrap();
        Err("Canceled".into())
    }).unwrap();
    let r = rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
    assert!(r["isError"] == true && r["content"][0]["text"] == "Canceled", "{r}");
}

/// Bug: after the export the whole file was read once more without any progress and without an end.
#[test]
fn the_flicker_check_reports_progress_and_has_a_limit() {
    if !cl_media::test_tools() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("flicker.mp4");
    let run = cl_media::ffmpeg_command().unwrap().args(["-v", "error", "-y", "-f", "lavfi", "-i", "color=gray:s=160x90:r=30:d=4,format=yuv420p,geq=lum='if(mod(floor(N/3),2),235,16)':cb=128:cr=128"]).arg(&f).status().unwrap();
    assert!(run.success());
    let (go, stop) = (std::sync::atomic::AtomicBool::new(false), std::sync::atomic::AtomicBool::new(true));
    let t = Time::from_secs_f64;
    let check = |limit: f64, cancel| {
        let (mut v, mut seen) = (json!({}), Vec::new());
        look::check_export(&mut v, &f, Some(30.0), (t(10.0), t(14.0)), std::time::Duration::from_secs_f64(limit), cancel, &mut |x| seen.push(x));
        (v, seen)
    };
    let (v, seen) = check(60.0, &go);
    assert!(seen.len() == 120 && seen.windows(2).all(|w| w[0] < w[1]) && seen[119] > 0.95 && seen[119] <= 1.0, "{seen:?}");
    assert!(v["warnings"][0]["ranges"][0]["from"].as_f64().unwrap() >= 10.0 && v.get("flicker_check").is_none(), "{v}");
    let (v, _) = check(0.0, &go);
    assert!(v["flicker_check"].as_str().unwrap().starts_with("only 10 to 1"), "{v}");
    let (v, _) = check(60.0, &stop);
    assert!(v["flicker_check"] == "not done: Canceled" && f.is_file(), "{v}");
    // the searches on the timeline go on to the end of the reading, too
    let (s, m) = picture_rig(&f);
    ok(&s, "add_media_clip", json!({"media_id": m}));
    let p = s.doc.lock().unwrap().project().clone();
    let job = jobs::Job::new("dark");
    look::light(&p, (Time::ZERO, p.duration()), &picture::Fonts::new(), &job).unwrap();
    assert!(job.progress_now() > 0.95, "{}", job.progress_now());
}

/// Bug: a text in a font Elapse does not have was drawn in another one without a word
#[test]
fn missing_fonts_are_named() {
    let Some(r) = rig() else { return };
    let s = &r.s;
    s.share.store(true, std::sync::atomic::Ordering::Relaxed);
    let v = ok(s, "add_text", json!({ "text": "Hi", "start": 0, "duration": 1, "font_family": "No Such Font" }));
    assert_eq!(v["missing_fonts"], json!(["No Such Font"]), "{v}");
    let v = ok(s, "look_at", json!({ "times": [0.5] }));
    assert_eq!(v["missing_fonts"], json!(["No Such Font"]), "{v}");
    // not where the text does not show
    assert!(ok(s, "look_at", json!({ "times": [3.0] })).get("missing_fonts").is_none());
    let v = ok(s, "render_preview", json!({ "from": 0, "to": 1 }));
    assert!(v["missing_fonts"] == json!(["No Such Font"]) && v["fonts_note"].as_str().unwrap().contains("Inter"), "{v}");
    let v = ok(s, "export", json!({ "path": r.dir.path().join("o.mp4") }));
    assert_eq!(v["missing_fonts"], json!(["No Such Font"]), "{v}");
    // no font chosen: nothing is missing
    let v = ok(s, "add_text", json!({ "text": "Hi", "start": 4, "duration": 1 }));
    assert!(v.get("missing_fonts").is_none(), "{v}");
    let v = ok(s, "export", json!({ "path": r.dir.path().join("p.mp4"), "from": 3 }));
    assert!(v.get("missing_fonts").is_none(), "{v}");
}
