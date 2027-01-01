//! Moving a saved session to another computer, as a file.
//!
//! An imported file may come from anywhere, so it is checked and cleaned before it is saved: size,
//! format and id, no control characters (a report is printed in a terminal), and icons only by name:
//! Plasma would also load one from a web address, and a path in an exported file tells the user name.

use std::fs;
use std::path::Path;

use crate::json::{Value, obj, parse};
use crate::model::{Session, ThreadStat};
use crate::session::Redactions;
use crate::storage::{Store, atomic_write};

const FORMAT: u64 = 1;
const MAX_BYTES: u64 = 32 * 1024 * 1024;
const MAX_TEXT: usize = 300;
/// Far above every real number, and small enough to be added up safely.
const MAX_NUMBER: f64 = 1e15;
const SUFFIX: &str = "-imported";

pub fn export(store: &Store, id: &str, file: &Path) -> Result<(), String> {
    export_without(store, id, file, &Redactions::of_this_computer())
}

fn export_without(
    store: &Store,
    id: &str,
    file: &Path,
    private: &Redactions,
) -> Result<(), String> {
    let mut session = store
        .load_session(id)
        .ok_or_else(|| format!("session '{id}' not found"))?;
    drop_icon_paths(&mut session);
    let mut body = session.to_json();
    redact(&mut body, "", private);
    let out = obj([
        ("culprit_session", Value::Num(FORMAT as f64)),
        ("session", body),
    ]);
    atomic_write(file, &out.to_json_string())
}

/// Returns the id of the new session.
pub fn import(store: &Store, file: &Path) -> Result<String, String> {
    const NOT_OURS: &str = "This file isn't a session exported from Culprit.";
    let info = fs::metadata(file).map_err(|e| format!("The file could not be read: {e}"))?;
    if !info.is_file() || info.len() > MAX_BYTES {
        return Err(NOT_OURS.into());
    }
    let bytes = fs::read(file).map_err(|e| format!("The file could not be read: {e}"))?;
    let text = String::from_utf8(bytes).map_err(|_| NOT_OURS)?;
    let mut v = parse(&text).map_err(|_| NOT_OURS)?;
    match v.get("culprit_session").and_then(Value::as_u64) {
        Some(FORMAT) => {}
        Some(n) if n > FORMAT => {
            return Err("This file is from a newer Culprit. Update Culprit here first.".into());
        }
        _ => return Err(NOT_OURS.into()),
    }
    clean(&mut v);
    let mut session = v
        .get("session")
        .and_then(Session::from_json)
        .filter(|s| s.start_ts > 0 && s.active_secs() > 0.0)
        .ok_or(NOT_OURS)?;

    let same = |id: &str| {
        store.load_session(id).is_some_and(|old| {
            old.start_ts == session.start_ts && old.active_secs() == session.active_secs()
        })
    };
    let original = session.id.trim_end_matches(SUFFIX).to_string();
    let id = format!("{original}{SUFFIX}");
    if original.is_empty() || original.len() > 64 || store.session_path(&id).is_err() {
        return Err(NOT_OURS.into());
    }
    if same(&original) || store.session_path(&id)?.exists() {
        return Err("This session is already in History.".into());
    }

    session.id.clone_from(&id);
    session.imported = true;
    session.keep = true; // it may be older than quiet sessions are kept
    session.state = "stopped".into();
    session.until_ts = 0;
    session.session_focused.clear();
    session.session_ignored.clear();
    session.forget_cleared();
    for app in session
        .segments
        .iter_mut()
        .flat_map(|s| s.apps.values_mut())
    {
        app.top_threads.truncate(20);
        app.top_threads.retain(|t: &ThreadStat| !t.name.is_empty());
        app.child_names.truncate(20);
    }
    drop_icon_paths(&mut session);
    store.save_history(&session)?;
    Ok(id)
}

fn drop_icon_paths(session: &mut Session) {
    let plain = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    for app in session
        .segments
        .iter_mut()
        .flat_map(|s| s.apps.values_mut())
    {
        if !app.icon.chars().all(plain) {
            app.icon.clear();
        }
    }
}

