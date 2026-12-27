//! Every request gets an answer in bounded time, and a repeated write is done once.
//!
//! No test measures how fast an answer comes: build machines are slow and shared. "Without waiting
//! for the project" is shown by order: the test gives the project back only after the answer
//! ([`taken`]). [`LIMIT`] only ends a test whose answer never comes.

use crate::tests::{call, connect, http, read_reply, server, watch, Http, Raise, LIMIT};
use crate::*;

/// Server whose calls wait 0.2 s for their result
fn hasty() -> McpServer {
    let mut s = server();
    s.patience = Duration::from_millis(200);
    s
}

/// What `f` returns while the test holds the project all the time
fn taken<T: Send>(s: &McpServer, f: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        let held = s.doc.lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        scope.spawn(move || tx.send(f()));
        let r = rx.recv_timeout(LIMIT);
        // before a failure: whatever waits for the project can end
        drop(held);
        r.expect("no answer as long as the project was taken")
    })
}

/// The end of a job: asks as long as it runs or the project is busy (one question waits 25 s at most)
fn ended(ask: impl Fn() -> Value) -> Value {
    let until = Instant::now() + LIMIT;
    loop {
        let r = ask();
        let busy = r["content"][0]["text"].as_str().is_some_and(|t| t.contains("ask again with the same job_id"));
        if r["structuredContent"]["status"] != "running" && !busy {
            return r;
        }
        assert!(Instant::now() < until, "still running: {r}");
    }
}

fn post(addr: SocketAddr, name: &str, args: Value) -> Value {
    send(addr, "tools/call", json!({"name":name,"arguments":args}))["result"].clone()
}

