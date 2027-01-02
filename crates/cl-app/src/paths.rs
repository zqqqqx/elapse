use std::io::Write;
use std::path::{Path, PathBuf};

/// Replace a file without an intermediate state: first write `*.tmp` and flush it to disk,
/// then rename. A crash in the middle of writing thus leaves the old file in place.
/// The PID in the name keeps two Cutline windows running at the same time apart.
pub fn write_atomic(p: &Path, data: impl AsRef<[u8]>) -> std::io::Result<()> {
    let mut tmp = p.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(data.as_ref())?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, p)
}

/// Like [`write_atomic`] for keys and tokens: on Unix the file is owner-only (0600) from its
/// creation on, never readable by others in between. On Windows the user profile's ACL already
/// keeps the data folder to its owner.
pub fn write_private(p: &Path, data: impl AsRef<[u8]>) -> std::io::Result<()> {
    let mut tmp = p.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    // a leftover temporary file would keep its old mode
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.open(&tmp)?;
    f.write_all(data.as_ref())?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, p)
}

#[cfg(unix)]
#[test]
fn write_private_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("stock.json");
    // an older file readable by everyone, and a leftover temporary file
    std::fs::write(&p, "old").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::write(dir.path().join(format!("stock.json.{}.tmp", std::process::id())), "x").unwrap();
    write_private(&p, "{}").unwrap();
    assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "{}");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn write_atomic_replaces_and_leaves_no_tmp() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("a.cutline");
    std::fs::write(&p, "old").unwrap();
    write_atomic(&p, "new").unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "new");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

/// Read a JSON settings file. If missing or unreadable (locked by a backup tool): default, the
/// file stays. A value of the wrong type falls back alone (with `#[serde(default)]`). Broken
/// JSON is renamed to `<name>.bad-<seconds>` (only the newest such copy is kept) so the next
/// save does not overwrite it.
pub fn read_json_or_quarantine<T: serde::de::DeserializeOwned + Default>(p: &Path) -> T {
    read_json_converted(p, &|_| None)
}

/// Like [`read_json_or_quarantine`]; ids and paths of bundled content as versions up to 0.19.3
/// stored them are converted on the way (`extra`: names only this file has, see `crate::legacy`).
pub fn read_json_converted<T: serde::de::DeserializeOwned + Default>(p: &Path, extra: &dyn Fn(&str) -> Option<String>) -> T {
    let text = match std::fs::read_to_string(p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return T::default(),
        Err(e) => {
            log::warn!("{}: could not read, using defaults and leaving the file alone: {e}", p.display());
            return T::default();
        }
    };
    // paths into the data folder of the old name (Cutline) point into the moved one
    let text = cl_core::rename::moved_paths(&text);
    let mut v: serde_json::Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            quarantine(p, &e.to_string());
            return T::default();
        }
    };
    cl_core::legacy::upgrade(&mut v, extra);
    match serde_json::from_value(v.clone()) {
        Ok(t) => t,
        Err(e) => {
            // keep the good keys: drop each one that does not read on its own
            if let Some(obj) = v.as_object_mut() {
                let mut dropped = Vec::new();
                obj.retain(|k, x| {
                    let ok = serde_json::from_value::<T>(serde_json::json!({ k.as_str(): x.clone() })).is_ok();
                    if !ok {
                        dropped.push(k.clone());
                    }
                    ok
                });
                if let Ok(t) = serde_json::from_value(v) {
                    log::warn!("{}: {e}; default for {}", p.display(), dropped.join(", "));
                    return t;
                }
            }
            quarantine(p, &e.to_string());
            T::default()
        }
    }
}

/// Set an unusable file aside as `<name>.bad-<seconds>`, replacing older such copies.
fn quarantine(p: &Path, err: &str) {
    let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let dir = p.parent().unwrap_or(Path::new("."));
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with(&format!("{name}.bad-")) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let bad = dir.join(format!("{name}.bad-{}", unix_secs()));
    // a locked file cannot be renamed: then at least a copy
    let kept = std::fs::rename(p, &bad).or_else(|_| std::fs::copy(p, &bad).map(|_| ()));
    match kept {
        Ok(()) => log::warn!("{}: {err}; kept as {}, using defaults", p.display(), bad.display()),
        Err(e) => log::warn!("{}: {err}; could not keep a copy ({e}), using defaults", p.display()),
    }
}

pub fn unix_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[test]
fn broken_json_is_kept_aside() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("settings.json");
    assert!(read_json_or_quarantine::<Vec<u32>>(&p).is_empty());
    std::fs::write(&p, "[1, 2").unwrap();
    assert!(read_json_or_quarantine::<Vec<u32>>(&p).is_empty());
    assert!(!p.exists());
    let bad: Vec<_> = std::fs::read_dir(d.path()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(bad.len() == 1 && bad[0].starts_with("settings.json.bad-"), "{bad:?}");
    std::fs::write(&p, "[1, 2]").unwrap();
    assert_eq!(read_json_or_quarantine::<Vec<u32>>(&p), vec![1, 2]);
}

