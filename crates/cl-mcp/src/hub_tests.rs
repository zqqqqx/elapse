//! Clients in several projects, as the running app has them (see `hub.rs`).

use crate::hub::{Hub, Listed, Projects};
use crate::tests::watch;
use crate::{McpServer, Memory};
use cl_core::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::result::Result;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// Project files in memory
#[derive(Clone, Default)]
struct Files(Arc<Mutex<Disk>>);
#[derive(Default)]
struct Disk {
    files: BTreeMap<PathBuf, Project>,
    locks: Vec<PathBuf>,
    full: bool,
}

impl Projects for Files {
    fn list(&self) -> Vec<Listed> {
        let d = self.0.lock().unwrap();
        d.files.iter().map(|(path, p)| Listed { name: p.name.clone(), path: path.clone(), duration: p.duration().as_secs_f64(), modified: SystemTime::now() }).collect()
    }
    fn open(&self, path: &Path) -> Result<Project, String> {
        self.take(path)?;
        self.0.lock().unwrap().files.get(path).cloned().ok_or_else(|| "missing".into())
    }
    fn create(&self, name: &str) -> Result<(PathBuf, Project), String> {
        let (path, p) = (PathBuf::from(name), Project::new(name));
        if self.0.lock().unwrap().files.contains_key(&path) {
            return Err("there is one already".into());
        }
        self.take(&path)?;
        self.0.lock().unwrap().files.insert(path.clone(), p.clone());
        Ok((path, p))
    }
    fn take(&self, path: &Path) -> Result<(), String> {
        let mut d = self.0.lock().unwrap();
        assert!(!d.locks.contains(&path.to_path_buf()), "opened twice: {path:?}");
        d.locks.push(path.into());
        Ok(())
    }
    fn save(&self, path: &Path, project: &Project) -> Result<(), String> {
        let mut d = self.0.lock().unwrap();
        if d.full {
            return Err("disk full".into());
        }
        assert!(d.locks.contains(&path.to_path_buf()), "written without the lock: {path:?}");
        d.files.insert(path.into(), project.clone());
        Ok(())
    }
    fn close(&self, path: &Path) {
        self.0.lock().unwrap().locks.retain(|l| l != path);
    }
}

struct Rig {
    hub: Hub,
    srv: McpServer,
    files: Files,
    window: Arc<Mutex<Document>>,
}

fn document(name: &str) -> Arc<Mutex<Document>> {
    Arc::new(Mutex::new(Document::new(Project::new(name))))
}

/// "A" is open in the window, "B" and "C" are on the disk
fn rig() -> Rig {
    let files = Files::default();
    for n in ["A", "B", "C"] {
        files.0.lock().unwrap().files.insert(n.into(), Project::new(n));
    }
    let (window, memory) = (document("A"), Memory::default());
    let hub = Hub::new(window.clone(), Box::new(files.clone()), &memory);
    hub.window_closed(false);
    hub.window_path(Some(Path::new("A")));
    let mut srv = McpServer::new(document("unused"), None);
    srv.remember(&memory);
    srv.hub = Some(hub.clone());
    Rig { hub, srv, files, window }
}

impl Rig {
    fn raw(&self, key: &str, tool: &str, a: Value) -> Value {
        let m = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":tool,"arguments":a}});
        self.hub.seat(&self.srv, key, true).handle(m).unwrap()["result"].clone()
    }
    fn ok(&self, key: &str, tool: &str, a: Value) -> Value {
        let r = self.raw(key, tool, a);
        assert_eq!(r["isError"], false, "{tool}: {r}");
        r["structuredContent"].clone()
    }
    fn fails(&self, key: &str, tool: &str, a: Value) -> String {
        let r = self.raw(key, tool, a);
        assert_eq!(r["isError"], true, "{tool}: {r}");
        r["content"][0]["text"].as_str().unwrap().into()
    }
    fn text(&self, key: &str, t: &str) -> Value {
        self.ok(key, "add_text", json!({"text": t, "start": 0, "duration": 2}))
    }
    fn on_disk(&self, path: &str) -> usize {
        clips(&self.files.0.lock().unwrap().files[Path::new(path)])
    }
    /// As the app leaves its project: saved, lock free
    fn leave(&self) -> Arc<Mutex<Document>> {
        let p = self.window.lock().unwrap().project().clone();
        self.files.0.lock().unwrap().files.insert("A".into(), p);
        let next = document("");
        let saved = self.window.lock().unwrap().revision();
        self.hub.park(Path::new("A"), next.clone(), saved).unwrap();
        next
    }
}

