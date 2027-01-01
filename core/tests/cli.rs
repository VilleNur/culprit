//! The program as it is run from a terminal.

use std::process::{Command, Stdio};

#[test]
fn a_closed_pipe_is_not_an_error_message() {
    let dir = std::env::temp_dir().join(format!("culprit-cli-{}", std::process::id()));
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader); // as when `head` has seen enough
    let out = Command::new(env!("CARGO_BIN_EXE_culprit"))
        .arg("--help")
        .env("CULPRIT_STATE_DIR", &dir)
        .stdout(writer)
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
}
