# Culprit

**A KDE Plasma 6 panel widget that finds out which app uses your processor, memory, graphics card and laptop battery, and what caused a sudden spike.** It records only when you turn it on. OpenDeck plugins and system services are listed separately, and everything also works in the terminal.

> ## Made with AI
> **The code, tests, icons, and documentation here were written with AI assistants** (Google Antigravity / Gemini, then Claude) based on Ville's design, testing, and feedback.
>
> Don't assume that a person has checked every line. Look through the code before you run it, and expect mistakes. Culprit itself contains no AI and makes zero network connections.

| Light | Dark |
|---|---|
| ![The panel icon and pop-up in light colours](docs/light.png) | ![The panel icon and pop-up in dark colours](docs/dark.png) |

*The panel icon and the pop-up under it, rendered with made-up apps and spikes.*

## What it does

**Recording**

- **Runs only when you turn it on:** *Off*, *On* or *Set time*, which takes a clock time (`15:30`) or a length (`30m`, `2h`). When it's off, nothing runs in the background.
- **Goes on through sleep and Plasma restarts.** Each one starts a new part of the same session. Look at the whole session, one part or several. Time asleep isn't counted.
- **Never blocks sleep,** unless you turn that on in the settings.

**Finding the culprit**

- **The answer in one sentence:** which app stands out and why, such as "Web Browser stands out: 1 core full for 3 min", or "Nothing unusual".
- **Marks for what is easy to miss:** *1 core full* (part of the app runs as fast as one core can, which looks small in the total), *Memory growing* and *Always active* (hardly ever lets the processor rest, which uses battery on a laptop).
- **Shortages:** a line appears when memory or graphics memory is nearly full, or programs wait for the disk, with the app that uses the most. For the disk, an app is named only if it read or wrote at least 1 MB a second meanwhile.
- **Spikes:** both heavy use and sudden jumps of quiet apps, by app with the worst first, or in order of time. *Spike sensitivity* decides what counts: Low, Normal, High or your own limits. *Clear* can be undone.
- **One row for each app,** with all its processes together, also for Windows games in Proton or Wine. Click it for all the numbers.
- **One System row** for the services of the system and the desktop. It turns red when one of them stands out. Click it to see them, worst first.
- **OpenDeck plugins one by one,** with their own names and icons.
- **On a laptop:** battery used while awake and asleep, average watts, and an estimate of each app's share of the battery use.

**Following an app**

- **Pin** keeps an app at the top and follows it from session to session in Trends.
- **Focus** checks an app more often (every 0.5 s instead of 2 s) and shows its busiest threads, open files, and 3D and video use.
- **Ignore** hides an app and its spikes.
- Focus and Ignore last for the session, or for good with Ctrl+click. Pin always stays.

**History**

- **Sessions of 30 seconds or longer are saved,** and shorter ones if something stood out. Those where something stood out are kept for 30 days and quiet ones for 2. Both times can be changed. The ones you star or name are never deleted automatically.
- **Compare** two or more sessions, for example before and after an update. The oldest comes first.
- **Move a session to another computer:** open it in History and click *Export*, then *Import* the file in History there. Processor percentages can't be compared directly between two processors, but wake-ups and memory can.
- **Trends:** one line for each pinned or always focused app, earlier sessions on average → the latest.

## Limits

