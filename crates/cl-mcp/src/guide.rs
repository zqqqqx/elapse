//! What a client needs to know to edit well: a short text it gets when connecting, and topics it can
//! read with the `guide` tool (or as resource `elapse://guide`).

use serde_json::{json, Value};

/// Sent with `initialize`. Some clients cut it off at 2 KB: keep it below.
pub const INSTRUCTIONS: &str = "Elapse is a video editor; you edit the project that is open in its window, live, next to the user. Other projects: open_project. Topic 'projects' tells how that works, 'window' where the user clicks. \
Call guide (topic 'start') before the first edit: it explains timeline, tracks and the way to clean cuts.\n\
Order of work: 1. project_info, list_timeline, list_media. 2. Perceive: overview, get_transcript, find_speakers, find_pauses, find_scenes, look_at. \
3. Edit: cut_ranges with ALL ranges in one call, then level_speakers, move_clip, animate_clip, set_clip, set_transition, add_text. 4. check_cuts, repair, at most three rounds. \
5. export only if the user asked for a file.\n\
Rules: times are seconds on the timeline (floats, exact to the microsecond); raw ops in apply_ops use microseconds. \
A cut moves everything after it, so never reuse times or clip lists from before a cut: read them again. \
Never guess what is said or shown, listen or look. Every write is one undo step; undo takes back only MCP steps. \
The user may edit at the same time; results then carry user_edited. Offer them to work in the background (work_in_background), and do so when asked: their view stays still. \
A call that takes long answers with a job_id (after 10 s, tools with a 'wait' after that, 20 s by default): call job_status until the result is there, never start the same work twice. Send a new request_id (a UUID) with every write: if the answer got lost, repeat the call with the same one and it is not done twice. If you sent none, read the timeline before you repeat a write.";

/// (name, text)
pub const TOPICS: &[(&str, &str)] = &[
    ("start", START),
    ("cutting", CUTTING),
    ("recipes", RECIPES),
    ("ops", OPS),
    ("projects", PROJECTS),
    ("window", WINDOW),
];

const START: &str = r#"# How Elapse works

**Timeline.** Tracks lie on top of each other; index 0 is the bottom. Clips on a track never overlap. One clip shows a piece of a media file: `source_in` … `source_out` is the piece in the file, `start` … `end` the place on the timeline. Media files are never changed.

**Main track** (`main: true`). Holds the video. With the magnet on (`main_track_magnet`), its clips always join without a gap: deleting or shortening one pulls the rest left, and `start` only decides the order. Other tracks (overlay video, text, effects, audio) keep gaps and do not move by themselves, except that a new speed or duration takes sound and titles grouped with the clips behind along when the main track closes up.

**Sound.** A video clip carries its own sound. Separate audio tracks hold music, voice-over or extracted sound.

**What is above covers what is below.** A text or overlay must be on a higher track than the video; add_text does this by itself.

**Undo.** Every write tool is exactly one step. If a call fails, nothing was changed.

**Side by side with the user.** They see every step of yours: timeline and playhead go where you work. If they ask you to work in the background, or say yes when you offer it, call `work_in_background`; their view then stays still. When a result has `user_edited`, they are editing too: leave the clips they touch alone, and offer the background once. If they moved clips, tools that take times refuse until you have read `list_timeline` again. `undo` takes back your own last step and keeps theirs; their Ctrl+Z keeps yours.

**Which project.** You start in the project open in the window; `in_window` in `project_info` tells whether the user sees yours. They may leave it while you work, and you may work in another one: read topic `projects` before you call `open_project`, and when an answer carries `project_changed`.

**Helping the user in the program.** Topic `window` says where things are in Elapse, with the labels in English and German. Read it before you tell the user to click something; never guess a menu.

# Order of work

