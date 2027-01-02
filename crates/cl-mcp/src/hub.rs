//! Several clients in several projects at once (running app only).
//!
//! Each connection is known by its `Mcp-Session-Id` and sits somewhere: at the project open in the
//! window, or in a [`Room`], a project open without a window. What a call does is the same in both;
//! only the document differs. Work already begun holds its document itself and never changes another.

use crate::activity::{Activity, Entry};
use crate::{Document, McpServer, Session};
use cl_core::Project;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime};

/// A client counts as working this long after its last call (it thinks in between)
pub const AT_WORK: Duration = Duration::from_secs(300);
/// A room nobody uses is saved and closed after this long; the next call opens it again
const UNUSED: Duration = Duration::from_secs(30 * 60);
/// How often changed rooms are written
const SAVE_EVERY: Duration = Duration::from_secs(2);
/// Connections remembered
const CLIENTS: usize = 100;

/// A project on the disk, as a client may see it
#[derive(Debug, Clone)]
pub struct Listed {
    pub name: String,
    pub path: PathBuf,
    /// Length in seconds
    pub duration: f64,
    pub modified: SystemTime,
}

/// What the app does with project files for the hub. Called from threads of the server.
pub trait Projects: Send + Sync {
    fn list(&self) -> Vec<Listed>;
    /// Read a project and take its lock
    fn open(&self, path: &Path) -> Result<Project, String>;
    /// A new project with its file and lock
    fn create(&self, name: &str) -> Result<(PathBuf, Project), String>;
    /// Take the lock of a project the window hands over
    fn take(&self, path: &Path) -> Result<(), String>;
    fn save(&self, path: &Path, project: &Project) -> Result<(), String>;
    /// Give the lock back
    fn close(&self, path: &Path);
}

/// A project open without a window
#[derive(Clone)]
pub struct Room {
    pub path: PathBuf,
    pub doc: Arc<Mutex<Document>>,
    pub activity: Arc<Activity>,
    closed: Arc<AtomicBool>,
    /// Revision on the disk
    saved: Arc<AtomicU64>,
    /// Held while the file is written; `true` once the room is given up: nothing writes any more
    gone: Arc<Mutex<bool>>,
    used: Arc<Mutex<Instant>>,
    /// The last error of saving
    error: Arc<Mutex<Option<String>>>,
}

impl Room {
    /// `saved`: revision of `doc` that is on the disk
    fn new(path: PathBuf, doc: Arc<Mutex<Document>>, saved: u64) -> Self {
        Room {
            path,
            doc,
            activity: Default::default(),
            closed: Default::default(),
            saved: Arc::new(AtomicU64::new(saved)),
            gone: Default::default(),
            used: Arc::new(Mutex::new(Instant::now())),
            error: Default::default(),
        }
    }

    pub fn saved(&self) -> u64 {
        self.saved.load(Ordering::Relaxed)
    }

    fn save(&self, files: &dyn Projects) -> Result<(), String> {
        let gone = lock(&self.gone);
        if *gone {
            return Ok(());
        }
        let (rev, p) = {
            let d = lock(&self.doc);
            if d.revision() == self.saved() {
                return Ok(());
            }
            (d.revision(), d.project().clone())
        };
        let r = files.save(&self.path, &p);
        if r.is_ok() {
            self.saved.store(rev, Ordering::Relaxed);
        }
        let mut e = lock(&self.error);
        if let (Err(new), None) = (&r, &*e) {
            log::warn!(target: "mcp", "a project without a window could not be saved: {new}");
        }
        *e = r.clone().err();
        r
    }
}

/// A room as the app shows it
pub struct RoomInfo {
    pub path: PathBuf,
    pub name: String,
    pub clients: Vec<String>,
    /// Its newest action
    pub last: Option<Entry>,
    pub working: bool,
    pub error: Option<String>,
}

/// Where a client works
#[derive(Clone, PartialEq)]
enum Place {
    Window,
    Room(PathBuf),
}

struct Client {
    place: Place,
    name: Arc<Mutex<String>>,
    session: Arc<Mutex<Session>>,
    last: Instant,
    /// The user stopped it: every call is refused until it goes on by `project_info` with `go_on`
    stopped: bool,
    /// Project of the last call: id and name
    seen: Option<(u64, String)>,
    /// Elapse does not know this connection (restarted since): told with the next answer
    lost: bool,
}

