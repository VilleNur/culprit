//! Core data models for Culprit sessions, segments, app metrics, spikes, rules, and trends.

use std::collections::{BTreeMap, BTreeSet};

use crate::json::{Value, obj};
use crate::sensors::WAKEUPS_SECS;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppKind {
    App,
    OpenDeckPlugin,
    OpenDeckHost,
    System,
}

impl AppKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            AppKind::App => "app",
            AppKind::OpenDeckPlugin => "opendeck_plugin",
            AppKind::OpenDeckHost => "opendeck_host",
            AppKind::System => "system",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "opendeck_plugin" => AppKind::OpenDeckPlugin,
            "opendeck_host" => AppKind::OpenDeckHost,
            "system" => AppKind::System,
            _ => AppKind::App,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThreadStat {
    pub name: String,
    pub cpu_pct: f64,
    pub cpu_secs: f64,
}

impl ThreadStat {
    pub fn to_json(&self) -> Value {
        obj([
            ("name", Value::Str(self.name.clone())),
            ("cpu_pct", Value::Num(round2(self.cpu_pct))),
            ("cpu_secs", Value::Num(round2(self.cpu_secs))),
        ])
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            name: v.get("name")?.as_str()?.to_string(),
            cpu_pct: v.get("cpu_pct").and_then(Value::as_f64).unwrap_or(0.0),
            cpu_secs: v.get("cpu_secs").and_then(Value::as_f64).unwrap_or(0.0),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuEngines {
    pub gfx_secs: f64,
    /// Combined hardware video engine time (decode + encode; RX 7000 reports decode under enc/unified).
    pub video_secs: f64,
}

impl GpuEngines {
    pub fn add(&mut self, other: &GpuEngines) {
        self.gfx_secs += other.gfx_secs;
        self.video_secs += other.video_secs;
    }

    pub fn to_json(&self) -> Value {
        obj([
            ("gfx_secs", Value::Num(round3(self.gfx_secs))),
            ("video_secs", Value::Num(round3(self.video_secs))),
        ])
    }

    pub fn from_json(v: &Value) -> Self {
        let legacy_dec = v.get("dec_secs").and_then(Value::as_f64).unwrap_or(0.0);
        let legacy_enc = v.get("enc_secs").and_then(Value::as_f64).unwrap_or(0.0);
        Self {
            gfx_secs: v.get("gfx_secs").and_then(Value::as_f64).unwrap_or(0.0),
            video_secs: v
                .get("video_secs")
                .and_then(Value::as_f64)
                .unwrap_or(legacy_dec + legacy_enc),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AppMetrics {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub kind: AppKind,
    pub samples: u64,
    pub focused_samples: u64,
    /// Total active wall time during which this app was present (seconds).
    pub present_secs: f64,
    /// Total CPU time consumed (core-seconds).
    pub cpu_secs: f64,
    pub cpu_sum_pct_secs: f64,
    pub cpu_peak_pct: f64,
    pub cpu_last_pct: f64,
    /// Memory (bytes).
    pub ram_first_bytes: u64,
    pub ram_last_bytes: u64,
    pub ram_sum_byte_secs: f64,
    pub ram_peak_bytes: u64,
    /// GPU engine seconds & % (per-app DRM fdinfo).
    pub gpu_secs: f64,
    pub gpu_sum_pct_secs: f64,
    pub gpu_peak_pct: f64,
    pub gpu_last_pct: f64,
    pub gpu_engines: GpuEngines,
    /// The system hides the graphics use of at least one of the app's processes, so the numbers
    /// above are too small or missing.
    pub gpu_unreadable: bool,
    /// Dedicated GPU VRAM (0 on integrated GPUs).
    pub vram_last_bytes: u64,
    pub vram_peak_bytes: u64,
    /// Shared graphics memory (GTT / system-backed DRM buffers, used on iGPUs).
    pub gtt_last_bytes: u64,
    pub gtt_peak_bytes: u64,
    /// Context switches of all threads, and disk I/O.
    pub wakeups_total: u64,
    pub io_read_bytes: u64,
    pub io_write_bytes: u64,
    /// Energy weight accumulated strictly while running on laptop battery.
    pub on_battery_energy_weight: f64,
    /// Focused-only extra diagnostics.
    pub fd_first: Option<u32>,
    pub fd_last: Option<u32>,
    pub fd_peak: Option<u32>,
    pub proc_last: u32,
    pub proc_peak: u32,
    pub child_names: Vec<String>,
    pub top_threads: Vec<ThreadStat>,
    pub spike_count: u32,
    /// Time in which the app used the processor at least a little (`BUSY_SHARE` of a core).
    pub busy_secs: f64,
    /// Time with a thread that filled a whole core, the same multiplied by the number of such
    /// threads, and the longest such time without a break.
    pub core_full_secs: f64,
    pub core_full_thread_secs: f64,
    pub core_full_longest_secs: f64,
    /// Memory growth still going on at the end, and how long it has gone on. 0 when there is none.
    pub ram_growth_bytes: u64,
    pub ram_growth_secs: f64,
    /// It has been called always active, so it takes more rest to lose the mark than to avoid it.
    pub was_always_active: bool,
    /// It wasn't called always active in an earlier part, so it takes a clear rise to get the mark.
    pub was_calm: bool,
    /// Always active now, but never in the earlier sessions on this computer.
    pub active_is_new: bool,
}

/// Using less than this share of one core counts as resting.
pub const BUSY_SHARE: f64 = 0.01;
/// An app is called always active when it is seen for this long and either rests less than a
/// tenth of the time or wakes the processor this many times a second.
pub const ALWAYS_ACTIVE_MIN_SECS: f64 = 60.0;
/// (share of the time, wake-ups a second) to get the mark, and to keep it. An app right at a single
/// limit would get and lose it all the time, or have it in only one of two equal parts.
const ALWAYS_ACTIVE: (f64, f64) = (0.9, 250.0);
const NEWLY_ALWAYS_ACTIVE: (f64, f64) = (0.95, 300.0);
const STILL_ALWAYS_ACTIVE: (f64, f64) = (0.8, 200.0);
/// A shorter time with a full core is normal when something starts or opens.
const CORE_FULL_MIN_SECS: f64 = 10.0;

/// Rough energy use, in seconds of one core. A wake-up costs about 30 µs of one.
pub fn energy_weight(cpu_secs: f64, gpu_secs: f64, wakeups: u64) -> f64 {
    cpu_secs + gpu_secs * 1.6 + wakeups as f64 * 0.000_03
}

impl AppMetrics {
    pub fn new(id: String, name: String, icon: String, kind: AppKind) -> Self {
        Self {
            id,
            name,
            icon,
            kind,
            samples: 0,
            focused_samples: 0,
            present_secs: 0.0,
            cpu_secs: 0.0,
            cpu_sum_pct_secs: 0.0,
            cpu_peak_pct: 0.0,
            cpu_last_pct: 0.0,
            ram_first_bytes: 0,
            ram_last_bytes: 0,
            ram_sum_byte_secs: 0.0,
            ram_peak_bytes: 0,
            gpu_secs: 0.0,
            gpu_sum_pct_secs: 0.0,
            gpu_peak_pct: 0.0,
            gpu_last_pct: 0.0,
            gpu_engines: GpuEngines::default(),
            gpu_unreadable: false,
            vram_last_bytes: 0,
            vram_peak_bytes: 0,
            gtt_last_bytes: 0,
            gtt_peak_bytes: 0,
            wakeups_total: 0,
            io_read_bytes: 0,
            io_write_bytes: 0,
            on_battery_energy_weight: 0.0,
            fd_first: None,
            fd_last: None,
            fd_peak: None,
            proc_last: 0,
            proc_peak: 0,
            child_names: Vec::new(),
            top_threads: Vec::new(),
            spike_count: 0,
            busy_secs: 0.0,
            core_full_secs: 0.0,
            core_full_thread_secs: 0.0,
            core_full_longest_secs: 0.0,
            ram_growth_bytes: 0,
            ram_growth_secs: 0.0,
            was_always_active: false,
            was_calm: false,
            active_is_new: false,
        }
    }

    pub fn cpu_avg_pct(&self, session_active_secs: f64) -> f64 {
        let denom = session_active_secs.max(self.present_secs).max(0.001);
        self.cpu_sum_pct_secs / denom
    }

    pub fn gpu_avg_pct(&self, session_active_secs: f64) -> f64 {
        let denom = session_active_secs.max(self.present_secs).max(0.001);
        self.gpu_sum_pct_secs / denom
    }

    pub fn ram_avg_bytes(&self) -> u64 {
        if self.present_secs <= 0.0 {
            self.ram_last_bytes
        } else {
            (self.ram_sum_byte_secs / self.present_secs) as u64
        }
    }

    pub fn ram_delta_bytes(&self) -> i64 {
        self.ram_last_bytes as i64 - self.ram_first_bytes as i64
    }

    pub fn wakeups_per_sec(&self) -> f64 {
        if self.present_secs <= 0.0 {
            0.0
        } else {
            self.wakeups_total as f64 / self.present_secs
        }
    }

    /// Hardly ever lets the processor rest, which matters most on battery.
    pub fn always_active(&self) -> bool {
        let (busy, wakeups) = if self.was_always_active {
            STILL_ALWAYS_ACTIVE
        } else if self.was_calm {
            NEWLY_ALWAYS_ACTIVE
        } else {
            ALWAYS_ACTIVE
        };
        // The last wake-ups may not be counted yet. That alone mustn't take the mark away.
        let uncounted = if self.was_always_active {
            WAKEUPS_SECS
        } else {
            0.0
        };
        let counted_secs = self.present_secs - uncounted;
        self.present_secs >= ALWAYS_ACTIVE_MIN_SECS
            && (self.busy_secs >= self.present_secs * busy
                || self.wakeups_total as f64 >= wakeups * counted_secs)
    }

    /// Go on from an earlier part of the session, so that the same behaviour gets the same mark.
    pub fn remember_mark(&mut self, before: &Self) {
        if before.present_secs >= ALWAYS_ACTIVE_MIN_SECS {
            self.was_always_active = before.always_active();
            self.was_calm = !self.was_always_active;
        } else {
            self.was_always_active = before.was_always_active;
            self.was_calm = before.was_calm;
        }
    }

    /// How many cores were full at once on average while any was. 0 if none was for long enough.
    pub fn cores_full(&self) -> u32 {
        if self.core_full_longest_secs < CORE_FULL_MIN_SECS {
            return 0;
        }
        (self.core_full_thread_secs / self.core_full_secs.max(0.1))
            .round()
            .max(1.0) as u32
    }

    pub fn merge_from(&mut self, other: &AppMetrics) {
        if self.samples == 0 {
            self.ram_first_bytes = other.ram_first_bytes;
            self.fd_first = other.fd_first;
        }
        self.samples += other.samples;
        self.focused_samples += other.focused_samples;
        self.present_secs += other.present_secs;
        self.cpu_secs += other.cpu_secs;
        self.cpu_sum_pct_secs += other.cpu_sum_pct_secs;
        if other.cpu_peak_pct > self.cpu_peak_pct {
            self.cpu_peak_pct = other.cpu_peak_pct;
        }
        self.cpu_last_pct = other.cpu_last_pct;
        self.ram_last_bytes = other.ram_last_bytes;
        self.ram_sum_byte_secs += other.ram_sum_byte_secs;
        if other.ram_peak_bytes > self.ram_peak_bytes {
            self.ram_peak_bytes = other.ram_peak_bytes;
        }
        self.gpu_secs += other.gpu_secs;
        self.gpu_sum_pct_secs += other.gpu_sum_pct_secs;
        if other.gpu_peak_pct > self.gpu_peak_pct {
            self.gpu_peak_pct = other.gpu_peak_pct;
        }
        self.gpu_last_pct = other.gpu_last_pct;
        self.gpu_engines.add(&other.gpu_engines);
        self.gpu_unreadable = other.gpu_unreadable;
        self.vram_last_bytes = other.vram_last_bytes;
        if other.vram_peak_bytes > self.vram_peak_bytes {
            self.vram_peak_bytes = other.vram_peak_bytes;
        }
        self.gtt_last_bytes = other.gtt_last_bytes;
        if other.gtt_peak_bytes > self.gtt_peak_bytes {
            self.gtt_peak_bytes = other.gtt_peak_bytes;
        }
        self.wakeups_total += other.wakeups_total;
        self.io_read_bytes += other.io_read_bytes;
        self.io_write_bytes += other.io_write_bytes;
        self.on_battery_energy_weight += other.on_battery_energy_weight;
        if other.fd_last.is_some() {
            self.fd_last = other.fd_last;
        }
        if let Some(p) = other.fd_peak {
            self.fd_peak = Some(self.fd_peak.map_or(p, |cur| cur.max(p)));
        }
        self.proc_last = other.proc_last;
        self.proc_peak = self.proc_peak.max(other.proc_peak);
        if !other.child_names.is_empty() {
            self.child_names = other.child_names.clone();
        }
        if !other.top_threads.is_empty() {
            self.top_threads = other.top_threads.clone();
        }
        self.spike_count += other.spike_count;
        self.busy_secs += other.busy_secs;
        self.core_full_secs += other.core_full_secs;
        self.core_full_thread_secs += other.core_full_thread_secs;
        self.core_full_longest_secs = self
            .core_full_longest_secs
            .max(other.core_full_longest_secs);
        self.ram_growth_bytes = other.ram_growth_bytes;
        self.ram_growth_secs = other.ram_growth_secs;
        self.was_always_active |= other.was_always_active;
        self.was_calm |= other.was_calm;
        self.active_is_new |= other.active_is_new;
    }

    pub fn to_json(&self, session_active_secs: f64, battery_share_pct: Option<f64>) -> Value {
        let mut map = BTreeMap::new();
        map.insert("id".into(), Value::Str(self.id.clone()));
        map.insert("name".into(), Value::Str(self.name.clone()));
        map.insert("icon".into(), Value::Str(self.icon.clone()));
        map.insert("kind".into(), Value::Str(self.kind.as_str().into()));
        map.insert("samples".into(), Value::Num(self.samples as f64));
        map.insert(
            "focused_samples".into(),
            Value::Num(self.focused_samples as f64),
        );
        map.insert("present_secs".into(), Value::Num(round2(self.present_secs)));
        map.insert("cpu_secs".into(), Value::Num(round2(self.cpu_secs)));
        map.insert(
            "cpu_sum_pct_secs".into(),
            Value::Num(round2(self.cpu_sum_pct_secs)),
        );
        map.insert(
            "cpu_avg_pct".into(),
            Value::Num(round2(self.cpu_avg_pct(session_active_secs))),
        );
        map.insert("cpu_peak_pct".into(), Value::Num(round2(self.cpu_peak_pct)));
        map.insert("cpu_last_pct".into(), Value::Num(round2(self.cpu_last_pct)));
        map.insert(
            "ram_first_bytes".into(),
            Value::Num(self.ram_first_bytes as f64),
        );
        map.insert(
            "ram_last_bytes".into(),
            Value::Num(self.ram_last_bytes as f64),
        );
        map.insert(
            "ram_avg_bytes".into(),
            Value::Num(self.ram_avg_bytes() as f64),
        );
        map.insert(
            "ram_sum_byte_secs".into(),
            Value::Num(self.ram_sum_byte_secs.round()),
        );
        map.insert(
            "ram_peak_bytes".into(),
            Value::Num(self.ram_peak_bytes as f64),
        );
        map.insert(
            "ram_delta_bytes".into(),
            Value::Num(self.ram_delta_bytes() as f64),
        );
        map.insert("gpu_secs".into(), Value::Num(round3(self.gpu_secs)));
        map.insert(
            "gpu_sum_pct_secs".into(),
            Value::Num(round2(self.gpu_sum_pct_secs)),
        );
        map.insert(
            "gpu_avg_pct".into(),
            Value::Num(round2(self.gpu_avg_pct(session_active_secs))),
        );
        map.insert("gpu_peak_pct".into(), Value::Num(round2(self.gpu_peak_pct)));
        map.insert("gpu_last_pct".into(), Value::Num(round2(self.gpu_last_pct)));
        map.insert("gpu_engines".into(), self.gpu_engines.to_json());
        map.insert(
            "vram_last_bytes".into(),
            Value::Num(self.vram_last_bytes as f64),
        );
        map.insert(
            "vram_peak_bytes".into(),
            Value::Num(self.vram_peak_bytes as f64),
        );
        map.insert(
            "gtt_last_bytes".into(),
            Value::Num(self.gtt_last_bytes as f64),
        );
        map.insert(
            "gtt_peak_bytes".into(),
            Value::Num(self.gtt_peak_bytes as f64),
        );
        map.insert(
            "wakeups_total".into(),
            Value::Num(self.wakeups_total as f64),
        );
        map.insert(
            "wakeups_per_sec".into(),
            Value::Num(round2(self.wakeups_per_sec())),
        );
        map.insert(
            "io_read_bytes".into(),
            Value::Num(self.io_read_bytes as f64),
        );
        map.insert(
            "io_write_bytes".into(),
            Value::Num(self.io_write_bytes as f64),
        );
        map.insert(
            "on_battery_energy_weight".into(),
            Value::Num(round3(self.on_battery_energy_weight)),
        );
        map.insert(
            "fd_first".into(),
            self.fd_first.map_or(Value::Null, |v| Value::Num(v as f64)),
        );
        map.insert(
            "fd_last".into(),
            self.fd_last.map_or(Value::Null, |v| Value::Num(v as f64)),
        );
        map.insert(
            "fd_peak".into(),
            self.fd_peak.map_or(Value::Null, |v| Value::Num(v as f64)),
        );
        map.insert("proc_last".into(), Value::Num(self.proc_last as f64));
        map.insert("proc_peak".into(), Value::Num(self.proc_peak as f64));
        map.insert(
            "child_names".into(),
            Value::Arr(self.child_names.iter().cloned().map(Value::Str).collect()),
        );
        map.insert(
            "top_threads".into(),
            Value::Arr(self.top_threads.iter().map(ThreadStat::to_json).collect()),
        );
        map.insert("spike_count".into(), Value::Num(self.spike_count as f64));
        for (key, v) in [
            ("busy_secs", self.busy_secs),
            ("core_full_secs", self.core_full_secs),
            ("core_full_thread_secs", self.core_full_thread_secs),
            ("core_full_longest_secs", self.core_full_longest_secs),
            ("ram_growth_bytes", self.ram_growth_bytes as f64),
            ("ram_growth_secs", self.ram_growth_secs),
            ("cores_full", f64::from(self.cores_full())),
            (
                "energy_weight",
                energy_weight(self.cpu_secs, self.gpu_secs, self.wakeups_total),
            ),
        ] {
            map.insert(key.into(), Value::Num(round2(v)));
        }
        map.insert("always_active".into(), Value::Bool(self.always_active()));
        map.insert(
            "active_is_new".into(),
            Value::Bool(self.always_active() && self.active_is_new),
        );
        map.insert("was_calm".into(), Value::Bool(self.was_calm));
        map.insert("gpu_unreadable".into(), Value::Bool(self.gpu_unreadable));
        map.insert("wakeups_all_threads".into(), Value::Bool(true));
        if let Some(share) = battery_share_pct {
            map.insert("battery_impact_pct".into(), Value::Num(round1(share)));
        }
        Value::Obj(map)
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        let id = v.get("id")?.as_str()?.to_string();
        let name = v
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(&id)
            .to_string();
        let icon = v
            .get("icon")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let kind = v
            .get("kind")
            .and_then(Value::as_str)
            .map(AppKind::from_str)
            .unwrap_or(AppKind::App);
        let child_names = v
            .get("child_names")
            .and_then(Value::as_arr)
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let top_threads = v
            .get("top_threads")
            .and_then(Value::as_arr)
            .map(|a| a.iter().filter_map(ThreadStat::from_json).collect())
            .unwrap_or_default();
        let num = |key: &str| v.get(key).and_then(Value::as_f64).unwrap_or(0.0);
        let flag = |key: &str| v.get(key).and_then(Value::as_bool).unwrap_or(false);
        Some(Self {
            id,
            name,
            icon,
            kind,
            samples: v.get("samples").and_then(Value::as_u64).unwrap_or(0),
            focused_samples: v
                .get("focused_samples")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            present_secs: v.get("present_secs").and_then(Value::as_f64).unwrap_or(0.0),
            cpu_secs: v.get("cpu_secs").and_then(Value::as_f64).unwrap_or(0.0),
            cpu_sum_pct_secs: v
                .get("cpu_sum_pct_secs")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            cpu_peak_pct: v.get("cpu_peak_pct").and_then(Value::as_f64).unwrap_or(0.0),
            cpu_last_pct: v.get("cpu_last_pct").and_then(Value::as_f64).unwrap_or(0.0),
            ram_first_bytes: v
                .get("ram_first_bytes")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            ram_last_bytes: v.get("ram_last_bytes").and_then(Value::as_u64).unwrap_or(0),
            ram_sum_byte_secs: v
                .get("ram_sum_byte_secs")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            ram_peak_bytes: v.get("ram_peak_bytes").and_then(Value::as_u64).unwrap_or(0),
            gpu_secs: v.get("gpu_secs").and_then(Value::as_f64).unwrap_or(0.0),
            gpu_sum_pct_secs: v
                .get("gpu_sum_pct_secs")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            gpu_peak_pct: v.get("gpu_peak_pct").and_then(Value::as_f64).unwrap_or(0.0),
            gpu_last_pct: v.get("gpu_last_pct").and_then(Value::as_f64).unwrap_or(0.0),
            gpu_engines: v
                .get("gpu_engines")
                .map(GpuEngines::from_json)
                .unwrap_or_default(),
            gpu_unreadable: flag("gpu_unreadable"),
            vram_last_bytes: v
                .get("vram_last_bytes")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            vram_peak_bytes: v
                .get("vram_peak_bytes")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            gtt_last_bytes: v.get("gtt_last_bytes").and_then(Value::as_u64).unwrap_or(0),
            gtt_peak_bytes: v.get("gtt_peak_bytes").and_then(Value::as_u64).unwrap_or(0),
            wakeups_total: all_threads(v, "wakeups_total") as u64,
            io_read_bytes: v.get("io_read_bytes").and_then(Value::as_u64).unwrap_or(0),
            io_write_bytes: v.get("io_write_bytes").and_then(Value::as_u64).unwrap_or(0),
            on_battery_energy_weight: v
                .get("on_battery_energy_weight")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            fd_first: v.get("fd_first").and_then(Value::as_u64).map(|x| x as u32),
            fd_last: v.get("fd_last").and_then(Value::as_u64).map(|x| x as u32),
            fd_peak: v.get("fd_peak").and_then(Value::as_u64).map(|x| x as u32),
            proc_last: v.get("proc_last").and_then(Value::as_u64).unwrap_or(0) as u32,
            proc_peak: v.get("proc_peak").and_then(Value::as_u64).unwrap_or(0) as u32,
            child_names,
            top_threads,
            spike_count: v.get("spike_count").and_then(Value::as_u64).unwrap_or(0) as u32,
            busy_secs: num("busy_secs"),
            core_full_secs: num("core_full_secs"),
            core_full_thread_secs: num("core_full_thread_secs"),
            core_full_longest_secs: num("core_full_longest_secs"),
            ram_growth_bytes: num("ram_growth_bytes") as u64,
            ram_growth_secs: num("ram_growth_secs"),
            was_always_active: flag("always_active"),
            was_calm: flag("was_calm"),
            active_is_new: flag("active_is_new"),
        })
    }
}

/// A number of wake-ups. The first versions counted only the main thread of each process, which
/// can't be compared with all threads, so those are left out.
fn all_threads(v: &Value, key: &str) -> f64 {
    match v.get("wakeups_all_threads").and_then(Value::as_bool) {
        Some(true) => v.get(key).and_then(Value::as_f64).unwrap_or(0.0),
        _ => 0.0,
    }
}

/// What the whole computer can run short of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Resource {
    Memory,
    Disk,
    GraphicsMemory,
}

impl Resource {
    pub const ALL: [Self; 3] = [Self::Memory, Self::Disk, Self::GraphicsMemory];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Memory => "memory",
            Self::Disk => "disk",
            Self::GraphicsMemory => "graphics_memory",
        }
    }
}

/// Time in which the computer was short of something, and who used it then.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shortage {
    pub secs: f64,
    /// Still going on at the latest reading.
    pub now: bool,
    /// Use during the shortage by app id, for finding the largest.
    pub used_by: BTreeMap<String, f64>,
}

impl Shortage {
    /// The shortage has lasted long enough to be worth telling.
    pub fn is_notable(&self, recording: bool) -> bool {
        self.secs >= 30.0 || (recording && self.now && self.secs >= 5.0)
    }