1. `project_info`, then `list_timeline` and `list_media`. Empty timeline: `import_media`, then `add_media_clip`.
2. Perceive before cutting. `overview` of the whole, then `get_transcript` (speech), `find_pauses` (silence), `find_scenes` (cuts in the footage), `find_beats` (music), `look_at` (single frames), `find_dark` (black or very dim stretches), `compare_frames` (how alike two moments are, and what moved). If `allowed.pictures_and_transcript` is false, work with pauses, scenes, beats and loudness and tell the user which switch would let you do more.
3. If the user's wish leaves open WHAT may go (which takes, how long, which style), say in one or two sentences what you will cut, then do it. It can be undone.
4. Cut with `cut_ranges`: collect all ranges first and pass them in one call.
5. Then the fine work: `set_clip`, `set_transition`, `add_text`, `trim_clip`.
6. `check_cuts`, repair its `findings` from the top (the serious ones come first), check again. After three rounds stop and report what is left.
7. `render_preview` for a last look if you may see pictures. `export` only when the user asked for a file; tell them what is in its `warnings`. `find_flicker` looks for the same dangerous flicker before.

At the end tell the user briefly: what was removed, the new duration, and anything you were not sure about.
"#;

const PROJECTS: &str = r#"# Several projects

Every agent works in exactly one project at a time. Several agents can work at once, each in its own project or together in one. What the others do in your project shows up like the steps of the user: read `list_timeline` again when your times are refused.

**In the window or not.** `project_info` has `in_window`. `true`: the user sees your project and each of your steps. `false`: it is open in the background. Everything works the same there, and Elapse saves it by itself every few seconds, but the user sees nothing of it: say more about what you did, and offer them to open the project (topic `window`) for a look.

**Starting.** Work in the project you are in, unless the user names another one or asks for a new one.
- `list_projects` shows all: `in_window` (the user has it open), `yours`, `other_agents` (another agent works in it: ask before you join).
- `open_project` with `project` (name or path) or `new` (name of a new one). The user's window does not change. Tell them that you work in the background there and how they can look at it.
- Refused because it is not allowed: the user decides that with a switch (topic `window`). Ask them to switch it on, or to open the project themselves.
- Refused because it is open in another Elapse window: only the user can close it there.

**When the user leaves your project,** Elapse asks them what happens to you:
- They let you go on there: nothing changes for you except `in_window`. Go on; you need not ask.
- They take you along: the next answer has `project_changed` with the old and the new project. Clip ids, times and everything you read belong to the old one. Do not simply continue the old task in the new project. If it is unclear what they want there, ask. To finish the old one, `open_project` with its name.
- They stop you: every call is refused. End your work and say what is done and what is not. Only if they ask you to go on: `project_info` with `go_on: true`. You are then where you were, or in the window's project.

`project_changed` also comes after Elapse was restarted; check with `project_info` where you are.

**Long work** (transcripts, renders, exports) belongs to the project in which it began, wherever you are by then. A result marked `other_project` is from there.

**At the end** name the project you worked in, and where the user finds it if it was not in the window.
"#;

const WINDOW: &str = r#"# Where things are in Elapse

For telling the user where to click. Labels are given in both languages of the program; use the one the user writes in, exactly as it stands here. One step at a time, and say what they will see. You cannot click for them, and most things you can do yourself with a tool: do that instead.

**Title bar.** Left: the logo and the house, both lead to the start page (“Back to projects” (German: „Zur Projektübersicht“)), and the menu. Right: the gear “Settings (Ctrl+,)” (German: „Einstellungen (Strg+,)“) and the button for exporting (Ctrl+E). A violet note there says what an agent is doing in the open project.

**The robot with a number** in the title bar, left of the gear: projects that agents have open besides the one in the window. It is only there if there are any. A click lists them with the last action; each has the button “Open” (German: „Öffnen“), which shows the project with the agent still working in it, and a stop symbol (“Stop the agent” (German: „Agent stoppen“)).

