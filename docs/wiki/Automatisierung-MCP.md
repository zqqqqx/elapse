[English](Automation-MCP) · **Deutsch**

Andere Programme können Elapse über das Model Context Protocol (MCP) steuern – zum Beispiel ein Assistent, der deine Zeitleiste liest und Änderungen vornimmt, um die du ihn bittest. Das ist optional und standardmäßig **aus**.

## Bei laufendem Programm

1. Öffne **Einstellungen → MCP-Schnittstelle** und schalte sie ein.
2. Mit der Kopieren-Schaltfläche bekommst du eine fertige Konfiguration für deinen Client.

Die Schnittstelle hört nur auf deinem eigenen Computer (`127.0.0.1`) und verlangt ein Token, das du jederzeit mit **Neues Token erzeugen** ersetzen kannst. Stelle sie auf **nur lesen**, wenn ein Programm dein Projekt nur ansehen, aber nicht ändern soll.

Das Token bleibt beim Neustart von Elapse gleich, du richtest deinen Client also nur einmal ein.

Für Clients, die über die Befehlszeile oder eine Datei eingerichtet werden (`TOKEN` ersetzen):

```sh
# Claude Code
claude mcp add --transport http elapse http://127.0.0.1:7316/mcp --header "Authorization: Bearer TOKEN"
```

```toml
# Codex, ~/.codex/config.toml
[mcp_servers.elapse]
url = "http://127.0.0.1:7316/mcp"
http_headers = { Authorization = "Bearer TOKEN" }
```

Jeder andere Client, der MCP über HTTP spricht, funktioniert genauso.

### Bilder und Transkript

Ein Agent schickt das, was er liest, meist an einen KI-Dienst im Internet. Mit **Bilder und Transkript für Agenten** (Einstellungen → MCP-Schnittstelle) darf er Einzelbilder ansehen und lesen, was gesagt wird; das ist standardmäßig an, sobald du den MCP-Server einschaltest. Der Server selbst ist zunächst aus. Willst du das nicht, schalte es aus: Der Agent arbeitet dann mit Pausen, Szenen, Beats und Lautstärke, also nur mit Zahlen. Sprache wird immer auf deinem eigenen Computer erkannt. Dateinamen, die Texte auf deiner Zeitleiste und das Projekt selbst sieht ein verbundener Client in jedem Fall.

### Du siehst, was der Agent tut

Solange ein Client arbeitet, zeigt ein violetter Abspielkopf mit der Aufschrift **Agent**, wo er ist und was er tut. Die Zeitleiste und dein eigener Abspielkopf springen mit, damit der Player jede Änderung zeigt, solange du nicht selbst gerade scrollst, ziehst oder abspielst. Soll dein Abspielkopf stehen bleiben, schalte unter Einstellungen → MCP-Schnittstelle **Abspielkopf folgt dem Agenten** aus. Geänderte Clips leuchten auf, und ein kleines Bild im Player zeigt, was er gerade ansieht. Eine Sekunde nach der letzten Aktion ist alles wieder weg. Gesteuert wird der Agent in seinem eigenen Programm, und du kannst weiter schneiden: Ein Schnitt des Agenten landet nie auf einer Zeitleiste, die du inzwischen geändert hast.

**Im Hintergrund.** Sag dem Agenten in seinem Programm, dass er im Hintergrund arbeiten soll, dann bleiben Zeitleiste, Abspielkopf und Player bei dir; nur die Markierungen in der Zeitleiste zeigen, was er tut. Der Agent bietet das von sich aus an, wenn er merkt, dass du auch schneidest. Solange du das tust, bleibt deine Ansicht ohnehin stehen, Strg+Z nimmt deine eigenen Schritte zurück und lässt die des Agenten stehen, und der Agent liest die Zeitleiste neu, bevor er an Stellen schneidet, die du verschoben hast. Habt ihr beide denselben Clip geändert, geh über den Verlauf zurück.

**Wenn du ein anderes Projekt öffnest.** Verlässt du ein Projekt, in dem gerade ein Agent arbeitet, fragt Elapse, was passieren soll: **Hier weiterarbeiten lassen** (er arbeitet im Hintergrund weiter, und Elapse speichert das Projekt), **Mitnehmen** (er arbeitet in dem Projekt, das du als Nächstes öffnest) oder **Stoppen**. Mit **Nicht mehr fragen** merkt sich Elapse die Antwort; ändern kannst du sie unter Einstellungen → MCP-Schnittstelle. Öffnest du das Projekt wieder, siehst du die Arbeit des Agenten live und kannst sie Schritt für Schritt zurücknehmen.

**Mehrere Agenten gleichzeitig.** Jeder verbundene Agent arbeitet in einem Projekt, verschiedene Agenten können in verschiedenen arbeiten. Ein Roboter mit einer Zahl in der Titelleiste zeigt, wie viele Projekte Agenten neben deinem offen haben; ein Klick zeigt sie, mit Öffnen und Stoppen. Auf der Startseite tragen diese Projekte die Markierung **Agent**. Umbenennen und löschen kannst du sie erst, wenn der Agent gestoppt ist oder eine halbe Stunde nichts getan hat. Beendest du Elapse, während Agenten arbeiten, fragt es vorher nach. Gespeichert wird in jedem Fall.

