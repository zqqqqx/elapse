[English](From-Cutline-to-Elapse) · **Deutsch**

# Von Cutline zu Elapse

Aus Cutline wird **Elapse**. Es ist dieselbe App mit neuem Namen und neuem Logo. Es geht nichts verloren, und du musst nichts tun.

## Was beim Update passiert

- **Das Update kommt von selbst.** Cutline bis Version 0.28 findet Elapse 0.29 als normales Update und installiert es. Danach kommen Updates von [github.com/zqqqqx/elapse](https://github.com/zqqqqx/elapse/releases).
- **Deine Daten ziehen mit um.** Beim ersten Start wird der Datenordner einmal umbenannt: Aus `%APPDATA%\Cutline` wird `%APPDATA%\Elapse` (macOS: `~/Library/Application Support/Elapse`, Linux: `~/.local/share/elapse`). Darin liegen Projekte, Einstellungen, Schriften, Modelle und Downloads. Am alten Ort bleibt ein Verweis, damit Pfade, die noch dorthin zeigen, weiter funktionieren.
- **Deine Projekte bleiben, wie sie sind.** Neue Projekte enden auf `.elapse`. Deine `.cutline`-Projekte öffnen sich wie bisher und behalten ihren Namen.
- **Deine Verknüpfungen funktionieren weiter.** Das Programm heißt jetzt `elapse.exe`. `cutline.exe` bleibt als kleiner Starter daneben, damit angeheftete Taskleisten-Symbole und Dateizuordnungen die App weiter öffnen.
- **Windows räumt von selbst auf.** Nach dem Update benennt Elapse seinen Eintrag unter **Einstellungen → Apps** und die Verknüpfungen „Cutline“ im Startmenü und auf dem Desktop in „Elapse“ um. Die Deinstallation entfernt weiterhin alles. Bis du das neue Setup einmal ausgeführt hast, bietet **Was ist neu** es dir an; das ist freiwillig und bringt alles ganz auf den neuen Stand.

## Gut zu wissen

- Ist Cutline beim ersten Start noch in einem anderen Fenster offen, kann der Datenordner noch nicht umbenannt werden. Elapse nutzt dann für diese Sitzung den alten Ordner und versucht es beim nächsten Start wieder.
- Umgebungsvariablen heißen jetzt `ELAPSE_…`. Die alten `CUTLINE_…`-Namen funktionieren weiter.
- Deine MCP-Client-Konfiguration mit `cutline --mcp` funktioniert weiter. Für neue nimm `elapse --mcp`.

## Etwas funktioniert nicht?

Öffne ein [Issue](https://github.com/zqqqqx/elapse/issues/new/choose) und hänge das Protokoll aus **Einstellungen → Über Elapse → Protokoll exportieren** an.