    pub fn merge_from(&mut self, other: &Self) {
        self.secs += other.secs;
        self.now = other.now;
        for (id, n) in &other.used_by {
            *self.used_by.entry(id.clone()).or_default() += n;
        }
    }

    /// Used enough to have caused it. Something always uses the memory, but the largest user of the
    /// disk may have read next to nothing while the programs waited for something else.
    pub fn is_real_user(&self, resource: Resource, id: &str) -> bool {
        const DISK_BYTES_PER_SEC: f64 = 1024.0 * 1024.0;
        resource != Resource::Disk
            || self.used_by.get(id).copied().unwrap_or(0.0) >= self.secs * DISK_BYTES_PER_SEC
    }

    /// App ids, the largest user first.
    pub fn users(&self) -> Vec<&String> {
        let mut ids: Vec<_> = self.used_by.iter().filter(|(_, n)| **n > 0.0).collect();
        ids.sort_by(|a, b| b.1.total_cmp(a.1));
        ids.into_iter().map(|(id, _)| id).collect()
    }

    fn to_json(&self) -> Value {
        let top = self.users().into_iter().take(10);
        obj([
            ("secs", Value::Num(round1(self.secs))),
            ("now", Value::Bool(self.now)),
            (
                "used_by",
                Value::Obj(
                    top.map(|id| (id.clone(), Value::Num(self.used_by[id].round())))
                        .collect(),
                ),
            ),
        ])
    }