impl Client {
    fn new(lost: bool) -> Self {
        Client { place: Place::Window, name: Arc::new(Mutex::new("unknown".into())), session: Default::default(), last: Instant::now(), stopped: false, seen: None, lost }
    }
}

struct Window {
    doc: Arc<Mutex<Document>>,
    closed: Arc<AtomicBool>,
    activity: Arc<Activity>,
    path: Option<PathBuf>,
}

type Wake = Arc<dyn Fn() + Send + Sync>;

struct State {
    window: Window,
    /// Called when a client does something (the app draws it)
    wake: Option<Wake>,
    rooms: Vec<Room>,
    clients: HashMap<String, Client>,
}

impl State {
    fn wakes(&self, a: &Activity) {
        if let Some(w) = self.wake.clone() {
            a.on_change(move || w());
        }
    }
}

struct Inner {
    state: Mutex<State>,
    files: Box<dyn Projects>,
    /// Opening and closing rooms, one after the other (reads files; `state` stays free)
    door: Mutex<()>,
    /// May clients open projects by themselves? (setting)
    may_open: AtomicBool,
    jobs: Arc<crate::jobs::Jobs>,
}

/// Shared by server and app; outlives a restart of the server.
#[derive(Clone)]
pub struct Hub(Arc<Inner>);