fn clips(p: &Project) -> usize {
    p.timeline.tracks.iter().map(|t| t.clips.len()).sum()
}

#[test]
fn an_agent_goes_on_in_its_project_while_the_window_has_another() {
    let _watch = watch();
    let r = rig();
    let (one, idle) = (r.hub.connect(), r.hub.connect());
    r.text(&one, "first");
    assert_eq!(r.hub.at_work().len(), 1, "the one that never called does not count");
    let window = r.leave();
    assert!(r.hub.at_work().is_empty());
    *window.lock().unwrap() = Document::new(Project::new("B"));
    r.hub.enter(Path::new("B"));
    r.hub.window_closed(false);

    let v = r.text(&one, "second");
    assert!(v.get("project_changed").is_none(), "nothing changed for it: {v}");
    let v = r.ok(&one, "project_info", json!({}));
    assert!(v["name"] == "A" && v["in_window"] == false, "{v}");
    assert_eq!(r.ok(&idle, "project_info", json!({}))["name"], "B");
    assert_eq!(clips(window.lock().unwrap().project()), 0);
    let rooms = r.hub.rooms();
    assert!(rooms.len() == 1 && rooms[0].name == "A" && rooms[0].working && rooms[0].clients.len() == 1);
    // saved by itself
    let until = Instant::now() + Duration::from_secs(20);
    while r.on_disk("A") != 2 {
        assert!(Instant::now() < until, "not saved");
        std::thread::sleep(Duration::from_millis(50));
    }

    // back in the window: the same document, with its history
    r.text(&one, "third");
    let room = r.hub.enter(Path::new("A")).unwrap();
    r.hub.window_closed(false);
    assert!(room.saved() == room.doc.lock().unwrap().revision() && r.on_disk("A") == 3);
    r.text(&one, "fourth");
    assert_eq!(clips(room.doc.lock().unwrap().project()), 4);
    assert_eq!(room.doc.lock().unwrap().undo_entries().len(), 4);
    assert!(r.hub.rooms().is_empty());
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(r.on_disk("A"), 3, "only the window writes it now");
}

/// Taken along, the agent is told that its project is another one.
#[test]
fn an_agent_taken_along_is_told_once() {
    let _watch = watch();
    let r = rig();
    let one = r.hub.connect();
    r.text(&one, "a");
    *r.window.lock().unwrap() = Document::new(Project::new("B"));
    let v = r.text(&one, "b");
    assert!(v["project_changed"].as_str().unwrap().contains("'B' now, no longer in 'A'"), "{v}");
    assert!(r.text(&one, "b").get("project_changed").is_none());
}

#[test]
fn agents_open_projects_by_themselves() {
    let _watch = watch();
    let r = rig();
    let (one, two) = (r.hub.connect(), r.hub.connect());
    let v = r.ok(&one, "open_project", json!({"project": "b"}));
    assert!(v["name"] == "B" && v["in_window"] == false && v.get("project_changed").is_none(), "{v}");
    r.ok(&two, "open_project", json!({"project": "C"}));
    r.text(&one, "in B");
    for _ in 0..2 {
        r.text(&two, "in C");
    }
    assert_eq!(clips(r.window.lock().unwrap().project()), 0);
    let v = r.ok(&one, "list_projects", json!({}));
    let of = |n: &str| v["projects"].as_array().unwrap().iter().find(|p| p["name"] == n).unwrap().clone();
    assert!(of("A")["in_window"] == true && of("A").get("yours").is_none(), "{v}");
    assert!(of("B")["yours"] == true && of("B").get("other_agents").is_none(), "{v}");
    assert!(of("C")["other_agents"] == true, "{v}");
    // two in one project share the document; the one in the window is not opened a second time
    r.ok(&one, "open_project", json!({"project": "C"}));
    assert_eq!(r.ok(&one, "project_info", json!({}))["clips"], 2);
    assert_eq!(r.ok(&one, "open_project", json!({"project": "A"}))["in_window"], true);
    // a new one; the same again is no second project
    assert_eq!(r.ok(&one, "open_project", json!({"new": "Fresh"}))["name"], "Fresh");
    r.fails(&one, "open_project", json!({"new": "Fresh"}));
    assert!(r.fails(&one, "open_project", json!({"project": "nope"})).contains("list_projects"));
    r.fails(&one, "open_project", json!({}));

    r.hub.allow_opening(false);
    for (t, a) in [("list_projects", json!({})), ("open_project", json!({"project": "B"})), ("open_project", json!({"new": "X"}))] {
        assert!(r.fails(&one, t, a).contains("not allowed"));
    }
    r.text(&one, "goes on where it is");

    // the end: everything is on the disk and every lock is free
    assert!(r.hub.close_all().is_empty());
    assert!(r.on_disk("B") == 1 && r.on_disk("C") == 2 && r.on_disk("Fresh") == 1);
    assert!(r.files.0.lock().unwrap().locks.is_empty());
    // the next call opens it again
    assert_eq!(r.ok(&two, "project_info", json!({}))["clips"], 2);
}

