//! Speed (and length) changes: what happens to the clip that got longer and to those behind it.

mod common;
use cl_core::*;
use common::*;

/// Project with the magnet as asked and one 100 s video and sound file
fn doc(magnet: bool) -> (Document, MediaRef, MediaRef) {
    let mut d = Document::new(Project::new("Speed"));
    let mut st = d.project().settings.clone();
    st.main_track_magnet = magnet;
    apply(&mut d, EditOp::SetSettings { settings: st });
    let (v, a) = (media(MediaKind::Video, 100.0), media(MediaKind::Audio, 100.0));
    for m in [&v, &a] {
        apply(&mut d, EditOp::ImportMedia { media: m.clone() });
    }
    (d, v, a)
}
fn add(d: &mut Document, track: Option<TrackId>, m: &MediaRef, start: f64, len: f64, group: Option<u64>) -> ClipId {
    let mut c = media_clip(m, start, len);
    c.group = group;
    clip_out(apply(d, EditOp::AddClip { track, clip: c }))
}
fn track(d: &mut Document, kind: TrackKind) -> TrackId {
    let OpOutput::Track(t) = apply(d, EditOp::AddTrack { kind }) else { panic!() };
    t
}
/// (track, start, end) in s, without the last µs (0.1 as f32 is not exactly a tenth)
fn at(d: &Document, id: ClipId) -> (TrackId, f64, f64) {
    let (t, c) = d.project().find_clip(id).expect("clip still there");
    let r = |t: Time| (t.as_secs_f64() * 1e4).round() / 1e4;
    (t.id, r(c.start), r(c.end()))
}
fn speed(d: &mut Document, ids: &[ClipId], speed: f32) {
    let ops = ids.iter().map(|&clip| EditOp::SetSpeed { clip, speed }).collect();
    apply(d, EditOp::Batch { label: String::new(), ops });
    check(d.project(), "speed");
}
fn index(d: &Document, t: TrackId) -> usize {
    index_in(d.project(), t)
}
fn index_in(p: &Project, t: TrackId) -> usize {
    p.timeline.tracks.iter().position(|x| x.id == t).unwrap()
}

/// The report: slowing a clip threw the clips behind it far to the right, where they stayed when the
/// speed came back. Now the clip itself goes to a track above, everything else stays.
#[test]
fn a_clip_too_long_for_its_gap_goes_to_a_track_above() {
    let (mut d, v, _) = doc(false);
    let ids: Vec<ClipId> = (0..3).map(|i| add(&mut d, None, &v, i as f64 * 4.0, 4.0, None)).collect();
    let before = d.project().clone();
    let main = at(&d, ids[0]).0;
    speed(&mut d, &ids[..1], 0.1);
    assert_eq!(at(&d, ids[1]), (main, 4.0, 8.0), "the next clip stays");
    assert_eq!(at(&d, ids[2]), (main, 8.0, 12.0));
    let (up, a, b) = at(&d, ids[0]);
    assert_eq!((a, b), (0.0, 40.0), "same start, whole new length");
    assert_eq!(index(&d, up), index(&d, main) + 1, "a new track directly above");
    // faster again: room or not, nothing else moves
    speed(&mut d, &ids[..1], 1.0);
    assert_eq!((at(&d, ids[0]), at(&d, ids[1]).1), ((up, 0.0, 4.0), 4.0));
    d.undo().unwrap();
    d.undo().unwrap();
    assert_eq!(d.project(), &before);
    // room up to the next clip: it stays on its track
    apply(&mut d, EditOp::RemoveClip { clip: ids[1] });
    speed(&mut d, &ids[..1], 0.5);
    assert_eq!(at(&d, ids[0]), (main, 0.0, 8.0));
}

#[test]
fn the_nearest_free_unlocked_track_above_is_taken() {
    let (mut d, v, _) = doc(false);
    let a = add(&mut d, None, &v, 0.0, 4.0, None);
    let b = add(&mut d, None, &v, 4.0, 4.0, None);
    let [busy, locked, hidden, free, far] = std::array::from_fn(|_| track(&mut d, TrackKind::Video));
    // taken only near the new end
    add(&mut d, Some(busy), &v, 7.0, 4.0, None);
    apply(&mut d, EditOp::SetTrackFlags { track: locked, locked: true, hidden: false, muted: false });
    apply(&mut d, EditOp::SetTrackFlags { track: hidden, locked: false, hidden: true, muted: false });
    let n = d.project().timeline.tracks.len();
    speed(&mut d, &[a], 0.5);
    assert_eq!(at(&d, a), (free, 0.0, 8.0));
    assert_eq!(d.project().timeline.tracks.len(), n, "no new track needed ({far:?} stays empty)");
    assert_eq!(at(&d, b).1, 4.0);
}

