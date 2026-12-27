use crate::model::Project;
use crate::ops::{EditOp, OpOutput};
use crate::{CoreError, Result};
use serde::{Deserialize, Serialize};

/// Where a change came from. Shown in the history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "name", rename_all = "snake_case")]
pub enum OpSource {
    Ui,
    Mcp(String),
    Plugin(String),
}

#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub label: String,
    pub source: OpSource,
    /// Time of the change
    pub at: std::time::SystemTime,
    snapshot: Project,
    /// Revision this step led to (see [`Document::squash_since`])
    rev: u64,
}

/// Project + undo/redo history.
///
/// Stores full snapshots; large projects get fewer steps for it (see `apply`).
#[derive(Debug, Clone)]
pub struct Document {
    project: Project,
    undo: Vec<HistoryEntry>,
    redo: Vec<HistoryEntry>,
    /// Undone steps of the one who has not edited since, while the other one did
    aside: Vec<Undone>,
    revision: u64,
    /// Revision right after the last undo, redo or rollback (see [`Self::squash_since`])
    jumped: u64,
    /// Inside a transaction: has it made its history step yet? Later ops join that step at once
    /// (one entry each would push the oldest ones out, the transaction's own start among them), and
    /// the history is only cut to its length at the end: a failure must not cost the oldest step.
    joined: Option<bool>,
    /// Tells this document from the next one opened, whose revisions start at 0 again
    id: u64,
    pub max_history: usize,
}

/// An undone step that can still be made again after others edited
#[derive(Debug, Clone)]
struct Undone {
    /// `snapshot`: the project with the step
    step: HistoryEntry,
    without: Project,
}

impl Document {
    pub fn new(project: Project) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            project,
            undo: Vec::new(),
            redo: Vec::new(),
            aside: Vec::new(),
            revision: 0,
            jumped: 0,
            joined: None,
            max_history: 100,
        }
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    /// Number of this document within the process, from 1; the next project opened gets another one.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Incremented on every change. Useful to invalidate caches/views.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn apply(&mut self, op: EditOp, source: OpSource) -> Result<OpOutput> {
        // NaN/infinity would be saved as `null`, the project file would no longer load
        let json = serde_json::to_value(&op).map_err(|_| CoreError::InvalidValue)?;
        if serde_json::from_value::<EditOp>(json).is_err() {
            return Err(CoreError::InvalidValue);
        }
        let label = op.label();
        let before = self.project.clone();
        let r = op.apply(&mut self.project);
        // renders follow every change their content depends on (inner media, project size, fonts);
        // the ops change a compound's content only in create (which refreshes itself), an edit
        // anywhere else costs nothing here
        let p = &self.project;
        if r.is_ok() && !p.sequences.is_empty() && (p.settings != before.settings || p.media != before.media || p.project_fonts != before.project_fonts) {
            self.project.refresh_compounds();
        }
        match r {
            // Nothing changed (e.g. a field writes the same value again): no history step
            Ok(out) if self.project == before => Ok(out),
            Ok(out) => {
                self.aside.retain(|u| u.step.source != source);
                let mut without = before.clone();
                let mut kept = Vec::new();
                for step in self.redo.drain(..).rev() {
                    let with = step.snapshot.clone();
                    if step.source != source {
                        kept.push(Undone { step, without });
                    }
                    without = with;
                }
                self.aside.extend(kept.into_iter().rev());
                if let (Some(true), Some(e)) = (self.joined, self.undo.last_mut()) {
                    (e.label, e.source, e.at) = (label, source, std::time::SystemTime::now());
                    self.revision += 1;
                    return Ok(out);
                }
                self.joined = self.joined.map(|_| true);
                self.revision += 1;
                self.undo.push(HistoryEntry {
                    label,
                    source,
                    at: std::time::SystemTime::now(),
                    snapshot: before,
                    rev: self.revision,
                });
                if self.joined.is_none() {
                    self.trim();
                }
                Ok(out)
            }
            Err(e) => {
                self.project = before; // atomic: unchanged on error
                Err(e)
            }
        }
    }

    /// Drop the oldest steps beyond the history's length.
    fn trim(&mut self) {
        // A step is a full copy (measured ≈1.1 KB per clip): at most ≈100,000
        // clip copies (≈110 MB), at least 10 steps; up to 1000 clips it stays at 100
        let clips: usize = self.project.timelines().flat_map(|tl| &tl.tracks).map(|t| t.clips.len()).sum();
        let cap = (100_000 / clips.max(1)).max(10).min(self.max_history);
        if self.undo.len() > cap {
            self.undo.drain(..self.undo.len() - cap);
        }
    }

    /// Open compound `seq` (its content becomes `project().timeline`). No history step: the
    /// snapshots carry the open levels, so undo and redo return to the level an edit was made in.
    pub fn enter(&mut self, seq: crate::SequenceId) -> bool {
        let ok = self.project.enter_level(seq);
        if ok {
            self.level_changed();
        }
        ok
    }

    /// Close the innermost open compound: its render name follows the edits (and those of every
    /// compound around it), clips showing a now shorter content end with it. No history step.
    pub fn leave(&mut self) -> bool {
        let ok = self.project.leave_level();
        if ok {
            self.project.refresh_compounds();
            crate::ops::clamp_to_compounds(&mut self.project);
            self.level_changed();
        }
        ok
    }

    fn level_changed(&mut self) {
        self.revision += 1;
        // like an undo: the steps since an earlier revision are no longer all new ones
        self.jumped = self.revision;
    }

    pub fn undo(&mut self) -> Result<String> {
        let entry = self.undo.pop().ok_or(CoreError::NothingToUndo)?;
        self.joined = self.joined.map(|_| false);
        let label = entry.label;
        let current = std::mem::replace(&mut self.project, entry.snapshot);
        self.redo.push(HistoryEntry {
            label: label.clone(),
            source: entry.source,
            at: entry.at,
            snapshot: current,
            rev: entry.rev,
        });
        self.revision += 1;
        self.jumped = self.revision;
        Ok(label)
    }

    /// Undo the newest step whose source fits `own` and keep the later steps of others. Fails
    /// if one of those touched the same. Steps of which nothing is left (a clip moved, then
    /// deleted by another) are dropped on the way.
    pub fn undo_own(&mut self, own: impl Fn(&OpSource) -> bool) -> Result<String> {
        let rev = self.revision;
        loop {
            let before = self.project.clone();
            let r = self.undo_newest(&own);
            if r.is_err() || self.project != before {
                // the steps dropped on the way changed nothing
                self.renumber(rev, r.is_ok());
                return r;
            }
            self.redo.pop();
        }
    }

    fn undo_newest(&mut self, own: impl Fn(&OpSource) -> bool) -> Result<String> {
        let k = self.undo.iter().rposition(|e| own(&e.source)).ok_or(CoreError::NothingToUndo)?;
        if k + 1 == self.undo.len() {
            return self.undo();
        }
        let (before, after) = (&self.undo[k].snapshot, &self.undo[k + 1].snapshot);
        // (states between the step and `p`, oldest first)
        let since: Vec<&Project> = self.undo[k + 2..].iter().map(|e| &e.snapshot).collect();
        let less = |p: &Project, since: &[&Project]| crate::unpick::without(before, after, p, since).ok_or(CoreError::ChangedSince);
        let project = less(&self.project, &since)?;
        // the later steps must not bring it back when they are undone themselves
        let later = since.iter().enumerate().map(|(i, p)| less(p, &since[..i])).collect::<Result<Vec<_>>>()?;
        let entry = self.undo.remove(k);
        self.undo[k].snapshot = entry.snapshot;
        for (e, s) in self.undo[k + 1..].iter_mut().zip(later) {
            e.snapshot = s;
        }
        let current = std::mem::replace(&mut self.project, project);
        self.redo.push(HistoryEntry { label: entry.label.clone(), source: entry.source, at: entry.at, snapshot: current, rev: entry.rev });
        self.revision += 1;
        self.jumped = self.revision;
        Ok(entry.label)
    }

    /// Redo the step whose source fits `own` that was undone last, also when others have edited
    /// or undone since.
    pub fn redo_own(&mut self, own: impl Fn(&OpSource) -> bool) -> Result<String> {
        if self.redo.last().is_some_and(|e| own(&e.source)) {
            return self.redo();
        }
        let k = self.redo.iter().rposition(|e| own(&e.source));
        let i = self.aside.iter().rposition(|u| own(&u.step.source));
        let (with, without, from) = match (k, i) {
            (Some(k), _) => (&self.redo[k].snapshot, &self.redo[k + 1].snapshot, k + 1),
            (_, Some(i)) => (&self.aside[i].step.snapshot, &self.aside[i].without, 0),
            _ => return Err(CoreError::NothingToRedo),
        };
        // making a step is taking out its undoing
        let since: Vec<&Project> = self.redo[from..].iter().map(|e| &e.snapshot).collect();
        let more = |p: &Project, since: &[&Project]| crate::unpick::without(with, without, p, since).ok_or(CoreError::ChangedSince);
        let project = more(&self.project, &since)?;
        let later = since.iter().enumerate().map(|(i, p)| more(p, &since[..i])).collect::<Result<Vec<_>>>()?;
        for (e, s) in self.redo[from..].iter_mut().zip(later) {
            e.snapshot = s;
        }
        let step = match (k, i) {
            (Some(k), _) => self.redo.remove(k),
            (_, Some(i)) => self.aside.remove(i).step,
            _ => return Err(CoreError::NothingToRedo),
        };
        let snapshot = std::mem::replace(&mut self.project, project);
        self.revision += 1;
        self.undo.push(HistoryEntry { snapshot, rev: self.revision, ..step.clone() });
        self.jumped = self.revision;
        Ok(step.label)
    }

    pub fn redo(&mut self) -> Result<String> {
        let entry = self.redo.pop().ok_or(CoreError::NothingToRedo)?;
        let label = entry.label;
        let current = std::mem::replace(&mut self.project, entry.snapshot);
        self.revision += 1;
        self.undo.push(HistoryEntry {
            label: label.clone(),
            source: entry.source,
            at: entry.at,
            snapshot: current,
            rev: self.revision,
        });
        self.jumped = self.revision;
        Ok(label)
    }

    /// Several steps at once: `steps` < 0 undo, > 0 redo. Returns the number
    /// of steps actually performed.
    pub fn step(&mut self, steps: isize) -> usize {
        let mut n = 0;
        for _ in 0..steps.unsigned_abs() {
            let ok = if steps < 0 { self.undo().is_ok() } else { self.redo().is_ok() };
            if !ok {
                break;
            }
            n += 1;
        }
        n
    }

    /// Merge all steps since revision `rev` (noted before with [`Self::revision`]) into ONE,
    /// e.g. new track + clip in it: undo then takes back both.
    /// Label and source of the last step stay. After an undo or redo since `rev` (e.g. from MCP)
    /// nothing is merged – the newest steps would no longer all be new ones – and it returns false.
    /// The revision stays: views may have drawn each of them, and a number never comes back with
    /// other content.
    pub fn squash_since(&mut self, rev: u64) -> bool {
        if self.jumped > rev {
            return false;
        }
        let n = self.steps_since(rev);
        if n < 2 {
            return true;
        }
        let mut tail = self.undo.split_off(self.undo.len() - n);
        let mut last = tail.pop().expect("n >= 2");
        last.snapshot = tail.swap_remove(0).snapshot;
        self.undo.push(last);
        true
    }

    /// Undo steps made after revision `rev`. Not the difference of the revisions: steps merged
    /// before count once, or an older step would be merged along.
    fn steps_since(&self, rev: u64) -> usize {
        self.undo.iter().rev().take_while(|e| e.rev > rev).count()
    }

    /// Everything since `rev` counts as one change (`changed`) or none. Only for work behind one
    /// `&mut self`: nobody else can have seen the revisions in between, so `rev + 1` is still unused.
    fn renumber(&mut self, rev: u64, changed: bool) {
        let to = rev + changed as u64;
        if self.revision <= to {
            return;
        }
        self.revision = to;
        self.jumped = self.jumped.min(to);
        for e in self.undo.iter_mut().rev().take_while(|e| e.rev > to) {
            e.rev = to;
        }
    }

    /// `f` as ONE history step and one revision; if `f` fails or panics, project and revision stay
    /// as before and without a history entry (an already cleared redo stack stays empty). A revision
    /// that `f` reads is only good until it returns.
    pub fn transaction<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let rev = self.revision;
        let before = self.project.clone();
        let outer = self.joined;
        // the step of a transaction around this one takes the name of each op that joins it
        let named = self.undo.last().filter(|_| outer == Some(true)).map(|e| (e.label.clone(), e.source.clone(), e.at));
        self.joined = outer.or(Some(false));
        // others catch the panic and go on with this document: it must not stay in the transaction
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self)));
        if matches!(r, Ok(Ok(_))) {
            if outer.is_none() {
                self.joined = None;
                self.trim();
            }
            self.renumber(rev, true);
        } else {
            match (named, self.joined, self.undo.last_mut()) {
                (Some(n), Some(true), Some(e)) => (e.label, e.source, e.at) = n,
                // the step is this transaction's own
                (None, Some(true), _) => drop(self.undo.pop()),
                _ => {}
            }
            self.joined = outer;
            self.project = before;
            self.renumber(rev, false);
        }
        r.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    }

    /// [`Self::transaction`] whose history step is called `label` (otherwise the last op names it).
    pub fn transaction_as<T>(&mut self, label: &str, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let rev = self.revision;
        let r = self.transaction(f);
        if r.is_ok() && self.revision > rev && self.jumped <= rev {
            if let Some(e) = self.undo.last_mut() {
                e.label = label.to_string();
            }
        }
        r
    }

    /// Undoable steps (oldest first)
    pub fn undo_entries(&self) -> &[HistoryEntry] {
        &self.undo
    }

    /// Redoable steps (the next one last)
    pub fn redo_entries(&self) -> &[HistoryEntry] {
        &self.redo
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// History (oldest first) as (label, source).
    pub fn history(&self) -> impl Iterator<Item = (&str, &OpSource)> {
        self.undo.iter().map(|e| (e.label.as_str(), &e.source))
    }
}