fn send(addr: SocketAddr, name: &str, params: Value) -> Value {
    let body = json!({"jsonrpc":"2.0","id":1,"method":name,"params":params}).to_string();
    let r = http(addr, format!("POST /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer secret\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes());
    let (head, body) = r.split_once("\r\n\r\n").unwrap_or_else(|| panic!("{name}: {r:?}"));
    assert!(head.starts_with("HTTP/1.1 200"), "{name}: {head}");
    serde_json::from_str(body).unwrap()
}

fn text() -> Value {
    json!({"text":"a","start":0,"duration":4})
}

fn clips(s: &McpServer) -> usize {
    s.doc.lock().unwrap().project().timeline.tracks.iter().map(|t| t.clips.len()).sum()
}

/// 50 cuts of a 13 s video on the main track, the last five in a compound clip
fn fifty() -> (McpServer, Vec<String>) {
    let s = server();
    let media = MediaId::new();
    let secs = Time::from_secs_f64;
    {
        let mut d = s.doc.lock().unwrap();
        let m = serde_json::from_value(json!({
            "id": media, "path": "a.mp4", "kind": "Video", "duration": 13_000_000,
            "width": 1920, "height": 1080, "fps": null, "has_audio": true, "video_codec": null, "audio_codec": null
        }))
        .unwrap();
        d.apply(EditOp::ImportMedia { media: m }, OpSource::Ui).unwrap();
        for i in 0..54 {
            let mut c = Clip::new(ClipContent::Media { media, kind: MediaKind::Video }, secs(i as f64), secs(1.0));
            c.source_in = secs((i % 12) as f64);
            d.apply(EditOp::AddClip { track: None, clip: c }, OpSource::Ui).unwrap();
        }
        let last = d.project().timeline.tracks[0].clips[49..].iter().map(|c| c.id).collect();
        d.apply(EditOp::CreateCompound { clips: last, name: "Scene".into() }, OpSource::Ui).unwrap();
    }
    let ids: Vec<String> = s.doc.lock().unwrap().project().timeline.tracks[0].clips.iter().map(|c| c.id.to_string()).collect();
    assert_eq!(ids.len(), 50);
    (s, ids)
}

/// Eight clients read and write at once while the window takes the project every frame, as the app
/// does: every call is answered (within the time limit of the socket, see [`connect`]).
#[test]
fn many_clients_at_once_all_get_answers() {
    let _watch = watch();
    let (s, ids) = fifty();
    let srv = Http::start(s.clone());
    let (addr, stop) = (srv.addr, AtomicBool::new(false));
    let slowest = std::thread::scope(|scope| {
        let _stop = Raise(&stop);
        scope.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                let p = s.doc.lock().unwrap().project().clone();
                std::hint::black_box(p);
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let all: Vec<_> = (0..8)
            .map(|n| {
                let ids = &ids;
                scope.spawn(move || {
                    let mut slowest = Duration::ZERO;
                    for i in 0..25 {
                        let c = &ids[(n * 6 + i) % 48];
                        let (name, args) = match (n % 4, i % 3) {
                            (0, _) => ("set_clip", json!({"clip_id": c, "opacity": 0.5 + i as f64 / 100.0})),
                            (1, 0) => ("copy_clip", json!({"clip_id": c, "start": 100 + n * 100 + i * 5, "new_track": true})),
                            (_, 1) => ("project_info", json!({})),
                            (_, 2) => ("get_clip", json!({"clip_id": c})),
                            _ => ("list_timeline", json!({})),
                        };
                        let t = Instant::now();
                        let r = post(addr, name, args);
                        slowest = slowest.max(t.elapsed());
                        // the times of a writer are refused after another one moved something
                        assert!(r["isError"] == false || r.to_string().contains("list_timeline"), "{name}: {r}");
                    }
                    slowest
                })
            })
            .collect();
        all.into_iter().map(|h| h.join().unwrap()).max().unwrap()
    });
    eprintln!("slowest of 200 calls: {slowest:?}");
}

/// While anything holds the project, no call may hang without an answer until the client gives up:
/// nobody would know whether the change was made. The test holds it itself; nothing in the app is
/// known to hold it for long, so this is a precaution, not the explanation of a reported timeout.
#[test]
fn a_taken_project_gives_job_numbers_not_silence() {
    let _watch = watch();
    let mut s = server();
    let clip = call(&s, "add_text", text())["structuredContent"]["clip_id"].clone();
    s.patience = Duration::from_millis(200);
    let srv = Http::start(s.clone());
    let (addr, rev) = (srv.addr, s.doc.lock().unwrap().revision());
    let (jobs, late) = taken(&s, || {
        let calls = [("split_clip", json!({"clip_id": clip, "at": 1})), ("list_timeline", json!({})), ("find_pauses", json!({"wait": 0})), ("set_clip", json!({"clip_id": clip, "opacity": 0.5, "expected_revision": 999}))];
        let jobs: Vec<Value> = std::thread::scope(|scope| {
            let h: Vec<_> = calls.into_iter().map(|(n, a)| scope.spawn(move || post(addr, n, a))).collect();
            h.into_iter().map(|h| h.join().unwrap()["structuredContent"].clone()).collect()
        });
        let r = send(addr, "resources/read", json!({"uri":"project://timeline"}));
        assert_eq!(r["error"]["code"], -32000, "{r}");
        assert!(jobs.iter().all(|j| j["status"] == "running" && j["job_id"].is_u64()), "{jobs:?}");
        // still not done: the question itself is answered too
        assert_eq!(post(addr, "job_status", json!({"job_id": jobs[0]["job_id"], "wait": 0}))["structuredContent"]["status"], "running");
        // canceled before it began: never done
        let late = post(addr, "delete_clip", json!({"clip_id": clip}))["structuredContent"]["job_id"].clone();
        post(addr, "cancel_job", json!({"job_id": late}));
        (jobs, late)
    });
    let done = |j: &Value| ended(|| post(addr, "job_status", json!({"job_id": j, "wait": 20})));
    // the result is the one the call would have had
    let r = done(&jobs[0]["job_id"])["structuredContent"].clone();
    assert!(r["parts"].as_array().unwrap().len() == 2 && r["revision"] == rev + 1 && r["project_duration"] == 4.0, "{r}");
    assert!(done(&jobs[1]["job_id"])["structuredContent"]["tracks"].is_array());
    assert!(done(&jobs[2]["job_id"])["structuredContent"]["pauses"].is_array());
    assert!(done(&jobs[3]["job_id"])["content"][0]["text"].as_str().unwrap().contains("since revision 999"));
    assert_eq!(done(&late)["content"][0]["text"], "Canceled");
    assert_eq!((clips(&s), s.doc.lock().unwrap().revision()), (2, rev + 1));
}

/// The calls of a batch wait one after the other: together they must stay in time as well.
#[test]
fn a_batch_on_a_taken_project_ends_in_time() {
    let _watch = watch();
    let s = hasty();
    let batch = (0..60).map(|i| json!({"jsonrpc":"2.0","id":i,"method":"tools/call","params":{"name":"add_text","arguments":text()}})).collect();
    let r = taken(&s, || s.handle(batch)).unwrap();
    let r = r.as_array().unwrap();
    let refused = |r: &Value| r["result"]["content"][0]["text"].as_str().unwrap().starts_with("Not done");
    assert!(r.len() == 60 && r[59]["id"] == 59 && refused(&r[59]), "{}", r[59]);
    // none begins later than 0.4 s, and each takes 0.2 s or more: at 0, 0.2 and 0.4 s, on a slow
    // machine fewer. All 60 would add up to 40 s
    let begun = r.iter().filter(|r| !refused(r)).count();
    assert!(begun <= 3, "{begun} calls were still begun");
}

/// Quick calls answer as before: nothing about jobs, exactly one revision per write.
#[test]
fn a_write_is_one_revision_whatever_it_does() {
    let _watch = watch();
    let (s, ids) = fifty();
    let rev = || s.doc.lock().unwrap().revision();
    let start = rev();
    let r = call(&s, "move_clip", json!({"clip_ids": ids[..30], "after_clip": ids[45]}));
    assert!(r["isError"] == false && r["structuredContent"].get("job_id").is_none(), "{r}");
    assert_eq!((r["structuredContent"]["revision"].as_u64(), rev()), (Some(start + 1), start + 1));
    for (n, tool) in ["undo", "redo"].iter().enumerate() {
        let r = call(&s, tool, json!({}));
        assert_eq!(r["structuredContent"]["revision"].as_u64(), Some(start + 2 + n as u64), "{r}");
    }
    // a failed one is none
    assert_eq!(call(&s, "split_clip", json!({"clip_id": ids[0], "times": [44.2, 44.3, 999]}))["isError"], true);
    assert_eq!(rev(), start + 3);
}

#[test]
fn the_same_request_id_is_done_once() {
    let _watch = watch();
    let s = server();
    let with = |mut a: Value, id: &str| {
        a["request_id"] = json!(id);
        a
    };
    let first = call(&s, "add_text", with(text(), "a"));
    assert!(first["isError"] == false && first["structuredContent"].get("already_done").is_none(), "{first}");
    let again = call(&s, "add_text", with(text(), "a"));
    assert_eq!((&again["structuredContent"]["clip_id"], &again["structuredContent"]["already_done"]), (&first["structuredContent"]["clip_id"], &json!(true)));
    assert!(again["structuredContent"]["may_be_undone"].is_string());
    assert_eq!(clips(&s), 1);
    // another call under the same id
    let clip = first["structuredContent"]["clip_id"].clone();
    for r in [call(&s, "add_text", with(json!({"text":"b","start":0,"duration":4}), "a")), call(&s, "delete_clip", with(json!({"clip_id": clip}), "a")), call(&s, "add_text", with(text(), ""))] {
        assert!(r["isError"] == true && r["content"][0]["text"].as_str().unwrap().contains("request_id"), "{r}");
    }
    assert_eq!(clips(&s), 1);
    // a failed call changed nothing: it may be tried again
    let split = with(json!({"clip_id": clip, "at": 5}), "s");
    assert_eq!(call(&s, "split_clip", split.clone())["isError"], true);
    call(&s, "trim_clip", json!({"clip_id": clip, "edge": "end", "to": 9}));
    assert_eq!(call(&s, "split_clip", split.clone())["isError"], false);
    assert_eq!(call(&s, "split_clip", split.clone())["structuredContent"]["already_done"], true);
    assert_eq!(clips(&s), 2);
    // another project has other clips: neither the old answer nor a second change
    *s.doc.lock().unwrap() = Document::new(Project::new("Next"));
    let r = call(&s, "add_text", with(text(), "a"))["content"][0]["text"].as_str().unwrap().to_string();
    assert!(["open before", "carried out", "list_timeline"].iter().all(|w| r.contains(w)), "{r}");
    assert_eq!(clips(&s), 0);
    // every write tool offers it
    let l = s.handle(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
    for t in l["result"]["tools"].as_array().unwrap() {
        assert_eq!(t["inputSchema"]["properties"]["request_id"].is_object(), t["annotations"]["readOnlyHint"] == false, "{t}");
    }
}

/// Repeated while the first one still waits: the same job, done once.
#[test]
fn a_repeated_request_joins_the_running_one() {
    let _watch = watch();
    let s = hasty();
    let a = json!({"text":"a","start":0,"duration":4,"request_id":"x"});
    let job = |r: Value| r["structuredContent"]["job_id"].as_u64().unwrap();
    let ids: Vec<u64> = taken(&s, || {
        std::thread::scope(|scope| {
            let h: Vec<_> = (0..4).map(|_| scope.spawn(|| job(call(&s, "add_text", a.clone())))).collect();
            h.into_iter().map(|h| h.join().unwrap()).collect()
        })
    });
    assert!(ids.iter().all(|i| *i == ids[0]), "{ids:?}");
    let r = ended(|| call(&s, "job_status", json!({"job_id": ids[0], "wait": 20})));
    assert_eq!(call(&s, "add_text", a)["structuredContent"]["clip_id"], r["structuredContent"]["clip_id"]);
    assert_eq!(clips(&s), 1);
}

/// A tool with a job of its own: the repeated call gets the result of that job, not its old number.
#[test]
fn a_repeated_cut_gets_the_result_of_its_job() {
    let _watch = watch();
    let s = server();
    call(&s, "add_text", text());
    let a = json!({"ranges": [{"from": 1, "to": 2}], "snap": "frame", "wait": 0, "request_id": "cut"});
    call(&s, "cut_ranges", a.clone());
    let mut b = a;
    b["wait"] = json!(20);
    let r = ended(|| call(&s, "cut_ranges", b.clone()));
    assert_eq!((&r["structuredContent"]["removed_seconds"], &r["structuredContent"]["already_done"]), (&json!(1.0), &json!(true)), "{r}");
    assert_eq!(s.doc.lock().unwrap().project().duration(), Time::from_secs_f64(3.0));
}

/// Bug: a body in chunks was taken for an empty one, and a client that asks before sending
/// (`Expect: 100-continue`) waited for a word that never came.
#[test]
fn bodies_in_chunks_and_on_request_are_read() {
    let _watch = watch();
    let srv = Http::start(server());
    let addr = srv.addr;
    let head = |more: &str| format!("POST /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer secret\r\n{more}\r\n");
    let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    let (a, b) = ping.split_at(11);
    let chunks = format!("{:x};note=1\r\n{a}\r\n{:X}\r\n{b}\r\n0\r\nX-End: 1\r\n\r\n", a.len(), b.len());
    let te = "Transfer-Encoding: chunked\r\n";
    let r = http(addr, format!("{}{chunks}", head(te)).as_bytes());
    assert!(r.starts_with("HTTP/1.1 200") && r.contains(r#""result":{}"#), "{r}");
    for (raw, want) in [
        (format!("{}zz\r\n", head(te)), "400"),
        (format!("{}5\r\nabcdefgh\r\n0\r\n\r\n", head(te)), "400"),
        (format!("{}fffffffffffffffffff\r\n", head(te)), "413"),
        (format!("{}900000\r\n", head(te)), "413"),
        (format!("{}{chunks}", head(&format!("{te}Content-Length: 5\r\n"))), "400"),
        (head("Transfer-Encoding: gzip\r\n"), "501"),
        // ends too early
        (format!("{}{{", head("Content-Length: 50\r\n")), "400"),
    ] {
        let r = http(addr, raw.as_bytes());
        assert!(r.starts_with(&format!("HTTP/1.1 {want}")), "{raw:?}: {r}");
    }
    let mut c = connect(addr);
    c.write_all(head(&format!("Expect: 100-continue\r\nContent-Length: {}\r\n", ping.len())).as_bytes()).unwrap();
    let mut go = [0; 25];
    c.read_exact(&mut go).expect("told to go on");
    assert_eq!(&go, b"HTTP/1.1 100 Continue\r\n\r\n");
    c.write_all(ping.as_bytes()).unwrap();
    assert!(read_reply(&mut c).starts_with("HTTP/1.1 200"));
    // refused at once instead of asking for the body first
    let mut c = connect(addr);
    c.write_all(b"POST /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer no\r\nExpect: 100-continue\r\nContent-Length: 1000000\r\n\r\n").unwrap();
    // a server that waits for the body gives up after 30 s of silence and answers then: a byte now and
    // again keeps it waiting, so its answer would never come
    let mut slow = c.try_clone().unwrap();
    let (answered, rx) = std::sync::mpsc::channel::<()>();
    let r = std::thread::scope(|scope| {
        scope.spawn(move || while rx.recv_timeout(Duration::from_secs(5)) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) && slow.write_all(b" ").is_ok() {});
        let _answered = answered;
        read_reply(&mut c)
    });
    assert!(r.starts_with("HTTP/1.1 401"), "{r}");
}

/// Bug: an answer left in several small packets, and where packets got lost it broke off after
/// `HTTP/1.1 `.
#[test]
fn an_answer_comes_in_one_piece() {
    let _watch = watch();
    let srv = Http::start(server());
    let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    for _ in 0..5 {
        let mut c = connect(srv.addr);
        c.write_all(format!("POST /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer secret\r\nContent-Length: {}\r\n\r\n{ping}", ping.len()).as_bytes()).unwrap();
        let mut b = [0; 4096];
        let n = c.read(&mut b).unwrap();
        let r = String::from_utf8_lossy(&b[..n]);
        assert!(r.starts_with("HTTP/1.1 200") && r.ends_with('}'), "first piece: {r:?}");
    }
}

/// Bug: while the project was taken, a repeated request got its old answer without a look whether
/// that project is still the open one.
#[test]
fn a_finished_request_is_not_answered_blindly() {
    let _watch = watch();
    let s = server();
    let a = json!({"text":"a","start":0,"duration":4,"request_id":"x"});
    assert_eq!(call(&s, "add_text", a.clone())["isError"], false);
    let r = taken(&s, || call(&s, "add_text", a.clone()));
    assert!(r["isError"] == true && r["content"][0]["text"].as_str().unwrap().contains("busy"), "{r}");
    assert_eq!(call(&s, "add_text", a)["structuredContent"]["already_done"], true);
    assert_eq!(clips(&s), 1);
}

/// Bug: the revision in an answer was read after the project had been free for a moment: it could be
/// that of a change the user made in between, which `expected_revision` then did not notice.
#[test]
fn the_revision_in_an_answer_is_that_of_the_write() {
    let _watch = watch();
    let s = server();
    let clip = call(&s, "add_text", text())["structuredContent"]["clip_id"].clone();
    let (stop, changes) = (AtomicBool::new(false), std::sync::atomic::AtomicUsize::new(0));
    let (own, others) = std::thread::scope(|scope| {
        let end = Raise(&stop);
        let user = scope.spawn(|| {
            let mut revs = std::collections::HashSet::new();
            while !stop.load(Ordering::Relaxed) {
                let mut d = s.doc.lock().unwrap();
                d.apply(EditOp::Rename { name: revs.len().to_string() }, OpSource::Ui).unwrap();
                revs.insert(d.revision());
                drop(d);
                changes.store(revs.len(), Ordering::Relaxed);
                // taken again at once, the project would hardly ever be free for the calls: each
                // then waited out its glances at it, and the test took minutes
                let free = Instant::now();
                while free.elapsed() < Duration::from_micros(100) {
                    std::hint::spin_loop();
                }
            }
            revs
        });
        // on a busy machine one of the two may hardly get a turn: until both have made enough
        let until = Instant::now() + LIMIT;
        let own: Vec<u64> = (0..)
            .take_while(|i| (*i < 150 || changes.load(Ordering::Relaxed) <= 50) && Instant::now() < until)
            .map(|i| call(&s, "set_clip", json!({"clip_id": clip, "opacity": (i % 200) as f64 / 200.0}))["structuredContent"]["revision"].as_u64().unwrap_or(0))
            .collect();
        drop(end);
        (own, user.join().unwrap())
    });
    let wrong = own.iter().filter(|r| others.contains(r)).count();
    assert!(own.len() >= 150 && !own.contains(&0) && others.len() > 50 && wrong == 0, "{wrong} of {} revisions belong to changes of the user ({})", own.len(), others.len());
}

/// Bug: without a window, a write that still ran when the client left was missing in the last save.
#[test]
fn the_end_of_the_headless_mode_waits_for_running_writes() {
    let _watch = watch();
    /// Hands over each answer and when it was given
    struct Answers(std::sync::mpsc::Sender<(String, Instant)>, Vec<u8>);
    impl Write for Answers {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.1.extend(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            let _ = self.0.send((String::from_utf8(std::mem::take(&mut self.1)).unwrap(), Instant::now()));
            Ok(())
        }
    }
    let s = hasty();
    let line = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"add_text","arguments":text()}}).to_string();
    let (tx, answers) = std::sync::mpsc::channel();
    let (end, ended) = std::sync::mpsc::channel();
    let ((answer, at), (done, back)) = std::thread::scope(|scope| {
        let held = s.doc.lock().unwrap();
        scope.spawn(|| {
            s.serve(line.as_bytes(), Answers(tx, Vec::new()), &mut || {}).unwrap();
            // are all writes done?
            end.send((s.jobs.settle(Duration::ZERO), Instant::now())).unwrap();
        });
        let answer = answers.recv_timeout(LIMIT).expect("no answer as long as the project was taken");
        // the write cannot be done yet: an end that does not wait for it comes now
        let early = ended.recv_timeout(Duration::from_secs(1));
        drop(held);
        (answer, early.or_else(|_| ended.recv_timeout(LIMIT)).unwrap())
    });
    assert!(answer.contains("job_id"), "answered before the write was done: {answer}");
    // on a machine so slow that the write takes longer, it may give up, but only after its full time
    assert!(done || back - at >= LAST_WRITES, "returned before the write, after {:?}", back - at);
    assert!(!done || clips(&s) == 1);
}

/// Bug: a connection from before the server was stopped (switched to read-only, new token) could
/// still change the project.
#[test]
fn a_stopped_server_refuses_what_still_arrives() {
    let _watch = watch();
    let s = server();
    let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"add_text","arguments":text()}}).to_string();
    let srv = Http::start(s.clone());
    let mut c = connect(srv.addr);
    c.write_all(format!("POST /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer secret\r\nExpect: 100-continue\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes()).unwrap();
    let mut go = [0; 25];
    c.read_exact(&mut go).unwrap();
    drop(srv);
    c.write_all(body.as_bytes()).unwrap();
    let r = read_reply(&mut c);
    assert!(r.starts_with("HTTP/1.1 503"), "{r}");
    // one that had arrived but still waited for the project
    let srv = Http::start(s.clone());
    let addr = srv.addr;
    std::thread::scope(|scope| {
        let held = s.doc.lock().unwrap();
        let call = scope.spawn(move || post(addr, "add_text", text()));
        // it has arrived once a write is running
        let until = Instant::now() + LIMIT;
        while s.jobs.settle(Duration::ZERO) {
            assert!(Instant::now() < until, "the call never arrived");
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(srv);
        drop(held);
        let r = call.join().unwrap();
        assert!(r["isError"] == true && r["content"][0]["text"].as_str().unwrap().contains("Nothing was done"), "{r}");
    });
    assert_eq!(clips(&s), 0);
}

/// Bug: the result of a job came without a hint after the user had opened another project, and its
/// times and clips were taken for those of the open one.
#[test]
fn a_job_result_says_when_it_is_from_another_project() {
    let _watch = watch();
    let mut s = server();
    let clip = call(&s, "add_text", text())["structuredContent"]["clip_id"].clone();
    s.patience = Duration::from_millis(200);
    let calls = [("list_timeline", json!({})), ("split_clip", json!({"clip_id": clip, "at": 999})), ("find_pauses", json!({"wait": 0}))];
    let jobs = taken(&s, || calls.map(|(n, a)| call(&s, n, a)["structuredContent"]["job_id"].clone()));
    let once = |j: &Value| call(&s, "job_status", json!({"job_id": j, "wait": 20}));
    let ask = |j: &Value| ended(|| once(j));
    let first = jobs.each_ref().map(ask);
    assert!(first.iter().all(|r| !r.to_string().contains("another one was opened")), "{first:?}");
    // taken: nobody can tell which project is open, and the result is not lost
    let r = taken(&s, || once(&jobs[0]));
    assert!(r["isError"] == true && r["content"][0]["text"].as_str().unwrap().contains("ask again"), "{r}");
    assert!(ask(&jobs[0])["structuredContent"].get("other_project").is_none());
    *s.doc.lock().unwrap() = Document::new(Project::new("Next"));
    let r = ask(&jobs[0])["structuredContent"].clone();
    assert!(r["other_project"].is_string() && r["tracks"] == first[0]["structuredContent"]["tracks"], "{r}");
    let r = ask(&jobs[1]);
    assert!(r["isError"] == true && r["content"][0]["text"].as_str().unwrap().contains("another one was opened"), "{r}");
    assert!(ask(&jobs[2])["structuredContent"]["other_project"].is_string());
}

/// Bug: a result with a `note` of its own lost the hint that the change may have been undone since.
#[test]
fn a_repeated_call_keeps_the_note_and_the_hint() {
    let _watch = watch();
    let (s, ids) = fifty();
    let a = json!({"clip_id": ids[0], "by": 0.5, "request_id": "m"});
    let first = call(&s, "move_clip", a.clone())["structuredContent"].clone();
    assert!(first["note"].is_string() && first.get("may_be_undone").is_none(), "{first}");
    let again = call(&s, "move_clip", a)["structuredContent"].clone();
    assert!(again["note"] == first["note"] && again["may_be_undone"].is_string(), "{again}");
}
