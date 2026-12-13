**English** · [Deutsch](Schnellaktionen)

![The Quick Actions menu](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/tools.jpg)

The lightning icon above the tracks opens **Quick Actions**: one click for jobs that otherwise take an evening. Each action is one undo step, so you can try it and take it back with <kbd>Ctrl</kbd>+<kbd>Z</kbd>. An entry is gray when the current selection does not fit – for example, the sound actions need a clip with sound.

## Sound and speech

| Action | What it does |
|---|---|
| **Remove pauses (jump cuts)** | Finds the silent parts of the selected clip and cuts them out. |
| **Remove filler words (uh, um)** | Lets the local speech model find filler words and cuts them out. Needs a caption model, see [Installation](Installation#ai-models). |
| **Lower music under speech (auto-ducking)** | Turns the music down while someone speaks and back up in the gaps. |
| **Find highlights (loud moments → markers)** | Sets a marker at every loud moment of a long recording, so you can jump from one to the next. |

## Several recordings

| Action | What it does |
|---|---|
| **Sync selection by audio** | Lines up recordings of the same moment – camera, screen, separate microphone – by their sound. |
| **Start multicam edit** | Plays the synced recordings together; press <kbd>1</kbd>–<kbd>9</kbd> while it plays to cut to that camera. |
| **Import speaker recordings** | Brings in recordings with one audio file per speaker, each on its own track. |

## Picture and format

| Action | What it does |
|---|---|
| **Zoom punch-in at the playhead** | A short zoom to stress a moment. |
| **Vertical layout (9:16, facecam on top)** | Rebuilds a wide recording for Shorts, TikTok and Reels: gameplay or screen below, your camera on top. |
| **Layout** | Split screen and picture-in-picture, see below. |
| **Thumbnail …** | Opens the thumbnail tool, see below. |
| **Create recap from markers** | Builds a short version from the parts you marked. |

## Layouts

![Split screen and picture-in-picture](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/layouts.jpg)

Put two to four clips on tracks above each other, move the playhead onto them and choose **Quick Actions → Layout**:

| Clips | Layouts |
|---|---|
| 2 | **Side by side**, **Stacked**, **Picture in picture** in any of the four corners |
| 3 | **One large, two on the right**, **Three columns** |
| 4 | **Grid 2×2** |

Each clip is scaled and cropped so that it fills its cell without being stretched. The lower track comes first. With clips selected, the layout uses exactly those; without a selection it takes the videos at the playhead. One click is one undo step, and **Reset layout** brings the clips back to full size. Position, size and rotation keyframes of the clips are removed, because the layout applies to the whole clip.

## Thumbnail tool

![The thumbnail tool](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/thumbnail.jpg)

**Quick Actions → Thumbnail …** builds a 1280×720 preview picture without leaving Elapse:

1. **Frame:** the picture at the playhead; the slider picks a better moment.
2. **Cut out person:** removes the background around the person. Choose what goes behind – the original, a blurred or darkened version, or a color – and add an outline. Needs the cut-out model from **Settings → Models (local AI)**.
3. **Text:** type a title, pick a template, set the size and choose one of nine positions.
4. **Save PNG.**

Your project is not changed by any of this.