/// Place of the client a call comes from
#[derive(Clone)]
pub(crate) struct Seat {
    hub: Hub,
    key: String,
    /// Something the client has to know first
    pub note: Option<String>,
    pub stopped: bool,
    /// Works in the project the user sees
    pub in_window: bool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The same file, also if it is written differently
fn same(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

impl Hub {
    pub fn new(doc: Arc<Mutex<Document>>, files: Box<dyn Projects>, memory: &crate::Memory) -> Self {
        let window = Window { doc, closed: Arc::new(AtomicBool::new(true)), activity: Default::default(), path: None };
        let hub = Hub(Arc::new(Inner {
            state: Mutex::new(State { window, wake: None, rooms: Vec::new(), clients: HashMap::new() }),
            files,
            door: Default::default(),
            may_open: AtomicBool::new(true),
            jobs: memory.jobs.clone(),
        }));
        let weak = Arc::downgrade(&hub.0);
        // not by the window: it does not draw while minimized
        let _ = std::thread::Builder::new().name("cl-mcp-rooms".into()).spawn(move || keep(weak));
        hub
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.0.state)
    }

    /// `f` runs whenever a client does something, wherever it works.
    pub fn on_change(&self, f: impl Fn() + Send + Sync + 'static) {
        let mut s = self.state();
        s.wake = Some(Arc::new(f));
        for a in s.rooms.iter().map(|r| &r.activity).chain([&s.window.activity]) {
            s.wakes(a);
        }
    }

    pub fn allow_opening(&self, on: bool) {
        self.0.may_open.store(on, Ordering::Relaxed);
    }

    /// Set by the app while its window shows no project
    pub fn window_closed(&self, closed: bool) {
        self.state().window.closed.store(closed, Ordering::Relaxed);
    }

    pub fn window_activity(&self) -> Arc<Activity> {
        self.state().window.activity.clone()
    }

    /// File of the project in the window (known after its first save)
    pub fn window_path(&self, path: Option<&Path>) {
        let mut s = self.state();
        if s.window.path.as_deref() != path {
            s.window.path = path.map(Path::to_path_buf);
        }
    }

    /// Clients working in the window's project right now
    pub fn at_work(&self) -> Vec<String> {
        let s = self.state();
        if s.window.closed.load(Ordering::Relaxed) || !s.window.activity.active(AT_WORK) {
            return Vec::new();
        }
        s.clients.values().filter(|c| busy(c, &s)).map(|c| lock(&c.name).clone()).collect()
    }

    /// The window leaves its project `path`, saved at revision `saved` and its lock free. The clients
    /// working in it go on there. The window gets `next` as its empty document.
    pub fn park(&self, path: &Path, next: Arc<Mutex<Document>>, saved: u64) -> Result<(), String> {
        let _door = lock(&self.0.door);
        self.0.files.take(path)?;
        let doc = self.state().window.doc.clone();
        let mut room = Room::new(path.to_path_buf(), doc, saved);
        let mut s = self.state();
        let goers: Vec<String> = s.clients.iter().filter(|(_, c)| busy(c, &s)).map(|(k, _)| k.clone()).collect();
        // what a running call holds moves along
        let window = Window { doc: next, closed: Arc::new(AtomicBool::new(true)), activity: Default::default(), path: None };
        s.wakes(&window.activity);
        let left = std::mem::replace(&mut s.window, window);
        (room.closed, room.activity) = (left.closed, left.activity);
        s.rooms.push(room);
        for k in goers {
            if let Some(c) = s.clients.get_mut(&k) {
                c.place = Place::Room(path.to_path_buf());
            }
        }
        Ok(())
    }

    /// The window opens `path`: if clients work in it, it takes over their document as it is, and
    /// they go on in the window.
    pub fn enter(&self, path: &Path) -> Option<Room> {
        let _door = lock(&self.0.door);
        let room = self.state().rooms.iter().find(|r| same(&r.path, path)).cloned();
        if let Some(room) = &room {
            // on the disk first, then nobody but the window writes it
            let _ = room.save(&*self.0.files);
            *lock(&room.gone) = true;
        }
        let mut s = self.state();
        // also those whose room was closed in the meantime
        for c in s.clients.values_mut().filter(|c| matches!(&c.place, Place::Room(p) if same(p, path))) {
            c.place = Place::Window;
        }
        s.window.path = Some(path.to_path_buf());
        if let Some(room) = &room {
            s.rooms.retain(|r| r.path != room.path);
            s.window.doc = room.doc.clone();
            s.window.activity = room.activity.clone();
            s.window.closed = room.closed.clone();
        }
        room
    }

    /// End the work in the window's project (`None`) or in a room: running jobs are canceled, and
    /// the clients are refused until the user lets them go on.
    pub fn stop(&self, room: Option<&Path>) {
        let (doc, place) = {
            let mut s = self.state();
            let (doc, place) = match room {
                None => (s.window.doc.clone(), Place::Window),
                Some(p) => match s.rooms.iter().find(|r| r.path == p) {
                    Some(r) => (r.doc.clone(), Place::Room(r.path.clone())),
                    None => return,
                },
            };
            let keys: Vec<String> = s.clients.iter().filter(|(_, c)| c.place == place && (room.is_some() || busy(c, &s))).map(|(k, _)| k.clone()).collect();
            for k in keys {
                if let Some(c) = s.clients.get_mut(&k) {
                    c.stopped = true;
                }
            }
            (doc, place)
        };
        let id = lock(&doc).id();
        self.0.jobs.cancel_on(id);
        if let Place::Room(p) = place {
            self.close(&p);
        }
    }

    /// Save a room and give it up. If it cannot be saved it stays: its changes would be lost.
    fn close(&self, path: &Path) -> bool {
        let _door = lock(&self.0.door);
        let Some(room) = self.state().rooms.iter().find(|r| r.path == path).cloned() else { return true };
        if room.save(&*self.0.files).is_err() {
            return false;
        }
        let mut gone = lock(&room.gone);
        {
            // a call still at it writes before this or is refused
            let d = lock(&room.doc);
            if d.revision() != room.saved() {
                return false;
            }
            room.closed.store(true, Ordering::Relaxed);
        }
        *gone = true;
        self.state().rooms.retain(|r| r.path != path);
        self.0.files.close(path);
        true
    }

    /// Before Elapse ends (or the interface is switched off): cancel what runs, save and close all
    /// rooms. Those that could not be saved stay and are returned.
    pub fn close_all(&self) -> Vec<Room> {
        let rooms = self.state().rooms.clone();
        for r in &rooms {
            self.0.jobs.cancel_on(lock(&r.doc).id());
        }
        rooms.into_iter().filter(|r| !self.close(&r.path)).collect()
    }

    pub fn is_open(&self, path: &Path) -> bool {
        self.state().rooms.iter().any(|r| same(&r.path, path))
    }

    pub fn rooms(&self) -> Vec<RoomInfo> {
        let s = self.state();
        s.rooms
            .iter()
            .map(|r| RoomInfo {
                path: r.path.clone(),
                // the window never waits for a call
                name: r.doc.try_lock().map(|d| d.project().name.clone()).unwrap_or_else(|_| r.path.file_stem().unwrap_or_default().to_string_lossy().into_owned()),
                clients: s.clients.values().filter(|c| c.place == Place::Room(r.path.clone())).map(|c| lock(&c.name).clone()).collect(),
                last: r.activity.since(0).pop(),
                working: r.activity.active(AT_WORK),
                error: lock(&r.error).clone(),
            })
            .collect()
    }

    /// A new connection
    pub(crate) fn connect(&self) -> String {
        let key = uuid::Uuid::new_v4().simple().to_string();
        self.add(&key, false);
        key
    }

    fn add(&self, key: &str, lost: bool) {
        let mut s = self.state();
        while s.clients.len() >= CLIENTS {
            let Some(old) = s.clients.iter().min_by_key(|(_, c)| c.last).map(|(k, _)| k.clone()) else { break };
            s.clients.remove(&old);
        }
        s.clients.insert(key.into(), Client::new(lost));
    }

    /// `srv` as the client `key` has it: with the document it works in. `call`: a tool is called,
    /// so what happened in between is told.
    pub(crate) fn seat(&self, srv: &McpServer, key: &str, call: bool) -> McpServer {
        if !self.state().clients.contains_key(key) {
            // without an id there was never a connection to lose
            self.add(key, !key.is_empty());
        }
        let (place, stopped) = self.state().clients.get(key).map_or((Place::Window, false), |c| (c.place.clone(), c.stopped));
        let mut failed = None;
        if let Place::Room(p) = &place {
            // closed after a while without a call
            if !stopped && !self.state().rooms.iter().any(|r| r.path == *p) {
                if let Err(e) = self.open_room(p) {
                    failed = Some(format!("Your project ({}) could not be opened again: {e}", p.display()));
                    if let Some(c) = self.state().clients.get_mut(key) {
                        (c.place, c.seen) = (Place::Window, None);
                    }
                }
            }
        }
        let mut out = srv.clone();
        let mut s = self.state();
        let s_ = &mut *s;
        // gone only if a hundred others came in this moment
        let c = s_.clients.entry(key.into()).or_insert_with(|| Client::new(true));
        let room = match &c.place {
            Place::Room(p) => s_.rooms.iter().find(|r| r.path == *p),
            Place::Window => None,
        };
        (out.doc, out.closed, out.activity) = match room {
            Some(r) => (r.doc.clone(), r.closed.clone(), r.activity.clone()),
            None => (s_.window.doc.clone(), s_.window.closed.clone(), s_.window.activity.clone()),
        };
        (out.client, out.session) = (c.name.clone(), c.session.clone());
        let in_window = room.is_none();
        let mut note = None;
        if call {
            c.last = Instant::now();
            if let Some(r) = room {
                *lock(&r.used) = Instant::now();
            }
            // the app asks for the state every frame: do not wait for the project with it
            drop(s);
            let now = out.lock_within(Duration::from_millis(200)).filter(|_| !stopped).map(|d| (d.id(), d.project().name.clone()));
            if let (Some(now), Some(c)) = (now, self.state().clients.get_mut(key)) {
                note = match c.seen.replace(now.clone()) {
                    _ if failed.is_some() => failed.map(|e| format!("{e}. You work in '{}' now, the project open in the window. Tell the user.", now.1)),
                    _ if std::mem::take(&mut c.lost) => Some(format!("Elapse was restarted since your last call. You work in '{}' now, the project open in its window. If you were working in another one, go back to it with open_project.", now.1)),
                    Some((id, old)) if id != now.0 && in_window => Some(format!("The user opened another project in the window and you went along: you work in '{}' now, no longer in '{old}'. Clips and times you know are from there, so read list_timeline. To go on in '{old}' instead, call open_project.", now.1)),
                    _ => None,
                };
            }
        }
        out.seat = Some(Seat { hub: self.clone(), key: key.into(), note, stopped, in_window });
        out
    }

    fn open_room(&self, path: &Path) -> Result<(), String> {
        let _door = lock(&self.0.door);
        if !self.is_open(path) {
            let p = self.0.files.open(path)?;
            self.add_room(path, p);
        }
        Ok(())
    }

    fn add_room(&self, path: &Path, p: Project) {
        let d = Document::new(p);
        let saved = d.revision();
        let room = Room::new(path.to_path_buf(), Arc::new(Mutex::new(d)), saved);
        let mut s = self.state();
        s.wakes(&room.activity);
        s.rooms.push(room);
    }
}

/// Does `c` work in the window's project?
fn busy(c: &Client, s: &State) -> bool {
    c.place == Place::Window && !c.stopped && c.seen.is_some() && (c.last.elapsed() < AT_WORK || s.window.activity.active(Duration::ZERO))
}

/// Saves changed rooms and closes unused ones until the hub is gone
fn keep(hub: Weak<Inner>) {
    loop {
        std::thread::sleep(SAVE_EVERY);
        let Some(hub) = hub.upgrade().map(Hub) else { return };
        let rooms = hub.state().rooms.clone();
        for r in rooms {
            let _ = r.save(&*hub.0.files);
            if lock(&r.used).elapsed() > UNUSED && !r.activity.active(UNUSED) {
                hub.close(&r.path);
            }
        }
    }
}

impl Seat {
    pub fn may_open(&self) -> bool {
        self.hub.0.may_open.load(Ordering::Relaxed)
    }