/// Magnet: the clip leaves the main track at its old start with its sound, the magnet closes the gap
/// exactly as when the clip is dragged up by hand
#[test]
fn with_the_magnet_it_leaves_the_track_like_a_drag_by_hand() {
    for i in 0..3 {
        let (mut d, v, a) = doc(true);
        let pics: Vec<ClipId> = (0..3).map(|i| add(&mut d, None, &v, i as f64 * 4.0, 4.0, Some(i + 1))).collect();
        let sounds: Vec<ClipId> = (0..3).map(|i| add(&mut d, None, &a, i as f64 * 4.0, 4.0, Some(i + 1))).collect();
        let before = d.project().clone();
        let main = at(&d, pics[0]).0;
        let start = i as f64 * 4.0;
        speed(&mut d, &[pics[i], sounds[i]], 0.5);
        let (t, s0, s1) = at(&d, pics[i]);
        assert_eq!((s0, s1), (start, start + 8.0));
        assert_eq!((at(&d, sounds[i]).1, at(&d, sounds[i]).2), (s0, s1), "sound in sync");
        // the last one has room and stays
        assert_eq!(t == main, i == 2, "clip {i}");
        let after = d.project().clone();
        d.undo().unwrap();
        assert_eq!(d.project(), &before, "one step");
        if i < 2 {
            assert_eq!(index_in(&after, t), index_in(&after, main) + 1);
            apply(&mut d, EditOp::MoveClipToNewTrack { clip: pics[i], index: 1, start: s(start) });
            for o in pics.iter().filter(|o| **o != pics[i]) {
                let at = |p: &Project| p.find_clip(*o).map(|(t, c)| (t.id, c.start)).unwrap();
                assert_eq!(at(&after), at(d.project()), "as by hand");
            }
        }
    }
    // the only clip has room; faster never lifts, the magnet closes up
    let (mut d, v, _) = doc(true);
    let one = add(&mut d, None, &v, 0.0, 4.0, None);
    let main = at(&d, one).0;
    speed(&mut d, &[one], 0.1);
    assert_eq!(at(&d, one), (main, 0.0, 40.0));
    let two = add(&mut d, None, &v, 50.0, 4.0, None);
    speed(&mut d, &[one], 0.5);
    assert_eq!((at(&d, one), at(&d, two)), ((main, 0.0, 8.0), (main, 8.0, 12.0)));
}

/// Neighbours selected together with the magnet: each keeps the start it had, none share a place
#[test]
fn several_neighbours_with_the_magnet_keep_their_starts() {
    let (mut d, v, a) = doc(true);
    let pics: Vec<ClipId> = (0..4).map(|i| add(&mut d, None, &v, i as f64 * 4.0, 4.0, Some(i + 1))).collect();
    let sounds: Vec<ClipId> = (0..4).map(|i| add(&mut d, None, &a, i as f64 * 4.0, 4.0, Some(i + 1))).collect();
    let main = at(&d, pics[0]).0;
    // in any order of selection
    for ids in [vec![pics[0], pics[1], sounds[0], sounds[1]], vec![sounds[1], pics[1], pics[0], sounds[0]]] {
        speed(&mut d, &ids, 0.5);
        for i in 0..2 {
            let (p, q) = (at(&d, pics[i]), at(&d, sounds[i]));
            assert_eq!((p.1, p.2, q.1, q.2), (i as f64 * 4.0, i as f64 * 4.0 + 8.0, i as f64 * 4.0, i as f64 * 4.0 + 8.0));
            assert_ne!(p.0, main);
        }
        assert_ne!(at(&d, pics[0]).0, at(&d, pics[1]).0, "they overlap in time");
        assert_eq!((at(&d, pics[2]), at(&d, pics[3])), ((main, 0.0, 4.0), (main, 4.0, 8.0)));
        d.undo().unwrap();
    }
}

