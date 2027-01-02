//! Session engine: segmented timeline, per-app aggregation, two-tier spike detection,
//! sleep/Plasma-restart cutting, A/B session comparison, and redacted text reporting.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::fs;

use crate::json::{Value, obj};
use crate::model::{
    ALWAYS_ACTIVE_MIN_SECS, AppKind, AppMetrics, BUSY_SHARE, Resource, Rules, SeenApp, Segment,
    Session, SpikeEvent, ThreadStat, TrendPoint, compute_battery_shares, energy_weight, round1,
    round2,
};
use crate::sensors::{
    DrmClient, DrmUsage, ProcKey, ProcSample, Strain, SystemSnapshot, is_xe_video_engine,
};

#[derive(Clone, Debug)]
struct PendingSpike {
    start_ts: u64,
    app_name: String,
    app_kind: AppKind,
    kind: String, // "heavy" | "anomaly"
    peak: f64,
    baseline: f64,
    duration_secs: f64,
    /// Index into `seg.spikes` once the spike has reached `min_secs` and been recorded live.
    recorded_idx: Option<usize>,
}

/// Last-seen counters per process, stored independently of partial (focused-only) scans
/// so non-focused processes never lose their baseline between full scans.
#[derive(Clone, Debug)]
struct PrevProc {
    cpu_ticks: u64,
    wakeups: Option<u64>,
    io: Option<(u64, u64)>,
    drm: Option<PrevDrm>,
    last_total_cpu_ticks: u64,
    last_elapsed_secs: f64,
}

/// Last graphics counters of a process, with the times they are from.
#[derive(Clone, Debug)]
struct PrevDrm {
    clients: BTreeMap<String, DrmClient>,
    read_at: f64,
    /// When all its open files were last checked. A client first seen now is younger than this.
    looked_at: f64,
}

impl PrevDrm {
    /// None when the graphics counters are still unknown.
    fn next(cur: Option<&DrmUsage>, prev: Option<&PrevDrm>, now: f64) -> Option<Self> {
        let Some(cur) = cur else {
            return prev.cloned();
        };
        Some(Self {
            clients: cur.clients.clone(),
            read_at: now,
            looked_at: match prev {
                Some(p) if !cur.full_look => p.looked_at,
                _ => now,
            },
        })
    }
}

impl PrevProc {
    fn next(cur: &ProcSample, prev: Option<&PrevProc>, total_cpu_ticks: u64, now: f64) -> Self {
        Self {
            cpu_ticks: cur.cpu_ticks,
            // Not read now means unknown, not zero: keep the older counters.
            wakeups: cur.wakeups.or(prev.and_then(|p| p.wakeups)),
            io: cur.io.or(prev.and_then(|p| p.io)),
            drm: PrevDrm::next(cur.drm.as_ref(), prev.and_then(|p| p.drm.as_ref()), now),
            last_total_cpu_ticks: total_cpu_ticks,
            last_elapsed_secs: now,
        }
    }
}

/// Graphics use of one process since its earlier reading.
#[derive(Clone, Copy, Debug, Default)]
struct GpuDelta {
    gfx_secs: f64,
    video_secs: f64,
    /// Share of the GPU over the time the use is spread on.
    pct: f64,
    /// `pct` multiplied by that time, for averages.
    pct_secs: f64,
}

impl GpuDelta {
    fn add(&mut self, gfx_secs: f64, video_secs: f64, over_secs: f64) {
        let over = over_secs.max(0.1);
        let pct = ((gfx_secs + video_secs) / over * 100.0).min(100.0);
        self.gfx_secs += gfx_secs;
        self.video_secs += video_secs;
        self.pct += pct;
        self.pct_secs += pct * over;
    }
}

/// `new_proc_secs`: for a process that started after the previous full scan, the time its use is
/// spread on. None for a process whose earlier use is unknown.
fn gpu_delta(
    cur: &DrmUsage,
    prev: Option<&PrevDrm>,
    new_proc_secs: Option<f64>,
    now: f64,
) -> GpuDelta {
    let mut out = GpuDelta::default();
    for (key, c) in &cur.clients {
        if let Some(p) = prev
            && let Some(before) = p.clients.get(key)
        {
            let secs = now - p.read_at;
            let mut gfx = c.gfx_ns.saturating_sub(before.gfx_ns) as f64 / 1e9;
            let mut video = c.video_ns.saturating_sub(before.video_ns) as f64 / 1e9;
            for (eng, e) in &c.xe_engines {
                let Some(b) = before.xe_engines.get(eng) else {
                    continue;
                };
                let total = e.total_cycles.saturating_sub(b.total_cycles);
                if total == 0 {
                    continue;
                }
                let used = e.cycles.saturating_sub(b.cycles) as f64;
                let part = (used / (total as f64 * f64::from(e.capacity.max(1)))).min(1.0);
                if is_xe_video_engine(eng) {
                    video += part * secs;
                } else {
                    gfx += part * secs;
                }
            }
            out.add(gfx, video, secs);
        } else if let Some(secs) = prev.map(|p| now - p.looked_at).or(new_proc_secs) {
            // A client that appeared since the last look: its counters started from zero after
            // that. More use than fits in the time means an older client handed over by another
            // process, so this reading is only its starting point.
            // (Intel xe counts GPU clocks, so it always needs two readings.)
            let gfx = c.gfx_ns as f64 / 1e9;
            let video = c.video_ns as f64 / 1e9;
            if gfx.max(video) <= secs * 1.1 + 0.1 {
                out.add(gfx, video, secs);
            }
        }
    }
    out
}

#[derive(Clone, Debug, Default)]
pub struct IngestResult {
    pub cut_segment: bool,
    pub new_spikes: Vec<SpikeEvent>,
}

/// A thread that uses this much of a core fills it. The rest goes to other small jobs there.
const CORE_FULL_SHARE: f64 = 0.9;

/// Memory is compared as its lowest value in each window: ups and downs inside one don't matter.
const RAM_WINDOW_SECS: f64 = 120.0;
/// Growing means that it rose in this many windows in a row, and by enough in total.
const RAM_MIN_RISES: u32 = 5;
const RAM_MIN_STEP: u64 = 1024 * 1024;
const RAM_MIN_GROWTH: u64 = 100 * 1024 * 1024;

/// The computer is short of memory when less than this share is available, or when programs wait
/// for memory this much of the time.
const LOW_MEMORY_SHARE: f64 = 0.08;
const MEMORY_WAIT_SHARE: f64 = 0.1;
const DISK_WAIT_SHARE: f64 = 0.25;
const FULL_VRAM_SHARE: f64 = 0.95;

/// What is followed over time for one app within a part.
#[derive(Clone, Debug)]
struct AppWatch {
    /// How long a core has been full without a break.
    core_full_secs: f64,
    window_start: f64,
    window_low: u64,
    previous_low: Option<u64>,
    rises: u32,
    /// Where the growth began: (time, bytes).
    rising_from: (f64, u64),
}

impl AppWatch {
    fn new(now: f64) -> Self {
        Self {
            core_full_secs: 0.0,
            window_start: now,
            window_low: u64::MAX,
            previous_low: None,
            rises: 0,
            rising_from: (now, 0),
        }
    }

    /// Returns the growth (bytes, seconds) each time a window ends, (0, 0) when there is none.
    fn memory(&mut self, bytes: u64, now: f64) -> Option<(u64, f64)> {
        self.window_low = self.window_low.min(bytes);
        if now - self.window_start < RAM_WINDOW_SECS {
            return None;
        }
        let low = self.window_low;
        if self.previous_low.is_some_and(|p| low >= p + RAM_MIN_STEP) {
            self.rises += 1;
        } else {
            self.rises = 0;
            self.rising_from = (now, low);
        }
        self.previous_low = Some(low);
        self.window_low = u64::MAX;
        self.window_start = now;
        let (since, from) = self.rising_from;
        let grown = low.saturating_sub(from);
        if self.rises >= RAM_MIN_RISES && grown >= RAM_MIN_GROWTH.max(from / 10) {
            Some((grown, now - since))
        } else {
            Some((0, 0.0))
        }
    }
}

/// Which resources are short, from two readings `secs` apart.
fn shortages_between(before: &Strain, cur: &Strain, secs: f64) -> [(Resource, bool); 3] {
    let waited = |a: Option<u64>, b: Option<u64>| match (a, b) {
        (Some(a), Some(b)) => b.saturating_sub(a) as f64 / 1e6 / secs.max(0.1),
        _ => 0.0,
    };
    let low =
        cur.mem_total > 0 && (cur.mem_available as f64) < cur.mem_total as f64 * LOW_MEMORY_SHARE;
    let vram_full = cur
        .vram
        .is_some_and(|(used, total)| used as f64 >= total as f64 * FULL_VRAM_SHARE);
    [
        (
            Resource::Memory,
            low || waited(before.mem_wait_us, cur.mem_wait_us) >= MEMORY_WAIT_SHARE,
        ),
        (
            Resource::Disk,
            waited(before.io_wait_us, cur.io_wait_us) >= DISK_WAIT_SHARE,
        ),
        (Resource::GraphicsMemory, vram_full),
    ]
}

#[derive(Clone, Copy, Debug, Default)]
struct FullScan {
    boottime: f64,
    total_cpu_ticks: u64,
    elapsed_secs: f64,
}

/// Stateful aggregator turning consecutive `SystemSnapshot`s into segmented session data.
pub struct SessionEngine {
    pub session: Session,
    pub seen_apps: BTreeMap<String, SeenApp>,
    /// Apps that have been always active before. None while there are too few sessions to tell.
    usually_active: Option<HashSet<String>>,
    has_baseline: bool,
    prev_boottime: f64,
    prev_wall_ts: u64,
    prev_total_cpu_ticks: u64,
    /// The previous scan of all processes. One not seen in it and started after it is new.
    full_scan: FullScan,
    prev_plasma_pid: Option<u32>,
    elapsed_active_secs: f64,
    prev_procs: HashMap<ProcKey, PrevProc>,
    prev_thread_ticks: HashMap<(ProcKey, u32), (String, u64)>,
    pending_spikes: HashMap<(String, String), PendingSpike>,
    watches: HashMap<String, AppWatch>,
    /// The latest shortage counters and when they were read.
    prev_strain: Option<(Strain, f64)>,
    clock_ticks_per_sec: f64,
}

/// An app is called new among the always active ones only after this many earlier sessions.
const SESSIONS_TO_KNOW: u64 = 3;

fn usually_active(seen: &BTreeMap<String, SeenApp>) -> Option<HashSet<String>> {
    // Something, like the desktop itself, is there in every session, so it tells their number.
    let sessions = seen
        .values()
        .map(|a| a.active_sessions + a.calm_sessions)
        .max()?;
    (sessions >= SESSIONS_TO_KNOW).then(|| {
        let known = seen.iter().filter(|(_, a)| a.active_sessions > 0);
        known.map(|(id, _)| id.clone()).collect()
    })
}

