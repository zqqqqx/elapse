**English** · [Deutsch](Automatisierung-MCP)

Elapse can be controlled by other programs through the Model Context Protocol (MCP) – for example by an assistant that reads your timeline and makes edits you ask for. This is optional and **off** by default.

## With the app running

1. Open **Settings → MCP interface** and switch it on.
2. Use the copy button to get a ready-made configuration for your client.

The interface listens only on your own computer (`127.0.0.1`) and requires a token, which you can replace at any time with **Create new token**. Set it to **read-only** if a program should look at your project but not change it.

Changes made over MCP are ordinary edit steps: they appear in the history and <kbd>Ctrl</kbd>+<kbd>Z</kbd> takes them back.

## Without a window

For scripts and batch work, Elapse can serve one project file directly:

```json
{ "mcpServers": { "elapse": { "command": "elapse", "args": ["--mcp", "/path/to/project.elapse"] } } }
```

## What a client can do

| Tool | Purpose |
|---|---|
| `project_info`, `list_timeline`, `list_media`, `list_fonts` | Read the project |
| `import_media`, `add_media_clip`, `add_text` | Add material |
| `split_clip`, `trim_clip`, `delete_clip` | Cut |
| `set_format` | Resolution, frame rate, aspect ratio |
| `apply_ops` | Any edit operation the editor itself uses, several at once |
| `undo`, `redo`, `history` | Step through the edit history |
