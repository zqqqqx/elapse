//! What an MCP client is doing right now, shown in the open window: its own playhead in the timeline
//! with a short text, changed clips glowing up, the picture it looks at, and a note in the title bar.
//! All of it only while something happens over MCP and [`HOLD`] longer; nothing here can be clicked
//! and nothing slows the client down. It is controlled from the client's own program.

use crate::app::App;
use crate::theme;
use cl_core::*;
use cl_mcp::activity::{Activity, Entry, Kind};
use eframe::egui::{self, pos2, vec2, Color32, Rect, Stroke};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// Stays this long after the last call: most calls take milliseconds and would only flicker
const HOLD: f64 = 1.0;
/// Each action is readable at least this long, even if the next one is there already …
const MIN_SHOWN: f64 = 0.6;
/// … but the display never falls further behind than this many
const MAX_BEHIND: usize = 3;
/// Changed clips stay marked
const GLOW: f64 = 1.1;
/// The user counts as editing alongside this long after a step of their own …
const ALONGSIDE: Duration = Duration::from_secs(60);
/// … while the last call is not older than this (a client thinks between its calls)
const AT_WORK: Duration = Duration::from_secs(120);
/// No jump this long after a click, key or wheel in the window
const TOUCHED: f64 = 10.0;

#[derive(Default)]
pub struct AgentLive {
    activity: Option<Arc<Activity>>,
    seen: u64,
    waiting: VecDeque<u64>,
    /// Entries still of interest, by number
    known: HashMap<u64, Entry>,
    /// Shown entry and since when (UI time)
    cur: Option<(u64, f64)>,
    /// End of the shown entry as noticed here (UI time)
    ended: Option<f64>,
    /// Playhead: from, to, start of the glide
    pos: Option<(f64, f64, f64)>,
    glow: HashMap<ClipId, f64>,
    /// Clips on their way to another place in the picture: from where, since when
    moves: HashMap<ClipId, (Transform, f64)>,
    pic: Option<(u64, egui::TextureHandle)>,
    /// Place the timeline should show next (s) and a clip there; taken by the timeline
    pub view: Option<(f64, f64, Option<ClipId>)>,
    /// Last step of the user themselves
    own_step: Option<SystemTime>,
    /// Last click, key or wheel (UI time)
    touched: Option<f64>,
    /// Revision the user made by undoing: nothing of the agent's to show
    undone: u64,
}

/// Own color, also when the user's playhead is violet
pub(crate) fn color() -> Color32 {
    let (dark, light) = (Color32::from_rgb(0xA9, 0x8B, 0xFA), Color32::from_rgb(0x74, 0x45, 0xD6));
    if theme::SIGNAL() == dark || theme::SIGNAL() == light {
        return if theme::dark() { Color32::from_rgb(0x4F, 0xC3, 0xD9) } else { Color32::from_rgb(0x0E, 0x7C, 0x93) };
    }
    if theme::dark() { dark } else { light }
}

/// Text of an action, translated
pub(crate) fn text(e: &Entry) -> String {
    let s = match (e.kind, e.removed) {
        (Kind::Cut, Some(t)) => format!("Agent removed {:.1} s", t.as_secs_f64()),
        (k, _) => match k {
            Kind::Read => "Agent is reading",
            Kind::Listen => "Agent is listening",
            Kind::Look => "Agent is looking",
            Kind::Cut => "Agent is cutting",
            Kind::Edit => "Agent is editing",
            Kind::Move => "Agent is moving a clip",
            Kind::Add => "Agent is adding",
            Kind::Check => "Agent is checking cuts",
            Kind::Render => "Agent is rendering a preview",
            Kind::Export => "Agent is exporting",
            Kind::Undo => "Agent is undoing",
        }
        .to_string(),
    };
    crate::tr(s)
}

/// Clips whose look or content changed between two states; those that only moved along are none.
pub fn changed(old: &Project, new: &Project) -> Vec<ClipId> {
    let before: HashMap<ClipId, &Clip> = old.timeline.tracks.iter().flat_map(|t| &t.clips).map(|c| (c.id, c)).collect();
    new.timeline
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .filter(|c| {
            before.get(&c.id).is_none_or(|b| {
                let mut b = (*b).clone();
                b.start = c.start;
                b != **c
            })
        })
        .map(|c| c.id)
        .collect()
}

