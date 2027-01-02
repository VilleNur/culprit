# Rebuilding Culprit

What Culprit is for and why it is designed this way, so any part can be cleanly understood or rebuilt.

## Goal

A quiet, on-demand KDE Plasma 6 resource & spike monitor for both a desktop PC (AMD GPU) and a laptop (Intel `xe` iGPU + battery) that sits completely idle until started, surfaces long-term app & OpenDeck plugin usage for optimization, and catches sudden culprits while keeping its own CPU cost under 3% of a single core (without Focus).

## Key decisions

| Decision | Why |
|---|---|
| Zero external Rust crate dependencies (`std` only, MSRV 1.88) | Builds offline in < 1 s, zero supply-chain risk, easy to audit, works cleanly across rolling-release updates |
| Plasmoid ID `io.github.villenur.culprit`, theme icon in `metadata.json` | Stable reverse-DNS ID prevents Plasma from dropping the widget; using a theme icon name (`utilities-system-monitor-symbolic`) ensures the *Add Widgets* list renders an icon cleanly while `CulpritIcon.qml` draws the custom panel icon |
| Segmented sessions (`segments[]`) without manual Pause/Split buttons | Persistent runs survive Plasma restarts and sleep while cleanly cutting parts (`......!...!......`) automatically at real boundaries without cluttering the UI (reboots do not resume an old run) |
| Exclusive `flock` (`collector.lock`) + `systemd-run --user --unit=culprit-collector` with `--setenv` | Prevents duplicate collectors, forwards `CULPRIT_STATE_DIR` / `XDG_STATE_HOME` / `XDG_CONFIG_HOME` / `CULPRIT_OPENDECK_DIR`, never falls back to detached spawn when the unit already exists, and clears stale `ctl/` files on startup |
| Queued `ctl/` directory + locked `rules.json` (`rules.lock`) + separate `seen.json` | Eliminates lost clicks on rapid Pin/Focus/Ignore toggles and prevents collector writes from clobbering user settings |
| Adaptive `active.json` save cadence (`--ui-open`) + file-count `history_count` | Writes `active.json` every 2 s while the pop-up is open and every 30 s while closed (cutting background SSD writes ~15x), and counts `sessions/*.json` without parsing every file |
| Strictly sleep-safe by default; one tickbox with a warning + `PR_SET_PDEATHSIG` for `inhibit_sleep` | Off unless ticked; an extra "unlock" tickbox and a permanent message only added clutter. If enabled, `systemd-inhibit` dies automatically via `PR_SET_PDEATHSIG(SIGTERM)` if the collector ever crashes |
| Slow readings on a timer per process: PSS (`smaps_rollup`) and the search for graphics files | Reading both for every process on every tick took ~22% of a core. Each process gets them on first sight, 5 s later, then every 60 s (PSS, 5 s with Focus, 5 min while its RSS stays within 1%) and 30 s (search). One shared timer was wrong: ticks that read only the focused apps used up everyone's turn. PSS is scaled with RSS in between |
| Only `stat` for every process on every tick. Disk use and wake-ups after a process has run, otherwise every 10 s | Four files for ~590 processes were most of the cost, and over half of those are kernel threads without memory, files or graphics. `stat` also has the RSS and the number of threads. 1.39% → 0.65% of a core with the same numbers |
| One more reading when a recording ends, only for wake-ups and disk use (`add_late_counts`) | They would lack up to the last 10 s. Nothing else is taken from it: so soon after the previous reading, percentages would be false peaks |
| The recorder sleeps until its next check or a click (`ClickWaiter`, inotify on `ctl/`) | It looked for clicks five times a second. Now it wakes itself 0.5 times a second instead of 5, which matters on battery. Without inotify it does as before |
| Remember which open files are graphics clients (`DrmState.files`), one per client | Reading every `fdinfo` file of ~70 known processes every 2 s was half of the total cost (4.4% of a core, now 2.0%). When a remembered file is closed or belongs to something else, all files are checked again at once |
| Graphics counters per client, with the time of the reading and of the last full search | One total per process gave a client found 30 s late all its use in one tick: a steady 5% showed as a 50% peak and a false spike. Now it is spread over the time since the last search. More use than fits in that time means an old client handed over by another process: only a starting point |
| Counters that weren't read are unknown, never 0 | Otherwise the first real reading counts the whole life of the process (gigabytes of disk use, or 375,000 switches/s after a click on Focus) |
| Real AMD `amdgpu`, Intel `i915`, and Intel `xe` DRM `fdinfo` | Parses `drm-engine-*` on AMD/i915 and `drm-cycles-*` / `drm-total-cycles-*` + `drm-engine-capacity-*` on Intel `xe`; labels combined video engines as `video` (RX 7000 reports decode under enc); exposes `drm-resident-gtt` as shared GPU memory on iGPUs; treats unread DRM as `None` (unknown) rather than 0 |
| Live spike reporting + `starttime` burst capture + `live_keys` pruning | Spikes report once when `min_secs` is reached, update peak/duration in place while active, and close when the app exits; `cut_segment` respects `min_secs`; processes started after the previous **full** scan count from 0 (with the previous tick, everything started between two full scans was lost while an app was focused); *Clear* also forgets a spike still going on; `prev_procs` is pruned via `live_keys` even in `focus_only` mode |
| 3-layer grouping: OpenDeck `.sdPlugin` (exe or OpenDeck descent only) → systemd cgroup (Proton `.exe` preference, no interpreter `.desktop` indexing) → desktop/exe | Prevents unrelated editors with `.sdPlugin` in cwd/args from matching a plugin, names Proton games by their real `.exe` rather than `python3`, never derives app names from inline code, also in joined options such as `perl -ne`, and rolls OS plumbing into one alert-highlighting `System` row |
| Per-part active battery drain + on-battery-only energy share | Counts drops only while discharging, so charging in between hides nothing. Sleep drain is shown separately and counted only between two adjacent parts with a sleep between them. Bases app battery share strictly on work done while discharging |
| Focus and Ignore for one session (click) or for good (Ctrl+click); Pin always for good | Focus is for looking into one run, and an accidental Ignore shouldn't hide an app forever. A pin is what makes trends work, so it stays. The session's own rules are saved in the session (`session_focused`, `session_ignored`); a message with *Always* and *Undo* tells about it at the first click. Trends follow only the permanent rules |
| One Record row: *Off*, *On*, *Set time* | *Set time* takes `15:30` or `30m`/`2h`, which made the two `+15 min`/`+1 h` buttons and their two settings unnecessary |
| Views *Grouped* and *Individual* | They were *Apps* and *All*, but the first one shows plugins and System too |
| Seen apps are forgotten after `forget_inactive_days` (30), with a control command for a running collector | The collector has its own list and would write removed apps back. Names kept in `rules.json` by early versions are moved to `seen.json` and dated once |
| The pop-up remembers the last view, sorting and spike list (`lastView`, `lastSort`, `lastSpikeView`, not in the settings) | Three "default" settings said the same with more work. The *Actions menu* row style went too: the icons do the same with fewer clicks |
| *Spike sensitivity* Low/Normal/High/Custom (`SENSITIVITY` in `model.rs`) | Five numbers were hard to choose. The level isn't saved: it follows from the limits, so both can never disagree |
| *Clear* spikes has *Undo* (`Segment.cleared`) | Kept with the running session until it ends or the next Clear. A spike still going on is moved to its new place in the list |
| No *Refresh*, *Clean up now* or *Remove expired now* buttons | All of it happens by itself; the History list also reloads when a session ends |
| Trends: one line per app, earlier runs on average → latest run | A list of single runs had to be compared by eye. Colour only from 15% and 2 s/hour, smaller differences are noise. Single runs are in the tooltip |
| A pinned *System* is one line in Trends (2027-01-02) | Each session added a line per service, 62 in one test. The sum is saved as `group:system`. A service pinned by itself still has its own line |
| The panel follows the running session, also while a saved one is open (`live` in `status --json`, 2027-01-02) | The icon looked as if nothing was recorded, and a middle-click ran `start`, which removed the end time instead of stopping. Only a spike that began later than the last one is new, so coming back from a saved session or *Undo* doesn't bring up a hidden panel |
| *Show more* adds 50 rows at a time and tells that number (2027-01-02) | It promised 78 and showed 48. 200 apps at once stopped the panel for 3 seconds, 50 take half a second |
| "Wake-ups" for context switches everywhere shown | There were three names for it. `wakeups_*` in the files stays |
| `Hint.qml` has a preferred width | A long text made the whole settings form wider than the window |
| Wake-ups of all threads, every 10 s per process (also right after a process with one thread has run) | Counting only the main thread showed OpenDeck at 21/s when the real number was 293/s. All 3,300 threads take 0.04 s to read. `schedstat` would be a third faster but needs a second way for kernels without it. Older sessions and trends lack `wakeups_all_threads` and count as unknown |
| A full core is found from the threads, read only when the process used 85% of a core since its last reading | One full thread is 6% on 16 threads and isn't a jump if it was so from the start. Reading the threads of everything on every tick would cost too much |
| *Memory growing* compares the lowest use of 2-minute windows, 5 rises in a row | Normal ups and downs and one opened file don't count. The mark goes when the growth stops |
| *Always active* stays on a computer without a battery too | Suggested hiding it there as noise. Ville kept it: knowing what is normal on one computer helps to find the problem on the other |
| Two limits for *Always active*: 250 wake-ups/s to get it, 200 to keep it (90% and 80% of the time) | One app was at 228 and then 255, so its mark came and went |
| *Always active · new*, from counts per app in `seen.json` (`active_sessions`, `calm_sessions`) | Saved sessions are deleted after days, and reading them all is slow. Counts stay. A recording that was cut off isn't counted |
| *Always active* from the time with over 1% of a core, or 250 wake-ups/s | Processor use alone misses apps that wake up often for tiny jobs. Checked on a real laptop on 2027-01-01: the limits were right |
| A new part remembers whether an app was *always active* (300 wake-ups/s or 95% of the time to get the mark after a calm part), and every counter is read right after a cut | On the laptop, an app had the mark in the second part but not in the first, with 244 wake-ups/s in both: a short peak in the first minute was enough. The first 10 s of wake-ups of a part were also missed |
| *Not available* or *at least* when the system hides an app's graphics use (`gpu_unreadable`) | KWin and root services showed 0%, which looked measured. The state is the latest one, so a helper that ran for a moment with other rights doesn't mark the app for good |
| `culprit compare` leaves out changes in percent between two computers, like the pop-up | The same work is a different share of another processor |
| Shortages: `MemAvailable`, `/proc/pressure`, amdgpu `mem_info_vram_*`; the app that used the most *during* the shortage | Read on full scans only. Cards with under 2 GB of their own memory are skipped: integrated graphics always have it nearly full |
| A wake-up weighs 30 µs of a core in the battery estimate (was 150) | The old weight was for main threads only, about a tenth of the real number |
| The answer sentence (`Logic.answer`) scores each app's reasons and shows the two worst | "Nothing unusual" is hidden during a shortage, because it would contradict it. Never resting is a reason only on battery |
| *Battery* sorting only with a battery; estimated from all use when nothing was used on battery | Without this the list would have no order when plugged in |
| Star and name only in History; its first row is the running session | They are used rarely, and took space in the main view all the time. A run under 30 s that has stopped is shown there too, so it can still be saved |
| The list of saved sessions depends on the running session's id only | The session changes every 2 s, and a new list rebuilds the rows and wipes a name being typed |
| The timer's tooltip has the start time; the status line shows only a name, blocked sleep, an error, or that it's off or stopped | "Recording since 13:58" repeated the timer next to it |
| Rows leave out processor use that rounds to 0.0% and wake-ups under 100/s | They said nothing and filled the list. The details still have both |
| Sessions where something stood out are kept 30 days, quiet ones 2; starred or named ones always (`findings.rs`) | One time for all kept a pile of sessions with nothing in them. What counts is the same as in the answer sentence (`reasonsToSuspect` in logic.js has the same limits: change both), plus shortages of 30 s or more. Three spikes of one app count, one or two don't |
| Old `rules.json` without `quiet_days`: 7 days (the old default) becomes 30 and 2, a chosen time stays, 0 keeps everything | Nobody who chose a time or "never" should lose sessions sooner than they asked for, except quiet ones |
| A recording that was cut off is saved by the next `status` or `start` (`finish_cut_off`) | It stayed in `active.json` only, and the next start overwrote it. Done only when the state isn't "stopped", so one deleted in History doesn't come back |
| Errors of a click have their own message for 10 s (`actionError`) | They were wiped by the next update after 0.3 s, so a failed click looked like nothing happened. They go away earlier with their close button or when the view changes: "already in History" stayed on after leaving History |
| History is read again only after a change to it, not after every click | It parses every saved session. With more days kept that adds up |
| Number lists in the settings are `ChoiceBox`, which adds the value in use if it isn't a choice | With `retention_days 3` the list showed "30 days (default)" as chosen |
| The arrow in a saved session goes back to History, *Close* to the current view | Both did the same |
| Words: *recording* is the act, *session* what it makes, *part* a piece of it | The texts mixed run, session and monitoring |
| *Compare* on each session, always oldest → newer | *Baseline* and *+ Compare* needed a tooltip to understand. The order of clicks doesn't matter. The `compare` command still takes the first one as the base |
| In a comparison, an app that wasn't running shows "–" and comes after the others | It showed a green "-100%", as if it had got better |
| *Export* in an opened session, *Import* in History (`transfer.rs`) | For comparing two computers. A sixth button on every History row left too little room for the text. An imported session arrives starred, is marked *imported*, gets `-imported` after its ID and never goes into trends or the counts for *new* |
| No green or red between different computers, and a note about percentages | The same work is another percentage on another processor |
| An app is named for disk waits only from 1 MB/s during them, and a wait without a name doesn't make a session important | A session blamed an app for 42 s of waiting with 2 MB, the most of very little. The limit is an estimate |
| No sorting by CPU time | It gave the same order as CPU %: both are divided by the same session time. The number 1 in saved settings now means CPU |
| The two menus above the app list have sizes of their own | Plasma's menu creates its background while working out its size, and logged a binding loop each time the pop-up was made |
| Names are plain text everywhere, and an imported file loses its `<` | Qt shows a text with tags as formatted text, so a name could have fetched a picture from the web |
| No setting for checking only focused apps (`focus_only`) | It saved little and hid the real culprit. Between the full scans only focused apps are checked anyway |
| The icon is an empty magnifying glass unless it is recording (2027-01-01) | It stayed orange and red after a recording with spikes was stopped, and looked as if it was running or something was wrong now. The spikes are still in the pop-up |
| Brief 6-second `NeedsAttentionStatus` pulse + keyed in-place `ListModel`s | Prevents auto-hide panels from sticking open after a spike, while in-place `ListModel` updates keep expanded cards and tooltips rock-solid across refreshes |
| Report redaction of `$USER`, hostname, and `$HOME` | Strips obvious local identifiers from copied reports while clearly asking users to review app names and labels before sharing |

