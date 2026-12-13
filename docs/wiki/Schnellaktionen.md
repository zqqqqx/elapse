[English](Quick-Actions) · **Deutsch**

![Das Menü Schnellaktionen](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/tools.jpg)

Das Blitz-Symbol über den Spuren öffnet die **Schnellaktionen**: ein Klick für Aufgaben, die sonst einen ganzen Abend dauern. Jede Aktion ist ein Schritt zum Rückgängigmachen. Du kannst sie also ausprobieren und mit <kbd>Strg</kbd>+<kbd>Z</kbd> zurücknehmen. Ein Eintrag ist grau, wenn die aktuelle Auswahl nicht passt – die Ton-Aktionen brauchen zum Beispiel einen Clip mit Ton.

## Ton und Sprache

| Aktion | Was sie macht |
|---|---|
| **Pausen entfernen (Jump Cuts)** | Findet die stillen Stellen des ausgewählten Clips und schneidet sie heraus. |
| **Füllwörter entfernen (äh, ähm, uh, um)** | Lässt das lokale Sprachmodell Füllwörter finden und schneidet sie heraus. Braucht ein Untertitel-Modell, siehe [Installieren](Installieren#ki-modelle). |
| **Musik unter Sprache absenken (Auto-Ducking)** | Dreht die Musik leiser, solange jemand spricht, und in den Pausen wieder auf. |
| **Highlights finden (laute Momente → Marker)** | Setzt in einer langen Aufnahme an jedem lauten Moment einen Marker, damit du von einem zum nächsten springen kannst. |

## Mehrere Aufnahmen

| Aktion | Was sie macht |
|---|---|
| **Auswahl per Ton synchronisieren** | Richtet Aufnahmen desselben Moments – Kamera, Bildschirm, separates Mikrofon – anhand ihres Tons aus. |
| **Multicam-Schnitt starten** | Spielt die synchronisierten Aufnahmen zusammen ab; drücke während der Wiedergabe <kbd>1</kbd>–<kbd>9</kbd>, um auf diese Kamera zu schneiden. |
| **Sprecher-Aufnahmen importieren …** | Holt Aufnahmen mit je einer Audiodatei pro Sprecher herein, jede auf einer eigenen Spur. |

## Bild und Format

| Aktion | Was sie macht |
|---|---|
| **Zoom-Punch-in am Playhead** | Ein kurzer Zoom, um einen Moment zu betonen. |
| **Hochkant-Layout (9:16, Facecam oben)** | Baut eine breite Aufnahme für Shorts, TikTok und Reels um: Gameplay oder Bildschirm unten, deine Kamera oben. |
| **Layout** | Splitscreen und Bild-in-Bild, siehe unten. |
| **Thumbnail …** | Öffnet das Thumbnail-Werkzeug, siehe unten. |
| **Rückblick aus Markern erstellen** | Baut aus den markierten Teilen eine Kurzfassung. |

## Layouts

![Splitscreen und Bild-in-Bild](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/layouts.jpg)

Lege zwei bis vier Clips auf Spuren übereinander, setze den Playhead auf sie und wähle **Schnellaktionen → Layout**:

| Clips | Layouts |
|---|---|
| 2 | **Nebeneinander**, **Übereinander**, **Bild-in-Bild** in jeder der vier Ecken |
| 3 | **Einer groß, zwei rechts**, **Drei Spalten** |
| 4 | **Raster 2×2** |

Jeder Clip wird so skaliert und zugeschnitten, dass er seine Zelle füllt, ohne verzerrt zu werden. Die untere Spur kommt zuerst. Sind Clips ausgewählt, nutzt das Layout genau diese; ohne Auswahl nimmt es die Videos am Playhead. Ein Klick ist ein Schritt zum Rückgängigmachen, und **Layout zurücksetzen** bringt die Clips auf volle Größe zurück. Keyframes für Position, Größe und Drehung der Clips werden entfernt, weil das Layout für den ganzen Clip gilt.

## Thumbnail-Werkzeug

![Das Thumbnail-Werkzeug](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/thumbnail.jpg)

**Schnellaktionen → Thumbnail …** baut ein Vorschaubild mit 1280×720, ohne Elapse zu verlassen:

1. **Stelle:** das Bild am Playhead; mit dem Regler findest du einen besseren Moment.
2. **Person freistellen:** entfernt den Hintergrund um die Person. Wähle, was dahinter liegt – das Original, eine weichgezeichnete oder abgedunkelte Version oder eine Farbe – und füge eine Kontur hinzu. Braucht das Freistellen-Modell unter **Einstellungen → Modelle (lokale KI)**.
3. **Text:** tippe einen Titel, wähle eine Vorlage, stelle die Größe ein und such dir eine von neun Positionen aus.
4. **PNG speichern.**

Dein Projekt wird dadurch nicht verändert.
