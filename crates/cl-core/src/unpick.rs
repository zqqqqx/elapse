//! Take one step out of the history although others came after it: when the user and an agent edit
//! at the same time, each takes back their own steps only.
//!
//! A step is known by the project before and after it. What it changed is changed back in the
//! present project; whatever a later step changed again is left alone, and the call fails instead
//! of guessing.

use crate::model::*;
use crate::{ClipId, MediaId, Time, TrackId};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};

/// `now` without what changed from `before` to `after`; `None`: a later step touched the same.
/// `since`: the states between `after` and `now`, oldest first.
pub(crate) fn without(before: &Project, after: &Project, now: &Project, since: &[&Project]) -> Option<Project> {
    let mut p = now.clone();
    p.name = pick(&before.name, &after.name, &now.name)?;
    p.project_fonts = pick(&before.project_fonts, &after.project_fonts, &now.project_fonts)?;
    p.settings = fields(&before.settings, &after.settings, &now.settings)?;
    p.sequences = pick(&before.sequences, &after.sequences, &now.sequences)?;
    p.open = pick(&before.open, &after.open, &now.open)?;
    p.timeline.markers = pick(&before.timeline.markers, &after.timeline.markers, &now.timeline.markers)?;
    tracks(&before.timeline, &after.timeline, &mut p.timeline)?;
    clips(&before.timeline, &after.timeline, &mut p.timeline, now.settings.main_track_magnet)?;
    // a track the step made goes with it, unless something else lies on it by now
    p.timeline.tracks.retain(|t| !t.clips.is_empty() || has(&before.timeline, t.id) || !has(&after.timeline, t.id));
    media(before, after, &mut p, since)?;
    for i in 0..p.timeline.tracks.len() {
        crate::ops::after_change(&mut p, i);
        let c = &p.timeline.tracks[i].clips;
        if c.first().is_some_and(|c| c.start < Time::ZERO) || c.windows(2).any(|w| w[1].start.0 < w[0].end().0 - 1) {
            return None;
        }
    }
    if !p.sequences.is_empty() {
        p.refresh_compounds();
    }
    Some(p)
}

fn has(tl: &Timeline, t: TrackId) -> bool {
    tl.tracks.iter().any(|x| x.id == t)
}

/// One value: back, unless changed again
fn pick<T: PartialEq + Clone>(before: &T, after: &T, now: &T) -> Option<T> {
    if before == after {
        return Some(now.clone());
    }
    (now == after || now == before).then(|| before.clone())
}

fn object<T: Serialize>(v: &T) -> Option<Map<String, Value>> {
    match serde_json::to_value(v).ok()? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

/// The same for each field of a struct
fn fields<T: Serialize + DeserializeOwned + PartialEq + Clone>(before: &T, after: &T, now: &T) -> Option<T> {
    if before == after {
        return Some(now.clone());
    }
    let (b, a, mut n) = (object(before)?, object(after)?, object(now)?);
    let keys: std::collections::BTreeSet<&String> = b.keys().chain(a.keys()).collect();
    for k in keys {
        if b.get(k) == a.get(k) {
            continue;
        }
        if n.get(k) != a.get(k) && n.get(k) != b.get(k) {
            return None;
        }
        match b.get(k) {
            Some(v) => n.insert(k.clone(), v.clone()),
            // fields with their default value are not written
            None => n.remove(k),
        };
    }
    serde_json::from_value(Value::Object(n)).ok()
}

/// The tracks themselves, without their clips
fn tracks(before: &Timeline, after: &Timeline, now: &mut Timeline) -> Option<()> {
    let bare = |t: &Track| Track { clips: Vec::new(), ..t.clone() };
    let order = |tl: &Timeline, other: &Timeline| tl.tracks.iter().map(|t| t.id).filter(|t| has(other, *t)).collect::<Vec<_>>();
    // the order of tracks changed: only if nobody else changed them
    if order(before, after) != order(after, before) {
        if order(now, after) != order(after, now) {
            return None;
        }
        now.tracks.sort_by_key(|t| before.tracks.iter().position(|b| b.id == t.id).unwrap_or(usize::MAX));
    }
    for (i, b) in before.tracks.iter().enumerate() {
        let a = after.tracks.iter().find(|t| t.id == b.id);
        let n = now.tracks.iter_mut().find(|t| t.id == b.id);
        match (a, n) {
            (Some(a), Some(n)) => {
                let clips = std::mem::take(&mut n.clips);
                *n = Track { clips, ..fields(&bare(b), &bare(a), n)? };
            }
            (None, None) => now.tracks.insert(i.min(now.tracks.len()), bare(b)),
            // deleted later, or still there although the step deleted it
            _ => {}
        }
    }
    Some(())
}

type Place<'a> = HashMap<ClipId, (TrackId, &'a Clip)>;

fn places(tl: &Timeline) -> Place<'_> {
    tl.tracks.iter().flat_map(|t| t.clips.iter().map(|c| (c.id, (t.id, c)))).collect()
}

fn same_but_start(a: &Clip, b: &Clip) -> bool {
    Clip { start: b.start, ..a.clone() } == *b
}

