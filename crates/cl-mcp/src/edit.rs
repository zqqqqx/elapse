//! Cutting whole ranges: where exactly a cut falls (frame, word, pause) and the ops that make it.

use crate::sense::{self, Spoken};
use cl_analyze::audio::{db, ENV_RATE};
use cl_core::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Snap {
    /// Only onto frames
    Frame,
    /// Out of words, `pad` away from them
    Word,
    /// Onto the quietest spot close by
    Pause,
}

/// How far `Snap::Pause` looks to each side
const NEAR: f64 = 0.25;
/// This far below the loudest value counts as quiet
pub const QUIET_DB: f32 = -32.0;

/// Move `t` out of words; between two words it keeps `pad` to both, or the middle if there is less room.
pub fn snap_word(t: Time, words: &[Spoken], pad: Time) -> Time {
    // out of the word it is in, to the closer edge
    let (mut before, mut after) = (None::<Time>, None::<Time>);
    let inside = words.iter().find(|w| w.from < t && t < w.to);
    let left = inside.is_none_or(|w| t - w.from > w.to - t); // the word stays left of the cut
    for w in words {
        let is_left = match inside {
            Some(i) if i == w => left,
            _ => (w.from + w.to).0 / 2 < t.0,
        };
        if is_left {
            before = Some(before.map_or(w.to, |b| b.max(w.to)));
        } else {
            after = Some(after.map_or(w.from, |a| a.min(w.from)));
        }
    }
    match (before, after) {
        (None, None) => t,
        (Some(b), None) => t.max(b + pad),
        (None, Some(a)) => t.min(a - pad),
        (Some(b), Some(a)) if a <= b => Time((a.0 + b.0) / 2),
        (Some(b), Some(a)) => {
            let room = Time(pad.0.min((a - b).0 / 2));
            t.max(b + room).min(a - room)
        }
    }
}

/// Move `t` to the quietest spot within [`NEAR`], unless it is quiet there already. `env` starts at 0.
pub fn snap_pause(t: Time, env: &[f32]) -> Time {
    let rate = ENV_RATE as f64;
    let i = (t.as_secs_f64() * rate).round() as i64;
    let at = |i: i64| -> f32 { (i - 1..=i + 1).map(|k| if k < 0 { 0.0 } else { env.get(k as usize).copied().unwrap_or(0.0) }).fold(0.0, f32::max) };
    let peak = env.iter().copied().fold(0.0f32, f32::max);
    if db(at(i)) < db(peak) + QUIET_DB {
        return t;
    }
    let n = (NEAR * rate) as i64;
    let best = (-n..=n).filter(|d| i + d >= 0).min_by(|a, b| at(i + a).total_cmp(&at(i + b)).then(a.abs().cmp(&b.abs()))).unwrap_or(0);
    if best == 0 { t } else { Time::from_secs_f64((i + best) as f64 / rate) }
}

/// The frame before or after `t`, whichever is quieter; the closer one if both are about the same.
/// `env` starts at `from`.
pub fn quiet_frame(t: Time, fps: Rational, from: Time, env: &[f32]) -> Time {
    let near = t.snap_to_frame(fps);
    let frame = Time::from_secs_f64(1.0 / fps.as_f64());
    let other = (if near > t { near - frame } else { near + frame }).snap_to_frame(fps);
    let level = |t: Time| {
        let i = ((t - from).as_secs_f64() * ENV_RATE as f64).round() as i64;
        (i - 1..=i).filter_map(|i| env.get(usize::try_from(i).ok()?)).copied().fold(0.0, f32::max)
    };
    if other >= from && db(level(other)) < db(level(near)) - 3.0 { other } else { near }
}

/// Sorted, merged ranges inside `0..end`; `keep` turns them into the ranges between them.
pub fn plan(mut ranges: Vec<(Time, Time)>, keep: bool, end: Time) -> Vec<(Time, Time)> {
    for r in &mut ranges {
        *r = (r.0.max(Time::ZERO).min(end), r.1.max(Time::ZERO).min(end));
    }
    ranges.retain(|r| r.1 > r.0);
    ranges.sort();
    let mut out: Vec<(Time, Time)> = Vec::new();
    for r in ranges {
        match out.last_mut().filter(|l| r.0 <= l.1) {
            Some(l) => l.1 = l.1.max(r.1),
            None => out.push(r),
        }
    }
    if !keep {
        return out;
    }
    let mut at = Time::ZERO;
    let mut gaps = Vec::new();
    for (a, b) in out {
        if a > at {
            gaps.push((at, a));
        }
        at = b;
    }
    if end > at {
        gaps.push((at, end));
    }
    gaps
}