#[cfg(test)]
mod tests {
    use crate::*;
    use std::path::PathBuf;

    fn media(dur_s: f64) -> MediaRef {
        MediaRef {
            id: MediaId::new(),
            path: PathBuf::from("clip.mp4"),
            kind: MediaKind::Video,
            duration: Time::from_secs_f64(dur_s),
            width: 1920,
            height: 1080,
            fps: Some(Rational::new(30, 1)),
            has_audio: true,
            audio_streams: 1,
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            has_alpha: false,
        }
    }

    fn video_clip(m: &MediaRef, start: f64, dur: f64) -> Clip {
        Clip::new(
            ClipContent::Media {
                media: m.id,
                kind: MediaKind::Video,
            },
            Time::from_secs_f64(start),
            Time::from_secs_f64(dur),
        )
    }

    fn doc_with_clip() -> (Document, ClipId) {
        let mut d = Document::new(Project::new("Test"));
        let m = media(10.0);
        d.apply(EditOp::ImportMedia { media: m.clone() }, OpSource::Ui)
            .unwrap();
        let out = d
            .apply(
                EditOp::AddClip {
                    track: None,
                    clip: video_clip(&m, 0.0, 10.0),
                },
                OpSource::Ui,
            )
            .unwrap();
        let OpOutput::Clip(id) = out else { panic!() };
        (d, id)
    }

    #[test]
    fn timing_duration_stops_at_source_end() {
        let (mut d, id) = doc_with_clip(); // source 10 s
        let s = Time::from_secs_f64;
        let set = |d: &mut Document, dur: f64, speed_src: f64| {
            d.apply(
                EditOp::SetClipTiming { clip: id, start: Time::ZERO, duration: s(dur), source_in: s(speed_src) },
                OpSource::Ui,
            )
            .unwrap();
            d.project().find_clip(id).unwrap().1.clone()
        };
        let c = set(&mut d, 99999.0, 4.0);
        assert_eq!((c.duration, c.source_in), (s(6.0), s(4.0)));
        // speed 2×: only half as long on the timeline
        d.apply(EditOp::SetSpeed { clip: c.id, speed: 2.0 }, OpSource::Ui).unwrap();
        assert_eq!(set(&mut d, 99999.0, 4.0).duration, s(3.0));
        // paste (MCP, plugins) likewise
        let m = d.project().media[0].clone();
        let OpOutput::Clip(n) = d.apply(EditOp::AddClip { track: None, clip: video_clip(&m, 50.0, 99999.0) }, OpSource::Ui).unwrap() else {
            panic!()
        };
        assert_eq!(d.project().find_clip(n).unwrap().1.duration, s(10.0));
    }

    #[test]
    fn unchanged_value_adds_no_history_step() {
        let (mut d, id) = doc_with_clip();
        let n = d.undo_entries().len();
        let c = d.project().find_clip(id).unwrap().1.clone();
        for _ in 0..5 {
            let op = EditOp::SetClipTiming { clip: id, start: c.start, duration: c.duration, source_in: c.source_in };
            d.apply(op, OpSource::Ui).unwrap();
        }
        assert_eq!(d.undo_entries().len(), n);
    }

    #[test]
    fn add_clip_without_track_respects_locked_main() {
        let (mut d, _) = doc_with_clip();
        let m = d.project().media[0].clone();
        let main = d.project().timeline.tracks[0].id;
        d.apply(EditOp::SetTrackFlags { track: main, locked: true, hidden: false, muted: false }, OpSource::Ui)
            .unwrap();
        let r = d.apply(EditOp::AddClip { track: None, clip: video_clip(&m, 99.0, 5.0) }, OpSource::Ui);
        assert!(matches!(r, Err(CoreError::TrackLocked)), "{r:?}");
        assert_eq!(d.project().timeline.tracks[0].clips.len(), 1);
    }

