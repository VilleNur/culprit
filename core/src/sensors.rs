//! Reads /proc and /sys telemetry with zero external dependencies and injectable SysRoot for tests.
//!
//! Keeping the cost low:
//! - `/proc/<pid>/stat` is the only file read for every process on every tick. It has the processor
//!   time, the plain memory (RSS) and the number of threads. Threads of the kernel need little else.
//! - Wake-ups and disk use are totals, so a process that hasn't run is asked every 10 s, and once
//!   more when a part begins and when the recording ends (`read_all_next`).
//! - The exact share of memory (PSS, `smaps_rollup`) is slow, so each process gets it on first sight,
//!   5 s later and then every 60 s (5 s with Focus, 5 min while its RSS stays within 1%). In between
//!   it is scaled with RSS.
//! - Remembers which open files of a process are graphics clients and reads only those. All open
//!   files are checked on first sight, 5 s later and then every 30 s.
//! - The timers are kept per process, so a tick that skips a process never uses up its turn.
//! - Supports AMD (`amdgpu`), Intel `i915` (`drm-engine-*`), and Intel `xe` (`drm-cycles-*` /
//!   `drm-total-cycles-*` + `drm-engine-capacity-*`), plus shared graphics memory (`drm-resident-gtt`)
//!   for integrated GPUs.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::desktop::{
    DesktopCatalog, ResolvedApp, extract_wine_exe, is_generic_interpreter, is_helper_comm,
    resolve_app,
};
use crate::model::AppKind;
use crate::opendeck::OpenDeckCatalog;

/// Unique process key (PIDs get reused, start_time makes it unique).
pub type ProcKey = (u32, u64);

#[derive(Clone, Debug)]
pub struct SysRoot {
    pub proc: PathBuf,
    pub sys: PathBuf,
}

impl Default for SysRoot {
    fn default() -> Self {
        Self {
            proc: PathBuf::from("/proc"),
            sys: PathBuf::from("/sys"),
        }
    }
}

/// One Intel `xe` engine counter pair (`drm-cycles-<name>` and `drm-total-cycles-<name>`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct XeEngineCounter {
    pub cycles: u64,
    pub total_cycles: u64,
    pub capacity: u32,
}

/// Counters of one graphics client (one opened GPU connection of a process).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DrmClient {
    /// AMD `amdgpu` and Intel `i915` nanosecond counters.
    pub gfx_ns: u64,
    /// Combined video decode + encode nanoseconds (RX 7000 reports decode under enc/unified).
    pub video_ns: u64,
    /// Intel `xe` cycle counters keyed by engine name (`rcs`, `ccs`, `vcs`, `vecs`, `bcs`).
    pub xe_engines: BTreeMap<String, XeEngineCounter>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DrmUsage {
    /// True when all open files were checked now, false when only the known clients were read.
    pub full_look: bool,
    /// The system doesn't let us read this process, so the numbers below are unknown, not 0.
    pub unreadable: bool,
    /// Graphics clients by `<device>/<client id>`.
    pub clients: BTreeMap<String, DrmClient>,
    /// Dedicated VRAM (0 on integrated GPUs).
    pub vram_bytes: u64,
    /// Shared graphics memory (GTT / system-backed DRM memory on iGPUs).
    pub gtt_bytes: u64,
}

#[derive(Clone, Debug)]
pub struct ProcSample {
    pub comm: String,
    pub starttime: u64,
    pub app: ResolvedApp,
    pub cpu_ticks: u64,
    pub rss_bytes: u64,
    /// Context switches of all threads together, or None when they weren't read on this tick.
    pub wakeups: Option<u64>,
    /// Bytes (read, written), or None when they couldn't be read.
    pub io: Option<(u64, u64)>,
    /// None when DRM was not probed on this tick (prevents false zeroing / spikes).
    pub drm: Option<DrmUsage>,
    pub fd_count: Option<u32>,
    /// Processor time by thread. Read with Focus, and when the process may be filling a core.
    pub threads: Vec<(u32, String, u64)>,
}

/// Counters that tell whether the whole computer is short of something.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Strain {
    pub mem_total: u64,
    pub mem_available: u64,
    /// Microseconds since boot in which some program waited for memory or for the disk.
    pub mem_wait_us: Option<u64>,
    pub io_wait_us: Option<u64>,
    /// Fullest graphics card with its own memory: (used, total).
    pub vram: Option<(u64, u64)>,
}

#[derive(Clone, Debug, Default)]
pub struct BatteryReading {
    pub present: bool,
    pub capacity_pct: Option<f64>,
    pub watts: Option<f64>,
    pub discharging: bool,
}

#[derive(Clone, Debug)]
pub struct SystemSnapshot {
    pub boottime_secs: f64,
    pub cpu_total_ticks: u64,
    pub cpu_cores: u32,
    /// None on ticks that read only the focused apps.
    pub strain: Option<Strain>,
    pub plasma_pid: Option<u32>,
    pub battery: BatteryReading,
    /// All live process keys observed in /proc during this tick (used to prune exited processes also between full scans).
    pub live_keys: HashSet<ProcKey>,
    pub procs: HashMap<ProcKey, ProcSample>,
}

#[derive(Clone, Debug)]
struct CachedProcIdentity {
    app: ResolvedApp,
    comm: String,
}

/// What `stat` says about a process.
struct ProcStat {
    comm: String,
    ppid: u32,
    ticks: u64,
    starttime: u64,
    threads: u64,
    rss_pages: u64,
    /// A thread of the kernel: no memory, files or graphics of its own.
    kernel: bool,
}

