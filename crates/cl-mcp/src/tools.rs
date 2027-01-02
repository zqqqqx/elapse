//! The tools: their list with schemas and what each one does.

use crate::activity::Kind;
use crate::edit::{self, Snap};
use crate::jobs::{Job, MAX_WAIT};
use crate::{hub, jobs, requests, sense, sound};
use crate::{check, guide, look, picture, McpServer, Out, ToolErr, ToolResult};
use cl_core::*;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::result::Result;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

// below this module: it works with the private helpers here
#[path = "flatten.rs"]
mod flatten;
pub use flatten::remove_half_files;

/// An undo label as shown: without its translator context („Relink media~one“ → „Relink media“)
pub(crate) fn shown(label: &str) -> &str {
    label.split('~').next().unwrap_or(label)
}

/// An answer much longer than this no longer fits into the context of the usual clients
const MAX_TEXT: usize = 45_000;

/// For what an answer can do without: wait this long for the project at most
const GLANCE: Duration = Duration::from_millis(500);

fn num(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64)
}
fn secs(v: &Value, key: &str) -> Result<Time, ToolErr> {
    opt_secs(v, key).ok_or_else(|| ToolErr(format!("'{key}' (seconds) is missing")))
}
fn opt_secs(v: &Value, key: &str) -> Option<Time> {
    num(v, key).map(Time::from_secs_f64)
}
fn flag(v: &Value, key: &str, default: bool) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(default)
}
fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}
fn id<T: std::str::FromStr>(v: &Value, key: &str) -> Result<T, ToolErr> {
    text(v, key)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| ToolErr(format!("'{key}' is missing or not a valid ID")))
}
fn opt_id<T: std::str::FromStr>(v: &Value, key: &str) -> Result<Option<T>, ToolErr> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => id(v, key).map(Some),
    }
}
fn err<T>(s: impl Into<String>) -> Result<T, ToolErr> {
    Err(ToolErr(s.into()))
}
/// Seconds with milliseconds, for measured values (places of clips stay exact)
fn ms(t: Time) -> f64 {
    (t.as_secs_f64() * 1000.0).round() / 1000.0
}
fn round1(v: f32) -> f64 {
    (v as f64 * 10.0).round() / 10.0
}

pub(crate) struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    pub write: bool,
    pub kind: Kind,
    schema: fn() -> Value,
}

fn obj(props: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": props, "required": required })
}
fn none() -> Value {
    obj(json!({}), &[])
}
fn with(mut a: Value, b: Value) -> Value {
    if let (Value::Object(a), Value::Object(b)) = (&mut a, b) {
        a.extend(b);
    }
    a
}
/// Part of the timeline and track, for the listening and looking tools
fn range(more: Value) -> Value {
    with(
        json!({
            "from": { "type": "number", "description": "Start on the timeline in seconds (default 0)" },
            "to": { "type": "number", "description": "End on the timeline in seconds (default: the end)" },
            "track_id": { "type": "string", "description": "Only this track. Default: the main track if it has sound, else the first track with sound" }
        }),
        more,
    )
}
/// Part of the timeline for what is seen in the finished picture
fn span() -> Value {
    json!({
        "from": { "type": "number", "description": "Start on the timeline in seconds (default 0)" },
        "to": { "type": "number", "description": "End on the timeline in seconds (default: the end)" }
    })
}
fn wait() -> Value {
    json!({ "wait": { "type": "number", "description": "Seconds to wait for the result, 0–25 (default 20). After that you get a job_id for job_status" } })
}

pub(crate) const TOOLS: &[Tool] = &[
    Tool {
        name: "guide",
        description: "How Elapse works and how to cut cleanly with it. Read 'start' before the first edit; other topics when you need them.",
        write: false,
        kind: Kind::Read,
        schema: || obj(json!({ "topic": { "type": "string", "enum": guide::TOPICS.iter().map(|t| t.0).collect::<Vec<_>>(), "description": "Default: start" } }), &[]),
    },
    Tool { name: "project_info", description: "Project name, format (resolution, frame rate, aspect ratio), duration, revision, number of tracks/clips, and what you are allowed to do. warning: the footage is portrait and the project landscape, or the other way round.", write: false, kind: Kind::Read, schema: || obj(json!({ "go_on": { "type": "boolean", "description": "Only after the user stopped you and then asked you to go on" } }), &[]) },
    Tool { name: "list_projects", description: "The user's projects with name, path, length and age. in_window: the user has it open and sees it. yours: you work in it. other_agents: another agent works in it.", write: false, kind: Kind::Read, schema: none },
    Tool {
        name: "open_project",
        description: "Work in another project, or in a new one, without changing what the user has open. All tools then work there; it is saved by itself. Only if the user named the project or asked for a new one; guide topic 'projects' first. Answers like project_info.",
        write: false,
        kind: Kind::Read,
        schema: || obj(json!({
            "project": { "type": "string", "description": "Name or path from list_projects" },
            "new": { "type": "string", "description": "Instead: name of a new, empty project" }
        }), &[]),
    },
    Tool {
        name: "list_timeline",
        description: "Tracks with their clips: ID, label, start/end/duration, source range, and everything that differs from the default (speed, volume, fades, transition, disabled …). compound: true = a compound clip, with its name and the number of clips inside. Long timelines: use from/to.",
        write: false,
        kind: Kind::Read,
        schema: || obj(json!({
            "from": { "type": "number", "description": "Only clips after this time (seconds)" },
            "to": { "type": "number", "description": "Only clips before this time (seconds)" }
        }), &[]),
    },
    Tool {
        name: "work_in_background",
        description: "Work without moving the user's view: timeline, playhead and player in Elapse stay where they are. Switch it on when the user asks for it or goes on editing themselves, off when they want to watch again. Editing works the same.",
        write: false,
        kind: Kind::Read,
        schema: || obj(json!({ "on": { "type": "boolean", "description": "Default true" } }), &[]),
    },
    Tool { name: "get_clip", description: "Everything about one clip as raw JSON (effects, keyframes, text style …), in the form apply_ops takes back. compound: true beside it = a compound clip.", write: false, kind: Kind::Read, schema: || obj(json!({ "clip_id": { "type": "string" } }), &["clip_id"]) },
    Tool { name: "list_media", description: "Imported media with ID, path, type, duration, resolution, codecs and whether a clip uses it (used). compound: true = the render of a compound clip, no file of its own.", write: false, kind: Kind::Read, schema: none },
    Tool { name: "list_fonts", description: "Imported font families of the font library.", write: false, kind: Kind::Read, schema: none },
    Tool {
        name: "list_catalog",
        description: "IDs of the available transitions, effects or filters.",
        write: false,
        kind: Kind::Read,
        schema: || obj(json!({ "kind": { "type": "string", "enum": ["transition", "effect", "filter"] } }), &["kind"]),
    },
    Tool { name: "history", description: "Edit history (oldest first) with source (interface, MCP, plugin).", write: false, kind: Kind::Read, schema: none },
    Tool {
        name: "get_transcript",
        description: "What is said, with times on the timeline. Recognized on this computer; the first run takes a while. Lines by default, words:true gives every word with start and end. Follow 'next_from' for the rest.",
        write: false,
        kind: Kind::Listen,
        schema: || obj(range(with(json!({
            "words": { "type": "boolean", "description": "Every word as [start, end, text]" },
            "speakers": { "type": "boolean", "description": "Also who says it (S1, S2 …)" }
        }), wait())), &[]),
    },
    Tool {
        name: "find_speakers",
        description: "Who speaks when (S1, S2 …, up to 8 per recording): turns, talk time and loudness of each, and where they talk over each other. For cutting conversations.",
        write: false,
        kind: Kind::Listen,
        schema: || obj(range(wait()), &[]),
    },
    Tool {
        name: "find_pauses",
        description: "Quiet ranges, ready for cut_ranges: a little silence is already left on both sides.",
        write: false,
        kind: Kind::Listen,
        schema: || obj(range(with(json!({
            "min": { "type": "number", "description": "Shortest pause in seconds (default 0.55)" },
            "threshold_db": { "type": "number", "description": "Quiet = this far below the loudest spot (default -32; with background noise e.g. -24)" },
            "keep_ms": { "type": "number", "description": "Silence left on each side (default 120)" }
        }), wait())), &[]),
    },
    Tool {
        name: "find_scenes",
        description: "Scene changes inside the footage (cuts already in a file), from the main track. Where clips of the timeline meet is known without looking and comes separately as clip_cuts, also for clips inside compound clips. Hard cuts only: no slow dissolves, and a jump sideways within the same shot counts as camera motion.",
        write: false,
        kind: Kind::Look,
        schema: || obj(range(with(json!({ "sensitivity": { "type": "number", "description": "0–1, higher finds more (default 0.5)" } }), wait())), &[]),
    },
    Tool {
        name: "find_dark",
        description: "Dark stretches of the finished picture (black screens, failed or very dim shots), with their mean brightness.",
        write: false,
        kind: Kind::Look,
        schema: || obj(with(span(), with(json!({
            "threshold": { "type": "number", "description": "Dark = mean brightness of the frame below this, 0 (black) … 1 (white), default 0.1" },
            "min": { "type": "number", "description": "Shortest stretch in seconds (default 0.5)" }
        }), wait())), &[]),
    },
    Tool {
        name: "find_flicker",
        description: "Fast flicker between light and dark in the finished picture that can be dangerous for people with photosensitive epilepsy: more than 3 flashes within a second over at least a quarter of the picture. A hint after the usual guidelines (simplified), not a medical test. export checks the same.",
        write: false,
        kind: Kind::Check,
        schema: || obj(with(span(), wait()), &[]),
    },
    Tool {
        name: "find_beats",
        description: "Beats and tempo of the music in a clip, for cutting on the beat.",
        write: false,
        kind: Kind::Listen,
        schema: || obj(with(json!({ "clip_id": { "type": "string", "description": "Music clip (see list_timeline)" } }), wait()), &["clip_id"]),
    },
    Tool {
        name: "get_loudness",
        description: "Loudness curve (dB, peak per step) and outstandingly loud moments. Default: all tracks together.",
        write: false,
        kind: Kind::Listen,
        schema: || obj(range(with(json!({ "step": { "type": "number", "description": "Seconds per value, from 0.01 (default: about 200 values)" } }), wait())), &[]),
    },
    Tool {
        name: "overview",
        description: "One picture of a range: film strip of the finished edit, loudness curve (dark red = pauses), cuts (coral lines; grey = inside compound clips and on other tracks) and, once recognized, the words, all on one time axis. Between two cuts you see only what plays there; 'pictures' lists the exact time of each picture. The best first look; then go closer with from/to.",
        write: false,
        kind: Kind::Look,
        schema: || obj(range(wait()), &[]),
    },
    Tool {
        name: "look_at",
        description: "Frames of the finished edit (with texts, effects, transitions) at the given times, or of a source file with media_id. Several come as labelled sheets of up to 12.",
        write: false,
        kind: Kind::Look,
        schema: || obj(with(json!({
            "times": { "type": "array", "items": { "type": "number" }, "description": "1–48 times in seconds" },
            "frames": { "type": "array", "items": { "type": "integer" }, "description": "Instead of times: frame numbers from 0, at the frame rate of the project (with media_id: of the file)" },
            "media_id": { "type": "string", "description": "Look into this file instead (times = source time)" },
            "brighten": { "type": ["boolean", "number"], "description": "Lift dark pictures for looking only; the video stays as it is. true = as much as each picture needs, or a factor 1–16 for the shadows of all" }
        }), wait()), &[]),
    },
    Tool {
        name: "compare_frames",
        description: "How alike two moments of the finished edit (or of a file) are, and how the content moved between them; numbers only. similarity 0–1 is the mean of 'structure' (shapes in greyscale, SSIM) and 'color' (1 minus three times the mean colour difference): above 0.9 nearly the same picture, below 0.4 another one. motion follows small blocks from a to b: 'amount' = mean distance and 'shift' = typical movement (x right, y down), both as shares of the picture width; 'moving_area' = share of the picture that moved; steps above 0.15 are not followed.",
        write: false,
        kind: Kind::Look,
        schema: || obj(with(json!({
            "a": { "type": "number", "description": "First time in seconds" },
            "b": { "type": "number", "description": "Second time in seconds" },
            "media_id": { "type": "string", "description": "Compare in this file instead (a and b = source time)" }
        }), wait()), &["a", "b"]),
    },
    Tool {
        name: "level_speakers",
        description: "Makes all speakers equally loud, by the volume of the clips (keyframes where several talk in one clip), and softens cuts where that changes the background noise. One undo step. Do it after cutting; twice does no harm.",
        write: true,
        kind: Kind::Edit,
        schema: || obj(range(with(json!({
            "target_lufs": { "type": "number", "description": "Loudness for everyone (default: the average of the speakers, so the whole stays as loud as it is)" },
            "max_db": { "type": "number", "description": "Largest change per speaker (default 12): a very quiet voice brings its noise up with it" },
            "dry_run": { "type": "boolean", "description": "Only measure" }
        }), wait())), &[]),
    },
    Tool {
        name: "fill_room_tone",
        description: "Lays the room sound of the same recording under holes, so that no dead silence is heard. With 'ranges' it replaces the sound there, e.g. a cough or a click between two sentences (the picture stays). One undo step.",
        write: true,
        kind: Kind::Add,
        schema: || obj(range(with(json!({
            "ranges": { "type": "array", "items": { "type": "object", "properties": { "from": { "type": "number" }, "to": { "type": "number" } }, "required": ["from", "to"] }, "description": "Replace the sound here. Without it: every hole between two sounds of the track" }
        }), wait())), &[]),
    },
    Tool {
        name: "import_media",
        description: "Imports a video, audio or image file from a local path into the media pool.",
        write: true,
        kind: Kind::Add,
        schema: || obj(json!({ "path": { "type": "string", "description": "Absolute file path" } }), &["path"]),
    },
    Tool {
        name: "remove_media",
        description: "Takes media out of the PROJECT, by media_ids or all unused ones. The files on the disk stay untouched. Refused as a whole if a clip still uses one of them, also inside compound clips. One undo step.",
        write: true,
        kind: Kind::Edit,
        schema: || obj(json!({
            "media_ids": { "type": "array", "items": { "type": "string" }, "description": "See list_media" },
            "unused": { "type": "boolean", "description": "Instead: everything no clip uses" }
        }), &[]),
    },
    Tool {
        name: "add_media_clip",
        description: "Puts an imported media file, or a part of it, on the timeline. Videos go to the main track (the magnet appends at the end).",
        write: true,
        kind: Kind::Add,
        schema: || obj(json!({
            "media_id": { "type": "string" },
            "start": { "type": "number", "description": "Start time in seconds (optional)" },
            "source_in": { "type": "number", "description": "Where in the file it starts, in seconds (default 0)" },
            "duration": { "type": "number", "description": "Duration in seconds (optional, default: the rest of the file, or 5 s for images)" },
            "track_id": { "type": "string", "description": "Track (default: chosen to fit)" }
        }), &["media_id"]),
    },
    Tool {
        name: "add_text",
        description: "Adds a text clip (on its own text track).",
        write: true,
        kind: Kind::Add,
        schema: || obj(json!({
            "text": { "type": "string" },
            "start": { "type": "number" },
            "duration": { "type": "number" },
            "position": { "type": "string", "enum": ["top", "center", "bottom"], "description": "Default center" },
            "x": { "type": "number", "description": "Or exactly: pixels from the center, right positive" },
            "y": { "type": "number", "description": "Pixels from the center, down positive" },
            "animate_in": { "type": "string", "description": "How it appears: fade, slide-left (comes from the left), slide-right, slide-up (from below), slide-down, pop, zoom-in, rise …" },
            "animate_out": { "type": "string", "description": "How it leaves, same names" },
            "font_family": { "type": "string", "description": "Family name from list_fonts; without it the text is drawn in Inter" },
            "size": { "type": "number", "description": "Height of the letters in pixels of the project (default 64)" },
            "color": { "type": "string", "description": "#rrggbb" },
            "uppercase": { "type": "boolean" }
        }), &["text", "start", "duration"]),
    },
    Tool {
        name: "cut_ranges",
        description: "Removes ranges (or keeps only them) and closes the gaps, all as one undo step or not at all. All times refer to the timeline BEFORE the call, so pass every range at once. Boundaries are moved out of words and onto frames; short audio fades prevent clicks.",
        write: true,
        kind: Kind::Cut,
        schema: || obj(with(json!({
            "ranges": { "type": "array", "items": { "type": "object", "properties": { "from": { "type": "number" }, "to": { "type": "number" } }, "required": ["from", "to"] }, "description": "Seconds on the timeline" },
            "mode": { "type": "string", "enum": ["remove", "keep"], "description": "keep = remove everything else (default remove)" },
            "snap": { "type": "string", "enum": ["auto", "word", "pause", "frame"], "description": "auto (default): out of words where the transcript is known, else to the quietest spot within 0.25 s. frame: exactly your times, on whole frames" },
            "pad_ms": { "type": "number", "description": "Distance kept to words (default 60)" },
            "fade_ms": { "type": "number", "description": "Audio fade on both sides of each cut (default 15, 0 = none)" },
            "track_id": { "type": "string", "description": "Track to listen to for words and pauses (default: the main track if it has sound)" },
            "keep_tracks": { "type": "array", "items": { "type": "string" }, "description": "Track IDs that must not be cut, e.g. background music" },
            "dry_run": { "type": "boolean", "description": "Only return where the cuts would fall" }
        }), wait()), &["ranges"]),
    },
    Tool {
        name: "split_clip",
        description: "Splits a clip at one or more timeline positions (seconds). Returns all parts from left to right; the first one keeps the ID.",
        write: true,
        kind: Kind::Cut,
        schema: || obj(json!({ "clip_id": { "type": "string" }, "at": { "type": "number" }, "times": { "type": "array", "items": { "type": "number" }, "description": "Several positions instead of 'at'" } }), &["clip_id"]),
    },
    Tool {
        name: "trim_clip",
        description: "Moves the start (edge=start) or the end (edge=end) of a clip to a timeline position in seconds.",
        write: true,
        kind: Kind::Cut,
        schema: || obj(json!({
            "clip_id": { "type": "string" },
            "edge": { "type": "string", "enum": ["start", "end"] },
            "to": { "type": "number" }
        }), &["clip_id", "edge", "to"]),
    },
    Tool {
        name: "delete_clip",
        description: "Deletes one or more clips, as one undo step, all or none. On the main track the following clips close up (magnet).",
        write: true,
        kind: Kind::Cut,
        schema: || obj(json!({ "clip_id": { "type": "string" }, "clip_ids": { "type": "array", "items": { "type": "string" }, "description": "Several instead of clip_id" } }), &[]),
    },
    Tool {
        name: "move_clip",
        description: "Moves one or more clips: to a time, by some seconds, or before/after another clip (that also changes the order on the main track), and to another or a new track. One undo step. To sort clips, pass clip_ids in the order you want, with before_clip or after_clip; for a random order use shuffle. If the place is taken, the clip goes to a new track above; the answer says where each one is (of more than 5 only the first, and which ones changed track).",
        write: true,
        kind: Kind::Move,
        schema: || obj(json!({
            "clip_id": { "type": "string" },
            "clip_ids": { "type": "array", "items": { "type": "string" }, "description": "Several instead of clip_id: they keep their distances; before/after puts them in this order" },
            "start": { "type": "number", "description": "New start of the (first) clip" },
            "by": { "type": "number", "description": "Or: seconds later, negative = earlier" },
            "before_clip": { "type": "string", "description": "Or: directly before this clip, on its track" },
            "after_clip": { "type": "string", "description": "Or: directly after this clip, on its track" },
            "track_id": { "type": "string", "description": "Target track (default: stays on its own)" },
            "new_track": { "type": "boolean", "description": "Onto a new track on top of all others, e.g. as picture in picture" },
            "shuffle": { "type": "boolean", "description": "Puts clip_ids in a random order: where they are, among each other's places, or together at before_clip/after_clip. Clips grouped with them on other tracks (sound, captions) go along. Refused if something has no room. Returns the order and the seed" },
            "seed": { "type": "integer", "description": "For shuffle: the same clip_ids and seed give the same order again" }
        }), &[]),
    },
    Tool {
        name: "move_range",
        description: "Takes everything from 'from' to 'to' out of the main track and puts it in front of 'before', in one step: for changing the order of sentences or scenes without splitting by hand. All times are from before the call. Boundaries are moved out of words, like in cut_ranges. Returns the moved clips.",
        write: true,
        kind: Kind::Move,
        schema: || obj(json!({
            "from": { "type": "number" },
            "to": { "type": "number" },
            "before": { "type": "number", "description": "Timeline position it goes to: 0 = to the very beginning, the end of the project = to the end" },
            "snap": { "type": "string", "enum": ["auto", "frame"], "description": "frame: exactly your times, on whole frames" }
        }), &["from", "to", "before"]),
    },
    Tool {
        name: "copy_clip",
        description: "Puts a copy of a clip or, with from/to, of a part of it, with all its settings, at another time. On the main track with magnet it is inserted there and everything behind moves on; elsewhere, if the place is taken, it goes to a new track above.",
        write: true,
        kind: Kind::Add,
        schema: || obj(json!({ "clip_id": { "type": "string" }, "start": { "type": "number", "description": "Where the copy goes" }, "from": { "type": "number", "description": "Only from this time on (seconds on the timeline, inside the clip)" }, "to": { "type": "number", "description": "Only up to this time" }, "track_id": { "type": "string", "description": "Default: the track of the clip" }, "new_track": { "type": "boolean", "description": "Onto a new track on top of all others, e.g. as picture in picture" } }), &["clip_id", "start"]),
    },
    Tool {
        name: "animate_clip",
        description: "Moves a clip within the picture over time (keyframes): slide in, slow zoom, follow something, fade. The value glides from point to point. Replaces earlier motion of the properties you pass; an empty list removes all motion.",
        write: true,
        kind: Kind::Move,
        schema: || obj(json!({
            "clip_id": { "type": "string" },
            "points": { "type": "array", "items": { "type": "object", "properties": {
                "at": { "type": "number", "description": "Seconds on the timeline, inside the clip" },
                "x": { "type": "number", "description": "Pixels from the center, right positive" },
                "y": { "type": "number", "description": "Pixels from the center, down positive" },
                "scale": { "type": "number", "description": "1 = fitted into the picture" },
                "rotation": { "type": "number", "description": "Degrees" },
                "opacity": { "type": "number", "description": "0 … 1" },
                "ease": { "type": "string", "enum": ["smooth", "linear", "in", "out", "hold"], "description": "How it goes on from here (default smooth)" }
            }, "required": ["at"] } }
        }), &["clip_id", "points"]),
    },
    Tool {
        name: "set_clip",
        description: "Changes properties of one clip or of several alike: sound, speed, place and size in the picture, crop, mirror, text. Only what you pass changes, all as one undo step. A property set here loses its keyframes. For more than 5 clips the answer is only a count and the first places.",
        write: true,
        kind: Kind::Edit,
        schema: || obj(json!({
            "clip_id": { "type": "string" },
            "clip_ids": { "type": "array", "items": { "type": "string" }, "description": "Several instead of clip_id: all get the same values" },
            "muted": { "type": "boolean", "description": "No sound (true), or back to normal volume (false)" },
            "volume_db": { "type": "number", "description": "-60 … 20, 0 = unchanged" },
            "fade_in": { "type": "number", "description": "Audio fade in seconds" },
            "fade_out": { "type": "number", "description": "Audio fade out seconds" },
            "speed": { "type": "number", "description": "1 = normal; the duration follows. A clip that would run into the next one moves to a free or new track above (track_id in the answer). When the main track then closes up, clips on other tracks grouped with the moved ones go along" },
            "opacity": { "type": "number", "description": "0 … 1" },
            "x": { "type": "number", "description": "Pixels from the center, right positive" },
            "y": { "type": "number", "description": "Pixels from the center, down positive" },
            "scale": { "type": "number", "description": "1 = fitted into the picture" },
            "rotation": { "type": "number", "description": "Degrees" },
            "fill": { "type": "boolean", "description": "Fill the whole picture, centered; what sticks out is cut off" },
            "corner": { "type": "string", "enum": ["top_left", "top_right", "bottom_left", "bottom_right"], "description": "Small in this corner (picture in picture), with a margin; size by scale (default 0.3), crop is taken into account" },
            "crop": { "type": "object", "description": "Cut off at each side, 0 … 1 of the picture", "properties": { "left": { "type": "number" }, "right": { "type": "number" }, "top": { "type": "number" }, "bottom": { "type": "number" } } },
            "flip_h": { "type": "boolean", "description": "Mirrored left to right" },
            "flip_v": { "type": "boolean", "description": "Upside down" },
            "disabled": { "type": "boolean", "description": "Stays on the timeline, is not shown or heard" },
            "text": { "type": "string", "description": "Text clips only" },
            "font_family": { "type": "string", "description": "Text clips only" },
            "size": { "type": "number", "description": "Text clips only" },
            "color": { "type": "string", "description": "Text clips only, #rrggbb" }
        }), &[]),
    },
    Tool {
        name: "set_transition",
        description: "Transition from a clip to the next one on the same track (IDs: list_catalog), or none.",
        write: true,
        kind: Kind::Edit,
        schema: || obj(json!({
            "clip_id": { "type": "string", "description": "The clip before the cut" },
            "transition": { "type": ["string", "null"], "description": "ID, or null to remove it" },
            "duration": { "type": "number", "description": "Seconds, 0.1 … 5 (default 0.5)" }
        }), &["clip_id", "transition"]),
    },
    Tool {
        name: "flatten",
        description: "Renders a range of the finished edit (all visible tracks, texts, effects and the sound) into one new video file and puts one clip of it on the main track in place of everything there. Nothing around it moves; one undo step. For ranges with very many small cuts or stacked effects. Final: apart from undo, what is inside can no longer be edited. To keep it editable, use the op create_compound instead. Refuses if a cut at an edge would change what stays beside it (transition, fade, reverb, Normalize loudness, effects that run over time), and says where to put it. Sound filters (denoise, echo, voice) start anew at the end of the range and may differ there for a fraction of a second; empty areas become black, also in a transparent export.",
        write: true,
        kind: Kind::Edit,
        schema: || obj(with(json!({
            "from": { "type": "number", "description": "Start on the timeline in seconds (goes to the nearest frame)" },
            "to": { "type": "number", "description": "End on the timeline in seconds" },
            "quality": { "type": "string", "enum": ["high", "medium"], "description": "high (default): ProRes 4444, no visible loss, 1 to 3 GB per minute at 1080p30. medium: ProRes 422, colour edges a little softer, about a third smaller" }
        }), wait()), &["from", "to"]),
    },
    Tool {
        name: "set_format",
        description: "Changes the project format: aspect ratio (e.g. '9:16', '16:9', '1:1') or width/height, optionally fps.",
        write: true,
        kind: Kind::Edit,
        schema: || obj(json!({
            "aspect": { "type": "string" },
            "width": { "type": "integer" },
            "height": { "type": "integer" },
            "fps": { "type": "string", "description": "e.g. '30', '29.97', '60'" },
            "fill": { "type": "boolean", "description": "Also make every video and picture that is not a small overlay fill the new format (no black bars)" }
        }), &[]),
    },
    Tool {
        name: "apply_ops",
        description: "Advanced: applies a list of raw EditOps (JSON, field 'op', times in MICROseconds) as one undo step; if one fails, none is applied. Read guide topic 'ops' first.",
        write: true,
        kind: Kind::Edit,
        schema: || obj(json!({ "ops": { "type": "array", "items": { "type": "object" } } }), &["ops"]),
    },
    Tool {
        name: "undo",
        description: "Undoes your last change; what the user did after it stays. If the user changed the same place since, nothing happens. include_user:true undoes the last step whoever made it: ask before.",
        write: true,
        kind: Kind::Undo,
        schema: || obj(json!({ "include_user": { "type": "boolean" } }), &[]),
    },
    Tool { name: "redo", description: "Redoes your change that was undone last. A step of the user only with include_user:true: ask before.", write: true, kind: Kind::Undo, schema: || obj(json!({ "include_user": { "type": "boolean" } }), &[]) },
    Tool {
        name: "check_cuts",
        description: "Looks over the cuts and listens to the finished sound at each: words cut in half, clicks, jumps in loudness or background noise, holes in the room sound, gaps, flash frames. 'findings' has each kind once with its count and times (a range = that many in a row), the serious ones first; 'cuts' the details and clip IDs of the 20 most serious, without flash. frames:true adds a sheet with the picture before and after each cut (at most 8 cuts). Do this after cutting.",
        write: false,
        kind: Kind::Check,
        schema: || obj(range(with(json!({
            "frames": { "type": "boolean" },
            "ignore": { "type": "array", "items": { "type": "string", "enum": check::KINDS.map(|k| k.0) }, "description": "Kinds to leave out, e.g. [\"flash\"] for a fast montage" }
        }), wait())), &[]),
    },
    Tool {
        name: "render_preview",
        description: "Renders a range small and fast into a temporary file and returns its path, a sheet of 12 frames and the loudness.",
        write: false,
        kind: Kind::Render,
        schema: || obj(with(json!({ "from": { "type": "number" }, "to": { "type": "number" } }), wait()), &[]),
    },
    Tool {
        name: "export",
        description: "Exports the finished video into a new file. The ending decides the format: mp4, mov, mkv, webm, gif, wav, mp3, m4a, flac. Only when the user asked for the file. Pass on what comes back in 'warnings' (fast flicker); 'flicker_check' says so if not all of the file was looked at.",
        write: true,
        kind: Kind::Export,
        schema: || obj(with(json!({
            "path": { "type": "string", "description": "Absolute path of the new file" },
            "from": { "type": "number" },
            "to": { "type": "number" },
            "codec": { "type": "string", "enum": ["h264", "hevc", "av1", "vp9", "prores"], "description": "Default: H.264, VP9 for webm" },
            "quality": { "type": "string", "enum": ["lower", "recommended", "higher"] },
            "height": { "type": "integer", "description": "Scale to this height (default: project)" },
            "loudness": { "type": "number", "description": "Normalize to this many LUFS, e.g. -14" },
            "overwrite": { "type": "boolean", "description": "Replace an existing file; only if the user said so" }
        }), wait()), &["path"]),
    },
    Tool {
        name: "job_status",
        description: "Waits for a running job (transcript, preview, export …) and returns its result, or its progress.",
        write: false,
        kind: Kind::Read,
        schema: || obj(with(json!({ "job_id": { "type": "integer" } }), wait()), &["job_id"]),
    },
    Tool { name: "cancel_job", description: "Cancels a running job.", write: false, kind: Kind::Read, schema: || obj(json!({ "job_id": { "type": "integer" } }), &["job_id"]) },
];

