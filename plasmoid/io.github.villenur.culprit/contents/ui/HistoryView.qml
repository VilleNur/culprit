import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as K
import org.kde.plasma.components as C
import "logic.js" as Logic

// History, Keep/Label, Baseline & multi-session comparison, and Pinned-App Trends view.
ColumnLayout {
    id: root
    property string baselineId: ""
    property var compareTargetIds: []
    property bool compareIncludeSystem: false
    property string editingLabelId: ""
    property string confirmDeleteId: ""
    property bool showAllHistory: false
    property bool showAllTrends: false
    readonly property var trendLines: Logic.trendLines(Backend.trends)
    signal openSession(string sessionId)

    function sessionTitle(meta) {
        if (!meta) return ""
        return meta.label ? meta.label : Logic.fmtDateShort(meta.start_ts)
    }

    function fmtPctDelta(ch) {
        if (ch === null || ch === undefined) return ""
        if (Math.abs(ch) > 500) return "" // huge ratio from tiny baseline — actual before→after numbers tell the story
        return " (" + (ch > 0 ? "+" : "") + Math.round(ch) + "%)"
    }

    function toggleCompareTarget(id) {
        const cur = compareTargetIds.slice()
        const idx = cur.indexOf(id)
        if (idx >= 0) cur.splice(idx, 1)
        else cur.push(id)
        compareTargetIds = cur
        if (cur.length === 0) Backend.comparison = null
        else Backend.compareSessions(baselineId, cur)
    }

    function clearComparison() {
        baselineId = ""
        compareTargetIds = []
        Backend.comparison = null
    }

    readonly property var comparedApps: {
        const all = Backend.comparison?.apps || []
        const filtered = compareIncludeSystem ? all : all.filter(a => a.kind !== "system")
        return filtered.slice(0, 10)
    }

    spacing: K.Units.largeSpacing

    RowLayout {
        Layout.fillWidth: true
        C.Label {
            text: "Saved sessions (" + Backend.history.length + ")"
            font.weight: Font.DemiBold
            Layout.fillWidth: true
        }
    }

    // Hint bar while a baseline is selected before picking targets
    K.InlineMessage {
        Layout.fillWidth: true
        visible: root.baselineId.length > 0 && !Backend.comparison
        text: "Baseline set. Click Compare on one or more other sessions to compare against it."
        actions: [
            K.Action {
                text: "Clear"
                onTriggered: root.clearComparison()
            }
        ]
    }

    // Rich comparison card (supports Baseline vs 1, 2, 3+ sessions!)
    Rectangle {
        visible: !!Backend.comparison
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
                            return "Baseline: " + root.sessionTitle(b) + " → " + tNames
                        }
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
                    text: root.compareIncludeSystem ? "Apps" : "+System"
                    onClicked: root.compareIncludeSystem = !root.compareIncludeSystem
                    QQC2.ToolTip.text: root.compareIncludeSystem ? "Hide system services in comparison" : "Include system services in comparison"
                    QQC2.ToolTip.visible: hovered
                }
                C.ToolButton {
                    icon.name: "dialog-close"
                    onClicked: root.clearComparison()
                    QQC2.ToolTip.text: "Close comparison"
                    QQC2.ToolTip.visible: hovered
                }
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
                            text: crow.multi
                                ? ("CPU " + crow.modelData.base_cpu_avg_pct.toFixed(1) + "% → " + crow.targets.map(t => t.cpu_avg_pct.toFixed(1) + "%").join(" → "))
                                : ("CPU " + crow.modelData.base_cpu_avg_pct.toFixed(1) + "% → " + crow.modelData.new_cpu_avg_pct.toFixed(1) + "%" + root.fmtPctDelta(ch))
                            color: {
                                if (crow.multi) return K.Theme.textColor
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
                            const ramTrail = ts.map(t => Logic.fmtBytes(t.ram_peak_bytes)).join(" → ")
                            const ramDelta = !crow.multi ? Logic.fmtDeltaBytes(m.ram_delta_bytes) : ""
                            parts.push("RAM " + Logic.fmtBytes(m.base_ram_peak_bytes) + " → " + ramTrail + (ramDelta ? (" (" + ramDelta + ")") : ""))

                            const anyGpu = (m.base_gpu_avg_pct || 0) >= 0.2 || ts.some(t => (t.gpu_avg_pct || 0) >= 0.2)
                            if (anyGpu) {
                                parts.push("GPU " + m.base_gpu_avg_pct.toFixed(1) + "% → " + ts.map(t => t.gpu_avg_pct.toFixed(1) + "%").join(" → "))
                            }

                            // 0 also means unknown: the first versions didn't count all threads.
                            const wakes = [m.base_wakeups_sec || 0].concat(ts.map(t => t.wakeups_sec || 0))
                            const anyWake = wakes.every(n => n > 0) && wakes.some(n => n >= 5)
                            if (anyWake) {
                                parts.push("Wake-ups " + Math.round(m.base_wakeups_sec) + " → " + ts.map(t => Math.round(t.wakeups_sec)).join(" → ") + "/s")
                            }

                            const anySpikes = (m.base_spikes || 0) > 0 || ts.some(t => (t.spikes || 0) > 0)
                            if (anySpikes) {
                                parts.push("Spikes " + m.base_spikes + " → " + ts.map(t => t.spikes).join(" → "))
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
        text: Backend.history.length === 0
            ? "No saved sessions yet. Runs under 30 s aren't auto-saved unless starred with Keep."
            : "Runs under 30 s aren't auto-saved unless starred with Keep."
    }

    Repeater {
        model: root.showAllHistory ? Backend.history : Backend.history.slice(0, 20)
        delegate: ColumnLayout {
            id: srow
            required property var modelData
            readonly property bool isBaseline: root.baselineId === modelData.id
            readonly property bool isTarget: root.compareTargetIds.indexOf(modelData.id) >= 0
            Layout.fillWidth: true
            spacing: 2

            K.Separator { Layout.fillWidth: true; opacity: 0.5 }

            RowLayout {
                Layout.fillWidth: true
                spacing: K.Units.smallSpacing

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0
                    C.Label {
                        Layout.fillWidth: true
                        text: (srow.modelData.label ? srow.modelData.label + " · " : "") + Logic.fmtDateShort(srow.modelData.start_ts)
                        textFormat: Text.PlainText
                        font.weight: srow.modelData.keep || srow.isBaseline ? Font.DemiBold : Font.Normal
                        elide: Text.ElideRight
                    }
                    C.Label {
                        Layout.fillWidth: true
                        text: Logic.fmtDuration(srow.modelData.active_secs)
                            + " · " + srow.modelData.segment_count + (srow.modelData.segment_count === 1 ? " part" : " parts")
                            + " · " + srow.modelData.spike_count + (srow.modelData.spike_count === 1 ? " spike" : " spikes")
                            + (srow.modelData.avg_watts != null ? (" · " + srow.modelData.avg_watts + " W") : "")
                        font: K.Theme.smallFont
                        opacity: 0.75
                    }
                }

                // Open & inspect this saved session in the main view
                C.ToolButton {
                    icon.name: "document-open-symbolic"
                    onClicked: root.openSession(srow.modelData.id)
                    QQC2.ToolTip.text: "Open this session to inspect its apps and spikes"
                    QQC2.ToolTip.visible: hovered
                }

                // Keep (prevent auto-pruning)
                C.ToolButton {
                    icon.name: srow.modelData.keep ? "rating" : "rating-unrated"
                    down: pressed || !!srow.modelData.keep
                    onClicked: Backend.keepSession(srow.modelData.id, !srow.modelData.keep)
                    QQC2.ToolTip.text: srow.modelData.keep ? "Kept (won't auto-delete)" : "Keep this session forever"
                    QQC2.ToolTip.visible: hovered
                }

                // Inline label editor
                C.ToolButton {
                    icon.name: "document-edit-symbolic"
                    onClicked: root.editingLabelId = (root.editingLabelId === srow.modelData.id ? "" : srow.modelData.id)
                    QQC2.ToolTip.text: "Add or edit a label (e.g. MyApp v2.0)"
                    QQC2.ToolTip.visible: hovered
                }

                // Baseline / Multi-session Compare toggle
                C.Button {
                    text: !root.baselineId
                        ? "Baseline"
                        : (srow.isBaseline ? "Baseline" : (srow.isTarget ? "Comparing" : "+ Compare"))
                    down: pressed || srow.isBaseline || srow.isTarget
                    onClicked: {
                        if (!root.baselineId) {
                            root.baselineId = srow.modelData.id
                            root.compareTargetIds = []
                        } else if (srow.isBaseline) {
                            root.clearComparison()
                        } else {
                            root.toggleCompareTarget(srow.modelData.id)
                        }
                    }
                    QQC2.ToolTip.text: !root.baselineId
                        ? "Set this session as the baseline to compare others against"
                        : (srow.isBaseline ? "Click to clear baseline" : (srow.isTarget ? "Remove from comparison" : "Add this session to the comparison against the baseline"))
                    QQC2.ToolTip.visible: hovered
                }

                C.ToolButton {
                    icon.name: "edit-delete-symbolic"
                    onClicked: root.confirmDeleteId = (root.confirmDeleteId === srow.modelData.id ? "" : srow.modelData.id)
                    QQC2.ToolTip.text: "Delete session"
                    QQC2.ToolTip.visible: hovered
                }
            }

            RowLayout {
                visible: root.confirmDeleteId === srow.modelData.id
                Layout.fillWidth: true
                spacing: K.Units.smallSpacing
                C.Label {
                    text: "Delete this saved session?"
                    font: K.Theme.smallFont
                    color: K.Theme.negativeTextColor
                    Layout.fillWidth: true
                }
                C.Button {
                    text: "Delete"
                    onClicked: {
                        root.confirmDeleteId = ""
                        if (srow.isBaseline) root.clearComparison()
                        else if (srow.isTarget) root.toggleCompareTarget(srow.modelData.id)
                        Backend.deleteSession(srow.modelData.id)
                    }
                }
                C.Button {
                    text: "Cancel"
                    onClicked: root.confirmDeleteId = ""
                }
            }

            RowLayout {
                visible: root.editingLabelId === srow.modelData.id
                Layout.fillWidth: true
                C.TextField {
                    id: lblField
                    Layout.fillWidth: true
                    placeholderText: "e.g. MyApp v2.0"
                    text: srow.modelData.label || ""
                    onAccepted: {
                        Backend.labelSession(srow.modelData.id, text.trim())
                        root.editingLabelId = ""
                    }
                }
                C.Button {
                    text: "Save"
                    onClicked: {
                        Backend.labelSession(srow.modelData.id, lblField.text.trim())
                        root.editingLabelId = ""
                    }
                }
            }
        }
    }

    C.ToolButton {
        visible: Backend.history.length > 20
        Layout.alignment: Qt.AlignHCenter
        text: root.showAllHistory
            ? "Show fewer sessions"
            : ("Show all " + Backend.history.length + " sessions")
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
            text: "Processor time per hour and peak memory: earlier runs on average → latest run."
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
