//! `cutline`: the program file of versions up to 0.28, now only a starter for `elapse` in the
//! same folder. Shortcuts, file associations, MCP client configurations and the restart after an
//! update of an older version still call `cutline`; this passes every argument on, and the
//! standard streams too (`cutline --mcp project.cutline`).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};

/// The real program next to the starter
fn target(starter: &Path) -> Option<PathBuf> {
    let name = if cfg!(windows) { "elapse.exe" } else { "elapse" };
    Some(starter.parent()?.join(name))
}

fn main() {
    let Some(exe) = std::env::current_exe().ok().and_then(|p| target(&p)) else {
        eprintln!("elapse: program folder not found");
        std::process::exit(1);
    };
    let mut cmd = std::process::Command::new(&exe);
    cmd.args(std::env::args_os().skip(1));
    // macOS and Linux: become the program (same process, so an old Cutline.app keeps its identity)
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let e = cmd.exec();
        eprintln!("{}: {e}", exe.display());
        std::process::exit(1);
    }
    // Windows: start it and wait, so callers that wait (MCP over stdio) see its end and exit code
    #[cfg(not(unix))]
    match cmd.status() {
        Ok(s) => std::process::exit(s.code().unwrap_or(0)),
        Err(e) => {
            eprintln!("{}: {e}", exe.display());
            std::process::exit(1);
        }
    }
}

#[test]
fn starts_the_program_next_to_it() {
    let dir = Path::new("C:/Programs/Cutline");
    let want = if cfg!(windows) { "elapse.exe" } else { "elapse" };
    assert_eq!(target(&dir.join("cutline.exe")), Some(dir.join(want)));
}
