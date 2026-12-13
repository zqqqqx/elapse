//! The project was called Cutline until version 0.28. What older versions wrote stays readable:
//!
//! - projects end in `.elapse`; `.cutline` files are opened like before and keep their name
//! - the data folder moved once at the first start (`%APPDATA%\Cutline` → `%APPDATA%\Elapse`);
//!   paths into the old folder that projects, settings and the library still contain are
//!   rewritten when they are read ([`moved_paths`])

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// File extension of new projects, backups and templates
pub const PROJECT_EXT: &str = "elapse";
/// File extension of projects saved up to 0.28 (still opened)
pub const OLD_PROJECT_EXT: &str = "cutline";
/// Both extensions, the current one first (file dialogs)
pub const PROJECT_EXTS: [&str; 2] = [PROJECT_EXT, OLD_PROJECT_EXT];

/// Does the extension belong to a project (`elapse` or `cutline`)?
pub fn is_project_ext(ext: &std::ffi::OsStr) -> bool {
    ext == PROJECT_EXT || ext == OLD_PROJECT_EXT
}

/// Is the path a project file by its extension?
pub fn is_project_file(p: &Path) -> bool {
    p.extension().is_some_and(is_project_ext)
}

/// `<dir>/<stem>.elapse`
pub fn project_file(dir: &Path, stem: &str) -> PathBuf {
    dir.join(format!("{stem}.{PROJECT_EXT}"))
}

/// Is there a project named `stem` in `dir`, with either extension?
pub fn project_exists(dir: &Path, stem: &str) -> bool {
    PROJECT_EXTS.iter().any(|e| dir.join(format!("{stem}.{e}")).exists())
}

static MOVED: OnceLock<Vec<(String, String)>> = OnceLock::new();

/// Once at the start, after folders of the old name were moved: (old, new) pairs that
/// [`moved_paths`] rewrites from then on. Later calls change nothing.
pub fn set_moved_dirs(dirs: Vec<(PathBuf, PathBuf)>) {
    let _ = MOVED.set(
        dirs.into_iter()
            .filter_map(|(o, n)| Some((o.to_str()?.trim_end_matches(['/', '\\']).to_string(), n.to_str()?.trim_end_matches(['/', '\\']).to_string())))
            .filter(|(o, n)| !o.is_empty() && o != n)
            .collect(),
    );
}

/// JSON text with every path into a moved folder (see [`set_moved_dirs`]) pointing into the new one
pub fn moved_paths(json: &str) -> Cow<'_, str> {
    match MOVED.get() {
        Some(dirs) if !dirs.is_empty() => rewrite(json, dirs),
        _ => Cow::Borrowed(json),
    }
}

/// [`moved_paths`] with explicit folders. A folder only counts as a whole path part: it must be
/// followed by a separator or the end of the string, so `Cutline Backup` stays untouched.
pub fn rewrite<'a>(json: &'a str, dirs: &[(String, String)]) -> Cow<'a, str> {
    let mut out = Cow::Borrowed(json);
    for (old, new) in dirs {
        // as written with backslashes and with forward slashes, each encoded as in JSON
        let mut forms = vec![(old.clone(), new.clone())];
        if old.contains('\\') {
            forms.push((old.replace('\\', "/"), new.replace('\\', "/")));
        }
        for (o, n) in forms {
            let enc = |s: &str| serde_json::to_string(s).map(|q| q[1..q.len() - 1].to_string()).unwrap_or_default();
            let (o, n) = (enc(&o), enc(&n));
            if !out.contains(o.as_str()) {
                continue;
            }
            let src = out.into_owned();
            let mut res = String::with_capacity(src.len());
            let mut rest = src.as_str();
            while let Some(i) = rest.find(o.as_str()) {
                let after = &rest[i + o.len()..];
                let whole = after.starts_with("\\\\") || after.starts_with('/') || after.starts_with('"');
                res.push_str(&rest[..i]);
                res.push_str(if whole { &n } else { &o });
                rest = after;
            }
            res.push_str(rest);
            out = Cow::Owned(res);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dirs(o: &str, n: &str) -> Vec<(String, String)> {
        vec![(o.into(), n.into())]
    }

    #[test]
    fn paths_into_the_old_data_folder_point_into_the_new_one() {
        let d = dirs(r"C:\Users\a\AppData\Roaming\Cutline", r"C:\Users\a\AppData\Roaming\Elapse");
        let v = json!({
            "a": r"C:\Users\a\AppData\Roaming\Cutline\Epidemic Sound\Tracks\t1.mp3",
            "b": "C:/Users/a/AppData/Roaming/Cutline/Projects/Film.cutline",
            "c": r"C:\Users\a\AppData\Roaming\Cutline",
            "d": r"C:\Users\a\AppData\Roaming\Cutline Backup\x.mp4",
            "e": r"D:\Videos\Cutline\x.mp4",
            "f": "Cutline is great",
        });
        let out: serde_json::Value = serde_json::from_str(&rewrite(&v.to_string(), &d)).unwrap();
        assert_eq!(out["a"], r"C:\Users\a\AppData\Roaming\Elapse\Epidemic Sound\Tracks\t1.mp3");
        assert_eq!(out["b"], "C:/Users/a/AppData/Roaming/Elapse/Projects/Film.cutline", "the file keeps its extension");
        assert_eq!(out["c"], r"C:\Users\a\AppData\Roaming\Elapse");
        assert_eq!(out["d"], v["d"], "another folder that starts the same");
        assert_eq!(out["e"], v["e"], "a folder of the user named Cutline");
        assert_eq!(out["f"], v["f"]);
    }

    #[test]
    fn unix_paths_and_untouched_text_stay_borrowed() {
        let d = dirs("/home/a/.local/share/cutline", "/home/a/.local/share/elapse");
        let v = json!({ "p": "/home/a/.local/share/cutline/Projects/x.cutline", "q": "/home/a/.local/share/cutline2/y" });
        let out: serde_json::Value = serde_json::from_str(&rewrite(&v.to_string(), &d)).unwrap();
        assert_eq!(out["p"], "/home/a/.local/share/elapse/Projects/x.cutline");
        assert_eq!(out["q"], v["q"]);
        let plain = json!({ "p": "/media/x.mp4" }).to_string();
        assert!(matches!(rewrite(&plain, &d), Cow::Borrowed(_)));
    }

    #[test]
    fn both_extensions_are_projects() {
        assert!(is_project_file(Path::new("a/Film.elapse")));
        assert!(is_project_file(Path::new("a/Film.cutline")));
        assert!(!is_project_file(Path::new("a/Film.json")));
        let d = std::env::temp_dir().join(format!("elapse-rename-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert!(!project_exists(&d, "Film"));
        std::fs::write(d.join("Film.cutline"), "{}").unwrap();
        assert!(project_exists(&d, "Film"));
        assert_eq!(project_file(&d, "Neu"), d.join("Neu.elapse"));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
