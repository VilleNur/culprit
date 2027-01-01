//! Atomic state persistence under ~/.local/state/culprit/ (mode 0700).

use std::collections::BTreeMap;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::findings::finding;
use crate::json::{self, Value, obj};
use crate::model::{Rules, SeenApp, Session, TrendPoint};

/// Exclusive OS file lock (released automatically on Drop or process exit).
pub struct FileLock {
    _file: File,
}

fn flock_file(path: &Path, nonblocking: bool) -> Result<Option<FileLock>, String> {
    unsafe extern "C" {
        fn flock(fd: i32, operation: i32) -> i32;
    }
    const LOCK_EX: i32 = 2;
    const LOCK_NB: i32 = 4;

    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(path)
        .map_err(|e| format!("open lock {}: {e}", path.display()))?;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    let op = if nonblocking {
        LOCK_EX | LOCK_NB
    } else {
        LOCK_EX
    };
    let rc = unsafe { flock(file.as_raw_fd(), op) };
    if rc == 0 {
        Ok(Some(FileLock { _file: file }))
    } else if nonblocking {
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::WouldBlock {
            Ok(None)
        } else {
            Err(format!("flock {}: {err}", path.display()))
        }
    } else {
        Err(format!(
            "flock {}: {}",
            path.display(),
            std::io::Error::last_os_error()
        ))
    }
}

#[derive(Clone, Debug)]
pub struct Store {
    pub root: PathBuf,
}

impl Store {
    pub fn open_default() -> Result<Self, String> {
        let root = if let Ok(custom) = env::var("CULPRIT_STATE_DIR") {
            PathBuf::from(custom)
        } else if let Ok(xdg) = env::var("XDG_STATE_HOME") {
            PathBuf::from(xdg).join("culprit")
        } else if let Ok(home) = env::var("HOME") {
            PathBuf::from(home).join(".local/state/culprit")
        } else {
            return Err("HOME is not set".to_string());
        };
        let store = Self::open(root)?;
        store.upgrade_old_files();
        Ok(store)
    }

    /// Early versions kept the seen apps in rules.json, and without a time. Move them to
    /// seen.json and count them as seen today, so they are cleaned up like the others.
    fn upgrade_old_files(&self) {
        let rules_have_seen =
            || fs::read_to_string(self.rules_path()).is_ok_and(|s| s.contains("\"seen_names\""));
        let undated = |seen: &BTreeMap<String, SeenApp>| seen.values().any(|a| a.last_seen_ts == 0);
        if !rules_have_seen() && !undated(&self.load_seen()) {
            return;
        }
        let Ok(_guard) = flock_file(&self.rules_lock_path(), false) else {
            return;
        };
        if rules_have_seen() || undated(&self.load_seen()) {
            let rules = self.load_rules();
            let mut seen = rules.seen_apps.clone();
            for (id, name) in &rules.seen_names {
                if !is_wildcard_plugin(id) && !seen.contains_key(id) {
                    let old = SeenApp::from_json(id, &Value::Str(name.clone()));
                    seen.extend(old.map(|a| (id.clone(), a)));
                }
            }
            let now = now_unix();
            for app in seen.values_mut().filter(|a| a.last_seen_ts == 0) {
                app.last_seen_ts = now;
            }
            if self.save_seen(&seen).is_ok() {
                let _ = self.save_rules(&rules);
            }
        }
    }

    pub fn open(root: PathBuf) -> Result<Self, String> {
        ensure_private_dir(&root)?;
        ensure_private_dir(&root.join("sessions"))?;
        ensure_private_dir(&root.join("ctl"))?;
        Ok(Self { root })
    }

    pub fn rules_path(&self) -> PathBuf {
        self.root.join("rules.json")
    }

    pub fn seen_path(&self) -> PathBuf {
        self.root.join("seen.json")
    }

    pub fn active_path(&self) -> PathBuf {
        self.root.join("active.json")
    }

