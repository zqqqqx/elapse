//! After an update from Cutline (up to 0.28) through its own updater on Windows: the program files
//! are new, but the entry under Apps still says „Cutline 0.28.2“ and the shortcuts are called
//! „Cutline“ (they start the `cutline.exe` starter, which opens Elapse). Once at the first start,
//! Elapse corrects the entry of its own installation and renames the shortcuts.
//!
//! The uninstaller of the entry is still the old one: it knows neither `elapse.exe` nor the files
//! that came with the update, nor the renamed shortcuts. So the entry's uninstall command leads
//! through `elapse.exe --uninstall-old`: it runs the old uninstaller, waits until it has finished
//! and then removes the shortcuts and what is left of the program folder.
//!
//! „What's new“ offers the new setup until it has run; it brings everything together. Nothing
//! happens after an installation with the Elapse setup: its entry is already right.

use std::path::{Path, PathBuf};

/// Key of the installation under `Uninstall` (Inno Setup: AppId + `_is1`, the same AppId as Cutline)
#[cfg_attr(not(windows), allow(dead_code))]
pub const UNINSTALL_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{55642BD8-4DC5-482E-8BD3-4B4885E46728}_is1";

/// Argument of the uninstall path through Elapse (see the module text)
pub const UNINSTALL_ARG: &str = "--uninstall-old";

/// Second argument for the quiet uninstall (`QuietUninstallString`, e.g. `winget uninstall`)
pub const SILENT_ARG: &str = "--silent";

/// Value in the entry that keeps the old uninstall command
#[cfg_attr(not(windows), allow(dead_code))]
const OLD_UNINSTALL: &str = "ElapseOldUninstall";

/// What the start found in the entry of the installation
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Entry {
    /// no entry of this installation (portable, other system, developer build)
    None,
    /// still the old name: correct it
    Old,
    /// corrected by an earlier start, the new setup has not run yet
    Corrected,
    /// installed or repaired by the Elapse setup
    Setup,
}

static FOUND: std::sync::OnceLock<Entry> = std::sync::OnceLock::new();

/// State of the entry as the start found it (and left it: `Old` becomes `Corrected`)
pub fn entry() -> Entry {
    FOUND.get().copied().unwrap_or(Entry::None)
}

/// Value `name` (REG_SZ or REG_EXPAND_SZ) from the output of `reg query <key> /v <name>`
#[cfg_attr(not(windows), allow(dead_code))]
fn reg_value(out: &str, name: &str) -> Option<String> {
    out.lines().find_map(|l| {
        let rest = l.trim_start().strip_prefix(name)?.trim_start();
        let rest = rest.strip_prefix("REG_EXPAND_SZ").or_else(|| rest.strip_prefix("REG_SZ"))?;
        Some(rest.trim().to_string())
    })
}

/// `%NAME%` parts replaced by `var` (unknown ones stay)
#[cfg_attr(not(windows), allow(dead_code))]
fn expand(s: &str, var: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(a) = rest.find('%') {
        let Some(b) = rest[a + 1..].find('%') else { break };
        let name = &rest[a + 1..a + 1 + b];
        out.push_str(&rest[..a]);
        match var(name) {
            Some(v) => out.push_str(&v),
            None => out.push_str(&rest[a..a + b + 2]),
        }
        rest = &rest[a + b + 2..];
    }
    out + rest
}

/// Which state the entry is in; only the entry of this installation (`exe_dir`) counts
#[cfg_attr(not(windows), allow(dead_code))]
fn classify(display_name: Option<&str>, install_location: Option<&str>, uninstall: Option<&str>, exe_dir: &Path) -> Entry {
    let norm = |s: &str| s.trim_end_matches(['\\', '/']).to_lowercase();
    let ours = install_location.is_some_and(|loc| norm(loc) == norm(&exe_dir.to_string_lossy()));
    match display_name {
        _ if !ours => Entry::None,
        Some(n) if n.starts_with("Cutline") => Entry::Old,
        Some(_) if uninstall.is_some_and(|u| u.contains(UNINSTALL_ARG)) => Entry::Corrected,
        Some(_) => Entry::Setup,
        None => Entry::None,
    }
}

/// Shortcuts `from` to rename to `to` in `dirs` (not where the target name exists)
#[cfg_attr(not(windows), allow(dead_code))]
fn link_renames(dirs: &[PathBuf], from: &str, to: &str) -> Vec<(PathBuf, PathBuf)> {
    dirs.iter()
        .map(|d| (d.join(from), d.join(to)))
        .filter(|(old, new)| old.is_file() && !new.exists())
        .collect()
}

