//! Resolves Linux process names and executables into clean human app names and icons.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::model::AppKind;
use crate::opendeck::OpenDeckCatalog;

#[derive(Clone, Debug)]
pub struct DesktopEntry {
    pub name: String,
    pub icon: String,
}

#[derive(Clone, Debug, Default)]
pub struct DesktopCatalog {
    /// Lowercase binary/desktop-id -> (Display Name, Icon name).
    by_key: HashMap<String, DesktopEntry>,
}

impl DesktopCatalog {
    pub fn load_default() -> Self {
        let mut dirs = vec![
            PathBuf::from("/usr/share/applications"),
            PathBuf::from("/usr/local/share/applications"),
            PathBuf::from("/var/lib/flatpak/exports/share/applications"),
        ];
        if let Ok(home) = env::var("HOME") {
            let h = PathBuf::from(home);
            dirs.push(h.join(".local/share/applications"));
            dirs.push(h.join(".local/share/flatpak/exports/share/applications"));
        }
        Self::from_dirs(&dirs)
    }

    pub fn from_dirs(dirs: &[PathBuf]) -> Self {
        let mut by_key = HashMap::new();
        for dir in dirs {
            let Ok(rd) = fs::read_dir(dir) else { continue };
            for entry in rd.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                    continue;
                }
                let Ok(text) = fs::read_to_string(&path) else {
                    continue;
                };
                if let Some((keys, info)) = parse_desktop(&path, &text) {
                    for k in keys {
                        by_key.entry(k).or_insert_with(|| info.clone());
                    }
                }
            }
        }
        Self { by_key }
    }

    pub fn lookup(&self, key: &str) -> Option<&DesktopEntry> {
        let k = key.to_lowercase();
        if let Some(hit) = self.by_key.get(&k) {
            return Some(hit);
        }
        // Fallback: prefix match like "brave" -> "brave-origin" or "brave-browser"
        if k.len() >= 3 {
            let dash = format!("{k}-");
            if let Some((_, hit)) = self.by_key.iter().find(|(dk, _)| dk.starts_with(&dash)) {
                return Some(hit);
            }
        }
        None
    }
}

fn parse_desktop(path: &Path, text: &str) -> Option<(Vec<String>, DesktopEntry)> {
    let mut in_main = false;
    let mut name = None;
    let mut icon = None;
    let mut exec = None;
    let mut wm_class = None;
    let mut no_display = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            in_main = line == "[Desktop Entry]";
            continue;
        }
        if !in_main || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        match k.trim() {
            "Name" if name.is_none() => name = Some(v.trim().to_string()),
            "Icon" if icon.is_none() => icon = Some(v.trim().to_string()),
            "Exec" if exec.is_none() => exec = Some(v.trim().to_string()),
            "StartupWMClass" if wm_class.is_none() => wm_class = Some(v.trim().to_string()),
            "NoDisplay" if v.trim().eq_ignore_ascii_case("true") => no_display = true,
            _ => {}
        }
    }
    if no_display {
        return None;
    }
    let name = name?;
    let icon = icon.unwrap_or_default();
    let mut keys = Vec::new();
    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
        keys.push(stem.to_lowercase());
        if let Some(last) = stem.rsplit('.').next() {
            keys.push(last.to_lowercase());
        }
    }
    if let Some(wm) = wm_class {
        keys.push(wm.to_lowercase());
    }
    if let Some(ex) = exec {
        // Skip leading `env FOO=bar` wrappers and never index generic interpreters (bug #14).
        for tok in ex.split_whitespace() {
            let clean = tok.trim_matches('"').trim_matches('\'');
            if clean == "env" || clean.contains('=') {
                continue;
            }
            if let Some(bin) = Path::new(clean).file_name().and_then(|s| s.to_str()) {
                let lower = bin.to_lowercase();
                if !is_generic_interpreter(&lower) {
                    keys.push(lower);
                }
            }
            break;
        }
    }
    Some((keys, DesktopEntry { name, icon }))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedApp {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub kind: AppKind,
}