**Looking at your project** when it is in the background: click the robot, then “Open” (German: „Öffnen“) beside its name. Or on the start page click its picture; it is marked “Agent” (German: „Agent“). They see all your steps and can undo them with Ctrl+Z.

**The question when leaving** a project you work in, titled “An agent is working here” (German: „Hier arbeitet ein Agent“):
- “Let it go on here” (German: „Hier weiterarbeiten lassen“): you go on in the background.
- “Take it along” (German: „Mitnehmen“): you work in the project they open next.
- “Stop it” (German: „Stoppen“): you can do nothing more until they ask you to go on.
- With “Do not ask again” (German: „Nicht mehr fragen“) Elapse keeps the answer.

**Settings for agents:** gear, then “MCP interface” (German: „MCP-Schnittstelle“) on the left.
- “Pictures and transcript for agents” (German: „Bilder und Transkript für Agenten“): lets you see frames and read speech. On by default, but the user may have switched it off.
- “Agents may open other projects” (German: „Agenten dürfen andere Projekte öffnen“): for `list_projects` and `open_project`.
- The choice “Leaving” (German: „Verlassen“): the answer kept from the question above; “Ask each time” (German: „Jedes Mal fragen“) brings the question back.
- “Playhead follows the agent” (German: „Abspielkopf folgt dem Agenten“): whether the player jumps to what you change.
- “Read only (allow no changes)” (German: „Nur lesen (keine Änderungen erlauben)“): can only be changed while “Enable MCP server” (German: „MCP-Server aktivieren“) is off. Switching that off ends your connection.

**Models for speech and speakers:** gear, then “Models (local AI)” (German: „Modelle (lokale KI)“).

**Going back.** Ctrl+Z, or “Edit history” (German: „Bearbeitungsverlauf“) in the menu: all steps, yours marked as MCP. Older states of the file: “Backups …” (German: „Sicherungen …“) in the menu.

**Missing files:** “Relink media …” (German: „Medien neu verknüpfen …“) in the menu.

**Rename, duplicate or delete a project:** on the start page, the three dots that appear on its picture's title. Renaming and deleting is refused while an agent has the project open.
"#;

const CUTTING: &str = r#"# Clean cuts

**Precision.** Times are exact to the microsecond, but a picture can only change on a frame (at 30 fps every 33.3 ms), so cuts are put on frames. Word times are usually within 20–50 ms if the user installed the model "Exact word times" (German, English), else they come in steps of 80 ms. Pass word times on as they are: `cut_ranges` itself finds the quiet spot next to them, and `check_cuts` afterwards tells what did not work. `get_loudness` with `step: 0.01` is for sounds that are not speech, not for checking words.

**Never cut inside a word.** `cut_ranges` moves boundaries out of words when the transcript is known, so call `get_transcript` first when people speak. It keeps `pad_ms` (60) to the words. `snap: "frame"` switches this off: use it for cuts on a beat or a scene change, where your time is the right one.

**Leave air.** Speech without any pause sounds rushed. Keep about 0.2–0.3 s between sentences; `find_pauses` already leaves 120 ms on each side. For a calm film leave more, for a fast one less.

**All ranges in one call.** Times refer to the timeline before the call. Several calls in a row need fresh times each time, because everything behind a cut has moved.

**Other tracks.** `cut_ranges` cuts all unlocked tracks together, so sound, texts and overlays stay in sync. Background music would get holes: pass its track in `keep_tracks`.

**Sound at the cut.** 15 ms fades prevent clicks and are set by themselves. When `check_cuts` reports a jump in loudness, adjust `volume_db` or use fades of 0.1–0.3 s.

**Sound without text.** `get_transcript` lists `sound_without_text` where something is heard but no words were recognized. Do not cut it as a pause: listen with `get_loudness`, look with `look_at`, or tell the user about it.