    pub fn pid_path(&self) -> PathBuf {
        self.root.join("collector.pid")
    }

    pub fn collector_lock_path(&self) -> PathBuf {
        self.root.join("collector.lock")
    }

    pub fn rules_lock_path(&self) -> PathBuf {
        self.root.join("rules.lock")
    }

    pub fn ui_active_path(&self) -> PathBuf {
        self.root.join("ui_active")
    }

    pub fn ctl_dir(&self) -> PathBuf {
        self.root.join("ctl")
    }

    /// Acquire exclusive non-blocking collector lock; returns None if another collector is running.
    pub fn try_lock_collector(&self) -> Result<Option<FileLock>, String> {
        flock_file(&self.collector_lock_path(), true)
    }

    /// Atomically read-modify-write rules.json under an exclusive file lock (bug #10).
    pub fn update_rules<F>(&self, f: F) -> Result<Rules, String>
    where
        F: FnOnce(&mut Rules) -> Result<(), String>,
    {
        let _guard = flock_file(&self.rules_lock_path(), false)?;
        let mut rules = self.load_rules();
        f(&mut rules)?;
        self.save_rules(&rules)?;
        Ok(rules)
    }

    /// Mark that a UI pop-up recently queried status so the collector refreshes active.json promptly.
    pub fn touch_ui_active(&self) {
        let _ = atomic_write(&self.ui_active_path(), &format!("{}\n", now_unix()));
    }

    /// True if a UI pop-up queried status within `within_secs`.
    pub fn is_ui_recently_active(&self, within_secs: u64) -> bool {
        let Ok(s) = fs::read_to_string(self.ui_active_path()) else {
            return false;
        };
        let Ok(ts) = s.trim().parse::<u64>() else {
            return false;
        };
        now_unix().saturating_sub(ts) <= within_secs
    }