    #[test]
    fn video_goes_to_main_track_and_magnet_appends() {
        let (mut d, _) = doc_with_clip();
        let m = d.project().media[0].clone();
        // Start time 99 s is pulled to 10 s by the magnet.
        d.apply(
            EditOp::AddClip {
                track: None,
                clip: video_clip(&m, 99.0, 5.0),
            },
            OpSource::Ui,
        )
        .unwrap();
        let main = &d.project().timeline.tracks[0];
        assert!(main.main);
        assert_eq!(main.clips.len(), 2);
        assert_eq!(main.clips[1].start, Time::from_secs_f64(10.0));
        assert_eq!(d.project().duration(), Time::from_secs_f64(15.0));
    }

    #[test]
    fn magnet_insert_position_follows_drop_point() {
        let (mut d, first) = doc_with_clip(); // 0–10 s
        let m = d.project().media[0].clone();
        // drop at 0 s → before the existing clip
        let OpOutput::Clip(a) = d
            .apply(
                EditOp::AddClip {
                    track: None,
                    clip: video_clip(&m, 0.0, 2.0),
                },
                OpSource::Ui,
            )
            .unwrap()
        else {
            panic!()
        };
        // drop at 9 s: the 10 s clip now lies at 2–12, its middle 7 < 9 → after it
        let OpOutput::Clip(b) = d
            .apply(
                EditOp::AddClip {
                    track: None,
                    clip: video_clip(&m, 9.0, 1.0),
                },
                OpSource::Ui,
            )
            .unwrap()
        else {
            panic!()
        };
        let order: Vec<ClipId> = d.project().timeline.tracks[0]
            .clips
            .iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(order, vec![a, first, b]);
        assert_eq!(
            d.project().timeline.tracks[0].clips[2].start,
            Time::from_secs_f64(12.0)
        );
        // move to the start
        d.apply(
            EditOp::MoveClip {
                clip: b,
                track: None,
                start: Time::ZERO,
            },
            OpSource::Ui,
        )
        .unwrap();
        let order: Vec<ClipId> = d.project().timeline.tracks[0]
            .clips
            .iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(order, vec![b, a, first]);
    }

    #[test]
    fn split_and_source_offsets() {
        let (mut d, id) = doc_with_clip();
        let OpOutput::Clip(right) = d
            .apply(
                EditOp::SplitClip {
                    clip: id,
                    at: Time::from_secs_f64(4.0),
                },
                OpSource::Ui,
            )
            .unwrap()
        else {
            panic!()
        };
        let (_, l) = d.project().find_clip(id).unwrap();
        let (_, r) = d.project().find_clip(right).unwrap();
        assert_eq!(l.duration, Time::from_secs_f64(4.0));
        assert_eq!(r.start, Time::from_secs_f64(4.0));
        assert_eq!(r.source_in, Time::from_secs_f64(4.0));
        assert_eq!((l.speed, r.speed), (1.0, 1.0), "without curve the speed stays");
        assert_eq!(
            d.apply(
                EditOp::SplitClip {
                    clip: id,
                    at: Time::from_secs_f64(9.0)
                },
                OpSource::Ui
            ),
            Err(CoreError::InvalidSplit)
        );
    }

    #[test]
    fn split_with_speed_curve_keeps_source_time_at_cut() {
        for reverse in [false, true] {
            let (mut d, id) = doc_with_clip(); // 0–10 s, source 10 s
            let mut c = d.project().find_clip(id).unwrap().1.clone();
            c.fx.speed_curve = Some("montage".into());
            c.fx.reverse = reverse;
            d.apply(EditOp::ReplaceClip { clip: c.clone() }, OpSource::Ui).unwrap();
            let at = Time::from_secs_f64(4.0);
            let want = c.source_time(at);
            let OpOutput::Clip(right) = d.apply(EditOp::SplitClip { clip: id, at }, OpSource::Ui).unwrap() else {
                panic!()
            };
            let p = d.project();
            let (l, r) = (p.find_clip(id).unwrap().1, p.find_clip(right).unwrap().1);
            assert!(l.fx.speed_curve.is_none() && r.fx.speed_curve.is_none());
            let near = |a: Time, b: Time| assert!((a.0 - b.0).abs() <= 2, "{a:?} vs {b:?} (reversed {reverse})");
            near(l.source_time(l.end()), want);
            near(r.source_time(r.start), want);
            // outer edges stay where they were
            near(l.source_time(l.start), c.source_time(c.start));
            near(r.source_time(r.end()), c.source_time(c.end()));
        }
    }

    #[test]
    fn reversed_clip_keeps_frames_on_split_and_trim() {
        let (mut d, id) = doc_with_clip(); // 0–10 s, source 10 s
        let before = |t: f64| Time::from_secs_f64(9.0 - t); // source time at timeline position t
        let src = |d: &Document, t: f64| {
            let p = d.project();
            let at = Time::from_secs_f64(t);
            let c = p.timeline.tracks[0].clips.iter().find(|c| c.contains(at)).unwrap();
            c.source_time(at)
        };
        let timing = EditOp::SetClipTiming {
            clip: id,
            start: Time::ZERO,
            duration: Time::from_secs_f64(8.0),
            source_in: Time::from_secs_f64(1.0), // source 1–9 s, reversed
        };
        d.apply(timing, OpSource::Ui).unwrap();
        let mut c = d.project().find_clip(id).unwrap().1.clone();
        c.fx.reverse = true;
        d.apply(EditOp::ReplaceClip { clip: c }, OpSource::Ui).unwrap();
        assert_eq!(src(&d, 0.0), before(0.0));
        let OpOutput::Clip(right) = d
            .apply(EditOp::SplitClip { clip: id, at: Time::from_secs_f64(3.0) }, OpSource::Ui)
            .unwrap()
        else {
            panic!()
        };
        for t in [0.0, 2.0, 3.0, 5.0, 7.5] {
            assert_eq!(src(&d, t), before(t), "after split at {t} s");
        }
        // shorten end of the right part by 1 s, start of the left by 1 s
        d.apply(EditOp::TrimClip { clip: right, edge: Edge::End, to: Time::from_secs_f64(7.0) }, OpSource::Ui).unwrap();
        let (_, r) = d.project().find_clip(right).unwrap();
        assert_eq!(r.source_time(Time::from_secs_f64(3.0)), before(3.0));
        assert_eq!(r.source_in, Time::from_secs_f64(2.0));
        d.apply(EditOp::TrimClip { clip: id, edge: Edge::Start, to: Time::from_secs_f64(1.0) }, OpSource::Ui).unwrap();
        let (_, l) = d.project().find_clip(id).unwrap();
        assert_eq!(l.source_time(l.start), before(1.0));
        // extend the end: at most to source time 0, the start stays the same
        d.apply(EditOp::TrimClip { clip: right, edge: Edge::End, to: Time::from_secs_f64(30.0) }, OpSource::Ui).unwrap();
        let (_, r) = d.project().find_clip(right).unwrap();
        assert_eq!(r.source_in, Time::ZERO);
        assert_eq!(r.source_time(r.start), before(3.0));
    }

    #[test]
    fn move_track_stays_in_its_group() {
        let mut d = Document::new(Project::new("T"));
        let ins = |d: &mut Document, kind| {
            let n = d.project().timeline.tracks.len();
            match d.apply(EditOp::InsertTrack { index: n, kind }, OpSource::Ui).unwrap() {
                OpOutput::Track(t) => t,
                _ => panic!(),
            }
        };
        let v1 = ins(&mut d, TrackKind::Video);
        let t1 = ins(&mut d, TrackKind::Text);
        let a1 = ins(&mut d, TrackKind::Audio);
        let a2 = ins(&mut d, TrackKind::Audio);
        let ids = |d: &Document| d.project().timeline.tracks.iter().map(|t| t.id).collect::<Vec<_>>();
        // text is on top; down → below the video track
        d.apply(EditOp::MoveTrack { track: t1, up: false }, OpSource::Ui).unwrap();
        assert_eq!(ids(&d)[..2], [t1, v1]);
        // at the very bottom: stays
        d.apply(EditOp::MoveTrack { track: t1, up: false }, OpSource::Ui).unwrap();
        assert_eq!(ids(&d)[..2], [t1, v1]);
        // audio track a2 (bottom) up → before a1, but not between the visual tracks
        d.apply(EditOp::MoveTrack { track: a2, up: true }, OpSource::Ui).unwrap();
        assert_eq!(ids(&d)[2..], [a2, a1]);
        d.apply(EditOp::MoveTrack { track: a2, up: true }, OpSource::Ui).unwrap();
        assert_eq!(ids(&d)[2..], [a2, a1]);
    }

    #[test]
    fn step_moves_through_history_both_ways() {
        let (mut d, id) = doc_with_clip();
        for at in [2.0, 4.0, 6.0] {
            d.apply(EditOp::SplitClip { clip: id, at: Time::from_secs_f64(at) }, OpSource::Ui).ok();
        }
        let clips = |d: &Document| d.project().timeline.tracks[0].clips.len();
        assert_eq!(clips(&d), 2); // only the first cut hits the (ever shorter) left part
        let total = d.undo_entries().len();
        assert_eq!(d.step(-(total as isize)), total);
        assert_eq!(d.undo_entries().len(), 0);
        assert_eq!(d.redo_entries().len(), total);
        assert_eq!(d.step(-1), 0);
        assert_eq!(d.step(2), 2.min(total));
    }