/// Audit finding: a locked file or one hand-edited value of the wrong type reset every setting,
/// and the next save wrote the defaults over the real file.
#[test]
fn settings_survive_a_read_hiccup_and_a_bad_value() {
    #[derive(serde::Deserialize, Default, PartialEq, Debug)]
    #[serde(default)]
    struct S {
        port: u16,
        dir: String,
    }
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("settings.json");
    std::fs::write(&p, r#"{"port": 70000, "dir": "F:/Projects"}"#).unwrap();
    assert_eq!(read_json_or_quarantine::<S>(&p), S { port: 0, dir: "F:/Projects".into() }, "only the bad key falls back");
    assert!(p.is_file(), "and the file stays");
    // unreadable (here a folder in its place): defaults, and the path is left alone
    let locked = d.path().join("locked.json");
    std::fs::create_dir(&locked).unwrap();
    assert_eq!(read_json_or_quarantine::<S>(&locked), S::default());
    assert!(locked.is_dir() && std::fs::read_dir(d.path()).unwrap().count() == 2);
    // broken JSON: set aside, replacing an older copy (one generation)
    std::fs::write(d.path().join("settings.json.bad-1"), "old").unwrap();
    std::fs::write(&p, "{").unwrap();
    assert_eq!(read_json_or_quarantine::<S>(&p), S::default());
    let bad: Vec<_> = std::fs::read_dir(d.path()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.contains(".bad-")).collect();
    assert!(bad.len() == 1 && bad[0] != "settings.json.bad-1", "{bad:?}");
}

/// Path for display, consistently with the system's separator (settings and drafts also
/// return `/` on Windows, appended parts `\` – otherwise both would appear mixed).
pub fn shown(p: &Path) -> String {
    let s = p.display().to_string();
    if cfg!(windows) {
        s.replace('/', "\\")
    } else {
        s
    }
}

#[test]
fn shown_paths_use_one_separator() {
    let p = Path::new("F:/projekte").join("K5_proj").join("a.cutline");
    let s = shown(&p);
    if cfg!(windows) {
        assert_eq!(s, r"F:\projekte\K5_proj\a.cutline");
    } else {
        assert_eq!(s, "F:/projekte/K5_proj/a.cutline");
    }
}

/// File name from a project name: only letters, digits, spaces and `-`
/// At most 100 characters (Windows: 255 per name, plus extension and " (Copy 2)"), never empty,
/// no reserved device names (`CON`, `NUL` …).
pub fn safe_name(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' }).collect();
    match fit_name(&s) {
        s if s.is_empty() => "Project".into(),
        s => s,
    }
}

/// Limits of every file name: at most 100 characters, no leading/trailing spaces, no reserved
/// device names (`CON`, `NUL` …). The caller decides the allowed characters.
pub fn fit_name(s: &str) -> String {
    let s: String = s.chars().take(100).collect();
    let s = s.trim();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&s.to_uppercase().as_str())
        || (s.len() == 4 && ["COM", "LPT"].iter().any(|d| s.to_uppercase().starts_with(d)) && s.ends_with(|c: char| c.is_ascii_digit()));
    if reserved {
        format!("{s}_")
    } else {
        s.into()
    }
}

#[test]
fn safe_name_is_a_writable_file_name() {
    let d = tempfile::tempdir().unwrap();
    for n in ["", "   ", "CON", "nul", "COM1", "lpt9", &"Ä".repeat(400), "a/b\\c:d*e?f\"g<h>i|j", "Ünïcödé 🎬 Name", "..", "."] {
        let s = safe_name(n);
        assert!(!s.is_empty() && s.chars().count() <= 101, "{n:?} → {s:?}");
        let p = d.path().join(format!("{s} (Copy 12).cutline"));
        std::fs::write(&p, "{}").unwrap_or_else(|e| panic!("{n:?} → {s:?}: {e}"));
        assert_eq!(p.parent(), Some(d.path()));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{}", "{n:?} → {s:?}");
        std::fs::remove_file(&p).unwrap();
    }
    assert_eq!(safe_name("Urlaub 2026"), "Urlaub 2026");
}

/// Is the process with this PID still running? (detect the lock file of a crashed window)
/// shortcut: a PID reassigned in the meantime counts as running (only one warning too many), check the program name if that bothers.
pub fn pid_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        extern "system" {
            fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
            fn GetExitCodeProcess(h: isize, code: *mut u32) -> i32;
            fn CloseHandle(h: isize) -> i32;
        }
        const QUERY_LIMITED: u32 = 0x1000;
        const STILL_ACTIVE: u32 = 259;
        // SAFETY: only queries on our own handle, which is closed afterward
        unsafe {
            let h = OpenProcess(QUERY_LIMITED, 0, pid);
            if h == 0 {
                return false;
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(h, &mut code) != 0;
            CloseHandle(h);
            ok && code == STILL_ACTIVE
        }
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
}

pub fn lock_path(p: &Path) -> PathBuf {
    let mut l = p.as_os_str().to_owned();
    l.push(".lock");
    PathBuf::from(l)
}

/// Remove a lock file, if it is our own
pub fn free_lock(lock: &Path) {
    if std::fs::read_to_string(lock).is_ok_and(|s| s.trim() == std::process::id().to_string()) {
        let _ = std::fs::remove_file(lock);
    }
}

/// May this window write the project file `target`? Not while another running window holds its
/// lock, and never the file it was locked out of when opening (its state would be stale).
pub fn may_write(target: &Path, locked_out: Option<&Path>, me: u32) -> bool {
    locked_out != Some(target) && !lock_held_by_other(&lock_path(target), me)
}

