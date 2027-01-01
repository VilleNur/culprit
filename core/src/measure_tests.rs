//! Tests of the whole measuring chain: a made-up /proc, the reader and the session engine.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::PathBuf;

use crate::desktop::DesktopCatalog;
use crate::json::parse;
use crate::model::{AppKind, AppMetrics, BatterySummary, Resource, Rules, Segment, Session};
use crate::opendeck::OpenDeckCatalog;
use crate::sensors::{SensorReader, SysRoot};
use crate::session::{SessionEngine, format_report, told_shortages};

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
        imported: false,
        cpu_threads: 0,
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
        reader.page_bytes = 4096;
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
        let pages = rss * 256;
        let stat = format!(
            "{pid} ({name}) S 1 0 0 0 -1 0 0 0 0 0 {ticks} 0 0 0 20 0 1 0 {start} 0 {pages}"
        );
        self.write(pid, "stat", stat);
        self.write(pid, "smaps_rollup", format!("Pss: {} kB\n", pss * 1024));
    }

    fn switches(&self, pid: u32, main: u64, other: u64) {
        let path = self.dir.join(format!("proc/{pid}/stat"));
        let stat = fs::read_to_string(&path).unwrap();
        fs::write(path, stat.replace(" 20 0 1 0 ", " 20 0 2 0 ")).unwrap();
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

    /// The last look when a recording ends.
    fn finish(&mut self) {
        self.reader.read_all_next = true;
        let snap = self.reader.snapshot(&HashSet::new(), false, false);
        self.engine.add_late_counts(&snap);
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
    m.process(60, "other", 1.0, 0.0, 420, 80); // a changed size is measured within a minute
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
    m.tick(6.0, true);
    m.write(
        50,
        "io",
        format!("read_bytes: {}\nwrite_bytes: {}\n", 5 * gb + 10, 7 * gb),
    );
    m.tick(2.0, true);
    m.finish();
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

/// A process with a second thread that uses `share` of one core.
fn with_thread(m: &Machine, pid: u32, name: &str, cpu: f64) {
    m.process(pid, name, 1.0, cpu, 2, 2);
    for (tid, n) in [(pid, 0.0), (pid + 1, cpu)] {
        let ticks = (n * 100.0) as u64;
        m.write(
            pid,
            &format!("task/{tid}/stat"),
            format!("{tid} ({name}) S 1 0 0 0 -1 0 0 0 0 0 {ticks} 0 0 0 20 0 1 0 100 0"),
        );
    }
}

#[test]
fn a_thread_that_fills_one_core_is_noticed_also_with_another_app_focused() {
    for focus in [false, true] {
        let mut m = Machine::new(&format!("core-{focus}"));
        if focus {
            m.rules.focused.insert("app:foc".into());
            m.process(90, "foc", 1.0, 0.0, 2, 2);
        }
        let mut cpu = 0.0;
        // Steady from the start, so it never is a sudden jump.
        let mut run = |m: &mut Machine, share: f64, ticks: u32| {
            for _ in 0..ticks {
                cpu += 2.0 * share;
                with_thread(m, 50, "stuck", cpu);
                if focus {
                    for _ in 0..3 {
                        m.tick(0.5, false);
                    }
                    m.tick(0.5, true);
                } else {
                    m.tick(2.0, true);
                }
            }
        };
        run(&mut m, 0.7, 20);
        assert_eq!(m.app("app:stuck").core_full_secs, 0.0);
        run(&mut m, 0.98, 4);
        assert_eq!(m.app("app:stuck").cores_full(), 0, "too short to tell");
        run(&mut m, 0.98, 6);
        let app = m.app("app:stuck");
        assert_eq!(app.cores_full(), 1, "focus {focus}");
        // The first reading of the threads is only a starting point.
        assert!(close(app.core_full_secs, 18.0), "{}", app.core_full_secs);
        run(&mut m, 0.1, 3);
        run(&mut m, 0.98, 4);
        let app = m.app("app:stuck");
        assert!(close(app.core_full_longest_secs, 18.0));
        assert!(close(app.core_full_secs, 24.0));
    }
}

#[test]
fn many_processes_that_share_the_work_do_not_look_like_a_full_core() {
    let mut m = Machine::new("shared");
    for i in 1..=30 {
        for pid in 50..54 {
            m.process(pid, "worker", 1.0, f64::from(i), 2, 2); // half a core each
        }
        m.tick(2.0, true);
    }
    assert_eq!(m.app("app:worker").core_full_secs, 0.0);
}

#[test]
fn wake_ups_of_all_threads_are_counted_without_focus() {
    let mut m = Machine::new("wakeups");
    for i in 0..40u64 {
        m.process(50, "deck", 1.0, 0.0, 2, 2);
        m.switches(50, i * 2, i * 600); // 1 + 300 a second, nearly no processor time
        m.process(60, "quiet", 1.0, 0.0, 2, 2);
        // One thread: known without the files of its threads.
        m.write(
            60,
            "status",
            format!(
                "voluntary_ctxt_switches: {i}\nnonvoluntary_ctxt_switches: 0\nlater_lines: 5\n"
            ),
        );
        m.tick(2.0, true);
    }
    let deck = m.app("app:deck");
    let rate = deck.wakeups_per_sec();
    assert!((270.0..=301.0).contains(&rate), "{rate}");
    assert!(deck.always_active());
    m.finish();
    let quiet = m.app("app:quiet");
    assert_eq!(quiet.wakeups_total, 39);
    assert!(!quiet.always_active());
}

#[test]
fn always_active_means_that_an_app_hardly_ever_rests() {
    let mut m = Machine::new("steady");
    let (mut steady, mut bursts) = (0.0, 0.0);
    for i in 0..60 {
        steady += 0.04; // 2% of a core all the time
        if i % 4 == 0 {
            bursts += 1.0; // much more, but it rests in between
        }
        m.process(50, "steady", 1.0, steady, 2, 2);
        m.process(60, "bursts", 1.0, bursts, 2, 2);
        m.tick(2.0, true);
        if i == 20 {
            assert!(!m.app("app:steady").always_active(), "too early to tell");
        }
    }
    assert!(m.app("app:steady").always_active());
    assert!(!m.app("app:bursts").always_active());
}

#[test]
fn quiet_moments_of_kernel_threads_count_too() {
    let mut m = Machine::new("kernel");
    for i in 0..50 {
        // No memory of its own, and a little work every 20 seconds.
        m.process(50, "kswapd0", 1.0, f64::from(i / 10) * 0.1, 0, 0);
        m.tick(2.0, true);
    }
    let app = m.engine.session.segments[0].apps.values().next().unwrap();
    assert!(app.present_secs > 60.0, "{}", app.present_secs);
    assert!(!app.always_active());
}

#[test]
fn only_memory_that_keeps_growing_is_marked() {
    let mut m = Machine::new("growth");
    let run = |m: &mut Machine, minutes: u64, leaking: bool| {
        for _ in 0..minutes * 6 {
            let t = (m.now - 1000.0) as u64;
            // Up and down all the time, but the lowest point rises 30 MB a minute.
            let wave = if (t / 10).is_multiple_of(2) { 80 } else { 0 };
            let leak = if leaking { t / 2 } else { 400 };
            m.process(50, "leaky", 1.0, 0.0, 500 + leak + wave, 500 + leak + wave);
            m.process(60, "wavy", 1.0, 0.0, 500 + 5 * wave, 500 + 5 * wave);
            let opened = if t > 300 { 900 } else { 300 };
            m.process(70, "opened", 1.0, 0.0, opened, opened);
            m.tick(10.0, true);
        }
    };
    run(&mut m, 8, true);
    assert_eq!(m.app("app:leaky").ram_growth_bytes, 0, "too early to tell");
    run(&mut m, 12, true);
    let app = m.app("app:leaky");
    let per_minute = app.ram_growth_bytes as f64 / MIB as f64 / (app.ram_growth_secs / 60.0);
    assert!((27.0..33.0).contains(&per_minute), "{per_minute}");
    assert_eq!(m.app("app:wavy").ram_growth_bytes, 0);
    assert_eq!(m.app("app:opened").ram_growth_bytes, 0);
    run(&mut m, 6, false);
    assert_eq!(m.app("app:leaky").ram_growth_bytes, 0, "it stopped");
}

#[test]
fn shortages_name_the_app_that_uses_the_most() {
    let mut m = Machine::new("short");
    let gb = 1_000_000_000u64;
    let mut waited = 0.0;
    let mut run = |m: &mut Machine, ticks: u64, available: u64, wait: f64, vram: u64| {
        let device = m.dir.join("sys/class/drm/card1/device");
        fs::create_dir_all(&device).unwrap();
        fs::create_dir_all(m.dir.join("sys/class/drm/card1-DP-1")).unwrap();
        fs::write(device.join("mem_info_vram_total"), format!("{}\n", 16 * gb)).unwrap();
        fs::write(
            device.join("mem_info_vram_used"),
            format!("{}\n", vram * gb),
        )
        .unwrap();
        fs::create_dir_all(m.dir.join("proc/pressure")).unwrap();
        for _ in 0..ticks {
            waited += 2e6 * wait;
            let mem = format!("MemTotal: 32000000 kB\nMemAvailable: {available} kB\n");
            fs::write(m.dir.join("proc/meminfo"), mem).unwrap();
            let text = format!(
                "some avg10=0.00 avg60=0.00 avg300=0.00 total={waited}\nfull avg10=0 total=9\n"
            );
            fs::write(m.dir.join("proc/pressure/io"), text).unwrap();
            m.process(50, "large", 1.0, 0.0, 900, 900);
            m.process(60, "copier", 1.0, 0.0, 20, 20);
            let done = m.now as u64 * 5_000_000;
            m.write(60, "io", format!("read_bytes: {done}\nwrite_bytes: 0\n"));
            m.tick(2.0, true);
        }
    };
    let told = |m: &Machine| {
        let s = &m.engine.session;
        let list = told_shortages(s, &[], &s.merged_apps(), &m.rules);
        list.into_iter()
            .map(|(r, secs, who)| (r, secs, who.unwrap_or_default().to_lowercase()))
            .collect::<Vec<_>>()
    };
    run(&mut m, 20, 16_000_000, 0.05, 8);
    assert!(told(&m).is_empty());
    run(&mut m, 4, 1_000_000, 0.05, 8);
    assert_eq!(told(&m), [(Resource::Memory, 8.0, "large".into())]);
    // A short one that is over isn't worth telling.
    run(&mut m, 2, 16_000_000, 0.05, 8);
    assert!(told(&m).is_empty());
    run(&mut m, 20, 16_000_000, 0.6, 8);
    run(&mut m, 2, 16_000_000, 0.0, 8);
    assert_eq!(told(&m), [(Resource::Disk, 40.0, "copier".into())]);
    run(&mut m, 4, 16_000_000, 0.0, 16);
    assert_eq!(told(&m)[1].0, Resource::GraphicsMemory);

    // Ignored apps aren't named, and everything survives being saved.
    m.rules.ignored.insert("app:copier".into());
    assert_eq!(told(&m)[0].2, "");
    let saved = Session::from_json(&m.engine.session.to_json()).unwrap();
    let (a, b) = (
        saved.merged_shortages(&[]),
        m.engine.session.merged_shortages(&[]),
    );
    assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>());
    assert_eq!(a[&Resource::Disk].secs, b[&Resource::Disk].secs);
}

#[test]
fn wake_ups_of_the_main_thread_only_are_not_compared_with_all_threads() {
    let mut app = AppMetrics::new("app:x".into(), "X".into(), String::new(), AppKind::App);
    app.wakeups_total = 500;
    let new = app.to_json(10.0, None);
    assert_eq!(AppMetrics::from_json(&new).unwrap().wakeups_total, 500);
    // Saved by an early version.
    let old = parse(r#"{"id": "app:x", "wakeups_total": 500, "cpu_secs": 3}"#).unwrap();
    let old = AppMetrics::from_json(&old).unwrap();
    assert_eq!((old.wakeups_total, old.cpu_secs), (0, 3.0));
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

#[test]
fn a_process_that_has_not_run_is_asked_seldom_but_nothing_is_lost() {
    let mut m = Machine::new("idle");
    let io = |n: u64| format!("read_bytes: {n}\nwrite_bytes: {}\n", n * 2);
    let mut steps = Vec::new();
    for i in 0..13u64 {
        // The counters grow although hardly any processor time is used.
        m.process(50, "idle", 1.0, 1.0, 2, 2);
        m.write(
            50,
            "status",
            format!("voluntary_ctxt_switches: {}\n", i * 10),
        );
        m.write(50, "io", io(i * 100));
        m.process(60, "runs", 1.0, i as f64 * 0.1, 2, 2);
        m.write(60, "io", io(i * 100));
        m.tick(2.0, true);
        if i == 0 {
            continue; // the first reading is only the starting point
        }
        assert_eq!(m.app("app:runs").io_read_bytes, i * 100, "read every time");
        steps.push(m.app("app:idle").io_read_bytes);
    }
    steps.dedup();
    assert!(steps.len() < 5, "asked too often: {steps:?}");
    assert!(*steps.last().unwrap() < 1200);

    let before = m.app("app:idle").clone();
    m.finish();
    m.finish(); // counted once
    let after = m.app("app:idle");
    assert_eq!(after.io_read_bytes, 1200);
    assert_eq!(after.io_write_bytes, 2400);
    assert_eq!(after.wakeups_total, 120);
    assert_eq!(after.present_secs, before.present_secs);
    assert_eq!(after.samples, before.samples);
    assert_eq!(after.cpu_secs, before.cpu_secs);
}

#[test]
fn kernel_threads_are_only_asked_for_time_and_wake_ups() {
    let mut m = Machine::new("kernel-files");
    for i in 0..8u64 {
        let ticks = i * 10;
        m.write(
            50,
            "stat",
            format!(
                "50 (kworker/0:1) I 2 0 0 0 -1 {} 0 0 0 0 0 {ticks} 0 0 20 0 1 0 100 0 0",
                0x20_8040
            ),
        );
        m.write(
            50,
            "status",
            format!("voluntary_ctxt_switches: {}\n", i * 50),
        );
        // Files that a kernel thread doesn't fill. Reading them would show up here.
        m.write(
            50,
            "io",
            format!("read_bytes: {}\nwrite_bytes: 0\n", i * 100),
        );
        m.gpu(50, 3, 7, i as f64);
        m.tick(2.0, true);
    }
    let app = m.engine.session.segments[0].apps.values().next().unwrap();
    assert!(close(app.cpu_secs, 0.7), "{}", app.cpu_secs);
    assert_eq!(app.wakeups_total, 350);
    assert_eq!((app.io_read_bytes, app.gpu_secs), (0, 0.0));
}

#[test]
fn exact_memory_is_measured_again_when_the_plain_memory_changes() {
    let mut m = Machine::new("steady-memory");
    let shown = |m: &Machine, id: &str| m.app(id).ram_last_bytes / MIB;
    for i in 0..60 {
        // After a minute half of both is shared, but only one of them has grown.
        let late = i >= 10;
        m.process(50, "same", 1.0, 0.0, 200, if late { 100 } else { 200 });
        let grown = if late { 220 } else { 200 };
        m.process(60, "grown", 1.0, 0.0, grown, if late { 110 } else { 200 });
        m.tick(2.0, true);
    }
    assert_eq!(shown(&m, "app:grown"), 110);
    assert_eq!(shown(&m, "app:same"), 200, "not yet");
    for _ in 0..110 {
        m.tick(2.0, true);
    }
    assert_eq!(shown(&m, "app:same"), 100, "after 5 minutes at the latest");
}

/// `rate` wake-ups a second for `ticks` checks. `total` goes on from the earlier ones.
fn wake(m: &mut Machine, total: &mut u64, rate: u64, ticks: usize) {
    for _ in 0..ticks {
        m.process(50, "waker", 1.0, 0.0, 2, 2);
        m.process(60, "calm", 1.0, 0.0, 2, 2);
        *total += rate * 2;
        m.switches(50, 0, *total);
        m.tick(2.0, true);
    }
}

#[test]
fn the_always_active_mark_does_not_flicker_near_its_limit() {
    let mut m = Machine::new("flicker");
    let mut total = 0;
    let active = |m: &Machine| m.app("app:waker").always_active();
    wake(&mut m, &mut total, 230, 60);
    assert!(!active(&m), "230 a second isn't enough to get the mark");
    wake(&mut m, &mut total, 330, 60);
    assert!(active(&m), "{}", m.app("app:waker").wakeups_per_sec());
    wake(&mut m, &mut total, 150, 60);
    let rate = m.app("app:waker").wakeups_per_sec();
    assert!((210.0..245.0).contains(&rate), "{rate}");
    assert!(active(&m), "but it is enough to keep it");

    // Saved and read again, and as one of several parts.
    let s = Session::from_json(&parse(&m.engine.session.to_json().to_json_string()).unwrap());
    let apps = s.unwrap().merged_apps();
    assert!(apps["app:waker"].always_active());
    assert!(!apps["app:calm"].always_active());

    wake(&mut m, &mut total, 0, 60);
    assert!(!active(&m), "{}", m.app("app:waker").wakeups_per_sec());
}

#[test]
fn the_same_behaviour_gets_the_same_mark_in_every_part() {
    // (name, rate in the first part, rate at the start and the rest of the second, marks)
    for (name, first, peak, rest, marks) in [
        ("near", 244, 262, 244, [false, false]), // as measured on a laptop
        ("kept", 260, 230, 230, [true, true]),
        ("risen", 20, 400, 400, [false, true]),
        ("ended", 400, 20, 20, [true, false]),
    ] {
        let mut m = Machine::new(&format!("parts-{name}"));
        let mut total = 0;
        wake(&mut m, &mut total, first, 60);
        // A part too short to judge in between changes nothing.
        for (rate, ticks) in [(rest, 10), (peak, 40)] {
            m.engine.cut_segment(m.now as u64, "manual", 1.0);
            m.reader.read_all_next = true;
            wake(&mut m, &mut total, rate, ticks);
        }
        wake(&mut m, &mut total, rest, 80);
        let saved = parse(&m.engine.session.to_json().to_json_string()).unwrap();
        for s in [&m.engine.session, &Session::from_json(&saved).unwrap()] {
            let got = [0, 2].map(|i: usize| s.segments[i].apps["app:waker"].always_active());
            assert_eq!(got, marks, "{name}");
        }
    }
}

#[test]
fn hidden_graphics_use_is_unknown_and_not_zero() {
    use std::os::unix::fs::PermissionsExt;
    let mut m = Machine::new("hidden-gpu");
    for (pid, name) in [(50, "hidden"), (60, "open")] {
        m.process(pid, name, 1.0, 0.0, 2, 2);
        m.gpu(pid, 5, pid, 1.0);
    }
    let fdinfo = m.dir.join("proc/50/fdinfo");
    fs::set_permissions(&fdinfo, fs::Permissions::from_mode(0o000)).unwrap();
    let hidden = fs::read_dir(&fdinfo).is_err(); // root may read it all the same
    m.tick(2.0, true);
    // Also between the full looks.
    for _ in 0..5 {
        m.tick(2.0, true);
        assert_eq!(m.app("app:hidden").gpu_unreadable, hidden);
        assert!(!m.app("app:open").gpu_unreadable);
    }
    fs::set_permissions(&fdinfo, fs::Permissions::from_mode(0o755)).unwrap();
    let saved = parse(&m.engine.session.to_json().to_json_string()).unwrap();
    let s = Session::from_json(&saved).unwrap();
    assert_eq!(s.merged_apps()["app:hidden"].gpu_unreadable, hidden);
    let report = format_report(&s, &Rules::default(), None);
    let line = |name: &str| report.lines().find(|l| l.starts_with(name)).unwrap();
    assert_eq!(line("- Hidden").contains("GPU not available"), hidden);
    assert!(line("- Open").contains("GPU avg "), "{report}");
}

#[test]
fn an_app_that_starts_to_be_always_active_is_marked_new() {
    let mut seen = BTreeMap::new();
    // Sessions 1-3: calm. Session 4: always active for the first time. Session 5: known.
    for (i, (rate, is_new)) in [
        (5, false),
        (5, false),
        (5, false),
        (400, true),
        (400, false),
    ]
    .into_iter()
    .enumerate()
    {
        let mut m = Machine::new(&format!("new-{i}"));
        m.engine = SessionEngine::new(session(), 100.0, seen);
        wake(&mut m, &mut 0, rate, 50);
        m.engine.count_always_active();
        let app = m.app("app:waker");
        assert_eq!(app.always_active(), rate > 250, "session {i}");
        assert_eq!(app.active_is_new, is_new, "session {i}");
        seen = m.engine.seen_apps.clone();
    }
    let count = |id: &str| (seen[id].active_sessions, seen[id].calm_sessions);
    assert_eq!(count("app:waker"), (2, 3));
    assert_eq!(count("app:calm"), (0, 5));

    // With too few sessions to know what is normal, nothing is called new.
    let mut m = Machine::new("new-first");
    wake(&mut m, &mut 0, 400, 50);
    assert!(m.app("app:waker").always_active());
    assert!(!m.app("app:waker").active_is_new);

    // Too short to tell: not counted.
    let mut m = Machine::new("new-short");
    wake(&mut m, &mut 0, 400, 10);
    m.engine.count_always_active();
    assert_eq!(m.engine.seen_apps["app:waker"].active_sessions, 0);
}