impl SessionEngine {
    pub fn new(
        session: Session,
        clock_ticks_per_sec: f64,
        seen_apps: BTreeMap<String, SeenApp>,
    ) -> Self {
        Self {
            session,
            usually_active: usually_active(&seen_apps),
            seen_apps,
            has_baseline: false,
            prev_boottime: 0.0,
            prev_wall_ts: 0,
            prev_total_cpu_ticks: 0,
            full_scan: FullScan::default(),
            prev_plasma_pid: None,
            elapsed_active_secs: 0.0,
            prev_procs: HashMap::new(),
            prev_thread_ticks: HashMap::new(),
            pending_spikes: HashMap::new(),
            watches: HashMap::new(),
            prev_strain: None,
            clock_ticks_per_sec: clock_ticks_per_sec.max(1.0),
        }
    }

    /// Cut a fresh segment (strip) inside the current session, respecting `min_secs` for any pending spikes.
    pub fn cut_segment(&mut self, now_ts: u64, reason: &str, min_secs: f64) {
        self.flush_all_pending_spikes(min_secs);
        let seg_count = self.session.segments.len();
        if let Some(last) = self.session.segments.last_mut() {
            if last.active_secs <= 0.0 && last.apps.is_empty() && seg_count > 1 {
                last.start_ts = now_ts;
                last.end_ts = now_ts;
                last.cut_reason = reason.to_string();
                self.reset_baselines();
                return;
            }
            last.end_ts = now_ts;
        }
        let idx = self.session.segments.len();
        self.session
            .segments
            .push(Segment::new(idx, now_ts, reason));
        self.reset_baselines();
    }

    /// Forget all spikes, also one that is still going on: it counts again as a new one.
    pub fn clear_spikes(&mut self) {
        self.pending_spikes.clear();
        self.session.clear_spikes();
    }

    pub fn restore_spikes(&mut self) {
        let added = self.session.restore_spikes();
        for p in self.pending_spikes.values_mut() {
            p.recorded_idx = p.recorded_idx.map(|i| i + added);
        }
    }

    fn reset_baselines(&mut self) {
        self.has_baseline = false;
        self.prev_procs.clear();
        self.prev_thread_ticks.clear();
        self.watches.clear();
        self.prev_strain = None;
    }

    /// Remember which apps were always active in this session. Called once, when it ends.
    pub fn count_always_active(&mut self) {
        for (id, app) in self.session.merged_apps() {
            if app.present_secs < ALWAYS_ACTIVE_MIN_SECS {
                continue;
            }
            if let Some(seen) = self.seen_apps.get_mut(&id) {
                if app.always_active() {
                    seen.active_sessions += 1;
                } else {
                    seen.calm_sessions += 1;
                }
            }
        }
    }

    /// Wake-ups and disk use since each process was last asked, added when the recording ends.
    /// Nothing else is taken from this reading: it comes so soon after the previous one that its
    /// percentages would be noise.
    pub fn add_late_counts(&mut self, snap: &SystemSnapshot) {
        let Some(seg) = self.session.segments.last_mut() else {
            return;
        };
        for (key, cur) in &snap.procs {
            let (Some(prev), Some(app)) =
                (self.prev_procs.get_mut(key), seg.apps.get_mut(&cur.app.id))
            else {
                continue;
            };
            if let (Some(n), Some(before)) = (cur.wakeups, prev.wakeups) {
                prev.wakeups = cur.wakeups;
                let wakeups = n.saturating_sub(before);
                app.wakeups_total += wakeups;
                if snap.battery.discharging {
                    app.on_battery_energy_weight += energy_weight(0.0, 0.0, wakeups);
                }
            }
            if let (Some((r, w)), Some((pr, pw))) = (cur.io, prev.io) {
                app.io_read_bytes += r.saturating_sub(pr);
                app.io_write_bytes += w.saturating_sub(pw);
                prev.io = cur.io;
            }
        }
    }