/// Shown when a project file is not touched because another window holds its lock.
pub const OPEN_ELSEWHERE: &str = "This project is already open in another Elapse window";

/// Another Cutline window as the tests see it: a running child process holds the lock of `project`.
#[cfg(test)]
pub fn other_window_lock(project: &Path) -> std::process::Child {
    let c = if cfg!(windows) {
        std::process::Command::new("cmd").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn()
    } else {
        std::process::Command::new("sleep").arg("60").spawn()
    }
    .unwrap();
    std::fs::write(lock_path(project), c.id().to_string()).unwrap();
    assert!(lock_held_by_other(&lock_path(project), std::process::id()));
    c
}

/// Does the lock file belong to another Cutline window that is still running? Leftover
/// locks (crash, hard kill) and locks older than 12 h do not count.
pub fn lock_held_by_other(lock: &Path, me: u32) -> bool {
    let fresh = std::fs::metadata(lock)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|d| d < std::time::Duration::from_secs(12 * 3600));
    fresh
        && std::fs::read_to_string(lock)
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .is_some_and(|pid| pid != me && pid_alive(pid))
}

#[test]
fn stale_lock_of_dead_process_is_taken_over() {
    let d = tempfile::tempdir().unwrap();
    let lock = d.path().join("a.cutline.lock");
    let me = std::process::id();
    assert!(!lock_held_by_other(&lock, me), "no lock");
    // another running window: this test process as seen from another PID
    std::fs::write(&lock, me.to_string()).unwrap();
    assert!(lock_held_by_other(&lock, me + 1));
    assert!(!lock_held_by_other(&lock, me), "own lock");
    // process has ended (hard kill): the lock no longer applies
    let mut c = if cfg!(windows) {
        std::process::Command::new("cmd").args(["/c", "exit"]).spawn().unwrap()
    } else {
        std::process::Command::new("true").spawn().unwrap()
    };
    let dead = c.id();
    c.wait().unwrap();
    assert!(!pid_alive(dead));
    std::fs::write(&lock, dead.to_string()).unwrap();
    assert!(!lock_held_by_other(&lock, me), "stale lock");
    for junk in ["", "abc", "-5", "99999999999"] {
        std::fs::write(&lock, junk).unwrap();
        assert!(!lock_held_by_other(&lock, me), "{junk:?}");
    }
}

/// Folder for generated files that projects point to (cutout masks, SVG images).
/// Deliberately not in the cache that „Clear cache“ deletes.
pub fn generated_dir() -> PathBuf {
    data_dir().join("Generated")
}

/// Subfolders of `cache` that older projects still point to – cleanup leaves them in place
pub const CACHE_KEEP: &[&str] = &["matte", "svg"];

/// Delete the contents of `dir`, except the entries in `skip`
pub fn clear_dir(dir: &Path, skip: &[&str]) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if skip.iter().any(|s| e.file_name() == *s) {
            continue;
        }
        let _ = if e.file_type().is_ok_and(|t| t.is_dir()) { std::fs::remove_dir_all(e.path()) } else { std::fs::remove_file(e.path()) };
    }
}

/// Tests that change process-wide state (ELAPSE_HOME, UI language, accent, animations, pack
/// catalog – `App::new` sets all of them) run one after another
#[cfg(test)]
pub static HOME_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
pub fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Test data folder: holds `HOME_LOCK`, points `ELAPSE_HOME` at a fresh temp folder and on drop
/// (also after a panic) clears the variables first, then deletes the folder, then releases the lock.
#[cfg(test)]
pub struct TestHome {
    pub dir: tempfile::TempDir,
    _lock: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl TestHome {
    pub fn new() -> Self {
        let _lock = test_lock();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("ELAPSE_HOME", dir.path());
        TestHome { dir, _lock }
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }
}

/// Test: set the modification time of a file or folder `secs` into the past (instead of sleeping
/// and hoping the clock has moved on)
#[cfg(test)]
pub fn set_age(p: &Path, secs: u64) {
    let mut o = std::fs::OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_WRITE_ATTRIBUTES; FILE_FLAG_BACKUP_SEMANTICS opens folders too
        o.access_mode(0x100).custom_flags(0x0200_0000);
    }
    #[cfg(not(windows))]
    o.read(true);
    let t = std::time::SystemTime::now() - std::time::Duration::from_secs(secs);
    o.open(p).and_then(|f| f.set_modified(t)).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
}

#[cfg(test)]
impl Drop for TestHome {
    fn drop(&mut self) {
        for v in ["ELAPSE_HOME", "ELAPSE_NO_UPDATE", "ELAPSE_NO_ONBOARDING"] {
            std::env::remove_var(v);
        }
    }
}

static PROJECTS_DIR: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

/// Own project folder from the settings (`None` = default in the data folder)
pub fn set_projects_dir(p: Option<PathBuf>) {
    if let Ok(mut d) = PROJECTS_DIR.write() {
        *d = p;
    }
}

/// Folder where new projects go and which the project overview shows
pub fn projects_dir() -> PathBuf {
    PROJECTS_DIR
        .read()
        .ok()
        .and_then(|d| d.clone())
        .unwrap_or_else(|| data_dir().join("Projects"))
}

