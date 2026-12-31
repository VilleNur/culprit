//! Tests of the whole measuring chain: a made-up /proc, the reader and the session engine.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::PathBuf;

use crate::desktop::DesktopCatalog;
use crate::model::{AppMetrics, BatterySummary, Rules, Segment, Session};
use crate::opendeck::OpenDeckCatalog;
use crate::sensors::{SensorReader, SysRoot};
use crate::session::SessionEngine;

const MIB: u64 = 1024 * 1024;

struct Machine {
    dir: PathBuf,
    now: f64,
    reader: SensorReader,
    engine: SessionEngine,
    rules: Rules,
}

fn session() -> Session {
    Session {
        id: "test".into(),
        label: String::new(),
        keep: false,
        state: "recording".into(),
        persistent: true,
        inhibit_sleep: false,
        start_ts: 1000,
        end_ts: 1000,
        until_ts: 0,
        has_battery: false,
        session_focused: BTreeSet::new(),
        session_ignored: BTreeSet::new(),
        segments: vec![Segment::new(0, 1000, "start")],
    }
}

impl Machine {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("culprit-measure-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("proc")).unwrap();
        let root = SysRoot {
            proc: dir.join("proc"),
            sys: dir.join("sys"),
        };
        let mut reader =
            SensorReader::new(root, OpenDeckCatalog::default(), DesktopCatalog::default());
        reader.clock_ticks_per_sec = 100.0;
        Self {
            dir,
            now: 1000.0,
            reader,
            engine: SessionEngine::new(session(), 100.0, BTreeMap::new()),
            rules: Rules::default(),
        }
    }