/// Folders with shortcuts of the user: start menu and desktop (also a desktop moved by OneDrive)
#[cfg(windows)]
fn link_dirs() -> Vec<PathBuf> {
    let var = |v: &str| std::env::var(v).ok();
    let mut dirs = Vec::new();
    if let Some(a) = var("APPDATA") {
        dirs.push(PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    let shell = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders";
    let desk = reg(&["query", shell, "/v", "Desktop"]).and_then(|o| reg_value(&o, "Desktop")).map(|d| expand(&d, &var));
    match desk {
        Some(d) => dirs.push(PathBuf::from(d)),
        None => dirs.extend(var("USERPROFILE").map(|h| PathBuf::from(h).join("Desktop"))),
    }
    dirs
}

/// Once at the start (after the log is open): correct entry and shortcuts, see the module text
pub fn fix_entry_after_old_update() {
    #[cfg(windows)]
    {
        if std::env::var_os("ELAPSE_HOME").is_some() || cfg!(debug_assertions) {
            return;
        }
        let Some(exe) = std::env::current_exe().ok() else { return };
        let Some(exe_dir) = exe.parent().map(Path::to_path_buf) else { return };
        let query = |name: &str| reg(&["query", UNINSTALL_KEY, "/v", name]).and_then(|out| reg_value(&out, name));
        let uninstall = query("UninstallString");
        let found = classify(query("DisplayName").as_deref(), query("InstallLocation").as_deref(), uninstall.as_deref(), &exe_dir);
        if found != Entry::Old {
            let _ = FOUND.set(found);
            return;
        }
        let version = crate::update::current_version();
        let icon = exe.to_string_lossy().into_owned();
        let name = format!("Elapse {version}");
        let ours = format!("\"{icon}\" {UNINSTALL_ARG}");
        let quiet = format!("{ours} {SILENT_ARG}");
        let mut values = vec![("DisplayName", name.as_str()), ("DisplayVersion", version), ("DisplayIcon", icon.as_str())];
        // the uninstall command only once the old one is kept
        let keep = uninstall.as_deref().is_some_and(|old| reg(&["add", UNINSTALL_KEY, "/v", OLD_UNINSTALL, "/t", "REG_SZ", "/d", old, "/f"]).is_some());
        if keep {
            values.push(("UninstallString", ours.as_str()));
            values.push(("QuietUninstallString", quiet.as_str()));
        }
        let ok = values.iter().all(|(k, v)| reg(&["add", UNINSTALL_KEY, "/v", k, "/t", "REG_SZ", "/d", v, "/f"]).is_some());
        log::info!(target: "session", "entry of the old name under Apps corrected: {ok} (uninstall through Elapse: {keep})");
        for (old, new) in link_renames(&link_dirs(), "Cutline.lnk", "Elapse.lnk") {
            match std::fs::rename(&old, &new) {
                Ok(()) => log::info!(target: "session", "shortcut renamed: {}", new.display()),
                Err(e) => log::warn!(target: "session", "shortcut {} not renamed: {e}", old.display()),
            }
        }
        let _ = FOUND.set(Entry::Corrected);
    }
}

/// `elapse.exe --uninstall-old`: the old uninstaller, then the rest (see the module text)
pub fn uninstall_old(silent: bool) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(not(windows))]
    let _ = silent;
    #[cfg(windows)]
    {
        let exe = std::env::current_exe()?;
        let dir = exe.parent().ok_or("no program folder")?.to_path_buf();
        let old = reg(&["query", UNINSTALL_KEY, "/v", OLD_UNINSTALL]).and_then(|o| reg_value(&o, OLD_UNINSTALL)).ok_or("old uninstall command not found")?;
        let (program, args) = split_command(&old);
        let args = uninstall_args(args, silent);
        let unins = PathBuf::from(&program);
        // the Inno uninstaller hands over to a copy of itself and ends; done is when it has
        // removed itself. Cancelled: it stays, and so does everything else.
        std::process::Command::new(&unins).args(&args).spawn()?.wait()?;
        let gone = (0..30 * 60).any(|_| {
            std::thread::sleep(std::time::Duration::from_secs(1));
            !unins.exists()
        });
        if !gone {
            return Ok(());
        }
        for d in link_dirs() {
            let _ = std::fs::remove_file(d.join("Elapse.lnk"));
        }
        if remove_rest_allowed(&dir, &exe) {
            // the running elapse.exe cannot delete itself: a moment after it has ended
            remove_dir_later(&dir, 3)?;
        }
    }
    Ok(())
}