    /// Feed a new snapshot into the active segment.
    /// `is_full_scan` indicates whether `snap.procs` includes all processes (false during focused-only ticks).
    pub fn ingest(
        &mut self,
        snap: SystemSnapshot,
        now_ts: u64,
        dt_monotonic_secs: f64,
        is_full_scan: bool,
        rules: &Rules,
    ) -> IngestResult {
        self.session.has_battery = self.session.has_battery || snap.battery.present;
        self.session.end_ts = now_ts;
        self.session.cpu_threads = snap.cpu_cores;

        if self.session.segments.is_empty() {
            self.session.segments.push(Segment::new(0, now_ts, "start"));
        }

        if !self.has_baseline {
            self.seed_baseline(&snap, now_ts);
            return IngestResult::default();
        }

        // 1. Sleep-gap detection: Linux /proc/uptime uses CLOCK_BOOTTIME (advances during suspend),
        //    whereas dt_monotonic_secs pauses during suspend.
        let dt_boottime = (snap.boottime_secs - self.prev_boottime).max(0.0);
        let dt_wall = now_ts.saturating_sub(self.prev_wall_ts) as f64;
        let suspend_gap = (dt_boottime - dt_monotonic_secs).max(dt_wall - dt_monotonic_secs);
        if suspend_gap > 5.0 {
            self.cut_segment(now_ts, "sleep", rules.spike_min_secs);
            self.seed_baseline(&snap, now_ts);
            return IngestResult {
                cut_segment: true,
                new_spikes: Vec::new(),
            };
        }

        // 2. Plasma restart detection: cleanly cut a strip if plasmashell PID changed.
        if let (Some(p_old), Some(p_new)) = (self.prev_plasma_pid, snap.plasma_pid)
            && p_old != p_new
        {
            self.cut_segment(now_ts, "plasma_exit", rules.spike_min_secs);
            self.seed_baseline(&snap, now_ts);
            return IngestResult {
                cut_segment: true,
                new_spikes: Vec::new(),
            };
        }

        let dt = dt_monotonic_secs.clamp(0.1, 30.0);
        self.elapsed_active_secs += dt;
        let now_elapsed = self.elapsed_active_secs;
        let seg_idx = self.session.segments.len() - 1;
        let full_scan = self.full_scan;
        let full_scan_ticks = (full_scan.boottime * self.clock_ticks_per_sec) as u64;
        let fallback_total_cpu_delta = snap
            .cpu_total_ticks
            .saturating_sub(self.prev_total_cpu_ticks);

        struct TickApp {
            name: String,
            icon: String,
            kind: AppKind,
            cpu_ticks: u64,
            cpu_pct_sum: f64,
            cpu_pct_secs: f64,
            /// Longest time since the previous reading, from processes that had one.
            known_dt: Option<f64>,
            new_dt: f64,
            rss_bytes: u64,
            wakeups: u64,
            io_read: u64,
            io_write: u64,
            drm_known: bool,
            gpu_unreadable: bool,
            gfx_secs: f64,
            video_secs: f64,
            gpu_pct_sum: f64,
            gpu_pct_secs: f64,
            vram_bytes: u64,
            gtt_bytes: u64,
            fd_count: Option<u32>,
            proc_count: u32,
            child_names: Vec<String>,
            focused: bool,
            threads: Vec<ThreadStat>,
            /// Threads that filled a whole core since the previous reading.
            full_threads: u32,
        }

        let mut per_app: HashMap<String, TickApp> = HashMap::new();
        let mut next_threads: HashMap<(ProcKey, u32), (String, u64)> = HashMap::new();

        for (key, cur) in &snap.procs {
            let focused = rules.focused.contains(&cur.app.id);
            let prev_opt = self.prev_procs.get(key).cloned();

            self.prev_procs.insert(
                *key,
                PrevProc::next(cur, prev_opt.as_ref(), snap.cpu_total_ticks, now_elapsed),
            );

            // Compare with this process's own previous reading. One that started after the previous
            // full scan is counted from zero, so short bursts aren't missed. Any other process seen
            // for the first time only gets its starting point.
            let mut new_proc_secs = None;
            let (proc_dt, total_cpu_delta, cpu_ticks, wakeups, (io_read, io_write)) =
                if let Some(p) = &prev_opt {
                    (
                        (now_elapsed - p.last_elapsed_secs).max(0.1),
                        snap.cpu_total_ticks.saturating_sub(p.last_total_cpu_ticks),
                        cur.cpu_ticks.saturating_sub(p.cpu_ticks),
                        match (cur.wakeups, p.wakeups) {
                            (Some(n), Some(before)) => n.saturating_sub(before),
                            _ => 0,
                        },
                        match (cur.io, p.io) {
                            (Some((r, w)), Some((pr, pw))) => {
                                (r.saturating_sub(pr), w.saturating_sub(pw))
                            }
                            _ => (0, 0),
                        },
                    )
                } else if cur.starttime > 0 && cur.starttime >= full_scan_ticks {
                    let age = snap.boottime_secs - cur.starttime as f64 / self.clock_ticks_per_sec;
                    let (secs, total) = if age <= dt {
                        (dt, fallback_total_cpu_delta)
                    } else {
                        (
                            (now_elapsed - full_scan.elapsed_secs).max(dt),
                            snap.cpu_total_ticks
                                .saturating_sub(full_scan.total_cpu_ticks),
                        )
                    };
                    new_proc_secs = Some(secs);
                    (
                        secs,
                        total,
                        cur.cpu_ticks,
                        cur.wakeups.unwrap_or(0),
                        cur.io.unwrap_or((0, 0)),
                    )
                } else {
                    (dt, 0, 0, 0, (0, 0))
                };

            let proc_cpu_pct = if total_cpu_delta > 0 {
                ((cpu_ticks as f64 * 100.0) / total_cpu_delta as f64).min(100.0)
            } else {
                0.0
            };

            let prev_drm = prev_opt.as_ref().and_then(|p| p.drm.as_ref());
            let gpu = cur
                .drm
                .as_ref()
                .map(|d| gpu_delta(d, prev_drm, new_proc_secs, now_elapsed));

            let mut proc_threads = Vec::new();
            let mut full_threads = 0;
            for (tid, tname, tticks) in &cur.threads {
                next_threads.insert((*key, *tid), (tname.clone(), *tticks));
                let Some((_, before)) = self.prev_thread_ticks.get(&(*key, *tid)) else {
                    continue;
                };
                let d = tticks.saturating_sub(*before);
                let secs = d as f64 / self.clock_ticks_per_sec;
                if secs >= proc_dt * CORE_FULL_SHARE {
                    full_threads += 1;
                }
                if focused && d > 0 && total_cpu_delta > 0 {
                    proc_threads.push(ThreadStat {
                        name: tname.clone(),
                        cpu_pct: (d as f64 * 100.0) / total_cpu_delta as f64,
                        cpu_secs: secs,
                    });
                }
            }

            let entry = per_app
                .entry(cur.app.id.clone())
                .or_insert_with(|| TickApp {
                    name: cur.app.name.clone(),
                    icon: cur.app.icon.clone(),
                    kind: cur.app.kind.clone(),
                    cpu_ticks: 0,
                    cpu_pct_sum: 0.0,
                    cpu_pct_secs: 0.0,
                    known_dt: None,
                    new_dt: 0.0,
                    rss_bytes: 0,
                    wakeups: 0,
                    io_read: 0,
                    io_write: 0,
                    drm_known: false,
                    gpu_unreadable: false,
                    gfx_secs: 0.0,
                    video_secs: 0.0,
                    gpu_pct_sum: 0.0,
                    gpu_pct_secs: 0.0,
                    vram_bytes: 0,
                    gtt_bytes: 0,
                    fd_count: None,
                    proc_count: 0,
                    child_names: Vec::new(),
                    focused,
                    threads: Vec::new(),
                    full_threads: 0,
                });

            entry.cpu_ticks += cpu_ticks;
            entry.cpu_pct_sum += proc_cpu_pct;
            entry.cpu_pct_secs += proc_cpu_pct * proc_dt;
            if prev_opt.is_some() {
                entry.known_dt = Some(entry.known_dt.unwrap_or(0.0).max(proc_dt));
            } else {
                entry.new_dt = entry.new_dt.max(proc_dt);
            }
            entry.rss_bytes += cur.rss_bytes;
            entry.wakeups += wakeups;
            entry.io_read += io_read;
            entry.io_write += io_write;
            if let (Some(g), Some(d)) = (gpu, &cur.drm) {
                entry.drm_known = true;
                entry.gpu_unreadable |= d.unreadable;
                entry.gfx_secs += g.gfx_secs;
                entry.video_secs += g.video_secs;
                entry.gpu_pct_sum += g.pct;
                entry.gpu_pct_secs += g.pct_secs;
                entry.vram_bytes += d.vram_bytes;
                entry.gtt_bytes += d.gtt_bytes;
            }
            if let Some(fds) = cur.fd_count {
                entry.fd_count = Some(entry.fd_count.unwrap_or(0) + fds);
            }
            entry.proc_count += 1;
            if !entry.child_names.contains(&cur.comm) && entry.child_names.len() < 8 {
                entry.child_names.push(cur.comm.clone());
            }
            entry.threads.extend(proc_threads);
            entry.full_threads += full_threads;
        }

        // Prune exited processes using live_keys also on ticks that check only focused apps.
        if !snap.live_keys.is_empty() {
            self.prev_procs.retain(|k, _| snap.live_keys.contains(k));
        } else if is_full_scan {
            self.prev_procs.retain(|k, _| snap.procs.contains_key(k));
        }

        // Update active segment & detect spikes.
        let (earlier, rest) = self.session.segments.split_at_mut(seg_idx);
        let seg = &mut rest[0];
        seg.end_ts = now_ts;
        seg.active_secs += dt;

        // Battery metrics (laptop only): compute active drain within this continuous part.
        if snap.battery.present {
            seg.battery.present = true;
            if seg.battery.start_pct.is_none() {
                seg.battery.start_pct = snap.battery.capacity_pct;
            }
            if let Some(now_pct) = snap.battery.capacity_pct {
                // Step by step, so charging in between doesn't hide what was used before it.
                if snap.battery.discharging
                    && let Some(before) = seg.battery.end_pct
                {
                    seg.battery.active_drain_pct += (before - now_pct).max(0.0);
                }
                seg.battery.end_pct = Some(now_pct);
            }
            seg.battery.discharging_now = snap.battery.discharging;
            seg.battery.last_watts = snap.battery.watts;
            if snap.battery.discharging {
                seg.battery.on_battery_secs += dt;
                if let Some(w) = snap.battery.watts {
                    seg.battery.watt_secs += w * dt;
                    if w > seg.battery.peak_watts {
                        seg.battery.peak_watts = w;
                    }
                }
            }
        }

        // Is the whole computer short of something, and who uses it?
        if let Some(cur) = snap.strain {
            let previous = self.prev_strain.replace((cur.clone(), now_elapsed));
            if let Some((before, at)) = previous {
                let secs = now_elapsed - at;
                for (resource, short) in shortages_between(&before, &cur, secs) {
                    if !short {
                        if let Some(st) = seg.shortages.get_mut(&resource) {
                            st.now = false;
                        }
                        continue;
                    }
                    let st = seg.shortages.entry(resource).or_default();
                    st.now = true;
                    st.secs += secs;
                    for (id, t) in &per_app {
                        let used = match resource {
                            Resource::Memory => t.rss_bytes as f64 * secs,
                            Resource::GraphicsMemory => t.vram_bytes as f64 * secs,
                            Resource::Disk => (t.io_read + t.io_write) as f64,
                        };
                        if used > 0.0 {
                            *st.used_by.entry(id.clone()).or_default() += used;
                        }
                    }
                }
            }
        }

        struct SpikeCandidate {
            app_id: String,
            app_name: String,
            app_kind: AppKind,
            app_dt: f64,
            cpu_pct: f64,
            cpu_base: f64,
            gpu_pct: Option<f64>,
            gpu_base: f64,
            prior_samples: u64,
        }
        let mut spike_checks: Vec<SpikeCandidate> = Vec::new();
        let seen_app_ids: HashSet<String> = per_app.keys().cloned().collect();
        let on_battery_now = snap.battery.present && snap.battery.discharging;

        for (app_id, t) in per_app {
            // Several processes together can't use more than 100%: scale the averages the same way.
            let cap = |sum: f64, secs: f64| {
                if sum > 100.0 {
                    (100.0, secs * 100.0 / sum)
                } else {
                    (sum, secs)
                }
            };
            let (cpu_pct, cpu_pct_secs) = cap(t.cpu_pct_sum, t.cpu_pct_secs);
            let (gpu_pct, gpu_pct_secs) = cap(t.gpu_pct_sum, t.gpu_pct_secs);
            let cpu_secs = t.cpu_ticks as f64 / self.clock_ticks_per_sec;
            let gpu_secs = t.gfx_secs + t.video_secs;
            let app_dt = t.known_dt.unwrap_or(t.new_dt);

            // Once seen, always counted: otherwise only its busy moments would be in the averages.
            let is_notable = seg.apps.contains_key(&app_id)
                || t.cpu_ticks > 0
                || t.rss_bytes > 0
                || gpu_secs > 0.0
                || t.vram_bytes > 0
                || t.gtt_bytes > 0
                || t.kind == AppKind::OpenDeckPlugin
                || t.kind == AppKind::OpenDeckHost
                || rules.pinned.contains(&app_id)
                || rules.focused.contains(&app_id);
            if !is_notable {
                continue;
            }

            let seen = self
                .seen_apps
                .entry(app_id.clone())
                .or_insert_with(|| SeenApp::new(t.name.clone(), t.kind.clone(), now_ts));
            seen.name.clone_from(&t.name);
            seen.kind = t.kind.clone();
            seen.last_seen_ts = now_ts;

            let app = seg.apps.entry(app_id.clone()).or_insert_with(|| {
                let mut app = AppMetrics::new(
                    app_id.clone(),
                    t.name.clone(),
                    t.icon.clone(),
                    t.kind.clone(),
                );
                if let Some(before) = earlier.iter().rev().find_map(|s| s.apps.get(&app_id)) {
                    app.remember_mark(before);
                }
                app
            });
            let prior_samples = app.samples;
            let prior_cpu_avg = if app.present_secs > 0.0 {
                app.cpu_sum_pct_secs / app.present_secs
            } else {
                0.0
            };
            let prior_gpu_avg = if app.present_secs > 0.0 {
                app.gpu_sum_pct_secs / app.present_secs
            } else {
                0.0
            };

            if app.samples == 0 {
                app.ram_first_bytes = t.rss_bytes;
                app.fd_first = t.fd_count;
            }
            app.samples += 1;
            if t.focused {
                app.focused_samples += 1;
            }
            app.present_secs += app_dt;
            app.cpu_secs += cpu_secs;
            app.cpu_sum_pct_secs += cpu_pct_secs;
            app.cpu_peak_pct = app.cpu_peak_pct.max(cpu_pct);
            app.cpu_last_pct = cpu_pct;

            app.ram_last_bytes = t.rss_bytes;
            app.ram_sum_byte_secs += (t.rss_bytes as f64) * app_dt;
            app.ram_peak_bytes = app.ram_peak_bytes.max(t.rss_bytes);

            if t.drm_known {
                app.gpu_unreadable = t.gpu_unreadable;
                app.gpu_secs += gpu_secs;
                app.gpu_sum_pct_secs += gpu_pct_secs;
                app.gpu_peak_pct = app.gpu_peak_pct.max(gpu_pct);
                app.gpu_last_pct = gpu_pct;
                app.gpu_engines.gfx_secs += t.gfx_secs;
                app.gpu_engines.video_secs += t.video_secs;

                app.vram_last_bytes = t.vram_bytes;
                app.vram_peak_bytes = app.vram_peak_bytes.max(t.vram_bytes);
                app.gtt_last_bytes = t.gtt_bytes;
                app.gtt_peak_bytes = app.gtt_peak_bytes.max(t.gtt_bytes);
            }

            app.wakeups_total += t.wakeups;
            app.io_read_bytes += t.io_read;
            app.io_write_bytes += t.io_write;

            if on_battery_now {
                app.on_battery_energy_weight += energy_weight(cpu_secs, gpu_secs, t.wakeups);
            }

            if cpu_secs >= app_dt * BUSY_SHARE {
                app.busy_secs += app_dt;
            }
            let watch = self
                .watches
                .entry(app_id.clone())
                .or_insert_with(|| AppWatch::new(now_elapsed));
            if t.full_threads > 0 {
                watch.core_full_secs += app_dt;
                app.core_full_secs += app_dt;
                app.core_full_thread_secs += app_dt * f64::from(t.full_threads);
                app.core_full_longest_secs = app.core_full_longest_secs.max(watch.core_full_secs);
            } else {
                watch.core_full_secs = 0.0;
            }
            if app.present_secs >= ALWAYS_ACTIVE_MIN_SECS {
                app.was_always_active = app.always_active();
            }
            app.active_is_new = app.always_active()
                && self
                    .usually_active
                    .as_ref()
                    .is_some_and(|known| !known.contains(&app_id));
            if let Some((bytes, secs)) = watch.memory(t.rss_bytes, now_elapsed) {
                app.ram_growth_bytes = bytes;
                app.ram_growth_secs = secs;
            }

            if let Some(fds) = t.fd_count {
                app.fd_last = Some(fds);
                app.fd_peak = Some(app.fd_peak.map_or(fds, |cur| cur.max(fds)));
            }
            app.proc_last = t.proc_count;
            app.proc_peak = app.proc_peak.max(t.proc_count);
            for cname in t.child_names {
                if !app.child_names.contains(&cname) && app.child_names.len() < 10 {
                    app.child_names.push(cname);
                }
            }
            if t.focused && !t.threads.is_empty() {
                let mut threads = t.threads;
                threads.sort_by(|a, b| b.cpu_pct.total_cmp(&a.cpu_pct));
                threads.truncate(5);
                app.top_threads = threads;
            }

            let is_ignored = rules.ignored.contains(&app_id)
                || (t.kind == AppKind::System && rules.ignored.contains("group:system"));
            if !is_ignored {
                spike_checks.push(SpikeCandidate {
                    app_id,
                    app_name: t.name,
                    app_kind: t.kind,
                    app_dt,
                    cpu_pct,
                    cpu_base: prior_cpu_avg,
                    gpu_pct: t.drm_known.then_some(gpu_pct),
                    gpu_base: prior_gpu_avg,
                    prior_samples,
                });
            }
        }

        // Close pending spikes for apps that exited / disappeared.
        let disappeared_keys: Vec<(String, String)> = self
            .pending_spikes
            .keys()
            .filter(|(aid, _)| {
                !seen_app_ids.contains(aid) && (is_full_scan || rules.focused.contains(aid))
            })
            .cloned()
            .collect();
        for key in disappeared_keys {
            if let Some(done) = self.pending_spikes.remove(&key)
                && done.recorded_idx.is_none()
                && done.duration_secs >= rules.spike_min_secs
            {
                let _ = self.record_spike(seg_idx, &key.0, &key.1, done);
            }
        }

        let mut new_spikes = Vec::new();
        for c in spike_checks {
            if let Some(ev) = self.check_spike(
                seg_idx,
                now_ts,
                c.app_dt,
                &c.app_id,
                &c.app_name,
                &c.app_kind,
                "cpu",
                c.cpu_pct,
                c.cpu_base,
                c.prior_samples,
                rules.cpu_spike_pct,
                rules.anomaly_cpu_pct,
                rules.spike_min_secs,
            ) {
                new_spikes.push(ev);
            }
            if let Some(gpu_val) = c.gpu_pct
                && let Some(ev) = self.check_spike(
                    seg_idx,
                    now_ts,
                    c.app_dt,
                    &c.app_id,
                    &c.app_name,
                    &c.app_kind,
                    "gpu",
                    gpu_val,
                    c.gpu_base,
                    c.prior_samples,
                    rules.gpu_spike_pct,
                    rules.anomaly_gpu_pct,
                    rules.spike_min_secs,
                )
            {
                new_spikes.push(ev);
            }
        }

        // A tick that skipped a process doesn't lose the starting point of its threads.
        for (k, v) in std::mem::take(&mut self.prev_thread_ticks) {
            if !snap.procs.contains_key(&k.0) && snap.live_keys.contains(&k.0) {
                next_threads.insert(k, v);
            }
        }
        self.prev_thread_ticks = next_threads;
        self.prev_boottime = snap.boottime_secs;
        self.prev_wall_ts = now_ts;
        self.prev_total_cpu_ticks = snap.cpu_total_ticks;
        if is_full_scan {
            self.full_scan = FullScan {
                boottime: snap.boottime_secs,
                total_cpu_ticks: snap.cpu_total_ticks,
                elapsed_secs: now_elapsed,
            };
        }
        if snap.plasma_pid.is_some() {
            self.prev_plasma_pid = snap.plasma_pid;
        }
        IngestResult {
            cut_segment: false,
            new_spikes,
        }
    }