    fn allowed(&self) -> Result<(), String> {
        if self.may_open() {
            return Ok(());
        }
        Err("The user has not allowed agents to open projects by themselves (Settings → MCP interface → Agents may open other projects). Ask them to open the project in Elapse.".into())
    }

    /// Let a stopped client go on; the server for it
    pub fn go_on(&self, srv: &McpServer) -> McpServer {
        if let Some(c) = self.hub.state().clients.get_mut(&self.key) {
            c.stopped = false;
        }
        self.hub.seat(srv, &self.key, true)
    }

    pub fn list(&self) -> Result<Value, String> {
        self.allowed()?;
        let all = self.hub.0.files.list();
        let s = self.hub.state();
        let mine = s.clients.get(&self.key).map(|c| c.place.clone());
        let window = s.window.path.as_ref().filter(|_| !s.window.closed.load(Ordering::Relaxed));
        let list: Vec<Value> = all
            .iter()
            .map(|p| {
                let in_window = window.is_some_and(|w| same(w, &p.path));
                let room = s.rooms.iter().find(|r| same(&r.path, &p.path));
                let yours = match &mine {
                    Some(Place::Window) => in_window,
                    Some(Place::Room(r)) => room.is_some_and(|x| x.path == *r),
                    None => false,
                };
                let others = room.map_or(0, |r| s.clients.values().filter(|c| c.place == Place::Room(r.path.clone())).count().saturating_sub(yours as usize));
                let mut v = json!({
                    "name": p.name, "path": p.path.to_string_lossy(), "duration": p.duration,
                    "modified_minutes_ago": p.modified.elapsed().map_or(0, |t| t.as_secs() / 60),
                });
                for (k, on) in [("in_window", in_window), ("yours", yours), ("other_agents", others > 0)] {
                    if on {
                        v[k] = json!(true);
                    }
                }
                v
            })
            .collect();
        Ok(json!({ "projects": list }))
    }

