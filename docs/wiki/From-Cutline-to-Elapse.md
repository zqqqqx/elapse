**English** · [Deutsch](Von-Cutline-zu-Elapse)

# From Cutline to Elapse

Cutline is now called **Elapse**. It is the same app with a new name and a new logo. Nothing gets lost, and you don't have to do anything.

## What happens with the update

- **The update comes on its own.** Cutline up to version 0.28 finds Elapse 0.29 as a normal update and installs it. From then on, updates come from [github.com/zqqqqx/elapse](https://github.com/zqqqqx/elapse/releases).
- **Your data moves along.** At the first start, the data folder is renamed once: `%APPDATA%\Cutline` becomes `%APPDATA%\Elapse` (macOS: `~/Library/Application Support/Elapse`, Linux: `~/.local/share/elapse`). Projects, settings, fonts, models and downloads are in it. A link stays at the old place, so paths that still point there keep working.
- **Your projects stay as they are.** New projects end in `.elapse`. Your `.cutline` projects open as before and keep their name.
- **Your shortcuts keep working.** The program is now `elapse.exe`. `cutline.exe` stays next to it as a small starter, so pinned taskbar icons and file associations still open the app.
- **Windows tidies up on its own.** After the update, Elapse renames its entry under **Settings → Apps** and the "Cutline" shortcuts in the Start menu and on the desktop to "Elapse". Uninstalling still removes everything. Until you have run the new setup once, **What's new** offers it to you; it is optional and brings everything fully up to date.

## Good to know

- If Cutline is still open in another window during the first start, the data folder can't be renamed yet. Elapse then uses the old folder for this session and tries again next time.
- Environment variables are now called `ELAPSE_…`. The old `CUTLINE_…` names still work.
- Your MCP client configuration keeps working with `cutline --mcp`. For new ones, use `elapse --mcp`.

## Something does not work?

Open an [issue](https://github.com/zqqqqx/elapse/issues/new/choose) and attach the log from **Settings → About Elapse → Export log**.
