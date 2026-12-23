[English](Troubleshooting) · **Deutsch**

Kurze Fragen kannst du auf [Discord](https://discord.gg/BkjJhndJ8j) stellen.

## Einen brauchbaren Bericht senden

Wenn etwas nicht funktioniert, öffne ein [Issue](https://github.com/zqqqqx/elapse/issues/new/choose) und hänge das Protokoll an:

**Einstellungen → Über Elapse → Protokoll exportieren**

Die Datei deckt die letzten 24 Stunden ab. Sie enthält deine Elapse-Version, dein System, deine Grafikkarte und was Elapse getan hat – aber keine Projektnamen, keine Dateipfade und keine Schlüssel. Nach einem Absturz bietet dir Elapse beim nächsten Start denselben Export an – und **An Entwickler senden**, was den Bericht direkt verschickt.

**Fehler melden** am selben Ort schickt deine eigenen Worte direkt an den Entwickler, mit dem Protokoll und, wenn du es einschaltest, einem Bild des Fensters. Vor deinem Klick auf **Senden** wird nichts verschickt.

**Fehlerberichte** sind optional und standardmäßig aus: **Einstellungen → Über Elapse → Fehlerberichte senden**. Ein Bericht enthält die Version, das System, den Fehler und das Ende des Protokolls; Dateinamen, Pfade, Projektnamen und Benutzernamen werden entfernt. Jeder Bericht trägt außerdem eine Zufallsnummer für diese Installation, damit Berichte vom selben Computer als zusammengehörig erkannt werden. Sie entsteht beim ersten gesendeten Bericht, ist kein Name und wird aus nichts auf deinem Computer abgeleitet; lösche die Datei `client-id` in Cutlines Datenordner, um eine neue zu bekommen. Ein DNS-Filter, der Sentry blockiert, blockiert auch diese Berichte.

## Wiedergabe

**Die Vorschau ruckelt bei großen Dateien.**
Prüfe, ob **Einstellungen → Leistung → Proxys für große Videos verwenden** an ist, und gib dem Proxy einen Moment: Die dünne Linie am unteren Rand des Clips zeigt, was fertig ist. Eine kleinere Proxy-Qualität (*Schnell · 540p*) läuft auf langsameren Computern flüssiger.

**Das Bild wird beim Abspielen unscharf.**
Das ist die automatische Vorschauqualität (½ oder ¼ im Player). Sie hält die Wiedergabe flüssig, wenn der Computer ausgelastet ist, und kehrt zur vollen Auflösung zurück, wenn du stoppst. Schalte sie unter **Einstellungen → Leistung** aus, wenn du das lieber möchtest. Der Export ist nie betroffen.

**Ein Clip zeigt „Medium fehlt“.**
Die Datei wurde verschoben, umbenannt oder liegt auf einem Laufwerk, das nicht angeschlossen ist. Nutze **Menü → Medien neu verknüpfen**.

## Export

**Hardware-Kodierung wird nicht angeboten oder schlägt fehl.**
Aktualisiere deinen Grafiktreiber – Elapse sagt dir, wenn ein veralteter Treiber der einzige Grund ist. Ältere Grafikkarten können den in Windows eingebauten Encoder nutzen: **Einstellungen → Leistung → Hardware-Kodierung**. *Software* funktioniert immer; sie ist langsamer, liefert aber die beste Qualität.

**Der Export ist langsam.**
Software-Kodierung nutzt nur den Prozessor. Wähle im Exportfenster einen Hardware-Encoder, wenn deine Grafikkarte einen hat.

## Untertitel und KI

**„Untertitel erzeugen“ fragt nach einem Modell.**
Lade es unter **Einstellungen → Modelle (lokale KI)** herunter. Parakeet und das Entfernen des Hintergrunds brauchen außerdem den Eintrag ONNX Runtime auf derselben Seite.

**Es wird die falsche Sprache erkannt.**
Stelle **Sprache** im Reiter „Untertitel“ von Hand ein. Kurze Clips mit wenig Sprache sind schwer zu erkennen.

## Linux

**Elapse sagt, FFmpeg sei zu alt.**
Seit 0.15 bringt Elapse sein eigenes FFmpeg im Ordner `ffmpeg` neben dem Programm mit; diese Meldung erscheint nur, wenn der Ordner fehlt. Entpacke den Download noch einmal oder installiere FFmpeg 7 oder neuer und achte darauf, dass es in deinem `PATH` zuerst kommt.

**Übergänge sehen einfacher aus als unter Windows.**
Ohne brauchbare Grafikkarte – typisch in einer virtuellen Maschine – fallen Shader-Übergänge auf einen einfachen zurück.

## Windows

**„Der Computer wurde durch Windows geschützt“ (englisch: „Windows protected your PC“) beim Start des Installers.**
Der Installer ist nicht mit einem kostenpflichtigen Zertifikat signiert. Wähle **Weitere Informationen → Trotzdem ausführen**. Den Download kannst du mit seiner `.sha256`-Datei auf der Release-Seite vergleichen.

**Der Installer bricht mit „Fehler 4551: Eine Anwendungssteuerungsrichtlinie hat diese Datei blockiert“ ab (englisch: „Error 4551: An Application Control policy has blocked this file“).**
Windows selbst blockiert den Installer, weil Elapse noch nicht signiert ist. Es gibt zwei mögliche Ursachen:

- **Smart App Control** unter Windows 11 blockiert Programme ohne Signatur. Es gehört zur Windows-Sicherheit (Windows Defender). So schaltest du es aus:
  1. Öffne das Startmenü, tippe **Windows-Sicherheit** (englisch: *Windows Security*) und öffne sie.
  2. Gehe zu **App- & Browsersteuerung** (*App & browser control*).
  3. Öffne **Einstellungen für Smart App Control** (*Smart App Control settings*).
  4. Wähle **Aus** (*Off*) und bestätige.
  5. Starte den Elapse-Installer noch einmal.

  Beachte, dass Windows dich Smart App Control nur durch ein Zurücksetzen des PCs wieder einschalten lässt. Fehlt der Eintrag oder steht dort schon *Aus*, ist Smart App Control nicht die Ursache.
- **Ein Arbeits- oder Schulcomputer** mit einer Richtlinie seines Administrators. Nur der Administrator kann den Installer erlauben.

Die portable ZIP-Datei umgeht das nicht: Dieselbe Regel blockiert `elapse.exe`. Signierte Installer sind für die erste stabile Version geplant.

## Von vorn beginnen

**Menü → Rundgang** und **Menü → Einführung wiederholen** zeigen die Hilfe vom ersten Start noch einmal. Der Pfeil oben rechts im Einstellungsfenster setzt die Einstellungen auf die Standardwerte zurück.
