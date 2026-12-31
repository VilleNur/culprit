//! Reads /proc and /sys telemetry with zero external dependencies and injectable SysRoot for tests.
//!
//! Performance-tuned (< 3% of one core):
//! - Reads fast VmRSS from `/proc/<pid>/status` on normal ticks; refreshes PSS (`smaps_rollup`)
//!   only periodically (every ~60 s) or for focused apps.
//! - Caches which processes have DRM file descriptors (`drm_pids`) and only probes all PIDs'
//!   `fdinfo` on first sight + every ~30 s, cutting fdinfo overhead by ~95%.
//! - Supports AMD (`amdgpu`), Intel `i915` (`drm-engine-*`), and Intel `xe` (`drm-cycles-*` /
//!   `drm-total-cycles-*` + `drm-engine-capacity-*`), plus shared graphics memory (`drm-resident-gtt`)
//!   for integrated GPUs.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DrmUsage {
    /// True if at least one DRM fdinfo file was found for this process.
    pub has_drm: bool,
    /// AMD `amdgpu` and Intel `i915` nanosecond counters.
    pub gfx_ns: u64,
    /// Combined video decode + encode nanoseconds (RX 7000 reports decode under enc/unified).
    pub video_ns: u64,
    /// Intel `xe` cycle counters keyed by engine name (`rcs`, `ccs`, `vcs`, `vecs`, `bcs`).
    pub xe_engines: BTreeMap<String, XeEngineCounter>,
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
    pub wakeups: u64,
    pub io_read_bytes: u64,
    pub io_write_bytes: u64,
    /// None when DRM was not probed on this tick (prevents false zeroing / spikes).
    pub drm: Option<DrmUsage>,
    pub fd_count: Option<u32>,
    pub threads: Vec<(u32, String, u64)>,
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
    #[allow(dead_code)]
    pub cpu_cores: u32,
    pub plasma_pid: Option<u32>,
    pub battery: BatteryReading,
    /// All live process keys observed in /proc during this tick (used to prune exited processes even in focus_only).
    pub live_keys: HashSet<ProcKey>,
    pub procs: HashMap<ProcKey, ProcSample>,
}

#[derive(Clone, Debug)]
struct CachedProcIdentity {
    app: ResolvedApp,
    comm: String,
}

pub struct SensorReader {
    root: SysRoot,
    opendeck: OpenDeckCatalog,
    desktop: DesktopCatalog,
    id_cache: HashMap<ProcKey, CachedProcIdentity>,
    /// Cached PSS bytes (refreshed every ~30 s or on focused apps so smaps_rollup stays < 1% CPU).
    pss_cache: HashMap<ProcKey, u64>,
    /// Processes known to hold at least one DRM fd (probed every tick; full discovery every ~20 s).
    drm_pids: HashSet<ProcKey>,
    drm_probed: HashSet<ProcKey>,
    last_pss_refresh: Instant,
    last_drm_discovery: Instant,
    pub clock_ticks_per_sec: f64,
}

