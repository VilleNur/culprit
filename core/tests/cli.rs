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

#[test]
fn sessions_from_two_computers_are_compared_without_changes_in_percent() {
    let dir = std::env::temp_dir().join(format!("culprit-compare-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("sessions")).unwrap();
    for (id, imported, cpu) in [
        ("own", false, 50),
        ("later", false, 100),
        ("other", true, 100),
    ] {
        let text = format!(
            r#"{{"id":"{id}","imported":{imported},"start_ts":1000,"end_ts":1100,"segments":[{{"index":0,"start_ts":1000,"end_ts":1100,"active_secs":100,"apps":[{{"id":"app:a","name":"A","kind":"app","samples":9,"present_secs":100,"cpu_secs":{cpu},"cpu_sum_pct_secs":{cpu},"ram_peak_bytes":1000}}]}}]}}"#
        );
        std::fs::write(dir.join("sessions").join(format!("{id}.json")), text).unwrap();
    }
    let compare = |target: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_culprit"))
            .args(["compare", "own", target])
            .env("CULPRIT_STATE_DIR", &dir)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let (same, different) = (compare("later"), compare("other"));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(same.contains("(+100%)"), "{same}");
    assert!(!same.contains("different computers"), "{same}");
    assert!(!different.contains("(+"), "{different}");
    assert!(different.contains("different computers"), "{different}");
}