    /// Fast count of saved session files without parsing JSON (bug #19).
    pub fn count_history(&self) -> usize {
        let Ok(rd) = fs::read_dir(self.sessions_dir()) else {
            return 0;
        };
        rd.flatten()
            .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("json"))
            .count()
    }

    pub fn trends_path(&self) -> PathBuf {
        self.root.join("trends.json")
    }

    pub fn sessions_dir(&self) -> PathBuf {
        self.root.join("sessions")
    }

    pub fn session_path(&self, id: &str) -> Result<PathBuf, String> {
        if id.is_empty()
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(format!("invalid session id '{id}'"));
        }
        Ok(self.sessions_dir().join(format!("{id}.json")))
    }

    pub fn load_rules(&self) -> Rules {
        let mut r = fs::read_to_string(self.rules_path())
            .ok()
            .and_then(|s| json::parse(&s).ok())
            .map(|v| Rules::from_json(&v))
            .unwrap_or_default();
        // Merge collector-owned seen.json so rules.json never races with the collector.
        for (k, v) in self.load_seen() {
            r.seen_names
                .entry(k.clone())
                .or_insert_with(|| v.name.clone());
            r.seen_apps.entry(k).or_insert(v);
        }
        r
    }

    pub fn save_rules(&self, rules: &Rules) -> Result<(), String> {
        // Persist user rules without embedding seen_names/seen_apps (which live in seen.json).
        let mut val = rules.to_json();
        if let Value::Obj(m) = &mut val {
            m.remove("seen_names");
            m.remove("seen_apps");
            m.remove("sensitivity"); // follows from the limits
        }
        atomic_write(&self.rules_path(), &val.to_json_pretty())
    }

    pub fn load_seen(&self) -> BTreeMap<String, SeenApp> {
        let mut out = BTreeMap::new();
        if let Ok(text) = fs::read_to_string(self.seen_path())
            && let Ok(val) = json::parse(&text)
            && let Some(obj_map) = val.as_obj()
        {
            for (k, v) in obj_map {
                // Skip invalid wildcard plugin IDs from older builds (e.g. `opendeck:*`).
                if is_wildcard_plugin(k) {
                    continue;
                }
                if let Some(sa) = SeenApp::from_json(k, v) {
                    out.insert(k.clone(), sa);
                }
            }
        }
        out
    }

    pub fn save_seen(&self, seen: &BTreeMap<String, SeenApp>) -> Result<(), String> {
        let mut m = BTreeMap::new();
        for (k, v) in seen {
            m.insert(k.clone(), v.to_json());
        }
        atomic_write(&self.seen_path(), &Value::Obj(m).to_json_string())
    }

    pub fn forget_seen(&self, id: &str) {
        let mut seen = self.load_seen();
        if seen.remove(id).is_some() {
            let _ = self.save_seen(&seen);
        }
    }

    /// `forget_inactive` for the saved list.
    pub fn prune_seen(&self, rules: &Rules, now_ts: u64) -> usize {
        let mut seen = self.load_seen();
        let removed = forget_inactive(&mut seen, rules, now_ts);
        if removed > 0 {
            let _ = self.save_seen(&seen);
        }
        removed
    }

    pub fn load_active(&self) -> Option<Session> {
        fs::read_to_string(self.active_path())
            .ok()
            .and_then(|s| json::parse(&s).ok())
            .and_then(|v| Session::from_json(&v))
    }

    pub fn save_active(&self, session: &Session) -> Result<(), String> {
        atomic_write(&self.active_path(), &session.to_json().to_json_string())
    }

    pub fn clear_active(&self) {
        let _ = fs::remove_file(self.active_path());
    }

    pub fn save_history(&self, session: &Session) -> Result<(), String> {
        let path = self.session_path(&session.id)?;
        atomic_write(&path, &session.to_json().to_json_string())
    }

    pub fn load_session(&self, id: &str) -> Option<Session> {
        if id == "active" || id == "current" {
            return self.load_active();
        }
        if let Some(active) = self.load_active()
            && active.id == id
        {
            return Some(active);
        }
        let path = self.session_path(id).ok()?;
        fs::read_to_string(path)
            .ok()
            .and_then(|s| json::parse(&s).ok())
            .and_then(|v| Session::from_json(&v))
    }

    pub fn list_history(&self) -> Vec<Session> {
        let Ok(rd) = fs::read_dir(self.sessions_dir()) else {
            return Vec::new();
        };
        let mut sessions = Vec::new();
        for entry in rd.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if let Ok(text) = fs::read_to_string(&path)
                && let Ok(val) = json::parse(&text)
                && let Some(sess) = Session::from_json(&val)
            {
                sessions.push(sess);
            }
        }
        sessions.sort_by_key(|a| std::cmp::Reverse(a.start_ts));
        sessions
    }

    pub fn delete_history(&self, id: &str) -> Result<(), String> {
        let path = self.session_path(id)?;
        if path.exists() {
            fs::remove_file(&path).map_err(|e| format!("remove {}: {e}", path.display()))?;
        }
        Ok(())
    }

    /// Remove old sessions that aren't starred or named: quiet ones after `quiet_days`, the ones
    /// with something unusual after `retention_days` (0 = never).
    pub fn prune_history(&self, rules: &Rules, now_ts: u64) -> usize {
        let older_than =
            |s: &Session, days: u64| days > 0 && s.end_ts < now_ts.saturating_sub(days * 86_400);
        let mut removed = 0;
        for sess in self.list_history() {
            if sess.is_kept() || sess.end_ts == 0 {
                continue;
            }
            let days = if finding(&sess, rules).is_some() {
                rules.retention_days
            } else {
                rules.quiet_days
            };
            if older_than(&sess, days) && self.delete_history(&sess.id).is_ok() {
                removed += 1;
            }
        }
        removed
    }

    pub fn load_trends(&self) -> Vec<TrendPoint> {
        fs::read_to_string(self.trends_path())
            .ok()
            .and_then(|s| json::parse(&s).ok())
            .and_then(|v| {
                v.as_arr()
                    .map(|a| a.iter().filter_map(TrendPoint::from_json).collect())
            })
            .unwrap_or_default()
    }

    pub fn append_trends(&self, points: &[TrendPoint]) -> Result<(), String> {
        if points.is_empty() {
            return Ok(());
        }
        let mut all = self.load_trends();
        all.extend(points.iter().cloned());
        // Cap total stored trend points to keep file tiny.
        if all.len() > 2000 {
            let drain = all.len() - 2000;
            all.drain(..drain);
        }
        let val = Value::Arr(all.iter().map(TrendPoint::to_json).collect());
        atomic_write(&self.trends_path(), &val.to_json_string())
    }

    pub fn read_collector_pid(&self) -> Option<u32> {
        let s = fs::read_to_string(self.pid_path()).ok()?;
        let pid: u32 = s.trim().parse().ok()?;
        if is_culprit_pid_alive(pid) {
            Some(pid)
        } else {
            let _ = fs::remove_file(self.pid_path());
            None
        }
    }

    pub fn write_collector_pid(&self, pid: u32) -> Result<(), String> {
        atomic_write(&self.pid_path(), &format!("{pid}\n"))
    }

    pub fn clear_collector_pid(&self, expected_pid: u32) {
        if let Ok(s) = fs::read_to_string(self.pid_path())
            && s.trim().parse::<u32>().ok() == Some(expected_pid)
        {
            let _ = fs::remove_file(self.pid_path());
        }
    }

    pub fn send_control(&self, cmd: &str, arg: Option<&str>) -> Result<(), String> {
        static CTL_SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = CTL_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let fname = format!("{nanos:024}-{}-{seq:04}.json", std::process::id());
        let v = obj([
            ("ts", Value::Num(now_unix() as f64)),
            ("cmd", Value::Str(cmd.to_string())),
            (
                "arg",
                arg.map_or(Value::Null, |a| Value::Str(a.to_string())),
            ),
        ]);
        atomic_write(&self.ctl_dir().join(fname), &v.to_json_string())
    }

    /// Drain all queued control commands in chronological order so rapid clicks never overwrite each other.
    pub fn drain_controls(&self) -> Vec<(String, Option<String>)> {
        let Ok(rd) = fs::read_dir(self.ctl_dir()) else {
            return Vec::new();
        };
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
            .collect();
        files.sort();
        let mut out = Vec::new();
        for path in files {
            if let Ok(text) = fs::read_to_string(&path)
                && let Ok(val) = json::parse(&text)
                && let Some(cmd) = val.get("cmd").and_then(Value::as_str)
            {
                let arg = val.get("arg").and_then(Value::as_str).map(String::from);
                out.push((cmd.to_string(), arg));
            }
            let _ = fs::remove_file(&path);
        }
        out
    }

    pub fn storage_bytes(&self) -> u64 {
        dir_size(&self.root)
    }
}