/// The last pair has room and stays on the main track; when the magnet pulls its picture along, its
/// selected sound goes with it. Music in the way: onto another sound track.
#[test]
fn a_selected_sound_follows_the_picture_the_magnet_moves() {
    for blocked in [false, true] {
        for (from, sp) in [(2, 0.5), (0, 0.5), (0, 2.0), (1, 2.0)] {
            let (mut d, v, a) = doc(true);
            let pics: Vec<ClipId> = (0..4).map(|i| add(&mut d, None, &v, i as f64 * 4.0, 4.0, Some(i + 1))).collect();
            let sounds: Vec<ClipId> = (0..4).map(|i| add(&mut d, None, &a, i as f64 * 4.0, 4.0, Some(i + 1))).collect();
            let home = at(&d, sounds[0]).0;
            if blocked {
                let music = track(&mut d, TrackKind::Audio);
                apply(&mut d, EditOp::MoveClip { clip: sounds[3], track: Some(music), start: s(12.0) });
                add(&mut d, Some(music), &a, 0.0, 12.0, None);
            }
            let before = d.project().clone();
            let ids: Vec<ClipId> = pics[from..].iter().chain(&sounds[from..]).copied().collect();
            speed(&mut d, &ids, sp);
            for i in from..4 {
                let (p, q) = (at(&d, pics[i]), at(&d, sounds[i]));
                assert_eq!((p.1, p.2), (q.1, q.2), "pair {i} from {from} at {sp}, blocked {blocked}");
            }
            if (from, sp) == (2, 0.5) {
                assert_eq!((at(&d, pics[2]).1, at(&d, pics[3]).1), (8.0, 8.0), "lifted where it was; pulled along by the magnet");
            }
            for o in &sounds[..from] {
                assert_eq!(at(&d, *o).0, home);
            }
            d.undo().unwrap();
            assert_eq!(d.project(), &before);
        }
    }
}

/// Three pairs of 3 s in turn with the magnet, as in the window: picture and sound of each grouped
fn three_pairs() -> (Document, MediaRef, MediaRef, Vec<ClipId>, Vec<ClipId>) {
    let (mut d, v, a) = doc(true);
    let pics = (0..3).map(|i| add(&mut d, None, &v, i as f64 * 3.0, 3.0, Some(i + 1))).collect();
    let sounds = (0..3).map(|i| add(&mut d, None, &a, i as f64 * 3.0, 3.0, Some(i + 1))).collect();
    (d, v, a, pics, sounds)
}

/// Seen in the window: the first pair slowed and lifted, the magnet closed the main track, but the
/// sound of the clips behind stayed 3 s away from its picture. Faster closes up, too.
#[test]
fn the_sound_of_the_clips_behind_follows_the_magnet() {
    for (sp, second, third) in [(0.5, 0.0, 3.0), (2.0, 1.5, 4.5)] {
        // with its own sound selected or without
        for both in [true, false] {
            let (mut d, _, a, pics, sounds) = three_pairs();
            let home = at(&d, sounds[0]).0;
            let main = at(&d, pics[0]).0;
            // music without a group stays
            let music = track(&mut d, TrackKind::Audio);
            let song = add(&mut d, Some(music), &a, 1.0, 20.0, None);
            let before = d.project().clone();
            if both {
                speed(&mut d, &[pics[0], sounds[0]], sp);
            } else {
                apply(&mut d, EditOp::SetSpeed { clip: pics[0], speed: sp });
                check(d.project(), "one speed");
            }
            for (i, start) in [(1, second), (2, third)] {
                assert_eq!(at(&d, pics[i]), (main, start, start + 3.0), "picture {i} at {sp}");
                assert_eq!((at(&d, sounds[i]).1, at(&d, sounds[i]).2), (start, start + 3.0), "sound {i} at {sp}, both {both}");
            }
            if both {
                assert_eq!((at(&d, sounds[1]).0, at(&d, sounds[2]).0), (home, home), "they do not block each other");
            }
            assert_eq!(at(&d, song), (music, 1.0, 21.0));
            d.undo().unwrap();
            assert_eq!(d.project(), &before, "one step");
        }
    }
}