/// Clips whose place in the order of a track changed between `x` and `y`; where two swapped, both
fn reordered(x: &Timeline, y: &Timeline, t: TrackId) -> HashSet<ClipId> {
    let ids = |tl: &Timeline| -> Vec<ClipId> { tl.tracks.iter().filter(|k| k.id == t).flat_map(|k| k.clips.iter().map(|c| c.id)).collect() };
    let (a, b) = (ids(x), ids(y));
    let at: HashMap<ClipId, usize> = b.iter().enumerate().map(|(i, c)| (*c, i)).collect();
    let v: Vec<(ClipId, usize)> = a.iter().filter_map(|c| Some((*c, *at.get(c)?))).collect();
    if v.windows(2).all(|w| w[0].1 < w[1].1) {
        return HashSet::new();
    }
    // the longest run that kept its order stands still, the rest moved
    let run = |later: bool| -> HashSet<ClipId> {
        let mut len = vec![1usize; v.len()];
        let mut prev = vec![usize::MAX; v.len()];
        for i in 0..v.len() {
            for j in 0..i {
                if v[j].1 < v[i].1 && (len[j] + 1 > len[i] || later && len[j] + 1 == len[i]) {
                    (len[i], prev[i]) = (len[j] + 1, j);
                }
            }
        }
        let best = len.iter().max().copied().unwrap_or(0);
        let mut i = if later { len.iter().rposition(|l| *l == best) } else { len.iter().position(|l| *l == best) }.unwrap_or(usize::MAX);
        let mut still = HashSet::new();
        while i != usize::MAX {
            still.insert(v[i].0);
            i = prev[i];
        }
        v.iter().map(|c| c.0).filter(|c| !still.contains(c)).collect()
    };
    &run(false) | &run(true)
}

fn clips(before: &Timeline, after: &Timeline, now: &mut Timeline, magnet: bool) -> Option<()> {
    let old = now.clone();
    let (b, a, n) = (places(before), places(after), places(&old));
    // how far later steps moved what is around `c`
    let shift = |t: TrackId, c: &Clip| -> Time {
        let list = before.tracks.iter().find(|x| x.id == t).map(|x| &x.clips[..]).unwrap_or(&[]);
        let moved = |x: &&Clip| Some(n.get(&x.id)?.1.start - a.get(&x.id)?.1.start);
        list.iter().filter(|x| x.start > c.start).find_map(|x| moved(&x)).or_else(|| list.iter().rev().filter(|x| x.start < c.start).find_map(|x| moved(&x))).unwrap_or(Time::ZERO)
    };
    let take = |now: &mut Timeline, c: ClipId| now.tracks.iter_mut().for_each(|t| t.clips.retain(|x| x.id != c));
    let put = |now: &mut Timeline, t: TrackId, c: Clip| now.tracks.iter_mut().find(|x| x.id == t).map(|x| x.clips.push(c));
    // clips that came later move along with what this step had moved
    let delta = |c: &Clip| Some(b.get(&c.id)?.1.start - a.get(&c.id)?.1.start);
    let mut deltas: HashMap<Time, usize> = HashMap::new();
    a.values().filter_map(|(_, c)| delta(c)).for_each(|d| *deltas.entry(d).or_default() += 1);
    for t in &mut now.tracks {
        let known: Vec<(Time, Time)> = t.clips.iter().filter_map(|c| Some((c.start, delta(c)?))).collect();
        for c in t.clips.iter_mut().filter(|c| !a.contains_key(&c.id) && !b.contains_key(&c.id)) {
            let left = known.iter().rev().find(|k| k.0 <= c.start).map(|k| k.1);
            let right = known.iter().find(|k| k.0 > c.start).map(|k| k.1);
            let by = left.or(right).unwrap_or(Time::ZERO);
            // off the main track only when everything there moved, not for one clip moved alone
            if t.main || (left.is_none() || right.is_none() || left == right) && deltas.get(&by).is_some_and(|n| *n > 1) {
                c.start = c.start + by;
            }
        }
    }
    // which clips did the step itself move, and which only made way?
    let main = before.tracks.iter().find(|t| t.main);
    let on_order = |t: TrackId| magnet && main.is_some_and(|m| m.id == t);
    let (turned, turned_again) = main.filter(|_| magnet).map(|m| (reordered(before, after, m.id), reordered(after, &old, m.id))).unwrap_or_default();
    let place = |tl: &Timeline| tl.tracks.iter().filter(|t| t.main).flat_map(|t| t.clips.iter().map(|c| (c.id, c.start, c.duration))).collect::<Vec<_>>();
    let main_same = place(before) == place(after);
    // did a later step move everything around it by the same, too?
    let with_others = |id: &ClipId, by: Time| n.iter().any(|(o, (_, c))| o != id && b.get(o).is_some_and(|x| a.get(o) == Some(x) && c.start - x.1.start == by));
    for (id, (track, was)) in &b {
        let Some((to, is)) = a.get(id) else {
            // the step deleted it
            if n.contains_key(id) {
                return None;
            }
            put(now, *track, Clip { start: was.start + shift(*track, was), ..(*was).clone() })?;
            continue;
        };
        if to == track && was == is {
            continue;
        }
        let only_moved = to == track && same_but_start(was, is);
        let Some((on, cur)) = n.get(id) else {
            // deleted later: nothing left to move back, but parts of it may be somewhere else
            if only_moved && !n.iter().any(|x| !a.contains_key(x.0) && piece_of(x.1 .1, is)) {
                continue;
            }
            return None;
        };
        // moved by both: there is no place that is right for both
        let by = cur.start - is.start;
        let again = if on_order(*track) && to == track { turned.contains(id) && turned_again.contains(id) } else { (to != track || only_moved && main_same) && by != Time::ZERO && !with_others(id, by) };
        if again {
            return None;
        }
        let timing = |c: &Clip| (c.duration, c.source_in, c.speed);
        if timing(was) != timing(is) && timing(cur) != timing(is) {
            return None;
        }
        let at = |c: &Clip| Clip { start: Time::ZERO, ..c.clone() };
        let mut c = fields(&at(was), &at(is), &at(cur))?;
        c.start = cur.start + (was.start - is.start);
        let target = if to == track { on } else if on == to { track } else { return None };
        take(now, *id);
        put(now, *target, c)?;
        if only_moved {
            continue;
        }
        // pieces a later cut made of it carry the same settings
        for (pid, (pt, piece)) in n.iter().filter(|x| !a.contains_key(x.0) && !b.contains_key(x.0) && (piece_of(x.1 .1, is) || later_part(x.1 .1, cur, is))) {
            if timing(was) != timing(is) {
                return None;
            }
            let mut c = fields(&at(was), &at(is), &at(piece))?;
            c.start = now.tracks.iter().flat_map(|t| &t.clips).find(|x| x.id == *pid)?.start;
            take(now, *pid);
            put(now, if pt == to { *track } else { *pt }, c)?;
        }
    }
    for (id, (track, is)) in a.iter().filter(|x| !b.contains_key(x.0)) {
        // the step added it; a later step may only have moved it along
        match n.get(id) {
            Some((on, cur)) if on == track && same_but_start(cur, is) => take(now, *id),
            Some(_) => return None,
            None if n.iter().any(|x| !a.contains_key(x.0) && piece_of(x.1 .1, is)) => return None,
            // the other half of a cut is gone: joining would bring back what a later step deleted
            None if b.iter().any(|(o, (_, w))| {
                let left = a.get(o);
                (piece_of(is, w) || w.content == is.content && left.is_some_and(|l| (l.1.end() - is.start).0.abs() <= 1)) && left.is_none_or(|l| l.1.duration != w.duration)
            }) =>
            {
                return None
            }
            None => {}
        }
    }
    now.tracks.iter_mut().for_each(|t| t.clips.sort_by_key(|c| c.start));
    Some(())
}

