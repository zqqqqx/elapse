//! `flatten`: a range of the timeline becomes one new video file and one clip of it.
//!
//! The export renders the range (compound clips are not used for this: they keep an editable copy of
//! the content in the project, and their render lies in a cache that gets cleaned). Everything that
//! would sound or look different outside the range afterwards is refused before the render starts.

use super::*;
use std::collections::HashSet;

/// Cuts of the main track this close to an edge are meant by it: sums of rounded lengths lie a few µs
/// beside the frame, and a sliver of that length would stay behind
const NEAR: i64 = 1000;
/// Quietest volume of the main track the new clip can make up for (a clip takes at most +20 dB)
const QUIETEST: f32 = -20.0;

/// Most the picture can take at 1080p30, in bytes per second (measured with noise in all colours: 48
/// and 41 MB; ordinary footage a third of it)
const HIGH_BYTES: f64 = 50e6;
const MEDIUM_BYTES: f64 = 42e6;

/// What a flattened range takes along, worked out before the render and again before the change
struct Plan {
    main: Option<TrackId>,
    /// Volume of the new clip: takes back that of the main track, which is in the file already
    volume_db: f32,
    sounds: bool,
    /// Clips that are seen or heard in the range
    inside: Vec<ClipId>,
    /// Clips in the range that are neither: they stay
    left_alone: Vec<Value>,
    /// Halves of replaced clips that were switched off and are not in the file
    not_included: Vec<Value>,
}

/// The rendered file; deleted again unless the project took it
struct Rendered {
    path: PathBuf,
    keep: bool,
}
impl Drop for Rendered {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_file(&self.path);
            // left by the export if it could not rename the finished file
            let _ = std::fs::remove_file(self.path.with_extension("part.mov"));
        }
    }
}

