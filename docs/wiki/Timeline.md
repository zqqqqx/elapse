**English** · [Deutsch](Zeitleiste)

![The timeline](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/timeline.jpg)

## Tracks

A track holds clips of one kind: video, text, effects or audio. Tracks further up cover the ones below.

- The **+** above the track names adds a track.
- Dropping a clip onto a track of the wrong kind creates a matching track right there.
- Drag a track by its name to reorder it. Double-click the name to rename it.
- The icons next to the name lock a track, hide it, mute it or play it solo. Hover over the speaker for the **Track volume**: it makes every clip on the track louder or quieter, on top of each clip's own volume. Double-click the slider to go back to 0 dB.

## Moving around

| Do this | To |
|---|---|
| Click in the ruler | Place the playhead (stops playback) |
| <kbd>Space</kbd> | Play / pause; hold while playing for 2× |
| <kbd>←</kbd> / <kbd>→</kbd> | One frame back / forward |
| <kbd>Home</kbd> / <kbd>End</kbd> | Jump to the start / end |
| <kbd>J</kbd> / <kbd>K</kbd> / <kbd>L</kbd> | Play backward / stop / forward; press again to go faster |
| <kbd>Ctrl</kbd> + mouse wheel | Zoom the timeline. The playhead stays where it is, so put it on the spot you want to look at. |
| Bar at the bottom of the timeline | Move the view left and right |

Dragging the playhead or holding the arrow keys shows the frames in between; Elapse keeps about a second of frames around the playhead ready. This works best with preview copies (proxies) switched on.

## Cutting

| Do this | To |
|---|---|
| <kbd>Ctrl</kbd>+<kbd>B</kbd> | Split at the playhead |
| <kbd>Q</kbd> / <kbd>W</kbd> | Delete everything left / right of the playhead in the clip |
| <kbd>Del</kbd> | Delete the selection |
| <kbd>Shift</kbd>+<kbd>Del</kbd> | Delete and close the gap |
| Drag a clip's edge | Trim |
| <kbd>Ctrl</kbd>+<kbd>C</kbd> / <kbd>X</kbd> / <kbd>V</kbd> / <kbd>D</kbd> | Copy / cut / paste / duplicate |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>V</kbd> | Paste only the settings of the copied clip (look, sound, animation) |
| <kbd>V</kbd> | Disable a clip without deleting it |

Drag across empty space to select several clips with a frame, or click with <kbd>Ctrl</kbd> held. <kbd>Ctrl</kbd>+<kbd>G</kbd> groups the selection so it moves as one.

A **compound clip** goes further: select clips, even on several tracks, and choose **Create compound clip** (<kbd>Alt</kbd>+<kbd>G</kbd>). They become one clip that you move, trim, fade, blend and give effects like any video. Elapse renders its content in the background; a line on the clip shows the progress. Double-click it to open it and edit inside – the bar above the timeline shows where you are and takes you back. **Dissolve compound clip** puts the clips back. The renders are large; **Settings → Performance** shows how much space they take and removes the ones no longer used.

To swap the footage of a clip, hold <kbd>Alt</kbd> and drop a file on it, or right-click the clip and choose **Replace clip …**. The clip keeps its place, effects, look, keyframes, fades and transition. A shorter file shortens the clip; a longer one keeps the clip's length. Cut-out masks and other things made from the old footage are removed.

## Magnet and snapping

The two toggles at the right above the tracks change how clips behave:

- **Magnet** (<kbd>P</kbd>): clips on the main track always sit next to each other. Deleting one closes the gap, inserting one makes room.
- **Snapping** (<kbd>N</kbd>): clips and the playhead catch on to clip edges, the playhead and beats.

## Markers and chapters

<kbd>M</kbd> sets a marker at the playhead. Double-click it to give it a name and a note. The **Markers** tab of the project panel lists them all, and **Copy chapters** puts them on the clipboard as a chapter list for a video description.

## In/Out range

<kbd>I</kbd> and <kbd>O</kbd> mark a range. You can loop it while you fine-tune a cut, and export only that part.

## Speed

Select a clip and open the **Speed** tab on the right: 0.1× to 10×, a speed curve for ramps, reverse, and smooth slow motion with interpolated frames. A freeze frame holds the picture at the playhead. To only watch faster or slower without changing the clip, use the playback speed in the [player](The-editor).

If a slower clip no longer fits before the next one, it moves to a free track above, or to a new one, and keeps its start; its sound goes to a free or new audio track when it needs the room. Without the magnet, the clips behind it stay as they are. With the magnet on, the main track closes the gap, also when a clip gets faster, and sound and titles grouped with the clips behind move along; if there is no room, they go to another track. A sound that starts earlier than its picture loses the part that would lie before the start of the timeline; Undo brings it back. Clips on locked tracks stay. The same happens when you type another duration under **Timing**.

## Undo

<kbd>Ctrl</kbd>+<kbd>Z</kbd> and <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Z</kbd>. The **History** tab of the project panel lists every step, and you can click one to go back to it.