/// Deletes `dir` with everything in it about `secs` seconds from now, in a process of its own
#[cfg(windows)]
fn remove_dir_later(dir: &Path, secs: u32) -> std::io::Result<std::process::Child> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    let cmd = format!("ping -n {secs} 127.0.0.1 >nul & rmdir /S /Q \"{}\"", dir.display());
    // raw: Command would escape the quotes as \", which cmd.exe does not understand
    std::process::Command::new("cmd").arg("/C").raw_arg(&cmd).creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS).spawn()
}

/// Arguments for the old (Inno) uninstaller: quiet ones added for a quiet uninstall
#[cfg_attr(not(windows), allow(dead_code))]
fn uninstall_args(mut args: Vec<String>, silent: bool) -> Vec<String> {
    if silent {
        for a in ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"] {
            if !args.iter().any(|x| x.eq_ignore_ascii_case(a)) {
                args.push(a.to_string());
            }
        }
    }
    args
}

/// Program and arguments of an uninstall command (`"C:\…\unins000.exe" /SILENT`)
#[cfg_attr(not(windows), allow(dead_code))]
fn split_command(cmd: &str) -> (String, Vec<String>) {
    let cmd = cmd.trim();
    let (program, rest) = match cmd.strip_prefix('"').and_then(|r| r.split_once('"')) {
        Some((p, rest)) => (p.to_string(), rest),
        None => match cmd.split_once(' ') {
            Some((p, rest)) => (p.to_string(), rest),
            None => (cmd.to_string(), ""),
        },
    };
    (program, rest.split_whitespace().map(String::from).collect())
}

/// The program folder may go only when it is the folder of this `elapse.exe` and holds nothing but
/// what an installation brings (no file of the user beside the program)
#[cfg_attr(not(windows), allow(dead_code))]
fn remove_rest_allowed(dir: &Path, exe: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else { return false };
    let known = |name: &str| {
        let n = name.to_lowercase();
        // what the package brings (`release.yml`), the uninstaller's files (`unins000.dat/.msg`)
        // and what an update left (`*.old`, `cl-update`'s list and staging folder); nothing else,
        // so a note or project of the user beside the program keeps the folder
        [".exe", ".dll", ".old"].iter().any(|e| n.ends_with(e))
            || (n.starts_with("unins") && (n.ends_with(".dat") || n.ends_with(".msg")))
            || ["license", "readme.md", "third_party.md", "ffmpeg", "plugins", ".update-old.txt", ".update-staging"].contains(&n.as_str())
    };
    exe.parent() == Some(dir) && entries.flatten().all(|e| known(&e.file_name().to_string_lossy()))
}