/// The same for texts, effects and pictures, which have no place in a file: cut off `cur`, which was `c`
fn later_part(p: &Clip, cur: &Clip, c: &Clip) -> bool {
    p.content == c.content && !matches!(p.content, ClipContent::Media { .. }) && p.start >= cur.start && p.end().0 <= (cur.start + c.duration).0 + 1
}

/// Does `p` play a part of what `c` plays?
fn piece_of(p: &Clip, c: &Clip) -> bool {
    let end = |c: &Clip| c.source_in + c.source_span();
    p.content == c.content && matches!(p.content, ClipContent::Media { .. }) && p.source_in.0 >= c.source_in.0 - 1 && end(p).0 <= end(c).0 + 1
}

fn media(before: &Project, after: &Project, now: &mut Project, since: &[&Project]) -> Option<()> {
    let find = |p: &Project, m: MediaId| p.media.iter().find(|x| x.id == m).cloned();
    for m in &after.media {
        match find(before, m.id) {
            None => {
                let used = now.timelines().flat_map(|t| &t.tracks).flat_map(|t| &t.clips).any(|c| matches!(c.content, ClipContent::Media { media, .. } if media == m.id));
                if !used {
                    now.media.retain(|x| x.id != m.id);
                }
            }
            Some(b) if b != *m => {
                let i = now.media.iter().position(|x| x.id == m.id)?;
                now.media[i] = pick(&b, m, &now.media[i])?;
            }
            _ => {}
        }
    }
    for (i, m) in before.media.iter().enumerate() {
        if find(after, m.id).is_none() && find(now, m.id).is_none() {
            now.media.insert(i.min(now.media.len()), m.clone());
        }
    }
    // a clip that comes back needs its file, which a later step may have taken out as unused: as it
    // was last (perhaps relinked since), at its old place in the list
    let mut missing = now.used_media();
    now.media.iter().for_each(|m| {
        missing.remove(&m.id);
    });
    let mut back: Vec<(usize, MediaRef)> = Vec::new();
    for p in since.iter().rev().copied().chain([after, before]) {
        back.extend(p.media.iter().enumerate().filter(|(_, m)| missing.remove(&m.id)).map(|(i, m)| (i, m.clone())));
    }
    back.sort_by_key(|x| x.0);
    for (i, m) in back {
        now.media.insert(i.min(now.media.len()), m);
    }
    Some(())
}
