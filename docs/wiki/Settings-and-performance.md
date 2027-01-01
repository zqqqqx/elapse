**English** · [Deutsch](Einstellungen-und-Leistung)

The gear icon at the top right, or **Menu → Settings**.

## Performance

![Performance settings](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/settings-performance.jpg)

### Proxies

Large recordings – 4K, 60 frames per second, long screen captures – are heavy to play back. With **Use proxies for large videos** on, Elapse builds a lighter copy of each file in the background and plays that instead. Your originals are not touched, and the export always uses them.

- A proxy is built in pieces, starting at the playhead, so it helps within seconds.
- The thin line at the bottom of a clip shows which parts are ready; **Proxies 2 / 5** at the top of the window shows the overall progress.
- Building continues after a restart.

**Quality** sets the size of the proxies: *Fast · 540p*, *Balanced · 720p* or *High · 1080p*. Smaller plays more smoothly on slower computers.

### Automatic preview quality

With **Adjust preview quality automatically during playback** on, the preview drops to half or quarter resolution when your computer gets busy, shown as ½ or ¼ in the player, and returns to full when you stop. The export is not affected.

### Hardware encoding

Which encoder exports use. See [Export](Export#hardware-encoding).

### Cache

Proxies, previews and project images. **Clear cache** frees the space; everything is created again when needed. **Clean up** removes old entries on its own after a time you choose.

## General

![General settings](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/settings-general.jpg)

- **Language:** English or German.
- **Theme:** dark, dark gray, gray, light, or following the system.
- **Accent color:** the color of buttons, selection and the playhead.
- **Arrangement:** where media, player and inspector sit. **Timeline across the full width** stretches the timeline below all of them.
- **Scrollbar in the timeline:** the slim bar at the bottom of the timeline. On by default.
- **Clip gap:** how much space the timeline draws between clips that touch, 0 to 6 pixels. 0 by default, so they sit flush. Display only, your video does not change.
- **Interface:** the size of everything, for small or very large screens.
- **Show projects on startup:** start with the project overview instead of the last project.
- **Go to projects when closing:** the window’s X saves the project and opens the project overview instead of quitting. A second X quits.

## Brand Kit

![Brand Kit in the settings](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/settings-brand.jpg)

Keep what makes your videos yours in one place: up to eight **colors**, a **font** each for titles, text and captions, and your **logo**.

- The colors appear as small swatches next to every color picker.
- The fonts sit at the top of the font list; new plain texts and classic captions start with them.
- **Insert logo** (in the Elements tab and in the command search) puts the logo into the top right corner for the whole video.

The Brand Kit never changes clips you already have.

## The other pages

| Page | What is there |
|---|---|
| **Library** | Order, names and visibility of the library categories |
| **Content** | Content packs on and off, their sources and licenses |
| **Projects** | Project folder, autosave and backups |
| **Edit** | Default lengths for images, texts and transitions; frame rate and channels of new projects |
| **Audio** | Output device |
| **MCP interface** | See [Automation (MCP)](Automation-MCP) |
| **Keyboard shortcuts** | See [Keyboard shortcuts](Keyboard-shortcuts) |
| **Models (local AI)** | See [Installation](Installation#ai-models) |
| **Updates** | Check for updates, and what changed in each version |
| **Plugins and accounts** | See [Plugins](Plugins) |
| **Import** | Which other editors' projects are offered for import |
| **About Elapse** | Version, licenses and **Export log** |