## Architecture

- `core/src/json.rs` — Dependency-free RFC 8259 JSON parser/serializer
- `core/src/model.rs` — Session, Segment, AppMetrics, SpikeEvent, Rules, TrendPoint, active/sleep battery summary, on-battery share estimation
- `core/src/opendeck.rs` — OpenDeck `.sdPlugin/manifest.json` discovery & strict process matching
- `core/src/desktop.rs` — `.desktop` resolution, systemd cgroup parsing, Proton `.exe` extraction, structural System classification
- `core/src/sensors.rs` — Injectable `/proc` & `/sys` reader (CPU, cached PSS/RSS, AMD/i915/xe DRM `fdinfo`, I/O, wake-ups of all threads, shortages, focused threads/FDs, laptop battery, `plasmashell` PID, `ppid` OpenDeck ancestry)
- `core/src/session.rs` — Persistent per-process baselines, `xe` cycle deltas, live spike tracker, segment cutting, multi-session comparison, trends, redacted reports
- `core/src/transfer.rs` — Export and import of a session, with the checks for a file from elsewhere
- `core/src/storage.rs` — Atomic `0700`/`0600` persistence under `~/.local/state/culprit/`, POSIX `flock` locking, `ctl/` queue, `seen.json`, UI heartbeat, history pruning
- `core/src/measure_tests.rs` — tests of the whole chain with a made-up `/proc`: one for each measuring error found so far
- `core/src/collector.rs` — Exclusive-locked adaptive sampling daemon loop, child reaping for `notify-send`, `PR_SET_PDEATHSIG` sleep inhibitor, adaptive `active.json` flushing
- `core/src/main.rs` — CLI powering both the Plasma widget and terminal use
- `plasmoid/io.github.villenur.culprit/` — KDE Plasma 6 QML widget (`Backend`, `CulpritIcon`, `StripTimeline`, `AppRow`, `HistoryView`, 5 KCM config pages)

