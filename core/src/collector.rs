//! Live collector daemon loop with sleep-safe timing, adaptive Focus sampling,
//! exclusive locking, clean SIGTERM/SIGINT handling, queued control commands,
//! child reaping, and optional parent-tied sleep inhibition.

use std::collections::HashSet;
use std::ffi::{CString, c_ulong};
use std::fs::File;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crate::desktop::DesktopCatalog;
use crate::findings::finding;
use crate::model::{Rules, Segment, Session, SpikeEvent};
use crate::opendeck::OpenDeckCatalog;
use crate::sensors::{SensorReader, SysRoot};
use crate::session::{SessionEngine, build_trend_points};
use crate::storage::{Store, forget_inactive, make_session_id, now_unix};

static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_signal(_sig: i32) {
    STOP_REQUESTED.store(true, Ordering::SeqCst);
}

fn install_signal_handlers() {
    unsafe extern "C" {
        fn signal(sig: i32, handler: usize) -> usize;
    }
    const SIGINT: i32 = 2;
    const SIGTERM: i32 = 15;
    let handler = handle_signal as extern "C" fn(i32) as usize;
    unsafe {
        signal(SIGINT, handler);
        signal(SIGTERM, handler);
    }
}

/// Lets the recorder sleep until its next check, or until a click puts a command in the `ctl/` folder.
struct ClickWaiter(Option<File>);

impl ClickWaiter {
    /// Start watching before the first look into the folder, so no click falls in between.
    fn new(folder: &Path) -> Self {
        unsafe extern "C" {
            fn inotify_init1(flags: i32) -> i32;
            fn inotify_add_watch(fd: i32, path: *const std::ffi::c_char, mask: u32) -> i32;
        }
        const NONBLOCK_CLOEXEC: i32 = 0o2_004_000;
        const MOVED_TO: u32 = 0x80; // commands are written under another name and then renamed
        let Ok(path) = CString::new(folder.as_os_str().as_bytes()) else {
            return Self(None);
        };
        // SAFETY: `path` is a valid C string, and the new descriptor belongs to `File` alone.
        unsafe {
            let fd = inotify_init1(NONBLOCK_CLOEXEC);
            if fd < 0 {
                return Self(None);
            }
            let file = File::from_raw_fd(fd);
            Self((inotify_add_watch(fd, path.as_ptr(), MOVED_TO) >= 0).then_some(file))
        }
    }

    /// Returns after `most`, or earlier after a click or a stop signal.
    fn wait(&mut self, most: Duration) {
        #[repr(C)]
        struct PollFd {
            fd: i32,
            events: i16,
            revents: i16,
        }
        unsafe extern "C" {
            fn poll(fds: *mut PollFd, count: c_ulong, timeout_ms: i32) -> i32;
        }
        const POLLIN: i16 = 1;
        // Without the watch, look for commands five times a second.
        let Some(file) = &mut self.0 else {
            thread::sleep(most.min(Duration::from_millis(200)));
            return;
        };
        let mut watched = PollFd {
            fd: file.as_raw_fd(),
            events: POLLIN,
            revents: 0,
        };
        let ms = i32::try_from(most.as_millis() + 1).unwrap_or(i32::MAX);
        // SAFETY: one valid entry, which outlives the call.
        let ready = unsafe { poll(&raw mut watched, 1, ms) };
        if ready > 0 && (watched.revents & POLLIN == 0 || file.read(&mut [0u8; 4096]).is_err()) {
            self.0 = None; // broken: don't spin
        }
    }
}

/// Optional sleep inhibitor guard — ONLY spawned if the user explicitly enabled `inhibit_sleep`.
/// Uses Linux `PR_SET_PDEATHSIG` so `systemd-inhibit` automatically dies with SIGTERM if the
/// collector crashes or is killed with SIGKILL.
struct SleepInhibitor(Option<Child>);

