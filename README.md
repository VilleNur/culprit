# Culprit

**A quiet KDE Plasma 6 panel widget and CLI that sits completely idle until you start a monitoring session — then tracks which apps, OpenDeck plugins, and system services use your CPU, memory, GPU, and laptop battery over time, and catches what caused sudden spikes.**

> ## Made with AI
> **The code, tests, icons, and documentation here were written with AI assistants** (Google Antigravity / Gemini, then Claude) based on Ville's design, testing, and feedback.
>
> Don't assume that a person has checked every line. Look through the code before you run it, and expect mistakes. Culprit itself contains no AI and makes zero network connections.

| Light | Dark |
|---|---|
| ![The panel icon and pop-up in light colours](docs/light.png) | ![The panel icon and pop-up in dark colours](docs/dark.png) |

*The panel icon and the pop-up under it, rendered with made-up apps and spikes.*

## What it does

- **Zero overhead while idle.** Nothing runs in the background when Monitoring is `Off`. While recording, the collector takes about 2% of a single core with some 500 processes running, and shows its own usage in the list. Focus on a very large app costs more: see the limits below.
- **Segmented persistent runs (`......!...!......`).** By default, sessions survive Plasma restarts and sleep, cleanly starting a new part after sleep or a Plasma restart so you can inspect either the whole run or any single part. (Switchable to widget-only lifetime in settings.)
- **Strictly sleep-safe by default.** Never blocks sleep or screen lock; suspend gaps are detected via kernel boottime and excluded from averages and active battery drain. An explicitly locked, opt-in setting exists if you ever intentionally want to block sleep during a run.
- **Smart process grouping & rolled-up System row.** Groups multi-process apps and helpers via systemd cgroups (`/proc/<pid>/cgroup`) and Proton/Wine `.exe` names, showing `Grouped processes` when you click an app. OS/desktop plumbing services roll up into one **System** row that highlights in red when a service inside it spikes or runs hot — click it to inspect individual system services sorted worst-first.
- **OpenDeck plugins broken out individually.** Reads `manifest.json` from `~/.config/opendeck/plugins/*.sdPlugin/` and tracks each plugin (plus child processes spawned under OpenDeck) with its real name and icon — separately from OpenDeck itself.
- **The answer in one sentence.** The top of the pop-up says which app stands out and why, such as "Web Browser stands out: 1 core full for 3 min", or "Nothing unusual".
- **Marks for what is easy to miss:** *1 core full* (a part of the app runs as fast as one core can, which looks small in the total), *Memory growing* and *Always active* (hardly ever lets the processor rest, which costs battery on a laptop).
- **Shortages of the whole computer.** A line appears when memory or graphics memory is nearly full, or programs wait for the disk, with the app that uses the most.
- **One-row timer.** *Off*, *On* or *Set time*: type a clock time (`15:30`) or a length (`30m`, `2h`).
- **Focus mode for optimization.** Focusing on 1–3 apps checks them faster (default `0.5 s` instead of `2 s`) and records deeper details: busiest threads, wake-ups of all threads, disk read/write, open file counts, and GPU engine splits (3D / video).
- **Grouped worst-first spike catcher.** Groups spikes per app/plugin with the worst culprits first (click any culprit to inspect its individual timestamped spikes), or flip to chronological timeline view. *Clear* can be undone. One setting, *Spike sensitivity*, decides what counts: Low, Normal, High or your own limits. Reports live spikes as soon as the minimum duration is reached and updates peak/duration while they last. Catches both heavy bursts and sudden jumps from quiet apps.
- **Desktop + Laptop aware.** Reads per-app GPU & memory from Linux DRM `fdinfo` on AMD (`amdgpu`), Intel `xe` (`drm-cycles-*` + shared GPU memory), and Intel `i915` without `sudo`. On laptops, records active battery drain (with sleep loss shown separately), average watts, and estimated per-app battery share based strictly on time spent on battery.
- **History, Baseline comparison & trends.** Saves sessions of 30 seconds or longer, and shorter ones in which something stood out. Sessions in which something stood out are kept for 30 days and quiet ones for 2 (both can be changed); the ones you star or name are never deleted automatically. Comes with names, **Baseline** comparison against one or more runs, and trends for pinned and always focused apps, one line each: earlier runs on average → latest run.
- **Quiet hover & inline controls.** Hovering over the panel icon shows nothing by default (configurable). Inline **Pin**, **Focus**, and **Ignore** buttons sit on every row. The pop-up remembers the view, sorting and spike list you used last. **Focus** and **Ignore** last for the current session; Ctrl+click keeps them for good. **Pin** always stays.

## What to expect & known limits