/// Size of a folder including subfolders in bytes
/// Delete files under `dir` not modified for longer than `age`. Returns the count.
/// Entries in `skip` (only directly under `dir`) stay; links to folders are not followed.
pub fn remove_older(dir: &Path, age: std::time::Duration, skip: &[&str]) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    let mut n = 0;
    for e in rd.flatten() {
        if skip.iter().any(|s| e.file_name() == *s) {
            continue;
        }
        let p = e.path();
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            n += remove_older(&p, age, &[]);
        } else if e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d > age)
            && std::fs::remove_file(&p).is_ok()
        {
            n += 1;
        }
    }
    n
}

#[test]
fn remove_older_keeps_fresh_files() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("sub")).unwrap();
    std::fs::write(d.path().join("sub/new.bin"), b"x").unwrap();
    assert_eq!(remove_older(d.path(), std::time::Duration::from_secs(3600), &[]), 0);
    assert!(d.path().join("sub/new.bin").is_file());
    set_age(&d.path().join("sub/new.bin"), 7200);
    assert_eq!(remove_older(d.path(), std::time::Duration::from_secs(3600), &[]), 1);
}

#[test]
fn cache_cleanup_keeps_project_files() {
    let d = tempfile::tempdir().unwrap();
    for f in ["matte/a.mkv", "svg/b.png", "proxies/c.mp4", "x.bin"] {
        std::fs::create_dir_all(d.path().join(f).parent().unwrap()).unwrap();
        std::fs::write(d.path().join(f), b"x").unwrap();
        set_age(&d.path().join(f), 7200);
    }
    assert_eq!(remove_older(d.path(), std::time::Duration::from_secs(3600), CACHE_KEEP), 2);
    std::fs::write(d.path().join("proxies/c.mp4"), b"x").unwrap();
    clear_dir(d.path(), CACHE_KEEP);
    assert!(d.path().join("matte/a.mkv").is_file() && d.path().join("svg/b.png").is_file());
    assert!(!d.path().join("proxies").exists());
}