/// Remove `ranges` (sorted, separate) as one unit. Tracks in `keep` and locked ones stay as they are.
/// Returns the places of the cuts afterwards. `fade`: short audio fade on both sides of each cut.
pub fn ripple(d: &mut Document, src: &OpSource, track: TrackId, ranges: &[(Time, Time)], all: bool, keep: &[TrackId], fade: Time) -> cl_core::Result<Vec<Time>> {
    let flags: Vec<(TrackId, bool, bool)> = d.project().timeline.tracks.iter().filter(|t| keep.contains(&t.id) && !t.locked && t.id != track).map(|t| (t.id, t.hidden, t.muted)).collect();
    let mut ops: Vec<EditOp> = flags.iter().map(|f| EditOp::SetTrackFlags { track: f.0, locked: true, hidden: f.1, muted: f.2 }).collect();
    ops.extend(ripple_ops(ranges.iter().map(|r| (track, r.0, r.1)).collect(), all));
    ops.extend(flags.iter().map(|f| EditOp::SetTrackFlags { track: f.0, locked: false, hidden: f.1, muted: f.2 }));
    d.apply(EditOp::Batch { label: String::new(), ops }, src.clone())?;
    let mut gone = Time::ZERO;
    let mut cuts: Vec<Time> = ranges
        .iter()
        .map(|r| {
            let at = r.0 - gone;
            gone = gone + (r.1 - r.0);
            at
        })
        .collect();
    cuts.dedup();
    if fade > Time::ZERO {
        let p = d.project();
        let mut ops = Vec::new();
        for t in p.timeline.tracks.iter().filter(|t| !t.locked && !keep.contains(&t.id) && (all || t.id == track)) {
            for c in t.clips.iter().filter(|c| sense::audible(p, t, c)) {
                let near = |t: Time| cuts.iter().any(|x| (*x - t).0.abs() <= 1);
                let i = if near(c.start) && c.start > Time::ZERO { c.fade_in.max(fade) } else { c.fade_in };
                let o = if near(c.end()) { c.fade_out.max(fade) } else { c.fade_out };
                if (i, o) != (c.fade_in, c.fade_out) {
                    ops.push(EditOp::SetFades { clip: c.id, fade_in: i, fade_out: o });
                }
            }
        }
        if !ops.is_empty() {
            d.apply(EditOp::Batch { label: String::new(), ops }, src.clone())?;
        }
    }
    let end = d.project().duration();
    cuts.retain(|c| *c > Time::ZERO && *c < end);
    Ok(cuts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: f64) -> Time {
        Time::from_secs_f64(v)
    }
    fn w(a: f64, b: f64) -> Spoken {
        Spoken { from: s(a), to: s(b), text: "x".into(), cut: false }
    }

    #[test]
    fn cuts_leave_words_whole() {
        let words = [w(1.0, 1.5), w(1.6, 2.0), w(3.0, 3.4)];
        let pad = s(0.05);
        // inside a word: to the closer edge, then the padding
        assert_eq!(snap_word(s(1.1), &words, pad), s(0.95));
        assert_eq!(snap_word(s(1.9), &words, pad), s(2.05));
        // 100 ms between two words: the middle of them
        assert_eq!(snap_word(s(1.45), &words, s(0.2)), s(1.55));
        // in a pause it stays, only the padding is kept
        assert_eq!(snap_word(s(2.5), &words, pad), s(2.5));
        assert_eq!(snap_word(s(2.99), &words, pad), s(2.95));
        assert_eq!(snap_word(s(9.0), &words, pad), s(9.0));
        assert_eq!(snap_word(s(9.0), &[], pad), s(9.0));
    }

    #[test]
    fn pause_snap_finds_the_dip_and_leaves_quiet_places_alone() {
        let mut env = vec![0.5f32; 300];
        env[110..120].fill(0.001);
        let t = snap_pause(s(1.0), &env);
        assert!(t > s(1.09) && t < s(1.2), "{t:?}");
        assert_eq!(snap_pause(s(1.15), &env), s(1.15));
    }

    #[test]
    fn of_two_frames_the_quieter_one() {
        let fps = Rational::new(25, 1);
        let mut env = vec![0.2f32; 100];
        assert_eq!(quiet_frame(s(0.41), fps, Time::ZERO, &env), s(0.4));
        env[43..46].fill(0.01);
        assert_eq!(quiet_frame(s(0.41), fps, Time::ZERO, &env), s(0.44));
        env[39..41].fill(0.01);
        assert_eq!(quiet_frame(s(0.41), fps, Time::ZERO, &env), s(0.4));
    }

    #[test]
    fn plan_merges_clamps_and_inverts() {
        let r = vec![(s(4.0), s(5.0)), (s(-1.0), s(1.0)), (s(4.5), s(6.0)), (s(9.0), s(99.0)), (s(3.0), s(3.0))];
        assert_eq!(plan(r.clone(), false, s(10.0)), [(s(0.0), s(1.0)), (s(4.0), s(6.0)), (s(9.0), s(10.0))]);
        assert_eq!(plan(r, true, s(10.0)), [(s(1.0), s(4.0)), (s(6.0), s(9.0))]);
    }
}
