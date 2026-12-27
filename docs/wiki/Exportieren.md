[English](Export) · **Deutsch**

![Das Exportfenster](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/export.jpg)

**Exportieren** oben rechts, oder <kbd>Strg</kbd>+<kbd>E</kbd>.

## Der schnelle Weg

Wähle eine **Plattform** und klicke auf **Exportieren**. Elapse stellt Auflösung, Codec, Qualität und Bildrate so ein, wie die Plattform sie erwartet:

| Plattform | Vorgaben |
|---|---|
| YouTube | 1080p, 1440p, 4K |
| Shorts, TikTok, Reels | 1080×1920 |
| Instagram | Post, 1080×1350 |
| Twitch | Clip, 1080p60 |

Passt das Seitenverhältnis des Projekts nicht zur Plattform, warnt dich Elapse vor dem Start. Stelle das Projekt mit [Schnellaktionen → Hochkant-Layout](Schnellaktionen) auf 9:16 um.

## Die Einstellungen

| Einstellung | Hinweise |
|---|---|
| **Format** | MP4 für fast alles. MOV, MKV, WebM und GIF gibt es auch; WAV, MP3, M4A und FLAC exportieren nur Ton. |
| **Auflösung** | *Projekt* behält, was du für das Projekt eingestellt hast, oder wähle 480p bis 2K (1440p) und 4K (2160p). |
| **Codec** | H.264 läuft überall. HEVC und AV1 geben kleinere Dateien, ProRes ist für die Weiterbearbeitung. |
| **Qualität** | *Empfohlen* passt für Uploads. |
| **Farbe** | Jeder Videoexport ist vom ersten bis zum letzten Bild als Rec. 709 SDR (begrenzter Bereich) markiert. Dateien, die vor 0.18.1 exportiert wurden, konnten ihre Farbangaben mittendrin ändern; exportiere sie neu, wenn eine Plattform sie ablehnt. |
| **Bildrate** | Normalerweise die des Projekts. |
| **Encoder** | *Software (beste Qualität)* ist vorgewählt. Ein Hardware-Encoder ist viel schneller und bei gleicher Qualität etwas größer. |
| **Lautheit** | Bringt den Ton auf den Pegel, den Streaming-Plattformen erwarten. |

Elapse merkt sich deine Wahl: Sobald ein Export gestartet oder eingereiht ist, öffnet sich das nächste Exportfenster mit denselben Einstellungen für Format, Codec, Qualität, Dateigröße, Auflösung, Bildrate, Encoder, Ton und Untertitel und mit dem Ordner, den du gewählt hast – in jedem Projekt und auch nach einem Neustart. **Standard** unten links stellt die Standardeinstellungen wieder her; der Knopf erscheint nur, wenn etwas abweicht.

- Name, Bereich und ein einzelnes Seitenverhältnis gehören zu einem Export und werden nicht behalten. **In Teile aufteilen** und mehrere eingeschaltete Formen bleiben nur, bis du Elapse schließt.
- Eine im Projekt gespeicherte Plattform hat in diesem Projekt Vorrang.
- Passt eine Auflösung oder Bildrate nicht zum nächsten Projekt, gilt wieder *Projekt*; so wird nichts versehentlich vergrößert. Fehlt ein Encoder auf diesem Computer, nimmt Elapse den üblichen, statt eines nicht erreichbaren Ordners den des Projekts. Deine Wahl bleibt erhalten und gilt wieder, wo sie passt.

**Transparentes Video:** ProRes 4444 in MOV oder VP9 in WebM behalten die Transparenz – für Overlays, Bauchbinden und Stream-Alerts.

**Untertitel:** Sie werden so ins Bild eingebrannt, wie du sie im Player siehst, und auf Wunsch zusätzlich als SRT- und VTT-Dateien neben dem Video gespeichert.

**Kapitel:** Deine Marker können als Kapitelliste für die Videobeschreibung geschrieben werden.

**Nur ein Teil:** Setze einen In/Out-Bereich (<kbd>I</kbd> / <kbd>O</kbd>), um nur diesen zu exportieren.

## Hardware-Kodierung

Elapse nutzt den Encoder deiner Grafikkarte – NVIDIA, Intel oder AMD – oder den in Windows eingebauten. **Einstellungen → Leistung → Hardware-Kodierung** legt fest: automatisch, einer der gefundenen Encoder oder Software.

Ist die Hardware-Kodierung nur wegen eines veralteten Grafiktreibers nicht verfügbar, sagt Elapse das einmal. Ein Treiber-Update behebt es.