/// Music in the way on the sound track: only the sound without room changes to another sound track,
/// the one behind it stays
#[test]
fn a_following_sound_without_room_goes_to_another_sound_track() {
    let (mut d, _, a, pics, sounds) = three_pairs();
    let home = at(&d, sounds[0]).0;
    let other = track(&mut d, TrackKind::Audio);
    apply(&mut d, EditOp::MoveClip { clip: sounds[0], track: Some(other), start: s(0.0) });
    let song = add(&mut d, Some(home), &a, 0.0, 3.0, None);
    let before = d.project().clone();
    speed(&mut d, &[pics[0], sounds[0]], 0.5);
    assert_eq!(at(&d, song), (home, 0.0, 3.0));
    let (t, s0, s1) = at(&d, sounds[1]);
    assert_eq!((s0, s1), (0.0, 3.0));
    assert!(t != home && t != other && d.project().timeline.tracks[index(&d, t)].kind == TrackKind::Audio);
    assert_eq!(at(&d, sounds[2]), (home, 3.0, 6.0));
    d.undo().unwrap();
    assert_eq!(d.project(), &before);
}

/// Sound that starts before or ends after its picture on purpose keeps that offset, a title too. What
/// would play before the start of the timeline is cut off, the rest stays in sync.
#[test]
fn deliberate_offsets_stay() {
    let (mut d, v, a) = doc(true);
    let pics: Vec<ClipId> = (0..3).map(|i| add(&mut d, None, &v, i as f64 * 4.0, 4.0, Some(i + 1))).collect();
    // J cut on the second, J and L cut on the third
    let mut j = media_clip(&a, 3.5, 4.0);
    (j.group, j.source_in) = (Some(2), s(10.0));
    let j = clip_out(apply(&mut d, EditOp::AddClip { track: None, clip: j }));
    let jl = add(&mut d, None, &a, 7.5, 5.5, Some(3));
    let mut c = text_clip(9.0, 2.0);
    c.group = Some(3);
    let title = clip_out(apply(&mut d, EditOp::AddClip { track: None, clip: c }));
    let free = clip_out(apply(&mut d, EditOp::AddClip { track: None, clip: text_clip(14.0, 2.0) }));
    let [tj, tl, tt] = [j, jl, title].map(|c| at(&d, c).0);
    let before = d.project().clone();
    speed(&mut d, &pics[..1], 2.0);
    assert_eq!([at(&d, j), at(&d, jl), at(&d, title)], [(tj, 1.5, 5.5), (tl, 5.5, 11.0), (tt, 7.0, 9.0)]);
    assert_eq!(at(&d, free).1, 14.0);
    d.undo().unwrap();
    speed(&mut d, &pics[..1], 0.5);
    assert_eq!([at(&d, j), at(&d, jl), at(&d, title)], [(tj, 0.0, 3.5), (tl, 3.5, 9.0), (tt, 5.0, 7.0)]);
    assert_eq!(d.project().find_clip(j).unwrap().1.source_in, s(10.5), "in sync, not just moved to 0");
    d.undo().unwrap();
    assert_eq!(d.project(), &before);
}

/// As everywhere, a locked track is left alone and does not stop the rest
#[test]
fn a_partner_on_a_locked_track_stays() {
    let (mut d, _, _, pics, sounds) = three_pairs();
    let locked = track(&mut d, TrackKind::Audio);
    apply(&mut d, EditOp::MoveClip { clip: sounds[1], track: Some(locked), start: s(3.0) });
    apply(&mut d, EditOp::SetTrackFlags { track: locked, locked: true, hidden: false, muted: false });
    let before = d.project().clone();
    speed(&mut d, &[pics[0], sounds[0]], 0.5);
    assert_eq!(at(&d, sounds[1]), (locked, 3.0, 6.0));
    assert_eq!((at(&d, pics[1]).1, at(&d, pics[2]).1, at(&d, sounds[2]).1), (0.0, 3.0, 3.0));
    d.undo().unwrap();
    // the clip itself on a locked track: nothing at all happens
    let ops = [pics[0], sounds[1]].map(|clip| EditOp::SetSpeed { clip, speed: 0.5 }).to_vec();
    assert!(d.apply(EditOp::Batch { label: String::new(), ops }, OpSource::Ui).is_err());
    assert_eq!(d.project(), &before);
}

/// Less than half a frame in the way (from rounding) is no lack of room
#[test]
fn a_sliver_in_the_way_does_not_change_the_track() {
    let (mut d, v, a) = doc(true);
    let pics: Vec<ClipId> = (0..2).map(|i| add(&mut d, None, &v, i as f64 * 4.0, 4.0, Some(i + 1))).collect();
    let sound = add(&mut d, None, &a, 4.0, 4.0, Some(2));
    let home = at(&d, sound).0;
    add(&mut d, Some(home), &a, 0.0, 2.001, None);
    speed(&mut d, &pics[..1], 2.0);
    assert_eq!(at(&d, sound), (home, 2.001, 6.001));
}