impl AgentLive {
    pub fn follow(&mut self, a: Arc<Activity>) {
        *self = Self { activity: Some(a), ..Default::default() };
    }

    /// The user has the window to themselves: the agent works in the background, or both edit at
    /// the same time. View, playhead and player then stay as they are.
    pub fn quiet(&self) -> bool {
        self.activity.as_ref().is_some_and(|a| a.background()) || self.alongside()
    }

    fn alongside(&self) -> bool {
        let fresh = |t: SystemTime| t.elapsed().is_ok_and(|t| t < ALONGSIDE);
        self.own_step.is_some_and(fresh) && self.activity.as_ref().is_some_and(|a| a.active(AT_WORK))
    }

    /// Is the user busy with the window right now?
    pub fn hands_on(&self, now: f64) -> bool {
        self.touched.is_some_and(|t| now - t < TOUCHED)
    }

    /// Called whenever the project changed
    pub fn note_steps(&mut self, d: &Document) {
        let own = d.undo_entries().iter().rev().find(|e| e.source == OpSource::Ui).map(|e| e.at);
        self.own_step = self.own_step.max(own);
    }

    /// Undone or redone by the user, not by the agent?
    pub fn by_user(&self, revision: u64) -> bool {
        self.undone == revision
    }

    /// Mark what an MCP step changed (called with both states when the project is taken over)
    pub fn project_changed(&mut self, old: &Project, new: &Project, now: f64) {
        let list = changed(old, new);
        // undo and raw ops name no place: where something changed
        let named = self.activity.as_ref().is_some_and(|a| a.since(0).last().is_some_and(|e| e.range.is_some()));
        if !named {
            if let Some((_, c)) = list.iter().filter_map(|c| new.find_clip(*c)).min_by_key(|c| c.1.start) {
                self.view = Some((c.start.as_secs_f64(), c.end().as_secs_f64(), Some(c.id)));
            }
        }
        for c in list {
            self.glow.insert(c, now);
            if let (Some((_, a)), Some((_, b))) = (old.find_clip(c), new.find_clip(c)) {
                if a.transform != b.transform && a.keyframes == b.keyframes {
                    let from = self.transform(c, a.transform, now);
                    self.moves.insert(c, (from, now));
                }
            }
        }
    }

    /// Where clip `c` is drawn while it glides to `to`
    pub fn transform(&self, c: ClipId, to: Transform, now: f64) -> Transform {
        let Some((from, t0)) = self.moves.get(&c) else { return to };
        let g = |a: f32, b: f32| theme::glide_at(a, b, (now - t0) as f32, theme::anim(theme::MOTION_SLOW));
        Transform { x: g(from.x, to.x), y: g(from.y, to.y), scale: g(from.scale, to.scale), rotation_deg: g(from.rotation_deg, to.rotation_deg) }
    }