impl SensorReader {
    pub fn new(root: SysRoot, opendeck: OpenDeckCatalog, desktop: DesktopCatalog) -> Self {
        let old = Instant::now() - Duration::from_secs(120);
        Self {
            root,
            opendeck,
            desktop,
            id_cache: HashMap::new(),
            pss_cache: HashMap::new(),
            drm_pids: HashSet::new(),
            drm_probed: HashSet::new(),
            last_pss_refresh: old,
            last_drm_discovery: old,
            clock_ticks_per_sec: clk_tck(),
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
    /// - `focused_ids`: app IDs receiving faster & deeper reads (all-thread context switches, threads, FD counts, PSS).
    /// - `only_focused`: when true AND `focused_ids` is non-empty, skips reading metrics for non-focused apps.
    /// - `read_drm`: whether to sample DRM fdinfo for known GPU clients on this tick.
    pub fn snapshot(
        &mut self,
        focused_ids: &HashSet<String>,
        only_focused: bool,
        read_drm: bool,
    ) -> SystemSnapshot {
        let boottime_secs = self.read_boottime();
        let (cpu_total_ticks, cpu_cores) = read_cpu_stat(&self.root.proc.join("stat"));
        let battery = self.read_battery();

        let do_pss_sweep = self.last_pss_refresh.elapsed() >= Duration::from_secs(60);
        if do_pss_sweep {
            self.last_pss_refresh = Instant::now();
        }
        let do_drm_discovery =
            read_drm && self.last_drm_discovery.elapsed() >= Duration::from_secs(30);
        if do_drm_discovery {
            self.last_drm_discovery = Instant::now();
        }

        let mut procs = HashMap::new();
        let mut live_keys = HashSet::new();
        let mut plasma_pid = None;

        let Ok(rd) = fs::read_dir(&self.root.proc) else {
            return SystemSnapshot {
                boottime_secs,
                cpu_total_ticks,
                cpu_cores,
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
            cpu_ticks: u64,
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
            let Some((comm, ppid, cpu_ticks, starttime)) = read_proc_stat(&pdir.join("stat"))
            else {
                continue;
            };
            if comm == "plasmashell" {
                plasma_pid = Some(pid);
            }
            let key = (pid, starttime);
            live_keys.insert(key);
            pid_to_ppid.insert(pid, ppid);
            pid_to_comm.insert(pid, comm.clone());

            let cgroup = read_trimmed(pdir.join("cgroup"));
            if let Some(ref cg) = cgroup
                && is_generic_scope(cg)
            {
                let cl = comm.to_lowercase();
                if matches!(
                    cl.as_str(),
                    "wine64-preloader" | "wine-preloader" | "wineserver"
                ) || cl.ends_with(".exe")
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
                cpu_ticks,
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

            let (rss_bytes, main_switches) = read_proc_status(&rp.pdir.join("status"));
            // Performance (blocker #2): read smaps_rollup (PSS) only for focused apps or every ~30 s sweep
            // (and only for user processes with non-trivial RSS >= 1 MiB).
            let mem_bytes = if is_focused || (do_pss_sweep && rss_bytes >= 1024 * 1024) {
                if let Some(pss) = read_proc_pss(&rp.pdir.join("smaps_rollup")) {
                    self.pss_cache.insert(rp.key, pss);
                    pss
                } else {
                    rss_bytes
                }
            } else {
                self.pss_cache.get(&rp.key).copied().unwrap_or(rss_bytes)
            };

            // Context switches (bug #12): main thread normally; sum all threads when focused!
            let wakeups = if is_focused {
                read_all_thread_switches(&rp.pdir.join("task")).unwrap_or(main_switches)
            } else {
                main_switches
            };

            let (io_read_bytes, io_write_bytes) = if is_focused || !only_focused {
                read_proc_io(&rp.pdir.join("io"))
            } else {
                (0, 0)
            };

            // DRM fdinfo (blocker #2 & bug #13): only probe known DRM processes, focused apps,
            // newly seen processes, or during periodic 20 s discovery.
            let should_probe_drm = if !read_drm && !is_focused {
                false
            } else {
                is_focused
                    || self.drm_pids.contains(&rp.key)
                    || do_drm_discovery
                    || !self.drm_probed.contains(&rp.key)
            };
            let drm = if should_probe_drm {
                let d = read_proc_drm(&rp.pdir.join("fdinfo"));
                self.drm_probed.insert(rp.key);
                if d.has_drm {
                    self.drm_pids.insert(rp.key);
                } else {
                    self.drm_pids.remove(&rp.key);
                }
                Some(d)
            } else {
                None
            };

            let fd_count = if is_focused {
                fs::read_dir(rp.pdir.join("fd"))
                    .ok()
                    .map(|d| d.count() as u32)
            } else {
                None
            };
            let threads = if is_focused {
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
                    cpu_ticks: rp.cpu_ticks,
                    rss_bytes: mem_bytes,
                    wakeups,
                    io_read_bytes,
                    io_write_bytes,
                    drm,
                    fd_count,
                    threads,
                },
            );
        }

        // Prune exited processes from caches.
        self.id_cache.retain(|k, _| live_keys.contains(k));
        self.pss_cache.retain(|k, _| live_keys.contains(k));
        self.drm_pids.retain(|k| live_keys.contains(k));
        self.drm_probed.retain(|k| live_keys.contains(k));

        SystemSnapshot {
            boottime_secs,
            cpu_total_ticks,
            cpu_cores,
            plasma_pid,
            battery,
            live_keys,
            procs,
        }
    }
}

fn clk_tck() -> f64 {
    unsafe extern "C" {
        fn sysconf(name: i32) -> i64;
    }
    const _SC_CLK_TCK: i32 = 2;
    let v = unsafe { sysconf(_SC_CLK_TCK) };
    if v > 0 { v as f64 } else { 100.0 }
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

/// Returns (comm, ppid, utime + stime, starttime).
fn read_proc_stat(path: &Path) -> Option<(String, u32, u64, u64)> {
    let s = read_to_string(path)?;
    let open = s.find('(')?;
    let close = s.rfind(')')?;
    let comm = s[open + 1..close].to_string();
    let rest: Vec<&str> = s[close + 1..].split_whitespace().collect();
    let ppid = rest.get(1)?.parse::<u32>().ok()?;
    let utime = rest.get(11)?.parse::<u64>().ok()?;
    let stime = rest.get(12)?.parse::<u64>().ok()?;
    let starttime = rest.get(19)?.parse::<u64>().ok()?;
    Some((comm, ppid, utime + stime, starttime))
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

/// Returns (rss_bytes, total_context_switches).
fn read_proc_status(path: &Path) -> (u64, u64) {
    let Some(s) = read_to_string(path) else {
        return (0, 0);
    };
    let mut rss_kb = 0u64;
    let mut vol = 0u64;
    let mut nonvol = 0u64;
    for line in s.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            rss_kb = rest
                .split_whitespace()
                .next()
                .and_then(|x| x.parse::<u64>().ok())
                .unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("voluntary_ctxt_switches:") {
            vol = rest.trim().parse::<u64>().unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("nonvoluntary_ctxt_switches:") {
            nonvol = rest.trim().parse::<u64>().unwrap_or(0);
        }
    }
    (rss_kb * 1024, vol + nonvol)
}

/// Sum voluntary + nonvoluntary context switches across all threads of a focused process.
fn read_all_thread_switches(task_dir: &Path) -> Option<u64> {
    let rd = fs::read_dir(task_dir).ok()?;
    let mut total = 0u64;
    let mut any = false;
    for entry in rd.flatten() {
        let (_, sw) = read_proc_status(&entry.path().join("status"));
        total = total.saturating_add(sw);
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

fn read_proc_io(path: &Path) -> (u64, u64) {
    let Some(s) = read_to_string(path) else {
        return (0, 0);
    };
    let mut r = 0u64;
    let mut w = 0u64;
    for line in s.lines() {
        if let Some(rest) = line.strip_prefix("read_bytes:") {
            r = rest.trim().parse().unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("write_bytes:") {
            w = rest.trim().parse().unwrap_or(0);
        }
    }
    (r, w)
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
        if let Some((name, _, ticks, _)) = read_proc_stat(&entry.path().join("stat")) {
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
pub fn read_proc_drm(fdinfo_dir: &Path) -> DrmUsage {
    let Ok(rd) = fs::read_dir(fdinfo_dir) else {
        return DrmUsage::default();
    };
    let mut seen_clients: HashSet<(String, String)> = HashSet::new();
    let mut out = DrmUsage::default();

    for entry in rd.flatten() {
        let Ok(text) = fs::read_to_string(entry.path()) else {
            continue;
        };
        if !text.contains("drm-driver:") {
            continue;
        }
        out.has_drm = true;
        let mut pdev = String::new();
        let mut client_id = String::new();
        let mut gfx_ns = 0u64;
        let mut video_ns = 0u64;
        let mut vram = 0u64;
        let mut gtt = 0u64;
        let mut xe_cycles: BTreeMap<String, u64> = BTreeMap::new();
        let mut xe_total: BTreeMap<String, u64> = BTreeMap::new();
        let mut xe_cap: BTreeMap<String, u32> = BTreeMap::new();

        for line in text.lines() {
            let Some((k, v)) = line.split_once(':') else {
                continue;
            };
            let k = k.trim();
            let v = v.trim();
            if let Some(eng) = k.strip_prefix("drm-cycles-") {
                if let Ok(n) = v.split_whitespace().next().unwrap_or("0").parse::<u64>() {
                    *xe_cycles.entry(eng.to_string()).or_default() += n;
                }
                continue;
            }
            if let Some(eng) = k.strip_prefix("drm-total-cycles-") {
                if let Ok(n) = v.split_whitespace().next().unwrap_or("0").parse::<u64>() {
                    let e = xe_total.entry(eng.to_string()).or_default();
                    *e = (*e).max(n);
                }
                continue;
            }
            if let Some(eng) = k.strip_prefix("drm-engine-capacity-") {
                if let Ok(n) = v.split_whitespace().next().unwrap_or("1").parse::<u32>() {
                    xe_cap.insert(eng.to_string(), n.max(1));
                }
                continue;
            }

            match k {
                "drm-pdev" => pdev = v.to_string(),
                "drm-client-id" => client_id = v.to_string(),
                // AMD gfx/compute + Intel i915 render/compute/copy
                "drm-engine-gfx" | "drm-engine-render" | "drm-engine-compute"
                | "drm-engine-copy" => {
                    gfx_ns += parse_time_ns(v);
                }
                // Combined hardware video (AMD RX 7000 reports decode under enc/vcn_unified; i915 uses video/video-enhance)
                "drm-engine-dec"
                | "drm-engine-enc"
                | "drm-engine-vcn_dec"
                | "drm-engine-vcn_enc"
                | "drm-engine-vcn_unified"
                | "drm-engine-video"
                | "drm-engine-video-enhance" => {
                    video_ns += parse_time_ns(v);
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

        if !client_id.is_empty() && !seen_clients.insert((pdev, client_id)) {
            continue;
        }
        out.gfx_ns += gfx_ns;
        out.video_ns += video_ns;
        out.vram_bytes += vram;
        out.gtt_bytes += gtt;

        for (eng, cyc) in xe_cycles {
            let tot = xe_total.get(&eng).copied().unwrap_or(0);
            let cap = xe_cap.get(&eng).copied().unwrap_or(1);
            let entry = out.xe_engines.entry(eng).or_insert(XeEngineCounter {
                cycles: 0,
                total_cycles: 0,
                capacity: cap,
            });
            entry.cycles = entry.cycles.saturating_add(cyc);
            entry.total_cycles = entry.total_cycles.max(tot);
            entry.capacity = entry.capacity.max(cap);
        }
    }

    out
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

        let drm = read_proc_drm(&tmp);
        assert!(drm.has_drm);
        assert_eq!(drm.gfx_ns, 750_000_000);
        assert_eq!(drm.video_ns, 150_000_000);
        assert_eq!(drm.vram_bytes, 256 * 1024 * 1024);
        assert_eq!(drm.gtt_bytes, 128 * 1024 * 1024);
        assert_eq!(drm.xe_engines["rcs"].cycles, 100_000);
        assert_eq!(drm.xe_engines["rcs"].total_cycles, 400_000);
        assert_eq!(drm.xe_engines["vcs"].capacity, 2);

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
            "1234 (notesapp) S 1 1234 1234 0 -1 4194304 100 0 0 0 40 10 0 0 20 0 1 0 5000 0 0 0\n",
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
        assert_eq!(p.wakeups, 435);

        // Steam/Proton scope picks SpaceGame, NOT python3 or services.exe (bug #14)
        let game_p = snap.procs.get(&(2003, 5102)).expect("game proc");
        assert_eq!(game_p.app.id, "app:spacegame");
        let py_p = snap.procs.get(&(2001, 5100)).expect("proton python");
        assert_eq!(py_p.app.id, "app:spacegame");

        let _ = fs::remove_dir_all(&tmp);
    }
}