    #[test]
    fn trim_start_ripples_main_track() {
        let (mut d, id) = doc_with_clip();
        let OpOutput::Clip(right) = d
            .apply(
                EditOp::SplitClip {
                    clip: id,
                    at: Time::from_secs_f64(4.0),
                },
                OpSource::Ui,
            )
            .unwrap()
        else {
            panic!()
        };
        // shorten the start of the first clip by 1 s → everything moves left.
        d.apply(
            EditOp::TrimClip {
                clip: id,
                edge: Edge::Start,
                to: Time::from_secs_f64(1.0),
            },
            OpSource::Ui,
        )
        .unwrap();
        let (_, l) = d.project().find_clip(id).unwrap();
        let (_, r) = d.project().find_clip(right).unwrap();
        assert_eq!(l.start, Time::ZERO);
        assert_eq!(l.source_in, Time::from_secs_f64(1.0));
        assert_eq!(r.start, Time::from_secs_f64(3.0));
        // video past the source end: silently clamped to the end (no error).
        d.apply(
            EditOp::TrimClip {
                clip: right,
                edge: Edge::End,
                to: Time::from_secs_f64(30.0),
            },
            OpSource::Ui,
        )
        .unwrap();
        let (_, r) = d.project().find_clip(right).unwrap();
        assert_eq!(r.source_in + r.duration, Time::from_secs_f64(10.0));
    }

    #[test]
    fn audio_can_be_extended_with_silence() {
        let mut d = Document::new(Project::new("T"));
        let mut m = media(2.0);
        m.kind = MediaKind::Audio;
        d.apply(EditOp::ImportMedia { media: m.clone() }, OpSource::Ui)
            .unwrap();
        let c = Clip::new(
            ClipContent::Media {
                media: m.id,
                kind: MediaKind::Audio,
            },
            Time::ZERO,
            Time::from_secs_f64(2.0),
        );
        let OpOutput::Clip(id) = d
            .apply(
                EditOp::AddClip {
                    track: None,
                    clip: c,
                },
                OpSource::Ui,
            )
            .unwrap()
        else {
            panic!()
        };
        d.apply(
            EditOp::TrimClip {
                clip: id,
                edge: Edge::End,
                to: Time::from_secs_f64(5.0),
            },
            OpSource::Ui,
        )
        .unwrap();
        assert_eq!(
            d.project().find_clip(id).unwrap().1.duration,
            Time::from_secs_f64(5.0)
        );
    }

    #[test]
    fn speed_changes_duration_and_source_mapping() {
        let (mut d, id) = doc_with_clip(); // 10 s
        d.apply(
            EditOp::SetSpeed {
                clip: id,
                speed: 2.0,
            },
            OpSource::Ui,
        )
        .unwrap();
        let (_, c) = d.project().find_clip(id).unwrap();
        assert_eq!(c.duration, Time::from_secs_f64(5.0));
        assert_eq!(
            c.source_time(Time::from_secs_f64(1.0)),
            Time::from_secs_f64(2.0)
        );
        // split at 2 s → right part starts at 4 s in the source
        let OpOutput::Clip(r) = d
            .apply(
                EditOp::SplitClip {
                    clip: id,
                    at: Time::from_secs_f64(2.0),
                },
                OpSource::Ui,
            )
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(
            d.project().find_clip(r).unwrap().1.source_in,
            Time::from_secs_f64(4.0)
        );
    }

    #[test]
    fn tracks_insert_remove_and_prune() {
        let (mut d, _) = doc_with_clip();
        let t = Clip::new(
            ClipContent::Text(TextStyle::default()),
            Time::ZERO,
            Time::from_secs_f64(2.0),
        );
        let OpOutput::Clip(tc) = d
            .apply(
                EditOp::AddClip {
                    track: None,
                    clip: t,
                },
                OpSource::Ui,
            )
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(d.project().timeline.tracks.len(), 2);
        // drag into empty space → new track
        d.apply(
            EditOp::MoveClipToNewTrack {
                clip: tc,
                index: 2,
                start: Time::from_secs_f64(1.0),
            },
            OpSource::Ui,
        )
        .unwrap();
        // old, now empty text track was removed
        assert_eq!(d.project().timeline.tracks.len(), 2);
        assert_eq!(
            d.project().find_clip(tc).unwrap().1.start,
            Time::from_secs_f64(1.0)
        );
        // insert a track and delete it again
        let OpOutput::Track(nt) = d
            .apply(
                EditOp::InsertTrack {
                    index: 0,
                    kind: TrackKind::Text,
                },
                OpSource::Ui,
            )
            .unwrap()
        else {
            panic!()
        };
        assert!(
            d.project().timeline.tracks[0].main,
            "nothing below the main track"
        );
        d.apply(EditOp::RemoveTrack { track: nt }, OpSource::Ui)
            .unwrap();
        assert_eq!(d.project().timeline.tracks.len(), 2);
        // deleting a clip removes its empty track
        d.apply(EditOp::RemoveClip { clip: tc }, OpSource::Ui)
            .unwrap();
        assert_eq!(d.project().timeline.tracks.len(), 1);
    }

    #[test]
    fn batch_is_one_undo_step_and_gaps_close() {
        let mut d = Document::new(Project::new("T"));
        let t = |s| {
            Clip::new(
                ClipContent::Text(TextStyle::default()),
                Time::from_secs_f64(s),
                Time::from_secs_f64(1.0),
            )
        };
        let (a, b) = (t(2.0), t(5.0));
        let (ia, ib) = (a.id, b.id);
        d.apply(
            EditOp::AddClip {
                track: None,
                clip: a,
            },
            OpSource::Ui,
        )
        .unwrap();
        let tr = d.project().timeline.tracks[0].id;
        d.apply(
            EditOp::AddClip {
                track: Some(tr),
                clip: b,
            },
            OpSource::Ui,
        )
        .unwrap();
        d.apply(EditOp::CloseGaps { track: Some(tr) }, OpSource::Ui)
            .unwrap();
        assert_eq!(
            d.project().find_clip(ib).unwrap().1.start,
            Time::from_secs_f64(1.0)
        );
        let n = d.history().count();
        d.apply(
            EditOp::Batch {
                label: String::new(),
                ops: vec![
                    EditOp::RemoveClip { clip: ia },
                    EditOp::RemoveClip { clip: ib },
                ],
            },
            OpSource::Ui,
        )
        .unwrap();
        assert_eq!(d.history().count(), n + 1);
        assert!(d.project().timeline.tracks.is_empty());
        d.undo().unwrap();
        assert_eq!(d.project().timeline.tracks[0].clips.len(), 2);
    }

    #[test]
    fn new_track_and_its_clip_are_undone_together() {
        let mut d = Document::new(Project::new("T"));
        let start = d.revision();
        let OpOutput::Track(t) = d
            .apply(EditOp::InsertTrack { index: 0, kind: TrackKind::Effect }, OpSource::Ui)
            .unwrap()
        else {
            panic!()
        };
        let c = Clip::new(ClipContent::Effect(FxRef::new("glow")), Time::ZERO, Time::from_secs_f64(3.0));
        d.apply(EditOp::AddClip { track: Some(t), clip: c }, OpSource::Ui).unwrap();
        d.squash_since(start);
        assert_eq!(d.undo_entries().len(), 1);
        assert_eq!(d.undo_entries()[0].label, "Add clip");
        // undo: no empty track is left behind; redo brings back both
        d.undo().unwrap();
        assert!(d.project().timeline.tracks.is_empty());
        d.redo().unwrap();
        assert_eq!(d.project().timeline.tracks[0].clips.len(), 1);
        // only one step since `rev`: nothing to merge
        let rev = d.revision();
        d.apply(EditOp::InsertTrack { index: 0, kind: TrackKind::Text }, OpSource::Ui).unwrap();
        d.squash_since(rev);
        assert_eq!(d.undo_entries().len(), 2);
        // an undo and a new step since `rev` (MCP while a colour picker folds): the step that is now
        // newest but one is an older one, it stays its own
        let rev = d.revision();
        d.undo().unwrap();
        d.apply(EditOp::InsertTrack { index: 0, kind: TrackKind::Sticker }, OpSource::Ui).unwrap();
        assert!(!d.squash_since(rev));
        assert_eq!(d.undo_entries().len(), 2);
        // likewise a redo
        let rev = d.revision();
        d.undo().unwrap();
        d.redo().unwrap();
        assert!(!d.squash_since(rev));
        assert_eq!(d.undo_entries().len(), 2);
    }