    /// Next state; returns the seconds until it has to be drawn again.
    fn step(&mut self, now: f64) -> Option<f64> {
        let act = self.activity.clone()?;
        let entries = act.since(self.seen);
        for e in entries {
            if e.seq > self.seen {
                self.seen = e.seq;
                self.waiting.push_back(e.seq);
            }
            self.known.insert(e.seq, e);
        }
        // `since` leaves out what is seen and done: ask for the known ones again
        for e in act.since(0) {
            if let Some(k) = self.known.get_mut(&e.seq) {
                *k = e;
            }
        }
        while self.waiting.len() > MAX_BEHIND {
            self.waiting.pop_front();
        }
        let mut next: Option<f64> = None;
        let mut again = |t: f64| next = Some(next.map_or(t, |n: f64| n.min(t)).max(0.001));
        if let Some((_, since)) = self.cur {
            let left = since + MIN_SHOWN - now;
            if left > 0.0 && !self.waiting.is_empty() {
                again(left);
            }
        }
        let free = self.cur.is_none_or(|c| now - c.1 >= MIN_SHOWN);
        // looking things up is over in a moment and does not hold back what changes the project
        let is_read = |n: &u64| self.known.get(n).is_some_and(|e| e.kind == Kind::Read);
        if self.waiting.iter().any(|n| !is_read(n)) {
            while self.waiting.front().is_some_and(is_read) {
                self.waiting.pop_front();
            }
        }
        let free = free || (!self.waiting.is_empty() && self.cur.as_ref().is_some_and(|c| is_read(&c.0) && self.waiting.iter().any(|n| !is_read(n))));
        if free {
            if let Some(n) = self.waiting.pop_front() {
                self.cur = Some((n, now));
                self.ended = None;
                for c in self.known.get(&n).into_iter().filter(|e| e.kind == Kind::Move).flat_map(|e| &e.clips) {
                    self.glow.insert(*c, now);
                }
                if let Some((a, _)) = self.known.get(&n).and_then(|e| e.range) {
                    let to = a.as_secs_f64();
                    let from = self.pos.map_or(to, |p| place(p, now));
                    self.pos = Some((from, to, now));
                    self.look_there();
                }
                again(MIN_SHOWN);
            }
        }
        // the place of a moved clip is only known at the end
        let to = self.entry().and_then(|e| e.range).map(|r| r.0.as_secs_f64());
        if let (Some(to), Some(p)) = (to, self.pos) {
            if (to - p.1).abs() > 1e-6 {
                self.pos = Some((place(p, now), to, now));
                self.look_there();
            }
        }
        if let Some((n, _)) = self.cur {
            if self.ended.is_none() && self.known.get(&n).is_none_or(|e| e.ended.is_some()) {
                self.ended = Some(now);
            }
            // a finished action gives way to one that still runs (job in the background)
            if self.ended.is_some() && self.waiting.is_empty() {
                if let Some(r) = self.known.values().filter(|e| e.ended.is_none()).map(|e| e.seq).max() {
                    self.cur = Some((r, now));
                    self.ended = None;
                }
            }
            if let Some(t) = self.ended {
                if now - t >= HOLD && self.waiting.is_empty() {
                    let (glow, moves) = (std::mem::take(&mut self.glow), std::mem::take(&mut self.moves));
                    *self = Self { activity: self.activity.take(), seen: self.seen, glow, moves, own_step: self.own_step, touched: self.touched, undone: self.undone, ..Default::default() };
                } else {
                    again(t + HOLD - now);
                }
            }
        }
        let keep = self.cur.map(|c| c.0);
        let waiting = &self.waiting;
        self.known.retain(|n, e| Some(*n) == keep || waiting.contains(n) || e.ended.is_none());
        self.glow.retain(|_, t| now - *t < GLOW);
        self.moves.retain(|_, m| now - m.1 < theme::anim(theme::MOTION_SLOW) as f64);
        if !self.glow.is_empty() || !self.moves.is_empty() || self.pos.is_some_and(|p| now - p.2 < theme::anim(theme::MOTION_SLOW) as f64) {
            again(0.001);
        }
        next
    }

    fn look_there(&mut self) {
        self.view = self.entry().and_then(|e| e.range.map(|r| (r.0.as_secs_f64(), r.1.as_secs_f64(), e.clips.first().copied())));
    }

    pub fn entry(&self) -> Option<&Entry> {
        self.known.get(&self.cur?.0)
    }

    /// 0…1 at the start and end of the display
    fn alpha(&self, now: f64) -> f32 {
        match self.ended {
            Some(t) if theme::animations_on() => ((t + HOLD - now) / theme::MOTION_SLOW as f64).clamp(0.0, 1.0) as f32,
            _ => 1.0,
        }
    }

    /// Strength of the mark on clip `c`
    pub fn glow(&self, c: ClipId, now: f64) -> f32 {
        self.glow.get(&c).map_or(0.0, |t| ((GLOW - (now - t)) / theme::MOTION_SLOW as f64).clamp(0.0, 1.0) as f32)
    }
}