**Projekte beim Namen.** Du kannst einem Agenten sagen „schneide das Projekt Urlaub“ oder „leg ein neues Projekt an“. Er öffnet es im Hintergrund und lässt dein Fenster in Ruhe. Dafür sieht er die Namen aller deiner Projekte. Willst du das nicht, schalte unter Einstellungen → MCP-Schnittstelle **Agenten dürfen andere Projekte öffnen** aus.

**Wenn eine Antwort verloren geht.** Ein Agent kann jeder Änderung mit `request_id` einen Namen geben. Wiederholt er den Aufruf mit demselben Namen, macht Elapse die Änderung nicht zweimal, sondern gibt das erste Ergebnis zurück. Das merkt sich Elapse, bis du es schließt. Arbeiten, die lange dauern, antworten mit einer Auftragsnummer, mit der der Agent nach dem Ergebnis fragt.

Änderungen über MCP sind ganz normale Bearbeitungsschritte: Sie erscheinen im Verlauf, und <kbd>Strg</kbd>+<kbd>Z</kbd> nimmt sie zurück.

## Ohne Fenster

Für Skripte und Stapelarbeit kann Elapse direkt eine Projektdatei bereitstellen:

```json
{ "mcpServers": { "elapse": { "command": "elapse", "args": ["--mcp", "/path/to/project.elapse"] } } }
```

## Was ein Client tun kann

| Werkzeug | Zweck |
|---|---|
| `guide` | Wie Elapse funktioniert und wie man sauber schneidet: liest der Agent von selbst |
| `project_info`, `list_timeline`, `get_clip`, `list_media`, `list_fonts`, `list_catalog` | Das Projekt lesen |
| `get_transcript`, `find_speakers`, `find_pauses`, `find_beats`, `get_loudness` | Hören: Wörter mit Zeiten, wer wann spricht, Stille, Musik, Lautstärke |
| `level_speakers`, `fill_room_tone` | Sauberer Ton: alle gleich laut, Raumton statt toter Stille oder Husten |
| `overview`, `look_at`, `find_scenes`, `compare_frames` | Sehen: Filmstreifen mit Lautstärke und Wörtern, Einzelbilder (dunkle auf Wunsch aufgehellt), Szenenwechsel, wie ähnlich zwei Stellen sind |
| `find_dark`, `find_flicker` | Dunkle Stellen und schnelles Flackern, das für Menschen mit photosensibler Epilepsie gefährlich sein kann (ein Hinweis, keine medizinische Prüfung) |
| `import_media`, `add_media_clip`, `add_text` | Material hinzufügen, mit Hinweis, wenn ein Hochkant-Video auf ein Querformat-Projekt trifft oder umgekehrt |
| `remove_media` | Unbenutzte Medien aus dem Projekt nehmen; die Dateien bleiben auf deiner Festplatte |
| `cut_ranges` | Viele Bereiche auf einmal entfernen oder nur sie behalten; nie mitten im Wort, alles als ein Schritt |
| `split_clip`, `trim_clip`, `delete_clip` | Einzeln schneiden, einen oder viele Clips in einem Schritt löschen |
| `move_range`, `move_clip`, `copy_clip`, `animate_clip` | Reihenfolge ändern, auch zufällig, in der Zeit und zwischen Spuren verschieben, kopieren, im Bild bewegen |
| `set_clip`, `set_transition`, `set_format` | Lautstärke, Blenden, Tempo, Position, Text, Übergänge, Format |
| `flatten` | Einen Bereich zu einem neuen Videoclip an seiner Stelle zusammenrechnen; endgültig bis auf Rückgängig, die Originaldateien bleiben. Direkt nach dem Bereich können Entrauschen, Echo und Stimmfilter für einen Sekundenbruchteil anders klingen, und leere Flächen werden schwarz, auch in einem transparenten Export |
| `check_cuts`, `render_preview` | Schnitte und Ergebnis prüfen: Lücken, halbe Wörter und Klicks zuerst, gleiche Befunde zusammengefasst, ganze Arten lassen sich weglassen |
| `export` | Das fertige Video schreiben; vorhandene Dateien werden nicht ungefragt ersetzt, vor schnellem Flackern wird gewarnt |
| `apply_ops` | Jede Bearbeitungsoperation, die der Editor selbst nutzt, auch mehrere auf einmal, alles oder nichts |
| `list_projects`, `open_project` | Ein Projekt finden und darin oder in einem neuen arbeiten, ohne dein Fenster zu ändern |
| `work_in_background` | Arbeiten, ohne Zeitleiste, Abspielkopf und Player zu bewegen |
| `undo`, `redo`, `history` | Durch den Bearbeitungsverlauf gehen; deine eigenen Schritte sind vor dem Agenten sicher |
| `job_status`, `cancel_job` | Lange Arbeiten verfolgen oder abbrechen |