    fn write(&self, pid: u32, file: &str, text: String) {
        let path = self.dir.join("proc").join(pid.to_string()).join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// `cpu` in seconds, `started` in seconds after boot, memory in MiB.
    fn process(&self, pid: u32, name: &str, started: f64, cpu: f64, rss: u64, pss: u64) {
        let (start, ticks) = ((started * 100.0) as u64, (cpu * 100.0) as u64);
        let stat =
            format!("{pid} ({name}) S 1 0 0 0 -1 0 0 0 0 0 {ticks} 0 0 0 20 0 1 0 {start} 0");
        self.write(pid, "stat", stat);
        self.write(pid, "status", format!("VmRSS: {} kB\n", rss * 1024));
        self.write(pid, "smaps_rollup", format!("Pss: {} kB\n", pss * 1024));
    }

    fn switches(&self, pid: u32, main: u64, other: u64) {
        self.write(
            pid,
            "status",
            format!("VmRSS: 2048 kB\nvoluntary_ctxt_switches: {main}\n"),
        );
        for (tid, n) in [(pid, main), (pid + 1, other)] {
            self.write(
                pid,
                &format!("task/{tid}/status"),
                format!("voluntary_ctxt_switches: {n}\n"),
            );
        }
    }

    fn gpu(&self, pid: u32, file: u32, client: u32, used_secs: f64) {
        let ns = (used_secs * 1e9) as u64;
        self.write(
            pid,
            &format!("fdinfo/{file}"),
            format!("drm-driver: amdgpu\ndrm-pdev: 0\ndrm-client-id: {client}\ndrm-engine-gfx: {ns} ns\n"),
        );
    }

    fn tick(&mut self, secs: f64, full: bool) {
        self.now += secs;
        let proc = self.dir.join("proc");
        fs::write(proc.join("uptime"), format!("{} 0\n", self.now)).unwrap();
        // 4 cores
        let total = (self.now * 400.0) as u64;
        fs::write(proc.join("stat"), format!("cpu {total} 0 0 0\ncpu0 0\n")).unwrap();
        let focused: HashSet<String> = self.rules.focused.iter().cloned().collect();
        let snap = self.reader.snapshot(&focused, !full, true);
        self.engine
            .ingest(snap, self.now as u64, secs, full, &self.rules);
    }

    fn app(&self, id: &str) -> &AppMetrics {
        &self.engine.session.segments.last().unwrap().apps[id]
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.02 * b.abs().max(1.0)
}

#[test]
fn turning_focus_on_and_off_does_not_count_old_thread_switches() {
    let mut m = Machine::new("switches");
    m.process(50, "idle", 1.0, 0.0, 2, 2);
    m.switches(50, 100, 900_000);
    m.tick(2.0, true);
    m.tick(2.0, true);
    m.rules.focused.insert("app:idle".into());
    m.tick(0.5, false);
    m.tick(0.5, false);
    m.rules.focused.clear();
    m.tick(2.0, true);
    assert_eq!(m.app("app:idle").wakeups_total, 0);

    m.rules.focused.insert("app:idle".into());
    m.tick(0.5, false);
    m.switches(50, 100, 900_030);
    m.tick(0.5, false);
    assert_eq!(m.app("app:idle").wakeups_total, 30);
}

#[test]
fn graphics_found_late_is_spread_over_the_time_it_was_used() {
    let mut m = Machine::new("late-gpu");
    m.process(50, "game", 1.0, 0.0, 2, 2);
    m.tick(2.0, true);
    m.tick(6.0, true); // the second look, 5 s after the first
    // It opens the GPU just after that and uses 5% of it.
    let start = m.now;
    for _ in 0..40 {
        m.gpu(50, 7, 1, (m.now + 2.0 - start) * 0.05);
        m.tick(2.0, true);
    }
    let app = m.app("app:game");
    assert!(app.gpu_peak_pct < 6.0, "peak {}", app.gpu_peak_pct);
    assert!(close(app.gpu_secs, 4.0), "used {}", app.gpu_secs);
    assert!(close(app.gpu_sum_pct_secs, 400.0));
    assert!(m.engine.session.all_spikes().is_empty());

    // A second connection of the same process, found up to 30 s later.
    let start = m.now;
    for _ in 0..20 {
        m.gpu(50, 8, 2, (m.now + 2.0 - start) * 0.10);
        m.tick(2.0, true);
    }
    let app = m.app("app:game");
    assert!(app.gpu_peak_pct < 11.0, "peak {}", app.gpu_peak_pct);
    assert!(close(app.gpu_secs, 8.0), "used {}", app.gpu_secs);
}

#[test]
fn closed_and_handed_over_graphics_connections_are_not_counted_twice() {
    let mut m = Machine::new("gpu-files");
    m.process(50, "viewer", 1.0, 0.0, 2, 2);
    m.gpu(50, 7, 1, 100.0);
    m.gpu(50, 9, 1, 100.0); // the same connection opened twice
    m.tick(2.0, true);
    m.gpu(50, 7, 1, 100.2);
    m.gpu(50, 9, 1, 100.2);
    m.tick(2.0, true);
    assert!(close(m.app("app:viewer").gpu_secs * 10.0, 2.0));
    // Either copy may be the remembered one. The other has to take over without a jump.
    for file in ["fdinfo/7", "fdinfo/9"] {
        fs::remove_file(m.dir.join("proc/50").join(file)).unwrap();
        m.gpu(50, 11, 1, 100.4);
        m.tick(2.0, true);
        assert!(m.app("app:viewer").gpu_secs < 0.5);
    }
    // An old connection received from another process brings its earlier use along.
    m.gpu(50, 12, 3, 5000.0);
    for _ in 0..20 {
        m.tick(2.0, true);
    }
    assert!(m.app("app:viewer").gpu_secs < 0.5);
}

#[test]
fn new_processes_get_their_exact_memory_at_once() {
    let mut m = Machine::new("memory");
    m.process(1, "other", 1.0, 0.0, 2, 2);
    m.tick(2.0, true);
    m.tick(2.0, true);
    for pid in 50..60 {
        m.process(pid, "browser", m.now, 0.0, 400, 40);
    }
    m.tick(2.0, true);
    m.tick(2.0, true);
    let peak = m.app("app:browser").ram_peak_bytes;
    assert_eq!(peak, 400 * MIB);

    // It shares less once it has settled: read again after 5 s, not after a minute.
    for pid in 50..60 {
        m.process(pid, "browser", 1004.0, 0.0, 400, 80);
    }
    m.tick(4.0, true);
    assert_eq!(m.app("app:browser").ram_last_bytes, 800 * MIB);
    // Growth shows between the exact readings too.
    for pid in 50..60 {
        m.process(pid, "browser", 1004.0, 0.0, 800, 160);
    }
    m.tick(2.0, true);
    assert_eq!(m.app("app:browser").ram_last_bytes, 1600 * MIB);
}

#[test]
fn focused_ticks_do_not_use_up_the_slow_readings_of_other_apps() {
    let mut m = Machine::new("timers");
    m.rules.focused.insert("app:foc".into());
    m.process(50, "foc", 1.0, 0.0, 2, 2);
    m.process(60, "other", 1.0, 0.0, 400, 40);
    m.tick(2.0, true);
    m.tick(6.0, true);
    m.process(60, "other", 1.0, 0.0, 400, 80);
    for _ in 0..35 {
        for _ in 0..3 {
            m.tick(0.5, false);
        }
        m.tick(0.5, true);
    }
    assert_eq!(m.app("app:other").ram_last_bytes, 80 * MIB);
}

#[test]
fn new_processes_count_from_zero_also_with_another_app_focused() {
    for focus in [false, true] {
        let mut m = Machine::new(&format!("newborn-{focus}"));
        if focus {
            m.rules.focused.insert("app:foc".into());
        }
        m.process(50, "foc", 1.0, 0.0, 2, 2);
        m.tick(2.0, true);
        for i in 0..20 {
            // Compilers that each start right after a full scan and use a core until the next.
            m.process(100 + i, "rustc", m.now + 0.1, 1.9, 2, 2);
            if focus {
                for _ in 0..3 {
                    m.tick(0.5, false);
                }
                m.tick(0.5, true);
            } else {
                m.tick(2.0, true);
            }
            fs::remove_dir_all(m.dir.join("proc").join((100 + i).to_string())).unwrap();
        }
        let app = m.app("app:rustc");
        assert!(close(app.cpu_secs, 38.0), "focus {focus}: {}", app.cpu_secs);
        assert!(app.cpu_peak_pct < 26.0, "peak {}", app.cpu_peak_pct);
    }
}

#[test]
fn unreadable_disk_counters_are_unknown_not_zero() {
    let mut m = Machine::new("disk");
    let gb = 1_000_000_000u64;
    m.process(50, "db", 1.0, 0.0, 2, 2);
    m.tick(2.0, true);
    m.tick(2.0, true);
    m.write(
        50,
        "io",
        format!("read_bytes: {}\nwrite_bytes: {}\n", 5 * gb, 7 * gb),
    );
    m.tick(2.0, true);
    m.write(
        50,
        "io",
        format!("read_bytes: {}\nwrite_bytes: {}\n", 5 * gb + 10, 7 * gb),
    );
    m.tick(2.0, true);
    let app = m.app("app:db");
    assert_eq!((app.io_read_bytes, app.io_write_bytes), (10, 0));
}

#[test]
fn clearing_spikes_during_one_keeps_later_spikes_apart() {
    let mut m = Machine::new("clear");
    let mut cpu = [0.0, 0.0];
    let mut run = |m: &mut Machine, busy: [bool; 2]| {
        for (i, name) in ["hog", "small"].iter().enumerate() {
            if busy[i] {
                cpu[i] += 4.0; // 2 of 4 cores
            }
            m.process(50 + i as u32, name, 1.0, cpu[i], 2, 2);
        }
        m.tick(2.0, true);
    };
    for _ in 0..4 {
        run(&mut m, [true, false]);
    }
    assert_eq!(m.engine.session.all_spikes().len(), 1);
    m.engine.clear_spikes();
    assert!(m.engine.session.all_spikes().is_empty());
    for _ in 0..3 {
        run(&mut m, [true, true]);
    }
    let mut names: Vec<_> = m
        .engine
        .session
        .all_spikes()
        .into_iter()
        .map(|s| s.app_id)
        .collect();
    names.sort();
    assert_eq!(names, ["app:hog", "app:small"]);
}

#[test]
fn cleared_spikes_come_back_with_undo_also_during_one() {
    let mut m = Machine::new("undo");
    let mut cpu = 0.0;
    let mut hog = |m: &mut Machine, ticks: u32, busy: bool| {
        for _ in 0..ticks {
            cpu += if busy { 4.0 } else { 0.0 };
            m.process(50, "hog", 1.0, cpu, 2, 2);
            m.tick(2.0, true);
        }
    };
    hog(&mut m, 4, true);
    hog(&mut m, 2, false);
    hog(&mut m, 3, true);
    assert_eq!(m.app("app:hog").spike_count, 2);

    m.engine.clear_spikes();
    assert_eq!(m.app("app:hog").spike_count, 0);
    // The possibility to undo is saved with the running session.
    let saved = Session::from_json(&m.engine.session.to_json()).unwrap();
    assert_eq!(
        saved.segments[0].cleared,
        m.engine.session.segments[0].cleared
    );

    hog(&mut m, 2, true);
    m.engine.restore_spikes();
    assert_eq!(m.app("app:hog").spike_count, 3);
    let before = m.engine.session.all_spikes();
    // The spike still going on keeps growing in its own row, not in an older one.
    hog(&mut m, 3, true);
    let after = m.engine.session.all_spikes();
    assert_eq!(after.len(), 3);
    assert_eq!(after[..2], before[..2]);
    assert!(after[2].duration_secs > before[2].duration_secs);

    m.engine.restore_spikes(); // nothing left to undo
    assert_eq!(m.engine.session.all_spikes().len(), 3);
    m.engine.clear_spikes();
    m.engine.session.forget_cleared();
    assert_eq!(m.engine.session.restore_spikes(), 0);
}

#[test]
fn sensitivity_follows_from_the_limits() {
    let mut r = Rules::default();
    assert_eq!(r.sensitivity(), "normal");
    for name in ["low", "high", "normal"] {
        assert!(r.set_sensitivity(name));
        // The limits have to survive being saved and read, which keeps them in range.
        assert_eq!(Rules::from_json(&r.to_json()).sensitivity(), name);
    }
    assert!(!r.set_sensitivity("custom"));
    r.spike_min_secs = 3.0;
    assert_eq!(r.sensitivity(), "custom");
}

#[test]
fn sleep_loss_counts_only_between_parts_with_a_sleep_between_them() {
    let part = |i: usize, reason: &str, from: f64, to: f64| {
        let mut seg = Segment::new(i, 1000, reason);
        seg.battery = BatterySummary {
            present: true,
            start_pct: Some(from),
            end_pct: Some(to),
            active_drain_pct: from - to,
            ..Default::default()
        };
        seg
    };
    let mut s = session();
    s.segments = vec![
        part(0, "start", 90.0, 88.0),
        part(1, "plasma_exit", 87.0, 60.0),
        part(2, "plasma_exit", 60.0, 57.0),
        part(3, "sleep", 50.0, 50.0),
    ];
    let of = |parts: &[usize]| {
        let bat = s.merged_subset(parts).3;
        (bat.drain_pct().unwrap(), bat.sleep_drain_pct)
    };
    assert_eq!(of(&[0, 2]), (5.0, 0.0));
    assert_eq!(of(&[0, 1, 2]), (32.0, 0.0));
    assert_eq!(of(&[2, 3]), (3.0, 7.0));
    assert_eq!(of(&[3]), (0.0, 0.0));
    assert_eq!(of(&[1, 3]), (27.0, 0.0));
}