/// Tools about other projects (see [`crate::hub`])
const ELSEWHERE: [&str; 2] = ["list_projects", "open_project"];

/// `hub`: in the running app, where a client can change the project
pub(crate) fn list(read_only: bool, hub: bool) -> Vec<Value> {
    TOOLS
        .iter()
        .filter(|t| !(read_only && t.write) && (hub || !ELSEWHERE.contains(&t.name)))
        .map(|t| {
            let mut schema = (t.schema)();
            if t.write {
                schema["properties"]["expected_revision"] = json!({ "type": "integer", "description": "Refuse if the project changed since this revision (e.g. by the user)" });
                schema["properties"]["request_id"] = json!({ "type": "string", "description": "Send one with every write: a new UUID for each change. If the answer got lost, send the same call with the same request_id: it is not done twice, you get the first result. Without one, read the timeline before you repeat a write" });
            }
            json!({
                "name": t.name,
                "description": t.description,
                "inputSchema": schema,
                "annotations": { "readOnlyHint": !t.write, "destructiveHint": matches!(t.name, "delete_clip" | "remove_media" | "cut_ranges" | "flatten" | "export") }
            })
        })
        .collect()
}

/// Tracks and clips; only what differs from the default is listed beyond place and source.
pub(crate) fn timeline_json(p: &Project, from: Option<Time>, to: Option<Time>) -> Value {
    let clip = |c: &Clip| {
        let mut v = json!({
            "clip_id": c.id.to_string(),
            "label": c.label(p),
            "start": c.start.as_secs_f64(),
            "duration": c.duration.as_secs_f64(),
            "end": c.end().as_secs_f64(),
            "source_in": c.source_in.as_secs_f64(),
        });
        let mut set = |k: &str, on: bool, x: Value| {
            if on {
                v[k] = x;
            }
        };
        match &c.content {
            ClipContent::Media { media, .. } => {
                set("media_id", true, json!(media.to_string()));
                set("source_out", true, json!((c.source_in + c.source_span()).as_secs_f64()));
                if let Some(s) = p.compound_of(*media) {
                    set("compound", true, json!(true));
                    set("compound_name", true, json!(s.name));
                    set("compound_clips", true, json!(clips_in(s)));
                }
            }
            ClipContent::Text(t) => set("text", true, json!(t.text)),
            ClipContent::Effect(f) | ClipContent::Filter(f) => set("effect", true, json!(f.id)),
        }
        set("speed", c.speed != 1.0, json!(c.speed));
        set("volume_db", c.volume_db != 0.0, json!(round1(c.volume_db)));
        set("opacity", c.opacity != 1.0, json!(c.opacity));
        set("disabled", c.disabled, json!(true));
        let t = c.transform;
        set("place", t != Transform::default(), json!({ "x": t.x, "y": t.y, "scale": t.scale, "rotation": t.rotation_deg }));
        set("crop", c.crop != Crop::default(), json!({ "left": c.crop.left, "right": c.crop.right, "top": c.crop.top, "bottom": c.crop.bottom }));
        set("keyframes", !c.keyframes.is_empty(), json!(c.keyframes.0.iter().filter(|k| !k.1.is_empty()).map(|k| format!("{:?}", k.0)).collect::<Vec<_>>()));
        set("reverse", c.fx.reverse, json!(true));
        set("fade_in", c.fade_in > Time::ZERO, json!(c.fade_in.as_secs_f64()));
        set("fade_out", c.fade_out > Time::ZERO, json!(c.fade_out.as_secs_f64()));
        set("effects", !c.fx.effects.is_empty(), json!(c.fx.effects.iter().map(|f| &f.id).collect::<Vec<_>>()));
        set("filter", c.fx.filter.is_some(), json!(c.fx.filter.as_ref().map(|f| &f.id)));
        if let Some(t) = &c.transition_out {
            set("transition_out", true, json!({ "id": t.id, "duration": t.duration.as_secs_f64() }));
        }
        v
    };
    json!({ "tracks": p
        .timeline
        .tracks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let mut v = json!({
                "index": i,
                "track_id": t.id.to_string(),
                "kind": format!("{:?}", t.kind),
                "main": t.main, "locked": t.locked, "hidden": t.hidden, "muted": t.muted, "volume_db": t.volume_db,
                "clips": t.clips.iter().filter(|c| from.is_none_or(|f| c.end() > f) && to.is_none_or(|e| c.start < e)).map(clip).collect::<Vec<_>>()
            });
            if let Some(n) = &t.name {
                v["name"] = json!(n);
            }
            v
        })
        .collect::<Vec<_>>() })
}

/// Place on the timeline a call is about, for the live display
fn place(p: &Project, a: &Value) -> Option<(Time, Time)> {
    let list = |k: &str, f: &str, l: &str| -> Option<(Time, Time)> {
        let v = a.get(k)?.as_array()?;
        let t = |x: &Value, key: &str| x.as_f64().or_else(|| num(x, key)).map(Time::from_secs_f64);
        Some((v.iter().filter_map(|x| t(x, f)).min()?, v.iter().filter_map(|x| t(x, l)).max()?))
    };
    if a.get("media_id").is_some() && ["times", "frames", "a"].iter().any(|k| a.get(k).is_some()) {
        return None; // source time
    }
    let point = |t: Time| (t, t);
    let frame = |t: Time| Time::from_secs_f64(t.as_secs_f64() / p.settings.fps.as_f64());
    list("ranges", "from", "to")
        .or_else(|| list("times", "", ""))
        .or_else(|| list("frames", "", "").map(|r| (frame(r.0), frame(r.1))))
        .or_else(|| opt_secs(a, "a").zip(opt_secs(a, "b")).map(|(x, y)| (x.min(y), x.max(y))))
        .or_else(|| opt_secs(a, "at").map(point))
        .or_else(|| {
            let c = p.find_clip(*clip_list(a).ok()?.first()?)?.1;
            Some((c.start, c.end()))
        })
        .or_else(|| match (opt_secs(a, "from"), opt_secs(a, "to")) {
            (None, None) => None,
            (f, t) => Some((f.unwrap_or(Time::ZERO), t.unwrap_or(p.duration()))),
        })
        .or_else(|| opt_secs(a, "start").map(|s| (s, s + opt_secs(a, "duration").unwrap_or(Time::ZERO))))
        .map(|(x, y)| (x.max(Time::ZERO).min(p.duration()), y.max(Time::ZERO).min(p.duration())))
}

fn clips_in(s: &Sequence) -> usize {
    s.timeline.tracks.iter().map(|t| t.clips.len()).sum()
}

/// As `set_format` takes it: „9:16“, „Original“, „Custom“
fn aspect_text(a: AspectPreset) -> String {
    match (AspectPreset::PRESETS.iter().find(|x| x.1 == a), a) {
        (Some((name, _)), _) => name.to_string(),
        (_, AspectPreset::Ratio(w, h)) => format!("{w}:{h}"),
        (_, a) => format!("{a:?}"),
    }
}

/// Upright or lying? Square, or nearly so, is neither.
fn portrait((w, h): (u32, u32)) -> Option<bool> {
    let (w, h) = (w as f32, h as f32);
    (w.min(h) > 0.0 && w.max(h) > w.min(h) * 1.1).then_some(h > w)
}

/// Warning when a picture of `size` (as shown, turned phone videos included) stands upright in a
/// lying project, or the other way round
fn misfit(p: &Project, kind: MediaKind, size: (u32, u32)) -> Option<String> {
    let what = match kind {
        MediaKind::Video => "Video",
        MediaKind::Image => "Picture",
        MediaKind::Audio => return None,
    };
    let (media, project) = (portrait(size)?, portrait((p.settings.width, p.settings.height))?);
    if media == project {
        return None;
    }
    let ratio = (size.0 as f32 / size.1 as f32).ln();
    let far = |a: AspectPreset| match a {
        AspectPreset::Ratio(w, h) => ((w as f32 / h as f32).ln() - ratio).abs(),
        _ => f32::MAX,
    };
    let fits = AspectPreset::PRESETS.iter().min_by(|a, b| far(a.1).total_cmp(&far(b.1)))?.0;
    let name = |upright: bool| if upright { "portrait" } else { "landscape" };
    Some(format!("{what} is {}, project is {}: set_format aspect {fits} fits, or set_clip fill:true cuts it to fill the picture", name(media), name(project)))
}

/// The same for what the main track shows most of the time. Clips that fill the picture anyway
/// were brought into the format on purpose.
fn main_misfit(p: &Project) -> Option<String> {
    let size = (p.settings.width, p.settings.height);
    let (mut fits, mut not, mut longest) = (Time::ZERO, Time::ZERO, None);
    for c in p.timeline.tracks.iter().filter(|t| t.main).flat_map(|t| &t.clips).filter(|c| !c.disabled) {
        let ClipContent::Media { media, .. } = c.content else { continue };
        let Some(m) = p.media(media) else { continue };
        // turned by hand
        let turned = (c.transform.rotation_deg.round() as i64).rem_euclid(180) == 90;
        let Some(w) = misfit(p, m.kind, if turned { (m.height, m.width) } else { (m.width, m.height) }) else {
            fits = fits + c.duration;
            continue;
        };
        if fill_scale(p, c, size).is_some_and(|s| c.transform.scale >= s - 0.01) {
            continue;
        }
        not = not + c.duration;
        if longest.as_ref().is_none_or(|l: &(Time, String)| c.duration > l.0) {
            longest = Some((c.duration, w));
        }
    }
    longest.filter(|_| not > fits).map(|l| l.1)
}

fn warn(v: &mut Value, warning: Option<String>) {
    if let Some(w) = warning {
        v["warning"] = json!(w);
    }
}

/// `list` in an order that depends on nothing but `seed` (Fisher-Yates over SplitMix64)
pub(crate) fn shuffled(list: &[ClipId], seed: u64) -> Vec<ClipId> {
    let mut out = list.to_vec();
    let mut x = seed;
    for i in (1..out.len()).rev() {
        x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = x;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        out.swap(i, ((z ^ (z >> 31)) % (i as u64 + 1)) as usize);
    }
    out
}

/// Volume at which a clip is silent
const MUTED_DB: f32 = -60.0;

/// Size of a video or picture in the frame at scale 1 (fitted)
fn fitted(p: &Project, c: &Clip, (w, h): (u32, u32)) -> Option<(f32, f32)> {
    let ClipContent::Media { media, .. } = c.content else { return None };
    let m = p.media(media).filter(|m| m.kind != MediaKind::Audio && m.width > 0 && m.height > 0)?;
    let k = (w as f32 / m.width as f32).min(h as f32 / m.height as f32);
    Some((m.width as f32 * k, m.height as f32 * k))
}

/// Scale at which it covers the whole frame
fn fill_scale(p: &Project, c: &Clip, (w, h): (u32, u32)) -> Option<f32> {
    fitted(p, c, (w, h)).map(|(x, y)| (w as f32 / x).max(h as f32 / y))
}