**What check_cuts finds.** It plays the finished sound of the track around each cut. `findings` has each kind once, with `count` and the times (`at`; a range with `count` = that many in a row): `gap`: nothing on the track, on the main track black. `word`: `trim_clip` out of the word. `click`: fades of 10–30 ms with `set_clip` (`fade_in`, `fade_out`). `room_sound`: it stops, `fill_room_tone`. `loudness`: `level_speakers`, or `volume_db` of one clip. `noise`: the background jumps, fades of 0.1–0.3 s on both sides. `flash`: clips shorter than 6 frames. `cuts` has the details and clip IDs of the 20 most serious cuts, in the order of time; repair those and check again, or narrow it with `from` and `to`. A finding is a hint: a jump on purpose, such as from a quiet talk to music, may stay. Leave out what is meant with `ignore`, e.g. `ignore: ["flash"]` for a fast montage.

**Picture at the cut.** Removing a pause from one take leaves a small jump in the picture. That is normal in fast videos. To hide it: an overlay clip across the cut, or `scale` 1.0 and 1.1 in turn on the pieces.

**Transitions** need clips that touch each other, and take half their length from each. Use few; a hard cut is the normal case.

**Flash frames.** A piece shorter than about 0.3 s flickers. Remove it or lengthen it.
"#;

const RECIPES: &str = r#"# Recipes

**Rearrange.** `move_range` takes a sentence or scene (`from`, `to`) and puts it in front of the time `before`, without splitting by hand. For whole clips `move_clip` with `before_clip` or `after_clip` changes the order on the main track; `clip_ids` moves several together, in the order of the list: that is how you sort. `shuffle: true` mixes them at random and takes along what is grouped with them on other tracks. `by` shifts by seconds, `track_id` or `new_track` changes the track. Without `shuffle`, a text or sound that belongs to a moved piece does not come along by itself: pass it in the same call with `by`, or move it afterwards. Read `list_timeline` again after changing the order.

**Move in the picture.** `set_clip` with `x`, `y`, `scale`, `rotation` sets a fixed place; x and y are pixels of the project from the center. `animate_clip` moves it over time, e.g. a slow zoom: `points: [{"at": 2.0, "scale": 1.0}, {"at": 6.0, "scale": 1.15}]`; a slide in from the left: x from minus the project width to 0 within 0.4 s.

**Picture in picture.** `move_clip` or `copy_clip` with `new_track: true` (only a part of the clip: `copy_clip` with `from` and `to`) (or `add_media_clip` on a track above), then one `set_clip` with `corner: "top_right"`, `scale: 0.3` and, if only a part is wanted, `crop` (0 … 1 per side; the corner takes it into account). Its sound comes along: `muted: true` if the same is heard below. Look at it with `look_at`.

**Remove pauses.** `find_pauses` → pass its `pauses` as `ranges` to `cut_ranges` → `check_cuts`.

**Shorten pauses instead of removing them.** `find_pauses` with `keep_ms: 200`: 0.4 s stay of every longer pause, and people still breathe between sentences. This sounds best in conversations.

**Cut a conversation.** 1. `get_transcript` with `speakers: true` shows who says what (S1, S2 …), `find_speakers` who talks when and where they talk over each other. 2. Choose what goes. Keep a question together with its answer, and never cut where two talk at once. 3. `cut_ranges`, all in one call. 4. `level_speakers`: everyone equally loud. 5. `check_cuts`. The names count per recording; ask the user who S1 is if it matters. If each person has their own microphone track, the track already tells who speaks.

**Hide a cough or a knock.** `fill_room_tone` with `ranges`: the room sound of the same recording replaces the sound there, the picture stays. Only between words.

**Holes in the sound.** On a separate audio track, a deleted piece leaves dead silence. `fill_room_tone` without `ranges` lays room sound under every hole.

**Remove slips and filler words.** `get_transcript` with `words: true`. For a repeated sentence keep the last complete version. Pass the time from the start of the first wrong word to the start of the next good word, and leave `snap` on auto.