/// Returns true if a cgroup path belongs to OS/desktop system plumbing rather than a user app.
pub fn is_system_cgroup(cgroup: &str) -> bool {
    let path = cgroup.rsplit("::").next().unwrap_or(cgroup).trim();
    if path.is_empty() || path == "/" {
        return false;
    }
    // Dolphin is a user file manager even though KDE launches it in background.slice.
    if path.contains("plasma-dolphin") {
        return false;
    }
    path.contains("/system.slice/")
        || path.contains("/session.slice/")
        || path.ends_with("/init.scope")
        || path.contains("/session-")
        || path.contains("/background.slice/plasma-")
        || path.contains("dbus-:")
        || path.contains("dbus\\x2d:")
        || path.contains("/xdg-desktop-portal")
}

/// True if this cgroup explicitly came from a user-launched desktop app (`app-*.service` / `app-*.scope`).
fn is_explicit_app_cgroup(cgroup: &str) -> bool {
    let path = cgroup.rsplit("::").next().unwrap_or(cgroup).trim();
    if is_system_cgroup(path) {
        return false;
    }
    path.split('/').any(|seg| {
        let u = unescape_systemd(seg);
        u.starts_with("app-") && !u.starts_with("app-dbus")
    })
}

/// Unescape systemd unit names such as `app-brave\x2dorigin@123.service` -> `brave-origin`.
pub fn parse_cgroup_app(cgroup: &str) -> Option<(String, bool)> {
    // Expect cgroup v2 line like `0::/user.slice/user-1000.slice/user@1000.service/app.slice/...`
    let path = cgroup.rsplit("::").next().unwrap_or(cgroup).trim();
    if path.is_empty() || path == "/" {
        return None;
    }
    let is_system_slice = is_system_cgroup(path);

    let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    // Look from leaf upward for a meaningful `app-<name>` or `<name>.service` unit.
    for &seg in parts.iter().rev() {
        let unesc = unescape_systemd(seg);
        if unesc == "app.slice"
            || unesc == "background.slice"
            || unesc == "session.slice"
            || unesc == "user.slice"
            || unesc.starts_with("user-")
            || unesc.starts_with("user@")
            || unesc == "init.scope"
        {
            continue;
        }
        // Generic scopes whose name doesn't identify the app (handled by scope-primary pass in sensors.rs).
        if unesc.starts_with("app-org.chromium.Chromium")
            || unesc.starts_with("app-steam-app")
            || unesc.starts_with("app-app")
            || unesc.starts_with("run-p")
            || unesc.starts_with("run-r")
        {
            continue;
        }
        // Strip systemd prefixes/suffixes.
        let mut s = unesc.as_str();
        if let Some(rest) = s.strip_prefix("app-") {
            s = rest;
        }
        if let Some((head, _)) = s.split_once('@') {
            s = head;
        }
        for ext in [".service", ".scope", ".slice"] {
            if let Some(head) = s.strip_suffix(ext) {
                s = head;
            }
        }
        // Strip trailing `-<pid>` on `.scope` units (e.g. `antigravity-app-17295` -> `antigravity-app`).
        if let Some((head, tail)) = s.rsplit_once('-')
            && !head.is_empty()
            && tail.bytes().all(|b| b.is_ascii_digit())
        {
            s = head;
        }
        // Strip reverse-DNS prefixes like `com.anthropic.Claude`, `md.obsidian.Obsidian`, `org.keepassxc.KeePassXC`.
        if s.contains('.') && !s.starts_with("dbus-") {
            if let Some(last) = s.rsplit('.').next()
                && last.len() >= 3
                && !last.eq_ignore_ascii_case("desktop")
                && !last.eq_ignore_ascii_case("daemon")
            {
                s = last;
            } else {
                let segs: Vec<&str> = s.split('.').collect();
                if segs.len() >= 2 {
                    s = segs[segs.len() - 2];
                }
            }
        }
        // Strip trailing `-tray` on autostart tray units (`obsidian-tray` -> `obsidian`, `chatgpt-tray` -> `chatgpt`).
        if let Some(head) = s.strip_suffix("-tray")
            && head.len() >= 3
            && !head.contains("update")
        {
            s = head;
        }
        if !s.is_empty() && !s.starts_with("dbus-") {
            return Some((strip_build_suffix(s), is_system_slice));
        }
    }
    None
}