/// Twice as fast and back on a free track: rounding is no lack of room
#[test]
fn rounding_is_no_lack_of_room() {
    let (mut d, v, _) = doc(false);
    let a = add(&mut d, None, &v, 0.0, 3.333333, None);
    let b = add(&mut d, None, &v, 3.333333, 4.0, None);
    let main = at(&d, a).0;
    for sp in [3.0, 7.0, 0.99999, 1.7] {
        speed(&mut d, &[a], sp);
        speed(&mut d, &[a], 1.0);
        assert_eq!((at(&d, a).0, at(&d, b)), (main, (main, 3.3333, 7.3333)), "{sp}");
    }
}

/// The clip neither becomes audible or visible nor louder on its new track
#[test]
fn the_new_track_sounds_and_shows_like_the_old_one() {
    let (mut d, _, a) = doc(false);
    let x = add(&mut d, None, &a, 0.0, 4.0, None);
    add(&mut d, None, &a, 4.0, 4.0, None);
    let home = at(&d, x).0;
    track(&mut d, TrackKind::Audio);
    apply(&mut d, EditOp::SetTrackFlags { track: home, locked: false, hidden: false, muted: true });
    apply(&mut d, EditOp::SetTrackVolume { track: home, volume_db: -9.0 });
    speed(&mut d, &[x], 0.5);
    let t = d.project().find_clip(x).unwrap().0;
    assert!(t.id != home && t.muted && t.volume_db == -9.0);
}
/// Sound without room goes to a free or new sound track; a pair stays in sync
#[test]
fn sound_without_room_goes_to_a_sound_track() {
    for magnet in [true, false] {
        let (mut d, v, a) = doc(magnet);
        let pic = add(&mut d, None, &v, 0.0, 4.0, Some(1));
        let sound = add(&mut d, None, &a, 0.0, 4.0, Some(1));
        let music = add(&mut d, None, &a, 4.0, 50.0, None);
        let home = at(&d, music);
        speed(&mut d, &[pic, sound], 0.5);
        let (t, s0, s1) = at(&d, sound);
        assert!(t != home.0 && (s0, s1) == (0.0, 8.0), "magnet {magnet}");
        assert_eq!(d.project().find_clip(sound).unwrap().0.kind, TrackKind::Audio);
        assert_eq!((at(&d, pic).1, at(&d, pic).2), (0.0, 8.0));
        assert_eq!(at(&d, music), home);
        // the next one finds that track free further on
        let late = add(&mut d, Some(home.0), &a, 60.0, 4.0, None);
        add(&mut d, Some(home.0), &a, 64.0, 4.0, None);
        speed(&mut d, &[late], 0.5);
        assert_eq!(at(&d, late), (t, 60.0, 68.0), "magnet {magnet}");
    }
}

#[test]
fn transitions_go_when_the_clip_leaves_its_track() {
    let (mut d, v, _) = doc(false);
    let ids: Vec<ClipId> = (0..4).map(|i| add(&mut d, None, &v, i as f64 * 4.0, 4.0, None)).collect();
    for &clip in &ids {
        apply(&mut d, EditOp::SetTransition { clip, transition: Some(TransitionRef { id: "dissolve".into(), duration: s(0.5) }) });
    }
    speed(&mut d, &ids[1..2], 0.5);
    let has: Vec<bool> = ids.iter().map(|id| d.project().find_clip(*id).unwrap().1.transition_out.is_some()).collect();
    assert_eq!(has, [false, false, true, true], "into it and out of it");
}

/// Several clips at once: those that fit their new gap stay
#[test]
fn several_clips_at_once() {
    let (mut d, v, _) = doc(false);
    let ids: Vec<ClipId> = (0..4).map(|i| add(&mut d, None, &v, i as f64 * 4.0, 4.0, None)).collect();
    let main = at(&d, ids[0]).0;
    speed(&mut d, &ids, 0.5);
    let tracks: Vec<TrackId> = ids.iter().map(|id| at(&d, *id).0).collect();
    assert_eq!(ids.iter().map(|id| at(&d, *id).1).collect::<Vec<_>>(), [0.0, 4.0, 8.0, 12.0], "starts stay");
    assert_eq!((tracks[3], d.project().timeline.tracks.len()), (main, 2), "two tracks are enough");
    speed(&mut d, &ids, 1.0);
    assert_eq!(ids.iter().map(|id| at(&d, *id).2).collect::<Vec<_>>(), [4.0, 8.0, 12.0, 16.0]);
}

