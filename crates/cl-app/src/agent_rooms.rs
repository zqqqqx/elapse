//! Agents in projects of their own: what the window does when its project is left while an agent
//! works in it, and the list of the agents working elsewhere. The work itself is in `cl_mcp::hub`.

use crate::app::{App, Screen};
use crate::loading::Loaded;
use crate::paths;
use crate::saving::{Job, Kind};
use crate::theme::{self, icon};
use crate::widgets;
use cl_core::*;
use cl_mcp::hub::{Listed, Projects};
use eframe::egui::{self, vec2, Color32, Rect, RichText, Sense};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::result::Result;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// What happens to agents working in the project the user leaves (setting)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnLeave {
    #[default]
    Ask,
    /// They go on in it without a window
    Stay,
    /// They go along to the next project
    Along,
    Stop,
}

impl OnLeave {
    pub const ALL: [(OnLeave, &'static str); 4] =
        [(OnLeave::Ask, "Ask each time"), (OnLeave::Stay, "Agent goes on there"), (OnLeave::Along, "Agent comes along"), (OnLeave::Stop, "Stop the agent")];
}

/// What was about to happen when the question came up
pub enum Then {
    Home,
    New,
    Template(Box<Project>),
    Recap(Box<Project>, String),
    Opened(PathBuf, Box<Loaded>, Option<Instant>),
}

pub struct Leaving {
    then: Then,
    names: Vec<String>,
    remember: bool,
}

/// The settings project files depend on, for the threads of the server
#[derive(Clone, Default, PartialEq)]
pub struct FileSettings {
    recent: Vec<PathBuf>,
    fps: Option<Rational>,
    channels: Option<Channels>,
    backup_every: Duration,
    backup_keep: usize,
}

/// Project files for the hub
#[derive(Default)]
struct Files {
    settings: Arc<Mutex<FileSettings>>,
    scans: crate::home::ScanCache,
    backups: Mutex<HashMap<PathBuf, Instant>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Projects for Files {
    fn list(&self) -> Vec<Listed> {
        let recent = lock(&self.settings).recent.clone();
        crate::home::scan_projects(&paths::projects_dir(), &recent, &self.scans)
            .into_iter()
            .map(|e| Listed { name: e.name, path: e.path, duration: e.duration.as_secs_f64(), modified: e.modified })
            .collect()
    }

    fn open(&self, path: &Path) -> Result<Project, String> {
        if paths::lock_held_by_other(&paths::lock_path(path), std::process::id()) {
            return Err(paths::OPEN_ELSEWHERE.into());
        }
        let p = crate::loading::load(path, &Default::default())?.project;
        self.take(path)?;
        let _ = crate::loading::convert_old_file(path, &p);
        Ok(p)
    }

    fn create(&self, name: &str) -> Result<(PathBuf, Project), String> {
        let dir = paths::projects_dir();
        let stem = paths::safe_name(name);
        if cl_core::rename::project_exists(&dir, stem.trim()) {
            return Err(format!("There is already a project '{name}'. Open it, or take another name."));
        }
        let mut p = Project::new(name);
        {
            let s = lock(&self.settings);
            p.settings.fps = s.fps.unwrap_or(p.settings.fps);
            p.settings.channels = s.channels.unwrap_or(p.settings.channels);
        }
        let path = cl_core::rename::project_file(&dir, stem.trim());
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        paths::write_atomic(&path, p.to_json()).map_err(|e| e.to_string())?;
        self.take(&path)?;
        Ok((path, p))
    }

    fn take(&self, path: &Path) -> Result<(), String> {
        let (lock_file, me) = (paths::lock_path(path), std::process::id());
        if paths::lock_held_by_other(&lock_file, me) {
            return Err(paths::OPEN_ELSEWHERE.into());
        }
        std::fs::write(lock_file, me.to_string()).map_err(|e| e.to_string())?;
        lock(&self.backups).insert(path.to_path_buf(), Instant::now());
        Ok(())
    }

    fn save(&self, path: &Path, project: &Project) -> Result<(), String> {
        if !paths::may_write(path, None, std::process::id()) {
            return Err(paths::OPEN_ELSEWHERE.into());
        }
        let job = |kind| Job { kind, path: path.to_path_buf(), project: project.clone(), revision: 0 };
        crate::saving::write(&job(Kind::Project))?;
        let (every, keep) = {
            let s = lock(&self.settings);
            (s.backup_every, s.backup_keep)
        };
        let mut b = lock(&self.backups);
        if b.get(path).is_none_or(|t| t.elapsed() >= every) {
            b.insert(path.to_path_buf(), Instant::now());
            drop(b);
            if let Err(e) = crate::saving::write(&job(Kind::Backup { keep })) {
                log::warn!(target: "project", "backup not written: {e}");
            }
        }
        Ok(())
    }

    fn close(&self, path: &Path) {
        lock(&self.backups).remove(path);
        paths::free_lock(&paths::lock_path(path));
    }
}

pub fn hub(doc: Arc<Mutex<Document>>, memory: &cl_mcp::Memory, ctx: &egui::Context) -> (cl_mcp::hub::Hub, Arc<Mutex<FileSettings>>) {
    let files = Files::default();
    let settings = files.settings.clone();
    let hub = cl_mcp::hub::Hub::new(doc, Box::new(files), memory);
    let ctx = ctx.clone();
    hub.on_change(move || ctx.request_repaint());
    (hub, settings)
}

/// "Claude, Codex"
fn names(l: &[String]) -> String {
    let mut l: Vec<&str> = l.iter().map(String::as_str).filter(|n| *n != "unknown").collect();
    l.sort();
    l.dedup();
    if l.is_empty() { crate::tr("Agent") } else { l.join(", ") }
}

impl App {
    /// Every frame: tell the hub what the window shows, and take over what it knows.
    pub fn agent_rooms_tick(&mut self, ctx: &egui::Context) {
        let now = FileSettings {
            recent: self.settings.recent.clone(),
            fps: Some(self.settings.new_fps),
            channels: Some(self.settings.new_channels),
            backup_every: Duration::from_secs(self.settings.backup_minutes.max(1) as u64 * 60),
            backup_keep: self.settings.backup_keep,
        };
        {
            let mut s = lock(&self.agent_files);
            if *s != now {
                *s = now;
            }
        }
        self.hub.allow_opening(self.settings.mcp_open_projects);
        self.hub.window_closed(self.screen != Screen::Editor);
        self.hub.window_path(self.project_path.as_deref().filter(|_| self.screen == Screen::Editor));
        let before: Vec<PathBuf> = std::mem::replace(&mut self.agent_rooms, self.hub.rooms()).into_iter().map(|r| r.path).collect();
        // on the start page: a project an agent made shows up, and its length follows the work
        let (id, t) = (egui::Id::new("agent-rooms-scan"), ctx.input(|i| i.time));
        let due = self.agent_rooms.iter().any(|r| r.working) && t - ctx.data(|d| d.get_temp::<f64>(id)).unwrap_or(0.0) > 5.0;
        if self.screen == Screen::Home && (due || self.agent_rooms.iter().any(|r| !before.contains(&r.path))) {
            ctx.data_mut(|d| d.insert_temp(id, t));
            self.home.refresh();
        }
        if !self.agent_rooms.is_empty() {
            // "2 min ago"
            ctx.request_repaint_after(Duration::from_secs(10));
        }
        self.leaving_dialog(ctx);
        self.guard_agents_close(ctx);
    }

    /// Must the user say first what happens to the agents in the project about to be left?
    pub(crate) fn agents_hold(&mut self) -> bool {
        if self.on_leave.is_some() {
            return false;
        }
        let at_work = self.screen == Screen::Editor && !self.hub.at_work().is_empty();
        let how = if at_work { self.settings.mcp_on_leave } else { OnLeave::Along };
        if how == OnLeave::Ask {
            return true;
        }
        self.on_leave = Some(how);
        false
    }

    pub(crate) fn ask_about_agents(&mut self, then: Then) {
        self.leaving = Some(Leaving { then, names: self.hub.at_work(), remember: false });
    }

    /// Save and leave the open project, with its agents as decided. `false`: it stays open.
    pub(crate) fn leave_project(&mut self) -> bool {
        let how = self.on_leave.take().unwrap_or(OnLeave::Along);
        if how == OnLeave::Stay {
            // agents know the project itself, not the view into a compound
            self.leave_compound_to(0);
            if self.project_path.is_none() {
                // also an empty one: the agent is about to fill it
                let p = self.default_project_path();
                if self.write_project(&p) {
                    self.project_path = Some(p);
                }
            }
        }
        if !self.flush_before_leaving() {
            return false;
        }
        match how {
            OnLeave::Stop => self.hub.stop(None),
            OnLeave::Stay => self.hand_over(),
            _ => {}
        }
        true
    }

    fn hand_over(&mut self) {
        let Some(path) = self.project_path.clone() else { return };
        let next = Arc::new(Mutex::new(Document::new(Project::new(""))));
        if let Err(e) = self.hub.park(&path, next.clone(), self.saved_revision) {
            self.toast_err(format!("The agent could not go on in its project: {e}"));
            return;
        }
        self.doc = next;
        self.agent.follow(self.hub.window_activity());
        // the window holds nothing of it any more, so it cannot write over what the agent does
        self.project_path = None;
        self.set_doc(Project::new(""));
        self.saved_revision = self.revision;
    }

    /// Opening `p`: take over the document an agent works on, as it is. `false`: none does.
    pub(crate) fn join_agent(&mut self, p: &Path) -> bool {
        let room = self.hub.enter(p);
        self.agent.follow(self.hub.window_activity());
        let Some(room) = room else { return false };
        {
            let mut d = lock(&room.doc);
            while d.leave() {}
        }
        self.take_doc(room.doc.clone());
        self.saved_revision = room.saved();
        true
    }

    fn leaving_dialog(&mut self, ctx: &egui::Context) {
        let Some(l) = &mut self.leaving else { return };
        let (mut how, mut stay_here) = (None, false);
        let text = crate::tr(format!("{} is still working in “{}”. What should happen to the work there?", names(&l.names), self.project.name));
        let m = crate::dialog::modal(ctx, "agent-leaving").show(ctx, |ui| {
            ui.set_width(440.0);
            stay_here |= crate::dialog::title(ui, "An agent is working here");
            ui.label(text);
            ui.add_space(8.0);
            for (o, icon_, name, hint) in [
                (OnLeave::Stay, icon::ROBOT, "Let it go on here", "It works on in the background, and Elapse saves the project."),
                (OnLeave::Along, icon::ARROW_RIGHT, "Take it along", "It works in the project you open next."),
                (OnLeave::Stop, icon::STOP_CIRCLE, "Stop it", "It can change nothing until you ask it to go on."),
            ] {
                if choice(ui, icon_, name, hint) {
                    how = Some(o);
                }
            }
            ui.add_space(4.0);
            widgets::check(ui, &mut l.remember, crate::tr("Do not ask again"));
            stay_here |= crate::dialog::footer(ui, |ui| ui.add(theme::secondary("Cancel")).clicked());
        });
        if let Some(how) = how {
            let Some(l) = self.leaving.take() else { return };
            if l.remember {
                self.settings.mcp_on_leave = how;
                self.settings.save();
            }
            self.on_leave = Some(how);
            match l.then {
                Then::Home => self.go_home(),
                Then::New => {
                    self.new_project();
                }
                Then::Template(p) => self.new_from_project(*p),
                Then::Recap(p, done) => self.new_recap(*p, done),
                Then::Opened(path, loaded, t0) => self.apply_loaded(&path, *loaded, t0),
            }
        } else if stay_here || m.should_close() {
            self.leaving = None;
        }
    }

    /// Who works in which project right now, in the window or without
    pub(crate) fn agents_at_work(&self) -> Vec<(String, String)> {
        self.agent_rooms
            .iter()
            .filter(|r| r.working)
            .map(|r| (names(&r.clients), r.name.clone()))
            .chain(Some(self.hub.at_work()).filter(|l| !l.is_empty()).map(|l| (names(&l), self.project.name.clone())))
            .collect()
    }

    /// Quitting while agents work: ask first. Everything is saved either way.
    fn guard_agents_close(&mut self, ctx: &egui::Context) {
        let working = self.agents_at_work();
        let close = ctx.input(|i| i.viewport().close_requested());
        // the question about a running export, or the way to the start page, comes first
        if close && !self.agents_quit.1 && !working.is_empty() && !self.export.asks_close() && !self.close_held {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.agents_quit.0 = true;
        }
        if !self.agents_quit.0 {
            return;
        }
        let (mut quit, mut stay) = (working.is_empty(), false);
        let m = crate::dialog::modal(ctx, "agents-quit").show(ctx, |ui| {
            ui.set_width(380.0);
            stay |= crate::dialog::title(ui, "Agents are still working – quit anyway?");
            for (who, project) in &working {
                ui.label(format!("{}  {who} · {project}", icon::ROBOT));
            }
            ui.add_space(4.0);
            ui.label(RichText::new(crate::tr("What they have done so far is saved.")).small().color(theme::TEXT_DIM()));
            let (q, c) = crate::dialog::buttons(ui, theme::danger("Quit Elapse"), true);
            quit |= q;
            stay |= c;
        });
        if quit {
            self.agents_quit = (false, true);
            if std::mem::take(&mut self.restart_after) {
                crate::update::restart(ctx);
                return;
            }
            ctx.data_mut(|d| d.insert_temp(egui::Id::new(crate::app::EXPLICIT_QUIT), true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if stay || m.should_close() {
            self.agents_quit.0 = false;
            self.restart_after = false;
        }
    }

    /// On exit: save and close the projects without a window; what cannot be saved goes into the backups.
    pub(crate) fn close_agent_rooms(&mut self) {
        for r in self.hub.close_all() {
            let project = lock(&r.doc).project().clone();
            crate::saving::rescue(&Job { kind: Kind::Project, path: r.path, project, revision: 0 });
        }
    }

    /// In the title bar: how many projects agents work in without the window, and the list.
    pub(crate) fn agents_badge(&mut self, ui: &mut egui::Ui) {
        let pop = egui::Id::new("agents-list");
        if self.agent_rooms.is_empty() {
            ui.memory_mut(|m| {
                if m.is_popup_open(pop) {
                    m.close_popup();
                }
            });
            return;
        }
        let n = self.agent_rooms.len();
        let working = self.agent_rooms.iter().any(|r| r.working);
        let failed = self.agent_rooms.iter().any(|r| r.error.is_some());
        let col = if failed { theme::DANGER_TEXT() } else if working { crate::agent_live::color() } else { theme::TEXT_DIM() };
        let b = ui
            .add(egui::Button::new(RichText::new(format!("{} {n}", icon::ROBOT)).size(theme::FS_UI).color(col)).frame(false))
            .on_hover_text(crate::tr(theme::count_text(n, "An agent has another project open", "Agents have {} other projects open")));
        if b.clicked() {
            ui.memory_mut(|m| m.toggle_popup(pop));
        }
        let (mut open, mut stop) = (None, None);
        egui::popup::popup_below_widget(ui, pop, &b, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
            ui.set_min_width(340.0);
            for r in &self.agent_rooms {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(210.0);
                        ui.add(egui::Label::new(RichText::new(&r.name).size(theme::FS_TEXT)).truncate());
                        let what = match (&r.error, &r.last) {
                            (Some(e), _) => format!("{}: {}", crate::tr("Not saved"), crate::tr(e)),
                            (_, Some(e)) if e.ended.is_none() => crate::agent_live::text(e),
                            (_, Some(e)) => format!("{} · {}", names(&r.clients), crate::tr(crate::home::ago(SystemTime::now() - e.ended.unwrap_or(e.started).elapsed()))),
                            _ => names(&r.clients),
                        };
                        ui.add(egui::Label::new(RichText::new(what).small().color(theme::TEXT_DIM())).truncate());
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::icon_button(ui, icon::STOP_CIRCLE, "Stop the agent", true, false).clicked() {
                            stop = Some(r.path.clone());
                        }
                        if ui.add(theme::secondary("Open")).clicked() {
                            open = Some(r.path.clone());
                        }
                    });
                });
                ui.add_space(4.0);
            }
        });
        if let Some(p) = stop {
            self.hub.stop(Some(&p));
        }
        if let Some(p) = open {
            ui.memory_mut(|m| m.close_popup());
            self.open_project(&p);
        }
    }

    /// "Agent" on the picture of a project one works in
    pub(crate) fn agent_mark(&self, p: &egui::Painter, thumb: Rect, path: &Path) {
        if !self.agent_rooms.iter().any(|r| r.path == path) {
            return;
        }
        let small = thumb.width() < 100.0;
        let t = if small { icon::ROBOT.to_string() } else { format!("{} {}", icon::ROBOT, crate::tr("Agent")) };
        let g = p.layout_no_wrap(t, egui::FontId::proportional(theme::FS_HINT), Color32::WHITE);
        let r = Rect::from_min_size(thumb.min + vec2(5.0, 5.0), g.size() + vec2(8.0, 4.0));
        p.rect_filled(r, theme::R_CTRL, Color32::from_rgb(0x5B, 0x34, 0xB5));
        p.galley(r.min + vec2(4.0, 2.0), g, Color32::WHITE);
    }

    /// A project file must not be renamed or deleted under an agent.
    pub(crate) fn agent_has(&mut self, p: &Path) -> bool {
        let open = self.hub.is_open(p);
        if open {
            self.toast_err("An agent is working in this project. Stop it first (top right).");
        }
        open
    }
}

/// A row to click: icon, name and what it means
fn choice(ui: &mut egui::Ui, glyph: &str, name: &str, hint: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, crate::tr(name)));
    let bg = if resp.hovered() || resp.has_focus() { theme::BG_HOVER() } else { theme::BG_RAISED() };
    let p = ui.painter();
    p.rect_filled(r, theme::R_CARD, bg);
    let at = |x: f32, y: f32| egui::pos2(r.left() + x, r.center().y + y);
    p.text(at(22.0, 0.0), egui::Align2::CENTER_CENTER, glyph, egui::FontId::proportional(18.0), theme::TEXT());
    p.text(at(44.0, -9.0), egui::Align2::LEFT_CENTER, crate::tr(name), egui::FontId::proportional(theme::FS_TEXT), theme::TEXT());
    p.text(at(44.0, 9.0), egui::Align2::LEFT_CENTER, crate::tr(hint), egui::FontId::proportional(theme::FS_HINT), theme::TEXT_DIM());
    ui.add_space(4.0);
    resp.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::saving::tests::TestApp;
    use serde_json::{json, Value};
    use std::io::{Read, Write};

    /// A client as agents connect: over HTTP, known by its session
    struct Agent {
        port: u16,
        token: String,
        session: String,
    }

    impl Agent {
        fn new(app: &App) -> Self {
            let m = app.mcp.as_ref().unwrap();
            let mut a = Agent { port: m.port, token: m.token.clone(), session: String::new() };
            let (head, _) = a.post(json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"clientInfo":{"name":"Tester"}}}));
            a.session = head.lines().find_map(|l| l.strip_prefix("Mcp-Session-Id: ")).unwrap().into();
            a
        }
        fn post(&self, body: Value) -> (String, Value) {
            let body = body.to_string();
            let mut c = std::net::TcpStream::connect(("127.0.0.1", self.port)).unwrap();
            c.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
            write!(c, "POST /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {}\r\nMcp-Session-Id: {}\r\nContent-Length: {}\r\n\r\n{body}", self.token, self.session, body.len()).unwrap();
            let mut r = String::new();
            c.read_to_string(&mut r).unwrap();
            let (head, body) = r.split_once("\r\n\r\n").unwrap();
            (head.into(), serde_json::from_str(body).unwrap())
        }
        fn call(&self, name: &str, args: Value) -> Result<Value, String> {
            let r = self.post(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}})).1["result"].clone();
            if r["isError"] == true { Err(r["content"][0]["text"].as_str().unwrap().into()) } else { Ok(r["structuredContent"].clone()) }
        }
        fn text(&self, t: &str) {
            self.call("add_text", json!({"text": t, "start": 0, "duration": 2})).unwrap();
        }
        fn project(&self) -> String {
            self.call("project_info", json!({})).unwrap()["name"].as_str().unwrap().into()
        }
    }

    fn clips(p: &Project) -> usize {
        p.timeline.tracks.iter().map(|t| t.clips.len()).sum()
    }

    fn on_disk(p: &Path) -> usize {
        clips(&Project::from_json(&std::fs::read_to_string(p).unwrap()).unwrap())
    }

    /// Editor with the saved project "A" and the server on
    fn app_with_a() -> (TestApp, PathBuf) {
        let mut app = crate::saving::tests::test_app();
        std::fs::create_dir_all(paths::projects_dir()).unwrap();
        let a = cl_core::rename::project_file(&paths::projects_dir(), "A");
        app.set_doc(Project::new("A"));
        app.project_path = Some(a.clone());
        app.screen = Screen::Editor;
        app.settings.mcp_port = 0;
        app.start_mcp();
        frame(&mut app);
        (app, a)
    }

    fn frame(app: &mut App) {
        let ctx = app.ui_ctx.clone();
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1500.0, 900.0))), ..Default::default() };
        let _ = ctx.run(raw, |ctx| eframe::App::update(app, ctx, &mut eframe::Frame::_new_kittest()));
    }

    fn open(app: &mut App, p: &Path) {
        app.open_project(p);
        let t = Instant::now();
        while app.load.is_some() && app.leaving.is_none() {
            assert!(t.elapsed() < Duration::from_secs(60), "not loaded");
            frame(app);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn an_agent_goes_on_without_the_window_and_is_joined_again() {
        let (mut app, a) = app_with_a();
        let agent = Agent::new(&app);
        agent.text("one");
        frame(&mut app);
        // asked first, nothing happens until the answer
        app.go_home();
        assert!(app.leaving.is_some() && app.screen == Screen::Editor);
        frame(&mut app);
        app.leaving = None;
        app.on_leave = Some(OnLeave::Stay);
        app.go_home();
        frame(&mut app);
        assert!(app.screen == Screen::Home && app.agent_rooms.len() == 1 && app.agent_rooms[0].working);
        assert!(app.project_path.is_none() && paths::lock_path(&a).exists());

        // the window makes another project meanwhile
        assert!(app.new_project());
        app.apply(EditOp::AddTrack { kind: TrackKind::Audio });
        agent.text("two");
        frame(&mut app);
        assert!(agent.project() == "A" && clips(&app.project) == 0);
        assert!(app.agent_has(&a), "no renaming or deleting under it");

        // opened again: the same document with all its steps, and live
        open(&mut app, &a);
        assert!(app.project_path.as_deref() == Some(&*a) && clips(&app.project) == 2, "{:?}", app.project.name);
        assert!(app.hub.rooms().is_empty() && app.revision == app.saved_revision);
        agent.text("three");
        app.sync_project();
        assert_eq!(clips(&app.project), 3);
        for _ in 0..3 {
            app.undo_step().unwrap();
        }
        app.redo_step().unwrap();
        agent.text("four");

        // once more, and then Elapse ends
        app.sync_project();
        app.on_leave = Some(OnLeave::Stay);
        assert!(app.new_project());
        agent.text("five");
        app.close_agent_rooms();
        assert_eq!(on_disk(&a), 3);
        assert!(!paths::lock_path(&a).exists(), "lock released");
    }

    /// Agents tell the user where to click: every label in their guide must be one the program shows.
    #[test]
    fn the_guide_for_agents_names_real_labels() {
        let de = |en: &str| cl_i18n::tr_in(cl_i18n::Lang::De, en);
        let guide = cl_mcp::guide_text("window").unwrap();
        let mut n = 0;
        for part in guide.split('“').skip(1) {
            let Some((en, rest)) = part.split_once("” (German: „") else { continue };
            let want = if en == "Leaving" { de("Leaving~project") } else { de(en) };
            assert_eq!(rest, want, "“{en}”");
            n += 1;
        }
        assert!(n >= 20, "{n}");
    }

    #[test]
    fn the_remembered_answer_is_used_without_asking() {
        let (mut app, a) = app_with_a();
        let agent = Agent::new(&app);
        agent.text("one");
        frame(&mut app);
        app.settings.mcp_on_leave = OnLeave::Stop;
        app.go_home();
        assert!(app.leaving.is_none() && app.screen == Screen::Home && app.hub.rooms().is_empty());
        assert_eq!(on_disk(&a), 1);
        assert!(agent.call("list_projects", json!({})).unwrap_err().contains("stopped you"));
        // the user lets it go on, in what the window shows then
        app.settings.mcp_on_leave = OnLeave::Along;
        assert!(app.new_project());
        frame(&mut app);
        agent.call("project_info", json!({"go_on": true})).unwrap();
        agent.text("x");
        frame(&mut app);
        assert_eq!(clips(&app.project), 1);
        assert!(app.new_project(), "along: no question");
        assert!(agent.call("project_info", json!({})).unwrap()["project_changed"].is_string());
    }

    #[test]
    fn agents_open_and_make_projects_in_the_background() {
        let (mut app, _) = app_with_a();
        let agent = Agent::new(&app);
        let v = agent.call("open_project", json!({"new": "Made by agent"})).unwrap();
        assert!(v["in_window"] == false && v["name"] == "Made by agent", "{v}");
        agent.text("one");
        frame(&mut app);
        let made = app.agent_rooms[0].path.clone();
        assert!(made.starts_with(paths::projects_dir()) && paths::lock_path(&made).exists());
        assert!(agent.call("open_project", json!({"new": "Made by agent"})).unwrap_err().contains("already"));
        // another window has it: not opened a second time
        let b = cl_core::rename::project_file(&paths::projects_dir(), "B");
        std::fs::write(&b, Project::new("B").to_json()).unwrap();
        let mut other = paths::other_window_lock(&b);
        let e = agent.call("open_project", json!({"project": "B"})).unwrap_err();
        let _ = other.kill();
        let _ = other.wait();
        assert!(e.contains("another Elapse window"), "{e}");
        assert_eq!(agent.project(), "Made by agent", "it stays where it was");
        // quitting asks while it works
        let ctx = app.ui_ctx.clone();
        let mut raw = egui::RawInput::default();
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
        let out = ctx.run(raw, |ctx| app.agent_rooms_tick(ctx));
        assert!(app.agents_quit.0 && out.viewport_output[&egui::ViewportId::ROOT].commands.contains(&egui::ViewportCommand::CancelClose));
        // switched off: saved and closed
        app.stop_mcp();
        assert!(app.hub.rooms().is_empty() && on_disk(&made) == 1 && !paths::lock_path(&made).exists());
    }
}