/// Replaces private names in the texts of a session, as in a copied report.
fn redact(v: &mut Value, key: &str, private: &Redactions) {
    // Only what comes after `app:` in an id.
    let in_id = |id: &str| match id.split_once(':') {
        Some((kind, rest)) => format!("{kind}:{}", private.scrub(rest)),
        None => private.scrub(id),
    };
    match v {
        Value::Str(s) => match key {
            "id" | "app_id" => *s = in_id(s),
            "name" | "app_name" | "label" | "child_names" => *s = private.scrub(s),
            _ => {}
        },
        Value::Arr(items) => items.iter_mut().for_each(|x| redact(x, key, private)),
        Value::Obj(map) if key == "used_by" => {
            *map = std::mem::take(map)
                .into_iter()
                .map(|(id, n)| (in_id(&id), n))
                .collect();
        }
        Value::Obj(map) => map.iter_mut().for_each(|(k, x)| redact(x, k, private)),
        _ => {}
    }
}

/// No control characters, and no `<`: a name must never be shown as a picture from the web.
fn clean_text(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .map(|c| if c == '<' { '‹' } else { c })
        .take(MAX_TEXT)
        .collect()
}

fn clean(v: &mut Value) {
    match v {
        Value::Str(s) => *s = clean_text(s),
        Value::Num(n) => *n = n.clamp(-MAX_NUMBER, MAX_NUMBER),
        Value::Arr(items) => items.iter_mut().for_each(clean),
        Value::Obj(map) => {
            for (key, mut value) in std::mem::take(map) {
                clean(&mut value);
                map.insert(clean_text(&key), value);
            }
        }
        Value::Null | Value::Bool(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Rules;

    /// A store in a folder of its own, which is removed at the end of the test.
    struct TestStore(Store, std::path::PathBuf);

    impl std::ops::Deref for TestStore {
        type Target = Store;
        fn deref(&self) -> &Store {
            &self.0
        }
    }

    impl Drop for TestStore {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.1);
        }
    }

    fn store(name: &str) -> TestStore {
        let dir =
            std::env::temp_dir().join(format!("culprit-transfer-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        TestStore(Store::open(dir.clone()).unwrap(), dir)
    }

    fn sample(extra: &str) -> Session {
        let text = format!(
            r#"{{"id":"20260101-120000","label":"Before","start_ts":1000,"end_ts":1600,"state":"recording",
            "until_ts":99,"session_focused":["app:x"],"segments":[{{"index":0,"start_ts":1000,"end_ts":1600,
            "active_secs":600,"apps":[{{"id":"app:x","name":"X","icon":"firefox","kind":"app","samples":3,
            "present_secs":600,"cpu_secs":5,"wakeups_total":900,"wakeups_all_threads":true{extra}}}]}}]}}"#
        );
        Session::from_json(&parse(&text).unwrap()).unwrap()
    }

    #[test]
    fn a_session_moves_to_another_computer() {
        let (here, there) = (store("here"), store("there"));
        here.save_history(&sample("")).unwrap();
        let file = here.sessions_dir().join("../laptop.json");
        export(&here, "20260101-120000", &file).unwrap();

        let id = import(&there, &file).unwrap();
        assert_eq!(id, "20260101-120000-imported");
        let s = there.load_session(&id).unwrap();
        assert!(s.imported && s.keep);
        assert_eq!((s.label.as_str(), s.state.as_str()), ("Before", "stopped"));
        assert_eq!(s.until_ts, 0);
        assert!(s.session_focused.is_empty());
        let app = &s.segments[0].apps["app:x"];
        assert_eq!((app.wakeups_total, app.icon.as_str()), (900, "firefox"));
        // However old it is, it stays until the user lets it go.
        assert_eq!(
            there.prune_history(&Rules::default(), u64::from(u32::MAX)),
            0
        );

        // Only once, and not back to where it came from.
        assert!(import(&there, &file).unwrap_err().contains("already"));
        assert!(import(&here, &file).unwrap_err().contains("already"));
        export(&there, &id, &file).unwrap();
        assert!(import(&here, &file).unwrap_err().contains("already"));
        assert_eq!(here.count_history(), 1);
    }

    #[test]
    fn an_exported_file_has_no_paths_or_private_names() {
        let st = store("paths");
        let mut s = sample(r#","child_names":["Someone-helper"]"#);
        let mut other = s.segments[0].apps["app:x"].clone();
        (other.id, other.name) = ("app:someone-tool".into(), "Someone-tool".into());
        s.segments[0].apps.insert(other.id.clone(), other);
        s.label = "someone's pc".into();
        s.segments[0].apps.get_mut("app:x").unwrap().icon = "/home/someone/plugin/icon.png".into();
        st.save_history(&s).unwrap();
        let file = st.sessions_dir().join("../out.json");
        let private = Redactions::new(Some("someone"), Some("pc"), Some("/home/someone"));
        export_without(&st, &s.id, &file, &private).unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert!(!text.to_lowercase().contains("someone"), "{text}");
        assert!(text.contains("app:<user>-tool"));
        let own = st.load_session(&s.id).unwrap();
        assert!(
            own.segments[0].apps["app:x"].icon.ends_with("icon.png"),
            "unchanged here"
        );
    }

    #[test]
    fn other_files_are_refused() {
        let st = store("refused");
        let file = st.sessions_dir().join("../in.json");
        let ok = r#"{"id":"a","start_ts":1,"segments":[{"index":0,"start_ts":1,"end_ts":9,"active_secs":8,"apps":[]}]}"#;
        for text in [
            String::new(),
            "not json".into(),
            "{}".into(),
            ok.into(),
            r#"{"culprit_session":1}"#.into(),
            r#"{"culprit_session":1,"session":{"id":"a","start_ts":1,"segments":[]}}"#.into(),
            format!(r#"{{"culprit_session":2,"session":{ok}}}"#),
            format!(
                r#"{{"culprit_session":1,"session":{}}}"#,
                ok.replace("\"a\"", "\"../../x\"")
            ),
            format!(
                r#"{{"culprit_session":1,"session":{}}}"#,
                ok.replace("\"a\"", "\"\"")
            ),
            format!(r#"{{"culprit_session":{}"#, "[".repeat(1_000_000)),
            format!(r#"{{"culprit_session":{}"#, r#"{"a":"#.repeat(1_000_000)),
        ] {
            fs::write(&file, &text).unwrap();
            let e = import(&st, &file).unwrap_err();
            assert!(e.contains("isn't a session") || e.contains("newer"), "{e}");
        }
        fs::write(&file, [0xff, 0xfe, 0x00]).unwrap();
        assert!(import(&st, &file).is_err());
        assert!(import(&st, st.sessions_dir().as_path()).is_err());
        assert!(import(&st, Path::new("/nonexistent/x.json")).is_err());
        assert_eq!(st.count_history(), 0);
        fs::write(&file, format!(r#"{{"culprit_session":1,"session":{ok}}}"#)).unwrap();
        assert_eq!(import(&st, &file).unwrap(), "a-imported");
    }

    #[test]
    fn a_hostile_file_is_cleaned() {
        let st = store("hostile");
        let mut s = sample(r#","ram_peak_bytes":1e300,"child_names":["a\u001b[2Jb"]"#);
        let app = s.segments[0].apps.get_mut("app:x").unwrap();
        app.name = format!("\u{1b}]0;x\u{7}{}", "n".repeat(5000));
        app.icon = "https://example.org/x.png".into();
        s.label = "a\nb<img src='http://example.org/x.png'>".into();
        let file = st.sessions_dir().join("../in.json");
        let text = obj([
            ("culprit_session", Value::Num(1.0)),
            ("session", s.to_json()),
        ]);
        fs::write(&file, text.to_json_string()).unwrap();

        let got = st.load_session(&import(&st, &file).unwrap()).unwrap();
        assert_eq!(got.label, "ab‹img src='http://example.org/x.png'>");
        let app = &got.segments[0].apps["app:x"];
        assert_eq!(app.icon, "");
        assert_eq!(app.name.chars().count(), 300);
        assert!(!app.name.contains('\u{1b}'));
        assert_eq!(app.child_names, ["a[2Jb"]);
        assert!(app.ram_peak_bytes <= 1_000_000_000_000_000);
    }
}