    fn from_json(v: &Value) -> Self {
        Self {
            secs: v.get("secs").and_then(Value::as_f64).unwrap_or(0.0),
            now: v.get("now").and_then(Value::as_bool).unwrap_or(false),
            used_by: v
                .get("used_by")
                .and_then(Value::as_obj)
                .map(|m| {
                    m.iter()
                        .filter_map(|(id, n)| Some((id.clone(), n.as_f64()?)))
                        .collect()
                })
                .unwrap_or_default(),
        }
    }
}

pub type Shortages = BTreeMap<Resource, Shortage>;

#[derive(Clone, Debug, PartialEq)]
pub struct SpikeEvent {
    pub ts: u64,
    pub segment_idx: usize,
    pub app_id: String,
    pub app_name: String,
    pub app_kind: AppKind,
    pub metric: String,
    pub kind: String, // "heavy" | "anomaly"
    pub peak_value: f64,
    pub baseline_value: f64,
    pub duration_secs: f64,
}

impl SpikeEvent {
    pub fn to_json(&self) -> Value {
        obj([
            ("ts", Value::Num(self.ts as f64)),
            ("segment_idx", Value::Num(self.segment_idx as f64)),
            ("app_id", Value::Str(self.app_id.clone())),
            ("app_name", Value::Str(self.app_name.clone())),
            ("app_kind", Value::Str(self.app_kind.as_str().into())),
            ("metric", Value::Str(self.metric.clone())),
            ("kind", Value::Str(self.kind.clone())),
            ("peak_value", Value::Num(round1(self.peak_value))),
            ("baseline_value", Value::Num(round1(self.baseline_value))),
            ("duration_secs", Value::Num(round1(self.duration_secs))),
        ])
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            ts: v.get("ts")?.as_u64()?,
            segment_idx: v.get("segment_idx").and_then(Value::as_u64).unwrap_or(0) as usize,
            app_id: v.get("app_id")?.as_str()?.to_string(),
            app_name: v
                .get("app_name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            app_kind: v
                .get("app_kind")
                .and_then(Value::as_str)
                .map(AppKind::from_str)
                .unwrap_or(AppKind::App),
            metric: v
                .get("metric")
                .and_then(Value::as_str)
                .unwrap_or("cpu")
                .to_string(),
            kind: v
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("heavy")
                .to_string(),
            peak_value: v.get("peak_value").and_then(Value::as_f64).unwrap_or(0.0),
            baseline_value: v
                .get("baseline_value")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            duration_secs: v
                .get("duration_secs")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BatterySummary {
    pub present: bool,
    pub start_pct: Option<f64>,
    pub end_pct: Option<f64>,
    /// Active battery % drained (summed per continuous part so sleep loss is excluded).
    pub active_drain_pct: f64,
    /// Battery % lost during sleep gaps between parts.
    pub sleep_drain_pct: f64,
    pub on_battery_secs: f64,
    pub watt_secs: f64,
    pub peak_watts: f64,
    pub last_watts: Option<f64>,
    pub discharging_now: bool,
}

impl BatterySummary {
    pub fn avg_watts(&self) -> Option<f64> {
        if self.on_battery_secs > 0.0 && self.watt_secs > 0.0 {
            Some(self.watt_secs / self.on_battery_secs)
        } else {
            None
        }
    }

    /// Battery used while awake. Sleep is never included.
    pub fn drain_pct(&self) -> Option<f64> {
        self.start_pct.map(|_| self.active_drain_pct)
    }

    /// Add the next part. `slept_between`: this part follows the previous one after a sleep, so
    /// the difference between them was lost in it.
    pub fn merge_from(&mut self, other: &BatterySummary, slept_between: bool) {
        if !other.present {
            return;
        }
        if !self.present {
            self.present = true;
            self.start_pct = other.start_pct;
        } else if slept_between
            && let (Some(prev_end), Some(next_start)) = (self.end_pct, other.start_pct)
        {
            self.sleep_drain_pct += (prev_end - next_start).max(0.0);
        }
        self.active_drain_pct += other.active_drain_pct;
        self.sleep_drain_pct += other.sleep_drain_pct;
        if other.end_pct.is_some() {
            self.end_pct = other.end_pct;
        }
        self.on_battery_secs += other.on_battery_secs;
        self.watt_secs += other.watt_secs;
        self.peak_watts = self.peak_watts.max(other.peak_watts);
        self.last_watts = other.last_watts;
        self.discharging_now = other.discharging_now;
    }

    pub fn to_json(&self) -> Value {
        obj([
            ("present", Value::Bool(self.present)),
            (
                "start_pct",
                self.start_pct
                    .map_or(Value::Null, |v| Value::Num(round1(v))),
            ),
            (
                "end_pct",
                self.end_pct.map_or(Value::Null, |v| Value::Num(round1(v))),
            ),
            (
                "drain_pct",
                self.drain_pct()
                    .map_or(Value::Null, |v| Value::Num(round1(v))),
            ),
            (
                "active_drain_pct",
                Value::Num(round1(self.active_drain_pct)),
            ),
            ("sleep_drain_pct", Value::Num(round1(self.sleep_drain_pct))),
            ("on_battery_secs", Value::Num(round1(self.on_battery_secs))),
            ("watt_secs", Value::Num(round1(self.watt_secs))),
            (
                "avg_watts",
                self.avg_watts()
                    .map_or(Value::Null, |v| Value::Num(round2(v))),
            ),
            ("peak_watts", Value::Num(round2(self.peak_watts))),
            (
                "last_watts",
                self.last_watts
                    .map_or(Value::Null, |v| Value::Num(round2(v))),
            ),
            ("discharging_now", Value::Bool(self.discharging_now)),
        ])
    }

    pub fn from_json(v: &Value) -> Self {
        Self {
            present: v.get("present").and_then(Value::as_bool).unwrap_or(false),
            start_pct: v.get("start_pct").and_then(Value::as_f64),
            end_pct: v.get("end_pct").and_then(Value::as_f64),
            active_drain_pct: v
                .get("active_drain_pct")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            sleep_drain_pct: v
                .get("sleep_drain_pct")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            on_battery_secs: v
                .get("on_battery_secs")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            watt_secs: v.get("watt_secs").and_then(Value::as_f64).unwrap_or(0.0),
            peak_watts: v.get("peak_watts").and_then(Value::as_f64).unwrap_or(0.0),
            last_watts: v.get("last_watts").and_then(Value::as_f64),
            discharging_now: v
                .get("discharging_now")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }
    }
}

/// One continuous strip inside a session (cut cleanly on sleep, pause, Plasma exit, or manual split).
#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub index: usize,
    pub start_ts: u64,
    pub end_ts: u64,
    pub active_secs: f64,
    pub cut_reason: String, // "start" | "sleep" | "pause" | "plasma_exit" | "manual"
    pub battery: BatterySummary,
    pub apps: BTreeMap<String, AppMetrics>,
    pub spikes: Vec<SpikeEvent>,
    /// What the latest Clear removed, for Undo. Gone when the session ends.
    pub cleared: Option<ClearedSpikes>,
    pub shortages: Shortages,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClearedSpikes {
    pub spikes: Vec<SpikeEvent>,
    /// Spikes by app. May be more than in the list, which has a maximum length.
    pub counts: BTreeMap<String, u32>,
}

impl ClearedSpikes {
    fn to_json(&self) -> Value {
        let counts = self
            .counts
            .iter()
            .map(|(id, n)| (id.clone(), Value::Num(f64::from(*n))))
            .collect();
        obj([
            (
                "spikes",
                Value::Arr(self.spikes.iter().map(SpikeEvent::to_json).collect()),
            ),
            ("counts", Value::Obj(counts)),
        ])
    }

    fn from_json(v: &Value) -> Option<Self> {
        let spikes = v.get("spikes")?.as_arr()?;
        let counts = v.get("counts")?.as_obj()?;
        Some(Self {
            spikes: spikes.iter().filter_map(SpikeEvent::from_json).collect(),
            counts: counts
                .iter()
                .filter_map(|(id, n)| Some((id.clone(), n.as_u64()? as u32)))
                .collect(),
        })
    }
}

impl Segment {
    pub fn new(index: usize, start_ts: u64, cut_reason: &str) -> Self {
        Self {
            index,
            start_ts,
            end_ts: start_ts,
            active_secs: 0.0,
            cut_reason: cut_reason.to_string(),
            battery: BatterySummary::default(),
            apps: BTreeMap::new(),
            spikes: Vec::new(),
            cleared: None,
            shortages: Shortages::new(),
        }
    }

    pub fn to_json(&self) -> Value {
        let shares = compute_battery_shares(&self.apps, &self.battery);
        let apps_arr = self
            .apps
            .values()
            .map(|a| a.to_json(self.active_secs, shares.get(&a.id).copied()))
            .collect();
        obj([
            ("index", Value::Num(self.index as f64)),
            ("start_ts", Value::Num(self.start_ts as f64)),
            ("end_ts", Value::Num(self.end_ts as f64)),
            ("active_secs", Value::Num(round1(self.active_secs))),
            ("cut_reason", Value::Str(self.cut_reason.clone())),
            ("battery", self.battery.to_json()),
            ("apps", Value::Arr(apps_arr)),
            (
                "spikes",
                Value::Arr(self.spikes.iter().map(SpikeEvent::to_json).collect()),
            ),
            (
                "cleared",
                self.cleared
                    .as_ref()
                    .map_or(Value::Null, ClearedSpikes::to_json),
            ),
            (
                "shortages",
                Value::Obj(
                    self.shortages
                        .iter()
                        .map(|(r, st)| (r.as_str().to_string(), st.to_json()))
                        .collect(),
                ),
            ),
        ])
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        let mut apps = BTreeMap::new();
        if let Some(arr) = v.get("apps").and_then(Value::as_arr) {
            for item in arr {
                if let Some(a) = AppMetrics::from_json(item) {
                    apps.insert(a.id.clone(), a);
                }
            }
        }
        let spikes = v
            .get("spikes")
            .and_then(Value::as_arr)
            .map(|a| a.iter().filter_map(SpikeEvent::from_json).collect())
            .unwrap_or_default();
        Some(Self {
            index: v.get("index").and_then(Value::as_u64).unwrap_or(0) as usize,
            start_ts: v.get("start_ts").and_then(Value::as_u64).unwrap_or(0),
            end_ts: v.get("end_ts").and_then(Value::as_u64).unwrap_or(0),
            active_secs: v.get("active_secs").and_then(Value::as_f64).unwrap_or(0.0),
            cut_reason: v
                .get("cut_reason")
                .and_then(Value::as_str)
                .unwrap_or("start")
                .to_string(),
            battery: v
                .get("battery")
                .map(BatterySummary::from_json)
                .unwrap_or_default(),
            apps,
            spikes,
            cleared: v.get("cleared").and_then(ClearedSpikes::from_json),
            shortages: Resource::ALL
                .into_iter()
                .filter_map(|r| {
                    let st = v.get("shortages")?.get(r.as_str())?;
                    Some((r, Shortage::from_json(st)))
                })
                .collect(),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub id: String,
    pub label: String,
    pub keep: bool,
    pub state: String, // "recording" | "paused" | "stopped"
    pub persistent: bool,
    pub inhibit_sleep: bool,
    pub start_ts: u64,
    pub end_ts: u64,
    pub until_ts: u64, // 0 = open-ended
    pub has_battery: bool,
    /// From a file, made on another computer.
    pub imported: bool,
    /// Logical cores of the processor. 0 when unknown (sessions of the first versions).
    pub cpu_threads: u32,
    /// Session-only Focus/Ignore rules (never persist into future sessions).
    pub session_focused: BTreeSet<String>,
    pub session_ignored: BTreeSet<String>,
    pub segments: Vec<Segment>,
}

impl Session {
    /// Change Focus or Ignore for this session only. False if `action` is none of these.
    pub fn apply_rule(&mut self, action: &str, id: &str) -> bool {
        match action {
            "session-focus" => {
                self.session_ignored.remove(id);
                self.session_focused.insert(id.to_string());
            }
            "session-unfocus" => {
                self.session_focused.remove(id);
            }
            "session-ignore" => {
                self.session_focused.remove(id);
                self.session_ignored.insert(id.to_string());
            }
            "session-unignore" => {
                self.session_ignored.remove(id);
            }
            _ => return false,
        }
        true
    }

    pub fn clear_spikes(&mut self) {
        for seg in &mut self.segments {
            let mut counts = BTreeMap::new();
            for app in seg.apps.values_mut().filter(|a| a.spike_count > 0) {
                counts.insert(app.id.clone(), app.spike_count);
                app.spike_count = 0;
            }
            seg.cleared = Some(ClearedSpikes {
                spikes: std::mem::take(&mut seg.spikes),
                counts,
            });
        }
    }

    /// Undo the latest `clear_spikes`. Spikes caught after it stay too.
    /// Returns how many came back to the start of the last part's list.
    pub fn restore_spikes(&mut self) -> usize {
        let mut in_last = 0;
        for seg in &mut self.segments {
            in_last = 0;
            let Some(old) = seg.cleared.take() else {
                continue;
            };
            in_last = old.spikes.len();
            seg.spikes.splice(0..0, old.spikes);
            for (id, n) in old.counts {
                if let Some(app) = seg.apps.get_mut(&id) {
                    app.spike_count += n;
                }
            }
        }
        in_last
    }

    /// Give up the possibility to undo the latest `clear_spikes`.
    pub fn forget_cleared(&mut self) {
        for seg in &mut self.segments {
            seg.cleared = None;
        }
    }

    /// Starred or named: never deleted automatically.
    pub fn is_kept(&self) -> bool {
        self.keep || !self.label.is_empty()
    }

    pub fn active_secs(&self) -> f64 {
        self.segments.iter().map(|s| s.active_secs).sum()
    }

    pub fn merged_battery(&self) -> BatterySummary {
        let all: Vec<usize> = (0..self.segments.len()).collect();
        self.merged_battery_of(&all)
    }

    fn merged_battery_of(&self, indices: &[usize]) -> BatterySummary {
        let mut out = BatterySummary::default();
        let mut prev = None;
        for &idx in indices {
            let Some(seg) = self.segments.get(idx) else {
                continue;
            };
            // Between parts that don't follow each other, anything may have happened.
            let follows = prev.is_some_and(|p: usize| p + 1 == idx);
            out.merge_from(&seg.battery, follows && seg.cut_reason == "sleep");
            prev = Some(idx);
        }
        out
    }

    pub fn merged_apps(&self) -> BTreeMap<String, AppMetrics> {
        let mut out: BTreeMap<String, AppMetrics> = BTreeMap::new();
        for seg in &self.segments {
            for (id, app) in &seg.apps {
                out.entry(id.clone())
                    .and_modify(|existing| existing.merge_from(app))
                    .or_insert_with(|| app.clone());
            }
        }
        out
    }

    /// Shortages of the given parts together, or of all parts.
    pub fn merged_shortages(&self, indices: &[usize]) -> Shortages {
        let mut out = Shortages::new();
        for (i, seg) in self.segments.iter().enumerate() {
            if !indices.is_empty() && !indices.contains(&i) {
                continue;
            }
            for r in Resource::ALL {
                match seg.shortages.get(&r) {
                    Some(st) => out.entry(r).or_default().merge_from(st),
                    None => {
                        if let Some(st) = out.get_mut(&r) {
                            st.now = false;
                        }
                    }
                }
            }
        }
        out
    }

    pub fn all_spikes(&self) -> Vec<SpikeEvent> {
        let mut out = Vec::new();
        for seg in &self.segments {
            out.extend(seg.spikes.iter().cloned());
        }
        out
    }

    /// Merge a sorted, deduplicated subset of segment indices into one combined view.
    pub fn merged_subset(
        &self,
        indices: &[usize],
    ) -> (
        f64,
        BTreeMap<String, AppMetrics>,
        Vec<SpikeEvent>,
        BatterySummary,
    ) {
        let mut active = 0.0;
        let mut apps: BTreeMap<String, AppMetrics> = BTreeMap::new();
        let mut spikes = Vec::new();
        for &idx in indices {
            let Some(seg) = self.segments.get(idx) else {
                continue;
            };
            active += seg.active_secs;
            for (id, app) in &seg.apps {
                apps.entry(id.clone())
                    .and_modify(|existing| existing.merge_from(app))
                    .or_insert_with(|| app.clone());
            }
            spikes.extend(seg.spikes.iter().cloned());
        }
        (active, apps, spikes, self.merged_battery_of(indices))
    }

    pub fn to_json(&self) -> Value {
        obj([
            ("id", Value::Str(self.id.clone())),
            ("label", Value::Str(self.label.clone())),
            ("keep", Value::Bool(self.keep)),
            ("state", Value::Str(self.state.clone())),
            ("persistent", Value::Bool(self.persistent)),
            ("inhibit_sleep", Value::Bool(self.inhibit_sleep)),
            ("start_ts", Value::Num(self.start_ts as f64)),
            ("end_ts", Value::Num(self.end_ts as f64)),
            ("until_ts", Value::Num(self.until_ts as f64)),
            ("has_battery", Value::Bool(self.has_battery)),
            ("imported", Value::Bool(self.imported)),
            ("cpu_threads", Value::Num(f64::from(self.cpu_threads))),
            (
                "session_focused",
                Value::Arr(
                    self.session_focused
                        .iter()
                        .cloned()
                        .map(Value::Str)
                        .collect(),
                ),
            ),
            (
                "session_ignored",
                Value::Arr(
                    self.session_ignored
                        .iter()
                        .cloned()
                        .map(Value::Str)
                        .collect(),
                ),
            ),
            ("active_secs", Value::Num(round1(self.active_secs()))),
            (
                "segments",
                Value::Arr(self.segments.iter().map(Segment::to_json).collect()),
            ),
        ])
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        let segments = v
            .get("segments")
            .and_then(Value::as_arr)
            .map(|a| a.iter().filter_map(Segment::from_json).collect())
            .unwrap_or_default();
        let set_of = |key: &str| -> BTreeSet<String> {
            v.get(key)
                .and_then(Value::as_arr)
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default()
        };
        Some(Self {
            id: v.get("id")?.as_str()?.to_string(),
            label: v
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            keep: v.get("keep").and_then(Value::as_bool).unwrap_or(false),
            state: v
                .get("state")
                .and_then(Value::as_str)
                .unwrap_or("stopped")
                .to_string(),
            persistent: v.get("persistent").and_then(Value::as_bool).unwrap_or(true),
            inhibit_sleep: v
                .get("inhibit_sleep")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            start_ts: v.get("start_ts").and_then(Value::as_u64).unwrap_or(0),
            end_ts: v.get("end_ts").and_then(Value::as_u64).unwrap_or(0),
            until_ts: v.get("until_ts").and_then(Value::as_u64).unwrap_or(0),
            imported: v.get("imported").and_then(Value::as_bool).unwrap_or(false),
            has_battery: v
                .get("has_battery")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            cpu_threads: v.get("cpu_threads").and_then(Value::as_u64).unwrap_or(0) as u32,
            session_focused: set_of("session_focused"),
            session_ignored: set_of("session_ignored"),
            segments,
        })
    }
}

/// Metadata recorded for each seen app/plugin so Apps & Rules can group by category
/// and automatically prune uninstalled/inactive apps after a configurable period.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeenApp {
    pub name: String,
    pub kind: AppKind,
    pub last_seen_ts: u64,
    /// In how many sessions it was always active, and in how many it wasn't.
    pub active_sessions: u64,
    pub calm_sessions: u64,
}

impl SeenApp {
    pub fn new(name: String, kind: AppKind, last_seen_ts: u64) -> Self {
        Self {
            name,
            kind,
            last_seen_ts,
            active_sessions: 0,
            calm_sessions: 0,
        }
    }

    pub fn to_json(&self) -> Value {
        obj([
            ("name", Value::Str(self.name.clone())),
            ("kind", Value::Str(self.kind.as_str().into())),
            ("last_seen_ts", Value::Num(self.last_seen_ts as f64)),
            ("active_sessions", Value::Num(self.active_sessions as f64)),
            ("calm_sessions", Value::Num(self.calm_sessions as f64)),
        ])
    }

    pub fn from_json(id: &str, v: &Value) -> Option<Self> {
        if let Some(s) = v.as_str() {
            // Backwards compatibility with legacy string-only seen.json entries.
            return Some(Self::new(s.to_string(), infer_legacy_kind(id, s), 0));
        }
        let name = v.get("name")?.as_str()?.to_string();
        let kind = v
            .get("kind")
            .and_then(Value::as_str)
            .map(AppKind::from_str)
            .unwrap_or_else(|| infer_legacy_kind(id, &name));
        let num = |key: &str| v.get(key).and_then(Value::as_u64).unwrap_or(0);
        Some(Self {
            active_sessions: num("active_sessions"),
            calm_sessions: num("calm_sessions"),
            ..Self::new(name, kind, num("last_seen_ts"))
        })
    }
}

/// Infer an AppKind for legacy `seen.json` entries saved before `kind` was stored.
pub fn infer_legacy_kind(id: &str, name: &str) -> AppKind {
    if id == "opendeck:host" {
        return AppKind::OpenDeckHost;
    }
    if id.starts_with("opendeck:") {
        return AppKind::OpenDeckPlugin;
    }
    if id == "group:system" || id.starts_with("sys:") || name.starts_with('(') {
        return AppKind::System;
    }
    let key = id.strip_prefix("app:").unwrap_or(id).to_lowercase();
    if key.starts_with("systemd")
        || key.starts_with("kworker")
        || key.starts_with("ksoftirqd")
        || key.starts_with("kswapd")
        || key.starts_with("dbus")
        || key.starts_with("at-spi")
        || key.starts_with("xdg-")
        || key.starts_with("kwin")
        || key.starts_with("plasma-")
        || key.starts_with("pipewire")
        || key.starts_with("wireplumber")
        || key.starts_with("kwallet")
        || key.starts_with("polkit")
        || key.starts_with("gvfs")
        || key.starts_with("ananicy")
        || key.starts_with("arch-update")
        || key.starts_with("limine-")
        || matches!(
            key.as_str(),
            "sd-pam"
                | "udev-worker"
                | "obex"
                | "obexd"
                | "dconf"
                | "keyboxd"
                | "upowerd"
                | "udisksd"
                | "bluetoothd"
                | "networkmanager"
                | "irqbalance"
        )
    {
        return AppKind::System;
    }
    AppKind::App
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    pub pinned: BTreeSet<String>,
    pub focused: BTreeSet<String>,
    pub ignored: BTreeSet<String>,
    pub seen_names: BTreeMap<String, String>,
    pub seen_apps: BTreeMap<String, SeenApp>,
    pub normal_ms: u64,
    pub focus_ms: u64,
    /// Persistent by default (cleanly cuts segments on sleep or Plasma exit).
    pub persistent: bool,
    /// Strictly sleep-safe by default; only blocks sleep if explicitly enabled.
    pub inhibit_sleep: bool,
    /// Auto-prune unkept history sessions older than N days (0 = never prune).
    /// Days to keep sessions with something unusual, and the quiet ones. 0 = always.
    pub retention_days: u64,
    pub quiet_days: u64,
    /// Auto-remove unseen apps without Pin/Focus/Ignore rules after N days (0 = never).
    pub forget_inactive_days: u64,
    /// Record compact trend points for pinned/focused apps when sessions end.
    pub track_trends: bool,
    /// Heavy spike thresholds.
    pub cpu_spike_pct: f64,
    pub gpu_spike_pct: f64,
    pub spike_min_secs: f64,
    /// Quiet-app anomaly spike threshold (baseline < 1.5% jumping above this).
    pub anomaly_cpu_pct: f64,
    pub anomaly_gpu_pct: f64,
    /// Optional desktop notification when a spike is caught (off by default).
    pub notify_spikes: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            pinned: BTreeSet::new(),
            focused: BTreeSet::new(),
            ignored: BTreeSet::new(),
            seen_names: BTreeMap::new(),
            seen_apps: BTreeMap::new(),
            normal_ms: 2000,
            focus_ms: 500,
            persistent: true,
            inhibit_sleep: false,
            retention_days: 30,
            quiet_days: 2,
            forget_inactive_days: 30,
            track_trends: true,
            cpu_spike_pct: 30.0,
            gpu_spike_pct: 40.0,
            spike_min_secs: 2.0,
            anomaly_cpu_pct: 4.5,
            anomaly_gpu_pct: 12.0,
            notify_spikes: false,
        } // the limits of the sensitivity "normal"
    }
}

/// Spike limits of each sensitivity: heavy CPU, heavy GPU, sudden CPU, sudden GPU, seconds.
const SENSITIVITY: [(&str, [f64; 5]); 3] = [
    ("low", [50.0, 60.0, 10.0, 25.0, 5.0]),
    ("normal", [30.0, 40.0, 4.5, 12.0, 2.0]),
    ("high", [15.0, 20.0, 2.5, 6.0, 1.0]),
];

impl Rules {
    fn spike_limits(&self) -> [f64; 5] {
        [
            self.cpu_spike_pct,
            self.gpu_spike_pct,
            self.anomaly_cpu_pct,
            self.anomaly_gpu_pct,
            self.spike_min_secs,
        ]
    }

    /// "low", "normal" or "high", or "custom" when the limits match none of them.
    pub fn sensitivity(&self) -> &'static str {
        SENSITIVITY
            .iter()
            .find(|(_, limits)| *limits == self.spike_limits())
            .map_or("custom", |(name, _)| name)
    }

    /// False if there is no such sensitivity.
    pub fn set_sensitivity(&mut self, name: &str) -> bool {
        let Some((_, l)) = SENSITIVITY.iter().find(|(n, _)| *n == name) else {
            return false;
        };
        self.cpu_spike_pct = l[0];
        self.gpu_spike_pct = l[1];
        self.anomaly_cpu_pct = l[2];
        self.anomaly_gpu_pct = l[3];
        self.spike_min_secs = l[4];
        true
    }

    /// Merge session-scoped Focus/Ignore rules on top of persistent rules for an active session.
    pub fn with_session(&self, session: &Session) -> Rules {
        let mut eff = self.clone();
        for id in &session.session_focused {
            eff.focused.insert(id.clone());
        }
        for id in &session.session_ignored {
            eff.ignored.insert(id.clone());
            eff.focused.remove(id);
        }
        eff
    }

    pub fn to_json(&self) -> Value {
        let mut seen = BTreeMap::new();
        for (k, v) in &self.seen_names {
            seen.insert(k.clone(), Value::Str(v.clone()));
        }
        let mut seen_apps = BTreeMap::new();
        for (k, v) in &self.seen_apps {
            seen_apps.insert(k.clone(), v.to_json());
        }
        obj([
            (
                "pinned",
                Value::Arr(self.pinned.iter().cloned().map(Value::Str).collect()),
            ),
            (
                "focused",
                Value::Arr(self.focused.iter().cloned().map(Value::Str).collect()),
            ),
            (
                "ignored",
                Value::Arr(self.ignored.iter().cloned().map(Value::Str).collect()),
            ),
            ("seen_names", Value::Obj(seen)),
            ("seen_apps", Value::Obj(seen_apps)),
            ("normal_ms", Value::Num(self.normal_ms as f64)),
            ("focus_ms", Value::Num(self.focus_ms as f64)),
            ("persistent", Value::Bool(self.persistent)),
            ("inhibit_sleep", Value::Bool(self.inhibit_sleep)),
            ("retention_days", Value::Num(self.retention_days as f64)),
            ("quiet_days", Value::Num(self.quiet_days as f64)),
            (
                "forget_inactive_days",
                Value::Num(self.forget_inactive_days as f64),
            ),
            ("track_trends", Value::Bool(self.track_trends)),
            ("sensitivity", Value::Str(self.sensitivity().into())),
            ("cpu_spike_pct", Value::Num(self.cpu_spike_pct)),
            ("gpu_spike_pct", Value::Num(self.gpu_spike_pct)),
            ("spike_min_secs", Value::Num(self.spike_min_secs)),
            ("anomaly_cpu_pct", Value::Num(self.anomaly_cpu_pct)),
            ("anomaly_gpu_pct", Value::Num(self.anomaly_gpu_pct)),
            ("notify_spikes", Value::Bool(self.notify_spikes)),
        ])
    }

    pub fn from_json(v: &Value) -> Self {
        let mut r = Self::default();
        let set_of = |key: &str| -> BTreeSet<String> {
            v.get(key)
                .and_then(Value::as_arr)
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default()
        };
        r.pinned = set_of("pinned");
        r.focused = set_of("focused");
        r.ignored = set_of("ignored");
        if let Some(m) = v.get("seen_names").and_then(Value::as_obj) {
            for (k, val) in m {
                if let Some(s) = val.as_str() {
                    r.seen_names.insert(k.clone(), s.to_string());
                }
            }
        }
        if let Some(m) = v.get("seen_apps").and_then(Value::as_obj) {
            for (k, val) in m {
                if let Some(sa) = SeenApp::from_json(k, val) {
                    r.seen_names
                        .entry(k.clone())
                        .or_insert_with(|| sa.name.clone());
                    r.seen_apps.insert(k.clone(), sa);
                }
            }
        }
        if let Some(x) = v.get("normal_ms").and_then(Value::as_u64) {
            r.normal_ms = x.clamp(500, 30_000);
        }
        if let Some(x) = v.get("focus_ms").and_then(Value::as_u64) {
            r.focus_ms = x.clamp(200, 5_000);
        }
        if let Some(x) = v.get("persistent").and_then(Value::as_bool) {
            r.persistent = x;
        }
        if let Some(x) = v.get("inhibit_sleep").and_then(Value::as_bool) {
            r.inhibit_sleep = x;
        }
        if let Some(x) = v.get("retention_days").and_then(Value::as_u64) {
            r.retention_days = x.min(3650);
            match v.get("quiet_days").and_then(Value::as_u64) {
                Some(q) => r.quiet_days = q.min(3650),
                // From before quiet sessions had their own time: 7 was the default for all.
                None if x == 7 => r.retention_days = 30,
                None => r.quiet_days = x.min(r.quiet_days),
            }
        }
        if let Some(x) = v.get("forget_inactive_days").and_then(Value::as_u64) {
            r.forget_inactive_days = x.min(3650);
        }
        if let Some(x) = v.get("track_trends").and_then(Value::as_bool) {
            r.track_trends = x;
        }
        if let Some(x) = v.get("cpu_spike_pct").and_then(Value::as_f64) {
            r.cpu_spike_pct = x.clamp(5.0, 100.0);
        }
        if let Some(x) = v.get("gpu_spike_pct").and_then(Value::as_f64) {
            r.gpu_spike_pct = x.clamp(5.0, 100.0);
        }
        if let Some(x) = v.get("spike_min_secs").and_then(Value::as_f64) {
            r.spike_min_secs = x.clamp(0.5, 120.0);
        }
        if let Some(x) = v.get("anomaly_cpu_pct").and_then(Value::as_f64) {
            r.anomaly_cpu_pct = x.clamp(2.0, 100.0);
        }
        if let Some(x) = v.get("anomaly_gpu_pct").and_then(Value::as_f64) {
            r.anomaly_gpu_pct = x.clamp(2.0, 100.0);
        }
        if let Some(x) = v.get("notify_spikes").and_then(Value::as_bool) {
            r.notify_spikes = x;
        }
        r
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrendPoint {
    pub ts: u64,
    pub session_id: String,
    pub session_label: String,
    pub app_id: String,
    pub app_name: String,
    pub active_secs: f64,
    pub cpu_avg_pct: f64,
    pub cpu_secs_per_hour: f64,
    pub gpu_avg_pct: f64,
    pub ram_peak_bytes: u64,
    pub wakeups_per_sec: f64,
    pub spikes: u32,
    pub battery_avg_watts: Option<f64>,
}

impl TrendPoint {
    pub fn to_json(&self) -> Value {
        obj([
            ("ts", Value::Num(self.ts as f64)),
            ("session_id", Value::Str(self.session_id.clone())),
            ("session_label", Value::Str(self.session_label.clone())),
            ("app_id", Value::Str(self.app_id.clone())),
            ("app_name", Value::Str(self.app_name.clone())),
            ("active_secs", Value::Num(round1(self.active_secs))),
            ("cpu_avg_pct", Value::Num(round2(self.cpu_avg_pct))),
            (
                "cpu_secs_per_hour",
                Value::Num(round1(self.cpu_secs_per_hour)),
            ),
            ("gpu_avg_pct", Value::Num(round2(self.gpu_avg_pct))),
            ("ram_peak_bytes", Value::Num(self.ram_peak_bytes as f64)),
            ("wakeups_per_sec", Value::Num(round2(self.wakeups_per_sec))),
            ("wakeups_all_threads", Value::Bool(true)),
            ("spikes", Value::Num(self.spikes as f64)),
            (
                "battery_avg_watts",
                self.battery_avg_watts
                    .map_or(Value::Null, |w| Value::Num(round2(w))),
            ),
        ])
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            ts: v.get("ts")?.as_u64()?,
            session_id: v
                .get("session_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            session_label: v
                .get("session_label")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            app_id: v.get("app_id")?.as_str()?.to_string(),
            app_name: v
                .get("app_name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            active_secs: v.get("active_secs").and_then(Value::as_f64).unwrap_or(0.0),
            cpu_avg_pct: v.get("cpu_avg_pct").and_then(Value::as_f64).unwrap_or(0.0),
            cpu_secs_per_hour: v
                .get("cpu_secs_per_hour")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            gpu_avg_pct: v.get("gpu_avg_pct").and_then(Value::as_f64).unwrap_or(0.0),
            ram_peak_bytes: v.get("ram_peak_bytes").and_then(Value::as_u64).unwrap_or(0),
            wakeups_per_sec: all_threads(v, "wakeups_per_sec"),
            spikes: v.get("spikes").and_then(Value::as_u64).unwrap_or(0) as u32,
            battery_avg_watts: v.get("battery_avg_watts").and_then(Value::as_f64),
        })
    }
}

pub fn compute_battery_shares(
    apps: &BTreeMap<String, AppMetrics>,
    battery: &BatterySummary,
) -> BTreeMap<String, f64> {
    let mut out = BTreeMap::new();
    if !battery.present || battery.on_battery_secs <= 0.0 {
        return out;
    }
    let total: f64 = apps.values().map(|a| a.on_battery_energy_weight).sum();
    if total <= 0.0 {
        return out;
    }
    for (id, app) in apps {
        let share = (app.on_battery_energy_weight / total) * 100.0;
        if share >= 0.1 {
            out.insert(id.clone(), share);
        }
    }
    out
}

pub fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

pub fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

pub fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}
