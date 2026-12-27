[English](Look-and-motion) · **Deutsch**

![Filter, Anpassungen und mehr](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/look-sound.jpg)

## Farbe

Wähle einen Clip und öffne **Anpassen**: **Auto** ganz oben misst den Clip und stellt Helligkeit, Kontrast, Temperatur und Tönung für dich ein; danach kannst du sie nach Belieben ändern.

- **Licht:** Helligkeit, Kontrast, Lichter, Schatten, Verblassen
- **Farbe:** Sättigung, Temperatur, Tönung, Farbton
- **HSL:** ändere einen Farbbereich – zum Beispiel nur das Blau eines Himmels
- Schärfe, Vignette und Körnung

**Filter** sind fertige Looks. Ziehe einen auf einen Clip und stelle seine Stärke dann im Reiter **Effekte** ein. **LUT** im Reiter Filter lädt eine `.cube`-Datei.

Damit mehrere Clips denselben Look bekommen, speichere ihn mit dem Knopf **Look** oben im Inspektor und wende ihn auf andere an. Oder kopiere einen Clip und drücke bei den anderen <kbd>Strg</kbd>+<kbd>Alt</kbd>+<kbd>V</kbd>.

## Zuschnitt

![Zuschnitt-Regler und die Zuschnitt-Leisten im Player](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/crop.jpg)

Wähle ein Video oder Bild und klicke über der Zeitleiste auf **Zuschneiden**, oder öffne **Basis → Zuschnitt**: Vier Regler schneiden den linken, rechten, oberen und unteren Rand ab. Du kannst auch die kleinen Leisten in der Mitte jeder Kante direkt im Player ziehen. Der sichtbare Teil bleibt an seinem Platz und wird nicht größer, ein Zuschnitt verschiebt also nie deinen Bildausschnitt. **Zurücksetzen** bringt das ganze Bild zurück.

Ein Zuschnitt wandert mit **Attribute einfügen** (Transformieren). Er hat keine Keyframes.

## Effekte

Unschärfe, Schärfen, Filmkorn, VHS, Wackeln und mehr. Klicke einen Effekt an, um ihn auf den ausgewählten Clip anzuwenden, oder ziehe ihn auf einen Clip. Ziehst du ihn in freien Platz der Zeitleiste, wird er ein eigener Clip auf einer **Effektspur** und verändert alles darunter, solange er läuft.

## Masken und Überblenden

In **Basis**: Eine lineare, Spiegel-, Kreis- oder Rechteck-Maske begrenzt, was von einem Clip sichtbar ist, und **Deckkraft** blendet ihn mit den Ebenen darunter. Der **Mischmodus** legt fest, wie sich der Clip mit ihnen mischt: Multiplizieren und Abdunkeln machen dunkler, Negativ multiplizieren, Addieren und Aufhellen machen heller, Überlagern und Weiches Licht verstärken den Kontrast, Differenz zeigt, wo sich zwei Ebenen unterscheiden – praktisch für Lichtlecks, Staub-Overlays und Texturen. **Spiegeln** spiegelt das Bild.

## Keyframes

Die kleine Raute neben einem Wert setzt einen Keyframe am Playhead. Setze einen, verschiebe den Playhead, ändere den Wert – Elapse bewegt sich sanft zwischen beiden. Das geht für Position, Größe, Drehung, Deckkraft und Lautstärke. **Keyframe alle** setzt auf einmal einen für die ganze Transformation.

Am ausgewählten Clip in der Zeitleiste erscheint jeder Keyframe als Raute. Klicke eine Raute an, um diesen Keyframe auszuwählen; der Playhead springt darauf, die Werte rechts sind dann seine Werte. <kbd>Entf</kbd> oder <kbd>Rücktaste</kbd> löscht ihn, Ziehen verschiebt ihn auf eine andere Zeit.

## Animationen

Der Reiter **Animation** hat fertige Bewegungen für den Anfang eines Clips (**Rein**), sein Ende (**Raus**) oder beides (**Kombi**): Blenden, Gleiten, Zoomen, Aufploppen.

## Übergänge

Ziehe einen Übergang aus dem Reiter **Übergänge** auf den Schnitt zwischen zwei Clips. Neben Blenden und Wischern gibt es Shader-Übergänge wie Würfel, Schwenk, Zoom-Unschärfe und Glitch. Klicke den Übergang in der Zeitleiste an, um seine Länge zu ändern.