/// Half files of renders that the end of the app cut off. Only our own names, and only after a day: a
/// younger one may belong to another window that is rendering.
pub fn remove_half_files(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let token = name.strip_prefix("Flattened ").and_then(|n| n.strip_suffix(".part.mov")).and_then(|n| n.rsplit_once(' ')).map(|n| n.1);
        let ours = token.is_some_and(|t| t.len() == 12 && t.chars().all(|c| c.is_ascii_hexdigit()));
        let day = std::time::Duration::from_secs(86_400);
        let old = || e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|a| a > day));
        if ours && old() {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn overlaps(c: &Clip, (from, to): (Time, Time)) -> bool {
    c.start < to && c.end() > from
}

fn at_frame(n: i64, fps: Rational) -> Time {
    Time::from_secs_f64(n as f64 / fps.as_f64())
}

/// The wished range on frames; the end of the project is taken as it is, on a frame or not.
fn edges(p: &Project, from: Time, to: Time) -> (Time, Time) {
    let (fps, end) = (p.settings.fps, p.duration());
    let cuts: Vec<Time> = p.timeline.tracks.iter().filter(|t| t.main).flat_map(|t| &t.clips).flat_map(|c| [c.start, c.end()]).collect();
    let snap = |t: Time| {
        let t = t.snap_to_frame(fps);
        cuts.iter().copied().filter(|c| (*c - t).0.abs() <= NEAR).min_by_key(|c| (*c - t).0.abs()).unwrap_or(t)
    };
    let last = snap(to);
    (snap(from.max(Time::ZERO)), if to >= end || last >= end { end } else { last })
}

/// Can `range` be flattened without changing anything around it? The error says what to do instead.
fn plan(p: &Project, range: (Time, Time)) -> Result<Plan, String> {
    let (from, to) = range;
    let end = p.duration();
    if !p.open.is_empty() {
        return Err("A compound clip is open, and flatten works on the main timeline only. Ask the user to go back to it first.".into());
    }
    let main = p.timeline.tracks.iter().find(|t| t.main);
    if main.is_some_and(|t| t.locked || t.hidden) {
        return Err("The main track is locked or hidden, and the flattened clip goes there. Ask the user to change that.".into());
    }
    let here = |t: &'_ Track| t.clips.iter().filter(|c| overlaps(c, range)).cloned().collect::<Vec<_>>();
    // first: a missing file counts as silent below
    let mut gone: Vec<String> = Vec::new();
    for t in p.timeline.tracks.iter().filter(|t| !idle(t)) {
        for c in here(t).iter().filter(|c| !c.disabled) {
            let ClipContent::Media { media, .. } = c.content else { continue };
            // compounds are rendered when needed
            if p.compound_of(media).is_none() && !p.media(media).is_some_and(MediaRef::is_local) {
                gone.push(c.label(p));
            }
        }
    }
    if !gone.is_empty() {
        gone.dedup();
        return Err(format!("Files are missing: {}", gone.join(", ")));
    }

    // with the reverb of clips that end before the range
    let heard: Vec<&Clip> = cl_export::audible_clips(p, from, to).map(|x| x.0).collect();
    let ids: HashSet<ClipId> = heard.iter().filter(|c| overlaps(c, range)).map(|c| c.id).collect();
    let mut out = Plan { main: main.map(|t| t.id), volume_db: 0.0, sounds: !heard.is_empty(), inside: Vec::new(), left_alone: Vec::new(), not_included: Vec::new() };
    for t in &p.timeline.tracks {
        for c in here(t) {
            let picture = c.kind() != TrackKind::Audio;
            let shown = picture && !t.hidden && !c.disabled;
            let sounds = ids.contains(&c.id);
            let name = |why: &str| json!({ "clip_id": c.id.to_string(), "label": c.label(p), "why": why });
            if !shown && !sounds {
                if t.main {
                    return Err(format!("The disabled clip \"{}\" lies on the main track at {} s, where the flattened clip goes. Enable, move or delete it first.", c.label(p), ms(c.start)));
                }
                out.left_alone.push(name(if c.disabled { "disabled" } else if t.hidden { "track hidden" } else if t.muted { "track muted" } else { "silent" }));
                continue;
            }
            if t.locked {
                return Err(format!("\"{}\" lies on a locked track and is seen or heard in this range. Ask the user to unlock the track, or choose another range.", c.label(p)));
            }
            if picture && !shown {
                out.not_included.push(name("picture of a hidden track"));
            }
            let has_sound = matches!(c.content, ClipContent::Media { media, .. } if p.media(media).is_some_and(|m| m.has_audio && !c.stream_extracted(m)));
            if t.muted && has_sound {
                out.not_included.push(name("sound of a muted track"));
            }
            split_is_clean(p, &c, range, shown, sounds)?;
            out.inside.push(c.id);
        }
        if !t.hidden {
            transitions_stay(p, t, range)?;
        }
    }
    if out.inside.is_empty() {
        return Err("Nothing is seen or heard in this range".into());
    }
    if let Some(t) = main.filter(|_| out.sounds) {
        if t.muted || t.volume_db < QUIETEST {
            return Err("The main track is muted or almost silent, and the flattened clip with the sound of the range would lie there. Ask the user to turn it up first.".into());
        }
        out.volume_db = -t.volume_db;
    }
    // a reverb rings on over the edge: in the file and once more from the clip, or cut off
    for c in &heard {
        let rings = c.end() + Time::from_secs_f64(cl_fx::audio::reverb_tail(&c.audio));
        for e in [from, to] {
            if rings > c.end() && c.start < e && e < rings && e < end {
                return Err(format!("The reverb of \"{}\" rings over the edge at {} s. Take an edge up to {} s or from {} s on.", c.label(p), ms(e), ms(c.start), ms(rings)));
            }
        }
    }
    // the magnet pulls the main track together: only a track without gaps stays where it is
    if p.settings.main_track_magnet {
        let mut parts = vec![range];
        for c in main.iter().flat_map(|t| &t.clips) {
            parts.extend(outside(c, range));
        }
        parts.sort();
        let (mut at, mut gaps) = (Time::ZERO, Vec::new());
        for (a, b) in parts {
            if a != at {
                gaps.push((at, a));
            }
            at = b;
        }
        if let (Some(first), Some(last)) = (gaps.first(), gaps.last()) {
            // the range can take the gaps in, on the side they lie on
            let mut way = Vec::new();
            if first.0 <= from {
                way.push(format!("'from' up to {} s", ms(first.0)));
            }
            if last.0 > from {
                way.push(format!("'to' from {} s on", ms(last.1)));
            }
            return Err(format!("The main track would have a gap from {} to {} s, which its magnet closes: everything behind would move. Take {}, or close the gap first.", ms(first.0), ms(first.1), way.join(" and ")));
        }
    }
    Ok(out)
}

/// Neither seen nor heard at all
fn idle(t: &Track) -> bool {
    t.muted && (t.hidden || t.kind == TrackKind::Audio)
}

/// Parts of a clip before and after the range
fn outside(c: &Clip, (from, to): (Time, Time)) -> impl Iterator<Item = (Time, Time)> {
    [(c.start, c.end().min(from)), (c.start.max(to), c.end())].into_iter().filter(|r| r.1 > r.0)
}

/// The look of a clip or of an element on an effect or filter track
fn look(c: &Clip) -> ClipFx {
    match &c.content {
        ClipContent::Effect(r) => ClipFx { effects: vec![r.clone()], ..Default::default() },
        ClipContent::Filter(r) => ClipFx { filter: Some(r.clone()), ..Default::default() },
        _ => c.fx.clone(),
    }
}

/// Splitting shortens fades and animations, evens out speed curves and starts running effects anew:
/// refused where that would show or be heard in the part that stays. (Sound filters settle again
/// within a fraction of a second, as after every cut: that is let through.)
fn split_is_clean(p: &Project, c: &Clip, (from, to): (Time, Time), shown: bool, sounds: bool) -> Result<(), String> {
    let mixes = || shown && (cl_export::fx_mixes_frames(&look(c)) || c.fx.smooth_slowmo && c.speed < 0.999);
    let runs = || shown && cl_export::fx_runs_over_time(&look(c));
    let animated = || matches!(c.content, ClipContent::Media { media, kind: MediaKind::Image } if p.media(media).is_some_and(|m| cl_media::animation(&m.path).is_some()));
    let len = |a: &Option<AnimRef>| a.as_ref().map_or(Time::ZERO, |a| a.duration);
    let start = c.start + c.fade_in.max(len(&c.anim.intro));
    let end = c.end() - c.fade_out.max(len(&c.anim.outro));
    for (e, before) in [(from, true), (to, false)] {
        if e <= c.start || e >= c.end() {
            continue;
        }
        let why = if c.fx.speed_curve.is_some() {
            "has a speed curve"
        } else if c.anim.combo.is_some() && !before {
            "has an animation over its whole length"
        } else if e < if before { c.start + c.fade_in } else { start } {
            "is still fading or moving in"
        } else if e > if before { end } else { c.end() - c.fade_out } {
            "is already fading or moving out"
        } else if sounds && c.audio.normalize {
            "has \"Normalize loudness\", which would measure what is left of it anew,"
        } else if mixes() {
            "has an effect that mixes the frames around (like Trails, Stabilize or smooth slow motion)"
        } else if !before && runs() {
            "has an effect that runs over time (like Shake or Zoom pulse) and would start again"
        } else if !before && animated() {
            "is an animated image and would start again"
        } else {
            continue;
        };
        return Err(format!("\"{}\" {why} at the edge {} s and would change outside the range. Take the whole clip ({} … {} s) or another edge.", c.label(p), ms(e), ms(c.start), ms(c.end())));
    }
    Ok(())
}

/// A transition is either wholly in the file or stays as it is.
fn transitions_stay(p: &Project, t: &Track, (from, to): (Time, Time)) -> Result<(), String> {
    let clips: Vec<&Clip> = t.clips.iter().filter(|c| !c.disabled).collect();
    let media = |c: &Clip| matches!(c.content, ClipContent::Media { .. });
    for w in clips.windows(2) {
        let (a, b) = (w[0], w[1]);
        // the export joins clips up to 2 ms apart
        if a.transition_out.is_none() || (b.start - a.end()).0.abs() >= 2000 || !media(a) || !media(b) {
            continue;
        }
        let secs = cl_fx::transition_secs(a, b);
        let half = Time::from_secs_f64(secs / 2.0);
        let (x, y) = (b.start - half, b.start + half);
        // its length follows the shorter clip: what stays of a split one must be long enough
        let (mut left, mut right) = (a.clone(), b.clone());
        if b.start < from && from < b.end() {
            right.duration = from - b.start;
        }
        if a.start < to && to < a.end() {
            left.duration = a.end() - to;
        }
        let cut = |e: Time| x < e && e < y;
        if cut(from) || cut(to) || cl_fx::transition_secs(&left, &right) < secs {
            let whole = Time::from_secs_f64(secs);
            return Err(format!(
                "The transition at {} s from \"{}\" runs over an edge or needs more of the clip beside it. Take it in completely ('from' up to {} s, 'to' from {} s on) or leave {} s of the clip beside it.",
                ms(b.start), a.label(p), ms(x), ms(y), ms(whole)
            ));
        }
    }
    Ok(())
}

/// What the render of `range` depends on, and what the change relies on: equal means the file still
/// shows what lies there. A little more on both sides, for transitions (up to 2.5 s) and reverb (3.3 s).
fn content(p: &Project, (from, to): (Time, Time)) -> Project {
    let side = Time::from_secs_f64(4.0);
    let mut q = Project { name: String::new(), ..p.clone() };
    // these only matter for editing by hand (the magnet is looked at again before the change)
    let view = ProjectSettings::default();
    let s = &mut q.settings;
    (s.snapping, s.ripple_all_tracks, s.main_track_magnet, s.platform, s.aspect) = (view.snapping, view.ripple_all_tracks, view.main_track_magnet, view.platform, view.aspect);
    q.timeline.markers.clear();
    for t in &mut q.timeline.tracks {
        (t.name, t.collapsed, t.height) = (None, false, 1.0);
        t.clips.retain(|c| overlaps(c, (from - side, to + side)));
    }
    q.timeline.tracks.retain(|t| t.main || !t.clips.is_empty());
    let used: HashSet<MediaId> = q.timelines().flat_map(|t| &t.tracks).flat_map(|t| &t.clips).filter_map(|c| if let ClipContent::Media { media, .. } = c.content { Some(media) } else { None }).collect();
    q.media.retain(|m| used.contains(&m.id));
    q
}

/// Put one clip of `m` in the place of the range. Fails, and with it the whole step, if anything
/// around it moved.
fn replace(d: &mut Document, src: &OpSource, plan: &Plan, m: &MediaRef, range: (Time, Time)) -> cl_core::Result<ClipId> {
    let inside: HashSet<ClipId> = plan.inside.iter().copied().collect();
    let mut want: Vec<(TrackId, Time, Time)> = Vec::new();
    for t in &d.project().timeline.tracks {
        for c in &t.clips {
            if inside.contains(&c.id) {
                want.extend(outside(c, range).map(|r| (t.id, r.0, r.1)));
            } else {
                want.push((t.id, c.start, c.end()));
            }
        }
    }
    // without the magnet nothing slips into the hole while it is open
    let settings = d.project().settings.clone();
    d.apply(EditOp::SetSettings { settings: ProjectSettings { main_track_magnet: false, ..settings.clone() } }, src.clone())?;
    for id in &plan.inside {
        let mut mid = *id;
        for at in [range.0, range.1] {
            let c = d.project().find_clip(mid).ok_or(CoreError::ClipNotFound(mid))?.1;
            if c.start < at && at < c.end() {
                let right = d.apply(EditOp::SplitClip { clip: mid, at }, src.clone())?;
                if let (true, OpOutput::Clip(right)) = (at == range.0, right) {
                    mid = right;
                }
            }
        }
        d.apply(EditOp::RemoveClip { clip: mid }, src.clone())?;
    }
    // a transition that had no partner would find one in the new clip
    let before = d.project().timeline.tracks.iter().filter(|t| t.main).flat_map(|t| &t.clips).filter(|c| c.end() <= range.0).max_by_key(|c| c.start);
    if let Some(clip) = before.filter(|c| c.transition_out.is_some()).map(|c| c.id) {
        d.apply(EditOp::SetTransition { clip, transition: None }, src.clone())?;
    }
    d.apply(EditOp::ImportMedia { media: m.clone() }, src.clone())?;
    let mut clip = Clip::new(ClipContent::Media { media: m.id, kind: MediaKind::Video }, range.0, range.1 - range.0);
    clip.volume_db = plan.volume_db;
    // a mix with sound on one side only is meant so: not spread to both
    clip.audio.channels = Some(Channels::Stereo);
    let id = clip.id;
    d.apply(EditOp::AddClip { track: plan.main, clip }, src.clone())?;
    d.apply(EditOp::SetSettings { settings }, src.clone())?;

    let mut got: Vec<(TrackId, Time, Time)> = Vec::new();
    let mut new = None;
    for t in &d.project().timeline.tracks {
        for c in &t.clips {
            if c.id == id {
                new = Some((t.main, c.start, c.end()));
            } else {
                got.push((t.id, c.start, c.end()));
            }
        }
    }
    want.sort();
    got.sort();
    if want != got || new != Some((true, range.0, range.1)) {
        return Err(CoreError::InvalidValue);
    }
    Ok(id)
}

impl McpServer {
    pub(super) fn flatten(&self, a: &Value) -> ToolResult {
        use cl_export::{Codec, Format, Quality};
        // its times are as old as those of a cut
        self.times_fit("cut_ranges", a)?;
        let (from, to) = (secs(a, "from")?, secs(a, "to")?);
        // both ProRes with PCM sound: H.264 with AAC shifts the brightness by a level and the sound a little
        let full = match text(a, "quality").unwrap_or("high") {
            "high" => true,
            "medium" => false,
            _ => return err("'quality' must be high or medium"),
        };
        let (p, rev) = {
            let d = self.lock();
            (d.project().clone(), d.revision())
        };
        if let Some(r) = expected(a).filter(|r| *r != rev) {
            return err(format!("The project changed since revision {r} (now {rev}). Nothing was changed; read list_timeline again."));
        }
        let range = edges(&p, from, to);
        if range.1 <= range.0 {
            return err(format!("The range is empty: it needs at least one frame inside the project (0 … {} s). Nothing was changed.", p.duration().as_secs_f64()));
        }
        let refused = |e: String| format!("{e} Nothing was changed.");
        let first = plan(&p, range).map_err(|e| ToolErr(refused(e)))?;
        let beside = || {
            let (_, c) = first.inside.iter().filter_map(|c| p.find_clip(*c)).find(|(_, c)| matches!(c.content, ClipContent::Media { media, .. } if p.compound_of(media).is_none()))?;
            let ClipContent::Media { media, .. } = c.content else { return None };
            p.media(media)?.path.parent().map(Path::to_path_buf)
        };
        let Some(dir) = self.generated.clone().or_else(beside) else { return err("No folder for the new file. Nothing was changed.") };

        let fps = p.settings.fps;
        let mut s = cl_export::ExportSettings::from_project(&p);
        // on black like the finished export: effects and blend modes work on what lies below them, and
        // over a transparent ground they gave another picture. 4444 keeps the full colour resolution.
        (s.format, s.codec, s.quality, s.full_color) = (Format::Mov, Codec::ProRes, Quality::Higher, full);
        (s.include_audio, s.chapters, s.loudness) = (first.sounds, false, None);
        // up to a whole frame, also where the project ends between two
        let until = at_frame(range.1.first_frame_from(fps), fps).max(range.1);
        s.range = Some((range.0, until));
        let area = p.settings.width as f64 * p.settings.height as f64 / (1920.0 * 1080.0) * fps.as_f64() / 30.0;
        let need = ((area * if full { HIGH_BYTES } else { MEDIUM_BYTES } + 192e3) * (until - range.0).as_secs_f64()) as u64;
        let (me, fonts) = (self.clone(), self.fonts());
        self.jobs.run("flatten", wait_secs(a), move |job| {
            std::fs::create_dir_all(&dir).map_err(|e| refused(format!("{}: {e}.", dir.display())))?;
            remove_half_files(&dir);
            if let Some(free) = cl_export::free_space(&dir).filter(|f| *f < need) {
                let way = if full { "Take a shorter range or quality 'medium'" } else { "Take a shorter range" };
                return Err(refused(format!("Not enough free space in {}: the file can take up to {}, {} are free. {way}, or ask the user to free some space.", dir.display(), cl_export::size_text(need), cl_export::size_text(free))));
            }
            // a name of its own: undo, other projects and copies may still use an earlier file
            let name = || dir.join(format!("Flattened {:.2}-{:.2} {}.mov", range.0.as_secs_f64(), range.1.as_secs_f64(), &crate::new_token()[..12]));
            let mut path = name();
            while path.exists() {
                path = name();
            }
            let mut file = Rendered { path, keep: false };
            // what is neither seen nor heard may miss its files
            let mut seen = p.clone();
            seen.timeline.tracks.retain(|t| !idle(t));
            render(&seen, &s, &fonts, &file.path, job, 0.98).map_err(|e| refused(format!("{e}.")))?;
            let mut m = cl_media::probe(&file.path).map_err(|e| refused(format!("The new file can't be read: {e}.")))?;
            let len = range.1 - range.0;
            let frame = Time::from_secs_f64(1.0 / fps.as_f64());
            if m.kind != MediaKind::Video || m.duration + frame < len {
                return Err(refused("The render came out too short.".into()));
            }
            // the file counts in its own time base: a µs less would shorten the clip and leave a gap
            m.duration = m.duration.max(len);
            if job.cancelled() {
                return Err("Canceled".into());
            }

            let d = me.lock();
            if me.closed.load(Ordering::Relaxed) || !d.project().open.is_empty() || content(d.project(), range) != content(&p, range) {
                return Err(format!("The project changed in this range while it was rendered (now revision {}). Nothing was changed; read list_timeline again.", d.revision()));
            }
            // again: what lies farther away may have changed
            let plan = plan(d.project(), range).map_err(refused)?;
            let clip = me.write(d, Some("Flatten range"), |d, src| replace(d, src, &plan, &m, range)).map_err(|e| refused(format!("{}.", e.0)))?;
            file.keep = true;

            let track = me.lock().project().find_clip(clip).map(|x| x.0.id.to_string());
            let mut v = json!({
                "clip_id": clip.to_string(), "track_id": track, "media_id": m.id.to_string(), "path": file.path,
                "from": range.0.as_secs_f64(), "to": range.1.as_secs_f64(),
                "replaced_clips": plan.inside.len(),
                "megabytes": round1(std::fs::metadata(&file.path).map_or(0.0, |x| x.len() as f32 / 1e6)),
            });
            if !plan.left_alone.is_empty() {
                v["left_alone"] = json!(plan.left_alone);
                v["note"] = json!("The clips in left_alone are neither seen nor heard: they are not in the file and still lie where they were.");
            }
            if !plan.not_included.is_empty() {
                v["not_included"] = json!(plan.not_included);
            }
            crate::picture::note_missing(&mut v, &seen, &fonts, range);
            Ok(v.into())
        })
    }
}

#[cfg(test)]
#[path = "flatten_tests.rs"]
mod tests;