**Keep only the best parts.** `get_transcript` and `overview`, choose the ranges, then `cut_ranges` with `mode: "keep"`. Start each part at the start of a sentence and end it after one.

**Assemble from several files.** `import_media` for each, look into them with `look_at` + `media_id`, then `add_media_clip` with `source_in` and `duration` in the right order. The main track appends.

**Tidy up.** `list_media` shows with `used` what no clip needs; `remove_media` with `unused: true` takes it out of the project. The files stay on the disk.

**Cut to the beat.** `find_beats` on the music clip; choose every second or fourth beat; trim or split the pictures there with `snap: "frame"`.

**Split a long recording at its scenes.** `find_scenes`, then `split_clip` from back to front: the left part keeps the clip ID, so one ID works for all splits.

**Portrait.** A `warning` from `project_info` or `add_media_clip` says that footage and project do not match: ask the user, or take the aspect it names. To make portrait out of landscape: `set_format` with `aspect: "9:16"` and `fill: true`: every clip fills the height. Then `look_at` one frame per scene; if the person is not in the middle, or two people stand apart, `set_clip` with `clip_ids` and `x`.

**Short clip of 20–60 s.** 1. `get_transcript`; choose one thought that stands on its own and starts strong. 2. `cut_ranges` with `mode: "keep"`; add up the length before. 3. `set_format` as above. 4. `add_text` with `position: "top"`, `animate_in: "slide-left"`, 2–4 s; take the title from what is said and tell the user that you chose it. 5. `check_cuts`, then `look_at` with the title in it.

**Turn a heavy range into one clip.** `flatten` with `from` and `to` renders everything seen and heard there into a new file and puts one clip of it in its place, e.g. after very many small cuts or stacked effects. Do it last: apart from `undo` the inside can no longer be edited. The op `create_compound` also makes one clip, but keeps the content editable.

**Highlights of a game.** `get_loudness` lists `loud_moments`; look at each with `look_at` a second before and after.

**Very short clips.** With cuts closer together than about 0.3 s look at a few seconds at a time: `overview` with `from` and `to`, or `look_at` with `frames`. `list_timeline` and `clip_cuts` of `find_scenes` have the exact places.

**Dark shots.** `find_dark`, then `look_at` with `brighten: true` to see what is in them. That changes only your picture; to change the video use the adjustments of the clip (`ops`).
"#;

const OPS: &str = r#"# Raw operations (apply_ops)

For everything the other tools do not cover. Rules: all times are integers in MICROSECONDS (1 s = 1000000). IDs are strings from list_timeline. The whole list is one undo step; if one op fails, none is applied. Read a clip with `get_clip` first, change the part you need, and send that part back whole: `set_fx`, `set_animations`, `set_keyframes`, `set_text` replace the complete value.

One example each:

```json
{"op":"set_volume","clip":"ID","volume_db":-6.0}
{"op":"set_track_volume","track":"ID","volume_db":-12.0}
{"op":"set_track_flags","track":"ID","locked":true,"hidden":false,"muted":false}
{"op":"insert_track","index":1,"kind":"Video"}
{"op":"remove_track","track":"ID"}
{"op":"rename_track","track":"ID","name":"Music"}
{"op":"move_clip_to_new_track","clip":"ID","index":2,"start":1000000}
{"op":"set_clip_timing","clip":"ID","start":0,"duration":2000000,"source_in":500000}
{"op":"close_gaps","track":null}
{"op":"ripple_range","track":"ID","from":1000000,"to":2000000,"all_tracks":true}
{"op":"set_crop","clip":"ID","crop":{"left":0.1,"right":0.1,"top":0.0,"bottom":0.0}}
{"op":"set_fx","clip":"ID","fx":{"effects":[],"adjust":{"brightness":0.1,"contrast":0.1},"flip_h":false}}
{"op":"set_fx","clip":"ID","fx":{"effects":[],"mask":{"shape":"Rect","cx":0.5,"cy":0.5,"w":0.6,"h":0.6,"rotation_deg":0.0,"feather":0.05,"invert":false}}}
{"op":"set_keyframes","clip":"ID","keyframes":{"Scale":[{"t":0,"v":1.0},{"t":2000000,"v":1.2}]}}
{"op":"set_animations","clip":"ID","anim":{"intro":{"id":"fade","duration":500000},"outro":null,"combo":null}}
{"op":"set_markers","markers":[{"id":1,"at":5000000,"name":"Check this"}]}
{"op":"create_compound","clips":["ID","ID"],"name":"Intro"}
{"op":"dissolve_compound","clip":"ID"}
{"op":"rename","name":"My project"}
```