fn unescape_systemd(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 3 < bytes.len()
            && bytes[i] == b'\\'
            && bytes[i + 1] == b'x'
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 2..i + 4])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val as char);
            i += 4;
            continue;
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

/// True for wrapper/helper binaries that should never be chosen as a cgroup's display name
/// if a real application binary is also running in that same cgroup.
pub fn is_helper_comm(comm: &str) -> bool {
    let c = comm.to_lowercase();
    matches!(
        c.as_str(),
        "bash"
            | "sh"
            | "fish"
            | "zsh"
            | "cat"
            | "head"
            | "tail"
            | "cut"
            | "grep"
            | "sed"
            | "awk"
            | "sleep"
            | "bwrap"
            | "srt-bwrap"
            | "srt-logger"
            | "srt-client-cont"
            | "pv-adverb"
            | "reaper"
            | "chrome_crashpad"
            | "chrome_crashpad_handler"
            | "browser_crashpa"
            | "browser_crashpad_handler"
            | "keepassxc-proxy"
            | "plasma-browser-"
            | "plasma-browser-integration-host"
            | "webkitwebproces"
            | "webkitnetworkpr"
            | "glycin-image-rs"
            | "dbus-monitor"
            | "journalctl"
            | "launcher"
            | "wineserver"
            | "wine64-preloader"
            | "wine-preloader"
    )
}

pub fn is_generic_interpreter(bin: &str) -> bool {
    matches!(
        bin,
        "python"
            | "python3"
            | "python2"
            | "bash"
            | "sh"
            | "dash"
            | "zsh"
            | "fish"
            | "node"
            | "nodejs"
            | "java"
            | "ruby"
            | "perl"
            | "wine"
            | "wine64"
            | "flatpak"
            | "env"
    ) || bin.starts_with("python3.")
}

/// Extract a real Windows game `.exe` stem from a Proton/Wine cmdline, skipping OS helper exes (bug #14).
pub fn extract_wine_exe(cmdline: &[String]) -> Option<String> {
    for arg in cmdline {
        if arg.to_lowercase().ends_with(".exe") {
            let fname = arg.rsplit(['\\', '/']).next().unwrap_or(arg);
            let stem = fname
                .strip_suffix(".exe")
                .or_else(|| fname.strip_suffix(".EXE"))
                .unwrap_or(fname);
            let sl = stem.to_lowercase();
            let helper = matches!(
                sl.as_str(),
                "start"
                    | "cmd"
                    | "explorer"
                    | "services"
                    | "winedevice"
                    | "wineboot"
                    | "winemenubuilder"
                    | "winecfg"
                    | "plugplay"
                    | "svchost"
                    | "rpcss"
                    | "rundll32"
                    | "regsvr32"
                    | "msiexec"
                    | "conhost"
                    | "tabtip"
                    | "xalia"
                    | "steam"
                    | "steamwebhelper"
                    | "iscriptevaluator"
                    | "vcredist_x64"
                    | "dxsetup"
            ) || sl.contains("crashhandler")
                || sl.contains("crashpad")
                || sl.contains("crashreport");
            if !helper {
                return Some(stem.to_string());
            }
        }
    }
    None
}

