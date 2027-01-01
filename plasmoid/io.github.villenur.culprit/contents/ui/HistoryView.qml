import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as K
import org.kde.plasma.components as C
import "logic.js" as Logic

// Saved sessions, comparing them, and the trends of pinned apps.
ColumnLayout {
    id: root
    property var compareIds: [] // in the order they were clicked
    readonly property bool comparing: compareIds.length > 1 && !!Backend.comparison
    property bool compareIncludeSystem: false
    property string editingLabelId: ""
    property string confirmDeleteId: ""
    property bool showAllHistory: false
    property bool showAllTrends: false
    // The running session, or a stopped one that was too short to be saved. Naming or starring the
    // running one also saves it, so it's left out of the list below until it ends.
    readonly property var currentSession: Logic.currentSession(Backend.session, Backend.history, Backend.isRecording)
    // Only the id: the session itself changes on every update, and a new list would rebuild the rows
    // and wipe a name being typed.
    readonly property string currentId: currentSession?.id || ""
    readonly property var savedSessions: Backend.history.filter(h => h.id !== root.currentId)
    readonly property var trendLines: Logic.trendLines(Backend.trends)
    signal openSession(string sessionId)
    signal importWanted()
    readonly property bool differentComputers: Logic.differentComputers(Backend.comparison)

    Connections {
        target: Backend
        function onSessionImported(id) { root.editingLabelId = id }
    }

    function sessionTitle(meta) {
        if (!meta) return ""
        return meta.label ? meta.label : Logic.fmtDateShort(meta.start_ts)
    }

    function fmtPctDelta(ch) {
        if (ch === null || ch === undefined) return ""
        if (Math.abs(ch) > 500) return "" // huge ratio from a tiny start — actual before→after numbers tell the story
        return " (" + (ch > 0 ? "+" : "") + Math.round(ch) + "%)"
    }

    function toggleCompare(id) {
        const cur = compareIds.slice()
        const idx = cur.indexOf(id)
        if (idx >= 0) cur.splice(idx, 1)
        else cur.push(id)
        compareIds = cur
        const order = Logic.compareOrder(cur, Backend.history)
        Backend.compareSessions(order[0], order.slice(1)) // with less than two, it clears
    }

    function clearComparison() {
        compareIds = []
        Backend.comparison = null
    }

    readonly property var comparedApps: Logic.comparedRows(Backend.comparison?.apps, compareIncludeSystem, 10)

    spacing: K.Units.largeSpacing

    ColumnLayout {
        visible: !!root.currentSession
        Layout.fillWidth: true
        spacing: K.Units.smallSpacing
        C.Label {
            text: Backend.isRecording ? "Recording now" : "Latest session, not saved"
            font.weight: Font.DemiBold
        }
        SessionRow {
            meta: root.currentSession || ({})
            view: root
            current: true
        }
    }

    RowLayout {
        Layout.fillWidth: true
        C.Label {
            text: "Saved sessions (" + root.savedSessions.length + ")"
            font.weight: Font.DemiBold
            Layout.fillWidth: true
        }
        C.ToolButton {
            text: "Import"
            icon.name: "document-import-symbolic"
            onClicked: root.importWanted()
            QQC2.ToolTip.text: "Add a session from another computer. To export one, open it first."
            QQC2.ToolTip.visible: hovered
        }
    }

    K.InlineMessage {
        Layout.fillWidth: true
        visible: root.compareIds.length === 1
        text: "Now click Compare on another session, or on several."
        actions: [
            K.Action {
                text: "Cancel"
                onTriggered: root.clearComparison()
            }
        ]
    }

    // The comparison: the oldest session → the newer ones
    Rectangle {
        visible: root.comparing
        Layout.fillWidth: true
        radius: 6
        color: Qt.alpha(K.Theme.highlightColor, 0.1)
        border.width: 1
        border.color: Qt.alpha(K.Theme.highlightColor, 0.3)
        implicitHeight: cmpCol.implicitHeight + K.Units.largeSpacing

        ColumnLayout {
            id: cmpCol
            anchors { left: parent.left; right: parent.right; top: parent.top; margins: K.Units.smallSpacing + 2 }
            spacing: K.Units.smallSpacing

            RowLayout {
                Layout.fillWidth: true
                spacing: K.Units.smallSpacing
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0
                    C.Label {
                        font.weight: Font.DemiBold
                        text: {
                            const b = Backend.comparison?.baseline
                            const ts = Backend.comparison?.targets || []
                            const tNames = ts.map(t => root.sessionTitle(t)).join(", ")
                            return root.sessionTitle(b) + " → " + tNames
                        }
                        textFormat: Text.PlainText
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                    }
                    C.Label {
                        font: K.Theme.smallFont
                        opacity: 0.78
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                        text: {
                            const b = Backend.comparison?.baseline
                            const ts = Backend.comparison?.targets || []
                            if (!b) return ""
                            let parts = ["Duration: " + Logic.fmtDuration(b.active_secs) + " → " + ts.map(t => Logic.fmtDuration(t.active_secs)).join(" / ")]
                            parts.push("Spikes: " + b.spike_count + " → " + ts.map(t => t.spike_count).join(" / "))
                            if (b.avg_watts != null) {
                                parts.push("Power: " + b.avg_watts + " W → " + ts.map(t => t.avg_watts != null ? (t.avg_watts + " W") : "-").join(" / "))
                            }
                            return parts.join(" · ")
                        }
                    }
                }
                C.ToolButton {
                    text: "System"
                    down: pressed || root.compareIncludeSystem
                    QQC2.ToolTip.text: root.compareIncludeSystem ? "Hide system services" : "Show system services too"
                    QQC2.ToolTip.visible: hovered
                    onClicked: root.compareIncludeSystem = !root.compareIncludeSystem
                }
                C.ToolButton {
                    icon.name: "dialog-close"
                    onClicked: root.clearComparison()
                    QQC2.ToolTip.text: "Close comparison"
                    QQC2.ToolTip.visible: hovered
                }
            }

            C.Label {
                visible: root.differentComputers
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                font: K.Theme.smallFont
                color: K.Theme.neutralTextColor
                text: "From different computers. The same work is a different percentage on another processor, so compare wake-ups and memory first."
            }

            C.Label {
                visible: root.comparedApps.some(a => !Logic.ranInAll(a))
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                font: K.Theme.smallFont
                opacity: 0.72
                text: "–: not running in that session"
            }

            K.Separator { Layout.fillWidth: true; opacity: 0.45 }

            Repeater {
                model: root.comparedApps
                delegate: ColumnLayout {
                    id: crow
                    required property var modelData
                    readonly property var targets: modelData.targets || []
                    readonly property bool multi: targets.length > 1
                    Layout.fillWidth: true
                    spacing: 1

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: K.Units.smallSpacing
                        C.Label {
                            text: crow.modelData.name
                            textFormat: Text.PlainText
                            font.weight: Font.DemiBold
                            font.pixelSize: K.Theme.smallFont.pixelSize
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                        }
                        // Headline CPU summary (2 sessions: before → after; 3+ sessions: series)
                        C.Label {
                            readonly property var ch: crow.modelData.cpu_change_pct
                            readonly property bool comparable: Logic.ranInAll(crow.modelData) && !root.differentComputers
                            text: "CPU " + Logic.series(crow.modelData,
                                    [crow.modelData.base_cpu_avg_pct].concat(crow.targets.map(t => t.cpu_avg_pct)), v => v.toFixed(1) + "%")
                                + (crow.multi || !comparable ? "" : root.fmtPctDelta(ch))
                            color: {
                                if (crow.multi || !comparable) return K.Theme.textColor
                                const d = crow.modelData.new_cpu_avg_pct - crow.modelData.base_cpu_avg_pct
                                if ((ch !== null && ch <= -10) || d <= -0.5) return K.Theme.positiveTextColor
                                if ((ch !== null && ch >= 15) || d >= 0.8) return K.Theme.negativeTextColor
                                return K.Theme.textColor
                            }
                            font: K.Theme.smallFont
                        }
                    }

                    // Second detail line: RAM, GPU, wakeups, and spikes across all selected sessions
                    C.Label {
                        Layout.fillWidth: true
                        font.pixelSize: Math.max(9, K.Theme.smallFont.pixelSize - 1)
                        opacity: 0.78
                        wrapMode: Text.Wrap
                        text: {
                            const m = crow.modelData
                            const ts = crow.targets
                            let parts = []
                            const ramDelta = !crow.multi && Logic.ranInAll(m) ? Logic.fmtDeltaBytes(m.ram_delta_bytes) : ""
                            parts.push("RAM " + Logic.series(m, [m.base_ram_peak_bytes].concat(ts.map(t => t.ram_peak_bytes)), Logic.fmtBytes) + (ramDelta ? (" (" + ramDelta + ")") : ""))

                            const anyGpu = (m.base_gpu_avg_pct || 0) >= 0.2 || ts.some(t => (t.gpu_avg_pct || 0) >= 0.2)
                            if (anyGpu) {
                                parts.push("GPU " + Logic.series(m, [m.base_gpu_avg_pct].concat(ts.map(t => t.gpu_avg_pct)), v => v.toFixed(1) + "%"))
                            }

                            // 0 also means unknown: the first versions didn't count all threads.
                            const wakes = [m.base_wakeups_sec || 0].concat(ts.map(t => t.wakeups_sec || 0))
                            const anyWake = wakes.every(n => n > 0) && wakes.some(n => n >= 5)
                            if (anyWake) {
                                parts.push("Wake-ups " + Math.round(m.base_wakeups_sec) + " → " + ts.map(t => Math.round(t.wakeups_sec)).join(" → ") + "/s")
                            }

                            const anySpikes = (m.base_spikes || 0) > 0 || ts.some(t => (t.spikes || 0) > 0)
                            if (anySpikes) {
                                parts.push("Spikes " + Logic.series(m, [m.base_spikes].concat(ts.map(t => t.spikes)), v => String(v)))
                            }
                            return parts.join(" · ")
                        }
                    }
                }
            }
        }
    }

    C.Label {
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        font: K.Theme.smallFont
        opacity: 0.72
        visible: root.savedSessions.length === 0
        text: "No saved sessions yet."
    }

    Repeater {
        model: root.showAllHistory ? root.savedSessions : root.savedSessions.slice(0, 20)
        delegate: SessionRow {
            required property var modelData
            meta: modelData
            view: root
        }
    }

    C.ToolButton {
        visible: root.savedSessions.length > 20
        Layout.alignment: Qt.AlignHCenter
        text: root.showAllHistory
            ? "Show fewer sessions"
            : ("Show all " + root.savedSessions.length + " sessions")
        onClicked: root.showAllHistory = !root.showAllHistory
    }

    // One line per pinned or always focused app: earlier runs on average, then the latest run
    K.Separator { visible: root.trendLines.length > 0; Layout.fillWidth: true }
    ColumnLayout {
        visible: root.trendLines.length > 0
        Layout.fillWidth: true
        spacing: K.Units.smallSpacing
        C.Label { text: "Trends of pinned apps"; font.weight: Font.DemiBold }
        C.Label {
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            font: K.Theme.smallFont
            opacity: 0.72
            text: "Processor time per hour and peak memory: earlier sessions on average → the latest."
        }
        Repeater {
            model: root.showAllTrends ? root.trendLines : root.trendLines.slice(0, 10)
            delegate: RowLayout {
                id: trow
                required property var modelData
                Layout.fillWidth: true
                C.Label {
                    text: trow.modelData.name
                    textFormat: Text.PlainText
                    font: K.Theme.smallFont
                    Layout.fillWidth: true
                    elide: Text.ElideRight
                }
                C.Label {
                    text: trow.modelData.text
                    font: K.Theme.smallFont
                    color: trow.modelData.change > 0 ? K.Theme.negativeTextColor
                        : (trow.modelData.change < 0 ? K.Theme.positiveTextColor : K.Theme.textColor)
                }
                HoverHandler { id: trendHover }
                QQC2.ToolTip.text: trow.modelData.details
                QQC2.ToolTip.visible: trendHover.hovered
                QQC2.ToolTip.delay: K.Units.toolTipDelay
            }
        }
        C.ToolButton {
            visible: root.trendLines.length > 10
            Layout.alignment: Qt.AlignHCenter
            text: root.showAllTrends ? "Show fewer apps" : ("Show all " + root.trendLines.length + " apps")
            onClicked: root.showAllTrends = !root.showAllTrends
        }
    }
}
