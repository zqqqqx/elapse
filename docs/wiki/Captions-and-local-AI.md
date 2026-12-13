**English** · [Deutsch](Untertitel-und-lokale-KI)

Everything on this page runs on your computer. Nothing is uploaded, and Elapse contains no generative AI: it does not invent pictures, voices or text.

The models are a separate download – see [Installation](Installation#ai-models).

## Automatic captions

![The Captions tab](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/captions.jpg)

1. Open the **Captions** tab.
2. Choose the **Source**: the whole project or only the selected clip.
3. Pick a **Style** – classic, bold, word by word, in a box and more.
4. Click **Generate captions**.

The captions appear as clips on a text track. Click one to correct a word; drag its edges to change the timing.

| Setting | Meaning |
|---|---|
| **Speech recognition** | *Automatic* uses Parakeet for the 25 European languages it knows and Whisper for all others. You can force either one. |
| **Language** | *Automatic* detects it. Set it by hand if a short clip is recognized wrongly. |

### Karaoke captions

The styles **Karaoke** and **Karaoke fill** highlight the word that is being spoken – the second one keeps the words already spoken highlighted. Captions made with Parakeet know the exact time of every word; for other captions the words are spread evenly over the line. Any text clip can switch this on under **Text → Karaoke** in the inspector, where you also choose the highlight color.

You can also import an existing `.srt` file or add captions by hand. On export, captions can be burned into the picture, saved next to the video as an SRT or VTT file, or both.

**Translate captions …** makes a second caption track in the other language, German to English or English to German. It runs on your computer; the first time, Elapse offers the language model (about 215 MB) under **Settings → Models (local AI)**. The original captions stay as they are. Read the result once: a short line can come out wrong.

## Remove a background

Select a clip and open **Smart → Cutout**. Choose **Person** and Elapse cuts out the person without a green screen (video clips). For a real green screen choose **Color** and pick the color with the eyedropper – this works on images too.

Choose **Object** to cut out anything else: click the object in the player – every further click adds a part, **Alt+click** or a right-click removes one, and dragging draws a frame around it. Press **Esc** and Elapse follows the object through the clip in the background; the inspector shows the progress, and playback pauses the tracking. This needs the model *SAM 2.1 Tiny*. On Windows, the optional *Graphics card acceleration* (same place) makes tracking many times faster; without it the processor needs a few seconds per frame.

Both ways share the rows below: **Background** (transparent, blurred, a color, or an outline – the outline also without the background), **Feather**, **Shift edge** to grow or shrink the visible area, and **Invert**.

## Censor a face, a plate or a name

![A censored area that follows a person](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/censor.jpg)

Select the clip, open **Smart → Censor …** and drag a frame around what must not be seen. Elapse follows it through the clip and covers it – pixelated or blurred, as a rectangle or an ellipse. Add as many areas as you need.

- The strength has a floor: a covered face stays unrecognizable even at the lowest setting.
- If the subject leaves the picture or tracking loses it, the area stays where it was. Check the result once from start to end.
- Drag the area in the player to move or resize it; **Track** off keeps it in one place.

## Clean up sound

In the **Audio** tab of a clip: **Reduce noise**, remove **Hum**, **Rumble & wind** and **Clicks**, and **Enhance voice**. See [Audio](Audio).

## More helpers in the Smart tab

| Helper | What it does |
|---|---|
| **Stabilize** | Steadies shaky footage. |
| **Auto reframe** | Follows the subject when you turn a wide video into 9:16. |
| **Split scenes** | Cuts a long file at every scene change. |
| **Reduce noise / Remove flicker** | Cleans up dark or flickering footage. |

**Track object** follows something that moves through the picture, and beat detection lets clips snap to the beat of your music.
