//! Look over cuts after the fact: words cut in half, clicks, jumps in loudness or background noise,
//! holes in the room sound, gaps, flash frames.

use crate::sense::Cache;
use crate::sound::Rendered;
use cl_core::*;
use serde_json::{json, Value};

/// Places where a clip of `track` starts or ends (without start and end of the track)
pub fn cut_points(t: &Track) -> Vec<Time> {
    let end = t.end();
    let mut v: Vec<Time> = t.clips.iter().flat_map(|c| [c.start, c.end()]).filter(|x| *x > Time::ZERO && *x < end).collect();
    v.sort();
    // one µs apart is the same cut
    v.dedup_by(|a, b| (*a - *b).0.abs() <= 1);
    v
}

/// Problems at each cut: heard in the finished sound of the track, words only as far as they are known.
pub fn check(p: &Project, track: TrackId, cuts: &[Time], mut heard: Option<&mut Rendered>, words: &Cache) -> std::result::Result<Vec<Value>, String> {
    let Some(t) = p.timeline.tracks.iter().find(|t| t.id == track) else { return Err("Track not found".into()) };
    let fps = p.settings.fps.as_f64();
    let mut out = Vec::new();
    for &at in cuts {
        let mut problems: Vec<String> = Vec::new();
        let left = t.clips.iter().find(|c| (c.end() - at).0.abs() <= 1);
        let right = t.clips.iter().find(|c| (c.start - at).0.abs() <= 1);
        if left.is_none() || right.is_none() {
            if !t.clips.iter().any(|c| c.start < at && at < c.end()) {
                problems.push(if t.main { "gap: the main track shows black here" } else { "gap on this track" }.into());
            }
        }
        for (c, side) in [(left, "before"), (right, "after")] {
            if let Some(c) = c.filter(|c| c.duration.as_secs_f64() * fps < 6.0) {
                problems.push(format!("flash: the clip {side} the cut is only {} frames long", (c.duration.as_secs_f64() * fps).round()));
            }
        }
        let continuous = matches!((left, right), (Some(l), Some(r)) if same_take(l, r));
        if !continuous {
            if let Some(h) = heard.as_deref_mut().filter(|_| left.is_some() || right.is_some()) {
                // a long crossfade out and in is all that can be done about different background noise
                let soft = left.map_or(0, |c| c.fade_out.0) + right.map_or(0, |c| c.fade_in.0) >= 180_000;
                problems.extend(h.listen(at)?.into_iter().filter(|p| !(soft && p.starts_with("the background noise"))));
            }
            for (c, src_at, what) in [(left, left.map(|c| c.source_time(at)), "ends"), (right, right.map(|c| c.source_time(at)), "starts")] {
                let (Some(c), Some(s)) = (c, src_at) else { continue };
                if let Some(w) = words.word_at(p, c, s.as_secs_f64()) {
                    problems.push(format!("the clip {what} inside the word \"{w}\""));
                }
            }
        }
        let mut v = json!({ "at": at.as_secs_f64(), "ok": problems.is_empty() });
        if !problems.is_empty() {
            v["problems"] = json!(problems);
        }
        if continuous {
            v["note"] = json!("same take continues: not audible or visible as a cut");
        }
        if let (Some(l), Some(r)) = (left, right) {
            v["left_clip"] = json!(l.id.to_string());
            v["right_clip"] = json!(r.id.to_string());
        }
        out.push(v);
    }
    Ok(out)
}

/// `r` continues exactly where `l` stops
pub(crate) fn same_take(l: &Clip, r: &Clip) -> bool {
    let id = |c: &Clip| match c.content {
        ClipContent::Media { media, .. } => Some(media),
        _ => None,
    };
    id(l).is_some() && id(l) == id(r) && !l.fx.reverse && !r.fx.reverse && l.speed == r.speed && (l.source_in + l.source_span() - r.source_in).0.abs() <= 1000
}
