.pragma library


function fmtDuration(secs) {
    var s = Math.max(0, Math.round(secs || 0));
    if (s < 60) return s + " s";
    var m = Math.floor(s / 60);
    var remS = s % 60;
    if (m < 60) return remS > 0 && m < 10 ? (m + " m " + remS + " s") : (m + " min");
    var h = Math.floor(m / 60);
    var remM = m % 60;
    return remM > 0 ? (h + " h " + remM + " m") : (h + " h");
}

function fmtBytes(bytes) {
    var b = Math.max(0, bytes || 0);
    var mib = 1024 * 1024;
    var gib = 1024 * mib;
    if (b >= gib) return (b / gib).toFixed(1) + " GB";
    if (b >= mib) return Math.round(b / mib) + " MB";
    if (b >= 1024) return Math.round(b / 1024) + " KB";
    return Math.round(b) + " B";
}

function fmtDeltaBytes(delta) {
    if (!delta || Math.abs(delta) < 10 * 1024 * 1024) return "";
    var sign = delta > 0 ? "+" : "−";
    return sign + fmtBytes(Math.abs(delta));
}

function fmtClock(unixSecs) {
    if (!unixSecs) return "";
    var d = new Date(unixSecs * 1000);
    var hh = ("0" + d.getHours()).slice(-2);
    var mm = ("0" + d.getMinutes()).slice(-2);
    return hh + ":" + mm;
}

function fmtClockSec(unixSecs) {
    if (!unixSecs) return "";
    var d = new Date(unixSecs * 1000);
    var hh = ("0" + d.getHours()).slice(-2);
    var mm = ("0" + d.getMinutes()).slice(-2);
    var ss = ("0" + d.getSeconds()).slice(-2);
    return hh + ":" + mm + ":" + ss;
}

function fmtDateShort(unixSecs) {
    if (!unixSecs) return "";
    var d = new Date(unixSecs * 1000);
    return d.getDate() + "." + (d.getMonth() + 1) + ". " + fmtClock(unixSecs);
}

// Parses "HH:MM" (clock time) OR a duration like "30m", "2h", "1h30m", or "45" (minutes)
// into a future unix timestamp in seconds, or 0 if invalid.
function nextTimeSec(text, nowMs) {
    var raw = String(text || "").trim().toLowerCase();
    if (!raw) return 0;

    // Clock time: HH:MM or HH.MM
    var m = /^(\d{1,2})[:.](\d{2})$/.exec(raw);
    if (m) {
        var h = Number(m[1]), min = Number(m[2]);
        if (h > 23 || min > 59) return 0;
        var d = new Date(nowMs);
        d.setHours(h, min, 0, 0);
        if (d.getTime() <= nowMs) d.setDate(d.getDate() + 1);
        return Math.floor(d.getTime() / 1000);
    }

    // Duration: "1h30m", "2 h", "1.5h", "1,5h", "30m", "30 min", "45" (plain minutes)
    var dm = /^(?:(\d+(?:[.,]\d+)?)\s*h)?\s*(?:(\d+)\s*(?:m|min)?)?$/.exec(raw);
    if (dm && (dm[1] !== undefined || dm[2] !== undefined)) {
        var hours = dm[1] !== undefined ? Number(dm[1].replace(",", ".")) : 0;
        var mins = dm[2] !== undefined ? Number(dm[2]) : 0;
        var totalSecs = Math.round(hours * 3600 + mins * 60);
        if (totalSecs >= 60 && totalSecs <= 7 * 86400) {
            return Math.floor(nowMs / 1000) + totalSecs;
        }
    }
    return 0;
}

function cutLabel(reason) {
    switch (reason) {
        case "start": return "Started";
        case "sleep": return "After sleep";
        case "plasma_exit": return "After Plasma restart";
        default: return reason || "Split";
    }
}

function cutShort(reason) {
    switch (reason) {
        case "sleep": return "Sleep";
        case "plasma_exit": return "Plasma";
        default: return "Start";
    }
}