/// Remove apps not seen for `rules.forget_inactive_days` days. Apps with a Pin, Focus or Ignore
/// rule always stay. Returns how many were removed.
pub fn forget_inactive(seen: &mut BTreeMap<String, SeenApp>, rules: &Rules, now_ts: u64) -> usize {
    if rules.forget_inactive_days == 0 {
        return 0;
    }
    let cutoff = now_ts.saturating_sub(rules.forget_inactive_days * 86_400);
    let before = seen.len();
    seen.retain(|id, app| {
        app.last_seen_ts >= cutoff
            || rules.pinned.contains(id)
            || rules.focused.contains(id)
            || rules.ignored.contains(id)
    });
    before - seen.len()
}

/// Plugin names with a wildcard, such as `opendeck:*`, that early versions saved by mistake.
fn is_wildcard_plugin(id: &str) -> bool {
    id.starts_with("opendeck:") && id.contains(['*', '?'])
}

fn ensure_private_dir(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    Ok(())
}

pub fn atomic_write(path: &Path, content: &str) -> Result<(), String> {
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    fs::write(&tmp, content).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    fs::rename(&tmp, path).map_err(|e| format!("rename {}: {e}", path.display()))
}

fn is_culprit_pid_alive(pid: u32) -> bool {
    let stat_path = PathBuf::from(format!("/proc/{pid}/stat"));
    let Ok(s) = fs::read_to_string(stat_path) else {
        return false;
    };
    s.contains("(culprit)") || s.contains("(culprit-")
}

