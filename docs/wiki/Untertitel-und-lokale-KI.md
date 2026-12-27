[English](Captions-and-local-AI) · **Deutsch**

Alles auf dieser Seite läuft auf deinem Rechner. Nichts wird hochgeladen, und Elapse enthält keine generative KI: Es erfindet keine Bilder, Stimmen oder Texte.

Die Modelle sind ein eigener Download – siehe [Installieren](Installieren#ki-modelle).

## Automatische Untertitel

![Der Reiter Untertitel](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/captions.jpg)

1. Öffne den Reiter **Untertitel**.
2. Wähle die **Quelle**: das ganze Projekt oder nur den ausgewählten Clip.
3. Such dir einen **Stil** aus – klassisch, fett, Wort für Wort, in einer Box und mehr.
4. Klicke auf **Untertitel erzeugen**.

Die Untertitel erscheinen als Clips auf einer Textspur. Klicke einen an, um ein Wort zu korrigieren; ziehe an seinen Kanten, um das Timing zu ändern.

| Einstellung | Bedeutung |
|---|---|
| **Spracherkennung** | *Automatisch* nutzt Parakeet für die 25 europäischen Sprachen, die es kennt, und Whisper für alle anderen. Du kannst auch eines von beiden erzwingen. |
| **Sprache** | *Automatisch* erkennt sie selbst. Stelle sie von Hand ein, wenn ein kurzer Clip falsch erkannt wird. |

### Karaoke-Untertitel

Die Stile **Karaoke** und **Karaoke füllen** heben das Wort hervor, das gerade gesprochen wird – beim zweiten bleiben die schon gesprochenen Wörter hervorgehoben. Mit Parakeet erzeugte Untertitel kennen die genaue Zeit jedes Wortes; bei anderen Untertiteln werden die Wörter gleichmäßig über die Zeile verteilt. Jeder Text-Clip kann das im Inspektor unter **Text → Karaoke** einschalten, wo du auch die Hervorhebungsfarbe wählst.

Du kannst auch eine vorhandene `.srt`-Datei importieren oder Untertitel von Hand hinzufügen. Beim Export können die Untertitel ins Bild eingebrannt, als SRT- oder VTT-Datei neben dem Video gespeichert werden, oder beides.

**Untertitel übersetzen …** legt eine zweite Untertitelspur in der anderen Sprache an, Deutsch nach Englisch oder Englisch nach Deutsch. Das läuft auf deinem Computer; beim ersten Mal bietet Elapse das Sprachmodell (etwa 215 MB) unter **Einstellungen → Modelle (lokale KI)** an. Die ursprünglichen Untertitel bleiben, wie sie sind. Lies das Ergebnis einmal durch: Eine kurze Zeile kann falsch herauskommen.

## Hintergrund entfernen

Wähle einen Clip und öffne **Automatik → Freistellen**. Wähle **Person**, und Elapse stellt die Person ohne Greenscreen frei (Videoclips). Für einen echten Greenscreen wähle **Farbe** und such die Farbe mit der Pipette aus – das geht auch bei Bildern.

Wähle **Objekt**, um alles andere freizustellen: Klicke das Objekt im Player an – jeder weitere Klick fügt einen Teil hinzu, **Alt+Klick** oder ein Rechtsklick entfernt einen, und Ziehen zeichnet einen Rahmen darum. Drücke **Esc**, und Elapse verfolgt das Objekt im Hintergrund durch den Clip; der Inspektor zeigt den Fortschritt, und die Wiedergabe pausiert das Verfolgen. Das braucht das Modell *SAM 2.1 Tiny*. Unter Windows macht die optionale *Grafikkarten-Beschleunigung* (am selben Ort) das Verfolgen um ein Vielfaches schneller; ohne sie braucht der Prozessor ein paar Sekunden pro Bild.

Beide Wege teilen sich die Zeilen darunter: **Hintergrund** (transparent, weichgezeichnet, eine Farbe oder eine Kontur – die Kontur auch ohne den Hintergrund), **Weiche Kante**, **Kantenlage**, um den sichtbaren Bereich zu vergrößern oder zu verkleinern, und **Umkehren**.

## Ein Gesicht, ein Kennzeichen oder einen Namen zensieren

![Ein zensierter Bereich, der einer Person folgt](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/censor.jpg)

Wähle den Clip, öffne **Automatik → Zensieren …** und ziehe einen Rahmen um das, was nicht zu sehen sein soll. Elapse verfolgt es durch den Clip und deckt es ab – verpixelt oder weichgezeichnet, als Rechteck oder als Ellipse. Füge so viele Bereiche hinzu, wie du brauchst.

- Die Stärke hat eine Untergrenze: Ein abgedecktes Gesicht bleibt auch bei der niedrigsten Einstellung unkenntlich.
- Verlässt das Motiv das Bild oder verliert das Verfolgen es, bleibt der Bereich an seiner Stelle. Prüfe das Ergebnis einmal von Anfang bis Ende.
- Ziehe den Bereich im Player, um ihn zu verschieben oder seine Größe zu ändern; mit **Verfolgen** aus bleibt er an einer Stelle.

## Ton aufräumen

Im Reiter **Audio** eines Clips: **Entrauschen**, **Brummen**, **Rumpeln & Wind** und **Klicks** entfernen sowie **Stimme hervorheben**. Siehe [Ton](Ton).

## Weitere Helfer im Reiter Automatik

| Helfer | Was er macht |
|---|---|
| **Stabilisieren** | Beruhigt wackelndes Material. |
| **Auto-Reframe** | Folgt dem Motiv, wenn du ein breites Video in 9:16 umwandelst. |
| **Szenen teilen** | Schneidet eine lange Datei bei jedem Szenenwechsel. |
| **Entrauschen / Flackern ausgleichen** | Bereinigt dunkles oder flackerndes Material. |

**Objekt verfolgen** folgt etwas, das sich durchs Bild bewegt, und die Beat-Erkennung lässt Clips im Takt deiner Musik einrasten.