/// Seconds between slow readings of one process.
const SETTLE_SECS: f64 = 5.0;
const PSS_SECS: f64 = 60.0;
const PSS_FOCUS_SECS: f64 = 5.0;
const DRM_LOOK_SECS: f64 = 30.0;
pub const WAKEUPS_SECS: f64 = 10.0;
/// A process keeps its group, except right after its start.
const CGROUP_SECS: f64 = 30.0;
/// The exact memory is measured again this seldom while the plain reading stays within 1%.
const PSS_STEADY_SECS: f64 = 300.0;
/// A process that used this much of one core may have a thread that fills it.
const BUSY_CORE_SHARE: f64 = 0.85;
/// Smaller amounts are set aside for integrated graphics, and always nearly full.
const MIN_VRAM_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// When a slow reading was last done for a process: on first sight, once more when the
/// process has settled, then at a fixed interval.
#[derive(Clone, Copy, Debug)]
struct SlowTimer {
    last: f64,
    settled: bool,
}

impl SlowTimer {
    fn is_due(timer: Option<&Self>, now: f64, every: f64) -> bool {
        timer.is_none_or(|t| {
            let wait = if t.settled {
                every
            } else {
                every.min(SETTLE_SECS)
            };
            now - t.last >= wait
        })
    }

    fn next(timer: Option<&Self>, now: f64) -> Self {
        Self {
            last: now,
            settled: timer.is_some(),
        }
    }
}

#[derive(Clone, Debug)]
struct PssState {
    timer: SlowTimer,
    /// (PSS, RSS) measured together, or None when the process doesn't allow reading it.
    reading: Option<(u64, u64)>,
}

#[derive(Clone, Debug)]
struct DrmState {
    timer: SlowTimer,
    /// One open file (its number) per graphics client: (file, client key).
    files: Vec<(String, String)>,
    unreadable: bool,
}

pub struct SensorReader {
    root: SysRoot,
    opendeck: OpenDeckCatalog,
    desktop: DesktopCatalog,
    id_cache: HashMap<ProcKey, CachedProcIdentity>,
    pss: HashMap<ProcKey, PssState>,
    drm: HashMap<ProcKey, DrmState>,
    wakeups: HashMap<ProcKey, SlowTimer>,
    cgroups: HashMap<ProcKey, (SlowTimer, Option<String>)>,
    /// Processor time of each process at its previous reading: (ticks, seconds since boot).
    cpu: HashMap<ProcKey, (u64, f64)>,
    pub clock_ticks_per_sec: f64,
    pub page_bytes: u64,
    /// The next reading gets the wake-ups and disk use of every process.
    pub read_all_next: bool,
}

impl SensorReader {
    pub fn new(root: SysRoot, opendeck: OpenDeckCatalog, desktop: DesktopCatalog) -> Self {
        Self {
            root,
            opendeck,
            desktop,
            id_cache: HashMap::new(),
            pss: HashMap::new(),
            drm: HashMap::new(),
            wakeups: HashMap::new(),
            cgroups: HashMap::new(),
            cpu: HashMap::new(),
            clock_ticks_per_sec: clk_tck(),
            page_bytes: sysconf_or(30, 4096), // _SC_PAGESIZE
            read_all_next: false,
        }
    }

    /// Memory of a process: its exact share when known, otherwise its plain memory.
    fn memory_bytes(
        &mut self,
        key: ProcKey,
        pdir: &Path,
        rss: u64,
        now: f64,
        focused: bool,
    ) -> u64 {
        // Kernel threads and tiny helpers aren't worth the slow reading.
        if rss < 1024 * 1024 {
            return rss;
        }
        let old = self.pss.get(&key);
        let steady =
            old.is_some_and(|p| p.reading.is_none_or(|(_, at)| rss.abs_diff(at) * 100 <= at));
        let every = match (focused, steady) {
            (true, _) => PSS_FOCUS_SECS,
            (_, true) => PSS_STEADY_SECS,
            _ => PSS_SECS,
        };
        if SlowTimer::is_due(old.map(|p| &p.timer), now, every) {
            let timer = SlowTimer::next(old.map(|p| &p.timer), now);
            let reading = read_proc_pss(&pdir.join("smaps_rollup")).map(|pss| (pss, rss));
            self.pss.insert(key, PssState { timer, reading });
        }
        match self.pss.get(&key).and_then(|p| p.reading) {
            Some((pss, at_rss)) => (pss as f64 * rss as f64 / at_rss.max(1) as f64) as u64,
            None => rss,
        }
    }

    /// Graphics counters of a process. Reads only its known clients between full looks.
    fn drm_usage(&mut self, key: ProcKey, fdinfo: &Path, now: f64) -> DrmUsage {
        let old = self.drm.get(&key);
        if let Some(st) = old
            && !SlowTimer::is_due(Some(&st.timer), now, DRM_LOOK_SECS)
            && let Some(usage) = read_known_drm(fdinfo, &st.files)
        {
            return DrmUsage {
                unreadable: st.unreadable,
                ..usage
            };
        }
        let timer = SlowTimer::next(old.map(|d| &d.timer), now);
        let (usage, files) = read_proc_drm(fdinfo);
        let unreadable = usage.unreadable;
        self.drm.insert(
            key,
            DrmState {
                timer,
                files,
                unreadable,
            },
        );
        usage
    }