pub fn dir_size(p: &Path) -> u64 {
    std::fs::read_dir(p)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => dir_size(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

pub fn move_path(a: &Path, b: &Path) -> std::io::Result<()> {
    if std::fs::rename(a, b).is_ok() {
        return Ok(());
    }
    // other drive: copy, then delete
    if a.is_dir() {
        std::fs::create_dir_all(b)?;
        for e in std::fs::read_dir(a)? {
            let e = e?;
            move_path(&e.path(), &b.join(e.file_name()))?;
        }
        std::fs::remove_dir(a)
    } else {
        std::fs::copy(a, b)?;
        std::fs::remove_file(a)
    }
}

/// Move all projects (`*.cutline`) and their `…-media` folders from `old` to `new`.
/// Media paths pointing into the old folder are adjusted. An error does not stop the
/// rest: returned are the moved projects (old, new) and the error messages.
pub fn move_projects(old: &Path, new: &Path) -> (Vec<(PathBuf, PathBuf)>, Vec<String>) {
    let mut moved = Vec::new();
    let mut errs = Vec::new();
    if new.starts_with(old) || old.starts_with(new) {
        return (moved, vec![crate::tr("The new folder must not be inside the old one (or the other way round)")]);
    }
    if let Err(e) = std::fs::create_dir_all(new) {
        return (moved, vec![e.to_string()]);
    }
    let Ok(rd) = std::fs::read_dir(old) else { return (moved, errs) };
    let entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    let is_media = |p: &Path| p.is_dir() && p.to_string_lossy().ends_with("-media");
    // first the media folders, then the projects (whose paths point to the new folders).
    // Folders already moved in an earlier attempt count too, otherwise their paths would stay old.
    let mut moved_dirs: Vec<PathBuf> = std::fs::read_dir(new)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| is_media(&e.path()) && !old.join(e.file_name()).exists())
        .map(|e| old.join(e.file_name()))
        .collect();
    for p in entries.iter().filter(|p| is_media(p)) {
        let to = new.join(p.file_name().unwrap_or_default());
        if to.exists() {
            continue;
        }
        match move_path(p, &to) {
            Ok(()) => moved_dirs.push(p.clone()),
            Err(e) => errs.push(format!("{}: {e}", p.display())),
        }
    }
    for p in entries.iter().filter(|p| cl_core::rename::is_project_file(p)) {
        // the other window would keep writing into the old folder
        if lock_held_by_other(&lock_path(p), std::process::id()) {
            errs.push(format!("{}: {}", p.display(), crate::tr(OPEN_ELSEWHERE)));
            continue;
        }
        let stem = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        // the file keeps its extension (`.cutline` of older versions too)
        let ext = p.extension().unwrap_or_default().to_string_lossy().into_owned();
        let mut to = new.join(format!("{stem}.{ext}"));
        let mut k = 2;
        while to.exists() {
            to = new.join(format!("{stem} ({k}).{ext}"));
            k += 1;
        }
        let text = match std::fs::read_to_string(p) {
            Ok(t) => t,
            Err(e) => {
                errs.push(format!("{}: {e}", p.display()));
                continue;
            }
        };
        let proj = match cl_core::Project::from_json(&text) {
            Ok(mut proj) => {
                // only rewrite paths in media folders that were really moved; other
                // material in the old folder stays where it is
                for m in &mut proj.media {
                    if moved_dirs.iter().any(|d| m.path.starts_with(d)) {
                        if let Ok(rest) = m.path.strip_prefix(old) {
                            m.path = new.join(rest);
                        }
                    }
                }
                Some(proj)
            }
            Err(_) => None,
        };
        // an old project keeps the file as it was beside the converted one, as when it is opened
        let r = std::fs::copy(p, &to).and_then(|_| match &proj {
            Some(proj) => crate::loading::convert_old_file(&to, proj).and_then(|done| if done { Ok(()) } else { write_atomic(&to, proj.to_json()) }),
            None => Ok(()),
        });
        if let Err(e) = r {
            let _ = std::fs::remove_file(&to);
            errs.push(format!("{}: {e}", to.display()));
            continue;
        }
        if let Err(e) = std::fs::remove_file(p) {
            // the old file stays authoritative, the copy goes away again
            let _ = std::fs::remove_file(&to);
            errs.push(format!("{}: {e}", p.display()));
            continue;
        }
        moved.push((p.clone(), to));
    }
    (moved, errs)
}

#[test]
fn moves_projects_and_media_folders() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let new = b.path().join("My Projects");
    let mut proj = cl_core::Project::new("Clip");
    std::fs::create_dir_all(a.path().join("Clip-media")).unwrap();
    std::fs::write(a.path().join("Clip-media").join("x.mp3"), b"x").unwrap();
    let mut m = cl_core::MediaRef {
        id: cl_core::MediaId::new(),
        path: a.path().join("Clip-media").join("x.mp3"),
        kind: cl_core::MediaKind::Audio,
        duration: cl_core::Time::from_secs_f64(1.0),
        width: 0,
        height: 0,
        fps: None,
        has_audio: true,
        audio_streams: 1,
        video_codec: None,
        audio_codec: None,
        has_alpha: false,
    };
    proj.media.push(m.clone());
    std::fs::write(a.path().join("Clip.cutline"), proj.to_json()).unwrap();
    std::fs::write(a.path().join("notes.txt"), "stays").unwrap();
    let (moved, errs) = move_projects(a.path(), &new);
    assert!(errs.is_empty(), "{errs:?}");
    assert_eq!(moved.len(), 1);
    assert!(a.path().join("notes.txt").exists());
    assert!(!a.path().join("Clip.cutline").exists());
    let back = cl_core::Project::from_json(&std::fs::read_to_string(new.join("Clip.cutline")).unwrap()).unwrap();
    m.path = new.join("Clip-media").join("x.mp3");
    assert_eq!(back.media[0].path, m.path);
    assert!(m.path.is_file());
    assert_eq!(moved[0].1, new.join("Clip.cutline"));
    // moving into itself is forbidden
    assert!(!move_projects(&new, &new.join("sub")).1.is_empty());
    // Retry after an abort: the media folder is already over there, the project still in the old folder
    let c = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(c.path().join("New-media")).unwrap();
    m.path = a.path().join("New-media").join("y.mp3");
    std::fs::write(c.path().join("New-media").join("y.mp3"), b"y").unwrap();
    proj.media = vec![m.clone()];
    std::fs::write(a.path().join("Neu.cutline"), proj.to_json()).unwrap();
    std::fs::rename(c.path().join("New-media"), new.join("New-media")).unwrap();
    let (moved, errs) = move_projects(a.path(), &new);
    assert!(errs.is_empty() && moved.len() == 1, "{errs:?}");
    let back = cl_core::Project::from_json(&std::fs::read_to_string(new.join("Neu.cutline")).unwrap()).unwrap();
    assert_eq!(back.media[0].path, new.join("New-media").join("y.mp3"));
    // a project of an old version is converted and keeps the file as it was (`.v6`)
    let v6 = proj.to_json().replace(&format!("\"schema_version\": {}", cl_core::PROJECT_SCHEMA_VERSION), "\"schema_version\": 6");
    std::fs::write(a.path().join("Old.cutline"), &v6).unwrap();
    let (moved, errs) = move_projects(a.path(), &new);
    assert!(errs.is_empty() && moved.len() == 1, "{errs:?}");
    assert_eq!(std::fs::read_to_string(new.join("Old.cutline.v6")).unwrap(), v6);
    let text = std::fs::read_to_string(new.join("Old.cutline")).unwrap();
    assert_eq!(cl_core::Project::file_version(&text), Some(cl_core::PROJECT_SCHEMA_VERSION));
    assert_eq!(cl_core::Project::from_json(&text).unwrap().media[0].path, new.join("New-media").join("y.mp3"));
}

/// Bug: the folder move took a project another window had open; that window kept saving into
/// the old folder, which the start page no longer shows.
#[test]
fn folder_move_leaves_a_project_open_elsewhere() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let f = a.path().join("Film.cutline");
    std::fs::write(&f, cl_core::Project::new("Film").to_json()).unwrap();
    let mut other = other_window_lock(&f);
    let (moved, errs) = move_projects(a.path(), b.path());
    let _ = other.kill();
    let _ = other.wait();
    assert!(moved.is_empty() && errs.len() == 1, "{errs:?}");
    assert!(f.is_file() && !b.path().join("Film.cutline").exists());
}

