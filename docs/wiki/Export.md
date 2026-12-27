**English** · [Deutsch](Exportieren)

![The export window](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/export.jpg)

**Export** at the top right, or <kbd>Ctrl</kbd>+<kbd>E</kbd>.

## The quick way

Choose a **Platform** and click **Export**. Elapse sets resolution, codec, quality and frame rate to what that platform expects:

| Platform | Presets |
|---|---|
| YouTube | 1080p, 1440p, 4K |
| Shorts, TikTok, Reels | 1080×1920 |
| Instagram | post, 1080×1350 |
| Twitch | clip, 1080p60 |

If the project's aspect ratio does not match the platform, Elapse warns you before it starts. Switch the project to 9:16 with [Quick Actions → Vertical layout](Quick-Actions).

## The settings

| Setting | Notes |
|---|---|
| **Format** | MP4 for almost everything. MOV, MKV, WebM and GIF are there too; WAV, MP3, M4A and FLAC export sound only. |
| **Resolution** | *Project* keeps what you set for the project, or choose 480p up to 2K (1440p) and 4K (2160p). |
| **Codec** | H.264 plays everywhere. HEVC and AV1 give smaller files, ProRes is for further editing. |
| **Quality** | *Recommended* is right for uploads. |
| **Color** | Every video export is marked Rec. 709 SDR (limited range) from the first to the last frame. Files exported before 0.18.1 could change their color tags in the middle; export them again if a platform rejects them. |
| **Frame rate** | Normally that of the project. |
| **Encoder** | *Software (best quality)* is preselected. A hardware encoder is much faster and slightly larger at the same quality. |
| **Loudness** | Brings the sound to the level streaming platforms expect. |

Elapse remembers what you chose: once an export is started or queued, the next export window opens with the same format, codec, quality, file size, resolution, frame rate, encoder, sound and subtitle options, and the folder you picked – in every project and after a restart. **Defaults** at the bottom left brings back the standard settings; it appears only when something differs.

- Name, range and a single aspect ratio belong to one export and are not kept. **Split into parts** and several switched-on shapes stay only until you close Elapse.
- A platform saved in the project comes first in that project.
- A resolution or frame rate that does not suit the next project falls back to *Project*, so nothing is enlarged by accident. An encoder that is missing on this computer is replaced by the usual one, a folder that cannot be reached by the project's. Your choice stays and returns where it fits again.

**Transparent video:** ProRes 4444 in MOV or VP9 in WebM keep transparency – for overlays, lower thirds and stream alerts.

**Captions:** burned into the picture as you see them in the player, and optionally saved next to the video as SRT and VTT files.

**Chapters:** your markers can be written as a chapter list for the video description.

**Only a part:** set an In/Out range (<kbd>I</kbd> / <kbd>O</kbd>) to export just that.

## Hardware encoding

Elapse uses the encoder of your graphics card – NVIDIA, Intel or AMD – or the one built into Windows. **Settings → Performance → Hardware encoding** chooses: automatic, one of the encoders found, or software.

If hardware encoding is unavailable only because the graphics driver is outdated, Elapse says so once. Updating the driver fixes it.

## Split into parts

![Split into parts and file size in the export window](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/export-parts.jpg)

Switch on **Split into parts** to cut one video into several files in a single export – for example parts you upload one by one to TikTok, Shorts or Reels.

| Split by | What happens |
|---|---|
| **Count** | The video is divided into that many parts of equal length. |
| **Length** | Each part gets this length; the last one is shorter. A leftover of less than three seconds is added to the part before it. |
| **Markers** | A cut at every marker. The marker name becomes part of the file name. |

The parts go into a folder named after the export: `Name – Part 01.mp4`, `Name – Part 02.mp4`, and so on. With an In/Out range set, only that range is split. The export window shows how many parts there will be and how long they are.

The whole set runs as one entry: **Cancel** stops all of it, and if one part fails the others still finish. Exporting again into the same folder asks once and then removes older parts that no longer belong to the set.

## File size

Under **File size**, choose **At most 10 MB** (or 25, 50, 100, or your own number) and the file stays below it – handy for messengers and upload limits. Elapse works out the bitrate from the size and the length and encodes in two passes to hit it.

- If the size is too small for the resolution to look decent, Elapse exports a smaller picture – a 4K project steps down to 1440p, then 1080p and further – and tells you which one before you start.
- With **Split into parts**, the size applies to each part.
- Quality and encoder are fixed while a size is set. Available for H.264, HEVC, AV1 and VP9.

## Another aspect ratio

![A 16:9 project exported as 9:16](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/export-aspect.jpg)

**Aspect ratio** turns the project into a file of another shape without touching the project itself: 16:9, 9:16, 1:1 or 4:5. A 16:9 video becomes a real 1080×1920 file for TikTok, Shorts or Reels. You can switch on several shapes at once: one click on Export then makes one file per shape, for example the project as it is plus `Name 9x16.mp4`.

- **Fill** crops the sides so the picture covers the whole frame.
- **Auto reframe** fills the frame like Fill, but moves the crop along with the action in the picture. Elapse analyses the clips first; this takes a moment. Clips you already animated yourself stay as they are.
- **Fit** keeps the whole picture and puts a blurred copy of it behind.
- Titles, captions and overlays stay inside the new frame.
- Picking a platform template sets its ratio for you. **Project** leaves the shape as it is.

Works together with **Split into parts** and **File size**.

## Several exports in a row

**Add to queue** next to **Export** lines up another export while one is running – a second format, another name, or another project. Each entry takes a snapshot of the project at that moment, so you can keep editing or switch projects. The exports run one after another. **Menu → Exports** shows what is running and what is waiting; waiting entries can be removed there.

Waiting exports are not kept when you close Elapse.

## While it runs

The export runs in the background; you can keep working. **Menu → Exports** lists running and finished exports. The export always uses your original files, never the lighter preview copies.
