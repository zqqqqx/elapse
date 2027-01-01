//! The MCP server without a window (`elapse --mcp`) in a data folder where Elapse never ran.

use std::io::Write;
use std::process::{Command, Stdio};

/// Bug: only the window installed the bundled fonts, so texts in Anton came out in another font
#[test]
fn bundled_fonts_are_there_without_a_window() {
    let home = tempfile::tempdir().unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_elapse"))
        .arg("--mcp")
        .env("ELAPSE_HOME", home.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let ask = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_fonts","arguments":{}}}"#;
    // closing the pipe ends the server
    writeln!(c.stdin.take().unwrap(), "{ask}").unwrap();
    let out = String::from_utf8(c.wait_with_output().unwrap().stdout).unwrap();
    assert!(out.contains("Anton") && out.contains("Bebas Neue"), "{out}");
    let left: Vec<_> = std::fs::read_dir(home.path().join("Fonts")).unwrap().flatten().map(|e| e.file_name()).filter(|n| !n.to_string_lossy().ends_with(".ttf")).collect();
    assert!(left.is_empty(), "{left:?}");
}