fn place((from, to, t0): (f64, f64, f64), now: f64) -> f64 {
    let secs = theme::anim(theme::MOTION_SLOW);
    theme::glide_at(from as f32, to as f32, (now - t0) as f32, secs) as f64
}

impl App {
    pub(crate) fn redo_step(&mut self) -> Result<String> {
        let mut d = self.doc.lock().unwrap_or_else(|e| e.into_inner());
        // a step of their own that was undone comes back even if the agent has edited since
        let theirs = d.redo_entries().last().is_none_or(|e| matches!(e.source, OpSource::Mcp(_)));
        let r = if theirs && (self.agent.alongside() || d.redo_entries().is_empty()) { d.redo_own(|s| !matches!(s, OpSource::Mcp(_))) } else { d.redo() };
        self.agent.undone = d.revision();
        r
    }

    pub(crate) fn jump_steps(&mut self, steps: isize) -> usize {
        let mut d = self.doc.lock().unwrap_or_else(|e| e.into_inner());
        let n = d.step(steps);
        self.agent.undone = d.revision();
        n
    }

    /// Ctrl+Z. While an agent works alongside, the user takes back their own steps and keeps the
    /// agent's; otherwise the last step, whoever made it.
    pub(crate) fn undo_step(&mut self) -> Result<String> {
        let mut d = self.doc.lock().unwrap_or_else(|e| e.into_inner());
        let own = self.agent.alongside();
        let r = if own { d.undo_own(|s| !matches!(s, OpSource::Mcp(_))) } else { d.undo() };
        if own && r.is_ok() {
            // the next one is theirs again, however old
            self.agent.own_step = Some(SystemTime::now());
        }
        self.agent.undone = d.revision();
        r
    }