/// Classify and name a process using OpenDeck manifests, systemd cgroup, exe/cmdline, and desktop entries.
#[allow(clippy::too_many_arguments)]
pub fn resolve_app(
    comm: &str,
    ppid: u32,
    exe: Option<&Path>,
    cwd: Option<&Path>,
    cmdline: &[String],
    cgroup: Option<&str>,
    scope_primary: Option<&str>,
    under_opendeck: bool,
    opendeck: &OpenDeckCatalog,
    desktop: &DesktopCatalog,
) -> ResolvedApp {
    // 0. Always report Culprit's own collector cleanly as "Culprit" regardless of parent cgroup.
    let exe_bin = exe
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if comm == "culprit" || exe_bin == "culprit" {
        return ResolvedApp {
            id: "app:culprit".to_string(),
            name: "Culprit".to_string(),
            icon: "utilities-system-monitor-symbolic".to_string(),
            kind: AppKind::App,
        };
    }

    // 1. OpenDeck plugins (matched by exe path, or cmdline/cwd ONLY when descended from OpenDeck).
    if let Some(p) = opendeck
        .match_process(exe, cwd, cmdline, under_opendeck)
        .cloned()
        .or_else(|| OpenDeckCatalog::match_dynamic(exe, cwd, cmdline, under_opendeck))
    {
        return ResolvedApp {
            id: format!("opendeck:{}", p.id),
            name: p.name,
            icon: if p.icon.is_empty() {
                "input-dialpad-symbolic".to_string()
            } else {
                p.icon
            },
            kind: AppKind::OpenDeckPlugin,
        };
    }

    let exe_name = exe
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .map(strip_deleted)
        .unwrap_or_default();

    // 2. OpenDeck host itself (and its WebKit/bwrap helper processes inside app-opendeck).
    let cg_info = cgroup.and_then(parse_cgroup_app);
    if exe_name.eq_ignore_ascii_case("opendeck")
        || comm.eq_ignore_ascii_case("opendeck")
        || cg_info
            .as_ref()
            .is_some_and(|(n, _)| n.eq_ignore_ascii_case("opendeck"))
    {
        let icon = desktop
            .lookup("opendeck")
            .map(|d| d.icon.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "input-gaming-symbolic".to_string());
        return ResolvedApp {
            id: "opendeck:host".to_string(),
            name: "OpenDeck".to_string(),
            icon,
            kind: AppKind::OpenDeckHost,
        };
    }

    // 3. Determine logical app key: prefer systemd app cgroup or scope primary over helper binary names!
    let proc_key = strip_build_suffix(&normalize_key(comm, &exe_name, cmdline));
    let raw_sys_cg = cgroup.is_some_and(is_system_cgroup);
    let explicit_app_cg = cgroup.is_some_and(is_explicit_app_cgroup);
    // Kernel threads (children of kthreadd, ppid == 2) are always System.
    let is_kthread = ppid == 2;
    // Libexec daemons under /usr/lib/ that aren't launched as an `app-*` unit (e.g. dconf, obexd, keyboxd).
    let is_libexec_daemon = !explicit_app_cg
        && exe.is_some_and(|p| p.starts_with("/usr/lib/") || p.starts_with("/usr/libexec/"));

    let (base_key, cg_system) = if let Some(primary) = scope_primary {
        (strip_build_suffix(primary), raw_sys_cg || is_kthread)
    } else if exe_name.eq_ignore_ascii_case("rclone") {
        // Group all user rclone mount services into one logical Rclone entry.
        ("rclone".to_string(), false)
    } else if let Some((cg_name, is_sys)) = cg_info {
        (cg_name, is_sys || raw_sys_cg || is_kthread)
    } else {
        (proc_key, raw_sys_cg || is_kthread)
    };

    if let Some(known) = known_alias(&base_key) {
        let icon = desktop
            .lookup(&base_key)
            .or_else(|| desktop.lookup(known.0))
            .or_else(|| desktop.lookup(known.1))
            .map(|d| d.icon.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| known.2.to_string());
        return ResolvedApp {
            id: format!("app:{}", known.0),
            name: known.1.to_string(),
            icon,
            kind: if cg_system { AppKind::System } else { known.3 },
        };
    }

    // 4. Desktop file match (a visible .desktop file means it's a real user app unless in a system cgroup).
    if let Some(entry) = desktop
        .lookup(&base_key)
        .or_else(|| desktop.lookup(&exe_name))
    {
        return ResolvedApp {
            id: format!("app:{}", slug(&base_key)),
            name: entry.name.clone(),
            icon: if entry.icon.is_empty() {
                "application-x-executable-symbolic".to_string()
            } else {
                entry.icon.clone()
            },
            kind: if cg_system || is_system_daemon(&base_key) {
                AppKind::System
            } else {
                AppKind::App
            },
        };
    }

    // 5. Fallback: clean binary/cgroup name.
    let pretty = prettify_name(&base_key);
    let kind = if cg_system || is_libexec_daemon || is_system_daemon(&base_key) {
        AppKind::System
    } else {
        AppKind::App
    };
    let icon = match kind {
        AppKind::System => "preferences-system-symbolic".to_string(),
        _ => "application-x-executable-symbolic".to_string(),
    };
    ResolvedApp {
        id: format!("app:{}", slug(&base_key)),
        name: pretty,
        icon,
        kind,
    }
}