    /// Wake-ups of all threads, and disk use. Read when one thread has run, otherwise now and then.
    fn wakeups_and_io(
        &mut self,
        key: ProcKey,
        st: &ProcStat,
        pdir: &Path,
        ran: bool,
        now: f64,
        focused: bool,
    ) -> (Option<u64>, Option<(u64, u64)>) {
        let old = self.wakeups.get(&key);
        let due = focused || self.read_all_next || SlowTimer::is_due(old, now, WAKEUPS_SECS);
        if due {
            let timer = SlowTimer::next(old, now);
            self.wakeups.insert(key, timer);
        }
        let wakeups = if st.threads > 1 {
            due.then(|| read_all_thread_switches(&pdir.join("task")))
                .flatten()
        } else {
            (due || ran).then(|| read_proc_switches(&pdir.join("status")))
        };
        let io = (!st.kernel && (due || ran))
            .then(|| read_proc_io(&pdir.join("io")))
            .flatten();
        (wakeups, io)
    }

    /// True when the process used nearly a whole core or more since its previous reading.
    fn may_fill_a_core(&mut self, key: ProcKey, ticks: u64, now: f64) -> bool {
        let Some((before, at)) = self.cpu.insert(key, (ticks, now)) else {
            return false;
        };
        let secs = ticks.saturating_sub(before) as f64 / self.clock_ticks_per_sec;
        now > at && secs >= (now - at) * BUSY_CORE_SHARE
    }

