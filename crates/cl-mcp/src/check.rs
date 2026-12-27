//! Look over cuts after the fact: words cut in half, clicks, jumps in loudness or background noise,
//! holes in the room sound, gaps, flash frames.

use crate::sense::Cache;
use crate::sound::Rendered;
use cl_core::*;
use serde_json::{json, Value};

/// Kinds of findings, the most serious first, each with what it means and what helps
pub const KINDS: [(&str, &str); 7] = [
    ("gap", "nothing is on the track here (on the main track: black)"),
    ("word", "a clip starts or ends inside a word: trim_clip out of it"),
    ("click", "a click is heard: set_clip with fade_in and fade_out of 0.01–0.03"),
    ("room_sound", "the room sound stops, dead silence: fill_room_tone"),
    ("loudness", "it goes on louder or quieter: level_speakers, or volume_db"),
    ("noise", "the background noise jumps: set_clip with fade_out 0.12 on the left and fade_in 0.12 on the right clip"),
    ("flash", "clips shorter than 6 frames flicker: remove or lengthen them, unless they are meant to be this fast"),
];

/// Cuts described one by one, and places listed per kind: more would only fill the client's context
const MOST_CUTS: usize = 20;
const MOST_PLACES: usize = 40;

/// Places where a clip of `track` starts or ends (without start and end of the track)
pub fn cut_points(t: &Track) -> Vec<Time> {
    let end = t.end();
    let mut v: Vec<Time> = t.clips.iter().flat_map(|c| [c.start, c.end()]).filter(|x| *x > Time::ZERO && *x < end).collect();
    v.sort();
    // one µs apart is the same cut
    v.dedup_by(|a, b| (*a - *b).0.abs() <= 1);
    v
}

/// The kinds a client does not want to hear about
pub fn ignored(v: Option<&Value>) -> std::result::Result<Vec<&'static str>, String> {
    let list = match v {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(l)) => l.iter().collect(),
        Some(one) => vec![one],
    };
    list.into_iter()
        .map(|k| {
            KINDS.iter().map(|x| x.0).find(|x| k.as_str() == Some(x)).ok_or_else(|| {
                format!("'ignore': {k} is not a kind of finding. There are: {}", KINDS.map(|x| x.0).join(", "))
            })
        })
        .collect()
}

/// Is any of the kinds wanted that need the finished sound?
pub fn listens(ignore: &[&str]) -> bool {
    ["click", "room_sound", "loudness", "noise"].iter().any(|k| !ignore.contains(k))
}

struct Finding {
    kind: &'static str,
    /// Which cut it is, or which clip of the track: neighbours follow each other
    nth: usize,
    from: Time,
    to: Time,
}