fn strip_deleted(s: &str) -> String {
    s.trim_end_matches(" (deleted)").to_string()
}

fn normalize_key(comm: &str, exe_name: &str, cmdline: &[String]) -> String {
    let exe_l = exe_name.to_lowercase();
    let comm_l = comm.to_lowercase();

    // Windows games under Proton / Wine: prefer the real `.exe` filename from cmdline.
    if (matches!(
        exe_l.as_str(),
        "wine64-preloader" | "wine-preloader" | "wineserver"
    ) || cmdline
        .first()
        .is_some_and(|a| a.to_lowercase().ends_with(".exe")))
        && let Some(stem) = extract_wine_exe(cmdline)
    {
        return stem;
    }

    // Script runtimes: use the script's filename or the module's name, never inline code.
    if let Some(name) = script_name(&exe_l, cmdline) {
        return name;
    }

    // Browser helper threads/processes keep their exe name instead of `Web Content`.
    if matches!(
        comm_l.as_str(),
        "web content"
            | "isolated web co"
            | "privileged cont"
            | "rdd process"
            | "socket process"
            | "utility process"
            | "chrome_crashpad"
    ) && !exe_l.is_empty()
    {
        return exe_l;
    }

    // Electron apps: inspect cmdline for `.asar` or `/usr/lib/<app>/` or `/opt/<app>/` folder names.
    if exe_l == "electron"
        || exe_l.starts_with("electron") && exe_l[8..].bytes().all(|b| b.is_ascii_digit())
    {
        for arg in cmdline.iter().skip(1) {
            if arg.starts_with('-') {
                continue;
            }
            let p = Path::new(arg);
            let comps: Vec<&str> = p.iter().filter_map(|c| c.to_str()).collect();
            for (i, &c) in comps.iter().enumerate() {
                if (c == "app.asar" || c == "resources") && i > 0 {
                    let parent = comps[i - 1];
                    if parent != "resources"
                        && parent != "lib"
                        && parent != "share"
                        && parent != "opt"
                    {
                        return parent.to_string();
                    }
                    if parent == "resources" && i >= 2 {
                        return comps[i - 2].to_string();
                    }
                }
            }
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str())
                && !stem.is_empty()
                && stem != "app"
                && stem != "main"
            {
                return stem.to_string();
            }
        }
    }

    if !exe_l.is_empty() && exe_l != "electron" && exe_l != "java" {
        return exe_l;
    }
    if !comm.is_empty() {
        return comm
            .split([':', '/'])
            .next()
            .unwrap_or(comm)
            .trim()
            .to_string();
    }
    "unknown".to_string()
}

/// Name of the script or module that python, node, ruby or perl runs. None when there isn't one,
/// or when the code itself is on the command line: that may hold private text.
fn script_name(exe: &str, cmdline: &[String]) -> Option<String> {
    let python = exe == "python" || exe.starts_with("python3");
    if !python && !matches!(exe, "node" | "nodejs" | "ruby" | "perl") {
        return None;
    }
    let mut args = cmdline.iter().skip(1);
    while let Some(arg) = args.next() {
        if let Some(long) = arg.strip_prefix("--") {
            if long.starts_with("eval") || long.starts_with("print") {
                return None;
            }
            if matches!(long, "require" | "import" | "loader" | "env-file") {
                args.next();
            }
            continue;
        }
        if let Some(short) = arg.strip_prefix('-') {
            if short.is_empty() {
                return None; // the code comes from standard input
            }
            if !python {
                // Options can be joined, like `perl -ne CODE` or `node -pe CODE`.
                let node = exe.starts_with("node");
                if short.contains(['e', 'E']) || (node && short.contains('p')) {
                    return None;
                }
                if matches!(short, "r" | "I" | "C") {
                    args.next();
                }
                continue;
            }
            for (i, c) in short.char_indices() {
                let rest = &short[i + 1..];
                match c {
                    'c' => return None,
                    'm' if rest.is_empty() => return args.next().cloned(),
                    'm' => return Some(rest.to_string()),
                    // These take a value, joined or as the next word.
                    'W' | 'X' => {
                        if rest.is_empty() {
                            args.next();
                        }
                        break;
                    }
                    _ => {}
                }
            }
            continue;
        }
        return Path::new(arg)
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|n| !n.is_empty() && *n != "__main__" && *n != "index")
            .map(String::from);
    }
    None
}