/// Bundled fonts (OFL/Apache, see `assets/fonts/FONTS.md`) for the text templates
const BUNDLED_FONTS: &[(&str, &[u8])] = &[
    ("Anton-Regular.ttf", include_bytes!("../assets/fonts/Anton-Regular.ttf")),
    ("Bangers-Regular.ttf", include_bytes!("../assets/fonts/Bangers-Regular.ttf")),
    ("BebasNeue-Regular.ttf", include_bytes!("../assets/fonts/BebasNeue-Regular.ttf")),
    ("BlackOpsOne-Regular.ttf", include_bytes!("../assets/fonts/BlackOpsOne-Regular.ttf")),
    ("Bungee-Regular.ttf", include_bytes!("../assets/fonts/Bungee-Regular.ttf")),
    ("LilitaOne-Regular.ttf", include_bytes!("../assets/fonts/LilitaOne-Regular.ttf")),
    ("LuckiestGuy-Regular.ttf", include_bytes!("../assets/fonts/LuckiestGuy-Regular.ttf")),
    ("Poppins-ExtraBold.ttf", include_bytes!("../assets/fonts/Poppins-ExtraBold.ttf")),
    ("PressStart2P-Regular.ttf", include_bytes!("../assets/fonts/PressStart2P-Regular.ttf")),
    ("RussoOne-Regular.ttf", include_bytes!("../assets/fonts/RussoOne-Regular.ttf")),
    ("TitanOne-Regular.ttf", include_bytes!("../assets/fonts/TitanOne-Regular.ttf")),
    ("ArchivoBlack-Regular.ttf", include_bytes!("../assets/fonts/ArchivoBlack-Regular.ttf")),
    ("DMSerifDisplay-Regular.ttf", include_bytes!("../assets/fonts/DMSerifDisplay-Regular.ttf")),
    ("FjallaOne-Regular.ttf", include_bytes!("../assets/fonts/FjallaOne-Regular.ttf")),
    ("Pacifico-Regular.ttf", include_bytes!("../assets/fonts/Pacifico-Regular.ttf")),
    ("PermanentMarker-Regular.ttf", include_bytes!("../assets/fonts/PermanentMarker-Regular.ttf")),
    ("Righteous-Regular.ttf", include_bytes!("../assets/fonts/Righteous-Regular.ttf")),
    ("SpaceMono-Regular.ttf", include_bytes!("../assets/fonts/SpaceMono-Regular.ttf")),
    ("VarelaRound-Regular.ttf", include_bytes!("../assets/fonts/VarelaRound-Regular.ttf")),
];

/// Put the bundled fonts into the font folder (missing ones are added)
pub fn install_bundled_fonts() {
    let d = font_dir();
    let _ = std::fs::create_dir_all(&d);
    for (n, b) in BUNDLED_FONTS {
        let p = d.join(n);
        if std::fs::metadata(&p).map(|m| m.len()).ok() != Some(b.len() as u64) {
            // in one go: window and MCP server may do this at the same time, and read what is there
            let tmp = d.join(format!("{n}.{}.tmp", std::process::id()));
            if std::fs::write(&tmp, b).and_then(|_| std::fs::rename(&tmp, &p)).is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
        }
    }
}

/// User data folder: %APPDATA%\Elapse, ~/Library/Application Support/Elapse (macOS) or
/// ~/.local/share/elapse. Versions up to 0.28 (Cutline) used the same places with their name;
/// [`migrate_old_folders`] moves them once.
pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("ELAPSE_HOME") {
        return PathBuf::from(d);
    }
    // tests without a `TestHome` never touch the real data folder
    #[cfg(test)]
    return std::env::temp_dir().join(format!("elapse-test-{}", std::process::id()));
    #[allow(unreachable_code)]
    os_dir(std::env::consts::OS, "data", app_name(), &|v| std::env::var_os(v))
}

/// Cache („Clear cache“ empties it): `cache` in the data folder, ~/Library/Caches/Elapse on macOS
pub fn cache_dir() -> PathBuf {
    below_data("cache")
}

/// Log files (`applog`): `logs` in the data folder, ~/Library/Logs/Elapse on macOS
pub fn logs_dir() -> PathBuf {
    below_data("logs")
}

fn below_data(kind: &str) -> PathBuf {
    if cfg!(test) || std::env::var_os("ELAPSE_HOME").is_some() {
        return data_dir().join(kind);
    }
    os_dir(std::env::consts::OS, kind, app_name(), &|v| std::env::var_os(v))
}

/// Name of the program in folder names: (macOS and Windows, Linux)
type AppName = (&'static str, &'static str);
const NEW_NAME: AppName = ("Elapse", "elapse");
/// Name up to 0.28
const OLD_NAME: AppName = ("Cutline", "cutline");

/// Set when the old folders could not be moved (another Cutline still running): this session
/// keeps using them, the next start tries again.
static STAY_OLD: std::sync::OnceLock<()> = std::sync::OnceLock::new();

fn app_name() -> AppName {
    if STAY_OLD.get().is_some() {
        OLD_NAME
    } else {
        NEW_NAME
    }
}