    fn read_strain(&self) -> Strain {
        let mem = read_to_string(self.root.proc.join("meminfo")).unwrap_or_default();
        let kb = |name: &str| {
            mem.lines()
                .find_map(|l| l.strip_prefix(name))
                .and_then(|r| r.split_whitespace().next()?.parse::<u64>().ok())
                .unwrap_or(0)
        };
        let waited = |name: &str| {
            let text = read_to_string(self.root.proc.join("pressure").join(name))?;
            let some = text.lines().find(|l| l.starts_with("some "))?;
            some.rsplit_once("total=")?.1.trim().parse().ok()
        };
        let mut vram: Option<(u64, u64)> = None;
        for card in fs::read_dir(self.root.sys.join("class/drm"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = card.file_name();
            // card1, but not its connectors such as card1-DP-1.
            if !name
                .to_str()
                .and_then(|n| n.strip_prefix("card"))
                .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
            {
                continue;
            }
            let bytes = |f: &str| read_f64(card.path().join("device").join(f)).map(|v| v as u64);
            if let (Some(used), Some(total)) =
                (bytes("mem_info_vram_used"), bytes("mem_info_vram_total"))
                && total >= MIN_VRAM_BYTES
                && vram.is_none_or(|(u, t)| used as f64 / total as f64 > u as f64 / t as f64)
            {
                vram = Some((used, total));
            }
        }
        Strain {
            mem_total: kb("MemTotal:") * 1024,
            mem_available: kb("MemAvailable:") * 1024,
            mem_wait_us: waited("memory"),
            io_wait_us: waited("io"),
            vram,
        }
    }

    pub fn reload_opendeck(&mut self) {
        self.opendeck = OpenDeckCatalog::discover_default();
        self.id_cache.clear();
    }

    pub fn has_battery(&self) -> bool {
        self.read_battery().present
    }

    pub fn read_boottime(&self) -> f64 {
        read_to_string(self.root.proc.join("uptime"))
            .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
            .unwrap_or(0.0)
    }

    pub fn read_battery(&self) -> BatteryReading {
        let ps = self.root.sys.join("class/power_supply");
        let Ok(rd) = fs::read_dir(&ps) else {
            return BatteryReading::default();
        };
        let mut caps = Vec::new();
        let mut total_watts = 0.0;
        let mut has_watts = false;
        let mut discharging = false;
        let mut present = false;

        for entry in rd.flatten() {
            let p = entry.path();
            if read_trimmed(p.join("type")).as_deref() != Some("Battery") {
                continue;
            }
            if read_trimmed(p.join("scope")).as_deref() == Some("Device") {
                continue;
            }
            present = true;
            if let Some(c) = read_f64(p.join("capacity")) {
                caps.push(c);
            }
            let status = read_trimmed(p.join("status")).unwrap_or_default();
            if status.eq_ignore_ascii_case("Discharging") {
                discharging = true;
            }
            let watts = read_f64(p.join("power_now"))
                .map(|uw| uw / 1_000_000.0)
                .or_else(|| {
                    let ua = read_f64(p.join("current_now"))?;
                    let uv = read_f64(p.join("voltage_now"))?;
                    Some((ua * uv) / 1e12)
                });
            if let Some(w) = watts
                && (0.0..500.0).contains(&w)
            {
                total_watts += w;
                has_watts = true;
            }
        }

        let capacity_pct = if caps.is_empty() {
            None
        } else {
            Some(caps.iter().sum::<f64>() / caps.len() as f64)
        };
        BatteryReading {
            present,
            capacity_pct,
            watts: has_watts.then_some(total_watts),
            discharging,
        }
    }

    /// Capture a system snapshot.
    /// - `focused_ids`: app IDs receiving faster & deeper reads (wake-ups and threads on every tick, FD counts, PSS).
    /// - `only_focused`: when true AND `focused_ids` is non-empty, skips reading metrics for non-focused apps.
    /// - `read_drm`: whether to read graphics use on this tick (always read for focused apps).
    pub fn snapshot(
        &mut self,
        focused_ids: &HashSet<String>,
        only_focused: bool,
        read_drm: bool,
    ) -> SystemSnapshot {
        let boottime_secs = self.read_boottime();
        let (cpu_total_ticks, cpu_cores) = read_cpu_stat(&self.root.proc.join("stat"));
        let battery = self.read_battery();
        let strain = (!only_focused).then(|| self.read_strain());

        let mut procs = HashMap::new();
        let mut live_keys = HashSet::new();
        let mut plasma_pid = None;

        let Ok(rd) = fs::read_dir(&self.root.proc) else {
            return SystemSnapshot {
                boottime_secs,
                cpu_total_ticks,
                cpu_cores,
                strain,
                plasma_pid,
                battery,
                live_keys,
                procs,
            };
        };

        struct RawProc {
            pid: u32,
            ppid: u32,
            starttime: u64,
            key: ProcKey,
            pdir: PathBuf,
            comm: String,
            stat: ProcStat,
            cgroup: Option<String>,
        }

        let mut raw_procs: Vec<RawProc> = Vec::new();
        let mut pid_to_ppid: HashMap<u32, u32> = HashMap::new();
        let mut pid_to_comm: HashMap<u32, String> = HashMap::new();
        // Generic scope -> (priority, name): priority 2 = real Windows .exe, priority 1 = non-helper native binary.
        let mut generic_scope_primary: HashMap<String, (u8, String)> = HashMap::new();

        // Pass 1: fast stat + cgroup scan to build parent links & Steam/Proton scope primaries.
        for entry in rd.flatten() {
            let fname = entry.file_name();
            let Some(pid) = fname.to_str().and_then(|s| s.parse::<u32>().ok()) else {
                continue;
            };
            let pdir = entry.path();
            let Some(stat) = read_proc_stat(&pdir.join("stat")) else {
                continue;
            };
            let (comm, ppid, starttime) = (stat.comm.clone(), stat.ppid, stat.starttime);
            if comm == "plasmashell" {
                plasma_pid = Some(pid);
            }
            let key = (pid, starttime);
            live_keys.insert(key);
            pid_to_ppid.insert(pid, ppid);
            pid_to_comm.insert(pid, comm.clone());

            let known = self.cgroups.get(&key);
            if SlowTimer::is_due(known.map(|k| &k.0), boottime_secs, CGROUP_SECS) {
                let timer = SlowTimer::next(known.map(|k| &k.0), boottime_secs);
                let cg = read_trimmed(pdir.join("cgroup"));
                self.cgroups.insert(key, (timer, cg));
            }
            let cgroup = self.cgroups.get(&key).and_then(|k| k.1.clone());
            if let Some(ref cg) = cgroup
                && is_generic_scope(cg)
            {
                let cl = comm.to_lowercase();
                if matches!(
                    cl.as_str(),
                    "wine64-preloader" | "wine-preloader" | "wineserver"
                ) || cl.ends_with(".exe")
                    // The kernel cuts names to 15 letters, so a long one has lost its `.exe`.
                    || (cl.len() >= 15 && read_cmdline(&pdir.join("cmdline"))
                        .first()
                        .is_some_and(|a| a.to_lowercase().ends_with(".exe")))
                {
                    let cmd = read_cmdline(&pdir.join("cmdline"));
                    if let Some(exe_stem) = extract_wine_exe(&cmd) {
                        let cur_prio = generic_scope_primary.get(cg).map_or(0, |(p, _)| *p);
                        if cur_prio < 2 {
                            generic_scope_primary.insert(cg.clone(), (2, exe_stem));
                        }
                    }
                } else if !is_helper_comm(&comm) && !is_generic_interpreter(&cl) {
                    generic_scope_primary
                        .entry(cg.clone())
                        .or_insert_with(|| (1, comm.clone()));
                }
            }

            raw_procs.push(RawProc {
                pid,
                ppid,
                starttime,
                key,
                pdir,
                comm,
                stat,
                cgroup,
            });
        }

        // Helper: check if a PID descends from an `opendeck` process (bug #20).
        let is_descendant_of_opendeck = |start_ppid: u32| -> bool {
            let mut cur = start_ppid;
            for _ in 0..6 {
                if pid_to_comm
                    .get(&cur)
                    .is_some_and(|c| c.eq_ignore_ascii_case("opendeck"))
                {
                    return true;
                }
                match pid_to_ppid.get(&cur).copied() {
                    Some(next) if next > 1 && next != cur => cur = next,
                    _ => break,
                }
            }
            false
        };

        // Pass 2: resolve process identities (cached per (pid, starttime)).
        let mut resolved_by_pid: HashMap<u32, ResolvedApp> = HashMap::new();
        for rp in &raw_procs {
            let app = if let Some(cached) = self.id_cache.get(&rp.key)
                && cached.comm == rp.comm
            {
                cached.app.clone()
            } else {
                let exe = fs::read_link(rp.pdir.join("exe")).ok();
                let cwd = fs::read_link(rp.pdir.join("cwd")).ok();
                let cmdline = read_cmdline(&rp.pdir.join("cmdline"));
                let under_opendeck = is_descendant_of_opendeck(rp.ppid);
                let scope_primary = rp
                    .cgroup
                    .as_ref()
                    .and_then(|cg| generic_scope_primary.get(cg))
                    .map(|(_, name)| name.as_str());
                let resolved = resolve_app(
                    &rp.comm,
                    rp.ppid,
                    exe.as_deref(),
                    cwd.as_deref(),
                    &cmdline,
                    rp.cgroup.as_deref(),
                    scope_primary,
                    under_opendeck,
                    &self.opendeck,
                    &self.desktop,
                );
                self.id_cache.insert(
                    rp.key,
                    CachedProcIdentity {
                        app: resolved.clone(),
                        comm: rp.comm.clone(),
                    },
                );
                resolved
            };
            resolved_by_pid.insert(rp.pid, app);
        }

        // Pass 3: attribute child tools spawned by OpenDeck plugins (e.g. `curl`, `pactl`)
        // to their parent plugin, and collect metrics efficiently.
        for rp in raw_procs {
            let mut app = resolved_by_pid
                .get(&rp.pid)
                .cloned()
                .expect("resolved in pass 2");
            if app.kind != AppKind::OpenDeckPlugin {
                let mut cur_p = rp.ppid;
                for _ in 0..4 {
                    if let Some(parent_app) = resolved_by_pid.get(&cur_p)
                        && parent_app.kind == AppKind::OpenDeckPlugin
                    {
                        app = parent_app.clone();
                        break;
                    }
                    match pid_to_ppid.get(&cur_p).copied() {
                        Some(next) if next > 1 && next != cur_p => cur_p = next,
                        _ => break,
                    }
                }
            }

            let is_focused = focused_ids.contains(&app.id);
            if only_focused && !focused_ids.is_empty() && !is_focused {
                continue;
            }

            let st = &rp.stat;
            let ran = self.cpu.get(&rp.key).is_none_or(|(t, _)| *t != st.ticks);
            let mem_bytes = self.memory_bytes(
                rp.key,
                &rp.pdir,
                st.rss_pages * self.page_bytes,
                boottime_secs,
                is_focused,
            );
            let (wakeups, io) =
                self.wakeups_and_io(rp.key, st, &rp.pdir, ran, boottime_secs, is_focused);
            let busy = self.may_fill_a_core(rp.key, st.ticks, boottime_secs);
            let drm = (read_drm || is_focused).then(|| {
                if st.kernel {
                    return DrmUsage {
                        full_look: true,
                        ..Default::default()
                    };
                }
                self.drm_usage(rp.key, &rp.pdir.join("fdinfo"), boottime_secs)
            });

            let fd_count = if is_focused {
                fs::read_dir(rp.pdir.join("fd"))
                    .ok()
                    .map(|d| d.count() as u32)
            } else {
                None
            };
            let threads = if is_focused || busy {
                read_proc_threads(&rp.pdir.join("task"))
            } else {
                Vec::new()
            };

            procs.insert(
                rp.key,
                ProcSample {
                    comm: rp.comm,
                    starttime: rp.starttime,
                    app,
                    cpu_ticks: rp.stat.ticks,
                    rss_bytes: mem_bytes,
                    wakeups,
                    io,
                    drm,
                    fd_count,
                    threads,
                },
            );
        }

        // Prune exited processes from caches.
        self.id_cache.retain(|k, _| live_keys.contains(k));
        self.pss.retain(|k, _| live_keys.contains(k));
        self.drm.retain(|k, _| live_keys.contains(k));
        self.wakeups.retain(|k, _| live_keys.contains(k));
        self.read_all_next = false;
        self.cgroups.retain(|k, _| live_keys.contains(k));
        self.cpu.retain(|k, _| live_keys.contains(k));

        SystemSnapshot {
            boottime_secs,
            cpu_total_ticks,
            cpu_cores,
            strain,
            plasma_pid,
            battery,
            live_keys,
            procs,
        }
    }
}

fn sysconf_or(name: i32, default: u64) -> u64 {
    unsafe extern "C" {
        fn sysconf(name: i32) -> std::ffi::c_long;
    }
    let v = unsafe { sysconf(name) };
    if v > 0 { v as u64 } else { default }
}

fn clk_tck() -> f64 {
    sysconf_or(2, 100) as f64 // _SC_CLK_TCK
}

fn read_to_string(path: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(path).ok()
}

fn read_trimmed(path: impl AsRef<Path>) -> Option<String> {
    read_to_string(path).map(|s| s.trim().to_string())
}

fn read_f64(path: impl AsRef<Path>) -> Option<f64> {
    read_trimmed(path)?.parse().ok()
}

fn read_cpu_stat(path: &Path) -> (u64, u32) {
    let Some(s) = read_to_string(path) else {
        return (0, 1);
    };
    let mut total = 0u64;
    let mut cores = 0u32;
    for (i, line) in s.lines().enumerate() {
        if i == 0 && line.starts_with("cpu ") {
            total = line
                .split_whitespace()
                .skip(1)
                .take(8)
                .filter_map(|x| x.parse::<u64>().ok())
                .sum();
        } else if line.starts_with("cpu")
            && line.as_bytes().get(3).is_some_and(|b| b.is_ascii_digit())
        {
            cores += 1;
        }
    }
    (total, cores.max(1))
}

/// Reads a small file with one read. The kernel makes these files on each read.
fn read_small(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut buf = [0u8; 8192];
    let n = fs::File::open(path).ok()?.read(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf[..n]).into_owned())
}