fn known_alias(key: &str) -> Option<(&'static str, &'static str, &'static str, AppKind)> {
    let k = key.to_lowercase();
    match k.as_str() {
        "brave" | "brave-browser" | "brave-origin" => {
            Some(("brave", "Brave", "brave-origin", AppKind::App))
        }
        "firefox" | "firefox-bin" => Some(("firefox", "Firefox", "firefox", AppKind::App)),
        "chromium" | "chrome" | "google-chrome" => {
            Some(("chromium", "Chromium", "chromium", AppKind::App))
        }
        "claude" | "claude-desktop" => Some(("claude", "Claude", "claude-desktop", AppKind::App)),
        "antigravity" => Some(("antigravity", "Antigravity", "antigravity", AppKind::App)),
        "steam" | "steamwebhelper" => Some(("steam", "Steam", "steam", AppKind::App)),
        "plasmashell" | "plasma-plasmashell" => {
            Some(("plasmashell", "KDE Plasma", "plasma", AppKind::System))
        }
        "plasma-dolphin" | "dolphin" => {
            Some(("dolphin", "Dolphin", "system-file-manager", AppKind::App))
        }
        "kwin_wayland" | "kwin_x11" | "plasma-kwin_wayland" => {
            Some(("kwin", "KWin Compositor", "kwin", AppKind::System))
        }
        "pipewire" | "pipewire-pulse" | "wireplumber" => Some((
            "pipewire",
            "PipeWire Audio",
            "audio-card-symbolic",
            AppKind::System,
        )),
        "discord" | "vesktop" => Some(("discord", "Discord", "discord", AppKind::App)),
        "obsidian" => Some(("obsidian", "Obsidian", "obsidian", AppKind::App)),
        "telegram-desktop" | "telegram" => Some(("telegram", "Telegram", "telegram", AppKind::App)),
        "kdeconnect" | "kdeconnectd" | "kdeconnect-app" => {
            Some(("kdeconnect", "KDE Connect", "kdeconnect", AppKind::App))
        }
        _ => None,
    }
}

fn is_system_daemon(key: &str) -> bool {
    let k = key.to_lowercase();
    matches!(
        k.as_str(),
        "systemd"
            | "systemd-journald"
            | "systemd-udevd"
            | "systemd-logind"
            | "dbus-daemon"
            | "dbus-broker"
            | "kded6"
            | "ksystemstats"
            | "baloo_file"
            | "baloo_file_extractor"
            | "upowerd"
            | "powerdevil"
            | "org_kde_powerdevil"
            | "networkmanager"
            | "wpa_supplicant"
            | "bluetoothd"
            | "polkitd"
            | "rtkit-daemon"
            | "xdg-desktop-portal"
            | "xdg-desktop-portal-kde"
    ) || k.starts_with("kworker")
        || k.starts_with("ksoftirqd")
        || k.starts_with("kswapd")
        || k.starts_with("migration")
}

fn slug(s: &str) -> String {
    let out: String = s
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "unknown".to_string()
    } else {
        trimmed.to_string()
    }
}

fn strip_build_suffix(s: &str) -> String {
    let mut out = s.to_string();
    // Strip trailing Cargo/build hex hashes like `worker_core-803c42afdb3edabb`.
    if let Some((head, tail)) = out.rsplit_once('-')
        && !head.is_empty()
        && tail.len() >= 8
        && tail.bytes().all(|b| b.is_ascii_hexdigit())
    {
        out = head.to_string();
    }
    for suf in [".x86_64", ".x86", ".appimage", "-app", "-bin", ".bin"] {
        if let Some(head) = out.strip_suffix(suf)
            && head.len() >= 3
        {
            out = head.to_string();
        }
    }
    out
}