/// Folder `kind` ("data", "cache" or "logs") of the system `os` (`std::env::consts::OS`) from the
/// environment variables `var`
fn os_dir(os: &str, kind: &str, (name, lower): AppName, var: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> PathBuf {
    let home = var("HOME").map(PathBuf::from);
    if let ("macos", Some(h)) = (os, &home) {
        let lib = match kind {
            "data" => "Application Support",
            "cache" => "Caches",
            _ => "Logs",
        };
        return h.join("Library").join(lib).join(name);
    }
    let data = var("APPDATA")
        .filter(|_| os == "windows")
        .map(|a| PathBuf::from(a).join(name))
        .or_else(|| home.map(|h| h.join(".local/share").join(lower)))
        .unwrap_or_else(|| PathBuf::from(format!(".{lower}")));
    if kind == "data" {
        data
    } else {
        data.join(kind)
    }
}

/// What [`move_folder`] did
#[derive(Debug, PartialEq)]
enum Moved {
    /// nothing to move (no old folder, or the new one exists already)
    Nothing,
    /// moved; a link at the old place points to the new one (`false`: the link failed)
    Done { linked: bool },
    /// the old folder could not be renamed (in use): it stays where it is
    Failed,
}

/// Rename `old` to `new` unless `new` exists or `old` is no real folder (a link left by an
/// earlier move). Afterwards a link at the old place keeps paths that other programs, shortcuts
/// or files we don't read still contain working.
fn move_folder(old: &Path, new: &Path) -> Moved {
    let real_dir = std::fs::symlink_metadata(old).is_ok_and(|m| m.is_dir() && !is_link(old));
    if !real_dir || new.exists() {
        return Moved::Nothing;
    }
    if let Some(p) = new.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    match std::fs::rename(old, new) {
        Ok(()) => {
            let linked = link_dir(new, old);
            log::info!(target: "session", "folder of the old name moved: {} -> {} (link: {linked})", old.display(), new.display());
            Moved::Done { linked }
        }
        Err(e) => {
            log::warn!(target: "session", "folder of the old name not moved, using it for now: {} ({e})", old.display());
            Moved::Failed
        }
    }
}

/// Is `p` a symbolic link or (Windows) a junction?
fn is_link(p: &Path) -> bool {
    let Ok(m) = std::fs::symlink_metadata(p) else { return false };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT: symbolic links and junctions
        if m.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    m.file_type().is_symlink()
}

/// Link `at` to the folder `target`: a junction on Windows (needs no rights), a symbolic link elsewhere
fn link_dir(target: &Path, at: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(at)
            .arg(target)
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, at).is_ok()
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (target, at);
        false
    }
}

/// Once at the start, before anything reads the data folder: the folders of the old name
/// (Cutline, up to 0.28) move to the new name. Paths into them that projects, settings and the
/// library contain are rewritten when read (`cl_core::rename`). With `ELAPSE_HOME` nothing moves.
pub fn migrate_old_folders() {
    if std::env::var_os("ELAPSE_HOME").is_some() {
        return;
    }
    let var = |v: &str| std::env::var_os(v);
    let os = std::env::consts::OS;
    match migrate_in(os, &var) {
        None => {
            let _ = STAY_OLD.set(());
            let _ = MIGRATION_NOTE.set(format!("data folder of the old name still in use, not moved: {}", data_dir().display()));
        }
        Some(Migration { known, now }) => {
            // only a move of this start goes into the log, not the link left by an earlier one
            if !now.is_empty() {
                let pairs: Vec<String> = now.iter().map(|(o, n)| format!("{} -> {}", o.display(), n.display())).collect();
                let _ = MIGRATION_NOTE.set(format!("folders of the old name: {}", pairs.join(", ")));
            }
            cl_core::rename::set_moved_dirs(known);
        }
    }
}

/// What [`migrate_old_folders`] did, for the log (it runs before the log is open)
pub static MIGRATION_NOTE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Result of [`migrate_in`]: folder pairs (old, new)
#[derive(Debug, PartialEq)]
struct Migration {
    /// all known moves, those of earlier starts included (old paths may still be in files)
    known: Vec<(PathBuf, PathBuf)>,
    /// only the moves of this start
    now: Vec<(PathBuf, PathBuf)>,
}