/// The length typed in the timing fields: the same rule, and shorter takes the sound behind along, too
#[test]
fn a_longer_length_as_a_number_follows_the_same_rule() {
    for magnet in [false, true] {
        let (mut d, v, a) = doc(magnet);
        let ids: Vec<ClipId> = (0..2).map(|i| add(&mut d, None, &v, i as f64 * 4.0, 4.0, Some(i + 1))).collect();
        let sound = add(&mut d, None, &a, 4.0, 4.0, Some(2));
        let main = at(&d, ids[0]).0;
        apply(&mut d, EditOp::SetClipTiming { clip: ids[0], start: s(0.0), duration: s(10.0), source_in: s(0.0) });
        check(d.project(), "timing");
        let (t, s0, s1) = at(&d, ids[0]);
        assert!(t != main && (s0, s1) == (0.0, 10.0));
        let start = if magnet { 0.0 } else { 4.0 };
        assert_eq!((at(&d, ids[1]).1, at(&d, sound).1), (start, start), "magnet {magnet}");
        d.undo().unwrap();
        apply(&mut d, EditOp::SetClipTiming { clip: ids[0], start: s(0.0), duration: s(1.0), source_in: s(0.0) });
        let start = if magnet { 1.0 } else { 4.0 };
        assert_eq!((at(&d, ids[1]).1, at(&d, sound).1), (start, start), "shorter, magnet {magnet}");
    }
}

/// The lowest speed on a very long clip: the limit holds, nothing overflows
#[test]
fn lowest_speed_on_a_ten_hour_clip() {
    for magnet in [false, true] {
        let (mut d, _, _) = doc(magnet);
        let long = media(MediaKind::Video, 36_000.0);
        apply(&mut d, EditOp::ImportMedia { media: long.clone() });
        let a = add(&mut d, None, &long, 0.0, 36_000.0, None);
        let b = add(&mut d, None, &long, 36_000.0, 5.0, None);
        speed(&mut d, &[a], 0.01);
        assert_eq!(d.project().find_clip(a).unwrap().1.speed, 0.1);
        assert!((at(&d, a).2 - 360_000.0).abs() < 0.1);
        assert!((at(&d, b).1 - if magnet { 0.0 } else { 36_000.0 }).abs() < 0.1);
        speed(&mut d, &[a], 1.0);
        assert!((at(&d, a).2 - 36_000.0).abs() < 1e-3);
    }
}