    fn seed_baseline(&mut self, snap: &SystemSnapshot, now_ts: u64) {
        self.has_baseline = true;
        self.prev_boottime = snap.boottime_secs;
        self.prev_wall_ts = now_ts;
        self.prev_total_cpu_ticks = snap.cpu_total_ticks;
        self.full_scan = FullScan {
            boottime: snap.boottime_secs,
            total_cpu_ticks: snap.cpu_total_ticks,
            elapsed_secs: self.elapsed_active_secs,
        };
        if snap.plasma_pid.is_some() {
            self.prev_plasma_pid = snap.plasma_pid;
        }
        if snap.battery.present
            && let Some(seg) = self.session.segments.last_mut()
        {
            seg.battery.present = true;
            if seg.battery.start_pct.is_none() {
                seg.battery.start_pct = snap.battery.capacity_pct;
            }
            if snap.battery.capacity_pct.is_some() {
                seg.battery.end_pct = snap.battery.capacity_pct;
            }
            seg.battery.discharging_now = snap.battery.discharging;
            seg.battery.last_watts = snap.battery.watts;
        }
        self.prev_strain = snap.strain.clone().map(|s| (s, self.elapsed_active_secs));
        self.prev_procs.clear();
        for (key, p) in &snap.procs {
            let first = PrevProc::next(p, None, snap.cpu_total_ticks, self.elapsed_active_secs);
            self.prev_procs.insert(*key, first);
        }
        self.prev_thread_ticks.clear();
        for (key, p) in &snap.procs {
            for (tid, tname, tticks) in &p.threads {
                self.prev_thread_ticks
                    .insert((*key, *tid), (tname.clone(), *tticks));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn check_spike(
        &mut self,
        seg_idx: usize,
        now_ts: u64,
        dt: f64,
        app_id: &str,
        app_name: &str,
        app_kind: &AppKind,
        metric: &str,
        val: f64,
        baseline: f64,
        prior_samples: u64,
        heavy_thresh: f64,
        anomaly_thresh: f64,
        min_secs: f64,
    ) -> Option<SpikeEvent> {
        let key = (app_id.to_string(), metric.to_string());
        let already_pending = self.pending_spikes.contains_key(&key);
        let is_heavy = val >= heavy_thresh;
        let is_anomaly = !is_heavy
            && val >= anomaly_thresh
            && (already_pending || (prior_samples >= 5 && baseline < 1.5));

        if is_heavy || is_anomaly {
            let kind = if is_heavy { "heavy" } else { "anomaly" };
            let entry = self
                .pending_spikes
                .entry(key.clone())
                .or_insert_with(|| PendingSpike {
                    start_ts: now_ts,
                    app_name: app_name.to_string(),
                    app_kind: app_kind.clone(),
                    kind: kind.to_string(),
                    peak: val,
                    baseline,
                    duration_secs: 0.0,
                    recorded_idx: None,
                });
            entry.duration_secs += dt;
            if val > entry.peak {
                entry.peak = val;
            }
            if is_heavy {
                entry.kind = "heavy".to_string();
            }

            if let Some(idx) = entry.recorded_idx {
                // Already recorded: update live peak/duration/kind in place without emitting a duplicate.
                if let Some(seg) = self.session.segments.get_mut(seg_idx)
                    && let Some(ev) = seg.spikes.get_mut(idx)
                {
                    ev.peak_value = entry.peak;
                    ev.duration_secs = entry.duration_secs;
                    ev.kind = entry.kind.clone();
                }
                None
            } else if entry.duration_secs >= min_secs {
                // First moment reaching min_secs: record and emit once!
                let snapshot_pending = entry.clone();
                let (ev, idx) = self.record_spike(seg_idx, &key.0, &key.1, snapshot_pending)?;
                if let Some(e) = self.pending_spikes.get_mut(&key) {
                    e.recorded_idx = Some(idx);
                }
                Some(ev)
            } else {
                None
            }
        } else if let Some(done) = self.pending_spikes.remove(&key) {
            // Spike ended. If already recorded live, keep its final state; otherwise check min_secs.
            if done.recorded_idx.is_none() && done.duration_secs >= min_secs {
                self.record_spike(seg_idx, &key.0, &key.1, done)
                    .map(|(ev, _)| ev)
            } else {
                None
            }
        } else {
            None
        }
    }

    pub fn flush_all_pending_spikes(&mut self, min_secs: f64) {
        let seg_idx = self.session.segments.len().saturating_sub(1);
        let pending: Vec<_> = self.pending_spikes.drain().collect();
        for ((app_id, metric), done) in pending {
            if done.recorded_idx.is_none() && done.duration_secs >= min_secs {
                let _ = self.record_spike(seg_idx, &app_id, &metric, done);
            }
        }
    }

    fn record_spike(
        &mut self,
        seg_idx: usize,
        app_id: &str,
        metric: &str,
        done: PendingSpike,
    ) -> Option<(SpikeEvent, usize)> {
        let seg = self.session.segments.get_mut(seg_idx)?;
        let ev = SpikeEvent {
            ts: done.start_ts,
            segment_idx: seg_idx,
            app_id: app_id.to_string(),
            app_name: done.app_name,
            app_kind: done.app_kind,
            metric: metric.to_string(),
            kind: done.kind,
            peak_value: done.peak,
            baseline_value: done.baseline,
            duration_secs: done.duration_secs,
        };
        seg.spikes.push(ev.clone());
        if seg.spikes.len() > 200 {
            seg.spikes.remove(0);
            for p in self.pending_spikes.values_mut() {
                if let Some(i) = p.recorded_idx {
                    p.recorded_idx = i.checked_sub(1);
                }
            }
        }
        let idx = seg.spikes.len() - 1;
        if let Some(app) = seg.apps.get_mut(app_id) {
            app.spike_count += 1;
        }
        Some((ev, idx))
    }
}

/// Build compact trend points for pinned/focused apps when a session ends. A pinned System row is one line, as in the pop-up.
pub fn build_trend_points(session: &Session, rules: &Rules) -> Vec<TrendPoint> {
    if !rules.track_trends {
        return Vec::new();
    }
    let active = session.active_secs();
    if active < 30.0 {
        return Vec::new();
    }
    let merged = session.merged_apps();
    let battery = session.merged_battery();
    let avg_watts = battery.avg_watts();
    let mut out = Vec::new();
    let mut system: Option<TrendPoint> = None;
    for (id, app) in &merged {
        if rules.ignored.contains(id)
            || (app.kind == AppKind::System && rules.ignored.contains("group:system"))
        {
            continue;
        }
        let in_system = app.kind == AppKind::System && rules.pinned.contains("group:system");
        let tracked = rules.pinned.contains(id) || rules.focused.contains(id);
        if !tracked && !in_system {
            continue;
        }
        let cpu_per_hr = app.cpu_secs * (3600.0 / active);
        let point = TrendPoint {
            ts: session.end_ts.max(session.start_ts),
            session_id: session.id.clone(),
            session_label: session.label.clone(),
            app_id: id.clone(),
            app_name: app.name.clone(),
            active_secs: active,
            cpu_avg_pct: app.cpu_avg_pct(active),
            cpu_secs_per_hour: cpu_per_hr,
            gpu_avg_pct: app.gpu_avg_pct(active),
            ram_peak_bytes: app.ram_peak_bytes,
            wakeups_per_sec: app.wakeups_per_sec(),
            spikes: app.spike_count,
            battery_avg_watts: avg_watts,
        };
        if in_system {
            let sum = system.get_or_insert_with(|| TrendPoint {
                app_id: "group:system".into(),
                app_name: "System".into(),
                cpu_avg_pct: 0.0,
                cpu_secs_per_hour: 0.0,
                gpu_avg_pct: 0.0,
                ram_peak_bytes: 0,
                wakeups_per_sec: 0.0,
                spikes: 0,
                ..point.clone()
            });
            sum.cpu_avg_pct = (sum.cpu_avg_pct + point.cpu_avg_pct).min(100.0);
            sum.cpu_secs_per_hour += point.cpu_secs_per_hour;
            sum.gpu_avg_pct = (sum.gpu_avg_pct + point.gpu_avg_pct).min(100.0);
            sum.ram_peak_bytes += point.ram_peak_bytes;
            sum.wakeups_per_sec += point.wakeups_per_sec;
            sum.spikes += point.spikes;
        }
        if tracked {
            out.push(point);
        }
    }
    out.extend(system);
    out
}

/// The same work is a different percentage on another processor.
pub fn different_computers(base: &Session, targets: &[&Session]) -> bool {
    targets.iter().any(|t| t.imported != base.imported)
}

/// Compare a baseline session against one or more target sessions.
/// Returns per-session metadata and rich per-app series (CPU %, CPU/hr, GPU %, peak RAM, wake-ups/s, spikes).
pub fn compare_sessions_multi(base: &Session, targets: &[&Session]) -> Value {
    let base_secs = base.active_secs().max(1.0);
    let base_apps = base.merged_apps();
    let base_bat = base.merged_battery();

    let mut target_data: Vec<(&Session, f64, BTreeMap<String, AppMetrics>)> = Vec::new();
    let mut all_ids: BTreeMap<String, (String, AppKind)> = BTreeMap::new();
    for (id, a) in &base_apps {
        all_ids.insert(id.clone(), (a.name.clone(), a.kind.clone()));
    }
    for &t in targets {
        let secs = t.active_secs().max(1.0);
        let apps = t.merged_apps();
        for (id, a) in &apps {
            all_ids
                .entry(id.clone())
                .or_insert_with(|| (a.name.clone(), a.kind.clone()));
        }
        target_data.push((t, secs, apps));
    }

    let sess_meta = |s: &Session, secs: f64| -> Value {
        let bat = s.merged_battery();
        obj([
            ("id", Value::Str(s.id.clone())),
            ("label", Value::Str(s.label.clone())),
            ("imported", Value::Bool(s.imported)),
            ("start_ts", Value::Num(s.start_ts as f64)),
            ("active_secs", Value::Num(round1(secs))),
            ("segment_count", Value::Num(s.segments.len() as f64)),
            ("spike_count", Value::Num(s.all_spikes().len() as f64)),
            (
                "avg_watts",
                bat.avg_watts()
                    .map_or(Value::Null, |w| Value::Num(round2(w))),
            ),
            (
                "drain_pct",
                bat.drain_pct()
                    .map_or(Value::Null, |d| Value::Num(round1(d))),
            ),
        ])
    };

    let mut rows = Vec::new();
    for (id, (name, kind)) in all_ids {
        let b = base_apps.get(&id);
        let b_cpu_hr = b.map_or(0.0, |a| a.cpu_secs * 3600.0 / base_secs);
        let b_cpu_avg = b.map_or(0.0, |a| a.cpu_avg_pct(base_secs));
        let b_gpu_avg = b.map_or(0.0, |a| a.gpu_avg_pct(base_secs));
        let b_ram_peak = b.map_or(0, |a| a.ram_peak_bytes);
        let b_wake = b.map_or(0.0, |a| a.wakeups_per_sec());
        let b_spikes = b.map_or(0, |a| a.spike_count);

        let mut max_impact = 0.0f64;
        let mut target_entries = Vec::new();
        let mut first_cpu_hr = 0.0;
        let mut first_cpu_avg = 0.0;
        let mut first_gpu_avg = 0.0;
        let mut first_ram_peak = 0u64;
        let mut first_wake = 0.0;
        let mut first_spikes = 0u32;
        let mut first_cpu_ch: Option<f64> = None;
        let mut first_wake_ch: Option<f64> = None;

        for (idx, (tsess, tsecs, tapps)) in target_data.iter().enumerate() {
            let n = tapps.get(&id);
            let n_cpu_hr = n.map_or(0.0, |a| a.cpu_secs * 3600.0 / *tsecs);
            let n_cpu_avg = n.map_or(0.0, |a| a.cpu_avg_pct(*tsecs));
            let n_gpu_avg = n.map_or(0.0, |a| a.gpu_avg_pct(*tsecs));
            let n_ram_peak = n.map_or(0, |a| a.ram_peak_bytes);
            let n_wake = n.map_or(0.0, |a| a.wakeups_per_sec());
            let n_spikes = n.map_or(0, |a| a.spike_count);

            let cpu_ch = pct_change_clean(b_cpu_hr, n_cpu_hr, 10.0);
            let ram_delta = n_ram_peak as i64 - b_ram_peak as i64;
            let wake_ch = pct_change_clean(b_wake, n_wake, 2.0);

            let ram_gb_diff = (ram_delta.unsigned_abs() as f64) / (1024.0 * 1024.0 * 1024.0);
            let impact = (n_cpu_avg - b_cpu_avg).abs() * 8.0
                + (n_gpu_avg - b_gpu_avg).abs() * 5.0
                + ram_gb_diff * 6.0
                + (n_spikes as f64 - b_spikes as f64).abs() * 2.0
                + (n_cpu_hr - b_cpu_hr).abs() * 0.05;
            if impact > max_impact {
                max_impact = impact;
            }

            if idx == 0 {
                first_cpu_hr = n_cpu_hr;
                first_cpu_avg = n_cpu_avg;
                first_gpu_avg = n_gpu_avg;
                first_ram_peak = n_ram_peak;
                first_wake = n_wake;
                first_spikes = n_spikes;
                first_cpu_ch = cpu_ch;
                first_wake_ch = wake_ch;
            }

            target_entries.push(obj([
                ("session_id", Value::Str(tsess.id.clone())),
                ("cpu_secs_hr", Value::Num(round1(n_cpu_hr))),
                ("cpu_avg_pct", Value::Num(round2(n_cpu_avg))),
                (
                    "cpu_change_pct",
                    cpu_ch.map_or(Value::Null, |v| Value::Num(round1(v))),
                ),
                ("gpu_avg_pct", Value::Num(round2(n_gpu_avg))),
                ("ram_peak_bytes", Value::Num(n_ram_peak as f64)),
                ("ram_delta_bytes", Value::Num(ram_delta as f64)),
                ("wakeups_sec", Value::Num(round2(n_wake))),
                (
                    "wake_change_pct",
                    wake_ch.map_or(Value::Null, |v| Value::Num(round1(v))),
                ),
                ("spikes", Value::Num(n_spikes as f64)),
            ]));
        }

        let first_ram_delta = first_ram_peak as i64 - b_ram_peak as i64;
        rows.push((
            max_impact,
            obj([
                ("id", Value::Str(id)),
                ("name", Value::Str(name)),
                ("kind", Value::Str(kind.as_str().into())),
                ("base_cpu_secs_hr", Value::Num(round1(b_cpu_hr))),
                ("new_cpu_secs_hr", Value::Num(round1(first_cpu_hr))),
                (
                    "cpu_change_pct",
                    first_cpu_ch.map_or(Value::Null, |v| Value::Num(round1(v))),
                ),
                ("base_cpu_avg_pct", Value::Num(round2(b_cpu_avg))),
                ("new_cpu_avg_pct", Value::Num(round2(first_cpu_avg))),
                ("base_gpu_avg_pct", Value::Num(round2(b_gpu_avg))),
                ("new_gpu_avg_pct", Value::Num(round2(first_gpu_avg))),
                ("base_ram_peak_bytes", Value::Num(b_ram_peak as f64)),
                ("new_ram_peak_bytes", Value::Num(first_ram_peak as f64)),
                ("ram_delta_bytes", Value::Num(first_ram_delta as f64)),
                ("base_wakeups_sec", Value::Num(round2(b_wake))),
                ("new_wakeups_sec", Value::Num(round2(first_wake))),
                (
                    "wake_change_pct",
                    first_wake_ch.map_or(Value::Null, |v| Value::Num(round1(v))),
                ),
                ("base_spikes", Value::Num(b_spikes as f64)),
                ("new_spikes", Value::Num(first_spikes as f64)),
                ("targets", Value::Arr(target_entries)),
            ]),
        ));
    }

    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    let app_rows: Vec<Value> = rows.into_iter().map(|(_, v)| v).collect();

    let first_target = target_data.first();
    let targets_meta: Vec<Value> = target_data
        .iter()
        .map(|(s, secs, _)| sess_meta(s, *secs))
        .collect();

    obj([
        ("baseline", sess_meta(base, base_secs)),
        ("targets", Value::Arr(targets_meta)),
        ("base_id", Value::Str(base.id.clone())),
        ("base_label", Value::Str(base.label.clone())),
        ("base_active_secs", Value::Num(round1(base_secs))),
        (
            "new_id",
            Value::Str(first_target.map_or_else(String::new, |(s, _, _)| s.id.clone())),
        ),
        (
            "new_label",
            Value::Str(first_target.map_or_else(String::new, |(s, _, _)| s.label.clone())),
        ),
        (
            "new_active_secs",
            Value::Num(round1(first_target.map_or(0.0, |(_, secs, _)| *secs))),
        ),
        (
            "base_avg_watts",
            base_bat
                .avg_watts()
                .map_or(Value::Null, |w| Value::Num(round2(w))),
        ),
        (
            "new_avg_watts",
            first_target
                .and_then(|(s, _, _)| s.merged_battery().avg_watts())
                .map_or(Value::Null, |w| Value::Num(round2(w))),
        ),
        ("apps", Value::Arr(app_rows)),
    ])
}

/// Only report percentage change when the baseline value was meaningfully non-zero,
/// preventing absurd "+161657%" ratios when an idle app becomes active.
fn pct_change_clean(before: f64, after: f64, min_base: f64) -> Option<f64> {
    if before < min_base {
        return None;
    }
    Some(((after - before) / before) * 100.0)
}

/// The user name, host name and home folder, which don't belong in anything that is passed on.
pub struct Redactions(Vec<(String, &'static str)>);

impl Redactions {
    pub fn of_this_computer() -> Self {
        let user = env::var("USER").or_else(|_| env::var("LOGNAME")).ok();
        let host = fs::read_to_string("/proc/sys/kernel/hostname")
            .or_else(|_| fs::read_to_string("/etc/hostname"))
            .ok();
        let home = env::var("HOME").ok();
        Self::new(user.as_deref(), host.as_deref(), home.as_deref())
    }

    pub fn new(user: Option<&str>, host: Option<&str>, home: Option<&str>) -> Self {
        let mut all: Vec<_> = [(home, "~"), (host, "<host>"), (user, "<user>")]
            .into_iter()
            .filter_map(|(text, shown)| Some((text?.trim().to_string(), shown)))
            .filter(|(text, _)| text.len() >= 3)
            .collect();
        // Longest first, so `/home/alice` or `alice-desktop` match before `alice`.
        all.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
        Self(all)
    }

    pub fn scrub(&self, s: &str) -> String {
        scrub_case_insensitive(s, &self.0)
    }
}

/// Produce a plain-text report with local username, hostname, and home path redacted.
/// Users should still review the report before sharing publicly.
pub fn format_report(
    session: &Session,
    rules: &Rules,
    segment_indices: Option<&[usize]>,
) -> String {
    let here = Redactions::of_this_computer();
    format_report_with_redactions(session, rules, segment_indices, &here)
}

pub fn format_report_with_redactions(
    session: &Session,
    rules: &Rules,
    segment_indices: Option<&[usize]>,
    redactions: &Redactions,
) -> String {
    let scrub = |s: &str| redactions.scrub(s);

    let mut out = String::new();
    let title = if session.label.is_empty() {
        format!("Culprit session {}", session.id)
    } else {
        format!("Culprit session {} ({})", session.id, scrub(&session.label))
    };
    out.push_str(&title);
    out.push('\n');

    let valid_indices: Vec<usize> = segment_indices
        .unwrap_or(&[])
        .iter()
        .copied()
        .filter(|&i| i < session.segments.len())
        .collect();

    let (active, apps, spikes, bat) = if valid_indices.len() == 1 {
        let idx = valid_indices[0];
        let seg = &session.segments[idx];
        out.push_str(&format!(
            "Part #{}/{} ({}) · Active {}\n",
            idx + 1,
            session.segments.len(),
            seg.cut_reason,
            fmt_duration(seg.active_secs)
        ));
        (
            seg.active_secs,
            seg.apps.clone(),
            seg.spikes.clone(),
            seg.battery.clone(),
        )
    } else if valid_indices.len() > 1 && valid_indices.len() < session.segments.len() {
        let (a_secs, m_apps, m_spikes, m_bat) = session.merged_subset(&valid_indices);
        let nums: Vec<String> = valid_indices
            .iter()
            .map(|i| format!("#{}", i + 1))
            .collect();
        out.push_str(&format!(
            "Parts {} of {} · Active {}\n",
            nums.join(", "),
            session.segments.len(),
            fmt_duration(a_secs)
        ));
        (a_secs, m_apps, m_spikes, m_bat)
    } else {
        out.push_str(&format!(
            "Whole session ({} part{}) · Active {}\n",
            session.segments.len(),
            if session.segments.len() == 1 { "" } else { "s" },
            fmt_duration(session.active_secs())
        ));
        (
            session.active_secs(),
            session.merged_apps(),
            session.all_spikes(),
            session.merged_battery(),
        )
    };

    if bat.present {
        let watts = bat.avg_watts().map_or("-".into(), |w| format!("{w:.1} W"));
        let drain = bat.drain_pct().map_or("-".into(), |d| format!("-{d:.0}%"));
        let sleep_s = if bat.sleep_drain_pct >= 0.5 {
            format!(" · Sleep -{:.0}%", bat.sleep_drain_pct)
        } else {
            String::new()
        };
        out.push_str(&format!("Battery: {drain}{sleep_s} · Avg {watts}\n"));
    }

    let eff_rules = rules.with_session(session);
    let ignore_sys = eff_rules.ignored.contains("group:system");
    let shares = compute_battery_shares(&apps, &bat);
    let mut list: Vec<&AppMetrics> = apps
        .values()
        .filter(|a| {
            !eff_rules.ignored.contains(&a.id) && !(ignore_sys && a.kind == AppKind::System)
        })
        .collect();
    list.sort_by(|a, b| b.cpu_secs.total_cmp(&a.cpu_secs));

    for (resource, secs, user) in told_shortages(session, &valid_indices, &apps, &eff_rules) {
        let what = match resource {
            Resource::Memory => "Memory was nearly full",
            Resource::Disk => "Programs waited for the disk",
            Resource::GraphicsMemory => "Graphics memory was nearly full",
        };
        let who = user.map_or(String::new(), |u| format!(" · Most used by {}", scrub(&u)));
        out.push_str(&format!("{what} for {}{who}\n", fmt_duration(secs)));
    }

    out.push_str("\nTop apps (CPU % is of all cores combined):\n");
    for a in list.into_iter().take(20) {
        let tag = match a.kind {
            AppKind::OpenDeckPlugin => " [OpenDeck]",
            AppKind::OpenDeckHost => " [OpenDeck Host]",
            _ => "",
        };
        let bat_s = shares
            .get(&a.id)
            .map(|p| format!(" · ~{p:.0}% battery"))
            .unwrap_or_default();
        out.push_str(&format!(
            "- {}{tag}: avg {:.1}% CPU ({}) · peak {:.0}% · RAM {} (peak {}) · {} · {:.1} wake-ups/s{bat_s}{}\n",
            scrub(&a.name),
            a.cpu_avg_pct(active),
            fmt_duration(a.cpu_secs),
            a.cpu_peak_pct,
            fmt_bytes(a.ram_avg_bytes()),
            fmt_bytes(a.ram_peak_bytes),
            report_gpu(a, active),
            a.wakeups_per_sec(),
            report_marks(a),
        ));
    }

    let visible_spikes: Vec<&SpikeEvent> = spikes
        .iter()
        .filter(|sp| {
            !eff_rules.ignored.contains(&sp.app_id)
                && !(ignore_sys && sp.app_kind == AppKind::System)
        })
        .collect();

    if !visible_spikes.is_empty() {
        out.push_str(&format!("\nSpikes ({}):\n", visible_spikes.len()));
        for sp in visible_spikes.iter().rev().take(20) {
            out.push_str(&format!(
                "- [part #{}] {} {} {:.0}% ({}) for {:.0}s\n",
                sp.segment_idx + 1,
                scrub(&sp.app_name),
                sp.metric.to_uppercase(),
                sp.peak_value,
                sp.kind,
                sp.duration_secs
            ));
        }
    }
    out
}

/// Shortages worth telling: what, for how long, and the name of the largest user that isn't ignored
/// (None when nothing used it enough to be the reason).
pub fn told_shortages(
    session: &Session,
    parts: &[usize],
    apps: &BTreeMap<String, AppMetrics>,
    rules: &Rules,
) -> Vec<(Resource, f64, Option<String>)> {
    let recording = session.state == "recording";
    session
        .merged_shortages(parts)
        .into_iter()
        .filter(|(_, st)| st.is_notable(recording))
        .map(|(resource, st)| {
            let real = |id: &&String| st.is_real_user(resource, id);
            let user = st.users().into_iter().filter(real).find_map(|id| {
                let a = apps.get(id)?;
                let hidden = rules.ignored.contains(id)
                    || (a.kind == AppKind::System && rules.ignored.contains("group:system"));
                (!hidden).then(|| a.name.clone())
            });
            (resource, st.secs, user)
        })
        .collect()
}

/// 0% would look measured when the system doesn't let us read the app's graphics use.
fn report_gpu(a: &AppMetrics, active_secs: f64) -> String {
    let avg = a.gpu_avg_pct(active_secs);
    match (a.gpu_unreadable, a.gpu_secs > 0.0) {
        (true, false) => "GPU not available".into(),
        (true, true) => format!("GPU avg at least {avg:.1}%"),
        (false, _) => format!("GPU avg {avg:.1}%"),
    }
}

fn report_marks(a: &AppMetrics) -> String {
    let mut out = String::new();
    match a.cores_full() {
        0 => {}
        1 => out.push_str(" · 1 core full"),
        n => out.push_str(&format!(" · {n} cores full")),
    }
    if a.cores_full() > 0 {
        out.push_str(&format!(" for {}", fmt_duration(a.core_full_secs)));
    }
    if a.ram_growth_bytes > 0 {
        out.push_str(&format!(
            " · memory growing (+{} in {})",
            fmt_bytes(a.ram_growth_bytes),
            fmt_duration(a.ram_growth_secs)
        ));
    }
    if a.always_active() && a.active_is_new {
        out.push_str(" · always active (new)");
    } else if a.always_active() {
        out.push_str(" · always active");
    }
    out
}

fn scrub_case_insensitive(input: &str, redactions: &[(String, &str)]) -> String {
    let mut cur = input.to_string();
    for (needle, repl) in redactions {
        if needle.is_empty() {
            continue;
        }
        let needle_low = needle.to_lowercase();
        if needle_low.len() != needle.len() {
            // Non-ASCII case folding fallback: exact match.
            cur = cur.replace(needle.as_str(), repl);
            continue;
        }
        let mut out = String::with_capacity(cur.len());
        let mut i = 0;
        let bytes = cur.as_bytes();
        let n_bytes = needle_low.as_bytes();
        while i < bytes.len() {
            if i + n_bytes.len() <= bytes.len()
                && bytes[i..i + n_bytes.len()]
                    .iter()
                    .zip(n_bytes.iter())
                    .all(|(a, b)| a.to_ascii_lowercase() == *b)
            {
                out.push_str(repl);
                i += n_bytes.len();
            } else {
                let ch = cur[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
        }
        cur = out;
    }
    cur
}

pub fn fmt_duration(secs: f64) -> String {
    let s = secs.round() as u64;
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m {}s", s / 60, s % 60)
    } else {
        format!("{}h {}m", s / 3600, (s % 3600) / 60)
    }
}

pub fn fmt_bytes(bytes: u64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * MIB;
    if bytes as f64 >= GIB {
        format!("{:.1} GB", bytes as f64 / GIB)
    } else {
        format!("{:.0} MB", bytes as f64 / MIB)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::ResolvedApp;
    use crate::sensors::{BatteryReading, XeEngineCounter};

    /// A full look that found this one graphics client.
    fn drm_with(client: DrmClient) -> DrmUsage {
        DrmUsage {
            full_look: true,
            clients: BTreeMap::from([("gpu/1".to_string(), client)]),
            ..Default::default()
        }
    }

    fn make_proc(
        comm: &str,
        id: &str,
        name: &str,
        kind: AppKind,
        ticks: u64,
        rss: u64,
    ) -> ProcSample {
        ProcSample {
            comm: comm.into(),
            starttime: 100,
            app: ResolvedApp {
                id: id.into(),
                name: name.into(),
                icon: "".into(),
                kind,
            },
            cpu_ticks: ticks,
            rss_bytes: rss,
            wakeups: Some(ticks * 2),
            io: Some((0, 0)),
            drm: Some(drm_with(DrmClient::default())),
            fd_count: None,
            threads: vec![],
        }
    }

    fn make_snap(
        boottime: f64,
        total_ticks: u64,
        plasma_pid: Option<u32>,
        app_ticks: u64,
        rss: u64,
    ) -> SystemSnapshot {
        let mut procs = HashMap::new();
        procs.insert(
            (42, 100),
            make_proc(
                "weather",
                "opendeck:weather",
                "Weather",
                AppKind::OpenDeckPlugin,
                app_ticks,
                rss,
            ),
        );
        let live_keys = procs.keys().copied().collect();
        SystemSnapshot {
            boottime_secs: boottime,
            cpu_total_ticks: total_ticks,
            cpu_cores: 4,
            strain: None,
            plasma_pid,
            battery: BatteryReading::default(),
            live_keys,
            procs,
        }
    }

    fn empty_session(id: &str) -> Session {
        Session {
            id: id.into(),
            label: "".into(),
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
            session_focused: std::collections::BTreeSet::new(),
            session_ignored: std::collections::BTreeSet::new(),
            segments: vec![Segment::new(0, 1000, "start")],
        }
    }

    #[test]
    fn reports_spike_once_when_min_secs_reached_updates_live_and_closes_on_exit() {
        let rules = Rules {
            anomaly_cpu_pct: 4.5,
            spike_min_secs: 2.0,
            ..Default::default()
        };
        let mut eng = SessionEngine::new(empty_session("spike-live"), 100.0, BTreeMap::new());

        let mut bt = 100.0;
        let mut tot = 1000u64;
        let mut app = 10u64;
        let mut ts = 1000u64;
        eng.ingest(
            make_snap(bt, tot, Some(500), app, 10_000_000),
            ts,
            1.0,
            true,
            &rules,
        );
        for _ in 0..6 {
            bt += 1.0;
            tot += 400;
            app += 1;
            ts += 1;
            eng.ingest(
                make_snap(bt, tot, Some(500), app, 10_000_000),
                ts,
                1.0,
                true,
                &rules,
            );
        }

        // Tick 1 of spike (duration 1s < min_secs 2s): not reported yet
        bt += 1.0;
        tot += 400;
        app += 25; // 6.25%
        ts += 1;
        let r1 = eng.ingest(
            make_snap(bt, tot, Some(500), app, 10_000_000),
            ts,
            1.0,
            true,
            &rules,
        );
        assert!(r1.new_spikes.is_empty());
        assert!(eng.session.all_spikes().is_empty());

        // Tick 2 of spike (duration 2s == min_secs): reported ONCE right away!
        bt += 1.0;
        tot += 400;
        app += 30; // 7.5%
        ts += 1;
        let r2 = eng.ingest(
            make_snap(bt, tot, Some(500), app, 10_000_000),
            ts,
            1.0,
            true,
            &rules,
        );
        assert_eq!(r2.new_spikes.len(), 1);
        assert_eq!(eng.session.all_spikes().len(), 1);
        assert!((eng.session.all_spikes()[0].duration_secs - 2.0).abs() < 0.05);

        // Tick 3 of same spike (higher peak 12.5%): updates in place, no second spike!
        bt += 1.0;
        tot += 400;
        app += 50; // 12.5%
        ts += 1;
        let r3 = eng.ingest(
            make_snap(bt, tot, Some(500), app, 10_000_000),
            ts,
            1.0,
            true,
            &rules,
        );
        assert!(r3.new_spikes.is_empty());
        assert_eq!(eng.session.all_spikes().len(), 1);
        assert!((eng.session.all_spikes()[0].duration_secs - 3.0).abs() < 0.05);
        assert!(eng.session.all_spikes()[0].peak_value > 12.0);

        // App disappears: pending spike is closed cleanly without duplicating
        bt += 1.0;
        tot += 400;
        ts += 1;
        eng.ingest(
            SystemSnapshot {
                boottime_secs: bt,
                cpu_total_ticks: tot,
                cpu_cores: 4,
                strain: None,
                plasma_pid: Some(500),
                battery: BatteryReading::default(),
                live_keys: HashSet::new(),
                procs: HashMap::new(),
            },
            ts,
            1.0,
            true,
            &rules,
        );
        assert!(eng.pending_spikes.is_empty());
        assert_eq!(eng.session.all_spikes().len(), 1);
    }

    #[test]
    fn cut_segment_respects_min_secs_and_does_not_flush_subthreshold_spikes() {
        let rules = Rules {
            cpu_spike_pct: 20.0,
            spike_min_secs: 3.0,
            ..Default::default()
        };
        let mut eng = SessionEngine::new(empty_session("cut-min"), 100.0, BTreeMap::new());
        eng.ingest(
            make_snap(100.0, 1000, Some(500), 10, 10_000_000),
            1000,
            1.0,
            true,
            &rules,
        );
        // 1-second spike (below 3s min_secs)
        eng.ingest(
            make_snap(101.0, 1400, Some(500), 150, 10_000_000),
            1001,
            1.0,
            true,
            &rules,
        );
        // Sleep cut happens before min_secs reached
        eng.ingest(
            make_snap(700.0, 1400, Some(500), 150, 10_000_000),
            1600,
            1.0,
            true,
            &rules,
        );
        assert_eq!(eng.session.segments.len(), 2);
        assert!(eng.session.all_spikes().is_empty());
    }

    #[test]
    fn newly_spawned_process_counts_from_zero_ticks() {
        let rules = Rules::default();
        let mut eng = SessionEngine::new(empty_session("new-proc"), 100.0, BTreeMap::new());
        // Baseline at boottime 100.0s (= 10_000 ticks at 100 Hz)
        eng.ingest(
            make_snap(100.0, 10_000, Some(1), 50, 10_000_000),
            1000,
            1.0,
            true,
            &rules,
        );

        // Next tick at 101.0s: a brand new compiler process started at tick 10_010 (after 10_000)
        // and already burned 200 ticks out of 400 total CPU ticks (= 50% CPU)!
        let mut procs = HashMap::new();
        let mut burst = make_proc("rustc", "app:rustc", "Rustc", AppKind::App, 200, 50_000_000);
        burst.starttime = 10_010;
        procs.insert((77, 10_010), burst);
        let live_keys = procs.keys().copied().collect();
        eng.ingest(
            SystemSnapshot {
                boottime_secs: 101.0,
                cpu_total_ticks: 10_400,
                cpu_cores: 4,
                strain: None,
                plasma_pid: Some(1),
                battery: BatteryReading::default(),
                live_keys,
                procs,
            },
            1001,
            1.0,
            true,
            &rules,
        );
        let rustc = eng.session.segments[0].apps.get("app:rustc").unwrap();
        assert!(
            (rustc.cpu_peak_pct - 50.0).abs() < 0.5,
            "got {}",
            rustc.cpu_peak_pct
        );
        assert!((rustc.cpu_secs - 2.0).abs() < 0.05);
    }

    #[test]
    fn tracks_culprit_self_and_intel_xe_gpu_cycles_and_gtt() {
        let rules = Rules::default();
        let mut eng = SessionEngine::new(empty_session("xe-self"), 100.0, BTreeMap::new());

        let mut drm1 = DrmClient::default();
        drm1.xe_engines.insert(
            "rcs".into(),
            XeEngineCounter {
                cycles: 1_000_000,
                total_cycles: 10_000_000,
                capacity: 1,
            },
        );
        drm1.xe_engines.insert(
            "vcs".into(),
            XeEngineCounter {
                cycles: 500_000,
                total_cycles: 10_000_000,
                capacity: 2,
            },
        );

        let mut p1 = make_proc("video", "app:video", "Video", AppKind::App, 10, 100_000_000);
        p1.drm = Some(DrmUsage {
            gtt_bytes: 256 * 1024 * 1024,
            ..drm_with(drm1)
        });
        let c1 = make_proc(
            "culprit",
            "app:culprit",
            "Culprit",
            AppKind::App,
            5,
            4_000_000,
        );
        let mut procs1 = HashMap::new();
        procs1.insert((10, 100), p1);
        procs1.insert((11, 100), c1);
        eng.ingest(
            SystemSnapshot {
                boottime_secs: 50.0,
                cpu_total_ticks: 1000,
                cpu_cores: 4,
                strain: None,
                plasma_pid: None,
                battery: BatteryReading::default(),
                live_keys: procs1.keys().copied().collect(),
                procs: procs1,
            },
            1000,
            2.0,
            true,
            &rules,
        );

        // Second tick 2s later: rcs used 500_000 / 2_000_000 (25% of 2s = 0.5s);
        // vcs (capacity 2) used 800_000 / (2_000_000 * 2) = 20% of 2s = 0.4s.
        let mut drm2 = DrmClient::default();
        drm2.xe_engines.insert(
            "rcs".into(),
            XeEngineCounter {
                cycles: 1_500_000,
                total_cycles: 12_000_000,
                capacity: 1,
            },
        );
        drm2.xe_engines.insert(
            "vcs".into(),
            XeEngineCounter {
                cycles: 1_300_000,
                total_cycles: 12_000_000,
                capacity: 2,
            },
        );
        let mut p2 = make_proc("video", "app:video", "Video", AppKind::App, 20, 100_000_000);
        p2.drm = Some(DrmUsage {
            gtt_bytes: 384 * 1024 * 1024,
            ..drm_with(drm2)
        });
        let c2 = make_proc(
            "culprit",
            "app:culprit",
            "Culprit",
            AppKind::App,
            7,
            4_000_000,
        );
        let mut procs2 = HashMap::new();
        procs2.insert((10, 100), p2);
        procs2.insert((11, 100), c2);
        eng.ingest(
            SystemSnapshot {
                boottime_secs: 52.0,
                cpu_total_ticks: 1800,
                cpu_cores: 4,
                strain: None,
                plasma_pid: None,
                battery: BatteryReading::default(),
                live_keys: procs2.keys().copied().collect(),
                procs: procs2,
            },
            1002,
            2.0,
            true,
            &rules,
        );

        let video = eng.session.segments[0].apps.get("app:video").unwrap();
        assert!((video.gpu_engines.gfx_secs - 0.5).abs() < 0.01);
        assert!((video.gpu_engines.video_secs - 0.4).abs() < 0.01);
        assert!((video.gpu_peak_pct - 45.0).abs() < 0.5);
        assert_eq!(video.vram_peak_bytes, 0);
        assert_eq!(video.gtt_peak_bytes, 384 * 1024 * 1024);

        // Culprit itself is visible instead of hidden!
        assert!(eng.session.segments[0].apps.contains_key("app:culprit"));
    }

    #[test]
    fn unknown_drm_does_not_reset_counters_and_live_keys_prunes_between_full_scans() {
        let rules = Rules {
            ..Default::default()
        };
        let mut eng = SessionEngine::new(empty_session("drm-none"), 100.0, BTreeMap::new());

        // Tick 1: app has 10s of gfx_ns
        let mut p1 = make_proc("gpuapp", "app:gpu", "GPU App", AppKind::App, 10, 50_000_000);
        p1.drm = Some(drm_with(DrmClient {
            gfx_ns: 10_000_000_000,
            ..Default::default()
        }));
        let p_other = make_proc("temp", "app:temp", "Temp", AppKind::App, 1, 1_000_000);
        let mut procs1 = HashMap::new();
        procs1.insert((1, 100), p1);
        procs1.insert((2, 100), p_other);
        eng.ingest(
            SystemSnapshot {
                boottime_secs: 10.0,
                cpu_total_ticks: 1000,
                cpu_cores: 4,
                strain: None,
                plasma_pid: None,
                battery: BatteryReading::default(),
                live_keys: procs1.keys().copied().collect(),
                procs: procs1,
            },
            1000,
            1.0,
            true,
            &rules,
        );

        // Tick 2 (only focused apps): DRM is None (not read) and PID 2 exited (missing from live_keys)
        let mut p2 = make_proc("gpuapp", "app:gpu", "GPU App", AppKind::App, 11, 50_000_000);
        p2.drm = None;
        let mut procs2 = HashMap::new();
        procs2.insert((1, 100), p2);
        let mut live2 = HashSet::new();
        live2.insert((1, 100));
        eng.ingest(
            SystemSnapshot {
                boottime_secs: 11.0,
                cpu_total_ticks: 1400,
                cpu_cores: 4,
                strain: None,
                plasma_pid: None,
                battery: BatteryReading::default(),
                live_keys: live2,
                procs: procs2,
            },
            1001,
            1.0,
            false,
            &rules,
        );
        // PID 2 must be pruned from prev_procs even though is_full_scan == false!
        assert!(!eng.prev_procs.contains_key(&(2, 100)));

        // Tick 3: DRM read again, gfx_ns only grew by 100ms (not 10.1s!)
        let mut p3 = make_proc("gpuapp", "app:gpu", "GPU App", AppKind::App, 12, 50_000_000);
        p3.drm = Some(drm_with(DrmClient {
            gfx_ns: 10_100_000_000,
            ..Default::default()
        }));
        let mut procs3 = HashMap::new();
        procs3.insert((1, 100), p3);
        eng.ingest(
            SystemSnapshot {
                boottime_secs: 12.0,
                cpu_total_ticks: 1800,
                cpu_cores: 4,
                strain: None,
                plasma_pid: None,
                battery: BatteryReading::default(),
                live_keys: procs3.keys().copied().collect(),
                procs: procs3,
            },
            1002,
            1.0,
            true,
            &rules,
        );
        let app = eng.session.segments[0].apps.get("app:gpu").unwrap();
        assert!(
            app.gpu_peak_pct < 15.0,
            "must not fake 100% spike, got {}",
            app.gpu_peak_pct
        );
    }

    #[test]
    fn battery_excludes_sleep_drain_and_plugged_in_work_from_app_shares() {
        let rules = Rules::default();
        let mut eng = SessionEngine::new(empty_session("bat"), 100.0, BTreeMap::new());

        let snap_with = |bt: f64, tot: u64, heavy_t: u64, light_t: u64, cap: f64, disch: bool| {
            let mut procs = HashMap::new();
            procs.insert(
                (1, 100),
                make_proc(
                    "heavy",
                    "app:heavy",
                    "Heavy",
                    AppKind::App,
                    heavy_t,
                    10_000_000,
                ),
            );
            procs.insert(
                (2, 100),
                make_proc(
                    "light",
                    "app:light",
                    "Light",
                    AppKind::App,
                    light_t,
                    10_000_000,
                ),
            );
            SystemSnapshot {
                boottime_secs: bt,
                cpu_total_ticks: tot,
                cpu_cores: 4,
                strain: None,
                plasma_pid: None,
                battery: BatteryReading {
                    present: true,
                    capacity_pct: Some(cap),
                    watts: if disch { Some(12.0) } else { None },
                    discharging: disch,
                },
                live_keys: procs.keys().copied().collect(),
                procs,
            }
        };

        // Part 1: plugged in! Heavy burns 200 ticks while AC powered (must NOT count toward battery share).
        eng.ingest(
            snap_with(10.0, 1000, 0, 0, 100.0, false),
            1000,
            1.0,
            true,
            &rules,
        );
        eng.ingest(
            snap_with(11.0, 1400, 200, 0, 100.0, false),
            1001,
            1.0,
            true,
            &rules,
        );
        // Unplug & drain 100% -> 95% while Light does 50 ticks and Heavy does 0.
        eng.ingest(
            snap_with(12.0, 1800, 200, 50, 95.0, true),
            1002,
            1.0,
            true,
            &rules,
        );

        // Sleep: battery drops 95% -> 85% while suspended (10% sleep drain).
        eng.ingest(
            snap_with(1000.0, 1800, 200, 50, 85.0, true),
            2000,
            1.0,
            true,
            &rules,
        );
        // Part 2: wake up and drain 85% -> 82% (3% active drain) with Light doing 50 ticks.
        eng.ingest(
            snap_with(1001.0, 2200, 200, 100, 82.0, true),
            2001,
            1.0,
            true,
            &rules,
        );

        let bat = eng.session.merged_battery();
        assert!(
            (bat.drain_pct().unwrap() - 8.0).abs() < 0.1,
            "active drain should be 5+3=8%, got {:?}",
            bat.drain_pct()
        );
        assert!(
            (bat.sleep_drain_pct - 10.0).abs() < 0.1,
            "sleep drain should be 10%, got {}",
            bat.sleep_drain_pct
        );

        let shares = compute_battery_shares(&eng.session.merged_apps(), &bat);
        assert!(
            !shares.contains_key("app:heavy"),
            "plugged-in work must not get battery share"
        );
        assert!((shares["app:light"] - 100.0).abs() < 0.5);
    }

    #[test]
    fn report_redacts_username_and_hostname_and_filters_ignored_system() {
        let mut s = empty_session("rep-1");
        s.label = "Check alice-desktop in /home/alice/work".into();
        let mut a = AppMetrics::new(
            "app:alice-desktop".into(),
            "Alice-desktop".into(),
            "".into(),
            AppKind::App,
        );
        a.samples = 5;
        a.present_secs = 10.0;
        a.cpu_secs = 2.0;
        s.segments[0].apps.insert(a.id.clone(), a);

        let mut sys = AppMetrics::new(
            "sys:bg".into(),
            "BgDaemon".into(),
            "".into(),
            AppKind::System,
        );
        sys.samples = 5;
        sys.present_secs = 10.0;
        sys.cpu_secs = 1.0;
        s.segments[0].apps.insert(sys.id.clone(), sys);
        s.segments[0].spikes.push(SpikeEvent {
            ts: 1001,
            segment_idx: 0,
            app_id: "sys:bg".into(),
            app_name: "BgDaemon".into(),
            app_kind: AppKind::System,
            metric: "cpu".into(),
            kind: "heavy".into(),
            peak_value: 40.0,
            baseline_value: 1.0,
            duration_secs: 4.0,
        });

        let mut rules = Rules::default();
        rules.ignored.insert("group:system".into());
        let txt = format_report_with_redactions(
            &s,
            &rules,
            None,
            &Redactions::new(Some("alice"), Some("alice-desktop"), Some("/home/alice")),
        );
        assert!(
            !txt.to_lowercase().contains("alice"),
            "leaked username/host:\n{txt}"
        );
        assert!(txt.contains("<host>"));
        assert!(
            !txt.contains("BgDaemon"),
            "ignored group:system leaked:\n{txt}"
        );
    }

    #[test]
    fn compares_two_sessions_and_builds_trends() {
        let mut s1 = Session {
            id: "old".into(),
            label: "v1".into(),
            keep: true,
            state: "stopped".into(),
            persistent: true,
            inhibit_sleep: false,
            start_ts: 1000,
            end_ts: 4600,
            until_ts: 0,
            has_battery: true,
            imported: false,
            cpu_threads: 0,
            session_focused: std::collections::BTreeSet::new(),
            session_ignored: std::collections::BTreeSet::new(),
            segments: vec![Segment::new(0, 1000, "start")],
        };
        s1.segments[0].active_secs = 3600.0;
        let mut a1 = AppMetrics::new(
            "app:notesapp".into(),
            "Notes App".into(),
            "accessories-text-editor".into(),
            AppKind::App,
        );
        a1.samples = 1800;
        a1.present_secs = 3600.0;
        a1.cpu_secs = 20.0;
        a1.cpu_sum_pct_secs = 3600.0;
        a1.ram_peak_bytes = 40 * 1024 * 1024;
        a1.wakeups_total = 3600;
        s1.segments[0].apps.insert(a1.id.clone(), a1);

        let mut s2 = s1.clone();
        s2.id = "new".into();
        s2.label = "v2".into();
        let a2 = s2.segments[0].apps.get_mut("app:notesapp").unwrap();
        a2.cpu_secs = 10.0;
        a2.ram_peak_bytes = 30 * 1024 * 1024;

        let diff = compare_sessions_multi(&s1, &[&s2]);
        let row = &diff.get("apps").and_then(Value::as_arr).unwrap()[0];
        assert_eq!(
            row.get("cpu_change_pct").and_then(Value::as_f64),
            Some(-50.0)
        );
        assert_eq!(
            row.get("ram_delta_bytes").and_then(Value::as_i64),
            Some(-10 * 1024 * 1024)
        );
        let mut s3 = s2.clone();
        s3.id = "v3".into();
        let diff3 = compare_sessions_multi(&s1, &[&s2, &s3]);
        assert_eq!(
            diff3.get("targets").and_then(Value::as_arr).unwrap().len(),
            2
        );

        let mut rules = Rules::default();
        rules.pinned.insert("app:notesapp".into());
        let pts = build_trend_points(&s2, &rules);
        assert_eq!(pts.len(), 1);
        assert_eq!(pts[0].cpu_secs_per_hour, 10.0);

        // A pinned System is one line in trends, and a service pinned by itself has its own; ignoring System leaves out both.
        let mut sys = AppMetrics::new(
            "sys:indexer".into(),
            "Indexer".into(),
            "".into(),
            AppKind::System,
        );
        sys.samples = 100;
        sys.present_secs = 3600.0;
        sys.cpu_secs = 15.0;
        let mut audio = sys.clone();
        audio.id = "sys:audio".into();
        audio.name = "Audio".into();
        audio.cpu_secs = 5.0;
        s2.segments[0].apps.insert(sys.id.clone(), sys);
        s2.segments[0].apps.insert(audio.id.clone(), audio);

        let mut pin_sys = Rules::default();
        pin_sys.pinned.insert("group:system".into());
        let sys_pts = build_trend_points(&s2, &pin_sys);
        assert_eq!(sys_pts.len(), 1);
        assert_eq!(
            (sys_pts[0].app_id.as_str(), sys_pts[0].app_name.as_str()),
            ("group:system", "System")
        );
        assert_eq!(sys_pts[0].cpu_secs_per_hour, 20.0);
        pin_sys.pinned.insert("sys:audio".into());
        let ids: Vec<_> = build_trend_points(&s2, &pin_sys)
            .into_iter()
            .map(|p| p.app_id)
            .collect();
        assert_eq!(ids, ["sys:audio", "group:system"]);

        let mut ign_sys = Rules::default();
        ign_sys.pinned.insert("sys:indexer".into());
        ign_sys.ignored.insert("group:system".into());
        assert!(build_trend_points(&s2, &ign_sys).is_empty());

        // Session-only Focus & Ignore merge cleanly without mutating persistent Rules.
        let mut sess = empty_session("sess-rules");
        assert!(sess.apply_rule("session-ignore", "app:notesapp"));
        assert!(sess.apply_rule("session-focus", "app:notesapp"));
        assert!(sess.apply_rule("session-focus", "app:noisy"));
        assert!(sess.apply_rule("session-ignore", "app:noisy"));
        assert!(!sess.apply_rule("focus", "app:x"));
        let sess = Session::from_json(&sess.to_json()).unwrap();
        let base_rules = Rules::default();
        let eff = base_rules.with_session(&sess);
        assert!(eff.focused.contains("app:notesapp"));
        assert!(eff.ignored.contains("app:noisy"));
        assert_eq!((eff.focused.len(), eff.ignored.len()), (1, 1));
        assert!(base_rules.focused.is_empty());
        assert!(base_rules.ignored.is_empty());
    }
}