- **Tested systems:** a desktop PC with Arch Linux (CachyOS), KDE Plasma 6 and an AMD RX 7000 graphics card, and a laptop with the same system and Intel Arc graphics (`xe` driver), on battery and with a short sleep. A sleep long enough to lose charge is only tested with made-up data, and so are older Intel graphics (`i915`). Other distributions and Plasma 6 versions may work, but haven't been tested.
- **Own cost:** about 1% of one core on the desktop PC (some 590 processes) and under 2% on the laptop on battery, at the default speed. With Focus it depends on the app: about 3% for a browser with 20 processes, 5% for an app with 70.
- **Memory between exact readings:** the exact share of memory (PSS) is slow to read, so each process gets it when first seen, 5 seconds later and then once a minute (every 5 seconds with Focus). In between it is estimated.
- **Graphics use can appear late:** an app that starts using the GPU later in its life is noticed within 30 seconds. Its use until then is counted, spread over that time.
- **CPU % scale:** CPU percentages are of **all CPU cores combined** (`100%` = every core at 100%). On a CPU with 16 threads, one full thread is about 6%. That is why a sudden jump of a quiet app counts as a spike from 4.5%.
- **KWin and root processes:** Culprit runs unprivileged as your own user. KWin's own GPU usage and root-owned system services' DRM `fdinfo` / disk I/O counters cannot be read without root, so Culprit shows *not available* for their graphics use (or *at least* when only some of an app's processes can be read), and 0 for their disk use. The same goes for the few apps that protect themselves, such as password managers.
- **GPU engine labels & integrated GPUs:** On AMD RX 7000 GPUs, hardware video decode is reported on the same engine counter as encode, so Culprit labels combined hardware video time as **video**. Integrated GPUs have no dedicated VRAM, so Culprit displays **Shared GPU mem** (GTT) instead.
- **Wake-ups:** how often an app's threads are switched on or off a processor core each second (context switches). All threads are counted, for most apps every 10 seconds and once more when the recording ends.
- **The marks are estimates.** *1 core full*: a thread used at least 90% of a core for 10 seconds or more without a break. *Always active*: rests less than a tenth of the time, or 250 wake-ups a second or more; the mark goes away below 200. A new part of a session goes on from the previous one: an app that didn't have the mark there gets it from 300. *new* after it: the app didn't do this in your earlier sessions on this computer (shown from the fourth session of at least a minute). *Memory growing*: the lowest use of each 2 minutes has risen for at least 10 minutes, by 100 MB and a tenth or more. Memory counts as nearly full with under 8% available, graphics memory with under 5% (only AMD cards tell it).
- **Short sessions and shutdown:** A run shorter than **30 seconds** is saved only if something stood out in it, or you star or name it in History. A session ends when the computer is shut down, and doesn't go on after it. After a crash or a power cut it is saved without its last half a minute at most.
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

`culprit` is installed in `~/.local/bin`. If the terminal doesn't find it, add that folder to your `PATH`. The widget finds it either way.

```text
culprit status [--session ID] [--segment PARTS] [--ui-open] [--json]
culprit start [--for MIN] [--until UNIX_TS] [--persistent|--widget-only] [--inhibit-sleep] [--label TEXT]
culprit extend MIN
culprit stop | reset | clear-spikes | restore-spikes
culprit rules get | pin ID | unpin ID | focus ID | unfocus ID | ignore ID | unignore ID | forget ID | prune
culprit rules session-focus ID | session-unfocus ID | session-ignore ID | session-unignore ID [--session ID]
culprit rules set KEY VALUE
culprit history list | show ID | keep ID | unkeep ID | label ID TEXT | delete ID | prune [--json]
culprit history export ID FILE | import FILE
culprit compare BASE_ID ID1 [ID2 ...] [--json]
culprit trends [--app ID] [--json]
culprit report [--session ID] [--segment PARTS]
culprit plugins [--json]
```

- `PARTS` are the parts of a session, **counted from 0**: one (`2`), several (`0,2`) or a range (`0-3`).
- The `session-` rules last for the current session, or change a saved one with `--session`.
- `restore-spikes` undoes the latest `clear-spikes` of the running session.
- `rules set` changes a setting. Keys and defaults: `sensitivity normal` (`low`, `normal` or `high`; sets the five limits `cpu_spike_pct 30`, `gpu_spike_pct 40`, `anomaly_cpu_pct 4.5`, `anomaly_gpu_pct 12` and `spike_min_secs 2`), `normal_ms 2000`, `focus_ms 500`, `persistent true`, `inhibit_sleep false`, `notify_spikes false`, `retention_days 30`, `quiet_days 2`, `track_trends true`, `forget_inactive_days 30`. Days: `0` = always.
- `rules prune` removes apps not seen for `forget_inactive_days` from the list of known apps, and `history prune` removes old sessions. Both also happen by themselves when a recording ends.

## Privacy

Culprit has no network access and sends nothing anywhere. Local state stays on your computer with permissions `0700` / `0600` under `~/.local/state/culprit/`:

- `rules.json` — pinned, focused, and ignored app IDs and monitoring settings
- `seen.json` — the ID, name, kind, and last-seen time of each app found during monitoring and in how many sessions it was always active (removed after 30 days without the app, changeable)
- `active.json` — current or most recent session summary
- `sessions/*.json` — saved session summaries (deleted after the times chosen in the settings, unless starred or named)
- `trends.json` — compact per-session summary points for pinned and focused apps

*Copy report* redacts your username, hostname, and home path from the text, but app names, OpenDeck plugin names, and session labels remain — review reports before sharing them publicly. *Export* writes the whole session to a file you choose: names of apps, processes and threads, and the session's name, but no paths. Your username and hostname are replaced, as in a report. See [SECURITY.md](SECURITY.md) for more details.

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
