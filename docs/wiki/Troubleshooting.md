**English** · [Deutsch](Fehlerbehebung)

For quick questions, ask on [Discord](https://discord.gg/BkjJhndJ8j).

## Send a useful report

If something does not work, open an [issue](https://github.com/zqqqqx/elapse/issues/new/choose) and attach the log:

**Settings → About Elapse → Export log**

The file covers the last 24 hours. It contains your Elapse version, system, graphics card and what Elapse did – but no project names, no file paths and no keys. After a crash, Elapse offers the same export at the next start – and **Send to developer**, which sends the report directly.

**Report a bug** in the same place sends your own words straight to the developer, with the log and, if you switch it on, an image of the window. Nothing is sent before you click **Send**.

**Error reports** are optional and off by default: **Settings → About Elapse → Send error reports**. A report holds the version, system, the error and the end of the log; file names, paths, project names and user names are removed. Each report also carries a random number for this installation, so reports from the same computer can be recognised as belonging together. It is made when the first report is sent, is no name and is derived from nothing on your computer; delete the file `client-id` in Elapse's data folder to get a new one. A DNS filter that blocks Sentry also blocks these reports.

## Playback

**The preview stutters with large files.**
Check that **Settings → Performance → Use proxies for large videos** is on, and give the proxy a moment: the thin line at the bottom of the clip shows what is ready. A smaller proxy quality (*Fast · 540p*) plays more smoothly on slower computers.

**The picture gets blurry while playing.**
That is the automatic preview quality (½ or ¼ in the player). It keeps playback smooth when the computer is busy and returns to full when you stop. Switch it off under **Settings → Performance** if you prefer. The export is never affected.

**A clip shows "missing".**
The file was moved, renamed or is on a drive that is not connected. Use **Menu → Relink media**.

## Export

**Hardware encoding is not offered or fails.**
Update your graphics driver – Elapse tells you when an outdated driver is the only reason. Older graphics cards can use the encoder built into Windows: **Settings → Performance → Hardware encoding**. *Software* always works; it is slower but gives the best quality.

**The export is slow.**
Software encoding uses the processor only. Choose a hardware encoder in the export window if your graphics card has one.

## Captions and AI

**"Generate captions" asks for a model.**
Download it under **Settings → Models (local AI)**. Parakeet and background removal also need the ONNX Runtime entry from the same page.

**The wrong language is recognized.**
Set **Language** in the Captions tab by hand. Short clips with little speech are hard to detect.

## Linux

**Elapse says FFmpeg is too old.**
Since 0.15 Elapse brings its own FFmpeg in the `ffmpeg` folder next to the program; this message only appears if that folder is missing. Unpack the download again, or install FFmpeg 7 or newer and make sure it comes first on your `PATH`.

**Transitions look simpler than on Windows.**
Without a usable graphics card – typical in a virtual machine – shader transitions fall back to a simple one.

## Windows

**"Windows protected your PC" when starting the installer.**
The installer is not signed with a paid certificate. Choose **More info → Run anyway**. You can compare the download with its `.sha256` file on the release page.

**The installer stops with "Error 4551: An Application Control policy has blocked this file" (German: "Fehler 4551: Eine Anwendungssteuerungsrichtlinie hat diese Datei blockiert").**
Windows itself is blocking the installer, because Elapse is not signed yet. There are two possible causes:

- **Smart App Control** on Windows 11 blocks programs without a signature. It is part of Windows Security (Windows Defender). To switch it off:
  1. Open the Start menu, type **Windows Security** (German: *Windows-Sicherheit*) and open it.
  2. Go to **App & browser control** (*App- & Browsersteuerung*).
  3. Open **Smart App Control settings** (*Einstellungen für Smart App Control*).
  4. Choose **Off** (*Aus*) and confirm.
  5. Run the Elapse installer again.

  Be aware that Windows only lets you switch Smart App Control back on by resetting the PC. If the entry is missing or already says *Off*, Smart App Control is not the cause.
- **A work or school computer** with a policy set by its administrator. Only the administrator can allow the installer.

The portable zip does not get around this: the same rule blocks `elapse.exe`. Signed installers are planned for the first stable release.

## Start over

**Menu → Tour** and **Menu → Repeat introduction** show the first-start help again. The arrow at the top right of the settings window resets settings to their defaults.
