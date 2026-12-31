# Rebuilding Culprit

What Culprit is for and why it is designed this way, so any part can be cleanly understood or rebuilt.

## Goal

A quiet, on-demand KDE Plasma 6 resource & spike monitor for both a desktop PC (AMD GPU) and a laptop (Intel `xe` iGPU + battery) that sits completely idle until started, surfaces long-term app & OpenDeck plugin usage for optimization, and catches sudden culprits while keeping its own CPU cost under 3% of a single core.

## Key decisions

| Decision | Why |
|---|---|
| Zero external Rust crate dependencies (`std` only, MSRV 1.88) | Builds offline in < 1 s, zero supply-chain risk, easy to audit, works cleanly across rolling-release updates |
| Plasmoid ID `io.github.villenur.culprit`, theme icon in `metadata.json` | Stable reverse-DNS ID prevents Plasma from dropping the widget; using a theme icon name (`utilities-system-monitor-symbolic`) ensures the *Add Widgets* list renders an icon cleanly while `CulpritIcon.qml` draws the custom panel icon |
| Segmented sessions (`segments[]`) without manual Pause/Split buttons | Persistent runs survive Plasma restarts and sleep while cleanly cutting parts (`......!...!......`) automatically at real boundaries without cluttering the UI (reboots do not resume an old run) |
| Exclusive `flock` (`collector.lock`) + `systemd-run --user --unit=culprit-collector` with `--setenv` | Prevents duplicate collectors, forwards `CULPRIT_STATE_DIR` / `XDG_STATE_HOME` / `XDG_CONFIG_HOME` / `CULPRIT_OPENDECK_DIR`, never falls back to detached spawn when the unit already exists, and clears stale `ctl/` files on startup |
| Queued `ctl/` directory + locked `rules.json` (`rules.lock`) + separate `seen.json` | Eliminates lost clicks on rapid Pin/Focus/Ignore toggles and prevents collector writes from clobbering user settings |
| Adaptive `active.json` save cadence (`--ui-open`) + file-count `history_count` | Writes `active.json` every 2 s while the pop-up is open and every 30 s while closed (cutting background SSD writes ~15x), and counts `sessions/*.json` without parsing every file |
| Strictly sleep-safe by default; two-step unlock + `PR_SET_PDEATHSIG` for `inhibit_sleep` | Prevents accidentally blocking sleep on a laptop; if enabled, `systemd-inhibit` dies automatically via `PR_SET_PDEATHSIG(SIGTERM)` if the collector ever crashes |
| Fast `VmRSS` + periodic `smaps_rollup` PSS + cached `drm_pids` discovery | Reading `smaps_rollup` and every PID's `fdinfo` on every tick took ~22% of a core; caching PSS (60 s refresh + focused apps) and known DRM PIDs (30 s discovery + focused/new PIDs) drops Culprit's own cost under 3% of one core, and Culprit shows its own usage instead of hiding itself |
| Real AMD `amdgpu`, Intel `i915`, and Intel `xe` DRM `fdinfo` | Parses `drm-engine-*` on AMD/i915 and `drm-cycles-*` / `drm-total-cycles-*` + `drm-engine-capacity-*` on Intel `xe`; labels combined video engines as `video` (RX 7000 reports decode under enc); exposes `drm-resident-gtt` as shared GPU memory on iGPUs; treats unread DRM as `None` (unknown) rather than 0 |
| Live spike reporting + `starttime` burst capture + `live_keys` pruning | Spikes report once when `min_secs` is reached, update peak/duration in place while active, and close when the app exits; `cut_segment` respects `min_secs`; newly started processes (`starttime >= prev_boottime`) count from 0 ticks; `prev_procs` is pruned via `live_keys` even in `focus_only` mode |
| 3-layer grouping: OpenDeck `.sdPlugin` (exe or OpenDeck descent only) → systemd cgroup (Proton `.exe` preference, no interpreter `.desktop` indexing) → desktop/exe | Prevents unrelated editors with `.sdPlugin` in cwd/args from matching a plugin, names Proton games by their real `.exe` rather than `python3`, never derives app names from inline `-c`/`-e` code, and rolls OS plumbing into one alert-highlighting `System` row |
| Per-part active battery drain + on-battery-only energy share | Excludes sleep drain from active drain (shown separately) and bases app battery share strictly on work done while discharging |
| Brief 6-second `NeedsAttentionStatus` pulse + keyed in-place `ListModel`s | Prevents auto-hide panels from sticking open after a spike, while in-place `ListModel` updates keep expanded cards and tooltips rock-solid across refreshes |
| Report redaction of `$USER`, hostname, and `$HOME` | Strips obvious local identifiers from copied reports while clearly asking users to review app names and labels before sharing |

## Architecture

- `core/src/json.rs` — Dependency-free RFC 8259 JSON parser/serializer
- `core/src/model.rs` — Session, Segment, AppMetrics, SpikeEvent, Rules, TrendPoint, active/sleep battery summary, on-battery share estimation
- `core/src/opendeck.rs` — OpenDeck `.sdPlugin/manifest.json` discovery & strict process matching
- `core/src/desktop.rs` — `.desktop` resolution, systemd cgroup parsing, Proton `.exe` extraction, structural System classification
- `core/src/sensors.rs` — Injectable `/proc` & `/sys` reader (CPU, cached PSS/RSS, AMD/i915/xe DRM `fdinfo`, I/O, main-thread vs all-thread context switches, focused threads/FDs, laptop battery, `plasmashell` PID, `ppid` OpenDeck ancestry)
- `core/src/session.rs` — Persistent per-process baselines, `xe` cycle deltas, live spike tracker, segment cutting, multi-session comparison, trends, redacted reports
- `core/src/storage.rs` — Atomic `0700`/`0600` persistence under `~/.local/state/culprit/`, POSIX `flock` locking, `ctl/` queue, `seen.json`, UI heartbeat, history pruning
- `core/src/collector.rs` — Exclusive-locked adaptive sampling daemon loop, child reaping for `notify-send`, `PR_SET_PDEATHSIG` sleep inhibitor, adaptive `active.json` flushing
- `core/src/main.rs` — CLI powering both the Plasma widget and terminal use
- `plasmoid/io.github.villenur.culprit/` — KDE Plasma 6 QML widget (`Backend`, `CulpritIcon`, `StripTimeline`, `AppRow`, `HistoryView`, 5 KCM config pages)

## How to verify a rebuild

1. `cd core && cargo fmt --check && cargo clippy --all-targets --locked -- -D warnings && cargo test --all-targets --locked`
2. `/usr/lib/qt6/bin/qmllint -I /usr/lib/qt6/qml plasmoid/io.github.villenur.culprit/contents/ui/*.qml`
3. `QT_QPA_PLATFORM=offscreen /usr/lib/qt6/bin/qmltestrunner -input tests/tst_logic.qml`
4. `bash -n install.sh uninstall.sh docs/make-picture.sh && ./install.sh --dry-run`
5. Live 10 s smoke test in a temporary `CULPRIT_STATE_DIR=/tmp/...` (never `~/.local/state/culprit`) confirming Culprit's own CPU stays under 3% of a core.
