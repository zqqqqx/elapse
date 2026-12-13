**English** · [Deutsch](Projekte-und-Sicherungen)

![The project overview](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/projects.jpg)

## The project overview

The house icon at the top left takes you to your projects: search, open, duplicate, rename, or move one to the trash. **Project folder** opens the folder on disk; you can choose another one under **Settings → Projects**.

A project is a single `.elapse` file (projects from Cutline end in `.cutline` and open the same way). It stores your edit, not your footage – the video files stay where they are. The file is plain JSON, so nothing locks you in.

A project from an older version is converted the first time you open it. Elapse keeps the file as it was next to it, with the old format number at the end of the name (for example `name.cutline.v6`). Older versions of Elapse cannot open a project saved by a newer one.

## Saving

Elapse saves on its own while you work, in the background. On top of that it keeps **backups**: by default one every five minutes, the last 30. **Menu → Backups** lists them and restores one with a click.

## Missing media

If you moved or renamed a file, its clips are kept and shown as missing. **Menu → Relink media** lets you point to the new place.

## Templates

**Menu → Save as template** keeps a project – or just an intro, an end card, a lower third – for reuse. **Insert from template** drops one into the current project; the project overview offers templates when you create a new project.

## Archive a project

**Menu → Archive project** copies the project together with every file it uses into one folder – media, fonts, cut-out masks and LUT files. Use it to move a project to another computer or to store a finished video with everything it needs.

## Import from another editor

**Menu → Import project from another app** brings in projects from CapCut and from Final Cut Pro (FCPXML). The import shows each step and can be cancelled. At the end you see what came across and what did not. Clips whose file is missing are kept and can be relinked.

## Where your data is

| | Windows | Linux |
|---|---|---|
| Projects, settings, your library | `%APPDATA%\Elapse` | `~/.local/share/elapse` or the folder set in `ELAPSE_HOME` |

Preview copies and thumbnails can be removed at any time under **Settings → Performance → Clear cache**; Elapse builds them again when needed.
