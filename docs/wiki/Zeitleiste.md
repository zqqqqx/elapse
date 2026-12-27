[English](Timeline) · **Deutsch**

![Die Zeitleiste](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/timeline.jpg)

## Spuren

Eine Spur enthält Clips einer Art: Video, Text, Effekte oder Audio. Spuren weiter oben verdecken die darunter.

- Das **+** über den Spurnamen fügt eine Spur hinzu.
- Wenn du einen Clip auf eine Spur der falschen Art ablegst, entsteht dort gleich eine passende Spur.
- Ziehe eine Spur am Namen, um sie umzusortieren. Doppelklicke auf den Namen, um sie umzubenennen.
- Die Symbole neben dem Namen sperren eine Spur, blenden sie aus, schalten sie stumm oder spielen sie solo. Fahre über den Lautsprecher für die **Spurlautstärke**: Sie macht alle Clips der Spur lauter oder leiser, zusätzlich zur Lautstärke jedes Clips. Ein Doppelklick auf den Regler setzt sie auf 0 dB zurück.

## Sich bewegen

| So geht es | Das passiert |
|---|---|
| Ins Lineal klicken | Abspielkopf setzen (hält die Wiedergabe an) |
| <kbd>Leertaste</kbd> | Abspielen / Pause; während der Wiedergabe halten für 2× |
| <kbd>←</kbd> / <kbd>→</kbd> | Ein Bild zurück / vor |
| <kbd>Pos1</kbd> / <kbd>Ende</kbd> | Zum Anfang / Ende springen |
| <kbd>J</kbd> / <kbd>K</kbd> / <kbd>L</kbd> | Rückwärts abspielen / anhalten / vorwärts abspielen; nochmal drücken für schneller |
| <kbd>Strg</kbd> + Mausrad | Zeitleiste zoomen. Der Abspielkopf bleibt, wo er ist, setze ihn also auf die Stelle, die du ansehen willst. |
| Leiste am unteren Rand der Zeitleiste | Die Ansicht nach links und rechts verschieben |

Wenn du den Abspielkopf ziehst oder die Pfeiltasten gedrückt hältst, siehst du die Bilder dazwischen; Elapse hält etwa eine Sekunde Bilder um den Abspielkopf bereit. Das klappt am besten, wenn Vorschaukopien (Proxys) eingeschaltet sind.

## Schneiden

| So geht es | Das passiert |
|---|---|
| <kbd>Strg</kbd>+<kbd>B</kbd> | Am Abspielkopf teilen |
| <kbd>Q</kbd> / <kbd>W</kbd> | Alles links / rechts vom Abspielkopf im Clip löschen |
| <kbd>Entf</kbd> | Auswahl löschen |
| <kbd>Umschalt</kbd>+<kbd>Entf</kbd> | Löschen und Lücke schließen |
| Rand eines Clips ziehen | Kürzen |
| <kbd>Strg</kbd>+<kbd>C</kbd> / <kbd>X</kbd> / <kbd>V</kbd> / <kbd>D</kbd> | Kopieren / ausschneiden / einfügen / duplizieren |
| <kbd>Strg</kbd>+<kbd>Alt</kbd>+<kbd>V</kbd> | Nur die Einstellungen des kopierten Clips einfügen (Look, Ton, Animation) |
| <kbd>V</kbd> | Einen Clip deaktivieren, ohne ihn zu löschen |

Ziehe über leeren Raum, um mehrere Clips mit einem Rahmen auszuwählen, oder klicke mit gehaltener <kbd>Strg</kbd>-Taste. <kbd>Strg</kbd>+<kbd>G</kbd> gruppiert die Auswahl, sodass sie sich als Ganzes bewegt.