    /// One call is one revision, however many ops it takes; a failed one leaves no trace.
    #[test]
    fn a_transaction_is_one_revision() {
        let (mut d, id) = doc_with_clip();
        let quiet = |v: f32| EditOp::SetVolume { clip: id, volume_db: v };
        let many = |d: &mut Document, from: i32| (from..from + 5).try_for_each(|i| d.apply(quiet(i as f32 - 9.0), OpSource::Ui).map(|_| ()));
        let broken = |d: &mut Document| many(d, 0).and(Err::<(), _>(CoreError::InvalidValue));
        let (rev, n) = (d.revision(), d.undo_entries().len());
        d.transaction(|d| many(d, 0)).unwrap();
        assert_eq!((d.revision(), d.undo_entries().len()), (rev + 1, n + 1));
        // nested: still one, also when an inner one fails and the outer goes on
        d.transaction(|d| {
            d.transaction(|d| many(d, 5))?;
            let _ = d.transaction(broken);
            many(d, 7)
        })
        .unwrap();
        assert_eq!((d.revision(), d.undo_entries().len()), (rev + 2, n + 2));
        let before = d.project().clone();
        assert!(d.transaction(broken).is_err());
        assert_eq!((d.revision(), d.undo_entries().len(), d.project()), (rev + 2, n + 2, &before));
        d.transaction(|_| Ok(())).unwrap();
        assert_eq!(d.revision(), rev + 2, "nothing done");
        d.undo().unwrap();
        d.redo().unwrap();
        assert_eq!(d.revision(), rev + 4);
        // an undo inside: a drag that began before still refuses to merge, one begun after does not
        d.transaction(|d| d.undo().and_then(|_| many(d, 1))).unwrap();
        assert_eq!(d.revision(), rev + 5);
        assert!(!d.squash_since(rev + 4));
        d.apply(quiet(3.0), OpSource::Ui).unwrap();
        assert!(d.squash_since(rev + 5));
        assert_eq!(d.revision(), rev + 6);
    }

    /// Bug: merging counted revisions, not steps. After an inner merge (one step, two revisions) the
    /// outer one took the step before along, and one undo took back both.
    #[test]
    fn merging_twice_spares_the_step_before() {
        let (mut d, id) = doc_with_clip();
        let (rev, n) = (d.revision(), d.undo_entries().len());
        for v in [-3.0, -6.0] {
            d.apply(EditOp::SetVolume { clip: id, volume_db: v }, OpSource::Ui).unwrap();
        }
        assert!(d.squash_since(rev) && d.squash_since(rev));
        assert_eq!(d.undo_entries().len(), n + 1);
    }

    /// Bug (review of 0.27.0): every edit hashed the JSON of every compound's content again (40 ms
    /// per edit with 10,000 clips in compounds). Now an edit elsewhere hashes nothing, and leaving
    /// one of two compounds hashes only that one.
    #[test]
    fn edits_hash_only_changed_compound_contents() {
        let hashes = || crate::model::KEY_HASHES.with(|n| n.get());
        let mut d = Document::new(Project::new("h"));
        let mut ids = Vec::new();
        for at in [0.0, 5.0, 10.0] {
            let c = Clip::new(ClipContent::Text(TextStyle::default()), Time::from_secs_f64(at), Time::from_secs_f64(1.0));
            ids.push(c.id);
            d.apply(EditOp::AddClip { track: None, clip: c }, OpSource::Ui).unwrap();
        }
        let comp = |d: &mut Document, c: ClipId| match d.apply(EditOp::CreateCompound { clips: vec![c], name: "C".into() }, OpSource::Ui).unwrap() {
            OpOutput::Clip(c) => c,
            _ => panic!(),
        };
        let a = comp(&mut d, ids[0]);
        comp(&mut d, ids[1]);
        let n = hashes();
        d.apply(EditOp::SetOpacity { clip: ids[2], opacity: 0.5 }, OpSource::Ui).unwrap();
        assert_eq!(hashes(), n, "an edit outside the compounds");
        let ClipContent::Media { media, .. } = d.project().find_clip(a).unwrap().1.content else { panic!() };
        let seq = d.project().compound_of(media).unwrap().id;
        d.enter(seq);
        let inner = d.project().timeline.tracks[0].clips[0].id;
        d.apply(EditOp::SetOpacity { clip: inner, opacity: 0.5 }, OpSource::Ui).unwrap();
        assert_eq!(hashes(), n, "an edit inside");
        d.leave();
        assert_eq!(hashes(), n + 1, "only the left compound");
    }

    #[test]
    fn batch_label_uses_given_name() {
        let ops = || vec![EditOp::RemoveClip { clip: ClipId::new() }];
        let named = EditOp::Batch { label: "Remove pauses".into(), ops: ops() };
        assert_eq!(named.label(), "Remove pauses");
        // without name: guessed from the first step as before
        let plain = EditOp::Batch { label: String::new(), ops: ops() };
        assert_eq!(plain.label(), "Delete clips");
        assert_eq!(EditOp::Batch { label: String::new(), ops: vec![] }.label(), "Multiple changes");
    }


    #[test]
    fn eval_combines_keyframes_and_animation() {
        let m = media(10.0);
        let mut c = video_clip(&m, 0.0, 4.0);
        c.keyframes.set(Prop::Opacity, Time::ZERO, 0.0);
        c.keyframes
            .set(Prop::Opacity, Time::from_secs_f64(2.0), 1.0);
        assert!((c.eval_at(Time::from_secs_f64(1.0), 1920.0, 1080.0).opacity - 0.5).abs() < 1e-3);
        c.keyframes = Keyframes::default();
        c.anim.intro = Some(AnimRef {
            id: "slide-left".into(),
            duration: Time::from_secs_f64(1.0),
        });
        let e0 = c.eval_at(Time::ZERO, 1920.0, 1080.0);
        assert!((e0.x + 1920.0).abs() < 1.0);
        assert_eq!(c.eval_at(Time::from_secs_f64(2.0), 1920.0, 1080.0).x, 0.0);
        // old projects without new fields still load
        let mut v: serde_json::Value = serde_json::to_value(&c).unwrap();
        for k in [
            "speed",
            "disabled",
            "fx",
            "keyframes",
            "anim",
            "transition_out",
            "fade_in",
            "fade_out",
            "audio",
            "beats",
        ] {
            v.as_object_mut().unwrap().remove(k);
        }
        let back: Clip = serde_json::from_value(v).unwrap();
        assert_eq!(back.speed, 1.0);
    }

    #[test]
    fn undo_redo_roundtrip_and_sources() {
        let (mut d, id) = doc_with_clip();
        let before = d.project().clone();
        d.apply(
            EditOp::RemoveClip { clip: id },
            OpSource::Mcp("test-client".into()),
        )
        .unwrap();
        assert!(d.project().find_clip(id).is_none());
        assert_eq!(
            d.history().last().unwrap().1,
            &OpSource::Mcp("test-client".into())
        );
        assert_eq!(d.undo().unwrap(), "Delete clip");
        assert_eq!(d.project(), &before);
        d.redo().unwrap();
        assert!(d.project().find_clip(id).is_none());
    }