impl SleepInhibitor {
    fn start(enabled: bool) -> Self {
        if !enabled {
            return Self(None);
        }
        let parent_pid = std::process::id();
        let mut cmd = Command::new("systemd-inhibit");
        cmd.args([
            "--what=sleep:idle",
            "--who=Culprit",
            "--why=Recording (turned on in Culprit's settings)",
            "--mode=block",
            "sleep",
            "infinity",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

        Self(spawn_with_pdeathsig(&mut cmd, parent_pid))
    }
}

impl Drop for SleepInhibitor {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Spawn a child with `PR_SET_PDEATHSIG(SIGTERM)` so it can never outlive a crashed parent.
fn spawn_with_pdeathsig(cmd: &mut Command, parent_pid: u32) -> Option<Child> {
    unsafe extern "C" {
        fn prctl(option: i32, arg2: usize, arg3: usize, arg4: usize, arg5: usize) -> i32;
        fn getppid() -> u32;
        fn _exit(status: i32) -> !;
    }
    const PR_SET_PDEATHSIG: i32 = 1;
    const SIGTERM: usize = 15;

    // SAFETY: only async-signal-safe syscalls (`prctl`, `getppid`, `_exit`) are called in pre_exec.
    unsafe {
        cmd.pre_exec(move || {
            prctl(PR_SET_PDEATHSIG, SIGTERM, 0, 0, 0);
            if getppid() != parent_pid {
                _exit(0);
            }
            Ok(())
        });
    }
    cmd.spawn().ok()
}

fn spawn_notify_spike(ev: &SpikeEvent) -> Option<Child> {
    let title = format!("Culprit: {} spike", ev.app_name);
    let body = format!(
        "{} hit {:.0}% for {:.0} s{}",
        ev.metric.to_uppercase(),
        ev.peak_value,
        ev.duration_secs,
        if ev.kind == "anomaly" {
            " (sudden jump)"
        } else {
            ""
        }
    );
    Command::new("notify-send")
        .args([
            "-a",
            "Culprit",
            "-i",
            "dialog-warning-symbolic",
            &title,
            &body,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()
}

/// Non-blocking wait on completed child processes so `notify-send` never leaves zombies.
fn reap_children(children: &mut Vec<Child>) {
    children.retain_mut(|child| matches!(child.try_wait(), Ok(None)));
}

/// Save a session that has ended to History, and its trends. A run under 30 s is saved only if it
/// was starred, named or showed something unusual.
fn save_finished(store: &Store, session: &Session, rules: &Rules) {
    if session.active_secs() >= 30.0 || session.is_kept() || finding(session, rules).is_some() {
        let _ = store.save_history(session);
        let _ = store.append_trends(&build_trend_points(session, rules));
    }
}

/// A recording that was cut off, as in a power cut, never got to save itself. Do it now.
/// Call only when no collector is running.
pub fn finish_cut_off(store: &Store) {
    // Holding the lock means that none is just starting either.
    let Ok(Some(_lock)) = store.try_lock_collector() else {
        return;
    };
    finish_cut_off_locked(store);
}

fn finish_cut_off_locked(store: &Store) {
    let Some(mut session) = store.load_active().filter(|s| s.state != "stopped") else {
        return;
    };
    session.state = "stopped".to_string();
    session.forget_cleared();
    if store.save_active(&session).is_ok() {
        save_finished(store, &session, &store.load_rules());
    }
}

pub fn run_collector(
    store: &Store,
    until_ts: u64,
    persistent: bool,
    inhibit_sleep: bool,
    label: String,
) -> Result<(), String> {
    // Take exclusive lock first so a second concurrent collector exits immediately
    // without disturbing the running collector's state or ctl/ queue.
    let Some(_collector_lock) = store.try_lock_collector()? else {
        return Ok(());
    };

    finish_cut_off_locked(store);

    let mut clicks = ClickWaiter::new(&store.ctl_dir());
    // Clear any stale control commands left over from an earlier run.
    let _ = store.drain_controls();

    STOP_REQUESTED.store(false, Ordering::SeqCst);
    install_signal_handlers();
    let my_pid = std::process::id();
    store.write_collector_pid(my_pid)?;

    let mut rules = store.load_rules();
    let initial_seen = store.load_seen();
    let mut reader = SensorReader::new(
        SysRoot::default(),
        OpenDeckCatalog::discover_default(),
        DesktopCatalog::load_default(),
    );

    let now = now_unix();
    let session = Session {
        id: make_session_id(now),
        label,
        keep: false,
        state: "recording".to_string(),
        persistent,
        inhibit_sleep,
        start_ts: now,
        end_ts: now,
        until_ts,
        has_battery: reader.has_battery(),
        imported: false,
        cpu_threads: 0,
        session_focused: std::collections::BTreeSet::new(),
        session_ignored: std::collections::BTreeSet::new(),
        segments: vec![Segment::new(0, now, "start")],
    };

    let _inhibitor = SleepInhibitor::start(session.inhibit_sleep);
    let mut engine = SessionEngine::new(session, reader.clock_ticks_per_sec, initial_seen);
    let _ = store.save_active(&engine.session);

    let mut last_tick = Instant::now();
    let mut last_full_scan = Instant::now() - Duration::from_secs(60);
    let mut last_save = Instant::now();
    let mut last_od_reload = Instant::now();
    let mut last_notify = Instant::now() - Duration::from_secs(60);
    let mut notify_children: Vec<Child> = Vec::new();
    let mut stop_now = false;

    while !STOP_REQUESTED.load(Ordering::SeqCst) && !stop_now {
        reap_children(&mut notify_children);

        // Drain every queued control command in order (never loses rapid clicks).
        for (cmd, arg) in store.drain_controls() {
            let t = now_unix();
            match cmd.as_str() {
                "stop" => {
                    stop_now = true;
                    break;
                }
                "extend" => {
                    if let Some(mins) = arg.and_then(|s| s.parse::<u64>().ok()) {
                        let base = if engine.session.until_ts > t {
                            engine.session.until_ts
                        } else {
                            t
                        };
                        engine.session.until_ts = base + mins * 60;
                        let _ = store.save_active(&engine.session);
                        last_save = Instant::now();
                    }
                }
                "set_until" => {
                    if let Some(ts) = arg.and_then(|s| s.parse::<u64>().ok()) {
                        engine.session.until_ts = ts;
                        let _ = store.save_active(&engine.session);
                        last_save = Instant::now();
                    }
                }
                "label" => {
                    engine.session.label = arg.unwrap_or_default();
                    let _ = store.save_active(&engine.session);
                    last_save = Instant::now();
                }
                "keep" => {
                    engine.session.keep = arg.as_deref() == Some("true");
                    let _ = store.save_active(&engine.session);
                    last_save = Instant::now();
                }
                "clear_spikes" => {
                    engine.clear_spikes();
                    let _ = store.save_active(&engine.session);
                    last_save = Instant::now();
                }
                "restore_spikes" => {
                    engine.restore_spikes();
                    let _ = store.save_active(&engine.session);
                    last_save = Instant::now();
                }
                "reload_rules" => {
                    rules = store.load_rules();
                }
                "forget_seen" => {
                    if let Some(id) = arg {
                        engine.seen_apps.remove(&id);
                        let _ = store.save_seen(&engine.seen_apps);
                    }
                }
                "prune_seen" => {
                    forget_inactive(&mut engine.seen_apps, &rules, t);
                    let _ = store.save_seen(&engine.seen_apps);
                }
                action => {
                    if arg.is_some_and(|id| engine.session.apply_rule(action, &id)) {
                        let _ = store.save_active(&engine.session);
                        last_save = Instant::now();
                    }
                }
            }
        }
        if stop_now {
            break;
        }

        let now_ts = now_unix();
        if engine.session.until_ts > 0 && now_ts >= engine.session.until_ts {
            break;
        }

        let eff_rules = rules.with_session(&engine.session);
        let has_focus = !eff_rules.focused.is_empty();
        let tick_ms = if has_focus {
            eff_rules.focus_ms
        } else {
            eff_rules.normal_ms
        };
        let elapsed = last_tick.elapsed();
        if elapsed < Duration::from_millis(tick_ms) {
            let rem = Duration::from_millis(tick_ms) - elapsed;
            let until_end = match engine.session.until_ts {
                0 => rem,
                end => Duration::from_secs(end.saturating_sub(now_ts)),
            };
            clicks.wait(rem.min(until_end));
            continue;
        }

        if last_od_reload.elapsed() >= Duration::from_secs(60) {
            reader.reload_opendeck();
            last_od_reload = Instant::now();
        }

        let dt = elapsed.as_secs_f64();
        last_tick = Instant::now();

        // Between the full scans, only the focused apps are checked.
        let do_full =
            !has_focus || last_full_scan.elapsed() >= Duration::from_millis(eff_rules.normal_ms);
        if do_full {
            last_full_scan = Instant::now();
        }

        let focused_set: HashSet<String> = eff_rules.focused.iter().cloned().collect();
        let snap = reader.snapshot(&focused_set, !do_full, do_full || has_focus);
        let res = engine.ingest(snap, now_ts, dt, do_full, &eff_rules);
        // A new part needs a starting point for every counter, or its first seconds are missed.
        reader.read_all_next = res.cut_segment;

        if rules.notify_spikes
            && !res.new_spikes.is_empty()
            && last_notify.elapsed() >= Duration::from_secs(15)
        {
            if let Some(child) = spawn_notify_spike(&res.new_spikes[0]) {
                notify_children.push(child);
            }
            last_notify = Instant::now();
        }

        // Save frequently (every 2 s) while the pop-up is open, and infrequently (every 30 s)
        // when the pop-up is closed to keep SSD writes minimal.
        let save_interval = if store.is_ui_recently_active(12) {
            Duration::from_secs(2)
        } else {
            Duration::from_secs(30)
        };
        if res.cut_segment || !res.new_spikes.is_empty() || last_save.elapsed() >= save_interval {
            let _ = store.save_active(&engine.session);
            // Only write collector-owned seen.json — never overwrite user-owned rules.json!
            let _ = store.save_seen(&engine.seen_apps);
            last_save = Instant::now();
        }
    }

    // Reap any notification children before exiting.
    for mut child in notify_children {
        let _ = child.wait();
    }

    // Finalize cleanly.
    reader.read_all_next = true;
    engine.add_late_counts(&reader.snapshot(&HashSet::new(), false, false));
    let end_ts = now_unix();
    engine.flush_all_pending_spikes(rules.spike_min_secs);
    engine.count_always_active();
    engine.session.forget_cleared();
    engine.session.state = "stopped".to_string();
    engine.session.end_ts = end_ts;
    if let Some(last) = engine.session.segments.last_mut() {
        last.end_ts = end_ts;
    }

    let _ = store.save_active(&engine.session);
    let _ = store.save_seen(&engine.seen_apps);
    save_finished(store, &engine.session, &rules);
    let _ = store.prune_history(&rules, end_ts);
    let _ = store.prune_seen(&rules, end_ts);
    store.clear_collector_pid(my_pid);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn a_recording_that_was_cut_off_reaches_history_once() {
        let (store, dir) = tmp_store("cutoff");
        let mut s = Session::from_json(
            &crate::json::parse(
                r#"{"id":"20260101-120000","start_ts":1000,"end_ts":1600,"state":"recording",
                "segments":[{"index":0,"start_ts":1000,"end_ts":1600,"active_secs":600,"apps":[]}]}"#,
            )
            .unwrap(),
        )
        .unwrap();
        store.save_active(&s).unwrap();
        finish_cut_off(&store);
        assert_eq!(store.load_active().unwrap().state, "stopped");
        assert_eq!(store.load_session(&s.id).unwrap().end_ts, 1600);
        assert_eq!(store.count_history(), 1);

        // Deleted in History: it must not come back.
        store.delete_history(&s.id).unwrap();
        finish_cut_off(&store);
        assert_eq!(store.count_history(), 0);

        // A running recording is left alone.
        s.state = "recording".into();
        store.save_active(&s).unwrap();
        let lock = store.try_lock_collector().unwrap();
        finish_cut_off(&store);
        assert_eq!(store.load_active().unwrap().state, "recording");
        assert_eq!(store.count_history(), 0);
        drop(lock);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn sleeps_until_a_click_or_the_next_check() {
        let (store, dir) = tmp_store("clicks");
        let mut clicks = ClickWaiter::new(&store.ctl_dir());
        assert!(clicks.0.is_some());
        let long = Duration::from_secs(20);

        // Nothing happens: the whole time passes.
        let t = Instant::now();
        clicks.wait(Duration::from_millis(60));
        assert!(t.elapsed() >= Duration::from_millis(60));

        // A click just before the wait isn't missed.
        let t = Instant::now();
        store.send_control("one", None).unwrap();
        clicks.wait(long);
        assert_eq!(store.drain_controls().len(), 1);

        // A click during the wait ends it.
        let other = store.clone();
        let click = thread::spawn(move || {
            thread::sleep(Duration::from_millis(80));
            other.send_control("two", None).unwrap();
        });
        clicks.wait(long);
        click.join().unwrap();
        assert_eq!(store.drain_controls().len(), 1);
        assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());

        // Old clicks don't end the next wait.
        let t = Instant::now();
        clicks.wait(Duration::from_millis(60));
        assert!(t.elapsed() >= Duration::from_millis(60));

        // Without the watch it still looks a few times a second.
        let t = Instant::now();
        ClickWaiter(None).wait(long);
        assert!(t.elapsed() < Duration::from_secs(5));
        let _ = fs::remove_dir_all(dir);
    }

    fn tmp_store(name: &str) -> (Store, std::path::PathBuf) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "culprit-collector-test-{name}-{}-{nanos}",
            std::process::id()
        ));
        let store = Store::open(dir.clone()).unwrap();
        (store, dir)
    }

    #[test]
    fn reaps_finished_children_without_leaving_zombies() {
        let child = Command::new("/bin/true")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn /bin/true");
        let mut children = vec![child];
        for _ in 0..20 {
            reap_children(&mut children);
            if children.is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(children.is_empty(), "exited child was not reaped");
    }

    #[test]
    fn spawn_with_pdeathsig_runs_and_cleans_up() {
        let mut cmd = Command::new("/bin/sleep");
        cmd.arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let child = spawn_with_pdeathsig(&mut cmd, std::process::id()).expect("spawn sleep");
        let guard = SleepInhibitor(Some(child));
        assert!(guard.0.is_some());
        drop(guard);
    }

    #[test]
    fn second_collector_exits_when_lock_held_and_stale_ctl_is_cleared_on_start() {
        let (store, dir) = tmp_store("lock-ctl");

        // 1. Holding collector lock makes a second run_collector return Ok(()) immediately without draining ctl/.
        store.send_control("stop", None).unwrap();
        let lock = store.try_lock_collector().unwrap().expect("first lock");
        run_collector(&store, 0, false, false, "blocked".into()).unwrap();
        assert_eq!(
            store.drain_controls().len(),
            1,
            "second collector must not drain ctl/ when lock is held"
        );
        drop(lock);

        // 2. Stale stop command in ctl/ before collector starts is cleared on start.
        // Set until_ts in the past so the collector exits cleanly on the first loop check
        // after clearing ctl/, without sleeping.
        store.send_control("stop", None).unwrap();
        // A program that another test starts right now may hold a copy of the lock for a moment.
        for _ in 0..200 {
            run_collector(&store, 1, false, false, "fresh".into()).unwrap();
            if store.load_active().is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(store.drain_controls().is_empty());
        let saved = store.load_active().expect("active saved");
        assert_eq!(saved.label, "fresh");

        let _ = fs::remove_dir_all(dir);
    }
}