Ein **Verbund-Clip** geht weiter: Wähle Clips aus, auch auf mehreren Spuren, und wähle **Verbund-Clip erstellen** (<kbd>Alt</kbd>+<kbd>G</kbd>). Sie werden zu einem Clip, den du wie jedes Video verschiebst, kürzt, überblendest, mischst und mit Effekten versiehst. Elapse berechnet seinen Inhalt im Hintergrund; eine Linie am Clip zeigt den Fortschritt. Mit einem Doppelklick öffnest du ihn und bearbeitest ihn innen – die Leiste über der Zeitleiste zeigt, wo du bist, und führt wieder hinaus. **Verbund-Clip auflösen** legt die Clips zurück. Die berechneten Dateien sind groß; **Einstellungen → Leistung** zeigt, wie viel Platz sie belegen, und entfernt die nicht mehr genutzten.

Um das Material eines Clips auszutauschen, halte <kbd>Alt</kbd> und lege eine Datei auf ihm ab, oder klicke den Clip mit rechts an und wähle **Clip ersetzen …**. Der Clip behält Platz, Effekte, Look, Keyframes, Blenden und Übergang. Eine kürzere Datei kürzt den Clip; bei einer längeren behält er seine Länge. Freistell-Masken und anderes, das aus dem alten Material entstanden ist, werden entfernt.

## Magnet und Einrasten

Die zwei Schalter rechts über den Spuren ändern, wie sich Clips verhalten:

- **Magnet** (<kbd>P</kbd>): Clips auf der Hauptspur liegen immer direkt nebeneinander. Löschst du einen, schließt sich die Lücke, fügst du einen ein, wird Platz gemacht.
- **Einrasten** (<kbd>N</kbd>): Clips und der Abspielkopf rasten an Clip-Kanten, am Abspielkopf und an Beats ein.

## Marker und Kapitel

<kbd>M</kbd> setzt einen Marker am Abspielkopf. Doppelklicke ihn, um ihm einen Namen und eine Notiz zu geben. Der Tab **Marker** im Projektbereich listet alle auf, und **Kapitel kopieren** legt sie als Kapitelliste für eine Videobeschreibung in die Zwischenablage.

## In/Out-Bereich

<kbd>I</kbd> und <kbd>O</kbd> markieren einen Bereich. Du kannst ihn in einer Schleife abspielen, während du einen Schnitt feinjustierst, und nur diesen Teil exportieren.

## Tempo

Wähle einen Clip und öffne rechts den Tab **Tempo**: 0,1× bis 10×, eine Tempokurve für Rampen, Rückwärts und weiche Zeitlupe mit interpolierten Bildern. Ein Standbild hält das Bild am Abspielkopf an. Wenn du nur schneller oder langsamer zuschauen willst, ohne den Clip zu ändern, nimm die Wiedergabegeschwindigkeit im [Player](Der-Editor).

Passt ein langsamerer Clip nicht mehr vor den nächsten, wandert er auf eine freie oder neue Spur darüber und behält seinen Anfang; sein Ton geht auf eine freie oder neue Tonspur, wenn er den Platz braucht. Ohne Magnet bleiben die Clips dahinter, wie sie sind. Mit Magnet schließt die Hauptspur die Lücke, auch wenn ein Clip schneller wird, und Ton und Titel, die mit den Clips dahinter gruppiert sind, wandern mit; fehlt der Platz, kommen sie auf eine andere Spur. Ein Ton, der früher beginnt als sein Bild, verliert den Teil, der vor dem Anfang der Zeitleiste läge; Rückgängig bringt ihn zurück. Clips auf gesperrten Spuren bleiben stehen. Dasselbe gilt, wenn du unter **Zeit** eine andere Dauer eintippst.

## Rückgängig

<kbd>Strg</kbd>+<kbd>Z</kbd> und <kbd>Strg</kbd>+<kbd>Umschalt</kbd>+<kbd>Z</kbd>. Der Tab **Verlauf** im Projektbereich listet jeden Schritt, und du kannst auf einen klicken, um dorthin zurückzugehen.
