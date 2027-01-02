pragma Singleton
import QtQml
import org.kde.plasma.plasma5support as P5
import "logic.js" as Logic

// Shared backend state across all panels. Runs `culprit` on demand and never polls while idle.
QtObject {
    id: backend

    readonly property string bin: "culprit"
    property bool running: false
    property bool hasBattery: false
    property string error: ""
    property string actionError: "" // why the latest click failed, shown for a while
    property string actionNotice: "" // or what it did, when that isn't visible otherwise
    property var selectedSegments: [] // [] = whole session, [0, 2, ...] = selected parts
    property string viewedSessionId: "" // empty = active/live session

    property var session: null
    property var segments: []
    property var battery: null
    property var apps: []
    property var spikes: []
    property var shortages: []
    property var rules: ({
        pinned: [], focused: [], ignored: [], seen_names: {}, seen_apps: {},
        normal_ms: 2000, focus_ms: 500,
        persistent: true, inhibit_sleep: false, retention_days: 30, quiet_days: 2,
        forget_inactive_days: 30,
        track_trends: true, cpu_spike_pct: 30, gpu_spike_pct: 40,
        sensitivity: "normal", spike_min_secs: 2, anomaly_cpu_pct: 4.5, anomaly_gpu_pct: 12,
        notify_spikes: false
    })
    property int historyCount: 0
    property double storageBytes: 0
    property double viewActiveSecs: 0

    property var history: []
    property var trends: []
    property var comparison: null
    property int activeViews: 0
    property int instances: 0
    property int seq: 0

    readonly property bool viewingHistory: viewedSessionId.length > 0
    readonly property bool isRecording: !viewingHistory && !!session && session.state === "recording" && running
    // The running or latest session and its spikes, also while a saved one is shown: the panel follows these.
    property var liveSession: null
    property var liveSpikes: []
    readonly property bool recordingNow: running && liveSession?.state === "recording"

    property P5.DataSource exec: P5.DataSource {
        engine: "executable"
        onNewData: (source, data) => {
            disconnectSource(source)
            const out = (data.stdout || "").trim()
            const err = (data.stderr || "").trim()
            const exitCode = data["exit code"] ?? 0
            if (source.indexOf("#status:") >= 0) {
                if (exitCode !== 0 && !out) {
                    backend.error = err || "Culprit's helper program wasn't found. Run install.sh and restart Plasma."
                    return
                }
                backend.error = ""
                try {
                    const s = JSON.parse(out)
                    backend.running = !!s.running
                    backend.hasBattery = !!s.has_battery
                    backend.session = s.session || null
                    const live = s.viewing_history ? s.live : s
                    backend.liveSession = live?.session || null
                    backend.liveSpikes = live?.spikes || []
                    backend.segments = s.segments || []
                    backend.battery = s.battery || null
                    backend.apps = s.apps || []
                    backend.spikes = s.spikes || []
                    backend.shortages = s.shortages || []
                    if (s.rules) backend.rules = s.rules
                    backend.historyCount = s.history_count || 0
                    backend.storageBytes = s.storage_bytes || 0
                    backend.viewActiveSecs = s.view_active_secs || 0
                } catch (e) {
                    backend.error = "Could not read Culprit's status"
                }
            } else if (source.indexOf("#history:") >= 0) {
                try { backend.history = JSON.parse(out || "[]") } catch (e) {}
            } else if (source.indexOf("#trends:") >= 0) {
                try { backend.trends = JSON.parse(out || "[]") } catch (e) {}
            } else if (source.indexOf("#compare:") >= 0) {
                if (exitCode !== 0) backend.showActionError(err)
                try { backend.comparison = JSON.parse(out || "null") } catch (e) {}
            } else if (source.indexOf("#report:") >= 0) {
                if (exitCode !== 0 || !out) {
                    backend.showActionError(err || "The report could not be made.")
                    return
                }
                backend.reportReady(data.stdout)
            } else if (source.indexOf("#export:") >= 0) {
                if (exitCode !== 0) backend.showActionError(err)
                else backend.showActionNotice("Exported. Copy the file to the other computer and import it in History there.")
            } else if (source.indexOf("#import:") >= 0) {
                if (exitCode !== 0) { backend.showActionError(err); return }
                backend.showActionNotice("Imported. Give it a name that tells which computer it is from.")
                backend.sessionImported(out)
                backend.loadHistory()
                backend.refresh()
            } else if (source.indexOf("#action:") >= 0) {
                if (exitCode !== 0) backend.showActionError(err)
                refreshSoon.restart()
            } else if (source.indexOf("#history-action:") >= 0) {
                if (exitCode !== 0) backend.showActionError(err)
                backend.reloadHistory = true
                refreshSoon.restart()
            }
        }
    }

    signal reportReady(string text)
    signal sessionImported(string id)

    // Poll every 2 s while a popup is open AND recording, or every 5 s while recording in background.
    // Stopped completely when idle and closed (0% background overhead).
    property Timer poll: Timer {
        running: backend.running || backend.activeViews > 0
        interval: backend.activeViews > 0 ? (backend.running && !backend.viewingHistory ? 2000 : 10000) : 5000
        repeat: true
        onTriggered: backend.refresh()
    }

    property Timer refreshSoon: Timer {
        interval: 300 // the recorder needs a moment to read the command
        repeat: false
        onTriggered: {
            backend.refresh()
            // Reading all saved sessions takes a while, so not after every click.
            if (backend.reloadHistory && backend.activeViews > 0) {
                backend.reloadHistory = false
                backend.loadHistory()
            }
        }
    }

    property bool reloadHistory: false
    property Timer actionErrorTimer: Timer {
        interval: 10000
        onTriggered: backend.clearActionMessage()
    }

    // Also when the view changes: a message about History says nothing elsewhere.
    function clearActionMessage() {
        actionErrorTimer.stop()
        actionError = ""
        actionNotice = ""
    }
    onViewedSessionIdChanged: clearActionMessage()

    function showActionError(text) {
        actionNotice = ""
        actionError = String(text || "That didn't work.").replace(/^culprit: /, "")
        actionErrorTimer.restart()
    }

    function showActionNotice(text) {
        actionError = ""
        actionNotice = text
        actionErrorTimer.restart()
    }

    function runTagged(tag, cmdLine) {
        seq = (seq + 1) % 1000000
        exec.connectSource("export PATH=\"${XDG_BIN_HOME:+$XDG_BIN_HOME:}$HOME/.local/bin:$PATH\"; " + cmdLine + " #" + tag + ":" + seq)
    }

    function refresh() {
        const sessArg = viewedSessionId ? (" --session " + Logic.shellQuote(viewedSessionId)) : ""
        const segArg = (selectedSegments && selectedSegments.length > 0)
            ? (" --segment " + selectedSegments.join(","))
            : ""
        const uiArg = activeViews > 0 ? " --ui-open" : ""
        runTagged("status", bin + " status --json" + uiArg + sessArg + segArg)
    }

    function inspectSession(id) {
        viewedSessionId = id || ""
        selectedSegments = []
        refresh()
    }

    function exitInspect() {
        viewedSessionId = ""
        selectedSegments = []
        refresh()
    }

    function selectSegments(indices) {
        selectedSegments = Array.isArray(indices) ? indices.slice() : []
        refresh()
    }

    function startOpen() {
        viewedSessionId = ""
        selectedSegments = []
        runTagged("action", bin + " start")
    }

    function startUntil(unixSec) {
        viewedSessionId = ""
        selectedSegments = []
        runTagged("action", bin + " start --until " + Math.round(unixSec))
    }

    function stop() { runTagged("action", bin + " stop") }
    function reset() { viewedSessionId = ""; selectedSegments = []; runTagged("action", bin + " reset") }
    function clearSpikes() { runTagged("action", bin + " clear-spikes") }
    function restoreSpikes() { runTagged("action", bin + " restore-spikes") }

    function setAppRule(action, appId) {
        runTagged("action", bin + " rules " + action + " " + Logic.shellQuote(appId))
    }

    // Several rule commands for one app, in this order. The session ones go to the shown session.
    function runRules(commands, appId) {
        const saved = viewingHistory ? (" --session " + Logic.shellQuote(viewedSessionId)) : ""
        runTagged(viewingHistory ? "history-action" : "action", commands.map(c => bin + " rules " + c + " " + Logic.shellQuote(appId)
            + (c.startsWith("session-") ? saved : "")).join(" && "))
    }

    function setRuleOption(key, value) {
        runTagged("action", bin + " rules set " + Logic.shellQuote(key) + " " + Logic.shellQuote(String(value)))
    }

    // A session that ends by itself is saved: show it without a Refresh button.
    onRunningChanged: if (!running && activeViews > 0) { loadHistory(); loadTrends() }

    function loadHistory() { runTagged("history", bin + " history list --json") }
    function loadTrends() { runTagged("trends", bin + " trends --json") }

    function keepSession(id, keep) {
        runTagged("history-action", bin + " history " + (keep ? "keep " : "unkeep ") + Logic.shellQuote(id))
    }

    function labelSession(id, text) {
        runTagged("history-action", bin + " history label " + Logic.shellQuote(id) + " " + Logic.shellQuote(text))
    }

    function exportSession(id, file) {
        runTagged("export", bin + " history export " + Logic.shellQuote(id) + " " + Logic.shellQuote(file))
    }

    function importSession(file) { runTagged("import", bin + " history import " + Logic.shellQuote(file)) }

    function deleteSession(id) {
        if (viewedSessionId === id) viewedSessionId = ""
        runTagged("history-action", bin + " history delete " + Logic.shellQuote(id))
    }

    function compareSessions(baseId, targetIds) {
        const list = Array.isArray(targetIds) ? targetIds : [targetIds]
        if (!baseId || list.length === 0) { comparison = null; return }
        const args = [Logic.shellQuote(baseId)].concat(list.map(id => Logic.shellQuote(id))).join(" ")
        runTagged("compare", bin + " compare " + args + " --json")
    }

    function requestReport(sessionId, segIndices) {
        const sid = sessionId || (viewedSessionId ? viewedSessionId : "active")
        const sArg = " --session " + Logic.shellQuote(sid)
        const gArg = (Array.isArray(segIndices) && segIndices.length > 0)
            ? (" --segment " + segIndices.join(","))
            : ""
        runTagged("report", bin + " report" + sArg + gArg)
    }

    Component.onCompleted: refresh()
}
