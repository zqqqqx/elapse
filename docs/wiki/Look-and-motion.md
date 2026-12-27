**English** · [Deutsch](Look-und-Bewegung)

![Filters, adjustments and more](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/look-sound.jpg)

## Color

Select a clip and open **Adjust**: **Auto** at the top measures the clip and sets brightness, contrast, temperature and tint for you; change them afterwards as you like.

- **Light:** brightness, contrast, highlights, shadows, fade
- **Color:** saturation, temperature, tint, hue
- **HSL:** change one color range – for example only the blues of a sky
- sharpness, vignette and grain

**Filters** are ready-made looks. Drag one onto a clip, then set its strength in the **Effects** tab. **LUT** in the Filters tab loads a `.cube` file.

To give several clips the same look, save it with the **Look** button at the top of the inspector and apply it to others, or copy a clip and use <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>V</kbd> on the others.

## Crop

![Crop sliders and the crop bars in the player](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/crop.jpg)

Select a video or image and click **Crop** above the timeline, or open **Basic → Crop**: four sliders cut away the left, right, top and bottom edge. You can also drag the small bars at the middle of each edge right in the player. The part that stays visible does not move or grow, so a crop never shifts your framing. **Reset** brings the full picture back.

A crop travels with **Paste attributes** (Transform). It has no keyframes.

## Effects

Blur, sharpen, pixelate, film grain, VHS, shake and more. Click an effect to apply it to the selected clip, or drag it onto a clip. Dragged into free space of the timeline, it becomes its own clip on an **effect track** and changes everything below it for as long as it lasts.

## Masks and blending

In **Basic**: a linear, mirror, circle or rectangle mask limits what is visible of a clip, and **Opacity** blends it with the layers below. **Blend mode** decides how the clip mixes with them: Multiply and Darken darken, Screen, Add and Lighten brighten, Overlay and Soft light add contrast, Difference shows where two layers differ – useful for light leaks, dust overlays and textures. **Flip** mirrors the picture.

## Keyframes

The small diamond next to a value sets a keyframe at the playhead. Set one, move the playhead, change the value – Elapse moves smoothly between the two. This works for position, size, rotation, opacity and volume. **Keyframe all** sets one for the whole transform at once.

On the selected clip in the timeline, each keyframe shows as a diamond. Click a diamond to select that keyframe; the playhead jumps onto it, so the values on the right are its values. <kbd>Del</kbd> or <kbd>Backspace</kbd> removes it, dragging moves it to another time.

## Animations

The **Animation** tab has finished movements for a clip's start (**In**), its end (**Out**) or both (**Combo**): fades, slides, zooms, pops.

## Transitions

Drag a transition from the **Transitions** tab onto the cut between two clips. Besides fades and wipes there are shader transitions such as cube, whip pan, zoom blur and glitch. Click the transition in the timeline to change its length.