/// Many speed changes on random timelines: never an overlap, a lost clip or a changed neighbour, clips
/// grouped with a picture keep their offset to it, and undo leads back exactly
#[test]
fn random_speed_changes_keep_the_neighbours() {
    for seed in 1..=60 {
        let mut r = Lcg(seed);
        let magnet = seed % 2 == 0;
        let (mut d, v, a) = doc(magnet);
        for kind in [TrackKind::Video, TrackKind::Audio, TrackKind::Audio] {
            track(&mut d, kind);
        }
        for i in 0..14 {
            let g = if r.chance(60) { Some(1 + i as u64) } else { None };
            let (mut start, len) = (r.range(0.0, 40.0), r.range(0.5, 6.0));
            if magnet {
                // in turn, so that picture and sound start together
                start = d.project().timeline.tracks.iter().filter(|t| t.main).flat_map(|t| &t.clips).map(|c| c.end().as_secs_f64()).fold(0.0, f64::max);
            }
            add(&mut d, None, &v, start, len, g);
            if g.is_some() {
                add(&mut d, None, &a, start, len, g);
            }
            // sound and titles with an offset, some on a track that is locked below
            if g.is_some() && r.chance(50) {
                let mut c = if r.chance(50) { text_clip(0.0, 1.0) } else { media_clip(&a, 0.0, 1.0) };
                (c.start, c.duration, c.group) = (s((start + r.range(-1.0, 1.0)).max(0.0)), s(r.range(0.5, 6.0)), g);
                let on = d.project().timeline.tracks.iter().filter(|t| t.kind == TrackKind::Audio).last().map(|t| t.id).unwrap();
                let there = c.kind() == TrackKind::Audio && r.chance(50) && d.project().timeline.tracks[index(&d, on)].is_free(c.start, c.duration, None);
                apply(&mut d, EditOp::AddClip { track: there.then_some(on), clip: c });
            }
        }
        let last = d.project().timeline.tracks.iter().filter(|t| t.kind == TrackKind::Audio).last().map(|t| t.id).unwrap();
        apply(&mut d, EditOp::SetTrackFlags { track: last, locked: seed % 3 == 0, hidden: false, muted: false });
        // a picture and its sound that start and end together
        let pairs = |p: &Project| -> Vec<(ClipId, ClipId)> {
            let clips = |kind| p.timeline.tracks.iter().filter(move |t| t.kind == kind).flat_map(|t| &t.clips).filter(|c| c.group.is_some());
            clips(TrackKind::Video).flat_map(|v| clips(TrackKind::Audio).filter(|a| (a.group, a.start, a.duration) == (v.group, v.start, v.duration)).map(|a| (v.id, a.id))).collect()
        };
        let base = d.project().clone();
        let steps = d.undo_entries().len();
        for step in 0..40 {
            let before = d.project().clone();
            let all: Vec<ClipId> = before.timeline.tracks.iter().filter(|t| !t.locked).flat_map(|t| &t.clips).map(|c| c.id).collect();
            let mut ids: Vec<ClipId> = (0..1 + r.below(3)).map(|_| all[r.below(all.len())]).collect();
            // mostly with their groups, as a click selects them
            if r.chance(70) {
                let groups: Vec<u64> = ids.iter().filter_map(|c| before.find_clip(*c).unwrap().1.group).collect();
                ids.extend(before.timeline.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.group.is_some_and(|g| groups.contains(&g))).map(|c| c.id));
                ids.retain(|c| all.contains(c));
                ids.sort();
                ids.dedup();
            }
            let synced: Vec<_> = pairs(&before).into_iter().filter(|(v, a)| ids.contains(v) && ids.contains(a)).collect();
            speed(&mut d, &ids, r.range(0.05, 4.0) as f32);
            let ctx = format!("seed {seed} step {step}");
            check(d.project(), &ctx);
            for (v, a) in synced {
                let (v, a) = (d.project().find_clip(v).unwrap().1, d.project().find_clip(a).unwrap().1);
                // the end may lack a sliver under half a frame
                assert!(v.start == a.start && (v.end() - a.end()).0.abs() < 17_000, "{ctx}: out of sync {:?} {:?} / {:?} {:?}", v.start, v.end(), a.start, a.end());
            }
            for t in &before.timeline.tracks {
                for c in &t.clips {
                    let (now_t, now) = d.project().find_clip(c.id).unwrap_or_else(|| panic!("{ctx}: lost"));
                    if ids.contains(&c.id) {
                        assert!(now_t.kind == t.kind, "{ctx}");
                    } else if now_t.id != t.id {
                        let home = d.project().timeline.tracks.iter().find(|x| x.id == t.id).unwrap();
                        assert!(magnet && c.group.is_some() && now_t.kind == t.kind, "{ctx}: neighbour changed its track");
                        assert!(!home.is_free(now.start, now.duration, None), "{ctx}: without need");
                    }
                    if t.main && magnet {
                        continue;
                    }
                    // only the magnet moves others: by as much as the picture they are grouped with
                    let picture = before.timeline.tracks.iter().filter(|x| x.main && !t.locked).flat_map(|x| &x.clips).find(|o| o.group.is_some() && o.group == c.group);
                    let by = picture.map_or(Time::ZERO, |o| d.project().find_clip(o.id).unwrap().1.start - o.start);
                    let near = |a: Time, b: Time| (a - b).0.abs() < 17_000;
                    if (c.start + by).0 >= 0 {
                        assert!(near(now.start, c.start + by), "{ctx}: offset {:?} {:?} {:?}", c.start, now.start, by);
                        assert!(ids.contains(&c.id) || now.duration == c.duration, "{ctx}");
                    } else {
                        assert!(near(now.start, Time::ZERO), "{ctx}");
                        assert!(ids.contains(&c.id) || near(now.end(), c.end() + by) || now.duration == c.duration, "{ctx}: cut at the start");
                    }
                }
            }
        }
        while d.undo_entries().len() > steps {
            d.undo().unwrap();
        }
        assert_eq!(d.project(), &base, "seed {seed}: undo");
    }
}