#[test]
fn a_stopped_agent_is_refused_until_the_user_lets_it_go_on() {
    let _watch = watch();
    let r = rig();
    let (one, two) = (r.hub.connect(), r.hub.connect());
    r.text(&one, "a");
    r.ok(&two, "open_project", json!({"project": "B"}));
    r.text(&two, "b");
    r.hub.stop(None);
    assert!(r.fails(&one, "list_timeline", json!({})).contains("stopped you"));
    r.fails(&one, "open_project", json!({"project": "C"}));
    r.text(&two, "b");
    assert_eq!(r.ok(&one, "project_info", json!({"go_on": true}))["name"], "A");
    r.text(&one, "a");

    r.hub.stop(Some(Path::new("B")));
    assert!(r.hub.rooms().is_empty() && r.on_disk("B") == 2);
    r.fails(&two, "add_text", json!({"text": "b", "start": 0, "duration": 2}));
    // meanwhile the window has it: no second copy of it
    r.hub.enter(Path::new("B"));
    *r.window.lock().unwrap() = Document::new(r.files.0.lock().unwrap().files[Path::new("B")].clone());
    let v = r.ok(&two, "project_info", json!({"go_on": true}));
    assert!(v["clips"] == 2 && v["in_window"] == true, "{v}");
}

/// What cannot be saved is not thrown away.
#[test]
fn a_room_stays_while_it_cannot_be_saved() {
    let _watch = watch();
    let r = rig();
    let one = r.hub.connect();
    r.ok(&one, "open_project", json!({"project": "B"}));
    r.files.0.lock().unwrap().full = true;
    r.text(&one, "b");
    assert!(matches!(&r.hub.close_all()[..], [room] if room.path == Path::new("B")));
    assert!(r.hub.rooms()[0].error.as_deref() == Some("disk full"));
    r.text(&one, "b");
    r.files.0.lock().unwrap().full = false;
    assert!(r.hub.close_all().is_empty() && r.on_disk("B") == 2);
}

/// Over HTTP each connection gets an id; an unknown one (Elapse was restarted) is told where it is.
#[test]
fn connections_are_told_apart_over_http() {
    use std::io::{Read, Write};
    let _watch = watch();
    let r = rig();
    let (addr, _) = r.srv.clone().serve_http(0, "t".into()).unwrap();
    let post = |session: Option<&str>, body: Value| {
        let b = body.to_string();
        let id = session.map_or(String::new(), |s| format!("Mcp-Session-Id: {s}\r\n"));
        let mut c = std::net::TcpStream::connect(addr).unwrap();
        write!(c, "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer t\r\n{id}Content-Length: {}\r\n\r\n{b}", b.len()).unwrap();
        let mut s = String::new();
        c.read_to_string(&mut s).unwrap();
        assert!(s.starts_with("HTTP/1.1 200 OK\r\n"), "{s}");
        let (head, body) = s.split_once("\r\n\r\n").unwrap();
        (head.lines().find_map(|l| l.strip_prefix("Mcp-Session-Id: ")).map(String::from), serde_json::from_str::<Value>(body).unwrap())
    };
    let call = |s: Option<&str>, t: &str, a: Value| {
        let (id, v) = post(s, json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":t,"arguments":a}}));
        assert!(id.is_none());
        v["result"]["structuredContent"].clone()
    };
    let connect = || post(None, json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"clientInfo":{"name":"x"}}})).0.unwrap();
    let (one, two) = (connect(), connect());
    assert_ne!(one, two);
    call(Some(&one), "open_project", json!({"project": "B"}));
    assert_eq!(call(Some(&one), "project_info", json!({}))["name"], "B");
    assert_eq!(call(Some(&two), "project_info", json!({}))["name"], "A");
    // one without ids works as before
    let v = call(None, "project_info", json!({}));
    assert!(v["name"] == "A" && v.get("project_changed").is_none(), "{v}");
    let v = call(Some("from-before"), "project_info", json!({}));
    assert!(v["name"] == "A" && v["project_changed"].as_str().unwrap().contains("restarted"), "{v}");
    let (_, v) = post(Some(&one), json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}));
    assert!(v.to_string().contains("open_project"));
}
