[English](Automation-MCP) · **Deutsch**

Andere Programme können Elapse über das Model Context Protocol (MCP) steuern – zum Beispiel ein Assistent, der deine Zeitleiste liest und Änderungen vornimmt, um die du ihn bittest. Das ist optional und standardmäßig **aus**.

## Bei laufendem Programm

1. Öffne **Einstellungen → MCP-Schnittstelle** und schalte sie ein.
2. Mit der Kopieren-Schaltfläche bekommst du eine fertige Konfiguration für deinen Client.

Die Schnittstelle hört nur auf deinem eigenen Computer (`127.0.0.1`) und verlangt ein Token, das du jederzeit mit **Neues Token erzeugen** ersetzen kannst. Stelle sie auf **nur lesen**, wenn ein Programm dein Projekt nur ansehen, aber nicht ändern soll.

Änderungen über MCP sind ganz normale Bearbeitungsschritte: Sie erscheinen im Verlauf, und <kbd>Strg</kbd>+<kbd>Z</kbd> nimmt sie zurück.

## Ohne Fenster

Für Skripte und Stapelarbeit kann Elapse direkt eine Projektdatei bereitstellen:

```json
{ "mcpServers": { "elapse": { "command": "elapse", "args": ["--mcp", "/path/to/project.elapse"] } } }
```

## Was ein Client tun kann

| Werkzeug | Zweck |
|---|---|
| `project_info`, `list_timeline`, `list_media`, `list_fonts` | Das Projekt lesen |
| `import_media`, `add_media_clip`, `add_text` | Material hinzufügen |
| `split_clip`, `trim_clip`, `delete_clip` | Schneiden |
| `set_format` | Auflösung, Bildrate, Seitenverhältnis |
| `apply_ops` | Jede Bearbeitungsoperation, die der Editor selbst nutzt, auch mehrere auf einmal |
| `undo`, `redo`, `history` | Durch den Bearbeitungsverlauf gehen |
