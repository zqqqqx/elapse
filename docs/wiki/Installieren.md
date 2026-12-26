[English](Installation) · **Deutsch**

## Windows

1. Lade [`elapse-windows-x64-setup.exe`](https://github.com/zqqqqx/elapse/releases/latest/download/elapse-windows-x64-setup.exe) herunter.
2. Starte die Datei. Der Installer braucht keine Administratorrechte. Er legt Elapse im Startmenü an und öffnet Projektdateien (`.elapse` und `.cutline` aus Cutline-Zeiten) damit.
3. Starte Elapse. Eine kurze Einführung fragt, was du machst, und schlägt passende Werkzeuge vor; du kannst sie überspringen.

Alles, was Elapse braucht, ist dabei. Wenn du lieber nichts installieren möchtest, nimm die portable [`elapse-windows-x64.zip`](https://github.com/zqqqqx/elapse/releases/latest/download/elapse-windows-x64.zip), entpacke sie und starte `elapse.exe`.

> Windows zeigt beim ersten Mal womöglich den Hinweis „Der Computer wurde durch Windows geschützt“, weil der Installer nicht mit einem kostenpflichtigen Zertifikat signiert ist. Wähle **Weitere Informationen → Trotzdem ausführen**. Zu jedem Download gibt es eine `.sha256`-Datei, falls du ihn prüfen möchtest. Wenn der Installer mit „Error 4551“ abbricht, lies [Fehlerbehebung](Fehlerbehebung#windows).

## Linux

1. Lade [`elapse-linux-x64.zip`](https://github.com/zqqqqx/elapse/releases/latest/download/elapse-linux-x64.zip) herunter und entpacke sie.
2. Starte `./elapse`.

FFmpeg gehört zu Elapse und liegt im Ordner `ffmpeg` neben dem Programm. Wenn du diesen Ordner entfernst, nutzt Elapse das FFmpeg deines Systems, das mindestens Version 7 haben muss. Ohne brauchbare Grafikkarte, zum Beispiel in einer virtuellen Maschine, fallen Shader-Übergänge auf einen einfachen Übergang zurück.

## macOS (Vorschau)

Für Macs mit Apple Silicon (M1 oder neuer), ab macOS 11. Diese Fassung ist eine Vorschau: Sie wird automatisch gebaut und getestet, wurde aber noch nicht von Hand auf einem echten Mac ausprobiert. Bitte [melde](https://github.com/zqqqqx/elapse/issues/new/choose), was nicht funktioniert.

1. Lade [`Elapse-macos-arm64-app.zip`](https://github.com/zqqqqx/elapse/releases/latest/download/Elapse-macos-arm64-app.zip) herunter und entpacke sie.
2. Verschiebe **Elapse** in den Ordner „Programme“ und öffne es.
3. macOS blockiert den ersten Start, weil die App nicht mit einem kostenpflichtigen Apple-Zertifikat signiert ist. Öffne **Systemeinstellungen → Datenschutz & Sicherheit**, scrolle nach unten und wähle **Dennoch öffnen**. Das ist einmal nötig.

FFmpeg gehört zu Elapse und liegt in der App. Wenn du zum ersten Mal einen Sprecherkommentar aufnimmst, fragt macOS, ob Elapse das Mikrofon benutzen darf.

## KI-Modelle

Untertitel und Hintergrund entfernen nutzen Modelle, die auf deinem Computer laufen. Sie sind nicht Teil des Downloads, damit der Installer klein bleibt. Die, die du brauchst, holst du dir unter **Einstellungen → Modelle (lokale KI)**:

![Modelle in den Einstellungen](https://raw.githubusercontent.com/zqqqqx/elapse/main/docs/images/settings-models.jpg)

| Modell | Wofür es gut ist |
|---|---|
| ONNX Runtime | Wird von Parakeet, den genauen Wortzeiten, der Sprechererkennung und vom Entfernen des Hintergrunds gebraucht |
| Parakeet TDT 0.6B v3 | Untertitel in 25 europäischen Sprachen mit Wortzeiten |
| Genaue Wortzeiten | Setzt die von Parakeet erkannten Wörter genauer, für saubere Schnitte und Untertitel auf Deutsch und Englisch |
| Sprechererkennung | Unterscheidet bis zu 8 Stimmen, wird genutzt, wenn ein KI-Agent Gespräche schneidet |
| Whisper Base | Untertitel in 99 Sprachen, wird genutzt, wenn Parakeet die Sprache nicht abdeckt |
| RobustVideoMatting | Personen ohne Greenscreen freistellen |
| SAM 2.1 Tiny | Jedes Objekt per Klick freistellen |
| Grafikkarten-Beschleunigung (Windows) | Schnelleres Objekt-Tracking auf der Grafikkarte (DirectML) |

## Updates

Elapse sucht beim Start nach einer neuen Version und zeigt in einfachen Worten, was sich geändert hat. Findet Elapse eine, öffnet sich das Update-Fenster einmal von selbst; **Später** schließt es. Du entscheidest, ob du sie installierst. **Nicht mehr anzeigen** sorgt dafür, dass sich das Fenster nicht mehr von selbst öffnet. Die Prüfung und das Fenster kannst du unter **Einstellungen → Updates** abschalten.

## Deinstallieren

Windows: **Einstellungen → Apps → Elapse → Deinstallieren**. Deine Projekte und Einstellungen bleiben in `%APPDATA%\Elapse`, bis du den Ordner selbst löschst.

Weiter: [Dein erstes Video](Dein-erstes-Video)
