**English** · [Deutsch](Automatisierung-MCP)

Elapse can be controlled by other programs through the Model Context Protocol (MCP) – for example by an assistant that reads your timeline and makes edits you ask for. This is optional and **off** by default.

## With the app running

1. Open **Settings → MCP interface** and switch it on.
2. Use the copy button to get a ready-made configuration for your client.

The interface listens only on your own computer (`127.0.0.1`) and requires a token, which you can replace at any time with **Create new token**. Set it to **read-only** if a program should look at your project but not change it.

The token stays the same when you restart Elapse, so you set up your client once.

For clients that are set up on the command line or with a file (replace `TOKEN`):

```sh
# Claude Code
claude mcp add --transport http elapse http://127.0.0.1:7316/mcp --header "Authorization: Bearer TOKEN"
```

```toml
# Codex, ~/.codex/config.toml
[mcp_servers.elapse]
url = "http://127.0.0.1:7316/mcp"
http_headers = { Authorization = "Bearer TOKEN" }
```

Any other client that speaks MCP over HTTP works the same way.

### Pictures and transcript

An agent usually sends what it reads to an AI service on the internet. With **Pictures and transcript for agents** (Settings → MCP interface) it may look at frames and read what is said; this is on by default once you switch on the MCP server, which itself is off. If you do not want that, switch it off: the agent then works with pauses, scenes, beats and loudness, which are only numbers. Speech is always recognized on your own computer. Names of files, the texts on your timeline and the project itself are visible to a connected client either way.

### You see what the agent does

While a client is working, a violet playhead marked **Agent** shows where it is and what it is doing, changed clips light up, and a small picture in the player shows what it is looking at. The timeline and your own playhead go there too, so the player shows each change, unless you are scrolling, dragging or playing at that moment. To keep your playhead where it is, switch off **Playhead follows the agent** in Settings → MCP interface. A second after the last action all of it is gone. You steer the agent in its own program and can go on editing; a cut of the agent never lands on a timeline you have changed in the meantime.

**In the background.** Tell the agent in its program to work in the background, and timeline, playhead and player stay where you are; only the marks in the timeline show what it does. The agent offers this by itself when it notices that you are editing too. While you do, your view stays put anyway, Ctrl+Z takes back your own steps and keeps the agent's, and the agent reads the timeline again before it cuts at places you have moved. If both of you changed the same clip, use the history to go back.

**When you open another project.** If you leave a project while an agent is working in it, Elapse asks what should happen: **Let it go on here** (it works on in the background and Elapse saves the project), **Take it along** (it works in the project you open next) or **Stop it**. **Do not ask again** keeps the answer; you change it in Settings → MCP interface. When you open the project again you see the agent's work live and can undo it step by step.

**Several agents at once.** Each connected agent works in one project, and different agents can work in different ones. A robot with a number in the title bar shows how many projects agents have open besides yours; click it to see them, open one or stop its agent. On the start page these projects are marked **Agent**; they cannot be renamed or deleted until the agent is stopped or half an hour has passed without any work. If you quit Elapse while agents work, it asks first. Everything is saved either way.

**Projects by name.** You can tell an agent "cut the project Holiday" or "start a new project". It opens it in the background and leaves your window alone. For that it sees the names of all your projects. To forbid it, switch off **Agents may open other projects** in Settings → MCP interface.

**When an answer gets lost.** An agent can name each change with a `request_id`. If it then repeats the call with the same name, Elapse does not make the change twice but returns the first result. Elapse remembers this until you close it. Work that takes long answers with a job number, which the agent uses to ask for the result.

Changes made over MCP are ordinary edit steps: they appear in the history and <kbd>Ctrl</kbd>+<kbd>Z</kbd> takes them back.

## Without a window

For scripts and batch work, Elapse can serve one project file directly:

```json
{ "mcpServers": { "elapse": { "command": "elapse", "args": ["--mcp", "/path/to/project.elapse"] } } }
```

## What a client can do

| Tool | Purpose |
|---|---|
| `guide` | How Elapse works and how to cut cleanly: the agent reads it by itself |
| `project_info`, `list_timeline`, `get_clip`, `list_media`, `list_fonts`, `list_catalog` | Read the project |
| `get_transcript`, `find_speakers`, `find_pauses`, `find_beats`, `get_loudness` | Hear: words with times, who speaks when, silence, music, volume |
| `level_speakers`, `fill_room_tone` | Clean sound: everyone equally loud, room sound instead of dead silence or a cough |
| `overview`, `look_at`, `find_scenes`, `compare_frames` | See: film strip with loudness and words, single frames (dark ones lifted if wanted), scene changes, how alike two moments are |
| `find_dark`, `find_flicker` | Dark stretches, and fast flicker that can be dangerous for people with photosensitive epilepsy (a hint, not a medical test) |
| `import_media`, `add_media_clip`, `add_text` | Add material, with a hint when a portrait video meets a landscape project or the other way round |
| `remove_media` | Take unused media out of the project; the files stay on your disk |
| `cut_ranges` | Remove many ranges at once, or keep only them; never inside a word, all as one step |
| `split_clip`, `trim_clip`, `delete_clip` | Cut by hand, delete one or many clips in one step |
| `move_range`, `move_clip`, `copy_clip`, `animate_clip` | Change the order, also at random, move in time and between tracks, copy, move within the picture |
| `set_clip`, `set_transition`, `set_format` | Volume, fades, speed, position, text, transitions, format |
| `flatten` | Render a range into one new video clip in its place; final apart from undo, the original files stay. Right after the range, denoise, echo and voice filters may sound different for a fraction of a second, and empty areas become black, also in a transparent export |
| `check_cuts`, `render_preview` | Check the cuts and the result: gaps, halved words and clicks first, equal findings together, whole kinds can be left out |
| `export` | Write the finished video; existing files are not replaced without asking, and it warns about fast flicker |
| `apply_ops` | Any edit operation the editor itself uses, several at once, all or nothing |
| `list_projects`, `open_project` | Find a project and work in it, or in a new one, without changing your window |
| `work_in_background` | Work without moving your timeline, playhead and player |
| `undo`, `redo`, `history` | Step through the edit history; your own steps are safe from the agent |
| `job_status`, `cancel_job` | Follow or cancel long work |
