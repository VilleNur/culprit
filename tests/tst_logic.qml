import QtQuick
import QtTest
import "../plasmoid/io.github.villenur.culprit/contents/ui/logic.js" as Logic

TestCase {
    name: "CulpritLogicTests"

    function test_duration_and_bytes() {
        compare(Logic.fmtDuration(42), "42 s")
        compare(Logic.fmtDuration(135), "2 m 15 s")
        compare(Logic.fmtDuration(720), "12 min")
        compare(Logic.fmtDuration(5400), "1 h 30 m")
        compare(Logic.fmtBytes(512 * 1024 * 1024), "512 MB")
        compare(Logic.fmtBytes(2.5 * 1024 * 1024 * 1024), "2.5 GB")
        compare(Logic.fmtDeltaBytes(5 * 1024 * 1024), "")
        compare(Logic.fmtDeltaBytes(50 * 1024 * 1024), "+50 MB")
        compare(Logic.fmtDeltaBytes(-120 * 1024 * 1024), "−120 MB")
    }

    function test_next_time_parsing() {
        const now = new Date(2026, 11, 31, 22, 0, 0).getTime()
        const tsSameDay = Logic.nextTimeSec("23:30", now)
        verify(tsSameDay > now / 1000)
        compare(new Date(tsSameDay * 1000).getHours(), 23)
        compare(new Date(tsSameDay * 1000).getMinutes(), 30)

        const tsTomorrow = Logic.nextTimeSec("08:15", now)
        verify(tsTomorrow > tsSameDay)
        compare(Logic.nextTimeSec("25:99", now), 0)
        compare(Logic.nextTimeSec("not-a-time", now), 0)

        const mins = text => (Logic.nextTimeSec(text, now) - now / 1000) / 60
        compare(mins("30m"), 30)
        compare(mins("30 min"), 30)
        compare(mins("45"), 45)
        compare(mins("2h"), 120)
        compare(mins(" 2 H "), 120)
        compare(mins("1h30m"), 90)
        compare(mins("1h 30"), 90)
        compare(mins("1.5h"), 90)
        compare(mins("1,5h"), 90)
        for (const bad of ["", "0", "0m", "h", "m", "-5", "2d", "200h", "2h;ls"]) {
            compare(Logic.nextTimeSec(bad, now), 0, bad)
        }
    }

    function test_filter_and_sort_apps() {
        const apps = [
            { id: "app:brave", name: "Brave", kind: "app", cpu_secs: 300, cpu_avg_pct: 5.0, ram_peak_bytes: 2e9, wakeups_per_sec: 12, spike_count: 1 },
            { id: "opendeck:weather", name: "Weather", kind: "opendeck_plugin", cpu_secs: 10, cpu_avg_pct: 0.2, ram_peak_bytes: 15e6, wakeups_per_sec: 1, spike_count: 0 },
            { id: "app:noisy", name: "Noisy", kind: "app", cpu_secs: 900, cpu_avg_pct: 15.0, ram_peak_bytes: 1e9, wakeups_per_sec: 40, spike_count: 5 }
        ]
        const rules = {
            pinned: ["opendeck:weather"],
            focused: [],
            ignored: ["app:noisy"]
        }

        // Ignored hidden by default; pinned sorted first even with lower CPU time
        const visible = Logic.filterAndSortApps(apps, rules, 0, 0, false)
        compare(visible.length, 2)
        compare(visible[0].id, "opendeck:weather")
        compare(visible[1].id, "app:brave")

        // OpenDeck filter (index 4)
        const deckOnly = Logic.filterAndSortApps(apps, rules, 4, 0, false)
        compare(deckOnly.length, 1)
        compare(deckOnly[0].id, "opendeck:weather")

        // Show ignored brings Noisy back
        const withIgnored = Logic.filterAndSortApps(apps, rules, 0, 0, true)
        compare(withIgnored.length, 3)

        // System services roll up into ONE "System" row in Apps (index 0), with problematic ones sorted FIRST inside!
        const quietSys = { id: "app:kworker", name: "Kworker", kind: "system", cpu_secs: 50, cpu_avg_pct: 1, ram_peak_bytes: 0, ram_delta_bytes: 0, wakeups_per_sec: 100, spike_count: 0 }
        const rogueSys = { id: "app:journald", name: "Journald", kind: "system", cpu_secs: 200, cpu_avg_pct: 8, ram_peak_bytes: 500e6, ram_delta_bytes: 0, wakeups_per_sec: 400, spike_count: 2 }
        const withSys = apps.concat([quietSys, rogueSys])
        const appsView = Logic.filterAndSortApps(withSys, rules, 0, 0, false)
        compare(appsView.length, 3) // Weather, Brave, + rolled-up System
        const sysRow = appsView.find(a => a.id === "group:system")
        verify(!!sysRow)
        compare(sysRow._systemAlert, true)
        compare(sysRow._memberCount, 2)
        compare(sysRow._members[0].id, "app:journald") // Problematic one is first!
        compare(sysRow.spike_count, 2)
        // All (1) and System (5) still show individual system services flat
        compare(Logic.filterAndSortApps(withSys, rules, 1, 0, false).length, 4)
        compare(Logic.filterAndSortApps(withSys, rules, 5, 0, false).length, 2)

        // Smart sort balances GPU/RAM/spikes against pure CPU time
        const gpuHeavy = { id: "app:llama", name: "Llama", kind: "app", cpu_secs: 60, cpu_avg_pct: 2, gpu_avg_pct: 40, ram_avg_bytes: 8e9, vram_peak_bytes: 8e9, wakeups_per_sec: 50, spike_count: 4 }
        const cpuOnly = { id: "app:cpu", name: "Cpu", kind: "app", cpu_secs: 180, cpu_avg_pct: 5, gpu_avg_pct: 0, ram_avg_bytes: 100e6, vram_peak_bytes: 0, wakeups_per_sec: 2, spike_count: 0 }
        const smart = Logic.filterAndSortApps([cpuOnly, gpuHeavy], { pinned: [], focused: [], ignored: [] }, 0, 0, false)
        compare(smart[0].id, "app:llama")
    }

    function test_cut_labels_and_shell_quote() {
        compare(Logic.cutLabel("plasma_exit"), "After Plasma restart")
        compare(Logic.cutLabel("sleep"), "After sleep")
        compare(Logic.shellQuote("a'b"), "'a'\\''b'")
    }

    function test_group_spikes_worst_first() {
        const spikes = [
            { ts: 100, app_id: "app:rustc", app_name: "Rustc", app_kind: "app", metric: "cpu", kind: "heavy", peak_value: 88, duration_secs: 12 },
            { ts: 95, app_id: "app:java", app_name: "Java", app_kind: "app", metric: "cpu", kind: "anomaly", peak_value: 20, duration_secs: 4 },
            { ts: 90, app_id: "app:rustc", app_name: "Rustc", app_kind: "app", metric: "cpu", kind: "heavy", peak_value: 85, duration_secs: 14 },
            { ts: 80, app_id: "app:llama", app_name: "Llama", app_kind: "app", metric: "gpu", kind: "heavy", peak_value: 98, duration_secs: 30 },
            { ts: 70, app_id: "app:llama", app_name: "Llama", app_kind: "app", metric: "gpu", kind: "heavy", peak_value: 95, duration_secs: 25 },
            { ts: 60, app_id: "app:llama", app_name: "Llama", app_kind: "app", metric: "cpu", kind: "heavy", peak_value: 47, duration_secs: 10 }
        ]
        const groups = Logic.groupSpikesByApp(spikes)
        compare(groups.length, 3)
        compare(groups[0].app_id, "app:llama")
        compare(groups[0].count, 3)
        compare(groups[0].peak_gpu, 98)
        compare(groups[0].peak_cpu, 47)
        compare(groups[1].app_id, "app:rustc")
        compare(groups[1].count, 2)
        compare(groups[2].app_id, "app:java")
        verify(Logic.spikeGroupSummary(groups[0]).indexOf("98% GPU") >= 0)
    }

    function test_filter_spikes_and_igpu_shared_memory_and_ctx_label() {
        const spikes = [
            { ts: 100, app_id: "app:brave", app_name: "Brave", app_kind: "app", metric: "cpu", kind: "heavy", peak_value: 60, duration_secs: 5 },
            { ts: 95, app_id: "app:noisy", app_name: "Noisy", app_kind: "app", metric: "cpu", kind: "heavy", peak_value: 80, duration_secs: 5 },
            { ts: 90, app_id: "sys:indexer", app_name: "Indexer", app_kind: "system", metric: "cpu", kind: "heavy", peak_value: 45, duration_secs: 4 }
        ]
        const filtered = Logic.filterSpikes(spikes, { ignored: ["app:noisy", "group:system"] })
        compare(filtered.length, 1)
        compare(filtered[0].app_id, "app:brave")

        // iGPU with 0 VRAM shows shared GPU memory (GTT), and subline says wake-ups/s
        const igpuApp = {
            id: "app:browser", name: "Browser", kind: "app",
            cpu_avg_pct: 1.5, cpu_secs: 45, ram_avg_bytes: 500e6, ram_delta_bytes: 0,
            gpu_avg_pct: 0.0, gpu_peak_pct: 0.0, vram_peak_bytes: 0, gtt_peak_bytes: 256 * 1024 * 1024,
            wakeups_per_sec: 42.5, spike_count: 0
        }
        verify(Logic.appSummaryLine(igpuApp, false).indexOf("256 MB shared GPU") >= 0)
        compare(Logic.appSubLine(igpuApp).indexOf("wake-ups"), -1, "too few to matter")
    }

    function test_rules_banners_and_fmt_ago() {
        const rules = {
            pinned: ["app:browser"],
            focused: [],
            ignored: [],
            seen_apps: {
                "app:browser": { name: "Browser", kind: "app", last_seen_ts: 1000 },
                "app:notes": { name: "Notes", kind: "app", last_seen_ts: 1000 },
                "opendeck:weather": { name: "Weather", kind: "opendeck_plugin", last_seen_ts: 1000 },
                "app:sd-pam": { name: "(sd-pam)", kind: "system", last_seen_ts: 1000 }
            }
        }
        const g = Logic.groupRulesBySection(rules, "")
        compare(g.active.length, 1)
        compare(g.active[0].id, "app:browser")
        compare(g.apps.length, 1)
        compare(g.apps[0].id, "app:notes")
        compare(g.opendeck.length, 1)
        compare(g.opendeck[0].id, "opendeck:weather")
        compare(g.system.length, 1)
        compare(g.system[0].id, "app:sd-pam")

        // Search filters across all banners
        const s = Logic.groupRulesBySection(rules, "pam")
        compare(s.active.length, 0)
        compare(s.apps.length, 0)
        compare(s.system.length, 1)

        compare(Logic.fmtAgo(1000, 1060), "just now")
        compare(Logic.fmtAgo(1000, 1000 + 3 * 86400), "3 d ago")
    }

    function test_multi_segment_selection() {
        const segs = [
            { cut_reason: "start" }, { cut_reason: "sleep" },
            { cut_reason: "plasma_exit" }, { cut_reason: "sleep" }, { cut_reason: "sleep" }
        ]
        // Plain click selects part 1; clicking again deselects back to Whole session
        let r = Logic.updateSegmentSelection([], -1, 1, false, false, false, 5)
        compare(r.selected, [1])
        compare(r.anchor, 1)
        compare(Logic.formatSelectedSegmentsLabel(r.selected, segs), "Part #2 of 5 · After sleep")

        let r2 = Logic.updateSegmentSelection(r.selected, r.anchor, 1, false, false, false, 5)
        compare(r2.selected, [])
        compare(Logic.formatSelectedSegmentsLabel(r2.selected, segs), "5 parts · Whole session")

        // Shift+click adds individual parts
        let r3 = Logic.updateSegmentSelection([1], 1, 3, true, false, false, 5)
        compare(r3.selected, [1, 3])
        compare(Logic.formatSelectedSegmentsLabel(r3.selected, segs), "Parts #2, #4 of 5")

        // Shift+click removes an already selected part
        let r4 = Logic.updateSegmentSelection([1, 3], 3, 1, true, false, false, 5)
        compare(r4.selected, [3])

        // Alt+click selects full contiguous range between anchor (1) and clicked (3)
        let r5 = Logic.updateSegmentSelection([1], 1, 3, false, true, false, 5)
        compare(r5.selected, [1, 2, 3])
        compare(Logic.formatSelectedSegmentsLabel(r5.selected, segs), "Parts #2–#4 of 5")

        // Selecting all 5 normalizes back to Whole session ([])
        let r6 = Logic.updateSegmentSelection([0], 0, 4, false, true, false, 5)
        compare(r6.selected, [])
    }

    function test_focus_and_ignore_for_one_session() {
        const rules = { pinned: ["app:mail"], focused: ["app:game"], ignored: ["app:noisy"] }
        const session = { session_focused: ["app:editor", "app:noisy"], session_ignored: ["app:rustc", "app:game"] }
        const st = id => Logic.ruleState(id, rules, session)
        verify(st("app:editor").focused && !st("app:editor").focusedAlways)
        verify(st("app:rustc").ignored && !st("app:rustc").ignoredAlways)
        // Ignore wins over Focus, whichever of them is permanent.
        verify(st("app:game").ignored && !st("app:game").focused)
        verify(st("app:noisy").ignoredAlways && !st("app:noisy").focused)
        // Without a session only the permanent rules are left.
        verify(!Logic.ruleState("app:rustc", rules, null).ignored)
        verify(Logic.ruleState("app:game", rules, null).focused)

        const apps = ["mail", "editor", "rustc", "game", "noisy", "calm"].map(n => ({ id: "app:" + n, name: n, kind: "app" }))
        apps.push({ id: "app:dbus", name: "dbus", kind: "system" })
        const names = (filter, all) => Logic.filterAndSortApps(apps, rules, filter, 0, all, session).map(a => a.name).join()
        compare(names(1, false), "editor,mail,calm,dbus")
        compare(names(3, false), "editor")
        compare(Logic.hiddenCount(apps, rules, session), 3)
        compare(Logic.hiddenCount(apps, rules, { session_ignored: ["group:system", "app:gone"] }), 2)
        const spikes = [{ app_id: "app:rustc", app_kind: "app" }, { app_id: "app:mail", app_kind: "app" }]
        compare(Logic.filterSpikes(spikes, rules, session).length, 1)
        compare(Logic.filterSpikes(spikes, rules, null).length, 2)
    }

    function test_clicks_on_focus_and_ignore() {
        compare(Logic.nextRule(false, false, false), "session")
        compare(Logic.nextRule(true, false, false), "off")
        compare(Logic.nextRule(true, true, false), "off")
        compare(Logic.nextRule(false, false, true), "always")
        compare(Logic.nextRule(true, false, true), "always")
        compare(Logic.nextRule(true, true, true), "off")

        compare(Logic.ruleCommands("ignore", "session").join(), "session-ignore")
        compare(Logic.ruleCommands("ignore", "off").join(), "unignore,session-unignore")

        const undo = (rule, how, before) => Logic.undoCommands({ rule: rule, how: how, before: before }).join()
        compare(undo("ignore", "session", { pinned: true }), "unignore,session-unignore")
        compare(undo("ignore", "always", { pinned: true, focused: true, focusedAlways: true }),
            "unignore,session-unignore,pin,focus")
        compare(undo("ignore", "session", { focused: true }), "unignore,session-unignore,session-focus")
        compare(undo("focus", "always", { focused: true }), "unfocus,session-unfocus,unpin,session-focus")
        compare(undo("focus", "always", { pinned: true }), "unfocus,session-unfocus,pin")

        verify(Logic.focusTip({}, 500, 2000).indexOf("every 0.5 s instead of 2 s") > 0)
        verify(Logic.focusTip({ focused: true, focusedAlways: true }, 500, 2000).indexOf("Apps & Rules") > 0)
        compare(Logic.ruleMessage({ rule: "ignore", how: "session", name: "Rustc" }), "Rustc is hidden for this session.")
        compare(Logic.ruleMessage(null), "")
    }

    function test_show_more_tells_how_many_it_adds() {
        compare(Logic.nextRows(90, 12), 50)
        compare(Logic.nextRows(90, 62), 28)
        compare(Logic.nextRows(90, 90), 0)
        compare(Logic.nextRows(3, 12), 0)
    }

    function test_the_newest_spike_is_not_the_most_spikes() {
        compare(Logic.newestSpike([{ ts: 5 }, { ts: 9 }, { ts: 7 }]), 9)
        compare(Logic.newestSpike([]), 0)
        compare(Logic.newestSpike(null), 0)
    }

    function test_trends_are_one_line_per_app() {
        const run = (id, ts, cpu, ram) => ({ app_id: "app:" + id, app_name: id, ts: ts, session_label: "", cpu_secs_per_hour: cpu, ram_peak_bytes: ram * 1024 * 1024, wakeups_per_sec: 3 })
        const lines = Logic.trendLines([
            run("mail", 300, 5, 100), run("web", 300, 20, 500), run("web", 100, 50, 700), run("web", 200, 30, 700), run("mail", 100, 4.5, 100)
        ])
        compare(lines.map(l => l.name).join(), "web,mail")
        compare(lines[0].text, "40 → 20 s/hour · 700 MB → 500 MB · 3 sessions")
        compare(lines[0].change, -1)
        compare(lines[0].details.split("\n").length, 3)
        // A small difference isn't coloured, and equal numbers are shown once.
        compare(lines[1].text, "4.5 → 5.0 s/hour · 100 MB · 2 sessions")
        compare(lines[1].change, 0)
        const one = Logic.trendLines([run("web", 1, 12.3, 500)])[0]
        compare(one.text, "12 s/hour · 500 MB · 1 session")
        compare(Logic.trendLines(null).length, 0)
    }

    readonly property var suspect: ({
        id: "app:web", name: "Web", kind: "app", cpu_avg_pct: 6.3, cores_full: 1, core_full_secs: 180,
        core_full_longest_secs: 90, ram_growth_bytes: 0, always_active: true, wakeups_per_sec: 420, spike_count: 0
    })

    function test_answer_names_the_worst_app_or_says_nothing_is_unusual() {
        const quiet = { id: "app:mail", name: "Mail", kind: "app", cpu_avg_pct: 0.4, spike_count: 1 }
        const sys = Object.assign({}, suspect, { id: "app:kwin", name: "KWin", kind: "system", core_full_secs: 600 })
        const say = (apps, rules, battery) => Logic.answer(apps, rules || {}, {}, !!battery, 600, true).text
        compare(say([quiet]), "Nothing unusual so far.")
        compare(Logic.answer([quiet], {}, {}, false, 600, false).text, "Nothing unusual.")
        compare(Logic.answer([suspect], {}, {}, false, 10, true).text, "", "too early")
        compare(Logic.answer([suspect], {}, null, false, 600, false).text, "", "no session")
        compare(say([quiet, suspect]), "Web stands out: 1 core full for 3 min.")
        compare(say([suspect, sys]), "KWin stands out: 1 core full for 10 min.")
        // Ignored apps don't answer.
        compare(say([suspect, sys], { ignored: ["group:system"] }), "Web stands out: 1 core full for 3 min.")
        compare(say([suspect], { ignored: ["app:web"] }), "Nothing unusual so far.")
        // At most two reasons, the worst first.
        const leaky = Object.assign({}, suspect, { ram_growth_bytes: 3 * 1073741824, ram_growth_secs: 1200, spike_count: 9 })
        compare(say([leaky]), "Web stands out: memory grew by 3.0 GB in 20 min and 1 core full for 3 min.")
        // Never resting is a reason only on battery, and only with a real share of it.
        const restless = { id: "app:chat", name: "Chat", kind: "app", always_active: true, battery_impact_pct: 31 }
        compare(say([restless]), "Nothing unusual so far.")
        compare(say([restless], {}, true), "Chat stands out: hardly ever rests (about 31% of the battery use).")
    }

    function test_marks_cores_and_shortages() {
        compare(Logic.marksText(suspect), "1 core full · Always active")
        compare(Logic.marksText({ cores_full: 3, core_full_secs: 20, ram_growth_bytes: 2e8 }), "3 cores full · Memory growing")
        compare(Logic.marks({ id: "app:x" }).length, 0)

        compare(Logic.fmtCores(3.4, 16), "about 0.5 of a core")
        compare(Logic.fmtCores(25, 16), "about 4.0 cores")
        compare(Logic.fmtCores(0.1, 16), "under 0.1 cores")
        compare(Logic.fmtCores(5, 0), "", "sessions of the first versions")

        compare(Logic.shortageText({ kind: "memory", secs: 12, now: true, app_name: "Web" }), "Memory is nearly full: Web uses the most.")
        compare(Logic.shortageText({ kind: "disk", secs: 180, now: false, app_name: null }), "Programs waited for the disk for 3 min.")
        compare(Logic.shortageText({ kind: "graphics_memory", secs: 60, now: false, app_name: "Game" }), "Graphics memory was nearly full for " + Logic.fmtDuration(60) + ": Game used the most.")
    }

    function test_battery_sorting() {
        const app = (id, impact, energy) => ({ id: id, name: id, kind: "app", battery_impact_pct: impact, energy_weight: energy })
        const order = apps => Logic.filterAndSortApps(apps, {}, 1, Logic.SORT_BATTERY, false).map(a => a.id).join()
        compare(order([app("a", 5, 90), app("b", 40, 1), app("c", undefined, 50)]), "b,a,c")
        // Plugged in all the time: estimated from all use.
        compare(order([app("a", undefined, 9), app("b", undefined, 1), app("c", undefined, 50)]), "c,a,b")
    }

    function test_quiet_rows_leave_out_what_says_nothing() {
        const chat = { id: "app:chat", name: "Chat", kind: "app", cpu_avg_pct: 0.04, cpu_secs: 0.4, ram_avg_bytes: 117 * 1048576, vram_peak_bytes: 761 * 1048576, wakeups_per_sec: 80.9 }
        compare(Logic.appSummaryLine(chat, false), "117 MB · 761 MB VRAM")
        compare(Logic.appSubLine(chat), "")
        const busy = Object.assign({}, chat, { cpu_avg_pct: 0.06, cpu_secs: 4, wakeups_per_sec: 271.4 })
        compare(Logic.appSummaryLine(busy, false), "Avg 0.1% CPU (4 s) · 117 MB · 761 MB VRAM")
        compare(Logic.appSubLine(busy), "271 wake-ups/s")
        compare([0, 4.25, 80.9].map(Logic.fmtRate).join(), "0.0,4.3,81")
    }

    function test_status_line_only_adds_to_the_timer() {
        const s = { start_ts: 1775990000, label: "", inhibit_sleep: false }
        compare(Logic.statusLine(s, true), "")
        compare(Logic.statusLine(Object.assign({}, s, { label: "Test", inhibit_sleep: true }), true), "Test · Blocking sleep")
        verify(Logic.statusLine(s, false).indexOf("Stopped") === 0)
        verify(Logic.statusLine(null, false).indexOf("Off") === 0)
        compare(Logic.timerTip(s, true), "Recording since " + Logic.fmtDateShort(s.start_ts) + ". Time asleep isn't counted.")
        compare(Logic.timerTip(null, false), "")
    }

    function test_history_shows_the_running_session_apart() {
        const s = { id: "b", active_secs: 600 }, history = [{ id: "b" }, { id: "a" }]
        compare(Logic.currentSession(s, history, true), s, "also when a name already saved it")
        compare(Logic.currentSession(s, history, false), null, "finished and saved")
        compare(Logic.currentSession(s, [{ id: "a" }], false), null, "deleted from History")
        const brief = { id: "c", active_secs: 12 }
        compare(Logic.currentSession(brief, history, false), brief, "can still be saved")
        compare(Logic.currentSession(null, history, false), null)
    }

    function test_settings_lists_show_the_value_in_use() {
        const days = [{ text: "1 week", days: 7 }, { text: "Always", days: 0 }]
        compare(Logic.withCurrent(days, "days", 7, "days").length, 2)
        compare(Logic.withCurrent(days, "days", undefined, "days").length, 2)
        const own = Logic.withCurrent(days, "days", 3, "days")
        compare(own[Logic.indexOfValue(own, "days", 3)].text, "3 days")
        compare(Logic.withCurrent([{ text: "1 second", ms: 1000 }], "ms", 2500, "seconds")[1].text, "2.5 seconds")
        compare(Logic.indexOfValue(days, "days", 0), 1)
    }

    function test_sorting_menu() {
        const names = has => Logic.sortChoices(has).map(c => c.text).join()
        compare(names(false), "Smart,CPU,GPU,RAM,Wake-ups,Spikes")
        compare(names(true), "Smart,CPU,GPU,RAM,Wake-ups,Spikes,Battery")
        compare([0, 1, 2, 6, 7, 99].map(n => Logic.sortInUse(n, false)).join(), "0,2,2,6,0,0", "1 was CPU time")
        compare(Logic.sortInUse(Logic.SORT_BATTERY, true), Logic.SORT_BATTERY)
    }

    function test_compared_sessions_go_from_old_to_new() {
        const history = [{ id: "new", start_ts: 30 }, { id: "mid", start_ts: 20 }, { id: "old", start_ts: 10 }]
        compare(Logic.compareOrder(["new", "old", "mid"], history).join(), "old,mid,new")
        compare(Logic.compareOrder(["new", "deleted"], history).join(), "new")
        compare(Logic.compareOrder([], history).length, 0)
    }

    function test_comparing_apps_that_did_not_run() {
        const both = { kind: "app", name: "Both", base_ram_peak_bytes: 9, targets: [{ ram_peak_bytes: 9 }] }
        const gone = { kind: "app", name: "Gone", base_ram_peak_bytes: 9, targets: [{ ram_peak_bytes: 0 }] }
        const sys = { kind: "system", name: "Sys", base_ram_peak_bytes: 9, targets: [{ ram_peak_bytes: 9 }] }
        const pct = v => v.toFixed(1) + "%"
        compare(Logic.series(both, [2.3, 0], pct), "2.3% → 0.0%")
        compare(Logic.series(gone, [2.3, 0], pct), "2.3% → –")
        compare(Logic.comparedRows([gone, sys, both], false, 10).map(a => a.name).join(), "Both,Gone")
        compare(Logic.comparedRows([gone, sys, both], true, 2).map(a => a.name).join(), "Sys,Both")
        compare(Logic.comparedRows(undefined, true, 2).length, 0)
    }

    function test_hidden_graphics_use_is_not_zero() {
        const a = { gpu_avg_pct: 0.5, gpu_peak_pct: 3, gpu_secs: 2 }
        compare(Logic.gpuLine(a), "GPU: avg 0.50% · peak 3.0%")
        compare(Logic.gpuLine(Object.assign({}, a, { gpu_unreadable: true })), "GPU: avg at least 0.50% · peak 3.0%")
        compare(Logic.gpuLine({ gpu_secs: 0 }), "GPU: avg 0.00% · peak 0.0%")
        compare(Logic.gpuLine({ gpu_secs: 0, gpu_unreadable: true }), "GPU: not available (reading it needs root)")
    }

    function test_newly_always_active_stands_out() {
        const mark = isNew => Logic.marks({ always_active: true, active_is_new: isNew, wakeups_per_sec: 300 })[0]
        compare(mark(false).text, "Always active")
        compare(mark(false).bad, false)
        compare(mark(true).text, "Always active · new")
        compare(mark(true).bad, true)
        verify(mark(true).tip.indexOf("earlier sessions") > 0)
        verify(mark(false).tip.indexOf("earlier sessions") < 0)
    }

    function test_export_and_import_helpers() {
        compare(Logic.filePath("file:///home/me/My%20file%20%C3%A4.json"), "/home/me/My file ä.json")
        compare(Logic.filePath("https://example.org/x.json"), "")
        compare(Logic.filePath("file://server/share/x.json"), "")
        compare(Logic.filePath(undefined), "")
        compare(Logic.exportName({ id: "20260101-120000", label: "" }), "culprit-20260101-120000.json")
        compare(Logic.exportName({ id: "a", label: "Läppäri: akku/2" }), "culprit-Läppäri-akku2.json")
        compare(Logic.exportName(null), "culprit-session.json")
        const own = { imported: false }, other = { imported: true }
        compare(Logic.differentComputers({ baseline: own, targets: [own, other] }), true)
        compare(Logic.differentComputers({ baseline: other, targets: [own] }), true)
        compare(Logic.differentComputers({ baseline: own, targets: [own] }), false)
        compare(Logic.differentComputers({ baseline: other, targets: [other] }), false)
        compare(Logic.differentComputers(null), false)
    }
}