    /// Work in another project, without touching the window; the server for it
    pub fn open(&self, srv: &McpServer, which: &str) -> Result<McpServer, String> {
        self.allowed()?;
        let all = self.hub.0.files.list();
        let hits: Vec<&Listed> = match all.iter().find(|p| same(&p.path, Path::new(which))) {
            Some(p) => vec![p],
            None => all.iter().filter(|p| p.name.to_lowercase() == which.trim().to_lowercase()).collect(),
        };
        let path = match hits[..] {
            [p] => p.path.clone(),
            [] => return Err(format!("There is no project '{which}'. See list_projects.")),
            _ => return Err(format!("Several projects are called '{which}'. Pass the path: {}", hits.iter().map(|p| p.path.display().to_string()).collect::<Vec<_>>().join(", "))),
        };
        self.sit(srv, &path)
    }

    pub fn create(&self, srv: &McpServer, name: &str) -> Result<McpServer, String> {
        self.allowed()?;
        let path = {
            let _door = lock(&self.hub.0.door);
            let (path, p) = self.hub.0.files.create(name)?;
            self.hub.add_room(&path, p);
            path
        };
        self.sit(srv, &path)
    }

    fn sit(&self, srv: &McpServer, path: &Path) -> Result<McpServer, String> {
        let in_window = |s: &State| !s.window.closed.load(Ordering::Relaxed) && s.window.path.as_ref().is_some_and(|w| same(w, path));
        let here = in_window(&self.hub.state());
        if !here {
            self.hub.open_room(path)?;
        }
        {
            let mut s = self.hub.state();
            let place = match s.rooms.iter().find(|r| same(&r.path, path)) {
                Some(r) => Place::Room(r.path.clone()),
                // the window has it, or took it over this moment
                None if in_window(&s) => Place::Window,
                None => return Err("The project was closed again. Try once more.".into()),
            };
            let Some(c) = s.clients.get_mut(&self.key) else { return Err("Connection closed".into()) };
            c.place = place;
            // what it knew was about the other project
            c.seen = None;
            *lock(&c.session) = Session::default();
        }
        Ok(self.hub.seat(srv, &self.key, true))
    }
}