    pub fn agent_tick(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let hands = |e: &egui::Event| matches!(e, egui::Event::Key { .. } | egui::Event::MouseWheel { .. } | egui::Event::PointerButton { .. });
        if !self.side_presses.is_empty() || ctx.input(|i| i.pointer.any_down() || i.events.iter().any(hands)) {
            self.agent.touched = Some(now);
        }
        if let Some(t) = self.agent.step(now) {
            if t <= 0.002 {
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(t));
            }
            // fading out needs its frames
            if self.agent.ended.is_some_and(|e| e + HOLD - now < theme::MOTION_SLOW as f64 + 0.02) {
                ctx.request_repaint();
            } else if let Some(e) = self.agent.ended {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64((e + HOLD - now - theme::MOTION_SLOW as f64).max(0.001)));
            }
        }
        let Some((n, img)) = self.agent.entry().and_then(|e| Some((e.seq, e.image.clone()?))) else {
            // the picture stays as long as the agent keeps looking at things
            if self.agent.entry().is_none_or(|e| e.kind != Kind::Look) {
                self.agent.pic = None;
            }
            return;
        };
        if self.agent.pic.as_ref().is_none_or(|p| p.0 != n) {
            if let Ok(i) = image::load_from_memory(&img) {
                let i = i.thumbnail(640, 480).to_rgba8();
                let c = egui::ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], &i);
                self.agent.pic = Some((n, ctx.load_texture("agent-sees", c, egui::TextureOptions::LINEAR)));
            }
        }
    }

    /// Playhead of the agent, over everything but the user's own. `x` turns seconds into pixels.
    pub fn agent_playhead(&self, p: &egui::Painter, area: Rect, x: impl Fn(f64) -> f32, now: f64) {
        let (Some(e), Some(pos)) = (self.agent.entry(), self.agent.pos) else { return };
        if e.range.is_none() {
            return;
        }
        let mut p = p.with_clip_rect(area);
        p.multiply_opacity(self.agent.alpha(now));
        let col = color();
        if let Some((a, b)) = e.range.filter(|r| r.1 > r.0 && e.removed.is_none()) {
            let r = Rect::from_min_max(pos2(x(a.as_secs_f64()), area.top()), pos2(x(b.as_secs_f64()), area.bottom()));
            p.rect_filled(r, 0.0, col.gamma_multiply(0.07));
        }
        let px = x(place(pos, now));
        // out of view: the text waits at the edge, so it is clear where the agent is
        let inside = px >= area.left() && px <= area.right();
        if inside {
            p.line_segment([pos2(px, area.top()), pos2(px, area.bottom())], Stroke::new(1.2_f32, col));
        }
        let ink = if theme::dark() { Color32::from_rgb(0x14, 0x0E, 0x24) } else { Color32::WHITE };
        let g = p.layout_no_wrap(text(e), egui::FontId::proportional(theme::FS_HINT), ink);
        let size = g.size() + vec2(10.0, 4.0);
        let left = (px + 1.0).min(area.right() - size.x).max(area.left());
        let r = Rect::from_min_size(pos2(left, area.top() + 1.0), size);
        p.rect_filled(r, theme::R_CTRL, col);
        p.galley(r.center() - g.size() / 2.0, g, ink);
    }

    /// Frame around a clip that just changed over MCP
    pub fn agent_glow(&self, p: &egui::Painter, r: Rect, c: ClipId, now: f64) {
        let a = self.agent.glow(c, now);
        if a > 0.0 {
            let col = color();
            p.rect_filled(r, theme::R_CTRL, col.gamma_multiply(0.16 * a));
            p.rect_stroke(r, theme::R_CTRL, Stroke::new(1.5_f32, col.gamma_multiply(a)), egui::StrokeKind::Inside);
        }
    }

    /// Frame in the picture around a clip that just changed over MCP
    pub fn agent_outline(&self, p: &egui::Painter, corners: [egui::Pos2; 4], c: ClipId, now: f64) {
        let a = self.agent.glow(c, now);
        if a > 0.0 {
            p.add(egui::Shape::closed_line(corners.to_vec(), Stroke::new(2.0_f32, color().gamma_multiply(a))));
        }
    }

    /// Small picture of what the agent looks at, in the corner of the player
    pub fn agent_picture(&self, p: &egui::Painter, area: Rect, now: f64) {
        let Some((_, tex)) = &self.agent.pic else { return };
        if self.agent.entry().is_none() || area.width() < 260.0 || self.agent.quiet() {
            return;
        }
        let mut p = p.clone();
        p.multiply_opacity(self.agent.alpha(now));
        let s = tex.size_vec2();
        let k = ((area.width() * 0.28).min(240.0) / s.x).min(area.height() * 0.4 / s.y);
        let size = s * k;
        let r = Rect::from_min_size(pos2(area.right() - size.x - 10.0, area.top() + 10.0), size);
        let col = color();
        p.rect_filled(r.expand(3.0), theme::R_CARD, theme::BG_CARD());
        p.image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        p.rect_stroke(r.expand(3.0), theme::R_CARD, Stroke::new(1.5_f32, col), egui::StrokeKind::Inside);
        let g = p.layout_no_wrap(crate::tr("Agent sees"), egui::FontId::proportional(theme::FS_HINT), Color32::WHITE);
        let b = Rect::from_min_size(r.left_bottom() - vec2(0.0, g.size().y + 4.0), g.size() + vec2(8.0, 4.0));
        p.rect_filled(b, 0.0, Color32::from_black_alpha(170));
        p.galley(b.min + vec2(4.0, 2.0), g, Color32::WHITE);
    }

    /// Note in the title bar in place of the plug; `false` = nothing is happening
    pub fn agent_note(&self, ui: &mut egui::Ui) -> bool {
        let Some(e) = self.agent.entry() else { return false };
        let now = ui.input(|i| i.time);
        let (t, col, client) = (text(e), color(), e.client.clone());
        ui.scope(|ui| {
            ui.multiply_opacity(self.agent.alpha(now));
            let g = ui.painter().layout_no_wrap(t, egui::FontId::proportional(theme::FS_UI), theme::TEXT());
            let size = g.size() + vec2(24.0, 6.0);
            // other notes need the room (proxies, updates): only the dot, the text on hover
            if ui.available_width() < 22.0 {
                return;
            }
            if size.x + 8.0 > ui.available_width() {
                let (r, resp) = ui.allocate_exact_size(vec2(14.0, size.y), egui::Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, col);
                resp.on_hover_text(format!("{} ({client})", text(e)));
                return;
            }
            let (r, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
            ui.painter().rect_filled(r, r.height() / 2.0, col.gamma_multiply(0.18));
            ui.painter().circle_filled(pos2(r.left() + 10.0, r.center().y), 3.0, col);
            ui.painter().galley(pos2(r.left() + 18.0, r.center().y - g.size().y / 2.0), g, theme::TEXT());
            resp.on_hover_text(client);
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_clip(s: f64) -> Clip {
        Clip::new(ClipContent::Text(TextStyle::default()), Time::from_secs_f64(s), Time::from_secs_f64(1.0))
    }

    #[test]
    fn only_real_changes_glow() {
        let mut a = Project::new("A");
        let mut t = Track::new(TrackKind::Text);
        t.clips = vec![text_clip(0.0), text_clip(2.0), text_clip(4.0)];
        a.timeline.tracks.push(t);
        let mut b = a.clone();
        let c = &mut b.timeline.tracks[0].clips;
        c[0].duration = Time::from_secs_f64(0.5);
        c[1].start = Time::from_secs_f64(1.5); // moved along only
        c.push(text_clip(6.0));
        let want = vec![c[0].id, c[3].id];
        assert_eq!(changed(&a, &b), want);
        assert!(changed(&a, &a).is_empty());
    }

    /// Nothing without a call; every call is shown; a second after the last one it is gone.
    #[test]
    fn shown_only_around_a_call() {
        let srv = cl_mcp::McpServer::new(Arc::new(std::sync::Mutex::new(Document::new(Project::new("A")))), None);
        let mut l = AgentLive::default();
        assert_eq!(l.step(0.0), None);
        l.follow(srv.activity.clone());
        assert!(l.step(1.0).is_none() && l.entry().is_none());
        let call = |name: &str| srv.handle(serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":{"text":"x","start":2,"duration":1}}}));
        call("add_text");
        let wait = l.step(10.0).expect("draws again");
        assert!(wait <= HOLD && l.entry().unwrap().kind == Kind::Add);
        assert!(matches!(l.view.take(), Some((2.0, 3.0, Some(_)))), "the timeline goes there");
        // two quick ones: each its time, one after the other
        call("project_info");
        call("undo");
        l.step(10.1);
        assert_eq!(l.entry().unwrap().kind, Kind::Add);
        // the lookup in between does not hold it up
        l.step(10.7);
        assert_eq!(l.entry().unwrap().kind, Kind::Undo);
        assert!(l.step(11.3).is_some());
        l.step(11.8);
        assert!(l.entry().is_none() && l.step(11.9).is_none());
        call("project_info");
        l.step(13.0);
        assert_eq!(l.entry().unwrap().kind, Kind::Read);
        call("undo");
        l.step(13.05);
        assert_eq!(l.entry().unwrap().kind, Kind::Undo);
        // a flood is not played back for minutes
        for _ in 0..40 {
            call("project_info");
        }
        l.step(20.0);
        assert!(l.waiting.len() <= MAX_BEHIND);
    }

    /// A clip glides to its new place in the picture and is marked on the way.
    #[test]
    fn a_moved_clip_travels() {
        let mut a = Project::new("A");
        let mut t = Track::new(TrackKind::Text);
        t.clips = vec![text_clip(0.0)];
        a.timeline.tracks.push(t);
        let mut b = a.clone();
        let c = &mut b.timeline.tracks[0].clips[0];
        c.transform.x = 100.0;
        let (id, to) = (c.id, c.transform);
        let mut l = AgentLive::default();
        l.project_changed(&a, &b, 5.0);
        let x = |l: &AgentLive, t: f64| l.transform(id, to, t).x;
        assert!(l.glow(id, 5.1) > 0.9);
        if theme::animations_on() {
            assert_eq!(x(&l, 5.0), 0.0);
            assert!((1.0..99.0).contains(&x(&l, 5.0 + theme::MOTION_SLOW as f64 / 2.0)));
        }
        assert_eq!(x(&l, 5.0 + theme::MOTION_SLOW as f64), 100.0);
    }
}
