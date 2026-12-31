# Culprit

**A quiet KDE Plasma 6 panel widget and CLI that sits completely idle until you start a monitoring session — then tracks which apps, OpenDeck plugins, and system services use your CPU, memory, GPU, and laptop battery over time, and catches what caused sudden spikes.**

> ## Made with AI
> **The code, tests, icons, and documentation here were written with an AI assistant** (Google Antigravity / Gemini) based on Ville's design, testing, and feedback.
>
> Don't assume that a person has checked every line. Look through the code before you run it, and expect mistakes. Culprit itself contains no AI and makes zero network connections.

| Light | Dark |
|---|---|
| ![The panel icon and pop-up in light colours](docs/light.png) | ![The panel icon and pop-up in dark colours](docs/dark.png) |

*The panel icon and the pop-up under it, rendered with made-up apps and spikes.*

## What it does

- **Zero overhead while idle.** Nothing runs in the background when Monitoring is `Off`. While recording, the Rust collector stays under ~3% of a single core (and shows its own usage in the list).
- **Segmented persistent runs (`......!...!......`).** By default, sessions survive Plasma restarts and sleep, cleanly starting a new part after sleep or a Plasma restart so you can inspect either the whole run or any single part. (Switchable to widget-only lifetime in settings.)
- **Strictly sleep-safe by default.** Never blocks sleep or screen lock; suspend gaps are detected via kernel boottime and excluded from averages and active battery drain. An explicitly locked, opt-in setting exists if you ever intentionally want to block sleep during a run.
- **Smart process grouping & rolled-up System row.** Groups multi-process apps and helpers via systemd cgroups (`/proc/<pid>/cgroup`) and Proton/Wine `.exe` names, showing `Grouped processes` when you click an app. OS/desktop plumbing services roll up into one **System** row that highlights in red when a service inside it spikes or runs hot — click it to inspect individual system services sorted worst-first.
- **OpenDeck plugins broken out individually.** Reads `manifest.json` from `~/.config/opendeck/plugins/*.sdPlugin/` and tracks each plugin (plus child processes spawned under OpenDeck) with its real name and icon — separately from OpenDeck itself.
- **Focus mode for optimization.** Focusing on 1–3 apps checks them faster (default `0.5 s` instead of `2 s`) and records deeper details: busiest threads, all-thread context switches/s, disk read/write, open file counts, and GPU engine splits (3D / video).
- **Grouped worst-first spike catcher.** Groups spikes per app/plugin with the worst culprits first (click any culprit to inspect its individual timestamped spikes), or flip to chronological timeline view. Reports live spikes as soon as the minimum duration is reached and updates peak/duration while they last. Catches both heavy bursts and sudden jumps from quiet apps.
- **Desktop + Laptop aware.** Reads per-app GPU & memory from Linux DRM `fdinfo` on AMD (`amdgpu`), Intel `xe` (`drm-cycles-*` + shared GPU memory), and Intel `i915` without `sudo`. On laptops, records active battery drain (with sleep loss shown separately), average watts, and estimated per-app battery share based strictly on time spent on battery.
- **History, Baseline comparison & trends.** Auto-saves sessions of 30 seconds or longer (or any session starred with *Keep*), with configurable retention (default 1 week), labels, **Baseline** comparison against one or more runs, and compact trends for pinned and focused apps.
- **Quiet hover & inline controls.** Hovering over the panel icon shows nothing by default (configurable). Inline **Pin**, **Focus**, and **Ignore** buttons sit on every row (or switch to a compact *Actions* menu). Default sort is **Smart**.

## What to expect & known limits