/// Runs `reg.exe` without a console window; the output on success
#[cfg(windows)]
fn reg(args: &[&str]) -> Option<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("reg").args(args).creation_flags(CREATE_NO_WINDOW).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// cmd.exe reads the quotes around the folder itself: escaped ones (\") make rmdir miss it
    #[cfg(windows)]
    #[test]
    fn the_program_folder_is_really_removed_later() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("Programs dir");
        std::fs::create_dir_all(dir.join("ffmpeg")).unwrap();
        std::fs::write(dir.join("elapse.exe"), b"x").unwrap();
        remove_dir_later(&dir, 1).unwrap().wait().unwrap();
        assert!(!dir.exists(), "{} still there", dir.display());
    }

    /// The key follows the AppId of the setup; a changed AppId would make the correction miss
    #[test]
    fn key_matches_the_app_id_of_the_setup() {
        let iss = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../installer/elapse.iss")).unwrap();
        let id = UNINSTALL_KEY.rsplit('\\').next().unwrap().trim_end_matches("_is1");
        assert!(iss.contains(&format!("AppId={{{id}")), "{id} not in elapse.iss");
    }

    #[test]
    fn reads_values_from_reg_output() {
        let out = "\r\nHKEY_CURRENT_USER\\Software\\...\\{55642BD8}_is1\r\n    DisplayName    REG_SZ    Cutline 0.28.2\r\n\r\n";
        assert_eq!(reg_value(out, "DisplayName").as_deref(), Some("Cutline 0.28.2"));
        assert_eq!(reg_value(out, "DisplayVersion"), None);
        let desk = "    Desktop    REG_EXPAND_SZ    %USERPROFILE%\\OneDrive\\Desktop\r\n";
        assert_eq!(reg_value(desk, "Desktop").as_deref(), Some(r"%USERPROFILE%\OneDrive\Desktop"));
    }

    #[test]
    fn expands_variables_of_shell_folders() {
        let var = |v: &str| (v == "USERPROFILE").then(|| r"C:\Users\u".to_string());
        assert_eq!(expand(r"%USERPROFILE%\OneDrive\Desktop", &var), r"C:\Users\u\OneDrive\Desktop");
        assert_eq!(expand(r"%UNKNOWN%\x", &var), r"%UNKNOWN%\x");
        assert_eq!(expand(r"D:\Desktop", &var), r"D:\Desktop");
    }

    #[test]
    fn only_the_own_entry_counts_and_its_state_is_known() {
        let dir = Path::new(r"C:\Users\u\AppData\Local\Programs\Cutline");
        let loc = Some(r"C:\Users\u\AppData\Local\Programs\Cutline\");
        let inno = Some(r#""C:\Users\u\AppData\Local\Programs\Cutline\unins000.exe""#);
        let ours = Some(r#""C:\Users\u\AppData\Local\Programs\Cutline\elapse.exe" --uninstall-old"#);
        assert_eq!(classify(Some("Cutline 0.28.2"), loc, inno, dir), Entry::Old);
        assert_eq!(classify(Some("Elapse 0.29.0"), loc, ours, dir), Entry::Corrected);
        assert_eq!(classify(Some("Elapse 0.29.0"), loc, inno, dir), Entry::Setup, "the setup wrote its own uninstaller");
        assert_eq!(classify(Some("Cutline 0.28.2"), Some(r"D:\Other\Cutline\"), inno, dir), Entry::None, "another installation");
        assert_eq!(classify(None, loc, inno, dir), Entry::None);
        // case and the trailing backslash do not matter
        assert_eq!(classify(Some("Cutline 0.28.2"), Some(r"c:\users\u\appdata\local\programs\cutline"), inno, dir), Entry::Old);
    }

    #[test]
    fn shortcuts_of_the_old_name_are_renamed_once() {
        let d = tempfile::tempdir().unwrap();
        let (menu, desk, both) = (d.path().join("menu"), d.path().join("desk"), d.path().join("both"));
        for p in [&menu, &desk, &both] {
            std::fs::create_dir_all(p).unwrap();
        }
        std::fs::write(menu.join("Cutline.lnk"), "x").unwrap();
        std::fs::write(both.join("Cutline.lnk"), "x").unwrap();
        std::fs::write(both.join("Elapse.lnk"), "y").unwrap();
        let plan = link_renames(&[menu.clone(), desk.clone(), both.clone()], "Cutline.lnk", "Elapse.lnk");
        assert_eq!(plan, vec![(menu.join("Cutline.lnk"), menu.join("Elapse.lnk"))], "nothing on the desktop, Elapse.lnk stays");
    }

    /// `QuietUninstallString` (winget) stays quiet: the old uninstaller gets its quiet switches
    #[test]
    fn quiet_uninstall_asks_nothing() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(uninstall_args(a(&[]), false), a(&[]), "normal: the old uninstaller asks as always");
        assert_eq!(uninstall_args(a(&[]), true), a(&["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]));
        assert_eq!(uninstall_args(a(&["/verysilent"]), true), a(&["/verysilent", "/SUPPRESSMSGBOXES", "/NORESTART"]), "no double switch");
    }

    #[test]
    fn uninstall_command_is_split_into_program_and_arguments() {
        let (p, a) = split_command(r#""C:\P\Cutline\unins000.exe" /SILENT"#);
        assert_eq!((p.as_str(), a), (r"C:\P\Cutline\unins000.exe", vec!["/SILENT".to_string()]));
        let (p, a) = split_command(r"C:\P\unins000.exe");
        assert_eq!((p.as_str(), a.len()), (r"C:\P\unins000.exe", 0));
    }

    /// Only a program folder with program files goes; anything of the user in it keeps it
    #[test]
    fn rest_of_the_program_folder_goes_only_without_foreign_files() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("Cutline");
        std::fs::create_dir_all(dir.join("ffmpeg")).unwrap();
        std::fs::create_dir_all(dir.join("plugins")).unwrap();
        for f in ["elapse.exe", "cutline.exe", "onnxruntime.dll", "LICENSE", "README.md", "unins000.dat"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        let exe = dir.join("elapse.exe");
        assert!(remove_rest_allowed(&dir, &exe));
        assert!(!remove_rest_allowed(&dir, &d.path().join("elsewhere/elapse.exe")), "not our folder");
        for f in ["unins000.msg", "THIRD_PARTY.md", "elapse.exe.old", ".update-old.txt"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        assert!(remove_rest_allowed(&dir, &exe), "uninstaller and update leftovers are ours");
        for f in ["notes.txt", "settings.json", "Ideas.md", "My film.mp4"] {
            std::fs::write(dir.join(f), "x").unwrap();
            assert!(!remove_rest_allowed(&dir, &exe), "{f} of the user stays, so the folder stays");
            std::fs::remove_file(dir.join(f)).unwrap();
        }
    }
}