/// Fixed place instead of a moving one
fn place_at(c: &Clip, transform: Transform) -> Vec<EditOp> {
    let mut keys = c.keyframes.clone();
    for k in [Prop::X, Prop::Y, Prop::Scale] {
        keys.0.remove(&k);
    }
    let mut ops = Vec::new();
    if keys != c.keyframes {
        ops.push(EditOp::SetKeyframes { clip: c.id, keyframes: keys });
    }
    ops.push(EditOp::SetTransform { clip: c.id, transform });
    ops
}

/// x and y that put what the crop leaves of `c` into a corner
fn corner_at(p: &Project, c: &Clip, crop: Crop, scale: f32, corner: &str) -> Option<(f32, f32)> {
    let (right, down) = match corner {
        "top_left" => (-1.0, -1.0),
        "top_right" => (1.0, -1.0),
        "bottom_left" => (-1.0, 1.0),
        "bottom_right" => (1.0, 1.0),
        _ => return None,
    };
    let (w, h) = (p.settings.width as f32, p.settings.height as f32);
    let (cw, ch) = fitted(p, c, (p.settings.width, p.settings.height)).map(|s| (s.0 * scale, s.1 * scale))?;
    let margin = w.min(h) * 0.04;
    // the crop leaves the picture in place: its middle lies beside the middle of the clip
    let (mx, my) = ((crop.left - crop.right) / 2.0 * cw, (crop.top - crop.bottom) / 2.0 * ch);
    let (vw, vh) = (cw * (1.0 - crop.left - crop.right), ch * (1.0 - crop.top - crop.bottom));
    Some(((right * (w / 2.0 - margin - vw / 2.0) - mx).round(), (down * (h / 2.0 - margin - vh / 2.0) - my).round()))
}

/// Put clips, in this order, directly before or after `n` on its track
fn put_beside(d: &mut Document, src: &OpSource, list: &[ClipId], n: ClipId, before: bool) -> cl_core::Result<()> {
    let far = d.project().duration() + Time::from_secs_f64(3600.0);
    let track = d.project().find_clip(n).ok_or(CoreError::ClipNotFound(n))?.0.id;
    // out of the way first: the places are only right once the gaps are closed
    for (i, c) in list.iter().enumerate() {
        d.apply(EditOp::MoveClip { clip: *c, track: Some(track), start: far + Time::from_secs_f64(36_000.0 * i as f64) }, src.clone())?;
    }
    let len = |d: &Document, c: ClipId| d.project().find_clip(c).map(|x| x.1.duration).ok_or(CoreError::ClipNotFound(c));
    let edge = |d: &Document, c: ClipId| d.project().find_clip(c).map(|x| (x.0.main && d.project().settings.main_track_magnet, x.1.start, x.1.end())).ok_or(CoreError::ClipNotFound(c));
    let (magnet, s, e) = edge(d, n)?;
    let mut at = match (before, magnet) {
        (true, true) => s,
        (true, false) => {
            let total = list.iter().try_fold(Time::ZERO, |a, c| Ok::<_, CoreError>(a + len(d, *c)?))?;
            (s - total).max(Time::ZERO)
        }
        _ => e,
    };
    for c in list {
        d.apply(EditOp::MoveClip { clip: *c, track: Some(track), start: at }, src.clone())?;
        at = edge(d, *c)?.2;
    }
    Ok(())
}

fn tracks_of(p: &Project, list: &[ClipId]) -> Vec<(ClipId, TrackId)> {
    list.iter().filter_map(|c| Some((*c, p.find_clip(*c)?.0.id))).collect()
}

/// New places of the clips on other tracks that are grouped with clips whose place in the row
/// changed from `was` to `now` (`list` went to track `target`): each goes as far as its partner.
/// Fails if one can't, instead of leaving sound and picture apart.
fn with_groups(was: &Project, now: &Project, list: &[ClipId], target: TrackId) -> Result<Vec<(ClipId, Time)>, ToolErr> {
    let listed: std::collections::HashSet<ClipId> = list.iter().copied().collect();
    let row = |t: &Track| t.id == target || t.clips.iter().any(|c| listed.contains(&c.id));
    let starts: std::collections::HashMap<ClipId, Time> = now.timeline.tracks.iter().flat_map(|t| &t.clips).map(|c| (c.id, c.start)).collect();
    // group → how far its clips in the row went; `None`: not all the same way
    let mut far: std::collections::HashMap<u64, (ClipId, Option<Time>)> = Default::default();
    for c in was.timeline.tracks.iter().filter(|t| row(t)).flat_map(|t| &t.clips) {
        let (Some(g), Some(at)) = (c.group, starts.get(&c.id)) else { continue };
        let by = *at - c.start;
        let e = far.entry(g).or_insert((c.id, Some(by)));
        if e.1 != Some(by) {
            e.1 = None;
        }
    }
    let mut out = Vec::new();
    for t in was.timeline.tracks.iter().filter(|t| !row(t)) {
        let mut moved = Vec::new();
        for c in &t.clips {
            let Some((with, by)) = c.group.and_then(|g| far.get(&g)) else { continue };
            let no = |why: &str| err(format!("Clip {} is grouped with {with} and has to move along, but {why}. Nothing was moved.", c.id));
            let Some(by) = by else { return no("it belongs to several clips that go different ways: split it with split_clip at the same times as those clips, then shuffle again") };
            if *by == Time::ZERO {
                continue;
            }
            if t.locked {
                return no("its track is locked");
            }
            if t.main && was.settings.main_track_magnet {
                return no("it lies on the main track, which has no free places: shuffle the clips there instead");
            }
            if c.start + *by < Time::ZERO {
                return no("it would start before 0");
            }
            moved.push((c, c.start + *by));
        }
        // the track as it will be, by time
        let mut all: Vec<(Time, Time, Option<&Clip>)> = moved.iter().map(|(c, at)| (*at, *at + c.duration, Some(*c))).collect();
        all.extend(t.clips.iter().filter(|c| !moved.iter().any(|m| m.0.id == c.id)).map(|c| (c.start, c.end(), None)));
        all.sort_by_key(|x| x.0);
        for w in all.windows(2).filter(|w| w[1].0 < w[0].1) {
            if let Some(c) = w[0].2.or(w[1].2) {
                return err(format!("Clip {} is grouped with a clip that moves and has to move along, but another clip is in its way at {} s on its track. Nothing was moved.", c.id, ms(w[1].0)));
            }
        }
        out.extend(moved.iter().map(|(c, at)| (c.id, *at)));
    }
    Ok(out)
}

/// Refusal of what the user has not switched on; `on`: the switch as the caller read it
fn permit(on: bool, what: &str) -> Result<(), ToolErr> {
    if on {
        return Ok(());
    }
    err(format!(
        "The user has not allowed {what} to be passed on. Ask them to switch on \"Pictures and transcript for agents\" in Elapse under Settings → MCP interface. Pauses, scenes, beats, loudness and cutting work without it."
    ))
}

/// `clip_id` or `clip_ids`
fn clip_list(a: &Value) -> Result<Vec<ClipId>, ToolErr> {
    let Some(l) = a.get("clip_ids").and_then(Value::as_array).filter(|l| !l.is_empty()) else { return Ok(vec![id(a, "clip_id")?]) };
    let mut out: Vec<ClipId> = Vec::new();
    for v in l {
        let c = v.as_str().and_then(|s| s.parse().ok()).ok_or_else(|| ToolErr(format!("'clip_ids': {v} is not a valid ID")))?;
        if !out.contains(&c) {
            out.push(c);
        }
    }
    Ok(out)
}

impl McpServer {
    pub(crate) fn project(&self) -> Project {
        self.lock().project().clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Document> {
        let t = Instant::now();
        let d = self.doc.lock().unwrap_or_else(|e| e.into_inner());
        crate::slow("waited for the project", t, GLANCE);
        d
    }

    /// The project if it is free within `wait`, for answers that must not hang on whoever holds it
    pub(crate) fn lock_within(&self, wait: Duration) -> Option<std::sync::MutexGuard<'_, Document>> {
        let until = Instant::now() + wait;
        loop {
            match self.doc.try_lock() {
                Ok(d) => return Some(d),
                Err(std::sync::TryLockError::Poisoned(e)) => return Some(e.into_inner()),
                Err(_) if Instant::now() >= until => return None,
                Err(_) => std::thread::sleep(Duration::from_millis(2)),
            }
        }
    }

    fn fonts(&self) -> picture::Fonts {
        self.fonts.as_ref().map(|f| f.lock().unwrap_or_else(|e| e.into_inner()).files()).unwrap_or_default()
    }

    /// One history step, only if the project is still at the revision the client expects.
    /// `label` names it, otherwise the last op.
    fn change<T>(&self, expected: Option<u64>, label: Option<&str>, f: impl FnOnce(&mut Document, &OpSource) -> cl_core::Result<T>) -> Result<T, ToolErr> {
        let d = self.lock();
        if let Some(r) = expected.filter(|r| *r != d.revision()) {
            return err(format!("The project changed since revision {r} (now {}). Nothing was done; read list_timeline again.", d.revision()));
        }
        self.write(d, label, f)
    }

    /// The same for places worked out on `seen`: other changes do not matter as long as every clip
    /// still lies where it was.
    fn change_on<T>(&self, seen: &Project, label: &str, f: impl FnOnce(&mut Document, &OpSource) -> cl_core::Result<T>) -> Result<T, ToolErr> {
        let d = self.lock();
        if layout(d.project()) != layout(seen) {
            return err(format!("The project changed while this was worked out (now revision {}). Nothing was done; read list_timeline again.", d.revision()));
        }
        self.write(d, Some(label), f)
    }

    fn write<T>(&self, mut d: std::sync::MutexGuard<'_, Document>, label: Option<&str>, f: impl FnOnce(&mut Document, &OpSource) -> cl_core::Result<T>) -> Result<T, ToolErr> {
        self.still_on()?;
        // the room was given up, or the user stopped the agent
        if self.closed.load(Ordering::Relaxed) {
            return err("No project open");
        }
        if jobs::cancelled_here() {
            return err("Canceled");
        }
        let src = OpSource::Mcp(self.client_name());
        let before = layout(d.project());
        let r = match label {
            Some(l) => d.transaction_as(l, |d| f(d, &src))?,
            None => d.transaction(|d| f(d, &src))?,
        };
        self.know(before, &d);
        self.wrote(&d);
        Ok(r)
    }

    /// Refuse once the server was stopped: a call still waiting would change the project with rights
    /// the user has taken back since.
    fn still_on(&self) -> Result<(), ToolErr> {
        if self.stop.load(Ordering::Relaxed) {
            return err("The MCP interface was switched off or restarted. Nothing was done.");
        }
        Ok(())
    }

    /// Remember what the answer says about the project, while it is still the state after the write
    fn wrote(&self, d: &Document) {
        *self.wrote.lock().unwrap_or_else(|e| e.into_inner()) = Some((d.revision(), d.project().duration()));
    }

    fn session(&self) -> std::sync::MutexGuard<'_, crate::Session> {
        self.session.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// After a change of its own the client knows the new layout, if it knew the one before.
    fn know(&self, before: u64, d: &Document) {
        let mut s = self.session();
        if s.layout == Some(before) {
            s.layout = Some(layout(d.project()));
        }
    }

    /// Times in `a` come from what the client read last: if the user has moved clips since, they
    /// would hit the wrong place.
    fn times_fit(&self, name: &str, a: &Value) -> Result<(), ToolErr> {
        let timed = match name {
            "cut_ranges" | "split_clip" | "trim_clip" | "move_range" | "copy_clip" | "animate_clip" | "add_text" => true,
            "move_clip" | "add_media_clip" => a.get("start").is_some(),
            "fill_room_tone" => a.get("ranges").is_some(),
            _ => false,
        };
        let now = layout(self.lock().project());
        if timed && self.session().layout.is_some_and(|l| l != now) {
            return err("The user has moved, cut or added clips since you last read the timeline, so your times may be wrong. Nothing was done. Read again what your times come from: list_timeline, or get_transcript or find_pauses for the whole project.");
        }
        Ok(())
    }

    /// Tell the client what the user did in the window since its last call. While the project is
    /// taken, the next answer tells it.
    fn news(&self, o: &mut Out) {
        let user: Vec<String> = {
            let Some(d) = self.lock_within(GLANCE) else { return };
            let mut s = self.session();
            let last = s.last.replace(std::time::SystemTime::now());
            let new = |e: &&cl_core::HistoryEntry| last.is_some_and(|l| e.at > l);
            d.undo_entries().iter().rev().take_while(new).filter(|e| e.source == OpSource::Ui).take(8).map(|e| shown(&e.label).to_string()).collect()
        };
        let Some(v) = o.value.as_object_mut().filter(|_| !user.is_empty()) else { return };
        v.insert("user_edited".into(), json!(user));
        let mut s = self.session();
        if !s.offered && !self.activity.background() {
            s.offered = true;
            v.insert("hint".into(), json!("The user is editing in the window at the same time. Go on, but tell them so and offer to work in the background (work_in_background), so that their view does not move."));
        }
    }

    fn apply(&self, a: &Value, op: EditOp) -> Result<OpOutput, ToolErr> {
        self.change(expected(a), None, |d, src| d.apply(op, src.clone()))
    }

    fn allowed(&self, what: &str) -> Result<(), ToolErr> {
        permit(self.share.load(Ordering::Relaxed), what)
    }

    pub(crate) fn call_tool(&self, name: &str, a: &Value) -> ToolResult {
        if let Some(s) = &self.seat {
            if s.stopped {
                if name == "project_info" && flag(a, "go_on", false) {
                    return s.go_on(self).call_tool(name, &json!({}));
                }
                return err("The user stopped you in Elapse. Nothing was done. Stop working and tell them so. Only if they ask you to go on: call project_info with go_on: true.");
            }
            if ELSEWHERE.contains(&name) {
                return self.elsewhere(s, name, a);
            }
            if let Some(n) = &s.note {
                let mut plain = self.clone();
                if let Some(s) = &mut plain.seat {
                    s.note = None;
                }
                return match plain.call_tool(name, a) {
                    Ok(mut o) => {
                        if let Some(v) = o.value.as_object_mut() {
                            v.insert("project_changed".into(), json!(n));
                        }
                        Ok(o)
                    }
                    Err(ToolErr(e)) => err(format!("{e} ({n})")),
                };
            }
        }
        let t = Instant::now();
        let mut r = self.call_in_time(name, a);
        let waits = TOOLS.iter().any(|t| t.name == name && (t.schema)()["properties"].get("wait").is_some());
        crate::slow(name, t, Duration::from_secs_f64(3.0 + if waits { wait_secs(a) } else { 0.0 }));
        if let Ok(o) = &mut r {
            // asked again at the end: the user may have taken the permission back while a job ran
            if let Some(what) = o.private {
                self.allowed(what)?;
            }
            self.news(o);
        }
        r
    }

    /// The answer, or a job number if the work takes longer or the project stays taken: a client
    /// that gives up waiting would not know whether its change was made. (A precaution: what made
    /// clients report timeouts is not known.)
    fn call_in_time(&self, name: &str, a: &Value) -> ToolResult {
        let tool = TOOLS.iter().find(|t| t.name == name).ok_or_else(|| ToolErr(format!("Unknown tool: {name}")))?;
        // these need no project and wait on their own
        if matches!(name, "job_status" | "cancel_job" | "work_in_background") {
            return self.call_quietly(name, a);
        }
        // a tool with a `wait` answers after it by itself, with the number of its own job
        let own = (tool.schema)()["properties"].get("wait").is_some();
        let wait = if own { Duration::from_secs_f64(wait_secs(a)) + self.patience / 5 } else { self.patience };
        let start = |notes: Arc<requests::Notes>| {
            let (mut me, a) = (self.clone(), a.clone());
            me.wrote = Default::default();
            let job = Job::start(tool.name, move |job| {
                let doc = me.lock().id();
                notes.doc.store(doc, Ordering::Relaxed);
                job.doc.store(doc, Ordering::Relaxed);
                // canceled while the project was taken: do not begin any more
                if job.cancelled() {
                    return Err("Canceled".into());
                }
                let o = me.call_quietly(tool.name, &a).map_err(|e| e.0)?;
                if o.value["status"] == "running" {
                    *job.then.lock().unwrap() = o.value["job_id"].as_u64().and_then(|n| me.jobs.get(n).ok());
                }
                if a.get("request_id").is_some() {
                    notes.bytes.store(o.value.to_string().len(), Ordering::Relaxed);
                }
                Ok(o)
            })?;
            // an export changes no project
            if tool.write && tool.kind != Kind::Export {
                self.jobs.watch(&job);
            }
            Ok(job)
        };
        let Some(id) = requests::id(a)?.filter(|_| tool.write) else {
            let job = start(Default::default())?;
            return self.placed(&job, self.jobs.answer(&job, wait, false), false);
        };
        let doc = self.lock_within(GLANCE).map(|d| d.id());
        let (job, again) = self.requests.claim(id, name, a, doc, start)?;
        let mut o = self.placed(&job, self.jobs.answer(&job, wait, again), false)?;
        if again && o.value["status"] != "running" {
            if let Some(v) = o.value.as_object_mut() {
                v.insert("already_done".into(), json!(true));
                // not `note`: the first result may have one of its own
                v.insert("may_be_undone".into(), json!("Done by the first call with this request_id, not again now. It may have been undone since: read list_timeline before you build on it."));
            }
        }
        Ok(o)
    }

    /// `r`, the answer of `job`, marked if another project was opened since the job began: its times
    /// and clips are not those of the open one. `kept`: it can be asked for again, so while the
    /// project is taken and nobody can tell, better later than unmarked.
    fn placed(&self, job: &Job, r: ToolResult, kept: bool) -> ToolResult {
        const OTHER: &str = "This job ran in the project that was open when it began; another one was opened since. Its times, clips and changes do not belong to the project open now: read list_timeline. Files it wrote are there.";
        let ran_on = job.doc.load(Ordering::Relaxed);
        if ran_on == 0 {
            return r;
        }
        let running = r.as_ref().is_ok_and(|o| o.value["status"] == "running");
        match (self.lock_within(GLANCE).map(|d| d.id()), r) {
            (Some(now), r) if now == ran_on => r,
            (None, r) if running || !kept => r,
            (None, _) => err("The job has ended, but the project is busy, so it is not certain that the job ran in it. The result is kept; ask again with the same job_id."),
            (Some(_), Ok(mut o)) => {
                if let Some(v) = o.value.as_object_mut() {
                    v.insert("other_project".into(), json!(OTHER));
                }
                Ok(o)
            }
            (Some(_), Err(ToolErr(e))) => err(format!("{e} ({OTHER})")),
        }
    }

    /// Tools about which project the client works in
    fn elsewhere(&self, seat: &hub::Seat, name: &str, a: &Value) -> ToolResult {
        if name == "list_projects" {
            return Ok(seat.list().map_err(ToolErr)?.into());
        }
        let srv = match (text(a, "project"), text(a, "new")) {
            (Some(p), None) => seat.open(self, p),
            (None, Some(_)) if self.read_only => Err("MCP access is set to read only".into()),
            (None, Some(n)) if !n.trim().is_empty() => seat.create(self, n.trim()),
            _ => Err("Pass either 'project' or 'new'".into()),
        };
        srv.map_err(ToolErr)?.call_tool("project_info", &json!({}))
    }

