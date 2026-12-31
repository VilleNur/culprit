.pragma library

var MINUTE = 60000;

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

function shortSpan(mins) {
    var m = Math.max(0, Math.round(mins || 0));
    if (m < 60) return m + " min";
    var h = Math.floor(m / 60);
    var r = m % 60;
    return r ? (h + " h " + r + " m") : (h + " h");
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

// Parses "HH:MM" into the next future unix timestamp in seconds, or 0 if invalid.
function nextTimeSec(text, nowMs) {
    var m = /^\s*(\d{1,2})[:.](\d{2})\s*$/.exec(text || "");
    if (!m) return 0;
    var h = Number(m[1]), min = Number(m[2]);
    if (h > 23 || min > 59) return 0;
    var d = new Date(nowMs);
    d.setHours(h, min, 0, 0);
    if (d.getTime() <= nowMs) d.setDate(d.getDate() + 1);
    return Math.floor(d.getTime() / 1000);
}

function cutLabel(reason) {
    switch (reason) {
        case "start": return "Started";
        case "sleep": return "After sleep";
        case "pause": return "After pause";
        case "plasma_exit": return "After Plasma restart";
        case "manual": return "Manual split";
        default: return reason || "Split";
    }
}

function cutShort(reason) {
    switch (reason) {
        case "sleep": return "Sleep";
        case "pause": return "Pause";
        case "plasma_exit": return "Plasma";
        case "manual": return "Split";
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
        if (m._systemAlert) g._systemAlert = true;
    }
    g.cpu_avg_pct = Math.min(100, g.cpu_avg_pct);
    g.gpu_avg_pct = Math.min(100, g.gpu_avg_pct);
    return g;
}

function filterAndSortApps(apps, rules, filterIdx, sortIdx, showIgnored) {
    var r = rules || { pinned: [], focused: [], ignored: [] };
    var out = [];
    var sysMembers = [];
    for (var i = 0; i < (apps || []).length; i++) {
        var a = apps[i];
        var isPinned = hasId(r.pinned, a.id);
        var isFocused = hasId(r.focused, a.id);
        var isIgnored = hasId(r.ignored, a.id);
        var sysAlert = isSystemMisbehaving(a);

        if (isIgnored && !showIgnored) continue;

        var decorated = Object.assign({}, a, {
            _pinned: isPinned,
            _focused: isFocused,
            _ignored: isIgnored,
            _systemAlert: sysAlert
        });

        // 0 = Apps & plugins: roll non-pinned/non-focused system services into ONE summary "System" row.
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
        var sysPinned = hasId(r.pinned, "group:system");
        var sysIgnored = hasId(r.ignored, "group:system");
        if (!sysIgnored || showIgnored) {
            out.push(buildSystemGroup(sysMembers, sysPinned, sysIgnored));
        }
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

function smartScore(a) {
    var cpu = (a.cpu_avg_pct || 0) * 3.0;
    var gpu = (a.gpu_avg_pct || 0) * 2.5;
    var gib = 1024 * 1024 * 1024;
    var ram = ((a.ram_avg_bytes || a.ram_last_bytes || 0) / gib) * 4.0;
    var gpuMem = (a.vram_peak_bytes || 0) > 0 ? a.vram_peak_bytes : (a.gtt_peak_bytes || 0);
    var vram = (gpuMem / gib) * 3.0;
    var wake = Math.min(25, (a.wakeups_per_sec || 0) * 0.04);
    var spikes = Math.min(30, (a.spike_count || 0) * 3.0);
    return cpu + gpu + ram + vram + wake + spikes;
}

function metricOf(a, sortIdx) {
    switch (sortIdx) {
        case 0: return smartScore(a);
        case 1: return a.cpu_secs || 0;
        case 2: return a.cpu_avg_pct || 0;
        case 3: return a.gpu_avg_pct || 0;
        case 4: return a.ram_peak_bytes || 0;
        case 5: return a.wakeups_per_sec || 0;
        case 6: return a.spike_count || 0;
        default: return smartScore(a);
    }
}

function appSummaryLine(a, hasBattery) {
    var parts = [];
    parts.push("Avg " + (a.cpu_avg_pct || 0).toFixed(1) + "% CPU (" + fmtDuration(a.cpu_secs || 0) + ")");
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
        parts.push("~" + Math.round(a.battery_impact_pct) + "% bat");
    }
    return parts.join(" · ");
}

function appSubLine(a) {
    var parts = [];
    if (a.kind === "system_group" && Array.isArray(a._members) && a._members.length > 0) {
        parts.push("Top: " + a._members[0].name);
    }
    if (a._focused) parts.push("Focused");
    if ((a.cpu_peak_pct || 0) >= 1.0) parts.push("Peak " + Math.round(a.cpu_peak_pct) + "% CPU");
    if ((a.gpu_peak_pct || 0) >= 2.0) parts.push("Peak " + Math.round(a.gpu_peak_pct) + "% GPU");
    if ((a.wakeups_per_sec || 0) >= 5.0 || a._focused) {
        parts.push((a.wakeups_per_sec || 0).toFixed(1) + " ctx/s");
    }
    if ((a.spike_count || 0) > 0) {
        parts.push(a.spike_count + (a.spike_count === 1 ? " spike" : " spikes"));
    }
    return parts.join(" · ");
}

function filterSpikes(spikes, rules) {
    var r = rules || { ignored: [] };
    var ignoreSys = hasId(r.ignored, "group:system");
    var out = [];
    for (var i = 0; i < (spikes || []).length; i++) {
        var sp = spikes[i];
        if (hasId(r.ignored, sp.app_id)) continue;
        if (ignoreSys && sp.app_kind === "system") continue;
        out.push(sp);
    }
    return out;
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