fn prettify_name(s: &str) -> String {
    let clean = strip_build_suffix(s).replace('_', " ");
    let mut chars = clean.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => "Unknown".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_browser_helpers_and_proton_games() {
        let od = OpenDeckCatalog::default();
        let desk = DesktopCatalog::default();

        let brave = resolve_app(
            "Web Content",
            1000,
            Some(Path::new("/usr/lib/brave-bin/brave")),
            None,
            &[],
            None,
            None,
            false,
            &od,
            &desk,
        );
        assert_eq!(brave.id, "app:brave");
        assert_eq!(brave.name, "Brave");

        let game = resolve_app(
            "wine64-preloader",
            1000,
            Some(Path::new("/opt/proton/bin/wine64-preloader")),
            None,
            &["Z:\\Games\\MyGame\\CoolGame.exe".to_string()],
            None,
            None,
            false,
            &od,
            &desk,
        );
        assert_eq!(game.id, "app:coolgame");
        assert_eq!(game.name, "CoolGame");

        let electron = resolve_app(
            "electron",
            1000,
            Some(Path::new("/usr/lib/electron32/electron")),
            None,
            &[
                "/usr/lib/electron32/electron".into(),
                "/usr/lib/obsidian/app.asar".into(),
            ],
            None,
            None,
            false,
            &od,
            &desk,
        );
        assert_eq!(electron.id, "app:obsidian");
        assert_eq!(electron.name, "Obsidian");

        let hashed = resolve_app(
            "worker_core-803c42afdb3edabb",
            1000,
            Some(Path::new("/tmp/worker_core-803c42afdb3edabb")),
            None,
            &[],
            None,
            None,
            false,
            &od,
            &desk,
        );
        assert_eq!(hashed.id, "app:worker_core");
        assert_eq!(hashed.name, "Worker core");

        // Never derive app names from inline code after -c / -e (blocker #5)
        let inline_py = resolve_app(
            "python3",
            1000,
            Some(Path::new("/usr/bin/python3")),
            None,
            &[
                "python3".into(),
                "-c".into(),
                "print('/home/secret/private.txt')".into(),
            ],
            None,
            None,
            false,
            &od,
            &desk,
        );
        assert_eq!(inline_py.id, "app:python3");
        assert!(!inline_py.name.contains("secret"));

        for (cmd, name) in [
            (vec!["perl", "-ne", "secret()"], "Perl"),
            (vec!["python3", "-Bc", "secret()"], "Python3"),
            (vec!["node", "-pe", "secret()"], "Node"),
            (vec!["node", "--eval=secret()"], "Node"),
            (vec!["ruby", "-W0", "-e", "secret()"], "Ruby"),
            (vec!["python3", "-", "secret"], "Python3"),
            (vec!["python3", "-m", "http.server", "8000"], "Http.server"),
            (vec!["python3", "-Bmmytool", "8000"], "Mytool"),
            (
                vec!["python3", "-W", "ignore", "-u", "/x/runner.py"],
                "Runner",
            ),
            (vec!["node", "-r", "/x/hook.js", "/x/bot.js"], "Bot"),
        ] {
            let exe = Path::new("/usr/bin").join(cmd[0]);
            let args: Vec<String> = cmd.iter().map(|s| s.to_string()).collect();
            let r = resolve_app(
                cmd[0],
                1000,
                Some(&exe),
                None,
                &args,
                None,
                None,
                false,
                &od,
                &desk,
            );
            assert_eq!(r.name, name, "{cmd:?}");
        }
        for helper in [
            "rundll32",
            "wineboot",
            "xalia",
            "UnityCrashHandler64",
            "CrashReportClient",
        ] {
            let args = [format!("C:\\windows\\{helper}.exe")];
            assert_eq!(extract_wine_exe(&args), None, "{helper}");
        }

        // .desktop file with Exec=python3 must NOT index "python3" (bug #14)
        let tmp = std::env::temp_dir().join(format!("culprit-desk-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&tmp);
        fs::write(
            tmp.join("mytool.desktop"),
            "[Desktop Entry]\nName=My Tool\nIcon=tool\nExec=python3 /opt/mytool/run.py\n",
        )
        .unwrap();
        let desk_with_py = DesktopCatalog::from_dirs(std::slice::from_ref(&tmp));
        assert!(desk_with_py.lookup("python3").is_none());
        assert_eq!(
            desk_with_py.lookup("mytool").map(|d| d.name.as_str()),
            Some("My Tool")
        );
        let _ = fs::remove_dir_all(&tmp);

        // Culprit itself always resolves to app:culprit even inside a parent cgroup.
        let self_app = resolve_app(
            "culprit",
            1000,
            Some(Path::new("/home/user/.local/bin/culprit")),
            None,
            &["culprit".into(), "collect".into()],
            Some(
                "0::/user.slice/user-1000.slice/user@1000.service/session.slice/plasma-plasmashell.service",
            ),
            None,
            false,
            &od,
            &desk,
        );
        assert_eq!(self_app.id, "app:culprit");
        assert_eq!(self_app.name, "Culprit");
        assert_eq!(self_app.kind, AppKind::App);

        // Cgroup grouping rolls helper processes (`language_server`, `bash`) into Antigravity!
        let cg_helper = resolve_app(
            "language_server",
            1000,
            Some(Path::new("/usr/bin/language_server")),
            None,
            &[],
            Some(
                "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-antigravity\\x2dapp.slice/app-antigravity\\x2dapp-17295.scope",
            ),
            None,
            false,
            &od,
            &desk,
        );
        assert_eq!(cg_helper.id, "app:antigravity");
        assert_eq!(cg_helper.name, "Antigravity");

        // Cgroup grouping rolls `electron` inside Obsidian's scope into Obsidian!
        let cg_obs = resolve_app(
            "electron",
            1000,
            Some(Path::new("/usr/lib/electron/electron")),
            None,
            &[],
            Some(
                "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-md.obsidian.Obsidian.slice/app-md.obsidian.Obsidian-1692.scope",
            ),
            None,
            false,
            &od,
            &desk,
        );
        assert_eq!(cg_obs.id, "app:obsidian");
        assert_eq!(cg_obs.name, "Obsidian");

        // Structural System classification (no per-app name list needed!):
        let kthread = resolve_app(
            "btrfs-transaction",
            2,
            None,
            None,
            &[],
            None,
            None,
            false,
            &od,
            &desk,
        );
        assert_eq!(kthread.kind, AppKind::System);
        let sdpam = resolve_app(
            "(sd-pam)",
            1000,
            None,
            None,
            &[],
            Some("0::/user.slice/user-1000.slice/user@1000.service/init.scope"),
            None,
            false,
            &od,
            &desk,
        );
        assert_eq!(sdpam.kind, AppKind::System);
        let kw = resolve_app(
            "kwalletd6",
            1000,
            Some(Path::new("/usr/bin/kwalletd6")),
            None,
            &[],
            Some(
                "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-dbus\\x2d:1.2\\x2dorg.kde.kwalletd6.slice/dbus-:1.2-org.kde.kwalletd6@0.service",
            ),
            None,
            false,
            &od,
            &desk,
        );
        assert_eq!(kw.kind, AppKind::System);
        let kb = resolve_app(
            "keyboxd",
            1000,
            Some(Path::new("/usr/lib/gnupg/keyboxd")),
            None,
            &[],
            Some("0::/user.slice/user-1000.slice/user@1000.service/app.slice/keyboxd.service"),
            None,
            false,
            &od,
            &desk,
        );
        assert_eq!(kb.kind, AppKind::System);
        let tray = resolve_app(
            "arch-update-tra",
            1000,
            Some(Path::new("/usr/lib/arch-update/arch-update-tray")),
            None,
            &[],
            Some(
                "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-arch\\x2dupdate\\x2dtray@autostart.service",
            ),
            None,
            false,
            &od,
            &desk,
        );
        assert_eq!(tray.kind, AppKind::App);
    }
}