    fn call_quietly(&self, name: &str, a: &Value) -> ToolResult {
        let tool = TOOLS
            .iter()
            .find(|t| t.name == name)
            .ok_or_else(|| ToolErr(format!("Unknown tool: {name}")))?;
        if tool.write && self.read_only {
            return err("MCP access is set to read only");
        }
        if tool.write && self.closed.load(Ordering::Relaxed) {
            return err("No project open");
        }
        if tool.write {
            self.still_on()?;
        }
        // asking for a job is not an action of its own: the display follows the job itself
        if matches!(name, "job_status" | "cancel_job" | "work_in_background") {
            return self.run(name, a);
        }
        self.times_fit(name, a)?;
        let (range, before) = {
            let d = self.lock();
            (place(d.project(), a), d.project().duration())
        };
        let seq = self.activity.begin(self.client_name(), tool.kind, range);
        let mut moved = clip_list(a).unwrap_or_default();
        if !moved.is_empty() {
            self.activity.update(seq, |e| e.clips = moved.clone());
        }
        // also after a panic: the app would show the agent at work forever
        struct End<'a>(&'a McpServer, u64);
        impl Drop for End<'_> {
            fn drop(&mut self) {
                self.0.activity.end(self.1);
            }
        }
        let end = End(self, seq);
        let mut r = self.run(name, a);
        if let Ok(o) = &mut r {
            if let Some(job) = o.value.get("job_id").and_then(Value::as_u64) {
                std::mem::forget(end);
                let act = self.activity.clone();
                self.jobs.at_end(job, move |o| {
                    if let Some(i) = o.and_then(|o| o.images.first().cloned()) {
                        act.update(seq, |e| e.image = Some(i));
                    }
                    act.end(seq);
                });
                return r;
            }
            if let (Some(f), "add_text" | "set_clip") = (text(a, "font_family"), name) {
                if !self.fonts().contains_key(f) {
                    picture::name_missing(&mut o.value, [f.to_string()]);
                }
            }
            if tool.write {
                let d = self.lock();
                // someone else may have changed more since the write
                let (revision, after) = self.wrote.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_else(|| (d.revision(), d.project().duration()));
                if let Some(v) = o.value.as_object_mut() {
                    v.insert("revision".into(), json!(revision));
                    v.insert("project_duration".into(), json!(after.as_secs_f64()));
                }
                // the display follows the clip to its new place; a new clip is only known now
                if let Some(l) = o.value.get("moved").and_then(Value::as_array) {
                    moved = l.iter().filter_map(|c| c["clip_id"].as_str()?.parse().ok()).collect();
                    self.activity.update(seq, |e| e.clips = moved.clone());
                }
                if let Some(c) = o.value.get("clip_id").and_then(Value::as_str).and_then(|c| c.parse().ok()) {
                    moved = vec![c];
                    self.activity.update(seq, |e| e.clips = moved.clone());
                }
                let to = moved.first().and_then(|c| d.project().find_clip(*c)).map(|(_, c)| (c.start, c.end()));
                drop(d);
                if to.is_some() {
                    self.activity.update(seq, |e| e.range = to);
                }
                if tool.kind == Kind::Cut && after < before {
                    self.activity.update(seq, |e| e.removed = Some(before - after));
                }
            }
            if let Some(i) = o.images.first().cloned() {
                self.activity.update(seq, |e| e.image = Some(i));
            }
        }
        r
    }

    fn run(&self, name: &str, a: &Value) -> ToolResult {
        let ok = || -> ToolResult { Ok(json!({ "ok": true }).into()) };
        match name {
            "guide" => {
                let t = text(a, "topic").unwrap_or("start");
                let Some(t) = guide::topic(t) else { return err(format!("Unknown topic '{t}'")) };
                Ok(json!({ "guide": t }).into())
            }
            "project_info" => {
                let doc = self.lock();
                let p = doc.project();
                let mut v = json!({
                    "name": p.name,
                    "revision": doc.revision(),
                    "width": p.settings.width, "height": p.settings.height,
                    "fps": p.settings.fps.as_f64(),
                    "aspect": aspect_text(p.settings.aspect),
                    "duration": p.duration().as_secs_f64(),
                    "tracks": p.timeline.tracks.len(),
                    "clips": p.timeline.tracks.iter().map(|t| t.clips.len()).sum::<usize>(),
                    "media": p.media.len(),
                    "main_track_magnet": p.settings.main_track_magnet,
                    // open compound clips, outermost first: the timeline tools work inside the last
                    "open": p.open.iter().filter_map(|o| p.sequences.iter().find(|s| s.id == o.0).map(|s| s.name.clone())).collect::<Vec<_>>(),
                    "allowed": {
                        "edit": !self.read_only && !self.closed.load(Ordering::Relaxed),
                        "pictures_and_transcript": self.share.load(Ordering::Relaxed),
                        "open_projects": self.seat.as_ref().is_some_and(|s| s.may_open()),
                    },
                });
                // without a window the user sees none of it
                if let Some(s) = &self.seat {
                    v["in_window"] = json!(s.in_window);
                }
                warn(&mut v, main_misfit(p));
                Ok(v.into())
            }
            "work_in_background" => {
                let on = flag(a, "on", true);
                self.activity.set_background(on);
                Ok(json!({ "background": on }).into())
            }
            "list_timeline" => {
                let d = self.lock();
                let mut v = timeline_json(d.project(), opt_secs(a, "from"), opt_secs(a, "to"));
                self.session().layout = Some(layout(d.project()));
                v["revision"] = json!(d.revision());
                Ok(v.into())
            }
            "get_clip" => {
                let c: ClipId = id(a, "clip_id")?;
                let d = self.lock();
                let (t, c) = d.project().find_clip(c).ok_or_else(|| ToolErr(format!("Clip {c} not found")))?;
                let mut v = json!({ "track_id": t.id.to_string(), "clip": c });
                if let ClipContent::Media { media, .. } = c.content {
                    if let Some(s) = d.project().compound_of(media) {
                        v["compound"] = json!(true);
                        v["compound_name"] = json!(s.name);
                        v["compound_clips"] = json!(clips_in(s));
                    }
                }
                Ok(v.into())
            }
            "list_media" => {
                let doc = self.lock();
                let p = doc.project();
                let used = p.used_media();
                Ok(json!({ "media": p.media.iter().map(|m| {
                    let mut v = json!({
                        "id": m.id.to_string(), "path": m.path, "kind": format!("{:?}", m.kind),
                        "duration": m.duration.as_secs_f64(), "width": m.width, "height": m.height,
                        "fps": m.fps.map(|f| f.as_f64()), "has_audio": m.has_audio, "video_codec": m.video_codec, "audio_codec": m.audio_codec,
                        "used": used.contains(&m.id),
                    });
                    if let Some(s) = p.compound_of(m.id) {
                        v["compound"] = json!(true);
                        v["compound_name"] = json!(s.name);
                    }
                    v
                }).collect::<Vec<_>>() }).into())
            }
            "list_fonts" => {
                let Some(f) = &self.fonts else {
                    return Ok(json!({ "fonts": [] }).into());
                };
                let lib = f.lock().unwrap();
                Ok(json!({ "fonts": lib
                    .families()
                    .iter()
                    .map(|(fam, faces)| json!({
                        "family": fam,
                        "styles": faces.iter().map(|f| &f.info.style).collect::<Vec<_>>(),
                        "variable": faces.iter().any(|f| f.info.is_variable()),
                    }))
                    .collect::<Vec<_>>() }).into())
            }
            "list_catalog" => {
                use cl_fx::catalog::Kind as K;
                let kind = match text(a, "kind") {
                    Some("transition") => K::Transition,
                    Some("effect") => K::Effect,
                    Some("filter") => K::Filter,
                    _ => return err("'kind' must be 'transition', 'effect' or 'filter'"),
                };
                Ok(json!({ "entries": cl_fx::catalog::list(kind).iter().map(|e| json!({ "id": e.id, "name": e.name, "category": e.category() })).collect::<Vec<_>>() }).into())
            }
            "history" => {
                let doc = self.lock();
                Ok(json!({ "steps": doc
                    .history()
                    .map(|(l, s)| json!({ "label": shown(l), "source": s }))
                    .collect::<Vec<_>>() }).into())
            }
            "import_media" => {
                let path = PathBuf::from(text(a, "path").ok_or_else(|| ToolErr("'path' is missing".into()))?);
                if !path.is_file() {
                    return err(format!("File not found: {}", path.display()));
                }
                // the same file again: the one that is there, not a second entry
                // an empty project whose format nobody chose has none to fit into yet
                let warning = |p: &Project, m: &MediaRef| {
                    let chosen = p.settings.aspect != AspectPreset::Original || p.timeline.tracks.iter().any(|t| t.main && !t.clips.is_empty());
                    misfit(p, m.kind, (m.width, m.height)).filter(|_| chosen)
                };
                {
                    let d = self.lock();
                    if let Some(m) = d.project().media.iter().find(|m| m.path == path) {
                        let mut v = json!({ "media_id": m.id.to_string(), "kind": format!("{:?}", m.kind), "duration": m.duration.as_secs_f64(), "already_imported": true });
                        warn(&mut v, warning(d.project(), m));
                        return Ok(v.into());
                    }
                }
                let m = cl_media::probe(&path)?;
                let mut out = json!({ "media_id": m.id.to_string(), "kind": format!("{:?}", m.kind), "duration": m.duration.as_secs_f64(), "width": m.width, "height": m.height, "has_audio": m.has_audio });
                warn(&mut out, warning(self.lock().project(), &m));
                self.apply(a, EditOp::ImportMedia { media: m })?;
                Ok(out.into())
            }
            "remove_media" => self.remove_media(a),
            "add_media_clip" => {
                let mid: MediaId = id(a, "media_id")?;
                let (m, end) = {
                    let d = self.lock();
                    (d.project().media(mid).cloned().ok_or_else(|| ToolErr(format!("Media {mid} not found")))?, d.project().duration())
                };
                let source_in = opt_secs(a, "source_in").unwrap_or(Time::ZERO).max(Time::ZERO);
                let still = m.kind == MediaKind::Image;
                if !still && m.duration > Time::ZERO && source_in >= m.duration {
                    return err(format!("'source_in' is behind the end of the file ({} s)", m.duration.as_secs_f64()));
                }
                let dur = opt_secs(a, "duration").unwrap_or(if still { Time::from_secs_f64(5.0) } else { m.duration - source_in });
                // the core lets audio run on in silence
                let dur = if m.kind == MediaKind::Audio && m.duration > Time::ZERO { dur.min(m.duration - source_in) } else { dur };
                let mut clip = Clip::new(ClipContent::Media { media: mid, kind: m.kind }, opt_secs(a, "start").unwrap_or(end), dur);
                if !still {
                    clip.source_in = source_in;
                }
                let mut out = self.added(a, EditOp::AddClip { track: opt_id(a, "track_id")?, clip })?;
                let d = self.lock();
                let p = d.project();
                if p.timeline.tracks.iter().any(|t| t.main && out.value["track_id"] == json!(t.id.to_string())) {
                    warn(&mut out.value, misfit(p, m.kind, (m.width, m.height)));
                }
                Ok(out)
            }
            "add_text" => {
                let mut style = TextStyle {
                    text: text(a, "text").unwrap_or_default().to_string(),
                    ..Default::default()
                };
                text_style(&mut style, a)?;
                style.uppercase = flag(a, "uppercase", false);
                let mut clip = Clip::new(ClipContent::Text(style), secs(a, "start")?, secs(a, "duration")?);
                let h = self.lock().project().settings.height as f32;
                clip.transform.y = match text(a, "position") {
                    None | Some("center") => 0.0,
                    // clear of the buttons and texts that players and apps put at the edge
                    Some("top") => (h * -0.34).round(),
                    Some("bottom") => (h * 0.32).round(),
                    Some(o) => return err(format!("'position' must be top, center or bottom, not '{o}'")),
                };
                (clip.transform.x, clip.transform.y) = (num(a, "x").map_or(0.0, |v| v as f32), num(a, "y").map_or(clip.transform.y, |v| v as f32));
                let half = Time(clip.duration.0 / 2);
                let anim = |k: &str| -> Result<Option<AnimRef>, ToolErr> {
                    let Some(n) = text(a, k).filter(|n| *n != "none") else { return Ok(None) };
                    let n = n.replace('_', "-");
                    if !ANIMATIONS.iter().any(|x| x.0 == n) {
                        return err(format!("Unknown animation '{n}'. There are: {}", ANIMATIONS.iter().map(|x| x.0).collect::<Vec<_>>().join(", ")));
                    }
                    Ok(Some(AnimRef { id: n, duration: Time(500_000).min(half) }))
                };
                (clip.anim.intro, clip.anim.outro) = (anim("animate_in")?, anim("animate_out")?);
                self.added(a, EditOp::AddClip { track: None, clip })
            }
            "split_clip" => self.split_clip(a),
            "trim_clip" => {
                let edge = match text(a, "edge") {
                    Some("start") => Edge::Start,
                    Some("end") => Edge::End,
                    _ => return err("'edge' must be 'start' or 'end'"),
                };
                let clip = id(a, "clip_id")?;
                self.apply(a, EditOp::TrimClip { clip, edge, to: secs(a, "to")? })?;
                Ok(self.where_is(clip).into())
            }
            "delete_clip" => {
                let list = clip_list(a)?;
                let p = self.project();
                for c in &list {
                    match p.find_clip(*c) {
                        None => return err(format!("Clip {c} not found. Nothing was deleted.")),
                        Some((t, _)) if t.locked => return err(format!("Clip {c} lies on a locked track. Nothing was deleted.")),
                        _ => {}
                    }
                }
                let mut ops: Vec<EditOp> = list.iter().map(|c| EditOp::RemoveClip { clip: *c }).collect();
                self.apply(a, if ops.len() == 1 { ops.remove(0) } else { EditOp::Batch { label: String::new(), ops } })?;
                Ok(json!({ "ok": true, "deleted": list.len() }).into())
            }
            "move_clip" => self.move_clip(a),
            "move_range" => self.move_range(a),
            "copy_clip" => {
                let from: ClipId = id(a, "clip_id")?;
                let (track, mut clip) = self.lock().project().find_clip(from).map(|(t, c)| (t.id, c.clone())).ok_or_else(|| ToolErr(format!("Clip {from} not found")))?;
                (clip.id, clip.start) = (ClipId::new(), secs(a, "start")?);
                if a.get("from").is_some() || a.get("to").is_some() {
                    return self.copy_part(a, from, clip, track);
                }
                if flag(a, "new_track", false) {
                    let (c, kind, id) = (clip.clone(), clip.kind(), clip.id);
                    self.change(expected(a), Some("Paste clips"), |d, src| {
                        let index = d.project().timeline.tracks.len();
                        d.apply(EditOp::InsertTrack { index, kind }, src.clone())?;
                        let t = d.project().timeline.tracks.last().ok_or(CoreError::InvalidValue)?.id;
                        d.apply(EditOp::AddClip { track: Some(t), clip: c }, src.clone())
                    })?;
                    let mut v = self.where_is(id);
                    v["clip_id"] = json!(id.to_string());
                    return Ok(v.into());
                }
                self.added(a, EditOp::AddClip { track: Some(opt_id(a, "track_id")?.unwrap_or(track)), clip })
            }
            "animate_clip" => self.animate_clip(a),
            "set_clip" => self.set_clip(a),
            "set_transition" => {
                let clip: ClipId = id(a, "clip_id")?;
                let transition = match a.get("transition") {
                    Some(Value::Null) => None,
                    Some(Value::String(t)) => {
                        if cl_fx::catalog::get(cl_fx::catalog::Kind::Transition, t).is_none() {
                            return err(format!("Unknown transition '{t}', see list_catalog"));
                        }
                        Some(TransitionRef { id: t.clone(), duration: opt_secs(a, "duration").unwrap_or(Time::from_secs_f64(0.5)) })
                    }
                    _ => return err("'transition' is missing (an ID or null)"),
                };
                if transition.is_some() {
                    let d = self.lock();
                    let (t, c) = d.project().find_clip(clip).ok_or_else(|| ToolErr(format!("Clip {clip} not found")))?;
                    if !t.clips.iter().any(|n| (n.start - c.end()).0.abs() <= 1) {
                        return err("No clip follows directly after this one on its track");
                    }
                }
                self.apply(a, EditOp::SetTransition { clip, transition })?;
                ok()
            }
            "set_format" => {
                let mut s = self.lock().project().settings.clone();
                if let Some(asp) = text(a, "aspect") {
                    let preset = AspectPreset::PRESETS
                        .iter()
                        .find(|(n, _)| *n == asp)
                        .map(|(_, p)| *p)
                        .ok_or_else(|| ToolErr(format!("Unknown aspect ratio '{asp}'")))?;
                    s.apply_aspect(preset);
                }
                if let (Some(w), Some(h)) = (a.get("width").and_then(Value::as_u64), a.get("height").and_then(Value::as_u64)) {
                    if !(16..=16384).contains(&w) || !(16..=16384).contains(&h) {
                        return err("Resolution must be between 16 and 16384");
                    }
                    s.width = w as u32 & !1;
                    s.height = h as u32 & !1;
                    s.aspect = AspectPreset::Custom;
                }
                if let Some(f) = text(a, "fps") {
                    s.fps = Rational::parse(f)
                        .filter(|r| r.as_f64() > 0.0 && r.as_f64() <= 240.0)
                        .ok_or_else(|| ToolErr(format!("Invalid frame rate '{f}'")))?;
                }
                let mut out = json!({ "width": s.width, "height": s.height, "fps": s.fps.as_f64() });
                if !flag(a, "fill", false) {
                    self.apply(a, EditOp::SetSettings { settings: s })?;
                    warn(&mut out, main_misfit(self.lock().project()));
                    return Ok(out.into());
                }
                let mut ops = Vec::new();
                {
                    let d = self.lock();
                    let p = d.project();
                    for c in p.timeline.tracks.iter().filter(|t| !t.locked).flat_map(|t| &t.clips) {
                        // small overlays keep their place
                        let small = c.transform.scale < 0.95 || c.keyframes.0.get(&Prop::Scale).is_some_and(|l| l.iter().any(|k| k.v < 0.95));
                        if let Some(scale) = fill_scale(p, c, (s.width, s.height)).filter(|_| !small) {
                            ops.extend(place_at(c, Transform { x: 0.0, y: 0.0, scale, ..c.transform }));
                        }
                    }
                }
                out["filled_clips"] = json!(ops.iter().filter(|o| matches!(o, EditOp::SetTransform { .. })).count());
                self.change(expected(a), Some("Project settings"), |d, src| {
                    d.apply(EditOp::SetSettings { settings: s }, src.clone())?;
                    ops.into_iter().try_for_each(|o| d.apply(o, src.clone()).map(|_| ()))
                })?;
                warn(&mut out, main_misfit(self.lock().project()));
                Ok(out.into())
            }
            "apply_ops" => {
                let raw = a.get("ops").and_then(Value::as_array).ok_or_else(|| ToolErr("'ops' is missing".into()))?;
                let mut ops = Vec::with_capacity(raw.len());
                for (i, r) in raw.iter().enumerate() {
                    let op: EditOp = serde_json::from_value(r.clone()).map_err(|e| ToolErr(format!("Op {i}: {e}. Nothing was applied.")))?;
                    // any file as "font" would leave the machine with the next archive; no tool needs it
                    if contains_font(&op) {
                        return err(format!("Op {i}: add_project_font is not allowed. Nothing was applied."));
                    }
                    ops.push(op);
                }
                let mut at = 0;
                let label = if ops.len() == 1 { ops[0].label() } else { "Multiple changes".into() };
                let r = self.change(expected(a), Some(&label), |d, src| {
                    let mut out = Vec::with_capacity(ops.len());
                    // speeds in a row are one batch: the core sets those together
                    for run in ops.chunk_by(|a, b| matches!((a, b), (EditOp::SetSpeed { .. }, EditOp::SetSpeed { .. }))) {
                        at = out.len();
                        if let [op] = run {
                            out.push(d.apply(op.clone(), src.clone())?);
                            continue;
                        }
                        let on = |d: &Document| -> Vec<Option<(TrackId, bool)>> {
                            let clip = |op: &EditOp| if let EditOp::SetSpeed { clip, .. } = op { d.project().find_clip(*clip).map(|(t, _)| (t.id, t.locked)) } else { None };
                            run.iter().map(clip).collect()
                        };
                        let before = on(d);
                        at += before.iter().position(|t| t.is_none_or(|t| t.1)).unwrap_or(0);
                        d.apply(EditOp::Batch { label: String::new(), ops: run.to_vec() }, src.clone())?;
                        out.extend(on(d).iter().zip(&before).map(|(now, was)| match now {
                            Some((t, _)) if now != was => OpOutput::Track(*t),
                            _ => OpOutput::None,
                        }));
                    }
                    Ok(out)
                });
                match r {
                    Ok(o) => Ok(json!({ "results": o }).into()),
                    Err(ToolErr(e)) if e.starts_with("The project changed") => err(e),
                    Err(ToolErr(e)) => err(format!("Op {at}: {e}. Nothing was applied.")),
                }
            }
            "undo" => {
                let mut d = self.lock();
                if let Some(r) = expected(a).filter(|r| *r != d.revision()) {
                    return err(format!("The project changed since revision {r} (now {})", d.revision()));
                }
                let before = layout(d.project());
                let label = if flag(a, "include_user", false) {
                    d.undo()?
                } else {
                    let own = |s: &OpSource| matches!(s, OpSource::Mcp(_));
                    if !d.undo_entries().iter().any(|e| own(&e.source)) && !d.undo_entries().is_empty() {
                        return err("The last steps were made by the user in the window, not by you. Ask first, then pass include_user:true.");
                    }
                    d.undo_own(own)?
                };
                self.know(before, &d);
                self.wrote(&d);
                Ok(json!({ "undone": shown(&label) }).into())
            }
            "redo" => {
                let mut d = self.lock();
                let before = layout(d.project());
                let own = |s: &OpSource| matches!(s, OpSource::Mcp(_));
                let label = if flag(a, "include_user", false) {
                    d.redo()?
                } else {
                    let users = d.redo_entries().last().is_some_and(|e| !own(&e.source));
                    match d.redo_own(own) {
                        Err(CoreError::NothingToRedo) if users => return err("The step undone last was the user's, not your own. Ask first, then pass include_user:true."),
                        r => r?,
                    }
                };
                self.know(before, &d);
                self.wrote(&d);
                Ok(json!({ "redone": shown(&label) }).into())
            }
            "list_projects" | "open_project" => err("Only in the running app; this one serves a single project"),
            "job_status" => {
                let id = job_id(a)?;
                let job = self.jobs.get(id)?;
                self.placed(&job, self.jobs.status(id, wait_secs(a)), true)
            }
            "cancel_job" => Ok(json!({ "state": self.jobs.cancel(job_id(a)?)? }).into()),
            "cut_ranges" => self.cut_ranges(a),
            "export" => self.export(a),
            "flatten" => self.flatten(a),
            "render_preview" => self.preview(a),
            "look_at" => self.look_at(a),
            "compare_frames" => self.compare_frames(a),
            _ => self.analyze(name, a),
        }
    }

    fn added(&self, a: &Value, op: EditOp) -> ToolResult {
        match self.apply(a, op)? {
            OpOutput::Clip(c) => {
                let mut v = self.where_is(c);
                v["clip_id"] = json!(c.to_string());
                Ok(v.into())
            }
            o => Ok(json!({ "output": o }).into()),
        }
    }

    /// Where a clip ended up (magnet, source end and neighbours can change the wish)
    fn where_is(&self, c: ClipId) -> Value {
        match self.lock().project().find_clip(c) {
            Some((t, c)) => json!({ "ok": true, "track_id": t.id.to_string(), "start": c.start.as_secs_f64(), "end": c.end().as_secs_f64(), "source_in": c.source_in.as_secs_f64() }),
            None => json!({ "ok": true }),
        }
    }

    fn remove_media(&self, a: &Value) -> ToolResult {
        let ids = a.get("media_ids").and_then(Value::as_array).filter(|l| !l.is_empty());
        let unused = flag(a, "unused", false);
        if ids.is_some() == unused {
            return err("Pass either media_ids or unused:true. Nothing was removed.");
        }
        let p = self.project();
        let mut list: Vec<MediaId> = Vec::new();
        for v in ids.into_iter().flatten() {
            let m = v.as_str().and_then(|s| s.parse().ok()).filter(|m| p.media(*m).is_some()).ok_or_else(|| ToolErr(format!("Media {v} not found. Nothing was removed.")))?;
            if !list.contains(&m) {
                list.push(m);
            }
        }
        if unused {
            // the render of a compound clip belongs to it, also while no clip shows it
            let used = p.used_media();
            list = p.media.iter().map(|m| m.id).filter(|m| !used.contains(m) && p.compound_of(*m).is_none()).collect();
        }
        let mut why = Vec::new();
        for m in &list {
            if let Some(s) = p.compound_of(*m) {
                why.push(format!("{m} is the render of the compound clip \"{}\"", s.name));
                continue;
            }
            let mut clips = Vec::new();
            for (inside, tl) in p.levels() {
                for c in tl.tracks.iter().flat_map(|t| &t.clips).filter(|c| matches!(c.content, ClipContent::Media { media, .. } if media == *m)) {
                    clips.push(format!("{} at {} s{}", c.id, ms(c.start), inside.map(|s| format!(" in the compound clip \"{}\"", s.name)).unwrap_or_default()));
                }
            }
            if !clips.is_empty() {
                let more = clips.len().saturating_sub(5);
                clips.truncate(5);
                why.push(format!("{m} is used by {}{}", clips.join(", "), if more > 0 { format!(" and {more} more") } else { String::new() }));
            }
        }
        if !why.is_empty() {
            return err(format!("Still used: {}. Nothing was removed.", why.join("; ")));
        }
        let removed: Vec<Value> = list.iter().filter_map(|m| p.media(*m)).map(|m| json!({ "media_id": m.id.to_string(), "path": m.path })).collect();
        if !list.is_empty() {
            self.apply(a, EditOp::RemoveMedia { media: list })?;
        }
        Ok(json!({ "removed": removed, "note": "Only out of the project, the files are still on the disk" }).into())
    }

    /// `move_clip` with `shuffle`
    fn shuffle(&self, a: &Value) -> ToolResult {
        let list = clip_list(a)?;
        if list.len() < 2 {
            return err("'shuffle' needs at least two clips in 'clip_ids'. Nothing was moved.");
        }
        let (before, after): (Option<ClipId>, Option<ClipId>) = (opt_id(a, "before_clip")?, opt_id(a, "after_clip")?);
        let other = ["start", "by", "track_id", "new_track"].iter().any(|k| a.get(*k).is_some_and(|v| !v.is_null() && *v != json!(false)));
        if other || before.is_some() && after.is_some() {
            return err("'shuffle' goes alone or with one of 'before_clip' and 'after_clip'. Nothing was moved.");
        }
        let next_to = before.or(after);
        if next_to.is_some_and(|n| list.contains(&n)) {
            return err("A clip can't be moved next to itself. Nothing was moved.");
        }
        let wish = match a.get("seed") {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_u64().ok_or_else(|| ToolErr("'seed' must be a whole number from 0. Nothing was moved.".into()))?),
        };
        let (p, rev) = {
            let d = self.lock();
            (d.project().clone(), d.revision())
        };
        if let Some(r) = expected(a).filter(|r| *r != rev) {
            return err(format!("The project changed since revision {r} (now {rev}). Nothing was moved; read list_timeline again."));
        }
        let mut now = Vec::new();
        for c in &list {
            let (t, c) = p.find_clip(*c).ok_or_else(|| ToolErr(format!("Clip {c} not found. Nothing was moved.")))?;
            now.push((t, c));
        }
        let track = now[0].0;
        if next_to.is_none() && now.iter().any(|x| x.0.id != track.id) {
            return err("The clips lie on different tracks: say with before_clip or after_clip where they go. Nothing was moved.");
        }
        now.sort_by_key(|x| x.1.start);
        let now: Vec<ClipId> = now.iter().map(|x| x.1.id).collect();
        // without a wish one that changes something; small enough to survive clients that count in floats
        let any = || ClipId::new().0.as_u128() as u32 as u64;
        let seed = wish.unwrap_or_else(|| (0..64).map(|_| any()).find(|s| shuffled(&list, *s) != now).unwrap_or(0));
        let order = shuffled(&list, seed);
        // everything from the first to the last of them, with what lies between left in its place
        let slot = |c: &Clip| list.contains(&c.id);
        let (lo, hi) = (track.clips.iter().position(slot).unwrap_or(0), track.clips.iter().rposition(slot).unwrap_or(0));
        let row = &track.clips[lo..=hi];
        let mut rest = order.iter();
        let new: Vec<ClipId> = row.iter().filter_map(|c| if slot(c) { rest.next().copied() } else { Some(c.id) }).collect();
        // off the magnet the distances stay, so everything behind them does, too
        let mut places = Vec::new();
        if next_to.is_none() && !(track.main && p.settings.main_track_magnet) {
            let mut at = row[0].start;
            for (i, id) in new.iter().enumerate() {
                let c = row.iter().find(|c| c.id == *id).ok_or(CoreError::ClipNotFound(*id))?;
                if !slot(c) && c.start != at {
                    return err(format!("Clip {id} lies between them and would have to make way: pass it in clip_ids, too, or shuffle clips of the same length. Nothing was moved."));
                }
                places.push((*id, at));
                at = at + c.duration + row.get(i + 1).map_or(Time::ZERO, |n| n.start - row[i].end());
            }
        }
        let run = |d: &mut Document, src: &OpSource| -> cl_core::Result<()> {
            if let Some(n) = next_to {
                return put_beside(d, src, &order, n, before.is_some());
            }
            if places.is_empty() {
                return put_beside(d, src, &new[1..], new[0], false);
            }
            // all out of the way first: they go into each other's places
            let away = d.project().duration() + Time::from_secs_f64(3600.0);
            for far in [away, Time::ZERO] {
                for (c, at) in &places {
                    d.apply(EditOp::MoveClip { clip: *c, track: None, start: *at + far }, src.clone())?;
                }
            }
            Ok(())
        };
        // on a copy first: whatever does not work out is refused before anything has changed
        let mut trial = Document::new(p.clone());
        let src = OpSource::Mcp(self.client_name());
        trial.transaction(|d| run(d, &src)).map_err(|e| ToolErr(format!("{e}. Nothing was moved.")))?;
        let target = next_to.and_then(|n| p.find_clip(n)).map_or(track.id, |x| x.0.id);
        // where there is no room a moved clip gets a track of its own: that would tear the row apart
        if let Some(c) = order.iter().find(|c| trial.project().find_clip(**c).is_none_or(|(t, _)| t.id != target)) {
            return err(format!("There is no room for all {} clips there, e.g. for {c}: make room first, or choose another place. Nothing was moved.", list.len()));
        }
        let along = with_groups(&p, trial.project(), &list, target)?;
        self.change_on(&p, "Move clips", |d, src| {
            run(d, src)?;
            let away = d.project().duration() + Time::from_secs_f64(3600.0);
            for far in [away, Time::ZERO] {
                for (c, at) in &along {
                    d.apply(EditOp::MoveClip { clip: *c, track: None, start: *at + far }, src.clone())?;
                }
            }
            Ok(())
        })?;
        let mut v = self.brief(&order, &tracks_of(&p, &order));
        const MOST: usize = 20;
        v["seed"] = json!(seed);
        v["order"] = json!(order.iter().take(MOST).map(|c| c.to_string()).collect::<Vec<_>>());
        if order.len() > MOST {
            v["order_left_out"] = json!(order.len() - MOST);
        }
        if !along.is_empty() {
            v["moved_along"] = json!({ "count": along.len(), "clip_ids": along.iter().take(MOST).map(|x| x.0.to_string()).collect::<Vec<_>>() });
        }
        Ok(v.into())
    }

    fn move_clip(&self, a: &Value) -> ToolResult {
        if flag(a, "shuffle", false) {
            return self.shuffle(a);
        }
        let mut list = clip_list(a)?;
        let (before, after): (Option<ClipId>, Option<ClipId>) = (opt_id(a, "before_clip")?, opt_id(a, "after_clip")?);
        let (start, by) = (opt_secs(a, "start"), num(a, "by"));
        let new_track = flag(a, "new_track", false);
        let track: Option<TrackId> = opt_id(a, "track_id")?;
        let ways = [before.is_some(), after.is_some(), start.is_some(), by.is_some()].iter().filter(|x| **x).count();
        if ways > 1 || (ways == 0 && track.is_none() && !new_track) {
            return err("Say where to: one of 'start', 'by', 'before_clip' or 'after_clip', and/or a track. Nothing was moved.");
        }
        if new_track && (track.is_some() || before.or(after).is_some()) {
            return err("'new_track' does not go together with a track or a neighbour. Nothing was moved.");
        }
        let next_to = before.or(after);
        if next_to.is_some_and(|n| list.contains(&n)) {
            return err("A clip can't be moved next to itself. Nothing was moved.");
        }
        let d = self.lock();
        let p = d.project();
        let fps = p.settings.fps;
        let mut old = Vec::new();
        for c in &list {
            let (t, c) = p.find_clip(*c).ok_or_else(|| ToolErr(format!("Clip {c} not found. Nothing was moved.")))?;
            old.push((c.id, t.id, c.start, c.kind()));
        }
        drop(d);
        // pictures change on frames, sound may lie anywhere
        let grid = |t: Time, k: TrackKind| if k == TrackKind::Audio { t } else { t.snap_to_frame(fps) }.max(Time::ZERO);
        let label = if list.len() > 1 { "Move clips" } else { "Move clip" };
        self.change(expected(a), Some(label), |d, src| {
            if let Some(n) = next_to {
                return put_beside(d, src, &list, n, before.is_some());
            }
            let first = old[0].2;
            let delta = match (start, by) {
                (Some(s), _) => grid(s, old[0].3) - first,
                (_, Some(b)) => grid(first + Time::from_secs_f64(b), old[0].3) - first,
                _ => Time::ZERO,
            };
            // the leading one first, so that none runs into another that still has to move
            let mut order = old.clone();
            order.sort_by_key(|o| if delta > Time::ZERO { -o.2 .0 } else { o.2 .0 });
            let mut target = track;
            for (c, _, at, _) in order {
                let to = (at + delta).max(Time::ZERO);
                if new_track && target.is_none() {
                    let index = d.project().timeline.tracks.len();
                    if let OpOutput::Track(t) = d.apply(EditOp::MoveClipToNewTrack { clip: c, index, start: to }, src.clone())? {
                        target = Some(t);
                    }
                    continue;
                }
                d.apply(EditOp::MoveClip { clip: c, track: target, start: to }, src.clone())?;
            }
            Ok(())
        })?;
        // asked for a time, but the main track only knows an order
        let d = self.lock();
        let magnet = next_to.is_none() && d.project().settings.main_track_magnet && list.iter().any(|c| d.project().find_clip(*c).is_some_and(|(t, _)| t.main));
        drop(d);
        let note = |v: &mut Value| {
            if magnet {
                v["note"] = json!("The main track has no gaps: a time only decides the order. Use before_clip or after_clip for that, new_track for a free place.");
            }
        };
        if list.len() == 1 {
            let mut v = self.where_is(list.remove(0));
            note(&mut v);
            return Ok(v.into());
        }
        let mut v = self.brief(&list, &old.iter().map(|o| (o.0, o.1)).collect::<Vec<_>>());
        note(&mut v);
        Ok(v.into())
    }

    fn animate_clip(&self, a: &Value) -> ToolResult {
        let clip: ClipId = id(a, "clip_id")?;
        let c = self.lock().project().find_clip(clip).map(|x| x.1.clone()).ok_or_else(|| ToolErr(format!("Clip {clip} not found")))?;
        if c.kind() == TrackKind::Audio {
            return err("A sound has no place in the picture");
        }
        let points = a.get("points").and_then(Value::as_array).ok_or_else(|| ToolErr("'points' is missing".into()))?;
        const PROPS: [(&str, Prop, f64, f64); 5] = [("x", Prop::X, -1e5, 1e5), ("y", Prop::Y, -1e5, 1e5), ("scale", Prop::Scale, 0.01, 100.0), ("rotation", Prop::Rotation, -36_000.0, 36_000.0), ("opacity", Prop::Opacity, 0.0, 1.0)];
        let mut keys = c.keyframes.clone();
        for (name, prop, min, max) in PROPS {
            if points.is_empty() {
                keys.0.remove(&prop);
            }
            let mut list: Vec<Keyframe> = Vec::new();
            for (i, x) in points.iter().enumerate() {
                let Some(at) = num(x, "at").map(Time::from_secs_f64) else { return err(format!("Point {i}: 'at' is missing. Nothing was changed.")) };
                // half a frame of slack: ends are often written rounded
                if at.0 < c.start.0 - 20_000 || at.0 > c.end().0 + 20_000 {
                    return err(format!("Point {i}: {} s is outside the clip ({} … {} s). Nothing was changed.", ms(at), ms(c.start), ms(c.end())));
                }
                let ease = match text(x, "ease").unwrap_or("smooth") {
                    "smooth" => Ease::EaseInOut,
                    "linear" => Ease::Linear,
                    "in" => Ease::EaseIn,
                    "out" => Ease::EaseOut,
                    "hold" => Ease::Hold,
                    e => return err(format!("Point {i}: unknown ease '{e}'. Nothing was changed.")),
                };
                if let Some(v) = num(x, name) {
                    list.push(Keyframe { t: (at.max(c.start).min(c.end())) - c.start, v: v.clamp(min, max) as f32, ease });
                }
            }
            if !list.is_empty() {
                list.sort_by_key(|k| k.t);
                list.dedup_by_key(|k| k.t);
                keys.0.insert(prop, list);
            }
        }
        if keys == c.keyframes {
            return err("Nothing to change: each point needs at least one of x, y, scale, rotation, opacity");
        }
        self.apply(a, EditOp::SetKeyframes { clip, keyframes: keys })?;
        Ok(self.where_is(clip).into())
    }

    fn set_clip(&self, a: &Value) -> ToolResult {
        let list = clip_list(a)?;
        let p = self.project();
        let mut ops = Vec::new();
        let mut found = Vec::new();
        for clip in &list {
            found.push(p.find_clip(*clip).ok_or_else(|| ToolErr(format!("Clip {clip} not found. Nothing was changed.")))?);
        }
        for (_, c) in &found {
            ops.extend(self.clip_ops(&p, c, a)?);
        }
        // all speeds in a row: the core sets those together (keyframes before, they scale along)
        ops.sort_by_key(|o| match o {
            EditOp::SetKeyframes { .. } => 0,
            EditOp::SetSpeed { .. } => 1,
            _ => 2,
        });
        if ops.is_empty() {
            return err("Nothing to change: pass at least one property");
        }
        let op = if ops.len() == 1 { ops.remove(0) } else { EditOp::Batch { label: String::new(), ops } };
        self.apply(a, op)?;
        let was = tracks_of(&p, &list);
        let mut v = self.brief(&list, &was);
        for (v, (_, t)) in v["clips"].as_array_mut().into_iter().flatten().zip(&was) {
            // also a sound that went along with its picture: its start may be another one
            if v["track_id"].as_str().is_some_and(|now| now != t.to_string()) {
                v["note"] = json!("There was no room for it on its track any more: it is on the track in track_id now");
            }
        }
        if list.len() == 1 {
            return Ok(v["clips"][0].take().into());
        }
        if v.get("count").is_some() {
            v["changed"] = json!(a.as_object().into_iter().flatten().map(|x| x.0).filter(|k| !matches!(k.as_str(), "clip_id" | "clip_ids" | "expected_revision" | "request_id")).collect::<Vec<_>>());
        }
        Ok(v.into())
    }

    /// The ops that give `c` the properties in `a`
    fn clip_ops(&self, p: &Project, c: &Clip, a: &Value) -> Result<Vec<EditOp>, ToolErr> {
        let (clip, c) = (c.id, c.clone());
        let mut ops = Vec::new();
        let f = |k: &str| num(a, k).map(|v| v as f32);
        // keyframes would win over the fixed value: the change would show nowhere
        let mut keys = c.keyframes.clone();
        for (k, prop) in [("volume_db", Prop::Volume), ("opacity", Prop::Opacity), ("x", Prop::X), ("y", Prop::Y), ("scale", Prop::Scale), ("rotation", Prop::Rotation)] {
            let set = a.get(k).is_some() || (prop == Prop::Volume && a.get("muted").is_some()) || (matches!(prop, Prop::X | Prop::Y | Prop::Scale) && (a.get("corner").is_some() || flag(a, "fill", false)));
            if set {
                keys.0.remove(&prop);
            }
        }
        if keys != c.keyframes {
            ops.push(EditOp::SetKeyframes { clip, keyframes: keys });
        }
        let muted = a.get("muted").and_then(Value::as_bool);
        if let Some(volume_db) = muted.map(|m| if m { MUTED_DB } else { 0.0 }).filter(|v| *v == MUTED_DB || f("volume_db").is_none()).or(f("volume_db")) {
            ops.push(EditOp::SetVolume { clip, volume_db });
        }
        if let Some(opacity) = f("opacity") {
            ops.push(EditOp::SetOpacity { clip, opacity });
        }
        // before the fades: they are limited to the clip's length
        if let Some(speed) = f("speed") {
            ops.push(EditOp::SetSpeed { clip, speed });
        }
        if a.get("fade_in").is_some() || a.get("fade_out").is_some() {
            ops.push(EditOp::SetFades { clip, fade_in: opt_secs(a, "fade_in").unwrap_or(c.fade_in).max(Time::ZERO), fade_out: opt_secs(a, "fade_out").unwrap_or(c.fade_out).max(Time::ZERO) });
        }
        let mut crop = c.crop;
        if let Some(k) = a.get("crop").filter(|k| k.is_object()) {
            let g = |n: &str, old: f32| num(k, n).map_or(old, |v| v as f32);
            crop = Crop { left: g("left", crop.left), right: g("right", crop.right), top: g("top", crop.top), bottom: g("bottom", crop.bottom) };
            ops.push(EditOp::SetCrop { clip, crop });
        }
        let (corner, fill) = (text(a, "corner"), flag(a, "fill", false));
        if corner.is_some() || fill || ["x", "y", "scale", "rotation"].iter().any(|k| a.get(*k).is_some()) {
            let mut t = c.transform;
            if corner.is_some() || fill {
                let size = (p.settings.width, p.settings.height);
                let Some(cover) = fill_scale(p, &c, size) else { return err("'corner' and 'fill' are for videos and pictures; place other clips with x and y") };
                t = Transform { x: 0.0, y: 0.0, scale: cover, ..t };
                if let Some(k) = corner {
                    t.scale = f("scale").unwrap_or(0.3).clamp(0.01, 100.0);
                    (t.x, t.y) = corner_at(p, &c, crop, t.scale, k).ok_or_else(|| ToolErr(format!("'corner': '{k}' is not one of top_left, top_right, bottom_left, bottom_right")))?;
                }
            }
            ops.push(EditOp::SetTransform { clip, transform: Transform { x: f("x").unwrap_or(t.x), y: f("y").unwrap_or(t.y), scale: f("scale").unwrap_or(t.scale).clamp(0.01, 100.0), rotation_deg: f("rotation").unwrap_or(t.rotation_deg) } });
        }
        if a.get("flip_h").is_some() || a.get("flip_v").is_some() {
            let mut fx = c.fx.clone();
            (fx.flip_h, fx.flip_v) = (flag(a, "flip_h", fx.flip_h), flag(a, "flip_v", fx.flip_v));
            ops.push(EditOp::SetFx { clip, fx });
        }
        if let Some(disabled) = a.get("disabled").and_then(Value::as_bool) {
            ops.push(EditOp::SetClipDisabled { clip, disabled });
        }
        if ["text", "font_family", "size", "color"].iter().any(|k| a.get(*k).is_some()) {
            let ClipContent::Text(mut style) = c.content else { return err("Not a text clip") };
            if let Some(t) = text(a, "text") {
                style.set_text(t.to_string(), None);
            }
            text_style(&mut style, a)?;
            ops.push(EditOp::SetText { clip, style });
        }
        Ok(ops)
    }

    fn split_clip(&self, a: &Value) -> ToolResult {
        let clip: ClipId = id(a, "clip_id")?;
        let mut times: Vec<Time> = a.get("times").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_f64).map(Time::from_secs_f64).collect();
        if times.is_empty() {
            times.push(secs(a, "at")?);
        }
        times.sort();
        times.dedup();
        let mut parts = vec![clip];
        self.change(expected(a), Some("Split"), |d, src| {
            for t in &times {
                let last = parts[parts.len() - 1];
                if let OpOutput::Clip(c) = d.apply(EditOp::SplitClip { clip: last, at: *t }, src.clone())? {
                    parts.push(c);
                }
            }
            Ok(())
        })?;
        Ok(json!({ "parts": self.places(&parts), "right_clip_id": parts[parts.len() - 1].to_string() }).into())
    }

    /// `where_is` for several, with their IDs
    fn places(&self, list: &[ClipId]) -> Vec<Value> {
        list.iter()
            .map(|c| {
                let mut v = self.where_is(*c);
                v["clip_id"] = json!(c.to_string());
                v
            })
            .collect()
    }

    /// Where several clips are; of many only their number and the first ones: hundreds of places say
    /// nothing and fill the client's context. Which ones are on another track than before (`was`) is
    /// named for each new track, since nobody would look for them there.
    fn brief(&self, list: &[ClipId], was: &[(ClipId, TrackId)]) -> Value {
        const FEW: usize = 5;
        const FIRST: usize = 3;
        if list.len() <= FEW {
            return json!({ "clips": self.places(list) });
        }
        let mut v = json!({ "count": list.len(), "clips": self.places(&list[..FIRST]), "more": list.len() - FIRST });
        const MOST: usize = 20;
        let d = self.lock();
        let was: std::collections::HashMap<ClipId, TrackId> = was.iter().copied().collect();
        let (mut changed, mut left_out) = (0, 0);
        let mut on = Vec::new();
        for t in &d.project().timeline.tracks {
            let l: Vec<String> = t.clips.iter().filter(|c| was.get(&c.id).is_some_and(|w| *w != t.id)).map(|c| c.id.to_string()).collect();
            changed += l.len();
            if on.len() == MOST {
                left_out += !l.is_empty() as usize;
            } else if !l.is_empty() {
                on.push(json!({ "track_id": t.id.to_string(), "count": l.len(), "clip_ids": &l[..l.len().min(MOST)] }));
            }
        }
        if changed > 0 {
            v["changed_track"] = json!({ "count": changed, "tracks": on });
            if left_out > 0 {
                v["changed_track"]["tracks_left_out"] = json!(left_out);
            }
        }
        v
    }

    /// Copy only `from` … `to` of `clip`: the whole goes behind everything, is trimmed there and
    /// then moved to its place.
    fn copy_part(&self, a: &Value, of: ClipId, mut clip: Clip, track: TrackId) -> ToolResult {
        let (old, fps) = {
            let d = self.lock();
            let c = d.project().find_clip(of).ok_or_else(|| ToolErr(format!("Clip {of} not found")))?.1.clone();
            (c, d.project().settings.fps)
        };
        let edge = |k: &str, or: Time| opt_secs(a, k).map_or(or, |t| if old.kind() == TrackKind::Audio { t } else { t.snap_to_frame(fps) }).max(old.start).min(old.end());
        let (from, to) = (edge("from", old.start), edge("to", old.end()));
        if to <= from {
            return err(format!("'from' … 'to' must lie inside the clip ({} … {} s). Nothing was copied.", old.start.as_secs_f64(), old.end().as_secs_f64()));
        }
        let (id, start, kind) = (clip.id, clip.start, clip.kind());
        let (fresh, wanted) = (flag(a, "new_track", false), opt_id(a, "track_id")?.unwrap_or(track));
        self.change(expected(a), Some("Paste clips"), |d, src| {
            let t = if fresh {
                let index = d.project().timeline.tracks.len();
                d.apply(EditOp::InsertTrack { index, kind }, src.clone())?;
                d.project().timeline.tracks.last().ok_or(CoreError::InvalidValue)?.id
            } else {
                wanted
            };
            clip.start = d.project().duration() + Time::from_secs_f64(3600.0);
            d.apply(EditOp::AddClip { track: Some(t), clip }, src.clone())?;
            // the magnet may have put it elsewhere: always from where it lies
            let at = |d: &Document| d.project().find_clip(id).map(|x| x.1.start).ok_or(CoreError::ClipNotFound(id));
            let end = at(d)? + (to - old.start);
            d.apply(EditOp::TrimClip { clip: id, edge: Edge::End, to: end }, src.clone())?;
            let begin = at(d)? + (from - old.start);
            d.apply(EditOp::TrimClip { clip: id, edge: Edge::Start, to: begin }, src.clone())?;
            d.apply(EditOp::MoveClip { clip: id, track: Some(t), start }, src.clone())
        })?;
        let mut v = self.where_is(id);
        v["clip_id"] = json!(id.to_string());
        Ok(v.into())
    }

    fn move_range(&self, a: &Value) -> ToolResult {
        let (from, to, before) = (secs(a, "from")?, secs(a, "to")?, secs(a, "before")?);
        let snap = match text(a, "snap").unwrap_or("auto") {
            "auto" => None,
            "frame" => Some(Snap::Frame),
            _ => return err("'snap' must be auto or frame"),
        };
        let (p, rev) = {
            let d = self.lock();
            (d.project().clone(), d.revision())
        };
        if let Some(r) = expected(a).filter(|r| *r != rev) {
            return err(format!("The project changed since revision {r} (now {rev}). Nothing was moved; read list_timeline again."));
        }
        let Some(main) = p.timeline.tracks.iter().find(|t| t.main && !t.locked) else { return err("There is no unlocked main track") };
        if !p.settings.main_track_magnet {
            return err("The magnet of the main track is off: use split_clip and move_clip. Nothing was moved.");
        }
        let ears = sense::speech_track(&p);
        let spot = |t: Time| self.spot(&p, ears, snap, Time(60_000), t.min(main.end())).map_err(ToolErr);
        let (from, to, before) = (spot(from)?, spot(to)?, spot(before)?);
        if to <= from {
            return err("'to' must be after 'from'. Nothing was moved.");
        }
        if before >= from && before <= to {
            return err("'before' lies inside the range or at its edge: it is there already. Nothing was moved.");
        }
        let track = main.id;
        let moved = self.change_on(&p, "Move clips", |d, src| {
            for t in [from, to, before] {
                let hit = d.project().timeline.tracks.iter().find(|x| x.id == track).and_then(|x| x.clips.iter().find(|c| c.start < t && t < c.end())).map(|c| c.id);
                if let Some(clip) = hit {
                    d.apply(EditOp::SplitClip { clip, at: t }, src.clone())?;
                }
            }
            let clips = &d.project().timeline.tracks.iter().find(|x| x.id == track).ok_or(CoreError::InvalidValue)?.clips;
            // a µs of slack: the parts of a split can lie one apart
            let within = |t: Time, a: Time, b: Time| t.0 >= a.0 - 1 && t.0 < b.0 - 1;
            let list: Vec<ClipId> = clips.iter().filter(|c| within(c.start, from, to)).map(|c| c.id).collect();
            let next = clips.iter().find(|c| c.start.0 >= before.0 - 1).map(|c| (c.id, true)).or(clips.last().map(|c| (c.id, false))).ok_or(CoreError::InvalidValue)?;
            put_beside(d, src, &list, next.0, next.1)?;
            Ok(list)
        })?;
        let mut v = json!({ "moved": self.places(&moved) });
        if p.timeline.tracks.iter().any(|t| !t.main && t.clips.iter().any(|c| c.start < from.max(to).max(before) && c.end() > from.min(before))) {
            v["note"] = json!("Texts, overlays and sounds on other tracks stayed where they were: move those that belong to it with move_clip.");
        }
        Ok(v.into())
    }

    /// Where a cut wished for at `t` really goes: out of words or to a quiet spot, on a frame
    fn spot(&self, p: &Project, ears: Option<TrackId>, snap: Option<Snap>, pad: Time, t: Time) -> Result<Time, String> {
        let (end, fps) = (p.duration(), p.settings.fps);
        let frame = Time::from_secs_f64(1.0 / fps.as_f64());
        if t <= Time::ZERO || t >= end {
            return Ok(t);
        }
        let near = |s: f64| sense::sections(p, ears, (t - Time::from_secs_f64(s)).max(Time::ZERO), t + Time::from_secs_f64(s));
        let known = snap.is_none_or(|s| s == Snap::Word) && ears.is_some() && {
            let s = near(2.0);
            !s.is_empty() && self.cache.words_known(&s)
        };
        let t = match snap {
            Some(Snap::Frame) => t,
            Some(Snap::Word) if !known && !near(2.0).is_empty() => return Err("The words are not known yet: call get_transcript for this range first. Nothing was cut.".into()),
            Some(Snap::Word) | None if known => edit::snap_word(t, &self.cache.words(&near(2.0)), pad),
            Some(Snap::Word) => t,
            _ => {
                let from = (t - Time::from_secs_f64(5.0)).max(Time::ZERO);
                let to = t + Time::from_secs_f64(5.0);
                let s = sense::sections(p, ears, from, to);
                if ears.is_none() || s.is_empty() { t } else { from + edit::snap_pause(t - from, &self.cache.envelope(&s, from, to, None)?) }
            }
        };
        let t = match snap {
            Some(Snap::Frame) => t.snap_to_frame(fps),
            // the picture allows a cut only every 20–40 ms: take the quieter of the two frames
            _ => {
                let side = Time::from_secs_f64(0.2);
                let from = (t - side).max(Time::ZERO);
                let s = sense::sections(p, ears, from, t + side);
                if ears.is_none() || s.is_empty() { t.snap_to_frame(fps) } else { edit::quiet_frame(t, fps, from, &self.cache.envelope(&s, from, t + side, None)?) }
            }
        };
        // less than a frame left at the end is nothing anyone wants to keep
        Ok(if t + frame > end { end } else { t.max(Time::ZERO) })
    }

    fn cut_ranges(&self, a: &Value) -> ToolResult {
        let raw = a.get("ranges").and_then(Value::as_array).filter(|r| !r.is_empty()).ok_or_else(|| ToolErr("'ranges' is missing".into()))?;
        let mut ranges = Vec::new();
        for (i, r) in raw.iter().enumerate() {
            // [from, to] is what models write when they are in a hurry
            let get = |k: &str, n: usize| num(r, k).or_else(|| r.get(n).and_then(Value::as_f64)).map(Time::from_secs_f64);
            match (get("from", 0), get("to", 1)) {
                (Some(x), Some(y)) if y > x => ranges.push((x, y)),
                (Some(_), Some(_)) => return err(format!("Range {i}: 'to' must be after 'from'. Nothing was cut.")),
                _ => return err(format!("Range {i}: 'from' and 'to' (seconds) are missing. Nothing was cut.")),
            }
        }
        let keep = match text(a, "mode").unwrap_or("remove") {
            "remove" => false,
            "keep" => true,
            _ => return err("'mode' must be 'remove' or 'keep'"),
        };
        let snap = match text(a, "snap").unwrap_or("auto") {
            "auto" => None,
            "word" => Some(Snap::Word),
            "pause" => Some(Snap::Pause),
            "frame" => Some(Snap::Frame),
            _ => return err("'snap' must be auto, word, pause or frame"),
        };
        let pad = Time::from_secs_f64(num(a, "pad_ms").unwrap_or(60.0).clamp(0.0, 1000.0) / 1000.0);
        let fade = Time::from_secs_f64(num(a, "fade_ms").unwrap_or(15.0).clamp(0.0, 1000.0) / 1000.0);
        let mut spared = Vec::new();
        for t in a.get("keep_tracks").and_then(Value::as_array).into_iter().flatten() {
            spared.push(t.as_str().and_then(|s| s.parse::<TrackId>().ok()).ok_or_else(|| ToolErr("'keep_tracks': not a valid ID".into()))?);
        }
        let ears: Option<TrackId> = opt_id(a, "track_id")?;
        let (p, rev) = {
            let d = self.lock();
            (d.project().clone(), d.revision())
        };
        if let Some(r) = expected(a).filter(|r| *r != rev) {
            return err(format!("The project changed since revision {r} (now {rev}). Nothing was cut; read list_timeline again."));
        }
        if let Some(t) = spared.iter().chain(ears.iter()).find(|t| !p.timeline.tracks.iter().any(|x| x.id == **t)) {
            return err(format!("Track {t} not found"));
        }
        let Some(anchor) = p.timeline.tracks.iter().filter(|t| !t.locked && !spared.contains(&t.id) && !t.clips.is_empty()).max_by_key(|t| (t.main, t.end())).map(|t| t.id) else {
            return err("No track to cut: all are empty, locked or in 'keep_tracks'");
        };
        let ears = ears.or_else(|| sense::speech_track(&p));
        let (me, dry) = (self.clone(), flag(a, "dry_run", false));
        self.jobs.run("cut", wait_secs(a), move |job| {
            let end = p.duration();
            let wanted = edit::plan(ranges, keep, end);
            let n = wanted.len().max(1) as f32;
            let place = |t: Time| me.spot(&p, ears, snap, pad, t);
            let mut cuts = Vec::new();
            for (i, r) in wanted.iter().enumerate() {
                if job.cancelled() {
                    return Err("Canceled".into());
                }
                job.progress(i as f32 / n);
                cuts.push((place(r.0)?, place(r.1)?));
            }
            let cuts = edit::plan(cuts, false, end);
            let removed = cuts.iter().fold(Time::ZERO, |s, r| s + (r.1 - r.0));
            let list: Vec<Value> = cuts.iter().map(|r| json!({ "from": ms(r.0), "to": ms(r.1) })).collect();
            if cuts.is_empty() {
                return Err("Nothing left to remove: the ranges lie inside one word, one frame or behind the end".into());
            }
            if removed >= end {
                return Err("This would remove everything. Nothing was cut.".into());
            }
            if dry {
                return Ok(json!({ "dry_run": true, "would_remove": list, "removed_seconds": ms(removed) }).into());
            }
            let at = me
                .change_on(&p, "Remove range", |d, src| edit::ripple(d, src, anchor, &cuts, true, &spared, fade))
                .map_err(|e| e.0)?;
            Ok(json!({ "removed": list, "removed_seconds": ms(removed), "cuts_now_at": at.iter().map(|t| ms(*t)).collect::<Vec<_>>(), "next": "check_cuts" }).into())
        })
    }

    /// The listening and looking tools over a range of the timeline
    fn analyze(&self, name: &str, a: &Value) -> ToolResult {
        let (p, rev) = {
            let d = self.lock();
            // whoever lists the places of the whole project anew knows where everything is; for a
            // client that never read the timeline any listing counts
            let whole = opt_secs(a, "from").is_none() && opt_secs(a, "to").is_none() && matches!(name, "get_transcript" | "find_pauses" | "find_scenes" | "find_dark" | "find_flicker" | "find_beats" | "overview");
            if name != "level_speakers" && name != "fill_room_tone" {
                let mut s = self.session();
                if whole || s.layout.is_none() {
                    s.layout = Some(layout(d.project()));
                }
            }
            (d.project().clone(), d.revision())
        };
        let end = p.duration();
        let from = opt_secs(a, "from").unwrap_or(Time::ZERO).max(Time::ZERO);
        let to = opt_secs(a, "to").unwrap_or(end).min(end);
        let track: Option<TrackId> = opt_id(a, "track_id")?;
        if let Some(t) = track.filter(|t| !p.timeline.tracks.iter().any(|x| x.id == *t)) {
            return err(format!("Track {t} not found"));
        }
        if end == Time::ZERO {
            return Ok(json!({ "note": "The timeline is empty" }).into());
        }
        if to <= from {
            return err(format!("The range is empty: the project is {} s long", end.as_secs_f64()));
        }
        let me = self.clone();
        let wait = wait_secs(a);
        let ears = track.or_else(|| sense::speech_track(&p));
        let hear = |t: Option<TrackId>| if t.is_some() { sense::sections(&p, t, from, to) } else { Vec::new() };
        match name {
            "get_transcript" => {
                self.allowed("the transcript")?;
                let parts = hear(ears);
                if parts.is_empty() {
                    return Ok(json!({ "lines": [], "note": "No sound in this range" }).into());
                }
                let models = cl_analyze::Models::new(self.models.clone().unwrap_or_default());
                if models.parakeet().is_none() && models.whisper().is_none() {
                    return err("No speech model is installed. Ask the user to download \"Parakeet\" in Elapse under Settings → Models. Until then find_pauses works.");
                }
                let words = flag(a, "words", false);
                let all = flag(a, "speakers", false).then(|| sound::same_files(&p, &parts));
                if all.is_some() {
                    self.voice_model()?;
                }
                self.jobs.run("transcript", wait, move |job| {
                    me.cache.listen(&models, &parts, job)?;
                    let speech = match all {
                        Some(all) => {
                            me.cache.recognize(&models, &all, job)?;
                            me.cache.speech(&parts)
                        }
                        None => Vec::new(),
                    };
                    let said = me.cache.words(&parts);
                    let exact = me.cache.words_known(&parts);
                    let mut v = transcript(&said, &speech, words, exact);
                    let missed = if exact { sense::unheard(&me.cache.envelope(&parts, from, to, Some(job))?, from, &said) } else { Vec::new() };
                    if !missed.is_empty() {
                        v["sound_without_text"] = json!(missed.iter().take(30).map(|r| json!([ms(r.0), ms(r.1)])).collect::<Vec<_>>());
                        v["sound_without_text_note"] = json!("Something is heard here that the recognition gave no words for: unclear speech, music, noise or laughter. Do not take it for a pause.");
                    }
                    Ok(Out::from(v).private("the transcript"))
                })
            }
            "find_speakers" | "level_speakers" => {
                let models = self.voice_model()?;
                let parts = hear(ears);
                if parts.is_empty() {
                    return Ok(json!({ "speakers": [], "note": "No sound in this range" }).into());
                }
                let (all, rev) = (sound::same_files(&p, &parts), expected(a).unwrap_or(rev));
                let (level, a) = (name == "level_speakers", a.clone());
                self.jobs.run("speakers", wait, move |job| {
                    me.cache.recognize(&models, &all, job)?;
                    let speech = me.cache.speech(&parts);
                    let loud = sound::loudness(&me.cache, &p, &parts, &speech, job)?;
                    if level { me.level(&a, rev, &parts, &speech, &loud) } else { Ok(speakers(&speech, &loud).into()) }
                })
            }
            "fill_room_tone" => {
                let parts = hear(ears);
                let mut spots = Vec::new();
                for r in a.get("ranges").and_then(Value::as_array).into_iter().flatten() {
                    let get = |k: &str, n: usize| num(r, k).or_else(|| r.get(n).and_then(Value::as_f64)).map(Time::from_secs_f64);
                    match (get("from", 0), get("to", 1)) {
                        (Some(x), Some(y)) if y > x && x >= Time::ZERO && y <= end => spots.push((x, y)),
                        _ => return err("'ranges': each needs 'from' < 'to' (seconds) inside the project. Nothing was changed."),
                    }
                }
                let Some(ears) = ears.filter(|_| !parts.is_empty()) else { return err("No sound in this range") };
                let mute = edit::plan(spots, false, end);
                let rev = expected(a).unwrap_or(rev);
                self.jobs.run("room tone", wait, move |job| me.room_tone(&p, rev, ears, &parts, mute, job))
            }
            "find_pauses" => {
                let min = num(a, "min").unwrap_or(0.55).clamp(0.05, 60.0);
                let thr = num(a, "threshold_db").unwrap_or(edit::QUIET_DB as f64).clamp(-80.0, -3.0) as f32;
                let keep = Time::from_secs_f64(num(a, "keep_ms").unwrap_or(120.0).clamp(0.0, 5000.0) / 1000.0);
                let parts = hear(ears);
                if parts.is_empty() {
                    return Ok(json!({ "pauses": [], "note": "No sound in this range" }).into());
                }
                self.jobs.run("pauses", wait, move |job| {
                    let env = me.cache.envelope(&parts, from, to, Some(job))?;
                    let v: Vec<(Time, Time)> = sense::pauses(&env, from, thr, min)
                        .into_iter()
                        // at the very start and end nothing has to stay
                        .map(|(x, y)| (if x <= Time::ZERO { x } else { x + keep }, if y >= end { end } else { y - keep }))
                        .filter(|(x, y)| y > x)
                        .collect();
                    let total = v.iter().fold(Time::ZERO, |s, r| s + (r.1 - r.0));
                    Ok(json!({ "pauses": v.iter().map(|r| json!({ "from": ms(r.0), "to": ms(r.1) })).collect::<Vec<_>>(), "total_seconds": ms(total) }).into())
                })
            }
            "get_loudness" => {
                let parts = sense::sections(&p, track, from, to);
                let step = num(a, "step").unwrap_or((to - from).as_secs_f64() / 200.0).clamp(0.01, 600.0).max((to - from).as_secs_f64() / 2000.0);
                self.jobs.run("loudness", wait, move |job| {
                    let env = me.cache.envelope(&parts, from, to, Some(job))?;
                    let n = ((step * cl_analyze::audio::ENV_RATE as f64).round() as usize).max(1);
                    let v: Vec<Value> = env.chunks(n).enumerate().map(|(i, c)| json!([ms(from + Time::from_secs_f64((i * n) as f64 / cl_analyze::audio::ENV_RATE as f64)), round1(cl_analyze::audio::db(c.iter().copied().fold(0.0, f32::max)).max(-90.0))])).collect();
                    let loud: Vec<f64> = cl_analyze::audio::loud_moments(&env, 10, 2.0).into_iter().map(|t| ms(from + Time::from_secs_f64(t))).collect();
                    Ok(json!({ "values": v, "columns": ["time", "db"], "loud_moments": loud }).into())
                })
            }
            "find_beats" => {
                let cid: ClipId = id(a, "clip_id")?;
                let (t, c) = p.find_clip(cid).ok_or_else(|| ToolErr(format!("Clip {cid} not found")))?;
                let Some(s) = sense::sections(&p, Some(t.id), c.start, c.end()).into_iter().find(|s| s.clip.id == cid) else {
                    return err("This clip has no sound");
                };
                self.jobs.run("beats", wait, move |_| {
                    let b = cl_analyze::beats::detect(&s.media.path, s.src.0, s.src.1 - s.src.0)?;
                    let v: Vec<f64> = b.times.iter().map(|t| ms(sense::to_timeline(&s.clip, s.src.0 + t))).collect();
                    Ok(json!({ "bpm": round1(b.bpm as f32 * s.clip.speed), "beats": v }).into())
                })
            }
            "find_scenes" => {
                let main = track.or_else(|| p.timeline.tracks.iter().find(|t| t.main).map(|t| t.id));
                let parts = sense::pictures(&p, main, from, to);
                let sens = num(a, "sensitivity").unwrap_or(0.5).clamp(0.0, 1.0) as f32;
                let clip_cuts = main.map(|m| look::edges(&p, Some(m), from, to)).unwrap_or_default();
                let fonts = self.fonts();
                self.jobs.run("scenes", wait, move |job| {
                    // a compound clip not rendered yet has no file to look into
                    let mut broken = Vec::new();
                    for m in cl_export::missing_compounds(&p, &|f| f.is_file(), Some((from, to))) {
                        let done = cl_export::render_compound(&p, m, &picture::resolver(&fonts), &job.cancel, |_| {}, None);
                        if job.cancelled() {
                            return Err("Canceled".into());
                        }
                        // one that cannot be rendered does not cost the scenes of all others
                        if done.is_err() {
                            broken.push(m);
                        }
                    }
                    let parts: Vec<_> = parts.into_iter().filter(|s| !broken.contains(&s.media.id)).collect();
                    let (mut v, mut unread) = sense::scenes(&parts, sens, job)?;
                    // the file of a compound clip has a made-up name: say the one the user knows
                    for u in &mut unread {
                        let named = |s: &&Sequence| p.media(s.media).and_then(|m| m.path.file_name()).is_some_and(|f| f.to_string_lossy() == *u);
                        if let Some(s) = p.sequences.iter().find(named) {
                            *u = s.name.clone();
                        }
                    }
                    unread.extend(broken.iter().filter_map(|m| p.compound_of(*m)).map(|s| s.name.clone()));
                    // cuts of a compound clip are in its file as well
                    let frame = 1_500_000.0 / p.settings.fps.as_f64();
                    v.retain(|t| !clip_cuts.iter().any(|c| ((*c - *t).0 as f64).abs() < frame));
                    let (sure, low) = cl_analyze::scenes::limits(sens);
                    let r2 = |v: f32| (v as f64 * 100.0).round() / 100.0;
                    let mut o = json!({
                        "scenes": v.iter().map(|t| ms(*t)).collect::<Vec<_>>(),
                        "clip_cuts": clip_cuts.iter().map(|t| ms(*t)).collect::<Vec<_>>(),
                        "limits": { "sensitivity": sens, "min_distance": cl_analyze::scenes::MIN_GAP, "score": r2(sure), "score_if_it_stands_out": r2(low) },
                        "note": "scenes: cuts inside the footage, ±1 frame, closer than min_distance only the first of them. clip_cuts: where clips meet on the timeline, exact, also in list_timeline (without those inside compound clips). Dissolves and very similar pictures are not found; try a higher sensitivity."
                    });
                    if !unread.is_empty() {
                        o["unreadable"] = json!(unread);
                    }
                    Ok(o.into())
                })
            }
            "find_dark" | "find_flicker" => {
                let threshold = num(a, "threshold").unwrap_or(0.1).clamp(0.0, 1.0) as f32;
                let min = num(a, "min").unwrap_or(0.5).clamp(0.0, 3600.0);
                let (fonts, dark) = (self.fonts(), name == "find_dark");
                let fps = p.settings.fps.as_f64();
                // whole frames: the numbers below count from this one
                let from = look::frame_at(&p, from);
                self.jobs.run(if dark { "dark" } else { "flicker" }, wait, move |job| {
                    let (values, risks) = look::light(&p, (from, to), &fonts, job)?;
                    let at = |n: usize| ms((from + Time::from_secs_f64(n as f64 / fps)).min(to));
                    if !dark {
                        use cl_analyze::light::{FLASH_AREA, FLASH_MAX, FLASH_STEP};
                        return Ok(json!({
                            "flicker": look::flicker_json(&risks, at),
                            "limits": { "flashes_per_second": FLASH_MAX, "area": FLASH_AREA, "luminance_change": round1(FLASH_STEP) },
                            "note": look::FLICKER_NOTE
                        }).into());
                    }
                    let r3 = |v: f32| (v as f64 * 1000.0).round() / 1000.0;
                    let v = cl_analyze::light::dark(&values, threshold, (min * fps).ceil() as usize);
                    let total: usize = v.iter().map(|d| d.1 - d.0).sum();
                    Ok(json!({
                        "dark": v.iter().map(|d| json!({ "from": at(d.0), "to": at(d.1), "brightness": r3(d.2) })).collect::<Vec<_>>(),
                        "total_seconds": ms(Time::from_secs_f64(total as f64 / fps)),
                        "threshold": r3(threshold), "min": min,
                        "mean_brightness": r3(values.iter().sum::<f32>() / values.len().max(1) as f32),
                        "note": "Mean brightness of the whole finished frame, black bars included. look_at with brighten shows what is in it."
                    }).into())
                })
            }
            "overview" => {
                self.allowed("pictures")?;
                let main = p.timeline.tracks.iter().find(|t| t.main).map(|t| t.id);
                let parts = hear(ears);
                let cuts: Vec<Time> = p.timeline.tracks.iter().filter(|t| Some(t.id) == main.or(ears)).flat_map(check::cut_points).filter(|c| *c > from && *c < to).collect();
                let edges = look::edges(&p, None, from, to);
                let (pw, ph) = (p.settings.width.max(1) as f64, p.settings.height.max(1) as f64);
                let wide = picture::MAX_W as i32 / if pw < ph { 20 } else { 12 };
                let height = (wide as f64 * (ph / pw).clamp(0.34, 2.5)) as i32 & !1;
                let seen = !sense::pictures(&p, None, from, to).is_empty() || p.timeline.tracks.iter().any(|t| !t.hidden && t.clips.iter().any(|c| matches!(c.content, ClipContent::Text(_)) && !c.disabled && c.start < to && c.end() > from));
                let shots = if seen { look::strip(&p, (from, to), &edges, picture::MAX_W as i32, wide) } else { Vec::new() };
                let fonts = self.fonts();
                self.jobs.run("overview", wait, move |job| {
                    let env = me.cache.envelope(&parts, from, to, Some(job))?;
                    let pauses = if parts.is_empty() { Vec::new() } else { sense::pauses(&env, from, edit::QUIET_DB, 0.55) };
                    let words = me.cache.words(&parts);
                    let times: Vec<Time> = shots.iter().map(|s| s.at).collect();
                    let pics = look::frames(&p, &times, (wide as u32 & !1, height.max(16) as u32), &fonts, job)?;
                    let failed = pics.iter().find_map(|p| p.as_ref().err().cloned());
                    let shots: Vec<_> = shots.into_iter().zip(pics.into_iter().map(Result::ok)).collect();
                    let inner: Vec<Time> = edges.into_iter().filter(|e| !cuts.contains(e)).collect();
                    let img = picture::overview(&picture::Overview { from, to, strip: height.max(16), shots: &shots, env: &env, pauses: &pauses, cuts: &cuts, inner: &inner, words: &words });
                    let mut v = json!({
                        "from": ms(from), "to": ms(to), "cuts": cuts.len(), "pauses": pauses.len(), "words_known": me.cache.words_known(&parts),
                        "pictures": shots.iter().filter(|s| s.1.is_some()).map(|s| ms(s.0.at)).collect::<Vec<_>>(),
                        "note": "Film strip: frames of the finished edit, narrow ones are the middle of the picture. The time under a picture is that of its frame. Cuts inside a video file are not known here (find_scenes)."
                    });
                    // neighbouring ones as one range
                    let mut dense: Vec<(Time, Time)> = Vec::new();
                    let time = |x: i32| from + Time(((to - from).0 as f64 * x as f64 / picture::MAX_W as f64) as i64);
                    for s in shots.iter().filter(|s| s.0.dense) {
                        let (a, b) = (time(s.0.x.0), time(s.0.x.1));
                        match dense.last_mut().filter(|d| d.1 >= a) {
                            Some(d) => d.1 = b,
                            None => dense.push((a, b)),
                        }
                    }
                    if !dense.is_empty() {
                        v["dense"] = json!(dense.iter().map(|d| json!([ms(d.0), ms(d.1)])).collect::<Vec<_>>());
                        v["dense_note"] = json!("Here the cuts are too close for a picture of each clip: a picture shows only the moment at its white tick. Go closer with from/to, or use look_at.");
                    }
                    if let Some(e) = failed {
                        v["missing_pictures"] = json!(e);
                    }
                    Ok(Out { value: v, images: vec![Arc::new(picture::jpeg(&img)?)], private: Some("pictures") })
                })
            }
            "check_cuts" => {
                // read once: with a second look, switched on in between, pictures would go without their mark
                let share = self.share.load(Ordering::Relaxed);
                let frames = flag(a, "frames", false);
                let ignore = check::ignored(a.get("ignore")).map_err(ToolErr)?;
                if frames {
                    permit(share, "pictures")?;
                }
                let Some(t) = track.and_then(|x| p.timeline.tracks.iter().find(|t| t.id == x)).or_else(|| p.timeline.tracks.iter().find(|t| t.main && !t.clips.is_empty())).or_else(|| p.timeline.tracks.iter().find(|t| Some(t.id) == ears)) else {
                    return Ok(json!({ "checked": 0, "with_problems": 0, "findings": [], "cuts": [] }).into());
                };
                let (tid, cuts) = (t.id, check::cut_points(t).into_iter().filter(|c| *c >= from && *c <= to).collect::<Vec<_>>());
                let fonts = self.fonts();
                self.jobs.run("check", wait, move |job| {
                    let blank = sense::Cache::default();
                    // the finished sound of this track, from a little before the first cut on
                    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
                    let mut heard = None;
                    if let (Some(first), Some(last)) = (cuts.first(), cuts.last()) {
                        let side = Time::from_secs_f64(3.0);
                        let (x, y) = ((*first - side).max(Time::ZERO), (*last + side).min(end));
                        if check::listens(&ignore) && !sense::sections(&p, Some(tid), x, y).is_empty() {
                            let one = sound::solo(&p, tid);
                            let mut s = cl_export::ExportSettings::from_project(&one);
                            (s.format, s.loudness, s.range) = (cl_export::Format::Wav, None, Some((x, y)));
                            let f = dir.path().join("sound.wav");
                            render(&one, &s, &fonts, &f, job, if frames { 0.5 } else { 1.0 })?;
                            heard = Some(sound::Rendered::open(&f, x)?);
                        }
                    }
                    // without permission no word leaves the computer, not even as a finding
                    let mut v = check::check(&p, tid, &cuts, heard.as_mut(), if share { &me.cache } else { &blank }, &ignore)?;
                    let mut images = Vec::new();
                    if frames {
                        let shown = 8.min(cuts.len());
                        let frame = Time::from_secs_f64(1.0 / p.settings.fps.as_f64());
                        let times: Vec<Time> = cuts.iter().take(shown).flat_map(|c| [*c - frame, *c]).collect();
                        images = stills(&p, &times, 380, 4, &fonts, job)?.into_iter().collect();
                    }
                    let known = me.cache.words_known(&sense::sections(&p, Some(tid), from, to));
                    v["words_checked"] = json!(known && share && !ignore.contains(&"word"));
                    Ok(Out { value: v, images, private: share.then_some("words and pictures") })
                })
            }
            _ => unreachable!("tool list and match agree"),
        }
    }

    fn voice_model(&self) -> Result<cl_analyze::Models, ToolErr> {
        let m = cl_analyze::Models::new(self.models.clone().unwrap_or_default());
        if m.speakers().is_none() || m.ort_dll().is_none() {
            return err("The model for this is not installed. Ask the user to download \"Speaker recognition\" in Elapse under Settings → Models. Everything else works without it.");
        }
        Ok(m)
    }

    pub(crate) fn level(&self, a: &Value, rev: u64, parts: &[sense::Section], speech: &[sound::Speech], loud: &[(usize, Option<f32>)]) -> Result<Out, String> {
        let known: Vec<(usize, f32)> = loud.iter().filter_map(|l| Some((l.0, l.1?))).collect();
        if known.is_empty() {
            return Err("Nobody speaks alone long enough in this range to measure the loudness".into());
        }
        let max = num(a, "max_db").unwrap_or(12.0).clamp(0.0, 30.0) as f32;
        let target = num(a, "target_lufs").map_or(known.iter().map(|k| k.1).sum::<f32>() / known.len() as f32, |t| t.clamp(-40.0, -5.0) as f32);
        // less than half a dB is not heard
        let change: Vec<(usize, f32)> = known.iter().map(|k| (k.0, (target - k.1).clamp(-max, max))).map(|c| if c.1.abs() < 0.5 { (c.0, 0.0) } else { c }).collect();
        let list: Vec<Value> = known.iter().zip(&change).map(|(k, c)| json!({ "speaker": sound::name(k.0), "was_lufs": round1(k.1), "change_db": round1(c.1), "limited": (target - k.1).abs() > max })).collect();
        let mut ops = if flag(a, "dry_run", false) { Vec::new() } else { sound::level(parts, speech, &change) };
        let clips = ops.len();
        if clips > 0 {
            ops.extend(sound::soften(parts, speech, &change));
        }
        let softer = ops.len() - clips;
        if !ops.is_empty() {
            self.change(Some(rev), Some("Level speakers"), |d, src| d.apply(EditOp::Batch { label: String::new(), ops }, src.clone())).map_err(|e| e.0)?;
        }
        Ok(json!({ "target_lufs": round1(target), "speakers": list, "changed_clips": clips, "clips_with_longer_fades": softer }).into())
    }

    fn room_tone(&self, p: &Project, rev: u64, ears: TrackId, parts: &[sense::Section], mute: Vec<(Time, Time)>, job: &Job) -> Result<Out, String> {
        const NAME: &str = "Room tone";
        let fade = Time(30_000);
        let have = p.timeline.tracks.iter().find(|t| t.kind == TrackKind::Audio && t.name.as_deref() == Some(NAME) && !t.locked);
        let covered = |a: Time, b: Time| have.is_some_and(|t| t.clips.iter().any(|c| c.start < b && c.end() > a));
        let replace = !mute.is_empty();
        let spots: Vec<(Time, Time)> = if replace { mute } else { sound::holes(parts, Time(40_000)) }.into_iter().filter(|s| !covered(s.0, s.1)).collect();
        if spots.is_empty() {
            return Ok(json!({ "filled": [], "note": "No holes without room tone here" }).into());
        }
        // each spot gets the room of the recording next to it
        let mut files: Vec<(MediaRef, Result<(PathBuf, f64), String>)> = Vec::new();
        let mut plan: Vec<(Time, Time, usize, Clip)> = Vec::new();
        for s in &spots {
            let near = parts.iter().min_by_key(|x| (x.from.0 - s.1.0).max(s.0.0 - x.to.0).max(0)).ok_or("No sound in this range")?;
            let i = files.iter().position(|f| f.0.id == near.media.id).unwrap_or_else(|| {
                files.push((near.media.clone(), Err(String::new())));
                files.len() - 1
            });
            plan.push((s.0, s.1, i, near.clip.clone()));
        }
        let count = files.len();
        for (i, f) in files.iter_mut().enumerate() {
            let used: Vec<&sense::Section> = parts.iter().filter(|s| s.media.id == f.0.id).collect();
            let (a, b) = used.iter().fold((f64::MAX, 0f64), |r, s| (r.0.min(s.src.0), r.1.max(s.src.1)));
            // also what was cut away: that is where the pauses are
            let len = f.0.duration.as_secs_f64();
            let (a, b) = ((a - 60.0).max(0.0), if len > 0.0 { (b + 60.0).min(len) } else { b });
            let env = self.cache.source_envelope(&f.0.path, a, b, job, |x| (i as f32 + x) / count as f32)?;
            let longest = plan.iter().filter(|x| x.2 == i).map(|x| (x.1 - x.0).as_secs_f64()).fold(0.0, f64::max);
            // whole steps of 10 s, so that the next call finds the same file
            let secs = ((longest + 3.0) / 10.0).ceil() * 10.0;
            f.1 = sound::quiet_place(&env).map_err(String::from).and_then(|(x, y, _)| {
                let dir = self.generated.clone().or_else(|| f.0.path.parent().map(Path::to_path_buf)).ok_or("No folder for the room tone")?;
                Ok((sound::tone_file(&f.0.path, (a + x, a + y), secs, &dir)?, secs))
            });
        }
        if let Some(e) = files.iter().find_map(|f| f.1.as_ref().err()) {
            return Err(format!("Nothing was changed: {e}"));
        }
        let mut media = Vec::new();
        for f in &files {
            let path = &f.1.as_ref().map_err(String::clone)?.0;
            media.push(match p.media.iter().find(|m| m.path == *path) {
                Some(m) => (m.clone(), false),
                None => (cl_media::probe(path).map_err(|e| e.to_string())?, true),
            });
        }
        let filled: Vec<Value> = plan.iter().map(|s| json!({ "from": ms(s.0), "to": ms(s.1) })).collect();
        self.change(Some(rev), Some("Room tone"), |d, src| {
            for m in media.iter().filter(|m| m.1) {
                d.apply(EditOp::ImportMedia { media: m.0.clone() }, src.clone())?;
            }
            let track = match have {
                Some(t) => t.id,
                None => {
                    let old: Vec<TrackId> = d.project().timeline.tracks.iter().map(|t| t.id).collect();
                    d.apply(EditOp::AddTrack { kind: TrackKind::Audio }, src.clone())?;
                    let Some(t) = d.project().timeline.tracks.iter().map(|t| t.id).find(|t| !old.contains(t)) else { return Err(CoreError::InvalidValue) };
                    d.apply(EditOp::RenameTrack { track: t, name: Some(NAME.into()) }, src.clone())?;
                    t
                }
            };
            let mut ops = Vec::new();
            if replace {
                for c in p.timeline.tracks.iter().filter(|t| t.id == ears).flat_map(|t| &t.clips) {
                    let gains: Vec<(Time, Time, f32)> = plan.iter().filter(|s| s.0 < c.end() && s.1 > c.start).map(|s| (s.0.max(c.start) - c.start, s.1.min(c.end()) - c.start, -90.0)).collect();
                    ops.extend(if gains.is_empty() { None } else { sound::change_volume(c, &gains, false, fade) });
                }
            }
            let mut last = Time::ZERO;
            for (n, (a, b, i, near)) in plan.iter().enumerate() {
                let (m, secs) = (&media[*i].0, files[*i].1.as_ref().map_or(10.0, |f| f.1));
                let start = (*a - fade).max(last);
                let len = *b + fade - start;
                last = start + len;
                let mut c = Clip::new(ClipContent::Media { media: m.id, kind: MediaKind::Audio }, start, len);
                // every spot takes another piece
                c.source_in = Time::from_secs_f64((n as f64 * 1.7) % (secs - len.as_secs_f64()).max(0.01));
                c.volume_db = near.volume_db;
                // the same cleaning as the recording, but nothing that would pull the noise up
                c.audio = AudioFx { normalize: false, compress: 0.0, voice: None, reverb: 0.0, ..near.audio.clone() };
                (c.fade_in, c.fade_out) = (fade, fade);
                ops.push(EditOp::AddClip { track: Some(track), clip: c });
            }
            d.apply(EditOp::Batch { label: String::new(), ops }, src.clone())
        })
        .map_err(|e| e.0)?;
        Ok(json!({ "filled": filled, "track": NAME, "note": "Later cuts take the room tone along. check_cuts listens to the speech track alone, render_preview to everything." }).into())
    }

    fn look_at(&self, a: &Value) -> ToolResult {
        /// Pictures at most, and on one sheet
        const MOST: usize = 48;
        const SHEET: usize = 12;
        self.allowed("pictures")?;
        let p = self.project();
        let media = match opt_id::<MediaId>(a, "media_id")? {
            Some(m) => Some(p.media(m).cloned().ok_or_else(|| ToolErr(format!("Media {m} not found")))?),
            None => None,
        };
        let times: Vec<Time> = match (a.get("times").and_then(Value::as_array), a.get("frames").and_then(Value::as_array)) {
            (Some(_), Some(_)) => return err("Either 'times' or 'frames', not both"),
            (Some(v), None) => v.iter().filter_map(Value::as_f64).map(Time::from_secs_f64).collect(),
            (None, Some(v)) => {
                let fps = match &media {
                    Some(m) => m.fps,
                    None => Some(p.settings.fps),
                };
                let Some(fps) = fps.map(|f| f.as_f64()).filter(|f| *f > 0.0) else { return err("This file has no frame rate, use 'times'") };
                // showing the last frame under a number behind it would mislead
                let (whose, count) = match &media {
                    Some(m) => ("This file", picture::frame_count(m)),
                    None => ("The timeline", p.duration().first_frame_from(p.settings.fps).max(0) as u64),
                };
                if let Some(n) = v.iter().find(|n| n.as_u64().is_none_or(|n| n >= count)) {
                    return err(format!("There is no frame {n}. {whose} has {count} frames, numbered from 0 to {}.", count.saturating_sub(1)));
                }
                v.iter().filter_map(Value::as_u64).map(|n| Time::from_secs_f64(n as f64 / fps)).collect()
            }
            _ => Vec::new(),
        };
        if times.is_empty() || times.len() > MOST {
            return err(format!("'times' (seconds) or 'frames' (numbers): 1 to {MOST}"));
        }
        let lift = match a.get("brighten") {
            None | Some(Value::Null) | Some(Value::Bool(false)) => None,
            Some(Value::Bool(true)) => Some(None),
            Some(v) => match v.as_f64().filter(|f| (1.0..=16.0).contains(f)) {
                Some(f) => Some(Some(f as f32)),
                None => return err("'brighten': true or a factor from 1 to 16"),
            },
        };
        let columns = match times.len() {
            1 => 1,
            2..=4 => 2,
            5..=9 => 3,
            _ => 4,
        };
        let w = if columns == 1 { 1024 } else { picture::MAX_W / columns - 4 };
        // the pictures with their labels → sheets, brightened if asked for
        let answer = move |mut value: Value, mut cells: Vec<(String, image::RgbImage)>| -> Result<Out, String> {
            if let Some(f) = lift {
                let used: Vec<f64> = cells
                    .iter_mut()
                    .map(|(label, pic)| {
                        let f = look::brighten(pic, f);
                        if f > 1.0 {
                            *label += &format!(" (lifted x{f:.1})");
                        }
                        round1(f)
                    })
                    .collect();
                value["brightened"] = json!(used);
                value["note"] = json!("Dark pictures were made lighter for looking only, by the factor in 'brightened' (1 = as it is). The video itself is as dark as before.");
            }
            let images = cells.chunks(SHEET).map(|c| picture::jpeg(&picture::sheet(c, columns)).map(Arc::new)).collect::<Result<Vec<_>, _>>()?;
            if images.len() > 1 {
                value["sheets"] = json!(images.len());
            }
            Ok(Out { value, images, private: Some("pictures") })
        };
        if let Some(m) = media {
            if m.kind == MediaKind::Audio {
                return err("This file has no picture");
            }
            return self.jobs.run("frames", wait_secs(a), move |job| {
                let mut cells = Vec::new();
                for (i, t) in times.iter().enumerate() {
                    if job.cancelled() {
                        return Err("Canceled".into());
                    }
                    job.progress(i as f32 / times.len() as f32);
                    let t = if m.kind == MediaKind::Image { 0.0 } else { t.as_secs_f64().clamp(0.0, m.duration.as_secs_f64().max(0.0)) };
                    cells.push((format!("source {t:.3} s"), picture::source(&m, t, w)?));
                }
                answer(json!({ "source_times": times.iter().map(|t| ms(*t)).collect::<Vec<_>>() }), cells)
            });
        }
        if p.duration() == Time::ZERO {
            return err("The timeline is empty");
        }
        let fonts = self.fonts();
        self.jobs.run("frames", wait_secs(a), move |job| {
            let pics = look::frames(&p, &times, picture::size(&p, w), &fonts, job)?;
            let cells = times.iter().zip(pics).map(|(t, f)| Ok((format!("{:.3} s", t.as_secs_f64()), f?))).collect::<Result<Vec<_>, String>>()?;
            let mut v = json!({ "times": times.iter().map(|t| ms(*t)).collect::<Vec<_>>() });
            for t in &times {
                picture::note_missing(&mut v, &p, &fonts, (*t, *t));
            }
            answer(v, cells)
        })
    }

    fn compare_frames(&self, a: &Value) -> ToolResult {
        let (x, y) = (secs(a, "a")?, secs(a, "b")?);
        let p = self.project();
        let media = match opt_id::<MediaId>(a, "media_id")? {
            Some(m) => Some(p.media(m).cloned().ok_or_else(|| ToolErr(format!("Media {m} not found")))?),
            None => None,
        };
        let end = media.as_ref().map_or(p.duration(), |m| m.duration);
        if media.as_ref().is_some_and(|m| m.kind != MediaKind::Video) {
            return err("This file is no video");
        }
        if [x, y].iter().any(|t| *t < Time::ZERO || *t > end) {
            return err(format!("'a' and 'b' must lie between 0 and {} s", end.as_secs_f64()));
        }
        if end == Time::ZERO {
            return err("The timeline is empty");
        }
        let fonts = self.fonts();
        self.jobs.run("compare", wait_secs(a), move |job| {
            let mut pics = match &media {
                Some(m) => [x, y].iter().map(|t| picture::source(m, t.as_secs_f64(), 320)).collect(),
                None => look::frames(&p, &[x, y], picture::size(&p, 320), &fonts, job)?,
            };
            let (Some(second), Some(first)) = (pics.pop(), pics.pop()) else { return Err("Internal error".into()) };
            let mut v = look::compared_json(&look::compare(&first?, &second?));
            (v["a"], v["b"]) = (json!(ms(x)), json!(ms(y)));
            if media.is_none() {
                picture::note_missing(&mut v, &p, &fonts, (x.min(y), x.max(y)));
            }
            Ok(v.into())
        })
    }

    fn preview(&self, a: &Value) -> ToolResult {
        self.allowed("pictures")?;
        let p = self.project();
        let end = p.duration();
        let (from, to) = (opt_secs(a, "from").unwrap_or(Time::ZERO).max(Time::ZERO), opt_secs(a, "to").unwrap_or(end).min(end));
        if to <= from {
            return err("The range is empty");
        }
        let (fonts, me) = (self.fonts(), self.clone());
        self.jobs.run("preview", wait_secs(a), move |job| {
            let dir = std::env::temp_dir().join("elapse-agent-preview");
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            // the last few stay, older ones would fill the disk
            let mut old: Vec<_> = std::fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
            old.sort();
            for f in old.iter().take(old.len().saturating_sub(4)) {
                let _ = std::fs::remove_file(&f.1);
            }
            let out = dir.join(format!("preview-{}.mp4", &crate::new_token()[..8]));
            let mut s = cl_export::ExportSettings::from_project(&p);
            (s.width, s.height) = picture::size(&p, 854);
            s.quality = cl_export::Quality::Lower;
            s.chapters = false;
            s.range = Some((from, to));
            render(&p, &s, &fonts, &out, job, 0.9)?;
            let n = 12;
            let len = (to - from).as_secs_f64();
            let m = cl_media::probe(&out).map_err(|e| e.to_string())?;
            let mut cells = Vec::new();
            for i in 0..n {
                let t = (i as f64 + 0.5) / n as f64 * len;
                if let Ok(f) = picture::source(&m, t, picture::MAX_W / 4 - 4) {
                    cells.push((format!("{:.2} s", from.as_secs_f64() + t), f));
                }
            }
            let parts = sense::sections(&p, None, from, to);
            let env = me.cache.envelope(&parts, from, to, None)?;
            let peak = env.iter().copied().fold(0.0f32, f32::max);
            let mut value = json!({ "path": out, "from": ms(from), "to": ms(to), "loudest_db": round1(cl_analyze::audio::db(peak).max(-90.0)), "note": "Temporary file, for looking only; export makes the real one" });
            picture::note_missing(&mut value, &p, &fonts, (from, to));
            Ok(Out {
                value,
                images: vec![Arc::new(picture::jpeg(&picture::sheet(&cells, 4))?)], private: Some("pictures"),
            })
        })
    }

    fn export(&self, a: &Value) -> ToolResult {
        use cl_export::{Codec, Format, Quality};
        let out = PathBuf::from(text(a, "path").ok_or_else(|| ToolErr("'path' is missing".into()))?);
        let ext = out.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let Some(format) = Format::ALL.into_iter().find(|f| f.extension() == ext) else {
            return err(format!("Unknown ending '.{ext}': use mp4, mov, mkv, webm, gif, wav, mp3, m4a or flac"));
        };
        if !out.is_absolute() || !out.parent().is_some_and(Path::is_dir) {
            return err("'path' must be an absolute path in an existing folder");
        }
        // the project as a file has it: with an open compound clip still the whole video
        let p = self.lock().project().closed().into_owned();
        let same = |x: &Path| x == out || matches!((x.canonicalize(), out.canonicalize()), (Ok(a), Ok(b)) if a == b);
        if p.media.iter().any(|m| same(&m.path)) {
            return err("This file is part of the project and is never overwritten. Choose another name.");
        }
        if out.exists() && !flag(a, "overwrite", false) {
            return err("The file exists. Choose another name, or pass overwrite:true if the user wants it replaced.");
        }
        let gone: Vec<String> = p.media.iter().filter(|m| p.compound_of(m.id).is_none() && !m.is_local() && p.timelines().flat_map(|t| &t.tracks).flat_map(|t| &t.clips).any(|c| matches!(c.content, ClipContent::Media { media, .. } if media == m.id))).map(|m| m.path.display().to_string()).collect();
        if !gone.is_empty() {
            return err(format!("Files are missing: {}", gone.join(", ")));
        }
        let end = p.duration();
        let (from, to) = (opt_secs(a, "from").unwrap_or(Time::ZERO).max(Time::ZERO), opt_secs(a, "to").unwrap_or(end).min(end));
        if to <= from {
            return err("Nothing to export: the range is empty");
        }
        let mut s = cl_export::ExportSettings::from_project(&p);
        s.format = format;
        if let Some(c) = Codec::for_format(format).first() {
            s.codec = *c;
        }
        if let Some(c) = text(a, "codec") {
            let c2 = match c {
                "h264" => Codec::H264,
                "hevc" => Codec::Hevc,
                "av1" => Codec::Av1,
                "vp9" => Codec::Vp9,
                "prores" => Codec::ProRes,
                _ => return err(format!("Unknown codec '{c}'")),
            };
            if !Codec::for_format(format).contains(&c2) {
                return err(format!("{} does not go into .{ext}", c2.label()));
            }
            s.codec = c2;
        }
        s.quality = match text(a, "quality") {
            None | Some("recommended") => Quality::Recommended,
            Some("lower") => Quality::Lower,
            Some("higher") => Quality::Higher,
            _ => return err("'quality' must be lower, recommended or higher"),
        };
        if let Some(h) = a.get("height").and_then(Value::as_u64) {
            let h = h.clamp(64, 8192) as f64;
            let k = h / s.height.max(1) as f64;
            (s.width, s.height) = (((s.width as f64 * k / 2.0).round() as u32 * 2).max(16), (h / 2.0).round() as u32 * 2);
        }
        s.loudness = num(a, "loudness").map(|l| l.clamp(-40.0, -5.0) as f32);
        s.range = (from > Time::ZERO || to < end).then_some((from, to));
        let fonts = self.fonts();
        self.jobs.run("export", wait_secs(a), move |job| {
            let pictures = !s.format.audio_only();
            render(&p, &s, &fonts, &out, job, if pictures { 0.93 } else { 1.0 })?;
            let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
            let m = cl_media::probe(&out).map_err(|e| format!("The file was written but can't be read back: {e}"))?;
            let mut v = json!({ "path": out, "megabytes": round1(size as f32 / 1e6), "duration": m.duration.as_secs_f64(), "width": m.width, "height": m.height, "has_audio": m.has_audio });
            if pictures {
                picture::note_missing(&mut v, &p, &fonts, (from, to));
                // looked for in the finished file: only decoding it small costs a fraction of the
                // export, a pass of its own before it would read and compose everything twice
                let fps = m.fps.map(|f| f.as_f64()).filter(|f| *f > 0.0);
                look::check_export(&mut v, &out, fps, (from, to), look::CHECK_LIMIT, &job.cancel, &mut |x| job.progress(0.93 + 0.07 * x));
            }
            Ok(v.into())
        })
    }
}