fn dir_size(dir: &Path) -> u64 {
    let Ok(rd) = fs::read_dir(dir) else { return 0 };
    let mut total = 0u64;
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            total += dir_size(&p);
        } else if let Ok(m) = e.metadata() {
            total += m.len();
        }
    }
    total
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn make_session_id(ts: u64) -> String {
    // UTC compact timestamp `YYYYMMDD-HHMMSS` without external chrono crate.
    let (y, m, d, hh, mm, ss) = unix_to_utc(ts);
    format!("{y:04}{m:02}{d:02}-{hh:02}{mm:02}{ss:02}")
}

/// Howard Hinnant civil-from-days algorithm for UTC timestamps.
pub fn unix_to_utc(ts: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (ts / 86_400) as i64;
    let rem = ts % 86_400;
    let hh = (rem / 3600) as u32;
    let mm = ((rem % 3600) / 60) as u32;
    let ss = (rem % 60) as u32;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let y = y + if m <= 2 { 1 } else { 0 };
    (y, m, d, hh, mm, ss)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Segment;

    #[test]
    fn prunes_old_unkept_sessions_and_preserves_kept_ones() {
        let tmp = env::temp_dir().join(format!(
            "culprit-store-test-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let store = Store::open(tmp.clone()).unwrap();
        let now = 2_000_000_000u64;
        let old_ts = now - 10 * 86_400; // 10 days old

        let make = |id: &str, end_ts: u64, keep: bool| Session {
            id: id.into(),
            label: "".into(),
            keep,
            state: "stopped".into(),
            persistent: true,
            inhibit_sleep: false,
            start_ts: end_ts - 600,
            end_ts,
            until_ts: 0,
            has_battery: false,
            cpu_threads: 0,
            session_focused: std::collections::BTreeSet::new(),
            session_ignored: std::collections::BTreeSet::new(),
            segments: vec![Segment::new(0, end_ts - 600, "start")],
        };

        store
            .save_history(&make("old_drop", old_ts, false))
            .unwrap();
        store.save_history(&make("old_keep", old_ts, true)).unwrap();
        store
            .save_history(&make("recent", now - 86_400, false))
            .unwrap();

        let mut named = make("old_named", old_ts, false);
        named.label = "Before the update".into();
        store.save_history(&named).unwrap();
        let mut unusual = make("old_unusual", old_ts, false);
        unusual.segments[0].active_secs = 600.0;
        let mut app = crate::model::AppMetrics::new(
            "app:game".into(),
            "Game".into(),
            String::new(),
            crate::model::AppKind::App,
        );
        app.spike_count = 5;
        unusual.segments[0].apps.insert("app:game".into(), app);
        store.save_history(&unusual).unwrap();

        let mut rules = Rules::default();
        assert_eq!((rules.quiet_days, rules.retention_days), (2, 30));
        assert_eq!(store.prune_history(&rules, now), 1);
        for id in ["old_named", "old_unusual"] {
            assert!(store.load_session(id).is_some(), "{id} must stay");
        }
        rules.retention_days = 7;
        assert_eq!(store.prune_history(&rules, now), 1);
        assert!(store.load_session("old_unusual").is_none());
        rules.quiet_days = 0;
        assert_eq!(store.prune_history(&rules, now + 900 * 86_400), 0);
        let remaining: Vec<String> = store.list_history().into_iter().map(|s| s.id).collect();
        assert!(remaining.contains(&"old_keep".to_string()));
        assert!(remaining.contains(&"recent".to_string()));
        assert!(!remaining.contains(&"old_drop".to_string()));

        // Verify queued control commands drain in order without overwriting each other
        store.send_control("extend", Some("15")).unwrap();
        store.send_control("label", Some("v2")).unwrap();
        let cmds = store.drain_controls();
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[0].0, "extend");
        assert_eq!(cmds[1].0, "label");
        assert!(store.drain_controls().is_empty());

        // Verify seen.json stays independent of rules.json and supports pruning inactive apps
        let mut seen = BTreeMap::new();
        seen.insert(
            "app:brave".into(),
            SeenApp {
                name: "Brave".into(),
                kind: crate::model::AppKind::App,
                last_seen_ts: now - 40 * 86_400, // old, but pinned -> kept!
            },
        );
        seen.insert(
            "app:removed".into(),
            SeenApp {
                name: "Removed App".into(),
                kind: crate::model::AppKind::App,
                last_seen_ts: now - 40 * 86_400, // old and unruled -> pruned!
            },
        );
        seen.insert(
            "app:fresh".into(),
            SeenApp {
                name: "Fresh App".into(),
                kind: crate::model::AppKind::App,
                last_seen_ts: now - 2 * 86_400, // recent -> kept!
            },
        );
        store.save_seen(&seen).unwrap();
        let mut rules = Rules::default();
        rules.pinned.insert("app:brave".into());
        rules.forget_inactive_days = 30;
        store.save_rules(&rules).unwrap();
        let loaded = store.load_rules();
        assert_eq!(
            loaded.seen_names.get("app:brave").map(String::as_str),
            Some("Brave")
        );
        assert!(loaded.pinned.contains("app:brave"));

        assert_eq!(store.prune_seen(&loaded, now), 1);
        let after_prune = store.load_seen();
        assert!(after_prune.contains_key("app:brave"));
        assert!(after_prune.contains_key("app:fresh"));
        assert!(!after_prune.contains_key("app:removed"));

        // Exclusive collector lock prevents a second collector (bug #9)
        let lock1 = store.try_lock_collector().unwrap();
        assert!(lock1.is_some());
        assert!(store.try_lock_collector().unwrap().is_none());
        drop(lock1);
        assert!(store.try_lock_collector().unwrap().is_some());

        // Locked rules read-change-write (bug #10)
        store
            .update_rules(|r| {
                r.pinned.insert("app:alpha".into());
                Ok(())
            })
            .unwrap();
        assert!(store.load_rules().pinned.contains("app:alpha"));

        // Fast history file count without parsing (bug #19)
        assert_eq!(store.count_history(), 3);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn moves_old_seen_names_out_of_rules_and_dates_them() {
        let tmp = env::temp_dir().join(format!("culprit-upgrade-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let store = Store::open(tmp.clone()).unwrap();
        fs::write(
            store.rules_path(),
            r#"{"pinned":["app:mail"],"seen_names":{"app:mail":"Mail","app:old":"Old","opendeck:*":"*"}}"#,
        )
        .unwrap();
        fs::write(store.seen_path(), r#"{"app:brave":"Brave"}"#).unwrap();

        store.upgrade_old_files();

        let text = fs::read_to_string(store.rules_path()).unwrap();
        assert!(!text.contains("seen_names") && !text.contains("opendeck:*"));
        assert!(store.load_rules().pinned.contains("app:mail"));
        let seen = store.load_seen();
        assert_eq!(
            seen.keys().map(String::as_str).collect::<Vec<_>>(),
            ["app:brave", "app:mail", "app:old"]
        );
        let now = now_unix();
        assert!(seen.values().all(|a| now - a.last_seen_ts < 60));

        // A month later they go, except the pinned one.
        let rules = store.load_rules();
        assert_eq!(store.prune_seen(&rules, now + 31 * 86_400), 2);
        assert_eq!(store.load_seen().len(), 1);
        let _ = fs::remove_dir_all(tmp);
    }
}