- **Tested systems:** tested on two Arch Linux (CachyOS) computers with KDE Plasma 6 — a desktop PC (AMD RX 7000 series / `amdgpu`) and a laptop (Intel Core Ultra / `xe` iGPU + battery). Other distributions and Plasma 6 versions may work, but haven't been tested.
- **CPU % scale:** CPU percentages are of **all CPU cores combined** (`100%` = every core at 100%). On a 16-thread CPU, one pegged thread is ~6.2%, which is why the default sudden-jump threshold for quiet apps is `4.5%`.
- **KWin and root processes:** Culprit runs unprivileged as your own user. KWin's own GPU usage and root-owned system services' DRM `fdinfo` / disk I/O counters cannot be read without root, so those fields stay at 0 for them.
- **GPU engine labels & integrated GPUs:** On AMD RX 7000 GPUs, hardware video decode is reported on the same engine counter as encode, so Culprit labels combined hardware video time as **video**. Integrated GPUs have no dedicated VRAM, so Culprit displays **Shared GPU mem** (GTT) instead.
- **Context switches:** On normal ticks, context switches (`ctx/s`) are read from each process's main thread (`/proc/<pid>/status`) to stay fast; focused apps sum all threads (`/proc/<pid>/task/*/status`).
- **Short runs & reboots:** Runs shorter than **30 seconds** aren't auto-saved unless starred with *Keep*. Persistent runs survive Plasma restarts and sleep, but do not resume automatically across a full reboot.
- **English only.** This is a hobby project, not affiliated with KDE or OpenDeck.

## Requirements, install, and update

Requires **KDE Plasma 6** and **Rust 1.88+** (`cargo`). Zero external Rust crates are downloaded — `culprit` builds completely offline using only the Rust standard library.

```bash
git clone https://github.com/VilleNur/culprit.git
cd culprit
./install.sh
```

The first time, right-click your panel → *Add or Manage Widgets* → **Culprit**.

To update, pull the latest changes, re-run `./install.sh`, and restart Plasma when convenient (your rules and history are kept):

```bash
git pull
./install.sh
systemctl --user restart plasma-plasmashell
```

Use `./install.sh --dry-run` to build and verify without installing.

## Uninstall

Remove the widget from your panel, then run:

```bash
./uninstall.sh
```

Add `--purge` to also delete `~/.local/state/culprit` (rules, saved sessions, and trends):

```bash
./uninstall.sh --purge
```

## Terminal commands

```text
culprit status [--session ID] [--segment N] [--ui-open] [--json]
culprit start [--for MIN] [--until UNIX_TS] [--persistent|--widget-only] [--inhibit-sleep] [--label TEXT]
culprit extend MIN
culprit stop | reset | clear-spikes
culprit rules get | pin ID | unpin ID | focus ID | unfocus ID | ignore ID | unignore ID | forget ID
culprit rules set KEY VALUE
culprit history list | show ID | keep ID | unkeep ID | label ID TEXT | delete ID | prune [--json]
culprit compare BASE_ID ID1 [ID2 ...] [--json]
culprit trends [--app ID] [--json]
culprit report [--session ID] [--segment N]
culprit plugins [--json]
```

## Privacy

Culprit has no network access and sends nothing anywhere. Local state stays on your computer with permissions `0700` / `0600` under `~/.local/state/culprit/`:

- `rules.json` — pinned, focused, and ignored app IDs and monitoring settings
- `seen.json` — app IDs and display names discovered during monitoring
- `active.json` — current or most recent session summary
- `sessions/*.json` — saved session summaries (auto-pruned after your chosen retention period unless starred with *Keep*)
- `trends.json` — compact per-session summary points for pinned and focused apps

*Copy report* redacts your username, hostname, and home path from the text, but app names, OpenDeck plugin names, and session labels remain — review reports before sharing them publicly. See [SECURITY.md](SECURITY.md) for more details.

## Found a bug?

**Bug reports are welcome, code contributions are not:** this is a personal project. See [CONTRIBUTING.md](CONTRIBUTING.md).

## Tests

The test suite uses synthetic `/proc` and `/sys` fixtures in temporary directories and never touches `~/.local/state/culprit`.

```bash
cd core && cargo fmt --check && cargo clippy --all-targets --locked -- -D warnings && cargo test --all-targets --locked
QT_QPA_PLATFORM=offscreen /usr/lib/qt6/bin/qmltestrunner -input tests/tst_logic.qml
bash -n install.sh uninstall.sh docs/make-picture.sh
```

## Licence

[MIT](LICENSE)