    #[test]
    fn text_goes_to_own_track_and_overlap_creates_new_track() {
        let (mut d, _) = doc_with_clip();
        let t = |s| {
            Clip::new(
                ClipContent::Text(TextStyle::default()),
                Time::from_secs_f64(s),
                Time::from_secs_f64(3.0),
            )
        };
        d.apply(
            EditOp::AddClip {
                track: None,
                clip: t(1.0),
            },
            OpSource::Ui,
        )
        .unwrap();
        d.apply(
            EditOp::AddClip {
                track: None,
                clip: t(2.0),
            },
            OpSource::Ui,
        )
        .unwrap();
        let text_tracks = d
            .project()
            .timeline
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Text)
            .count();
        assert_eq!(text_tracks, 2);
    }

    #[test]
    fn failed_op_leaves_project_untouched_and_json_roundtrip() {
        let (mut d, _) = doc_with_clip();
        let snap = d.project().clone();
        assert!(d
            .apply(
                EditOp::RemoveClip {
                    clip: ClipId::new()
                },
                OpSource::Ui
            )
            .is_err());
        assert_eq!(d.project(), &snap);
        let json = d.project().to_json();
        assert_eq!(Project::from_json(&json).unwrap(), snap);
        let op: EditOp = serde_json::from_str(r#"{"op":"rename","name":"New"}"#).unwrap();
        d.apply(op, OpSource::Ui).unwrap();
        assert_eq!(d.project().name, "New");
    }

    #[test]
    fn aspect_keeps_short_edge() {
        let mut s = ProjectSettings::default();
        s.apply_aspect(AspectPreset::Ratio(9, 16));
        assert_eq!((s.width, s.height), (1080, 1920));
        s.apply_aspect(AspectPreset::Ratio(1, 1));
        assert_eq!((s.width, s.height), (1080, 1080));
    }
    #[test]
    fn split_keeps_fades_only_at_outer_edges() {
        let (mut d, id) = doc_with_clip();
        let fades = EditOp::SetFades { clip: id, fade_in: Time::from_secs_f64(2.0), fade_out: Time::from_secs_f64(2.0) };
        d.apply(fades, OpSource::Ui).unwrap();
        let OpOutput::Clip(right) = d
            .apply(EditOp::SplitClip { clip: id, at: Time::from_secs_f64(1.0) }, OpSource::Ui)
            .unwrap()
        else {
            panic!()
        };
        let (_, l) = d.project().find_clip(id).unwrap();
        assert_eq!((l.fade_in, l.fade_out), (Time::from_secs_f64(2.0), Time::ZERO));
        let (_, r) = d.project().find_clip(right).unwrap();
        assert_eq!((r.fade_in, r.fade_out), (Time::ZERO, Time::from_secs_f64(2.0)));
    }

    #[test]
    fn replace_clip_rejects_unknown_media() {
        let (mut d, id) = doc_with_clip();
        let mut c = d.project().find_clip(id).unwrap().1.clone();
        c.content = ClipContent::Media { media: MediaId::new(), kind: MediaKind::Video };
        assert!(matches!(
            d.apply(EditOp::ReplaceClip { clip: c }, OpSource::Ui),
            Err(CoreError::MediaNotFound(_))
        ));
    }

    #[test]
    fn start_trim_moves_source_with_unknown_duration() {
        // probe without duration stores 0: source must move along anyway
        let mut d = Document::new(Project::new("Test"));
        let m = media(0.0);
        d.apply(EditOp::ImportMedia { media: m.clone() }, OpSource::Ui).unwrap();
        let OpOutput::Clip(id) = d
            .apply(EditOp::AddClip { track: None, clip: video_clip(&m, 0.0, 5.0) }, OpSource::Ui)
            .unwrap()
        else {
            panic!()
        };
        d.apply(EditOp::TrimClip { clip: id, edge: Edge::Start, to: Time::from_secs_f64(2.0) }, OpSource::Ui)
            .unwrap();
        let (_, c) = d.project().find_clip(id).unwrap();
        assert_eq!(c.source_time(c.start), Time::from_secs_f64(2.0));
    }

    #[test]
    fn ripple_range_all_tracks_markers_lock_and_undo() {
        let s = Time::from_secs_f64;
        let (mut d, vid) = doc_with_clip(); // main track 0–10 s
        let text = |a: f64, b: f64| {
            Clip::new(ClipContent::Text(TextStyle::default()), s(a), s(b - a))
        };
        let (a, b) = (text(3.0, 6.0), text(7.0, 9.0));
        let (ia, ib) = (a.id, b.id);
        for c in [a, b] {
            d.apply(EditOp::AddClip { track: None, clip: c }, OpSource::Ui).unwrap();
        }
        let Some(OpOutput::Track(lt)) = d
            .apply(EditOp::InsertTrack { index: 9, kind: TrackKind::Text }, OpSource::Ui)
            .ok()
        else {
            panic!()
        };
        let l = text(4.0, 12.0);
        let il = l.id;
        d.apply(EditOp::AddClip { track: Some(lt), clip: l }, OpSource::Ui).unwrap();
        d.apply(EditOp::SetTrackFlags { track: lt, locked: true, hidden: false, muted: false }, OpSource::Ui)
            .unwrap();
        let markers = [1.0, 5.0, 9.0]
            .iter()
            .enumerate()
            .map(|(i, t)| Marker {
                id: i as u64,
                at: s(*t),
                duration: Time::ZERO,
                name: String::new(),
                note: String::new(),
                color: 0,
            })
            .collect();
        d.apply(EditOp::SetMarkers { markers }, OpSource::Ui).unwrap();
        let main = d.project().find_clip(vid).unwrap().0.id;
        let before = d.project().clone();

        // only its own track: text stays, markers move anyway
        d.apply(EditOp::RippleRange { track: main, from: s(4.0), to: s(6.0), all_tracks: false }, OpSource::Ui)
            .unwrap();
        assert_eq!(d.project().find_clip(ib).unwrap().1.start, s(7.0));
        let at: Vec<Time> = d.project().timeline.markers.iter().map(|m| m.at).collect();
        assert_eq!(at, vec![s(1.0), s(4.0), s(7.0)]);
        d.undo().unwrap();
        assert_eq!(*d.project(), before);

        d.apply(EditOp::RippleRange { track: main, from: s(4.0), to: s(6.0), all_tracks: true }, OpSource::Ui)
            .unwrap();
        let p = d.project();
        let mt = p.timeline.tracks.iter().find(|t| t.main).unwrap();
        let spans: Vec<(Time, Time, Time)> =
            mt.clips.iter().map(|c| (c.start, c.duration, c.source_in)).collect();
        assert_eq!(spans, vec![(s(0.0), s(4.0), s(0.0)), (s(4.0), s(4.0), s(6.0))]);
        let ca = p.find_clip(ia).unwrap().1;
        assert_eq!((ca.start, ca.end()), (s(3.0), s(4.0)));
        assert_eq!(p.find_clip(ib).unwrap().1.start, s(5.0));
        let cl = p.find_clip(il).unwrap().1;
        assert_eq!((cl.start, cl.end()), (s(4.0), s(12.0)), "locked track stays");
        let at: Vec<Time> = p.timeline.markers.iter().map(|m| m.at).collect();
        assert_eq!(at, vec![s(1.0), s(4.0), s(7.0)]);
        d.undo().unwrap();
        assert_eq!(*d.project(), before);
    }

    #[test]
    fn ripple_ops_merge_and_run_back_to_front() {
        let s = Time::from_secs_f64;
        let (a, b) = (TrackId::new(), TrackId::new());
        let ops = ripple_ops(vec![(a, s(1.0), s(3.0)), (b, s(2.0), s(4.0)), (a, s(6.0), s(7.0))], true);
        let r: Vec<(Time, Time)> = ops
            .iter()
            .map(|o| match o {
                EditOp::RippleRange { from, to, .. } => (*from, *to),
                _ => panic!(),
            })
            .collect();
        assert_eq!(r, vec![(s(6.0), s(7.0)), (s(1.0), s(4.0))]);
        assert_eq!(ripple_ops(vec![(a, s(1.0), s(3.0)), (b, s(2.0), s(4.0))], false).len(), 2);
        let c = |x: f64, y: f64| Clip::new(ClipContent::Text(TextStyle::default()), s(x), s(y - x));
        assert_eq!(gaps(&[c(1.0, 2.0), c(4.0, 5.0), c(1.5, 3.0)]), vec![(s(0.0), s(1.0)), (s(3.0), s(4.0))]);
    }
    /// Bug: thousands of captions in one batch took ~3·n²/2 clip visits (find_clip, is_free, sort per AddClip).
    #[test]
    fn batch_add_clip_work_is_near_linear() {
        let s = Time::from_secs_f64;
        for n in [2_000usize, 5_000, 20_000] {
            let mut d = Document::new(Project::new("t"));
            let OpOutput::Track(t) = d.apply(EditOp::AddTrack { kind: TrackKind::Text }, OpSource::Ui).unwrap() else { panic!() };
            let mut ops: Vec<EditOp> = (0..n)
                .map(|i| EditOp::AddClip {
                    track: Some(t),
                    clip: Clip::new(ClipContent::Text(TextStyle::default()), s(i as f64), s(0.5)),
                })
                .collect();
            // the same clip twice: the second one still gets a fresh id and lands on a new track (occupied)
            let EditOp::AddClip { clip, .. } = &ops[0] else { panic!() };
            ops.push(EditOp::AddClip { track: Some(t), clip: clip.clone() });
            let before = d.project().clone();
            crate::model::CLIP_VISITS.with(|v| v.set(0));
            d.apply(EditOp::Batch { label: String::new(), ops }, OpSource::Ui).unwrap();
            let visits = crate::model::CLIP_VISITS.with(|v| v.get());
            eprintln!("{n} captions: {visits} clip visits");
            let p = d.project();
            let ids: std::collections::HashSet<ClipId> = p.timeline.tracks.iter().flat_map(|t| t.clips.iter().map(|c| c.id)).collect();
            assert_eq!(ids.len(), n + 1, "every clip keeps its own id");
            let tr = &p.timeline.tracks.iter().find(|x| x.id == t).unwrap().clips;
            assert_eq!(tr.len(), n);
            assert!(tr.windows(2).all(|w| w[0].end() <= w[1].start), "sorted, no overlap");
            assert_eq!(p.timeline.tracks.len(), 2, "the duplicate went onto a new track");
            assert!(visits <= 40 * n as u64, "{n} captions took {visits} clip visits (not near-linear)");
            d.undo().unwrap();
            assert_eq!(*d.project(), before, "one undo step takes the whole batch back");
        }
    }

    fn agent() -> OpSource {
        OpSource::Mcp("a".into())
    }

    /// Clips a, b, c, d of 10 s in turn on the main track
    fn four() -> (Document, Vec<ClipId>) {
        let mut d = Document::new(Project::new("Two"));
        let m = media(60.0);
        d.apply(EditOp::ImportMedia { media: m.clone() }, OpSource::Ui).unwrap();
        let ids = (0..4)
            .map(|i| match d.apply(EditOp::AddClip { track: None, clip: video_clip(&m, i as f64 * 10.0, 10.0) }, OpSource::Ui).unwrap() {
                OpOutput::Clip(c) => c,
                _ => panic!(),
            })
            .collect();
        (d, ids)
    }

    /// Bug: more ops in one transaction than the history has places pushed out its own start, so
    /// undo led to somewhere in the middle, and all earlier steps were gone.
    #[test]
    fn a_long_transaction_is_one_step_back_to_its_start() {
        let (mut d, _) = four();
        let (start, steps) = (d.project().clone(), d.undo_entries().len());
        let many = |d: &mut Document, last: Result<()>| {
            d.transaction_as("Many", |d| {
                for i in 0..250 {
                    d.apply(EditOp::Rename { name: format!("{i}") }, agent())?;
                }
                last
            })
        };
        many(&mut d, Ok(())).unwrap();
        assert_eq!((d.undo_entries().len(), d.project().name.as_str()), (steps + 1, "249"));
        assert_eq!(d.undo().unwrap(), "Many");
        assert_eq!(d.project(), &start);
        d.redo().unwrap();
        assert_eq!(d.project().name, "249");
        // a failure leaves no trace, also inside another transaction
        let was = d.project().clone();
        assert!(many(&mut d, Err(CoreError::InvalidValue)).is_err());
        assert_eq!((d.project(), d.undo_entries().len()), (&was, steps + 1));
        d.transaction(|d| {
            d.apply(EditOp::Rename { name: "kept".into() }, OpSource::Ui)?;
            assert!(many(d, Err(CoreError::InvalidValue)).is_err());
            Ok(())
        })
        .unwrap();
        assert_eq!((d.project().name.as_str(), d.undo_entries().len()), ("kept", steps + 2));
        d.undo().unwrap();
        assert_eq!(d.project(), &was);
    }

    /// Bug: jobs catch panics and go on; the document stayed inside the transaction, so all later
    /// edits joined the half-done step and one undo took back everything.
    #[test]
    fn a_panic_in_a_transaction_leaves_no_trace() {
        let (mut d, _) = four();
        let name = |n: &str| EditOp::Rename { name: n.into() };
        let (was, n, rev) = (d.project().clone(), d.undo_entries().len(), d.revision());
        for nested in [false, true] {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                d.transaction(|d| -> Result<()> {
                    d.apply(name("half"), agent())?;
                    if nested {
                        d.transaction(|d| -> Result<()> {
                            d.apply(name("quarter"), agent())?;
                            panic!("on purpose")
                        })?;
                    }
                    panic!("on purpose")
                })
            }));
            assert_eq!(*r.unwrap_err().downcast::<&str>().unwrap(), "on purpose");
            assert_eq!((d.project(), d.undo_entries().len()), (&was, n));
        }
        d.apply(name("a"), OpSource::Ui).unwrap();
        d.apply(name("b"), OpSource::Ui).unwrap();
        assert_eq!(d.undo_entries().len(), n + 2);
        d.undo().unwrap();
        assert_eq!((d.project().name.as_str(), d.revision()), ("a", rev + 3));
    }

    /// Bug: a failed inner transaction left its label and source on the step of the outer one.
    #[test]
    fn a_failed_inner_transaction_leaves_the_name_of_the_step() {
        let (mut d, i) = four();
        d.transaction(|d| {
            d.apply(EditOp::Rename { name: "a".into() }, OpSource::Ui)?;
            let r = d.transaction(|d| {
                d.apply(EditOp::RemoveClip { clip: i[0] }, agent())?;
                Err::<(), _>(CoreError::InvalidValue)
            });
            assert!(r.is_err());
            Ok(())
        })
        .unwrap();
        let e = d.undo_entries().last().unwrap();
        assert_eq!((e.label.as_str(), &e.source), ("Rename project", &OpSource::Ui));
    }

    /// Bug: with a full history a failed transaction still cost the oldest step.
    #[test]
    fn a_failed_transaction_keeps_a_full_history() {
        let (mut d, _) = four();
        d.max_history = 3;
        let name = |n: &str| EditOp::Rename { name: n.into() };
        for n in ["a", "b", "c", "d"] {
            d.apply(name(n), OpSource::Ui).unwrap();
        }
        let r = d.transaction(|d| {
            d.apply(name("x"), agent())?;
            d.apply(name("y"), agent())?;
            Err::<(), _>(CoreError::InvalidValue)
        });
        assert!(r.is_err());
        assert_eq!((d.undo_entries().len(), d.step(-9), d.project().name.as_str()), (3, 3, "a"));
        d.step(3);
        d.transaction(|d| d.apply(name("e"), agent())).unwrap();
        assert_eq!((d.undo_entries().len(), d.step(-9), d.project().name.as_str()), (3, 3, "b"));
    }

    /// Bug: media relinked and then removed by another came back with its old path, at the end of
    /// the list.
    #[test]
    fn media_that_comes_back_is_the_newest_and_in_its_place() {
        let (mut d, i) = four();
        let m = d.project().media[0].id;
        let other = media(5.0);
        d.apply(EditOp::ImportMedia { media: other.clone() }, OpSource::Ui).unwrap();
        d.apply(EditOp::Batch { label: String::new(), ops: i.iter().map(|c| EditOp::RemoveClip { clip: *c }).collect() }, OpSource::Ui).unwrap();
        d.apply(EditOp::RelinkMedia { media: m, path: "moved.mp4".into() }, agent()).unwrap();
        d.apply(EditOp::RemoveMedia { media: vec![m] }, agent()).unwrap();
        d.undo_own(|x| *x == OpSource::Ui).unwrap();
        let list = |d: &Document| d.project().media.iter().map(|m| (m.id, m.path.clone())).collect::<Vec<_>>();
        assert_eq!(list(&d), [(m, "moved.mp4".into()), (other.id, other.path.clone())]);
        // taking back the removal and the relink then ends at the old path, not twice in the list
        d.undo().unwrap();
        assert_eq!(list(&d), [(m, "moved.mp4".into()), (other.id, other.path.clone())]);
        d.undo().unwrap();
        assert_eq!(list(&d), [(m, "clip.mp4".into()), (other.id, other.path.clone())]);
    }

    /// The user deletes a clip, an agent then takes its unused file out of the project: the user's
    /// undo must not bring back a clip without its file.
    #[test]
    fn a_clip_that_comes_back_brings_its_media() {
        let (mut d, i) = four();
        let m = d.project().media[0].id;
        assert!(matches!(d.apply(EditOp::RemoveMedia { media: vec![m] }, agent()), Err(CoreError::MediaInUse(_))));
        d.apply(EditOp::Batch { label: String::new(), ops: i.iter().map(|c| EditOp::RemoveClip { clip: *c }).collect() }, OpSource::Ui).unwrap();
        d.apply(EditOp::RemoveMedia { media: vec![m] }, agent()).unwrap();
        assert!(d.project().media.is_empty());
        d.undo_own(|x| *x == OpSource::Ui).unwrap();
        assert!(d.project().find_clip(i[0]).is_some() && d.project().media(m).is_some());
    }

    /// The user edits while an agent cuts: Ctrl+Z takes back the user's step, the cut stays.
    #[test]
    fn each_takes_back_their_own_steps() {
        let s = Time::from_secs_f64;
        let ui = |x: &OpSource| *x == OpSource::Ui;
        let (mut d, i) = four();
        let start = d.project().clone();
        // user: quieter d, deletes b; agent in between: cuts 2 s out of a and splits d
        d.apply(EditOp::SetVolume { clip: i[3], volume_db: -6.0 }, OpSource::Ui).unwrap();
        d.apply(EditOp::RippleRange { track: d.project().timeline.tracks[0].id, from: s(3.0), to: s(5.0), all_tracks: true }, agent()).unwrap();
        d.apply(EditOp::RemoveClip { clip: i[1] }, OpSource::Ui).unwrap();
        d.apply(EditOp::SplitClip { clip: i[3], at: s(22.0) }, agent()).unwrap();
        let all = d.project().clone();
        assert_eq!(d.undo_own(ui).unwrap(), EditOp::RemoveClip { clip: i[1] }.label());
        let b = d.project().find_clip(i[1]).unwrap().1.clone();
        assert_eq!((b.start, b.duration), (s(8.0), s(10.0)));
        assert_eq!(d.project().duration(), s(38.0));
        // both pieces of d get their volume back
        d.undo_own(ui).unwrap();
        assert!(d.project().timeline.tracks[0].clips.iter().all(|c| c.volume_db == 0.0));
        assert_eq!(d.project().timeline.tracks[0].clips.len(), 6);
        // forward again, then the agent's steps alone lead back to the start
        assert!(d.redo().is_ok() && d.redo().is_ok());
        assert_eq!(*d.project(), all);
        assert_eq!(d.step(-2), 2);
        while d.undo_own(|x| *x == agent()).is_ok() {}
        assert_eq!(d.project().timeline, start.timeline);
        assert_eq!(d.undo_entries().len(), 5);
    }

    #[test]
    fn a_step_changed_again_is_not_taken_out() {
        let s = Time::from_secs_f64;
        let ui = |x: &OpSource| *x == OpSource::Ui;
        let (mut d, i) = four();
        d.apply(EditOp::SetVolume { clip: i[0], volume_db: -6.0 }, OpSource::Ui).unwrap();
        d.apply(EditOp::SetVolume { clip: i[0], volume_db: -9.0 }, agent()).unwrap();
        d.apply(EditOp::SplitClip { clip: i[2], at: s(24.0) }, OpSource::Ui).unwrap();
        d.apply(EditOp::RemoveClip { clip: i[2] }, agent()).unwrap();
        let (p, n) = (d.project().clone(), d.undo_entries().len());
        // half of the clip is gone: joining it again would lose the other half
        assert!(matches!(d.undo_own(ui), Err(CoreError::ChangedSince)));
        assert_eq!((d.project(), d.undo_entries().len()), (&p, n));
        d.step(-2);
        assert!(matches!(d.undo_own(ui), Err(CoreError::ChangedSince)), "the agent set the same volume");
    }

    /// Steps of two that do not touch each other: taking out one side's leaves what the other alone makes.
    #[test]
    fn taking_out_steps_equals_never_having_made_them() {
        let mut seed = 7u64;
        let mut rnd = |n: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let (mut done, mut refused) = (0, 0);
        for _ in 0..300 {
            let (mut d, i) = four();
            let mut alone = d.clone();
            let base = d.undo_entries().len();
            for _ in 0..6 {
                let user = rnd(2) == 0;
                // each has two clips of their own
                let c = i[if user { rnd(2) } else { 2 + rnd(2) } as usize];
                let op = match rnd(5) {
                    0 => EditOp::SetVolume { clip: c, volume_db: -(rnd(20) as f32) - 1.0 },
                    1 => EditOp::SetOpacity { clip: c, opacity: rnd(9) as f32 / 10.0 },
                    2 => EditOp::RemoveClip { clip: c },
                    // never slower: a clip without room leaves its track, and that depends on the others
                    3 => EditOp::SetSpeed { clip: c, speed: (1.0 + rnd(4) as f32 / 4.0).max(d.project().find_clip(c).map_or(1.0, |f| f.1.speed)) },
                    _ => EditOp::SetFades { clip: c, fade_in: Time(rnd(900_000) as i64), fade_out: Time::ZERO },
                };
                let r = d.apply(op.clone(), if user { OpSource::Ui } else { agent() });
                if !user && r.is_ok() {
                    alone.apply(op, agent()).unwrap();
                }
            }
            let mut ok = true;
            while ok && d.undo_entries()[base..].iter().any(|e| e.source == OpSource::Ui) {
                ok = d.undo_own(|x| *x == OpSource::Ui).is_ok();
            }
            if ok {
                assert!(d.project().timeline == alone.project().timeline);
                done += 1;
            } else {
                refused += 1;
            }
        }
        assert_eq!((done, refused), (300, 0));
    }

    /// Slowing a clip took it to a new track: taking that out puts it back and drops the track, the
    /// agent's later step stays
    #[test]
    fn taking_out_a_speed_that_changed_the_track() {
        for magnet in [true, false] {
            let (mut d, i) = four();
            let mut st = d.project().settings.clone();
            st.main_track_magnet = magnet;
            d.apply(EditOp::SetSettings { settings: st }, OpSource::Ui).unwrap();
            // the last picture with its title, which the magnet takes along
            let mut title = Clip::new(ClipContent::Text(TextStyle::default()), Time::from_secs_f64(30.0), Time::from_secs_f64(10.0));
            title.group = Some(1);
            let mut picture = d.project().find_clip(i[3]).unwrap().1.clone();
            picture.group = Some(1);
            let partner = title.id;
            d.apply(EditOp::AddClip { track: None, clip: title }, OpSource::Ui).unwrap();
            d.apply(EditOp::ReplaceClip { clip: picture }, OpSource::Ui).unwrap();
            let mut alone = d.clone();
            d.apply(EditOp::SetSpeed { clip: i[1], speed: 0.5 }, OpSource::Ui).unwrap();
            assert_eq!(d.project().timeline.tracks.len(), alone.project().timeline.tracks.len() + 1);
            let start = |c| d.project().find_clip(c).unwrap().1.start;
            assert_eq!((start(partner), start(i[3])), if magnet { (Time::from_secs_f64(20.0), Time::from_secs_f64(20.0)) } else { (Time::from_secs_f64(30.0), Time::from_secs_f64(30.0)) });
            let op = EditOp::SetVolume { clip: i[3], volume_db: -6.0 };
            d.apply(op.clone(), agent()).unwrap();
            alone.apply(op, agent()).unwrap();
            d.undo_own(|x| *x == OpSource::Ui).unwrap();
            assert!(d.project().timeline == alone.project().timeline, "magnet {magnet}");
        }
    }

    /// Findings from two editing at once in the window
    #[test]
    fn both_at_the_same_clip() {
        let s = Time::from_secs_f64;
        let ui = |x: &OpSource| *x == OpSource::Ui;
        let text = |at: f64| Clip::new(ClipContent::Text(TextStyle::default()), s(at), s(2.0));
        let add = |d: &mut Document, at| match d.apply(EditOp::AddClip { track: None, clip: text(at) }, OpSource::Ui).unwrap() {
            OpOutput::Clip(c) => c,
            _ => panic!(),
        };
        let mv = |c, at| EditOp::MoveClip { clip: c, track: None, start: s(at) };
        let start = |d: &Document, c| d.project().find_clip(c).map(|x| x.1.start.as_secs_f64());
        let mut d = Document::new(Project::new("Two"));
        let (a, b) = (add(&mut d, 2.0), add(&mut d, 40.0));
        let fresh = d.clone();
        // both moved it
        d.apply(mv(a, 8.0), OpSource::Ui).unwrap();
        d.apply(mv(a, 20.0), agent()).unwrap();
        assert!(matches!(d.undo_own(ui), Err(CoreError::ChangedSince)));
        assert_eq!(start(&d, a), Some(20.0));
        // on the main track it is the order that counts
        let (mut m, i) = four();
        m.apply(mv(i[0], 25.0), OpSource::Ui).unwrap();
        m.apply(mv(i[0], 100.0), agent()).unwrap();
        assert!(matches!(m.undo_own(ui), Err(CoreError::ChangedSince)));
        let (mut m, i) = four();
        m.apply(mv(i[0], 100.0), OpSource::Ui).unwrap();
        m.apply(EditOp::RemoveClip { clip: i[1] }, agent()).unwrap();
        m.undo_own(ui).unwrap();
        assert_eq!(m.project().timeline.tracks[0].clips.iter().map(|c| c.id).collect::<Vec<_>>(), [i[0], i[2], i[3]]);
        // one cut it, the other deleted a half
        let mut d = fresh.clone();
        d.apply(EditOp::SplitClip { clip: a, at: s(3.0) }, OpSource::Ui).unwrap();
        let half = d.project().timeline.tracks[0].clips[1].id;
        d.apply(EditOp::RemoveClip { clip: half }, agent()).unwrap();
        assert!(matches!(d.undo_own(ui), Err(CoreError::ChangedSince)));
        // moved, then deleted by the other: nothing left of it, the step before is next
        let mut d = fresh.clone();
        d.apply(EditOp::SetOpacity { clip: b, opacity: 0.5 }, OpSource::Ui).unwrap();
        d.apply(mv(a, 8.0), OpSource::Ui).unwrap();
        d.apply(EditOp::RemoveClip { clip: a }, agent()).unwrap();
        let rev = d.revision();
        d.undo_own(ui).unwrap();
        assert_eq!(d.revision(), rev + 1, "one undo is one revision, also with a step dropped on the way");
        assert_eq!(d.project().find_clip(b).unwrap().1.opacity, 1.0);
        // the deleted clip comes back where it was before
        d.undo().unwrap();
        assert_eq!(start(&d, a), Some(2.0));
    }

    /// An undone step can be made again although the other one edited since.
    #[test]
    fn own_redo_survives_the_others_steps() {
        let s = Time::from_secs_f64;
        let ui = |x: &OpSource| *x == OpSource::Ui;
        let (mut d, i) = four();
        d.apply(EditOp::SetVolume { clip: i[0], volume_db: -6.0 }, OpSource::Ui).unwrap();
        d.apply(EditOp::RemoveClip { clip: i[1] }, OpSource::Ui).unwrap();
        d.undo_own(ui).unwrap();
        d.undo_own(ui).unwrap();
        d.apply(EditOp::SetOpacity { clip: i[2], opacity: 0.5 }, agent()).unwrap();
        d.apply(EditOp::SplitClip { clip: i[3], at: s(35.0) }, agent()).unwrap();
        d.undo_own(|x| *x == agent()).unwrap();
        d.redo_own(ui).unwrap();
        assert_eq!(d.project().find_clip(i[0]).unwrap().1.volume_db, -6.0);
        d.redo_own(ui).unwrap();
        assert!(d.project().find_clip(i[1]).is_none());
        assert_eq!(d.project().find_clip(i[2]).unwrap().1.opacity, 0.5);
        assert!(d.redo_own(ui).is_err());
        // the agent's own undone step is still there for it
        d.redo_own(|x| *x == agent()).unwrap();
        assert_eq!(d.project().timeline.tracks[0].clips.len(), 4);
        assert_eq!(d.project().duration(), s(30.0));
        // a new step of one's own ends it, as ever
        d.undo_own(ui).unwrap();
        d.apply(EditOp::SetOpacity { clip: i[0], opacity: 0.5 }, OpSource::Ui).unwrap();
        assert!(d.redo_own(ui).is_err());
    }
}