- **Tested systems:** a desktop PC with Arch Linux (CachyOS), KDE Plasma 6 and an AMD RX 7000 graphics card. **Not tested on a real laptop yet:** battery, sleep and Intel graphics are only tested with made-up data. Other distributions and Plasma 6 versions may work, but haven't been tested.
- **Own cost:** about 2% of one core normally, measured with some 500 processes at the default speed. With Focus it depends on the app: about 2% for a browser with 20 processes, 8% for an app with 70.
- **Memory between exact readings:** the exact share of memory (PSS) is slow to read, so each process gets it when first seen, 5 seconds later and then once a minute (every 5 seconds with Focus). In between it is estimated.
- **Graphics use can appear late:** an app that starts using the GPU later in its life is noticed within 30 seconds. Its use until then is counted, spread over that time.
- **CPU % scale:** CPU percentages are of **all CPU cores combined** (`100%` = every core at 100%). On a 16-thread CPU, one pegged thread is ~6.2%, which is why the default sudden-jump threshold for quiet apps is `4.5%`.
- **KWin and root processes:** Culprit runs unprivileged as your own user. KWin's own GPU usage and root-owned system services' DRM `fdinfo` / disk I/O counters cannot be read without root, so those fields stay at 0 for them.
- **GPU engine labels & integrated GPUs:** On AMD RX 7000 GPUs, hardware video decode is reported on the same engine counter as encode, so Culprit labels combined hardware video time as **video**. Integrated GPUs have no dedicated VRAM, so Culprit displays **Shared GPU mem** (GTT) instead.
- **Wake-ups:** how often an app's threads are switched on or off a processor core each second (context switches). All threads are counted, every 10 seconds for apps without Focus. Sessions saved before this was so show none.
- **The marks are estimates.** *1 core full*: a thread used at least 90% of a core for 10 seconds or more without a break. *Always active*: rests less than a tenth of the time, or 250 wake-ups a second or more. *Memory growing*: the lowest use of each 2 minutes has risen for at least 10 minutes, by 100 MB and a tenth or more. Memory counts as nearly full with under 8% available, graphics memory with under 5% (only AMD cards tell it).
- **Short runs & reboots:** A run shorter than **30 seconds** is saved only if something stood out in it, or you star or name it in History. Persistent runs survive Plasma restarts and sleep, but do not resume automatically across a full reboot.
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
culprit status [--session ID] [--segment PARTS] [--ui-open] [--json]
culprit start [--for MIN] [--until UNIX_TS] [--persistent|--widget-only] [--inhibit-sleep] [--label TEXT]
culprit extend MIN
culprit stop | reset | clear-spikes | restore-spikes
culprit rules get | pin ID | unpin ID | focus ID | unfocus ID | ignore ID | unignore ID | forget ID | prune
culprit rules session-focus ID | session-unfocus ID | session-ignore ID | session-unignore ID [--session ID]
culprit rules set KEY VALUE
culprit history list | show ID | keep ID | unkeep ID | label ID TEXT | delete ID | prune [--json]
culprit compare BASE_ID ID1 [ID2 ...] [--json]
culprit trends [--app ID] [--json]
culprit report [--session ID] [--segment PARTS]
culprit plugins [--json]
```

- `PARTS` are the parts of a session, **counted from 0**: one (`2`), several (`0,2`) or a range (`0-3`).
- The `session-` rules last for the current session, or change a saved one with `--session`.
- `restore-spikes` undoes the latest `clear-spikes` of the running session.
- `rules set sensitivity low|normal|high` sets all five spike limits at once.
- `rules prune` removes the apps not seen for `forget_inactive_days` days (default 30, `0` = never). It also happens by itself when a session ends. Apps with a Pin, Focus or Ignore rule always stay. Change the time with `culprit rules set forget_inactive_days 90`.

## Privacy

Culprit has no network access and sends nothing anywhere. Local state stays on your computer with permissions `0700` / `0600` under `~/.local/state/culprit/`:

- `rules.json` — pinned, focused, and ignored app IDs and monitoring settings
- `seen.json` — the ID, name, kind, and last-seen time of each app found during monitoring (removed after 30 days without the app, changeable)
- `active.json` — current or most recent session summary
- `sessions/*.json` — saved session summaries (deleted after the times chosen in the settings, unless starred or named)
- `trends.json` — compact per-session summary points for pinned and focused apps

*Copy report* redacts your username, hostname, and home path from the text, but app names, OpenDeck plugin names, and session labels remain — review reports before sharing them publicly. See [SECURITY.md](SECURITY.md) for more details.

## Found a bug?

**Bug reports are welcome, code contributions are not:** this is a personal project. See [CONTRIBUTING.md](CONTRIBUTING.md).

## Tests

The test suite uses synthetic `/proc` and `/sys` fixtures in temporary directories and never touches `~/.local/state/culprit`.

```bash
cd core && cargo fmt --check && cargo clippy --all-targets --locked -- -D warnings && cargo test --all-targets --locked
QT_QPA_PLATFORM=offscreen /usr/lib/qt6/bin/qmltestrunner -input tests
LC_NUMERIC=fi_FI.UTF-8 QT_QPA_PLATFORM=offscreen /usr/lib/qt6/bin/qmltestrunner -input tests/tst_controls.qml
bash -n install.sh uninstall.sh docs/make-picture.sh
```

## Licence

[MIT](LICENSE)