`set_keyframes`: `t` counts from the clip's start; keys are X, Y, Scale, Rotation, Opacity, Volume. A mask shows only what lies inside it (`invert`: outside); all its fields are needed, center and size are parts of the clip (0 … 1), `shape` is Linear, Mirror, Circle or Rect. `set_markers` replaces all markers: markers are a good way to show the user places you are unsure about. `kind` of a track: Video, Audio, Text, Effect, Filter. Effect and filter IDs: `list_catalog`; an entry looks like {"id":"…","intensity":1.0}.
"#;

pub fn topic(name: &str) -> Option<&'static str> {
    TOPICS.iter().find(|t| t.0 == name).map(|t| t.1)
}

/// All topics in one text (resource)
pub fn all() -> String {
    TOPICS.iter().map(|t| t.1).collect::<Vec<_>>().join("\n")
}

pub fn prompt_info() -> Value {
    json!({
        "name": "edit",
        "title": "Edit with Elapse",
        "description": "Edit the open project, with the guide already loaded",
        "arguments": [{ "name": "task", "description": "What to do, e.g. \"remove the pauses\"", "required": false }]
    })
}

pub fn prompt(task: &str) -> Value {
    let task = if task.trim().is_empty() { "Look at the open project and suggest what to cut." } else { task };
    json!({ "description": "Edit the open project", "messages": [{ "role": "user", "content": { "type": "text", "text": format!("{START}\n{CUTTING}\n{RECIPES}\n---\nTask: {task}") } }] })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instructions_fit_the_clients_limit() {
        assert!(INSTRUCTIONS.len() < 2000, "{}", INSTRUCTIONS.len());
    }

    /// Every example must be an op the editor really takes, otherwise the guide teaches mistakes.
    #[test]
    fn op_examples_parse() {
        let id = "00000000-0000-4000-8000-000000000001";
        let mut n = 0;
        for l in OPS.lines().filter(|l| l.starts_with('{')) {
            let l = l.replace("\"ID\"", &format!("\"{id}\""));
            let r = serde_json::from_str::<cl_core::EditOp>(&l);
            assert!(r.is_ok(), "{l}: {r:?}");
            n += 1;
        }
        assert_eq!(n, 19);
    }

    /// Tool names in the texts exist.
    #[test]
    fn named_tools_exist() {
        let names: Vec<&str> = crate::tools::TOOLS.iter().map(|t| t.name).collect();
        let prefixes = ["get_", "find_", "list_", "add_", "cut_", "split_", "trim_", "check_", "render_", "look_", "import_", "apply_", "move_", "copy_", "animate_", "level_", "fill_", "remove_", "delete_", "compare_"];
        let texts = format!("{INSTRUCTIONS}\n{START}\n{CUTTING}\n{RECIPES}");
        for w in texts.split(|c: char| !(c.is_ascii_lowercase() || c == '_')).filter(|w| prefixes.iter().any(|p| w.starts_with(p))) {
            // parameters of add_text
            if matches!(w, "animate_in" | "animate_out") {
                continue;
            }
            assert!(names.contains(&w), "{w}");
        }
    }
}