fn read_proc_stat(path: &Path) -> Option<ProcStat> {
    const PF_KTHREAD: u64 = 0x0020_0000;
    let s = read_small(path)?;
    let (open, close) = (s.find('(')?, s.rfind(')')?);
    let mut rest = [""; 22];
    for (slot, word) in rest.iter_mut().zip(s[close + 1..].split_ascii_whitespace()) {
        *slot = word;
    }
    let num = |i: usize| rest[i].parse::<u64>().ok();
    Some(ProcStat {
        comm: s[open + 1..close].to_string(),
        ppid: num(1)? as u32,
        kernel: num(6)? & PF_KTHREAD != 0,
        ticks: num(11)? + num(12)?,
        threads: num(17).unwrap_or(1),
        starttime: num(19)?,
        rss_pages: num(21).unwrap_or(0),
    })
}

fn is_generic_scope(cgroup: &str) -> bool {
    cgroup.contains("app-org.chromium.Chromium")
        || cgroup.contains("app-steam-app")
        || cgroup.contains("app-app")
        || cgroup.contains("/run-p")
}

fn read_cmdline(path: &Path) -> Vec<String> {
    let Ok(bytes) = fs::read(path) else {
        return Vec::new();
    };
    bytes
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).to_string())
        .collect()
}

/// Context switches of the thread the `status` file belongs to. They are near its end.
fn read_proc_switches(path: &Path) -> u64 {
    let Some(s) = read_small(path) else { return 0 };
    s.lines()
        .rev()
        .filter(|l| l.contains("ctxt_switches"))
        .take(2)
        .filter_map(|l| l.rsplit_once(':')?.1.trim().parse::<u64>().ok())
        .sum()
}