/// Where everything lies: two projects with the same layout share all times.
fn layout(p: &Project) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    for t in &p.timeline.tracks {
        t.id.hash(&mut h);
        for c in &t.clips {
            (c.id, c.start, c.duration, c.source_in).hash(&mut h);
        }
    }
    h.finish()
}

fn expected(a: &Value) -> Option<u64> {
    a.get("expected_revision").and_then(Value::as_u64)
}
fn job_id(a: &Value) -> Result<u64, ToolErr> {
    a.get("job_id").and_then(Value::as_u64).ok_or_else(|| ToolErr("'job_id' is missing".into()))
}
fn wait_secs(a: &Value) -> f64 {
    num(a, "wait").unwrap_or(20.0).clamp(0.0, MAX_WAIT)
}

fn contains_font(op: &EditOp) -> bool {
    match op {
        EditOp::AddProjectFont { .. } => true,
        EditOp::Batch { ops, .. } => ops.iter().any(contains_font),
        _ => false,
    }
}

fn text_style(style: &mut TextStyle, a: &Value) -> Result<(), ToolErr> {
    if let Some(f) = text(a, "font_family") {
        style.font_family = Some(f.to_string());
    }
    if let Some(s) = num(a, "size") {
        // like inspector/import: 0, negative or huge sizes mess up rendering
        style.size = (s as f32).clamp(8.0, 600.0);
    }
    if let Some(c) = text(a, "color") {
        let hex = c.trim_start_matches('#');
        let n = (hex.len() == 6).then(|| u32::from_str_radix(hex, 16).ok()).flatten().ok_or_else(|| ToolErr(format!("'color': '{c}' is not #rrggbb")))?;
        style.color = [(n >> 16) as u8, (n >> 8) as u8, n as u8, 255];
    }
    Ok(())
}