## In Teile aufteilen

![Aufteilen in Teile und Dateigröße im Exportfenster](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/export-parts.jpg)

Schalte **In Teile aufteilen** ein, um ein Video in einem einzigen Export in mehrere Dateien zu schneiden – zum Beispiel Teile, die du einzeln auf TikTok, Shorts oder Reels hochlädst.

| Aufteilen nach | Was passiert |
|---|---|
| **Anzahl** | Das Video wird in so viele gleich lange Teile geteilt. |
| **Länge** | Jeder Teil bekommt diese Länge; der letzte ist kürzer. Ein Rest von weniger als drei Sekunden wird dem Teil davor hinzugefügt. |
| **Marker** | Ein Schnitt an jedem Marker. Der Markername wird Teil des Dateinamens. |

Die Teile landen in einem Ordner mit dem Namen des Exports: `Name – Teil 01.mp4`, `Name – Teil 02.mp4` und so weiter. Ist ein In/Out-Bereich gesetzt, wird nur dieser Bereich aufgeteilt. Das Exportfenster zeigt, wie viele Teile es werden und wie lang sie sind.

Das ganze Set läuft als ein Eintrag: **Abbrechen** stoppt alles, und wenn ein Teil fehlschlägt, werden die anderen trotzdem fertig. Exportierst du erneut in denselben Ordner, fragt Elapse einmal nach und entfernt dann ältere Teile, die nicht mehr zum Set gehören.

## Dateigröße

Wähle unter **Dateigröße** **Höchstens 10 MB** (oder 25, 50, 100 oder deine eigene Zahl), und die Datei bleibt darunter – praktisch für Messenger und Upload-Grenzen. Elapse berechnet die Bitrate aus Größe und Länge und kodiert in zwei Durchgängen, um sie zu treffen.

- Ist die Größe zu klein, damit die Auflösung noch ordentlich aussieht, exportiert Elapse ein kleineres Bild – ein 4K-Projekt geht auf 1440p, dann 1080p und weiter herunter – und sagt dir vor dem Start, welches.
- Bei **In Teile aufteilen** gilt die Größe für jeden Teil.
- Qualität und Encoder sind fest, solange eine Größe gesetzt ist. Verfügbar für H.264, HEVC, AV1 und VP9.

## Anderes Seitenverhältnis

![Ein 16:9-Projekt, als 9:16 exportiert](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/export-aspect.jpg)

**Seitenverhältnis** macht aus dem Projekt eine Datei in anderer Form, ohne das Projekt selbst anzufassen: 16:9, 9:16, 1:1 oder 4:5. Ein 16:9-Video wird zu einer echten 1080×1920-Datei für TikTok, Shorts oder Reels. Du kannst mehrere Formen zugleich einschalten: Ein Klick auf Exportieren erzeugt dann je Form eine Datei, zum Beispiel das Projekt, wie es ist, und dazu `Name 9x16.mp4`.

- **Füllen** schneidet die Seiten ab, sodass das Bild den ganzen Rahmen ausfüllt.
- **Auto-Reframe** füllt den Rahmen wie Füllen, führt den Ausschnitt aber mit der Handlung im Bild mit. Elapse analysiert zuerst die Clips; das dauert einen Moment. Clips, die du selbst schon animiert hast, bleiben, wie sie sind.
- **Einpassen** behält das ganze Bild und legt eine unscharfe Kopie dahinter.
- Titel, Untertitel und Overlays bleiben im neuen Rahmen.
- Wählst du eine Plattformvorlage, stellt sie ihr Seitenverhältnis für dich ein. **Projekt** lässt die Form, wie sie ist.

Funktioniert zusammen mit **In Teile aufteilen** und **Dateigröße**.

## Mehrere Exporte hintereinander

**In Warteschlange** neben **Exportieren** reiht einen weiteren Export ein, während einer läuft – ein zweites Format, ein anderer Name oder ein anderes Projekt. Jeder Eintrag nimmt in diesem Moment eine Momentaufnahme des Projekts, sodass du weiterarbeiten oder das Projekt wechseln kannst. Die Exporte laufen nacheinander. **Menü → Exporte** zeigt, was läuft und was wartet; wartende Einträge kannst du dort entfernen.

Wartende Exporte bleiben nicht erhalten, wenn du Elapse schließt.

## Während es läuft

Der Export läuft im Hintergrund; du kannst weiterarbeiten. **Menü → Exporte** listet laufende und fertige Exporte. Der Export nutzt immer deine Originaldateien, nie die leichteren Vorschaukopien.