/// Sum voluntary + nonvoluntary context switches across all threads of a process.
fn read_all_thread_switches(task_dir: &Path) -> Option<u64> {
    let rd = fs::read_dir(task_dir).ok()?;
    let mut total = 0u64;
    let mut any = false;
    for entry in rd.flatten() {
        total += read_proc_switches(&entry.path().join("status"));
        any = true;
    }
    any.then_some(total)
}

/// Proportional set size (PSS) from smaps_rollup so multi-process browsers aren't double-counted.
fn read_proc_pss(path: &Path) -> Option<u64> {
    let s = read_to_string(path)?;
    for line in s.lines() {
        if let Some(rest) = line.strip_prefix("Pss:") {
            let kb = rest.split_whitespace().next()?.parse::<u64>().ok()?;
            return Some(kb * 1024);
        }
    }
    None
}

fn read_proc_io(path: &Path) -> Option<(u64, u64)> {
    let s = read_small(path)?;
    let mut r = 0u64;
    let mut w = 0u64;
    for line in s.lines() {
        if let Some(rest) = line.strip_prefix("read_bytes:") {
            r = rest.trim().parse().unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("write_bytes:") {
            w = rest.trim().parse().unwrap_or(0);
        }
    }
    Some((r, w))
}

fn read_proc_threads(task_dir: &Path) -> Vec<(u32, String, u64)> {
    let Ok(rd) = fs::read_dir(task_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let Some(tid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        if let Some(ProcStat {
            comm: name, ticks, ..
        }) = read_proc_stat(&entry.path().join("stat"))
        {
            out.push((tid, name, ticks));
        }
    }
    out
}

/// Parse Linux DRM fdinfo across AMD (`amdgpu`), Intel `i915`, and Intel `xe`,
/// deduplicating by `(drm-pdev, drm-client-id)` to prevent double-counting.
///
/// - AMD `amdgpu` & Intel `i915`: `drm-engine-*` in ns/us/ms/s
/// - Intel `xe`: `drm-cycles-<rcs|ccs|vcs|vecs|bcs>` + `drm-total-cycles-<same>` + optional `drm-engine-capacity-<same>`
/// - Memory: dedicated VRAM (`drm-memory-vram`, `drm-resident-vram*`) + shared graphics memory (`drm-resident-gtt`, `drm-memory-gtt`, `drm-resident-system`)
///
/// Returns the usage and one open file per client, for `read_known_drm`.
pub fn read_proc_drm(fdinfo_dir: &Path) -> (DrmUsage, Vec<(String, String)>) {
    let mut out = DrmUsage {
        full_look: true,
        ..Default::default()
    };
    let mut files = Vec::new();
    let rd = match fs::read_dir(fdinfo_dir) {
        Ok(rd) => rd,
        Err(e) => {
            // Other errors mean that the process has ended.
            out.unreadable = e.kind() == std::io::ErrorKind::PermissionDenied;
            return (out, files);
        }
    };
    for entry in rd.flatten() {
        let Ok(text) = fs::read_to_string(entry.path()) else {
            continue;
        };
        let file = entry.file_name().to_string_lossy().into_owned();
        if let Some(c) = parse_drm_fdinfo(&text, &file)
            && !out.clients.contains_key(&c.key)
        {
            files.push((file, c.key.clone()));
            out.add(c);
        }
    }
    (out, files)
}

/// Read only the open files known to be graphics clients. None when one of them is closed or now
/// belongs to something else: then all open files have to be checked again.
fn read_known_drm(fdinfo_dir: &Path, files: &[(String, String)]) -> Option<DrmUsage> {
    let mut out = DrmUsage::default();
    for (file, key) in files {
        let text = fs::read_to_string(fdinfo_dir.join(file)).ok()?;
        let c = parse_drm_fdinfo(&text, file).filter(|c| c.key == *key)?;
        out.add(c);
    }
    Some(out)
}

struct ParsedDrm {
    key: String,
    client: DrmClient,
    vram: u64,
    gtt: u64,
}

impl DrmUsage {
    fn add(&mut self, c: ParsedDrm) {
        self.vram_bytes += c.vram;
        self.gtt_bytes += c.gtt;
        self.clients.insert(c.key, c.client);
    }
}

fn parse_drm_fdinfo(text: &str, file: &str) -> Option<ParsedDrm> {
    if !text.contains("drm-driver:") {
        return None;
    }
    let mut pdev = "";
    let mut client_id = "";
    let mut client = DrmClient::default();
    let mut vram = 0u64;
    let mut gtt = 0u64;

    for line in text.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let k = k.trim();
        let v = v.trim();
        let number = || v.split_whitespace().next()?.parse::<u64>().ok();
        if let Some(eng) = k.strip_prefix("drm-cycles-") {
            if let Some(n) = number() {
                client.xe_engine(eng).cycles += n;
            }
            continue;
        }
        if let Some(eng) = k.strip_prefix("drm-total-cycles-") {
            if let Some(n) = number() {
                client.xe_engine(eng).total_cycles = n;
            }
            continue;
        }
        if let Some(eng) = k.strip_prefix("drm-engine-capacity-") {
            if let Some(n) = number() {
                client.xe_engine(eng).capacity = n.clamp(1, 1024) as u32;
            }
            continue;
        }

        match k {
            "drm-pdev" => pdev = v,
            "drm-client-id" => client_id = v,
            // AMD gfx/compute + Intel i915 render/compute/copy
            "drm-engine-gfx" | "drm-engine-render" | "drm-engine-compute" | "drm-engine-copy" => {
                client.gfx_ns += parse_time_ns(v);
            }
            // Combined hardware video (AMD RX 7000 reports decode under enc/vcn_unified; i915 uses video/video-enhance)
            "drm-engine-dec"
            | "drm-engine-enc"
            | "drm-engine-vcn_dec"
            | "drm-engine-vcn_enc"
            | "drm-engine-vcn_unified"
            | "drm-engine-video"
            | "drm-engine-video-enhance" => {
                client.video_ns += parse_time_ns(v);
            }
            // Dedicated VRAM
            "drm-memory-vram" | "drm-resident-vram0" | "drm-resident-vram" => {
                vram = vram.max(parse_bytes(v));
            }
            // Shared graphics memory (integrated GPUs have no dedicated VRAM)
            "drm-resident-gtt" | "drm-memory-gtt" | "drm-resident-system" => {
                gtt = gtt.max(parse_bytes(v));
            }
            _ => {}
        }
    }

    // A capacity line alone (i915 has them too) is not an xe engine with counters.
    client.xe_engines.retain(|_, e| e.total_cycles > 0);
    let id = if client_id.is_empty() {
        file
    } else {
        client_id
    };
    Some(ParsedDrm {
        key: format!("{pdev}/{id}"),
        client,
        vram,
        gtt,
    })
}

impl DrmClient {
    fn xe_engine(&mut self, name: &str) -> &mut XeEngineCounter {
        self.xe_engines
            .entry(name.to_string())
            .or_insert(XeEngineCounter {
                cycles: 0,
                total_cycles: 0,
                capacity: 1,
            })
    }
}

/// True if an Intel `xe` engine name is a hardware video engine (`vcs` / `vecs`).
pub fn is_xe_video_engine(name: &str) -> bool {
    name.starts_with("vcs") || name.starts_with("vecs")
}

fn parse_time_ns(s: &str) -> u64 {
    let mut parts = s.split_whitespace();
    let Some(num) = parts.next().and_then(|n| n.parse::<u64>().ok()) else {
        return 0;
    };
    match parts.next().unwrap_or("ns") {
        "ns" => num,
        "us" => num.saturating_mul(1_000),
        "ms" => num.saturating_mul(1_000_000),
        "s" => num.saturating_mul(1_000_000_000),
        _ => num,
    }
}

fn parse_bytes(s: &str) -> u64 {
    let mut parts = s.split_whitespace();
    let Some(num) = parts.next().and_then(|n| n.parse::<u64>().ok()) else {
        return 0;
    };
    match parts.next().unwrap_or("B") {
        "KiB" | "kB" => num.saturating_mul(1024),
        "MiB" | "MB" => num.saturating_mul(1024 * 1024),
        "GiB" | "GB" => num.saturating_mul(1024 * 1024 * 1024),
        _ => num,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn parses_amd_i915_and_real_intel_xe_fdinfo_with_dedup() {
        let tmp = std::env::temp_dir().join(format!(
            "culprit-drm-test-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&tmp).unwrap();

        // AMD amdgpu (RX 7000 reports video decode under enc/vcn_unified -> combined video_ns)
        let amd = "pos:\t0\ndrm-driver:\tamdgpu\ndrm-pdev:\t0000:03:00.0\ndrm-client-id:\t42\ndrm-engine-gfx:\t500000000 ns\ndrm-engine-enc:\t100000000 ns\ndrm-memory-vram:\t256 MiB\n";
        fs::write(tmp.join("10"), amd).unwrap();
        // Duplicate FD for same client-id must be ignored!
        fs::write(tmp.join("11"), amd).unwrap();

        // Intel i915 (`drm-engine-render` + `drm-engine-video`)
        let i915 = "drm-driver:\ti915\ndrm-pdev:\t0000:00:02.0\ndrm-client-id:\t5\ndrm-engine-render:\t250000 us\ndrm-engine-video:\t50000 us\n";
        fs::write(tmp.join("12"), i915).unwrap();

        // Real Intel xe format (`drm-cycles-*` + `drm-total-cycles-*` + `drm-engine-capacity-*` + `drm-resident-gtt`)
        let xe = "drm-driver:\txe\ndrm-pdev:\t0000:00:02.0\ndrm-client-id:\t9\ndrm-resident-gtt:\t128 MiB\ndrm-cycles-rcs:\t100000\ndrm-total-cycles-rcs:\t400000\ndrm-cycles-vcs:\t50000\ndrm-total-cycles-vcs:\t400000\ndrm-engine-capacity-vcs:\t2\n";
        fs::write(tmp.join("13"), xe).unwrap();

        let (drm, files) = read_proc_drm(&tmp);
        assert_eq!(drm.clients.len(), 3);
        assert_eq!(files.len(), 3);
        let gfx: u64 = drm.clients.values().map(|c| c.gfx_ns).sum();
        let video: u64 = drm.clients.values().map(|c| c.video_ns).sum();
        assert_eq!(gfx, 750_000_000);
        assert_eq!(video, 150_000_000);
        assert_eq!(drm.vram_bytes, 256 * 1024 * 1024);
        assert_eq!(drm.gtt_bytes, 128 * 1024 * 1024);
        let xe = &drm.clients["0000:00:02.0/9"].xe_engines;
        assert_eq!(xe["rcs"].cycles, 100_000);
        assert_eq!(xe["rcs"].total_cycles, 400_000);
        assert_eq!(xe["vcs"].capacity, 2);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn reads_fake_proc_laptop_battery_steam_proton_scope_and_focused_thread_switches() {
        let tmp = std::env::temp_dir().join(format!(
            "culprit-sys-test-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let proc = tmp.join("proc");
        let sys = tmp.join("sys");
        fs::create_dir_all(proc.join("1234/fdinfo")).unwrap();
        fs::create_dir_all(proc.join("1234/task/1234")).unwrap();
        fs::create_dir_all(proc.join("1234/task/1235")).unwrap();
        // Steam/Proton scope with python3 launcher + services.exe + real SpaceGame.exe (bug #14)
        fs::create_dir_all(proc.join("2001")).unwrap();
        fs::create_dir_all(proc.join("2002")).unwrap();
        fs::create_dir_all(proc.join("2003")).unwrap();
        fs::create_dir_all(sys.join("class/power_supply/BAT0")).unwrap();

        fs::write(proc.join("uptime"), "1000.50 4000.00\n").unwrap();
        fs::write(
            proc.join("stat"),
            "cpu  1000 0 500 8500 0 0 0 0 0 0\ncpu0 500 0 250 4250 0 0 0 0 0 0\ncpu1 500 0 250 4250 0 0 0 0 0 0\n",
        )
        .unwrap();
        fs::write(
            proc.join("1234/stat"),
            "1234 (notesapp) S 1 1234 1234 0 -1 4194304 100 0 0 0 40 10 0 0 20 0 2 0 5000 0 0 0\n",
        )
        .unwrap();
        fs::write(
            proc.join("1234/status"),
            "Name:\tnotesapp\nVmRSS:\t20480 kB\nvoluntary_ctxt_switches:\t120\nnonvoluntary_ctxt_switches:\t5\n",
        )
        .unwrap();
        fs::write(
            proc.join("1234/task/1234/status"),
            "voluntary_ctxt_switches:\t120\nnonvoluntary_ctxt_switches:\t5\n",
        )
        .unwrap();
        fs::write(
            proc.join("1234/task/1235/status"),
            "voluntary_ctxt_switches:\t300\nnonvoluntary_ctxt_switches:\t10\n",
        )
        .unwrap();
        fs::write(
            proc.join("1234/io"),
            "read_bytes: 4096\nwrite_bytes: 8192\n",
        )
        .unwrap();

        let steam_cg = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-app99999.slice/app-steam-app99999-2001.scope\n";
        fs::write(
            proc.join("2001/stat"),
            "2001 (python3) S 1 2001 2001 0 -1 4194304 0 0 0 0 5 5 0 0 20 0 1 0 5100 0 0 0\n",
        )
        .unwrap();
        fs::write(proc.join("2001/cgroup"), steam_cg).unwrap();
        fs::write(proc.join("2001/status"), "VmRSS:\t10000 kB\n").unwrap();

        fs::write(
            proc.join("2002/stat"),
            "2002 (wine64-preloader) S 2001 2001 2001 0 -1 4194304 0 0 0 0 5 5 0 0 20 0 1 0 5101 0 0 0\n",
        )
        .unwrap();
        fs::write(proc.join("2002/cgroup"), steam_cg).unwrap();
        fs::write(
            proc.join("2002/cmdline"),
            b"C:\\windows\\system32\\services.exe\0",
        )
        .unwrap();
        fs::write(proc.join("2002/status"), "VmRSS:\t5000 kB\n").unwrap();

        fs::write(
            proc.join("2003/stat"),
            "2003 (wine64-preloader) S 2001 2001 2001 0 -1 4194304 0 0 0 0 50 5 0 0 20 0 1 0 5102 0 0 0\n",
        )
        .unwrap();
        fs::write(proc.join("2003/cgroup"), steam_cg).unwrap();
        fs::write(proc.join("2003/cmdline"), b"Z:\\Games\\SpaceGame.exe\0").unwrap();
        fs::write(proc.join("2003/status"), "VmRSS:\t80000 kB\n").unwrap();

        fs::write(sys.join("class/power_supply/BAT0/type"), "Battery\n").unwrap();
        fs::write(sys.join("class/power_supply/BAT0/capacity"), "82\n").unwrap();
        fs::write(sys.join("class/power_supply/BAT0/status"), "Discharging\n").unwrap();
        fs::write(sys.join("class/power_supply/BAT0/power_now"), "9500000\n").unwrap();

        let mut reader = SensorReader::new(
            SysRoot { proc, sys },
            OpenDeckCatalog::default(),
            DesktopCatalog::default(),
        );
        let mut focused = HashSet::new();
        focused.insert("app:notesapp".to_string());
        let snap = reader.snapshot(&focused, false, true);
        assert_eq!(snap.cpu_cores, 2);
        assert!(snap.battery.present);
        assert!(snap.battery.discharging);
        assert_eq!(snap.battery.capacity_pct, Some(82.0));
        assert!((snap.battery.watts.unwrap() - 9.5).abs() < 0.01);

        let p = snap.procs.get(&(1234, 5000)).expect("proc present");
        assert_eq!(p.app.id, "app:notesapp");
        assert_eq!(p.cpu_ticks, 50);
        // Focused app sums context switches across ALL threads (125 + 310 = 435) (bug #12)
        assert_eq!(p.wakeups, Some(435));

        // Steam/Proton scope picks SpaceGame, NOT python3 or services.exe (bug #14)
        let game_p = snap.procs.get(&(2003, 5102)).expect("game proc");
        assert_eq!(game_p.app.id, "app:spacegame");
        let py_p = snap.procs.get(&(2001, 5100)).expect("proton python");
        assert_eq!(py_p.app.id, "app:spacegame");

        let _ = fs::remove_dir_all(&tmp);
    }
}