/// Who speaks how long and how loud, and the turns as far as they fit into one answer
fn speakers(speech: &[sound::Speech], loud: &[(usize, Option<f32>)]) -> Value {
    let list: Vec<Value> = {
        let mut ids: Vec<usize> = speech.iter().map(|s| s.who).collect();
        ids.sort_unstable();
        ids.dedup();
        ids.iter()
            .map(|w| {
                let mine = speech.iter().filter(|s| s.who == *w);
                let talk = mine.clone().fold(Time::ZERO, |t, s| t + (s.to - s.from));
                json!({ "speaker": sound::name(*w), "talk_seconds": ms(talk), "turns": mine.clone().count(), "first_at": mine.clone().next().map(|s| ms(s.from)), "lufs": loud.iter().find(|l| l.0 == *w).and_then(|l| l.1).map(round1) })
            })
            .collect()
    };
    let mut over: Vec<Value> = Vec::new();
    for (i, a) in speech.iter().enumerate() {
        for b in speech[i + 1..].iter().take_while(|b| b.from < a.to).filter(|b| b.who != a.who) {
            let to = a.to.min(b.to);
            if (to - b.from).0 >= 300_000 {
                over.push(json!([ms(b.from), ms(to)]));
            }
        }
    }
    over.truncate(100);
    const MOST: usize = 600;
    let mut v = json!({
        "speakers": list,
        "turns": speech.iter().take(MOST).map(|s| json!([ms(s.from), ms(s.to), sound::name(s.who)])).collect::<Vec<_>>(),
        "columns": ["from", "to", "speaker"],
        "over_each_other": over,
        "note": "The names count per recording: the same person in two files has two. Also within one recording a person can appear under two names, e.g. after a change of distance or room: compare what they say before you rely on it. level_speakers treats both the same."
    });
    if let Some(n) = speech.get(MOST) {
        v["next_from"] = json!(ms(n.from));
    }
    v
}