/// [`migrate_old_folders`] for the system `os`; `None` when the data folder could not be moved
/// (stay with the old one).
fn migrate_in(os: &str, var: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Option<Migration> {
    // the data folder holds cache and logs except on macOS, where they have their own places
    let kinds: &[&str] = if os == "macos" { &["data", "cache", "logs"] } else { &["data"] };
    let (mut out, mut now) = (Vec::new(), Vec::new());
    for kind in kinds {
        let (old, new) = (os_dir(os, kind, OLD_NAME, var), os_dir(os, kind, NEW_NAME, var));
        match move_folder(&old, &new) {
            Moved::Failed if *kind == "data" => return None,
            Moved::Failed => {}
            // a move of this start or an earlier one: old paths may still be in files
            Moved::Done { .. } => {
                now.push((old.clone(), new.clone()));
                out.push((old, new));
            }
            Moved::Nothing if is_link(&old) || (!old.exists() && new.exists()) => out.push((old, new)),
            Moved::Nothing => {}
        }
    }
    Some(Migration { known: out, now })
}

#[test]
fn system_folders_per_os() {
    let env = |v: &str| match v {
        "HOME" => Some("/Users/u".into()),
        "APPDATA" => Some(r"C:\Users\u\AppData\Roaming".into()),
        _ => None,
    };
    let mac = Path::new("/Users/u/Library");
    assert_eq!(os_dir("macos", "data", NEW_NAME, &env), mac.join("Application Support").join("Elapse"));
    assert_eq!(os_dir("macos", "cache", NEW_NAME, &env), mac.join("Caches").join("Elapse"));
    assert_eq!(os_dir("macos", "logs", NEW_NAME, &env), mac.join("Logs").join("Elapse"));
    assert_eq!(os_dir("macos", "data", OLD_NAME, &env), mac.join("Application Support").join("Cutline"));
    let win = Path::new(r"C:\Users\u\AppData\Roaming").join("Elapse");
    assert_eq!(os_dir("windows", "data", NEW_NAME, &env), win);
    assert_eq!(os_dir("windows", "cache", NEW_NAME, &env), win.join("cache"));
    assert_eq!(os_dir("windows", "logs", NEW_NAME, &env), win.join("logs"));
    assert_eq!(os_dir("windows", "data", OLD_NAME, &env), Path::new(r"C:\Users\u\AppData\Roaming").join("Cutline"));
    let linux = Path::new("/Users/u").join(".local/share/elapse");
    assert_eq!(os_dir("linux", "data", NEW_NAME, &env), linux);
    assert_eq!(os_dir("linux", "cache", NEW_NAME, &env), linux.join("cache"));
    assert_eq!(os_dir("linux", "data", OLD_NAME, &env), Path::new("/Users/u").join(".local/share/cutline"));
    assert_eq!(os_dir("macos", "data", NEW_NAME, &|_| None), Path::new(".elapse"));
}

/// First start after the rename: the old data folder moves with everything in it, a link stays
/// at the old place, and a second start finds nothing to move but still knows the pair.
#[test]
fn old_data_folder_moves_once_and_leaves_a_link() {
    let d = tempfile::tempdir().unwrap();
    let home = d.path().to_path_buf();
    let env = |v: &str| (v == "HOME").then(|| home.clone().into_os_string());
    let old = home.join(".local/share/cutline");
    std::fs::create_dir_all(old.join("Projects")).unwrap();
    std::fs::write(old.join("Projects/Film.cutline"), "{}").unwrap();
    std::fs::write(old.join("settings.json"), "{}").unwrap();
    let moved = migrate_in("linux", &env).unwrap();
    let new = home.join(".local/share/elapse");
    assert_eq!(moved.known, vec![(old.clone(), new.clone())]);
    assert_eq!(moved.now, moved.known, "the first start moves and says so");
    assert!(new.join("Projects/Film.cutline").is_file() && new.join("settings.json").is_file());
    #[cfg(unix)]
    {
        assert!(is_link(&old), "a link stays at the old place");
        assert!(old.join("settings.json").is_file(), "old paths still lead to the files");
    }
    // second start: nothing moves, the pair is still known (old paths may remain in files)
    let again = migrate_in("linux", &env).unwrap();
    assert_eq!(again.known, vec![(old.clone(), new.clone())]);
    assert_eq!(again.now, vec![], "no log note on later starts");
    assert!(new.join("settings.json").is_file());
}

/// No old folder: nothing to move. Both there (e.g. copied back by hand): the new one is used
/// and the old one is left alone.
#[test]
fn nothing_moves_without_an_old_folder_or_with_both() {
    let d = tempfile::tempdir().unwrap();
    let home = d.path().to_path_buf();
    let env = |v: &str| (v == "HOME").then(|| home.clone().into_os_string());
    assert_eq!(migrate_in("linux", &env).unwrap(), Migration { known: vec![], now: vec![] });
    let (old, new) = (home.join(".local/share/cutline"), home.join(".local/share/elapse"));
    std::fs::create_dir_all(&old).unwrap();
    std::fs::create_dir_all(&new).unwrap();
    std::fs::write(old.join("a"), "old").unwrap();
    assert_eq!(migrate_in("linux", &env).unwrap(), Migration { known: vec![], now: vec![] });
    assert_eq!(std::fs::read_to_string(old.join("a")).unwrap(), "old");
    assert!(!new.join("a").exists());
}

pub fn font_dir() -> PathBuf {
    data_dir().join("Fonts")
}

/// Bundled plugins (next to the EXE or in the repo) + user plugins.
pub fn plugin_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            v.push(d.join("plugins"));
        }
    }
    v.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins"));
    v.push(data_dir().join("Plugins"));
    v
}

/// Folder for local AI models (speech recognition, cutout) and ONNX Runtime.
pub fn models_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("ELAPSE_MODELS") {
        return PathBuf::from(d);
    }
    data_dir().join("Models")
}


#[test]
fn bundled_fonts_cover_all_template_fonts() {
    let d = tempfile::tempdir().unwrap();
    for (n, b) in BUNDLED_FONTS {
        std::fs::write(d.path().join(n), b).unwrap();
    }
    let lib = cl_fonts::FontLibrary::open(d.path()).unwrap();
    let fams = lib.families();
    // System fonts (Windows) are not bundled
    let system = ["Georgia", "Impact", "Arial", "Segoe UI", "Courier New", "Times New Roman"];
    for t in cl_fx::text::TEMPLATES {
        if let Some(f) = t.make().font_family {
            assert!(system.contains(&f.as_str()) || fams.contains_key(&f), "{}: font {f} missing", t.id);
        }
    }
    for p in crate::captions::PRESETS {
        if let Some(f) = (p.style)().font_family {
            assert!(system.contains(&f.as_str()) || fams.contains_key(&f), "{}: font {f} missing", p.id);
        }
    }
}
