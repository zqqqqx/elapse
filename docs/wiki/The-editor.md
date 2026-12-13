**English** · [Deutsch](Der-Editor)

![The Elapse editor](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/editor.jpg)

The window has four areas. A guided tour points each one out; start it any time with **Menu → Tour**.

## Left: your material

The bar at the far left switches between tabs:

| Tab | Contains |
|---|---|
| **Media** | The files of this project, and the library with stock media |
| **Audio** | Sound effects, music and your recordings |
| **Text** | Text templates, text effects and fonts |
| **Elements** | Stickers, shapes, arrows, animated elements and emoji |
| **Effects** | Picture effects such as blur, film grain or shake |
| **Transitions** | Fades, wipes and shader transitions between two clips |
| **Filters** | Color looks, and your own LUT files |
| **Captions** | Automatic captions and their styles |

Every tab has a search field, favorites (the star) and recently used items. Drag anything onto the timeline to use it.

## Middle: the player

![The player](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/player.jpg)

The player shows all layers together, exactly as they will be exported. Click something in the picture to move, scale or rotate it directly. Below the picture:

- the current time and the length of the project
- the speaker sets the playback volume: click to mute, hover for the slider, or turn the mouse wheel over it. This only changes how loud Elapse plays, not your project or the export
- play / pause (<kbd>Space</kbd>); hold <kbd>Space</kbd> while it plays for double speed until you let go
- playback speed, 0.25× to 2×, with sound at its normal pitch. Like the volume, this only changes the preview, not your project or the export
- aspect ratio of the project (16:9, 9:16 and others)
- preview quality – **Full**, or lower if your computer is busy
- scopes: a brightness histogram and an RGB parade of the picture, for judging exposure and color
- zoom of the picture, a preview in its own window for a second screen, and the large player (<kbd>F</kbd>)

## Right: the inspector

With nothing selected, the inspector shows the project: name, format, resolution, frame rate, the edit history and the markers. With a clip selected it shows that clip:

![Inspector tabs](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/inspector.jpg)

| Tab | What you set there |
|---|---|
| **Basic** | Size, position, rotation, opacity, flip, mask |
| **Audio** | Volume, fades, noise clean-up, voice enhancement |
| **Effects** | Filters, effects and LUT on this clip |
| **Adjust** | Light and color |
| **Smart** | Cutout (person, object or green screen), stabilization, auto reframe, scene split |
| **Animation** | In, out and combo animations |
| **Speed** | Speed, speed curve, reverse, exact timing |

Every value field accepts typing: double-click the number, type, and press <kbd>Enter</kbd>. <kbd>Esc</kbd> discards what you typed. The small diamond next to a value adds a keyframe.

## Bottom: the timeline

Tracks from top to bottom are layers from front to back. See [Timeline](Timeline).

## The menu

![The menu](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/menu.jpg)

**Menu** at the top left holds everything about the project as a whole: open and save, import, export, templates, archiving, relinking media, backups, interface size and the settings.

## Find any command

<kbd>Ctrl</kbd>+<kbd>K</kbd> opens the command search. Type a few letters of what you want to do – "split", "export", "layout" – and press <kbd>Enter</kbd>. Every command of the menu and the Quick Actions is in there, with its shortcut next to it.

## Make it yours

Under **Settings → General** you choose language, theme, accent color and the arrangement of the areas. **Menu → Edit layout** lets you resize and move them freely.

![General settings](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/settings-general.jpg)