function shellQuote(s) {
    return "'" + String(s || "").replace(/'/g, "'\\''") + "'";
}

function hasId(list, id) {
    return Array.isArray(list) && list.indexOf(id) >= 0;
}

function isSystemMisbehaving(a) {
    if (!a || a.kind !== "system") return false;
    if ((a.spike_count || 0) > 0) return true;
    if ((a.cpu_avg_pct || 0) >= 5.0) return true;
    if ((a.gpu_avg_pct || 0) >= 10.0) return true;
    if ((a.ram_delta_bytes || 0) >= 200 * 1024 * 1024) return true;
    if ((a.ram_growth_bytes || 0) > 0) return true;
    if ((a.cores_full || 0) > 0 && (a.core_full_secs || 0) >= 30) return true;
    return false;
}

function buildSystemGroup(members, isPinned, isIgnored) {
    members.sort(function(a, b) {
        if (a._systemAlert !== b._systemAlert) return a._systemAlert ? -1 : 1;
        if ((b.spike_count || 0) !== (a.spike_count || 0)) return (b.spike_count || 0) - (a.spike_count || 0);
        return smartScore(b) - smartScore(a);
    });

    var g = {
        id: "group:system",
        name: "System",
        icon: "preferences-system-symbolic",
        kind: "system_group",
        cpu_secs: 0,
        cpu_avg_pct: 0,
        cpu_peak_pct: 0,
        ram_avg_bytes: 0,
        ram_last_bytes: 0,
        ram_peak_bytes: 0,
        ram_delta_bytes: 0,
        gpu_avg_pct: 0,
        gpu_peak_pct: 0,
        vram_peak_bytes: 0,
        gtt_peak_bytes: 0,
        wakeups_per_sec: 0,
        io_read_bytes: 0,
        io_write_bytes: 0,
        proc_last: 0,
        proc_peak: 0,
        spike_count: 0,
        battery_impact_pct: 0,
        energy_weight: 0,
        child_names: [],
        _pinned: isPinned,
        _focused: false,
        _ignored: isIgnored,
        _systemAlert: false,
        _members: members,
        _memberCount: members.length
    };

    for (var i = 0; i < members.length; i++) {
        var m = members[i];
        g.cpu_secs += (m.cpu_secs || 0);
        g.cpu_avg_pct += (m.cpu_avg_pct || 0);
        g.cpu_peak_pct = Math.max(g.cpu_peak_pct, m.cpu_peak_pct || 0);
        g.ram_avg_bytes += (m.ram_avg_bytes || m.ram_last_bytes || 0);
        g.ram_last_bytes += (m.ram_last_bytes || 0);
        g.ram_peak_bytes += (m.ram_peak_bytes || 0);
        g.ram_delta_bytes += (m.ram_delta_bytes || 0);
        g.gpu_avg_pct += (m.gpu_avg_pct || 0);
        g.gpu_peak_pct = Math.max(g.gpu_peak_pct, m.gpu_peak_pct || 0);
        g.vram_peak_bytes += (m.vram_peak_bytes || 0);
        g.gtt_peak_bytes += (m.gtt_peak_bytes || 0);
        g.wakeups_per_sec += (m.wakeups_per_sec || 0);
        g.io_read_bytes += (m.io_read_bytes || 0);
        g.io_write_bytes += (m.io_write_bytes || 0);
        g.proc_last += (m.proc_last || 0);
        g.proc_peak += (m.proc_peak || 0);
        g.spike_count += (m.spike_count || 0);
        g.battery_impact_pct += (m.battery_impact_pct || 0);
        g.energy_weight += (m.energy_weight || 0);
        if (m._systemAlert) g._systemAlert = true;
    }
    g.cpu_avg_pct = Math.min(100, g.cpu_avg_pct);
    g.gpu_avg_pct = Math.min(100, g.gpu_avg_pct);
    return g;
}

// Pin, Focus and Ignore state of one app: the permanent rules plus those of this session.
function ruleState(id, rules, session) {
    var r = rules || {}, s = session || {};
    var ignoredAlways = hasId(r.ignored, id);
    var ignored = ignoredAlways || hasId(s.session_ignored, id);
    var focusedAlways = hasId(r.focused, id);
    return {
        pinned: hasId(r.pinned, id),
        focused: !ignored && (focusedAlways || hasId(s.session_focused, id)),
        focusedAlways: focusedAlways,
        ignored: ignored,
        ignoredAlways: ignoredAlways
    };
}

// What a click on Focus or Ignore does: "session", "always" or "off".
function nextRule(isOn, isAlways, ctrlHeld) {
    if (ctrlHeld) return isOn && isAlways ? "off" : "always";
    return isOn ? "off" : "session";
}

function secs(ms) {
    return String(Math.round(ms / 10) / 100) + " s";
}

function focusTip(st, focusMs, normalMs) {
    if (st.focused && st.focusedAlways) {
        return "Always focused, saved in Apps & Rules. Click to stop.";
    }
    if (st.focused) {
        return "Focused for this session: checked every " + secs(focusMs) + ". Click to stop."
            + "\nCtrl+click: always focus";
    }
    return "Focus for this session: check it every " + secs(focusMs) + " instead of " + secs(normalMs)
        + ", with its threads, open files and GPU engines."
        + "\nCtrl+click: always focus";
}

function ignoreTip(st) {
    if (st.ignored && st.ignoredAlways) {
        return "Always ignored, saved in Apps & Rules. Click to show it again.";
    }
    if (st.ignored) {
        return "Hidden for this session. Click to show it again.\nCtrl+click: always ignore";
    }
    return "Hide it and its spikes for this session.\nCtrl+click: always ignore";
}

// The commands for the program, in order. how: "session", "always" or "off".
function ruleCommands(rule, how) {
    if (how === "session") return ["session-" + rule];
    return [how === "always" ? rule : "un" + rule, "session-un" + rule];
}

// Message after a click on Focus or Ignore.
function ruleMessage(r) {
    if (!r) return "";
    if (r.rule === "focus") {
        return r.how === "always" ? r.name + " is now always focused, and pinned." : "Focusing on " + r.name + " for this session.";
    }
    return r.how === "always" ? r.name + " is now always ignored." : r.name + " is hidden for this session.";
}

// The rule commands that bring back the state before a click on Focus or Ignore.
// A permanent Ignore also removed the pin and focus, and a permanent Focus added a pin.
function undoCommands(r) {
    var was = r.before, out = ruleCommands(r.rule, "off");
    if (r.how === "always" && was.pinned) out.push("pin");
    if (r.how === "always" && !was.pinned) out.push("unpin");
    if (was.ignoredAlways) out.push("ignore");
    else if (was.ignored) out.push("session-ignore");
    else if (was.focusedAlways) out.push("focus");
    else if (was.focused) out.push("session-focus");
    return out;
}

// How many apps of this session are hidden by Ignore.
function hiddenCount(apps, rules, session) {
    var n = 0, system = false;
    for (var i = 0; i < (apps || []).length; i++) {
        if (ruleState(apps[i].id, rules, session).ignored) n++;
        if (apps[i].kind === "system") system = true;
    }
    if (system && ruleState("group:system", rules, session).ignored) n++;
    return n;
}

function filterAndSortApps(apps, rules, filterIdx, sortIdx, showIgnored, session) {
    var out = [];
    var sysMembers = [];
    for (var i = 0; i < (apps || []).length; i++) {
        var a = apps[i];
        var st = ruleState(a.id, rules, session);
        var isPinned = st.pinned, isFocused = st.focused, isIgnored = st.ignored;
        var sysAlert = isSystemMisbehaving(a);

        if (isIgnored && !showIgnored) continue;

        var decorated = Object.assign({}, a, {
            _pinned: isPinned,
            _focused: isFocused,
            _focusedAlways: st.focusedAlways,
            _ignored: isIgnored,
            _ignoredAlways: st.ignoredAlways,
            _systemAlert: sysAlert
        });

        // 0 = Grouped: roll non-pinned/non-focused system services into ONE summary "System" row.
        if (filterIdx === 0 && a.kind === "system" && !isPinned && !isFocused) {
            if (!isIgnored) sysMembers.push(decorated);
            continue;
        }
        if (filterIdx === 2 && !isPinned) continue;
        if (filterIdx === 3 && !isFocused) continue;
        if (filterIdx === 4 && a.kind !== "opendeck_plugin" && a.kind !== "opendeck_host") continue;
        if (filterIdx === 5 && a.kind !== "system") continue;

        out.push(decorated);
    }

    if (filterIdx === 0 && sysMembers.length > 0) {
        var sys = ruleState("group:system", rules, session);
        if (!sys.ignored || showIgnored) {
            var grp = buildSystemGroup(sysMembers, sys.pinned, sys.ignored);
            grp._ignoredAlways = sys.ignoredAlways;
            out.push(grp);
        }
    }

    // Shares of the battery exist only for time spent on it. Without any, estimate from all use.
    if (sortIdx === SORT_BATTERY && !out.some(function(a) { return (a.battery_impact_pct || 0) > 0; })) {
        sortIdx = SORT_ENERGY;
    }

    out.sort(function(a, b) {
        // Focused first, then Pinned, then selected metric.
        if (a._focused !== b._focused) return a._focused ? -1 : 1;
        if (a._pinned !== b._pinned) return a._pinned ? -1 : 1;
        var va = metricOf(a, sortIdx), vb = metricOf(b, sortIdx);
        if (vb !== va) return vb - va;
        return (a.name || "").localeCompare(b.name || "");
    });
    return out;
}

// The choices of the sorting menu. Their numbers are saved, so they never change. 1 was "CPU time",
// which gave the same order as CPU.
function sortChoices(hasBattery) {
    var out = [{ text: "Smart", sort: 0 }, { text: "CPU", sort: 2 }, { text: "GPU", sort: 3 }, { text: "RAM", sort: 4 },
        { text: "Wake-ups", sort: 5 }, { text: "Spikes", sort: 6 }];
    return hasBattery ? out.concat([{ text: "Battery", sort: SORT_BATTERY }]) : out;
}

function sortInUse(saved, hasBattery) {
    if (saved === 1) return 2;
    return indexOfValue(sortChoices(hasBattery), "sort", saved) < 0 ? 0 : saved;
}

var SORT_BATTERY = 7;
var SORT_ENERGY = 8; // not in the menu

function smartScore(a) {
    var cpu = (a.cpu_avg_pct || 0) * 3.0;
    var gpu = (a.gpu_avg_pct || 0) * 2.5;
    var gib = 1024 * 1024 * 1024;
    var ram = ((a.ram_avg_bytes || a.ram_last_bytes || 0) / gib) * 4.0;
    var gpuMem = (a.vram_peak_bytes || 0) > 0 ? a.vram_peak_bytes : (a.gtt_peak_bytes || 0);
    var vram = (gpuMem / gib) * 3.0;
    var wake = Math.min(15, (a.wakeups_per_sec || 0) * 0.01);
    var spikes = Math.min(30, (a.spike_count || 0) * 3.0);
    return cpu + gpu + ram + vram + wake + spikes;
}

function metricOf(a, sortIdx) {
    switch (sortIdx) {
        case 0: return smartScore(a);
        case 2: return a.cpu_avg_pct || 0;
        case 3: return a.gpu_avg_pct || 0;
        case 4: return a.ram_peak_bytes || 0;
        case 5: return a.wakeups_per_sec || 0;
        case 6: return a.spike_count || 0;
        case SORT_BATTERY: return a.battery_impact_pct || 0;
        case SORT_ENERGY: return a.energy_weight || 0;
        default: return smartScore(a);
    }
}

function coresFull(a) {
    return a.cores_full + (a.cores_full === 1 ? " core full" : " cores full");
}

// Short marks for what is unusual about an app: { text, tip, bad }.
function marks(a) {
    var out = [];
    if ((a.cores_full || 0) > 0) {
        out.push({ text: coresFull(a), bad: true,
            tip: "Part of this app ran as fast as one processor core can, for " + fmtDuration(a.core_full_secs)
                + " in total. It can feel slow even when the total use looks small." });
    }
    if ((a.ram_growth_bytes || 0) > 0) {
        out.push({ text: "Memory growing", bad: true,
            tip: "Its memory has grown by " + fmtBytes(a.ram_growth_bytes) + " in " + fmtDuration(a.ram_growth_secs)
                + " without going down in between." });
    }
    if (a.always_active) {
        out.push({ text: a.active_is_new ? "Always active · new" : "Always active", bad: !!a.active_is_new,
            tip: "It hardly ever lets the processor rest: " + Math.round(a.wakeups_per_sec || 0)
                + " wake-ups a second. On a laptop this uses battery even when the numbers are small."
                + (a.active_is_new ? " It didn't do this in your earlier sessions on this computer." : "") });
    }
    return out;
}

function marksText(a) {
    return marks(a).map(function(m) { return m.text; }).join(" · ");
}

// Share of the whole processor as cores. "" when the number of cores isn't known.
function fmtCores(pct, threads) {
    var n = (pct || 0) * (threads || 0) / 100;
    if (!threads) return "";
    if (n < 0.1) return "under 0.1 cores";
    if (n < 0.95) return "about " + n.toFixed(1) + " of a core";
    return "about " + n.toFixed(1) + " cores";
}

function shortageText(sh) {
    var what = {
        memory: ["Memory is nearly full", "Memory was nearly full"],
        disk: ["Programs are waiting for the disk", "Programs waited for the disk"],
        graphics_memory: ["Graphics memory is nearly full", "Graphics memory was nearly full"]
    }[sh.kind];
    if (!what) return "";
    var text = sh.now ? what[0] : what[1] + " for " + fmtDuration(sh.secs);
    return text + (sh.app_name ? ": " + sh.app_name + (sh.now ? " uses the most." : " used the most.") : ".");
}

// What makes an app stand out, the worst first: { score, text }.
function reasonsToSuspect(a, onBattery) {
    var out = [];
    function add(score, text) { out.push({ score: score, text: text }); }
    if ((a.cores_full || 0) > 0 && a.core_full_longest_secs >= 30) {
        add(35 + Math.min(40, a.core_full_secs / 15), coresFull(a) + " for " + fmtDuration(a.core_full_secs));
    }
    if ((a.cpu_avg_pct || 0) >= 15) {
        add(25 + a.cpu_avg_pct, Math.round(a.cpu_avg_pct) + "% of the processor on average");
    }
    if ((a.gpu_avg_pct || 0) >= 30) {
        add(a.gpu_avg_pct, Math.round(a.gpu_avg_pct) + "% of the graphics card on average");
    }
    if ((a.ram_growth_bytes || 0) > 0) {
        add(35 + Math.min(40, a.ram_growth_bytes / 1073741824 * 15),
            "memory grew by " + fmtBytes(a.ram_growth_bytes) + " in " + fmtDuration(a.ram_growth_secs));
    }
    if ((a.spike_count || 0) >= 3) {
        add(15 + Math.min(30, a.spike_count * 2), a.spike_count + " spikes");
    }
    if (onBattery && a.always_active && a.kind !== "system" && (a.battery_impact_pct || 0) >= 15) {
        add(25 + a.battery_impact_pct, "hardly ever rests (about " + Math.round(a.battery_impact_pct) + "% of the battery use)");
    }
    out.sort(function(x, y) { return y.score - x.score; });
    return out;
}

// The answer in one sentence. "" when there isn't one yet: { text, id, found }.
function answer(apps, rules, session, hasBattery, activeSecs, recording) {
    var best = null, hideSystem = ruleState("group:system", rules, session).ignored;
    if (!session || (activeSecs || 0) < 20) return { text: "", id: "", found: false };
    (apps || []).forEach(function(a) {
        if (ruleState(a.id, rules, session).ignored || (hideSystem && a.kind === "system")) return;
        var why = reasonsToSuspect(a, hasBattery);
        if (why.length > 0 && (!best || why[0].score > best.why[0].score)) best = { app: a, why: why };
    });
    if (!best) return { text: recording ? "Nothing unusual so far." : "Nothing unusual.", id: "", found: false };
    var texts = best.why.slice(0, 2).map(function(r) { return r.text; });
    return { text: best.app.name + " stands out: " + texts.join(" and ") + ".", id: best.app.id, found: true };
}

function fmtRate(n) {
    return (n || 0) < 10 ? (n || 0).toFixed(1) : String(Math.round(n));
}

// The session History shows apart from the saved ones: the running one, or a stopped one that was
// too short to be saved. null when there is none.
function currentSession(session, history, recording) {
    if (!session) return null;
    if (recording) return session;
    var saved = (history || []).some(function(h) { return h.id === session.id; });
    return !saved && (session.active_secs || 0) < 30 ? session : null;
}

// file:///home/me/My%20file.json → /home/me/My file.json. "" when it isn't a file on this computer.
function filePath(url) {
    var s = String(url || "");
    return s.indexOf("file:///") === 0 ? decodeURIComponent(s.slice(7)) : "";
}

// A name for the exported file: without characters that other systems don't allow.
function exportName(session) {
    var label = String(session && session.label || "").replace(/[\/\\:*?"<>|\x00-\x1f]/g, "").trim().slice(0, 60);
    return "culprit-" + (label || (session && session.id) || "session").replace(/ +/g, "-") + ".json";
}

// Some of the compared sessions are from another computer, whose processor may be faster or slower.
function differentComputers(comparison) {
    var all = comparison && comparison.baseline ? [comparison.baseline].concat(comparison.targets || []) : [];
    return all.some(function(s) { return !!s.imported !== !!all[0].imported; });
}

// The sessions to compare, oldest first, whatever the order they were clicked in.
function compareOrder(ids, history) {
    var at = {};
    (history || []).forEach(function(h) { at[h.id] = h.start_ts || 0; });
    return (ids || []).filter(function(id) { return at[id] !== undefined; })
        .sort(function(a, b) { return at[a] - at[b]; });
}

// Was the app running in each compared session? An app always has some memory.
function ranIn(row) {
    return [(row.base_ram_peak_bytes || 0) > 0].concat((row.targets || []).map(function(t) { return (t.ram_peak_bytes || 0) > 0; }));
}

function ranInAll(row) {
    return ranIn(row).every(function(r) { return r; });
}

// "2.3% → 1.1%", with "–" for a session in which the app wasn't running.
function series(row, values, format) {
    var ran = ranIn(row);
    return values.map(function(v, i) { return ran[i] ? format(v || 0) : "–"; }).join(" → ");
}

// Apps that ran in every session first: only they can be compared.
function comparedRows(rows, withSystem, max) {
    var shown = (rows || []).filter(function(a) { return withSystem || a.kind !== "system"; });
    return shown.filter(ranInAll).concat(shown.filter(function(a) { return !ranInAll(a); })).slice(0, max);
}

function statusLine(session, recording) {
    if (!session) return "Off: nothing runs in the background.";
    if (!recording) return "Stopped. This is the last session.";
    return [session.label, session.inhibit_sleep ? "Blocking sleep" : ""].filter(Boolean).join(" · ");
}

function timerTip(session, recording) {
    if (!session) return "";
    return (recording ? "Recording since " : "Started ") + fmtDateShort(session.start_ts) + ". Time asleep isn't counted.";
}

// Choices for a settings list, with the value in use added if it isn't one of them (it can be set
// to anything in the terminal). Otherwise the list would show another value as the chosen one.
function withCurrent(options, key, value, unit) {
    if (value === undefined || value === null || options.some(function(o) { return o[key] === value; })) return options;
    var extra = { text: (key === "ms" ? value / 1000 : value) + " " + unit };
    extra[key] = value;
    return options.concat([extra]);
}

function indexOfValue(options, key, value) {
    for (var i = 0; i < options.length; i++) if (options[i][key] === value) return i;
    return -1;
}

// 0% would look measured when the system doesn't let Culprit read the app's graphics use.
function gpuLine(a) {
    if (a.gpu_unreadable && !(a.gpu_secs > 0)) return "GPU: not available (reading it needs root)";
    return "GPU: avg " + (a.gpu_unreadable ? "at least " : "") + (a.gpu_avg_pct || 0).toFixed(2) + "% · peak "
        + (a.gpu_peak_pct || 0).toFixed(1) + "%";
}

function appSummaryLine(a, hasBattery) {
    var parts = [];
    var cpu = (a.cpu_avg_pct || 0).toFixed(1);
    if (cpu !== "0.0") parts.push("Avg " + cpu + "% CPU (" + fmtDuration(a.cpu_secs || 0) + ")");
    var ram = fmtBytes(a.ram_avg_bytes || a.ram_last_bytes || 0);
    var delta = fmtDeltaBytes(a.ram_delta_bytes || 0);
    parts.push(delta ? (ram + " (" + delta + ")") : ram);
    if ((a.gpu_avg_pct || 0) >= 0.2 || (a.gpu_peak_pct || 0) >= 2.0) {
        parts.push((a.gpu_avg_pct || 0).toFixed(1) + "% GPU");
    } else if ((a.vram_peak_bytes || 0) >= 32 * 1024 * 1024) {
        parts.push(fmtBytes(a.vram_peak_bytes) + " VRAM");
    } else if ((a.gtt_peak_bytes || 0) >= 32 * 1024 * 1024) {
        parts.push(fmtBytes(a.gtt_peak_bytes) + " shared GPU");
    }
    if (hasBattery && (a.battery_impact_pct || 0) >= 1.0) {
        parts.push("~" + Math.round(a.battery_impact_pct) + "% battery");
    }
    return parts.join(" · ");
}

function appSubLine(a) {
    var parts = [];
    if (a.kind === "system_group" && Array.isArray(a._members) && a._members.length > 0) {
        parts.push("Top: " + a._members[0].name);
    }
    if ((a.cpu_peak_pct || 0) >= 1.0) parts.push("Peak " + Math.round(a.cpu_peak_pct) + "% CPU");
    if ((a.gpu_peak_pct || 0) >= 2.0) parts.push("Peak " + Math.round(a.gpu_peak_pct) + "% GPU");
    // Fewer hardly matter. The details show them for every app.
    if ((a.wakeups_per_sec || 0) >= 100) parts.push(fmtRate(a.wakeups_per_sec) + " wake-ups/s");
    if ((a.spike_count || 0) > 0) {
        parts.push(a.spike_count + (a.spike_count === 1 ? " spike" : " spikes"));
    }
    return parts.join(" · ");
}

function filterSpikes(spikes, rules, session) {
    var hideSystem = ruleState("group:system", rules, session).ignored;
    return (spikes || []).filter(function(sp) {
        if (hideSystem && sp.app_kind === "system") return false;
        return !ruleState(sp.app_id, rules, session).ignored;
    });
}

// How many more rows a click shows. A hundred new rows would stop the panel for over a second.
function nextRows(total, shown) { return Math.max(0, Math.min(50, total - shown)); }

// When the latest spike began, 0 without any.
function newestSpike(spikes) {
    return (spikes || []).reduce(function(t, sp) { return Math.max(t, sp.ts || 0); }, 0);
}

// Group spike events by app/plugin and sort worst culprits first.
function groupSpikesByApp(spikes) {
    var byId = {};
    var list = [];
    for (var i = 0; i < (spikes || []).length; i++) {
        var sp = spikes[i];
        var g = byId[sp.app_id];
        if (!g) {
            g = {
                app_id: sp.app_id,
                app_name: sp.app_name || sp.app_id,
                app_kind: sp.app_kind || "app",
                count: 0,
                peak_cpu: 0,
                peak_gpu: 0,
                total_secs: 0,
                has_anomaly: false,
                latest_ts: 0,
                events: []
            };
            byId[sp.app_id] = g;
            list.push(g);
        }
        g.count += 1;
        g.total_secs += (sp.duration_secs || 0);
        if (sp.metric === "gpu") g.peak_gpu = Math.max(g.peak_gpu, sp.peak_value || 0);
        else g.peak_cpu = Math.max(g.peak_cpu, sp.peak_value || 0);
        if (sp.kind === "anomaly") g.has_anomaly = true;
        if ((sp.ts || 0) > g.latest_ts) g.latest_ts = sp.ts || 0;
        g.events.push(sp);
    }

    for (var j = 0; j < list.length; j++) {
        var item = list[j];
        var worstPeak = Math.max(item.peak_cpu, item.peak_gpu);
        // Severity balances worst peak, spike frequency, total spike duration, and sudden quiet-app jumps.
        item.severity = worstPeak
            + Math.min(80, item.count * 8)
            + Math.min(40, item.total_secs * 0.5)
            + (item.has_anomaly ? 15 : 0);
    }

    list.sort(function(a, b) {
        if (b.severity !== a.severity) return b.severity - a.severity;
        return b.latest_ts - a.latest_ts;
    });
    return list;
}

function spikeGroupSummary(g) {
    var parts = [];
    parts.push(g.count + (g.count === 1 ? " spike" : " spikes"));
    var peaks = [];
    if (g.peak_cpu > 0) peaks.push(Math.round(g.peak_cpu) + "% CPU");
    if (g.peak_gpu > 0) peaks.push(Math.round(g.peak_gpu) + "% GPU");
    if (peaks.length > 0) parts.push("peak " + peaks.join(", "));
    if (g.total_secs >= 2) parts.push(fmtDuration(g.total_secs) + " total");
    if (g.has_anomaly) parts.push("sudden");
    return parts.join(" · ");
}

function fmtAgo(unixSecs, nowSecs) {
    if (!unixSecs) return "";
    var diff = Math.max(0, Math.floor((nowSecs || Math.floor(Date.now() / 1000)) - unixSecs));
    if (diff < 120) return "just now";
    if (diff < 3600) return Math.floor(diff / 60) + " min ago";
    if (diff < 86400) return Math.floor(diff / 3600) + " h ago";
    return Math.floor(diff / 86400) + " d ago";
}

// Group all known apps/plugins/system services into Apps & Rules banners:
//   active (any Pin/Focus/Ignore rule), apps, opendeck, system.
function groupRulesBySection(rules, searchQuery) {
    var r = rules || {};
    var seenNames = r.seen_names || {};
    var seenApps = r.seen_apps || {};
    var ids = {};

    function ensure(id) {
        if (ids[id]) return;
        var sa = seenApps[id];
        var name = (sa && sa.name) || seenNames[id] || (id === "group:system" ? "System (group)" : id);
        var kind = (sa && sa.kind) || (
            id === "opendeck:host" ? "opendeck_host" :
            id.indexOf("opendeck:") === 0 ? "opendeck_plugin" :
            (id === "group:system" || id.indexOf("sys:") === 0 || name.charAt(0) === "(") ? "system" : "app"
        );
        ids[id] = {
            id: id,
            name: name,
            kind: kind,
            last_seen_ts: (sa && sa.last_seen_ts) || 0,
            pinned: hasId(r.pinned, id),
            focused: hasId(r.focused, id),
            ignored: hasId(r.ignored, id)
        };
    }

    var lists = [r.focused || [], r.pinned || [], r.ignored || []];
    for (var l = 0; l < lists.length; l++) {
        for (var i = 0; i < lists[l].length; i++) ensure(lists[l][i]);
    }
    for (var k in seenApps) ensure(k);
    for (var k2 in seenNames) ensure(k2);

    var q = String(searchQuery || "").trim().toLowerCase();
    var sections = { active: [], apps: [], opendeck: [], system: [] };

    for (var id in ids) {
        var item = ids[id];
        if (q && item.name.toLowerCase().indexOf(q) < 0 && item.id.toLowerCase().indexOf(q) < 0) {
            continue;
        }
        if (item.pinned || item.focused || item.ignored) {
            sections.active.push(item);
        } else if (item.kind === "opendeck_plugin" || item.kind === "opendeck_host") {
            sections.opendeck.push(item);
        } else if (item.kind === "system") {
            sections.system.push(item);
        } else {
            sections.apps.push(item);
        }
    }

    function cmp(a, b) {
        if (a.focused !== b.focused) return a.focused ? -1 : 1;
        if (a.pinned !== b.pinned) return a.pinned ? -1 : 1;
        if (a.ignored !== b.ignored) return a.ignored ? -1 : 1;
        return a.name.localeCompare(b.name);
    }
    sections.active.sort(cmp);
    sections.apps.sort(cmp);
    sections.opendeck.sort(cmp);
    sections.system.sort(cmp);
    return sections;
}

// Multi-part timeline selection:
// - Plain click: select this part, or click again to return to Whole session.
// - Shift+click (or Ctrl+click): toggle this part in/out of multi-selection.
// - Alt+click: select the full range between the last-clicked part and this part.
function updateSegmentSelection(current, anchor, clickedIdx, shiftHeld, altHeld, ctrlHeld, totalCount) {
    var cur = Array.isArray(current) ? current.slice() : [];
    var next = [];
    var nextAnchor = clickedIdx;

    if (altHeld) {
        var from = (anchor !== undefined && anchor !== null && anchor >= 0) ? anchor : clickedIdx;
        var lo = Math.min(from, clickedIdx);
        var hi = Math.max(from, clickedIdx);
        for (var i = lo; i <= hi; i++) next.push(i);
    } else if (shiftHeld || ctrlHeld) {
        var pos = cur.indexOf(clickedIdx);
        next = cur.slice();
        if (pos >= 0) next.splice(pos, 1);
        else next.push(clickedIdx);
        next.sort(function(a, b) { return a - b; });
    } else {
        if (cur.length === 1 && cur[0] === clickedIdx) {
            next = [];
            nextAnchor = -1;
        } else {
            next = [clickedIdx];
        }
    }

    if (totalCount > 1 && next.length >= totalCount) {
        next = [];
        nextAnchor = -1;
    }
    return { selected: next, anchor: nextAnchor };
}

function formatSelectedSegmentsLabel(selected, segments) {
    var total = (segments || []).length;
    var sel = Array.isArray(selected) ? selected : [];
    if (sel.length === 0 || sel.length >= total) {
        return total + (total === 1 ? " part" : " parts") + " · Whole session";
    }
    if (sel.length === 1) {
        var idx = sel[0];
        return "Part #" + (idx + 1) + " of " + total + " · " + cutLabel(segments[idx] ? segments[idx].cut_reason : "");
    }
    var contiguous = true;
    for (var i = 1; i < sel.length; i++) {
        if (sel[i] !== sel[i - 1] + 1) { contiguous = false; break; }
    }
    if (contiguous) {
        return "Parts #" + (sel[0] + 1) + "–#" + (sel[sel.length - 1] + 1) + " of " + total;
    }
    return "Parts " + sel.map(function(n) { return "#" + (n + 1); }).join(", ") + " of " + total;
}

function sensitivityText(r) {
    if (!r) return "";
    return "Catches an app that uses over " + r.cpu_spike_pct + "% CPU or " + r.gpu_spike_pct
        + "% GPU, or a quiet app that suddenly uses over " + r.anomaly_cpu_pct + "% CPU or "
        + r.anomaly_gpu_pct + "% GPU, for at least " + r.spike_min_secs + " s.";
}

// One line per app from the saved trend points: the average of the earlier runs and the latest run.
function trendLines(points) {
    var byId = {}, list = [];
    (points || []).slice().sort(function(a, b) { return a.ts - b.ts; }).forEach(function(p) {
        if (!byId[p.app_id]) {
            byId[p.app_id] = { id: p.app_id, runs: [] };
            list.push(byId[p.app_id]);
        }
        byId[p.app_id].name = p.app_name;
        byId[p.app_id].runs.push(p);
    });
    function num(v) { return v < 9.95 ? v.toFixed(1) : String(Math.round(v)); }
    function arrow(from, to) { return from === to ? to : from + " → " + to; }
    list.forEach(function(t) {
        var last = t.runs[t.runs.length - 1], earlier = t.runs.slice(0, -1);
        function before(key) {
            return earlier.reduce(function(sum, p) { return sum + (p[key] || 0); }, 0) / earlier.length;
        }
        var cpu = num(last.cpu_secs_per_hour || 0), ram = fmtBytes(last.ram_peak_bytes || 0);
        t.now = last.cpu_secs_per_hour || 0;
        t.change = 0; // -1 better, 1 worse
        if (earlier.length > 0) {
            var was = before("cpu_secs_per_hour");
            cpu = arrow(num(was), cpu);
            ram = arrow(fmtBytes(before("ram_peak_bytes")), ram);
            // Small differences are noise.
            if (Math.abs(t.now - was) >= Math.max(2, was * 0.15)) t.change = t.now > was ? 1 : -1;
        }
        t.text = cpu + " s/hour · " + ram + " · " + t.runs.length + (t.runs.length === 1 ? " session" : " sessions");
        t.details = t.runs.slice(-6).reverse().map(function(p) {
            return (p.session_label || fmtDateShort(p.ts)) + ": " + num(p.cpu_secs_per_hour || 0) + " s/hour · "
                + fmtBytes(p.ram_peak_bytes || 0)
                + (p.wakeups_per_sec > 0 ? " · " + num(p.wakeups_per_sec) + " wake-ups/s" : "");
        }).join("\n");
    });
    list.sort(function(a, b) { return b.now - a.now; });
    return list;
}