## How to verify a rebuild

1. `cd core && cargo fmt --check && cargo clippy --all-targets --locked -- -D warnings && cargo test --all-targets --locked`
2. `/usr/lib/qt6/bin/qmllint -I /usr/lib/qt6/qml plasmoid/io.github.villenur.culprit/contents/ui/*.qml`
3. `QT_QPA_PLATFORM=offscreen /usr/lib/qt6/bin/qmltestrunner -input tests`, and `tests/tst_controls.qml` again with `LC_NUMERIC=fi_FI.UTF-8`
4. `bash -n install.sh uninstall.sh docs/make-picture.sh && ./install.sh --dry-run`
5. Live 10 s smoke test in a temporary `CULPRIT_STATE_DIR=/tmp/...` (never `~/.local/state/culprit`) for the program, 60 s for its cost (about 0.7% of a core without Focus; Focus: 2.6% for a busy browser with 21 processes, 5% for an app with 74). Compare a change with the old version at the same time, both cost and numbers. Name the test binary exactly `culprit`, or it won't recognise itself in the list.
6. On a real laptop: a session on battery with a video playing and one sleep in the middle. Done on 2027-01-01 (Intel Arc, `xe`): watts within 2% of the battery's own log, sleep in a part of its own, video decoding seen, 1.6-1.8% of a core. Not tested: a sleep long enough to lose charge.