/// Problems at each cut: heard in the finished sound of the track, words only as far as they are
/// known. Equal findings come together, once with all their times.
pub fn check(p: &Project, track: TrackId, cuts: &[Time], mut heard: Option<&mut Rendered>, words: &Cache, ignore: &[&str]) -> std::result::Result<Value, String> {
    let Some(t) = p.timeline.tracks.iter().find(|t| t.id == track) else { return Err("Track not found".into()) };
    let fps = p.settings.fps.as_f64();
    let same = |a: Time, b: Time| (a - b).0.abs() <= 1;
    let wanted = |k: &str| !ignore.contains(&k);
    let short = |c: &Clip| wanted("flash") && c.duration.as_secs_f64() * fps < 6.0;
    let mut found: Vec<Finding> = Vec::new();
    let mut list = Vec::new();
    let mut bad = 0;
    for (nth, &at) in cuts.iter().enumerate() {
        let mut problems: Vec<(&'static str, String)> = Vec::new();
        let left = t.clips.iter().find(|c| same(c.end(), at));
        let right = t.clips.iter().find(|c| same(c.start, at));
        if (left.is_none() || right.is_none()) && wanted("gap") && !t.clips.iter().any(|c| c.start < at && at < c.end()) {
            let from = t.clips.iter().map(|c| c.end()).filter(|e| e.0 <= at.0 + 1).max().unwrap_or(Time::ZERO);
            let to = t.clips.iter().map(|c| c.start).filter(|s| s.0 >= at.0 - 1).min().unwrap_or(at);
            // both ends of a gap are cuts: it counts at the first one
            if left.is_some() || !cuts.iter().any(|c| same(*c, from)) {
                problems.push(("gap", format!("gap of {:.3} s{}", (to - from).as_secs_f64(), if t.main { ": the main track shows black here" } else { "" })));
                found.push(Finding { kind: "gap", nth, from, to });
            }
        }
        let continuous = matches!((left, right), (Some(l), Some(r)) if same_take(l, r));
        if !continuous {
            if let Some(h) = heard.as_deref_mut().filter(|_| left.is_some() || right.is_some()) {
                // a long crossfade out and in is all that can be done about different background noise
                let soft = left.map_or(0, |c| c.fade_out.0) + right.map_or(0, |c| c.fade_in.0) >= 180_000;
                problems.extend(h.listen(at)?.into_iter().filter(|p| wanted(p.0) && !(soft && p.0 == "noise")));
            }
            for (c, src_at, what) in [(left, left.map(|c| c.source_time(at)), "ends"), (right, right.map(|c| c.source_time(at)), "starts")] {
                let (Some(c), Some(s), true) = (c, src_at, wanted("word")) else { continue };
                if let Some(w) = words.word_at(p, c, s.as_secs_f64()) {
                    problems.push(("word", format!("the clip {what} inside the word \"{w}\"")));
                }
            }
        }
        bad += (!problems.is_empty() || left.into_iter().chain(right).any(short)) as usize;
        for (i, (kind, _)) in problems.iter().enumerate() {
            // a word on both sides is still one place
            if *kind != "gap" && !problems[..i].iter().any(|x| x.0 == *kind) {
                found.push(Finding { kind: *kind, nth, from: at, to: at });
            }
        }
        if !problems.is_empty() {
            let rank = |kind: &str| KINDS.iter().position(|k| k.0 == kind);
            problems.sort_by_key(|x| rank(x.0));
            let worst = rank(problems[0].0);
            let mut v = json!({ "at": at.as_secs_f64(), "ok": false, "problems": problems.into_iter().map(|x| x.1).collect::<Vec<_>>() });
            for (k, c) in [("left_clip", left), ("right_clip", right)] {
                if let Some(c) = c {
                    v[k] = json!(c.id.to_string());
                }
            }
            list.push((worst, nth, v));
        }
    }
    // by clip, not by cut: a short clip lies at two of them
    for (nth, c) in t.clips.iter().enumerate().filter(|(_, c)| short(c)) {
        if cuts.iter().any(|x| same(*x, c.start) || same(*x, c.end())) {
            found.push(Finding { kind: "flash", nth, from: c.start, to: c.end() });
        }
    }
    let findings: Vec<Value> = KINDS
        .iter()
        .filter_map(|(kind, means)| {
            let l: Vec<&Finding> = found.iter().filter(|f| f.kind == *kind).collect();
            (!l.is_empty()).then(|| {
                let mut v = json!({ "kind": kind, "count": l.len(), "problem": means });
                let mut at = places(&l);
                if at.len() > MOST_PLACES {
                    v["more_places"] = json!(at.len() - MOST_PLACES);
                    at.truncate(MOST_PLACES);
                }
                v["at"] = json!(at);
                v
            })
        })
        .collect();
    let mut v = json!({ "checked": cuts.len(), "with_problems": bad, "findings": findings });
    if list.len() > MOST_CUTS {
        v["cuts_left_out"] = json!(list.len() - MOST_CUTS);
        // the serious ones stay, shown in the order of time again
        list.sort_by_key(|x| (x.0, x.1));
        list.truncate(MOST_CUTS);
        list.sort_by_key(|x| x.1);
    }
    v["cuts"] = list.into_iter().map(|x| x.2).collect();
    if !ignore.is_empty() {
        v["ignored"] = json!(ignore);
    }
    Ok(v)
}

/// Times of equal findings: single ones as a number, three and more in a row as one range, gaps
/// always with both ends
fn places(l: &[&Finding]) -> Vec<Value> {
    let ms = |t: Time| (t.as_secs_f64() * 1000.0).round() / 1000.0;
    let mut out = Vec::new();
    let mut i = 0;
    while i < l.len() {
        let mut n = 1;
        while l[i].kind != "gap" && i + n < l.len() && l[i + n].nth == l[i].nth + n {
            n += 1;
        }
        if l[i].kind == "gap" {
            out.push(json!({ "from": ms(l[i].from), "to": ms(l[i].to) }));
        } else if n >= 3 {
            out.push(json!({ "from": ms(l[i].from), "to": ms(l[i + n - 1].to), "count": n }));
        } else {
            out.extend(l[i..i + n].iter().map(|f| json!(ms(f.from))));
        }
        i += n;
    }
    out
}

/// `r` continues exactly where `l` stops
pub(crate) fn same_take(l: &Clip, r: &Clip) -> bool {
    let id = |c: &Clip| match c.content {
        ClipContent::Media { media, .. } => Some(media),
        _ => None,
    };
    id(l).is_some() && id(l) == id(r) && !l.fx.reverse && !r.fx.reverse && l.speed == r.speed && (l.source_in + l.source_span() - r.source_in).0.abs() <= 1000
}