/// Lines (or words) as far as they fit into one answer
fn transcript(words: &[sense::Spoken], speech: &[sound::Speech], single: bool, exact: bool) -> Value {
    let mut out = Vec::new();
    let mut len = 0;
    let mut next = None;
    for (who, l) in sense::lines(words, speech) {
        let (a, b) = (l[0].from, l[l.len() - 1].to);
        let mut v = Map::new();
        v.insert("from".into(), json!(ms(a)));
        v.insert("to".into(), json!(ms(b)));
        if let Some(w) = who {
            v.insert("speaker".into(), json!(sound::name(w)));
        }
        if single {
            v.insert("words".into(), json!(l.iter().map(|w| json!([ms(w.from), ms(w.to), w.text])).collect::<Vec<_>>()));
        } else {
            v.insert("text".into(), json!(l.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")));
        }
        if l.iter().any(|w| w.cut) {
            v.insert("cut_word".into(), json!(true));
        }
        let v = Value::Object(v);
        len += v.to_string().len();
        if len > MAX_TEXT && !out.is_empty() {
            next = Some(ms(a));
            break;
        }
        out.push(v);
    }
    let mut v = json!({ "lines": out });
    if !exact {
        v["note"] = json!("Only the times of whole lines are known (Whisper). With the model \"Parakeet\" every word gets its time.");
    }
    if let Some(n) = next {
        v["next_from"] = json!(n);
    }
    v
}

/// Frames of the finished edit as one sheet; three at a time, each one is its own small render
fn stills(p: &Project, times: &[Time], w: u32, columns: u32, fonts: &picture::Fonts, job: &Job) -> Result<Option<Arc<Vec<u8>>>, String> {
    if times.is_empty() {
        return Ok(None);
    }
    let wh = picture::size(p, w);
    let mut cells = Vec::new();
    for (i, group) in times.chunks(3).enumerate() {
        if job.cancelled() {
            return Err("Canceled".into());
        }
        job.progress(i as f32 * 3.0 / times.len() as f32);
        let r: Vec<Result<_, String>> = std::thread::scope(|s| {
            let h: Vec<_> = group.iter().map(|t| s.spawn(move || picture::finished(p, *t, wh, fonts, &job.cancel))).collect();
            h.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("Internal error".into()))).collect()
        });
        for (t, f) in group.iter().zip(r) {
            cells.push((format!("{:.3} s", t.as_secs_f64()), f?));
        }
    }
    Ok(Some(Arc::new(picture::jpeg(&picture::sheet(&cells, columns))?)))
}

pub(crate) fn render(p: &Project, s: &cl_export::ExportSettings, fonts: &picture::Fonts, out: &Path, job: &Job, share: f32) -> Result<(), String> {
    let r = picture::resolver(fonts);
    cl_export::render_missing_compounds(p, &r, &job.cancel, s.range).map_err(|e| e.to_string())?;
    let j = cl_export::build(p, s, &r, out).map_err(|e| e.to_string())?;
    cl_export::run(&j, job.cancel.clone(), |f| job.progress(f * share)).map_err(|e| e.to_string())
}
