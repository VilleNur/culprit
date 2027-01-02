import QtQuick
import QtQuick.Layouts
import QtQuick.Dialogs
import QtQuick.Controls as QQC2
import org.kde.kirigami as K
import org.kde.plasma.plasmoid
import org.kde.plasma.core as Core
import org.kde.plasma.components as C
import org.kde.plasma.extras as Extras
import "logic.js" as Logic

PlasmoidItem {
    id: root
    readonly property var cfg: Plasmoid.configuration
    readonly property bool vertical: Plasmoid.formFactor === Core.Types.Vertical

    property bool showHistory: false
    onShowHistoryChanged: Backend.clearActionMessage()
    property bool pinnedPopup: false
    property string expandedAppId: ""
    property string expandedSpikeAppId: ""
    readonly property int spikeViewMode: cfg.lastSpikeView
    // Rows beyond the number in the settings, added by Show more.
    property int moreSpikes: 0
    property int moreApps: 0
    readonly property int filterIdx: cfg.lastView
    readonly property int sortIdx: Logic.sortInUse(cfg.lastSort, Backend.hasBattery)
    readonly property var answer: Logic.answer(
        Backend.apps, Backend.rules, Backend.session, Backend.hasBattery, Backend.viewActiveSecs, Backend.isRecording
    )
    property bool showIgnored: false
    // The latest Focus or Ignore click, for the message with Undo: { rule, id, name, how, before }
    property var lastRule: null
    property bool spikesCleared: false
    property bool spikeAttentionActive: false
    property double lastSpikeSeen: 0
    // Of the running session, also while a saved one is shown.
    readonly property var liveSpikes: Logic.filterSpikes(Backend.liveSpikes, Backend.rules, Backend.liveSession)

    readonly property var filteredApps: Logic.filterAndSortApps(
        Backend.apps, Backend.rules, filterIdx, sortIdx, showIgnored, Backend.session
    )
    readonly property var displayedApps: filteredApps.slice(0, cfg.maxRows + moreApps)
    readonly property var visibleSpikes: Logic.filterSpikes(Backend.spikes, Backend.rules, Backend.session)
    readonly property var groupedSpikes: Logic.groupSpikesByApp(visibleSpikes)
    readonly property var displayedSpikeGroups: spikeViewMode === 0
        ? groupedSpikes.slice(0, cfg.maxSpikeRows + moreSpikes)
        : []
    readonly property int ignoredCount: Logic.hiddenCount(Backend.apps, Backend.rules, Backend.session)

    function openHistory() {
        showHistory = true
        // Its first row is the running session, not the saved one being viewed.
        if (Backend.viewingHistory) Backend.exitInspect()
        Backend.loadHistory()
        Backend.loadTrends()
    }

    function clickRule(rule, id, name, ctrl) {
        const st = Logic.ruleState(id, Backend.rules, Backend.session)
        const how = rule === "focus"
            ? Logic.nextRule(st.focused, st.focusedAlways, ctrl)
            : Logic.nextRule(st.ignored, st.ignoredAlways, ctrl)
        Backend.runRules(Logic.ruleCommands(rule, how), id)
        spikesCleared = false
        if (rule === "ignore" && how !== "off") {
            if (expandedAppId === id) expandedAppId = ""
            if (expandedSpikeAppId === id) expandedSpikeAppId = ""
        }
        if (how === "off") {
            lastRule = null
        } else {
            lastRule = { rule: rule, id: id, name: name || id, how: how, before: st }
            ruleTimer.restart()
        }
    }

    function makeLastRulePermanent() {
        const r = lastRule
        Backend.runRules(Logic.ruleCommands(r.rule, "always"), r.id)
        lastRule = Object.assign({}, r, { how: "always" })
        ruleTimer.restart()
    }

    function clearSpikes() {
        expandedSpikeAppId = ""
        lastRule = null
        Backend.clearSpikes()
        spikesCleared = true
        ruleTimer.restart()
    }

    function undoLastRule() {
        if (spikesCleared) {
            spikesCleared = false
            Backend.restoreSpikes()
            return
        }
        const r = lastRule
        lastRule = null
        Backend.runRules(Logic.undoCommands(r), r.id)
    }

    // Only a spike that began later is new: others come back with Undo, or when their app is no longer ignored.
    onLiveSpikesChanged: {
        const newest = Logic.newestSpike(liveSpikes)
        if (Backend.recordingNow && cfg.showSpikeTint && newest > lastSpikeSeen) {
            spikeAttentionActive = true
            attentionTimer.restart()
        } else if (newest === 0) {
            spikeAttentionActive = false
            attentionTimer.stop()
        }
        lastSpikeSeen = Math.max(lastSpikeSeen, newest)
    }

    // Keyed lookup maps + in-place ListModels so 2-second refreshes update data in place
    // without destroying delegates (keeping hover tooltips, menus, and scroll rock-solid).
    property var appsById: ({})
    property var spikeGroupsById: ({})
    ListModel { id: appsModel }
    ListModel { id: spikeGroupsModel }

    function syncIdModel(model, items, keyField) {
        const ids = []
        const want = {}
        for (let i = 0; i < items.length; i++) {
            const id = String(items[i][keyField])
            ids.push(id)
            want[id] = true
        }
        for (let i = model.count - 1; i >= 0; i--) {
            if (!want[model.get(i).itemId]) model.remove(i)
        }
        for (let i = 0; i < ids.length; i++) {
            const id = ids[i]
            let found = -1
            for (let j = i; j < model.count; j++) {
                if (model.get(j).itemId === id) { found = j; break }
            }
            if (found === i) continue
            if (found > i) model.move(found, i, 1)
            else model.insert(i, { itemId: id })
        }
    }

    function syncAppsModel() {
        const map = {}
        const list = displayedApps
        for (let i = 0; i < list.length; i++) map[list[i].id] = list[i]
        appsById = map
        syncIdModel(appsModel, list, "id")
    }

    function syncSpikesModel() {
        const map = {}
        const list = displayedSpikeGroups
        for (let i = 0; i < list.length; i++) map[list[i].app_id] = list[i]
        spikeGroupsById = map
        syncIdModel(spikeGroupsModel, list, "app_id")
    }

    onDisplayedAppsChanged: syncAppsModel()
    onDisplayedSpikeGroupsChanged: syncSpikesModel()

    readonly property double stopsAt: Backend.isRecording ? (Backend.session?.until_ts || 0) : 0

    // The timer in the top bar tells that it's recording, so this is empty when there's nothing to add.
    readonly property string monitorStatusLine: Backend.error || Logic.statusLine(Backend.session, Backend.isRecording)

    readonly property string batteryStatusLine: {
        const b = Backend.battery
        if (!Backend.hasBattery || !cfg.showBatteryRow || !b || !b.present) return ""
        let parts = []
        if (b.drain_pct !== null && b.drain_pct !== undefined && b.drain_pct > 0) {
            parts.push("Battery −" + Math.abs(b.drain_pct).toFixed(0) + "%")
        } else if (b.end_pct !== null && b.end_pct !== undefined) {
            parts.push("Battery " + Math.round(b.end_pct) + "%")
        }
        if ((b.sleep_drain_pct || 0) >= 0.5) {
            parts.push("sleep −" + Math.round(b.sleep_drain_pct) + "%")
        }
        if (b.avg_watts !== null && b.avg_watts !== undefined) {
            parts.push("avg " + b.avg_watts.toFixed(1) + " W")
        } else if (b.last_watts !== null && b.last_watts !== undefined && b.discharging_now) {
            parts.push(b.last_watts.toFixed(1) + " W")
        }
        if (!b.discharging_now && b.on_battery_secs <= 0) {
            parts.push("plugged in")
        }
        return parts.join(" · ")
    }

    // Pulse NeedsAttentionStatus only briefly (6 s) on a new spike so auto-hide panels
    // are never stuck open indefinitely.
    Plasmoid.status: Backend.recordingNow && root.spikeAttentionActive && cfg.showSpikeTint
        ? Core.Types.NeedsAttentionStatus
        : Core.Types.ActiveStatus
    Plasmoid.icon: "utilities-system-monitor-symbolic"
    // A file window takes the focus, which would close the pop-up.
    hideOnWindowDeactivate: !root.pinnedPopup && !exportDialog.visible && !importDialog.visible

    // Hover shows NOTHING by default (hoverMode === 0), and also stays hidden whenever
    // the chosen hover mode has nothing meaningful to show (e.g., no pinned apps and no spikes).
    readonly property string hoverBody: {
        if (cfg.hoverMode === 0 || !Backend.liveSession) return ""
        let lines = []
        // The apps of a saved session would look like the present ones.
        const list = Backend.viewingHistory ? [] : cfg.hoverMode === 1
            ? filteredApps.filter(a => a._pinned || a._focused).slice(0, 4)
            : filteredApps.slice(0, 3)
        for (let i = 0; i < list.length; i++) {
            lines.push(list[i].name + ": " + Logic.appSummaryLine(list[i], Backend.hasBattery))
        }
        if (root.liveSpikes.length > 0) {
            const sp = root.liveSpikes[0]
            lines.push("Latest spike: " + sp.app_name + " " + sp.metric.toUpperCase() + " " + Math.round(sp.peak_value) + "%")
        }
        return lines.join("\n")
    }
    toolTipMainText: hoverBody.length > 0 ? "Culprit" : ""
    toolTipSubText: hoverBody
    toolTipTextFormat: Text.PlainText

    Component.onCompleted: {
        Backend.instances += 1
        syncAppsModel()
        syncSpikesModel()
    }

    onExpandedChanged: {
        if (root.expanded) {
            Backend.activeViews += 1
            Backend.refresh()
            if (root.showHistory) {
                Backend.loadHistory()
                Backend.loadTrends()
            }
        } else {
            Backend.activeViews = Math.max(0, Backend.activeViews - 1)
            Backend.clearActionMessage()
        }
    }

    // In widget-only mode, stop only when the last copy of Culprit unloads (safe across multi-panel setups).
    Component.onDestruction: {
        if (root.expanded) Backend.activeViews = Math.max(0, Backend.activeViews - 1)
        Backend.instances = Math.max(0, Backend.instances - 1)
        if (Backend.instances === 0 && Backend.running && Backend.session && !Backend.session.persistent) {
            Backend.stop()
        }
    }

    FileDialog {
        id: exportDialog
        property string sessionId
        title: "Export Session"
        fileMode: FileDialog.SaveFile
        defaultSuffix: "json"
        nameFilters: ["Culprit sessions (*.json)"]
        onAccepted: {
            const file = Logic.filePath(selectedFile)
            if (file) Backend.exportSession(sessionId, file)
            else Backend.showActionError("Choose a folder on this computer.")
        }
    }
    FileDialog {
        id: importDialog
        title: "Import Session"
        fileMode: FileDialog.OpenFile
        nameFilters: ["Culprit sessions (*.json)"]
        onAccepted: {
            const file = Logic.filePath(selectedFile)
            if (file) Backend.importSession(file)
            else Backend.showActionError("Choose a file on this computer.")
        }
    }

    TextEdit { id: clipboard; visible: false; textFormat: TextEdit.PlainText }
    Connections {
        target: Backend
        function onReportReady(text) {
            clipboard.text = text
            clipboard.selectAll()
            clipboard.copy()
            copyToast.visible = true
            copyTimer.restart()
        }
    }
    Timer { id: copyTimer; interval: 2200; onTriggered: copyToast.visible = false }
    Timer { id: ruleTimer; interval: 8000; onTriggered: { root.lastRule = null; root.spikesCleared = false } }
    Timer { id: attentionTimer; interval: 6000; onTriggered: root.spikeAttentionActive = false }

    compactRepresentation: MouseArea {
        hoverEnabled: true
        acceptedButtons: Qt.LeftButton | Qt.MiddleButton
        onClicked: mouse => {
            if (mouse.button !== Qt.MiddleButton) {
                root.expanded = !root.expanded
            } else if (root.cfg.middleClick === 0) {
                if (Backend.recordingNow) Backend.stop()
                else Backend.startOpen()
            } else if (Backend.session) {
                Backend.requestReport("", Backend.selectedSegments)
            }
        }

        Layout.minimumWidth: root.vertical ? 0 : row.implicitWidth + 8
        Layout.preferredWidth: Layout.minimumWidth
        Layout.minimumHeight: root.vertical ? row.implicitHeight + 8 : 0
        Layout.preferredHeight: Layout.minimumHeight

        RowLayout {
            id: row
            anchors.centerIn: parent
            spacing: 4

            CulpritIcon {
                Layout.preferredWidth: K.Units.iconSizes.smallMedium
                Layout.preferredHeight: Layout.preferredWidth
                recording: Backend.recordingNow
                spiked: root.liveSpikes.length > 0
                showSpikeTint: root.cfg.showSpikeTint
                showRecDot: root.cfg.showRecDot
            }

            C.Label {
                visible: root.cfg.showTimeInPanel && !root.vertical && Backend.recordingNow
                text: Logic.fmtDuration(Backend.liveSession?.active_secs || 0)
                font.features: ({"tnum": 1})
                opacity: 0.85
            }
        }
    }

    fullRepresentation: Extras.Representation {
        Layout.minimumWidth: K.Units.gridUnit * 22
        Layout.preferredWidth: K.Units.gridUnit * 25
        Layout.minimumHeight: Math.min(K.Units.gridUnit * 36, Math.max(K.Units.gridUnit * 18, mainCol.implicitHeight + header.implicitHeight + 32))
        Layout.preferredHeight: Layout.minimumHeight
        collapseMarginsHint: true

        header: Extras.PlasmoidHeading {
            RowLayout {
                anchors.fill: parent
                spacing: K.Units.smallSpacing

                C.ToolButton {
                    visible: root.showHistory || Backend.viewingHistory
                    icon.name: "go-previous-symbolic"
                    onClicked: {
                        if (root.showHistory) root.showHistory = false
                        else root.openHistory()
                    }
                    QQC2.ToolTip.text: root.showHistory ? "Back" : "Back to History"
                    QQC2.ToolTip.visible: hovered
                }

                K.Heading {
                    text: root.showHistory
                        ? "History & Compare"
                        : (Backend.viewingHistory ? (Backend.session?.label || "Saved session") : "Culprit")
                    textFormat: Text.PlainText
                    level: 3
                    elide: Text.ElideRight
                    Layout.fillWidth: true
                }

                C.Label {
                    visible: !root.showHistory && !!Backend.session
                    text: Logic.fmtDuration(Backend.viewActiveSecs)
                    opacity: 0.75
                    font.pixelSize: K.Theme.smallFont.pixelSize
                    font.features: ({"tnum": 1})
                    HoverHandler { id: timerHover }
                    QQC2.ToolTip.text: Logic.timerTip(Backend.session, Backend.isRecording)
                    QQC2.ToolTip.visible: timerHover.hovered
                    QQC2.ToolTip.delay: K.Units.toolTipDelay
                }

                C.ToolButton {
                    visible: !root.showHistory
                    icon.name: "view-history"
                    onClicked: root.openHistory()
                    QQC2.ToolTip.text: "Saved sessions, names and comparison"
                    QQC2.ToolTip.visible: hovered
                }

                C.ToolButton {
                    visible: !root.showHistory && !!Backend.session
                    icon.name: "edit-copy-symbolic"
                    onClicked: Backend.requestReport("", Backend.selectedSegments)
                    QQC2.ToolTip.text: "Copy a report as text, without your user and computer name. Check it before sharing."
                    QQC2.ToolTip.visible: hovered
                }

                C.ToolButton {
                    icon.name: "configure"
                    onClicked: Plasmoid.internalAction("configure").trigger()
                    QQC2.ToolTip.text: "Settings"
                    QQC2.ToolTip.visible: hovered
                }

                C.ToolButton {
                    icon.name: "window-pin"
                    checkable: true
                    checked: root.pinnedPopup
                    onToggled: root.pinnedPopup = checked
                    QQC2.ToolTip.text: root.pinnedPopup ? "Unpin pop-up" : "Keep pop-up open"
                    QQC2.ToolTip.visible: hovered
                }
            }
        }

        QQC2.ScrollView {
            anchors.fill: parent
            contentWidth: availableWidth
            clip: true

            ColumnLayout {
                id: mainCol
                width: parent.width - K.Units.largeSpacing * 2
                x: K.Units.largeSpacing
                y: K.Units.largeSpacing
                spacing: K.Units.largeSpacing

                K.InlineMessage {
                    id: copyToast
                    Layout.fillWidth: true
                    visible: false
                    type: K.MessageType.Positive
                    text: "Report copied."
                }

                K.InlineMessage {
                    Layout.fillWidth: true
                    visible: !!root.lastRule || root.spikesCleared
                    text: root.spikesCleared ? "Spikes cleared." : Logic.ruleMessage(root.lastRule)
                    actions: [
                        K.Action {
                            visible: root.lastRule?.how === "session"
                            text: root.lastRule?.rule === "focus" ? "Always focus" : "Always ignore"
                            onTriggered: root.makeLastRulePermanent()
                        },
                        K.Action {
                            text: "Undo"
                            onTriggered: root.undoLastRule()
                        }
                    ]
                }

                K.InlineMessage {
                    Layout.fillWidth: true
                    visible: Backend.actionError.length > 0
                    type: K.MessageType.Error
                    text: Backend.actionError
                    actions: [
                        K.Action {
                            icon.name: "dialog-close"
                            tooltip: "Close"
                            onTriggered: Backend.clearActionMessage()
                        }
                    ]
                }

                K.InlineMessage {
                    Layout.fillWidth: true
                    visible: Backend.actionNotice.length > 0
                    type: K.MessageType.Positive
                    text: Backend.actionNotice
                    actions: [
                        K.Action {
                            icon.name: "dialog-close"
                            tooltip: "Close"
                            onTriggered: Backend.clearActionMessage()
                        }
                    ]
                }

                // Banner when viewing an older session opened from History
                K.InlineMessage {
                    Layout.fillWidth: true
                    visible: !root.showHistory && Backend.viewingHistory
                    text: "Saved session from " + Logic.fmtDateShort(Backend.session?.start_ts || 0)
                    actions: [
                        K.Action {
                            text: "Export"
                            tooltip: "Save it as a file, to compare it on another computer"
                            onTriggered: {
                                exportDialog.sessionId = Backend.viewedSessionId
                                exportDialog.selectedFile = exportDialog.currentFolder + "/" + encodeURIComponent(Logic.exportName(Backend.session))
                                exportDialog.open()
                            }
                        },
                        K.Action {
                            text: "Close"
                            onTriggered: Backend.exitInspect()
                        }
                    ]
                }

                HistoryView {
                    visible: root.showHistory
                    Layout.fillWidth: true
                    onOpenSession: id => {
                        root.showHistory = false
                        Backend.inspectSession(id)
                    }
                    onImportWanted: importDialog.open()
                }

                ColumnLayout {
                    visible: !root.showHistory
                    Layout.fillWidth: true
                    spacing: K.Units.largeSpacing

                    // --- Record: Off, On or Set time ---
                    ColumnLayout {
                        visible: !Backend.viewingHistory
                        Layout.fillWidth: true
                        spacing: K.Units.smallSpacing

                        RowLayout {
                            Layout.fillWidth: true
                            K.Icon {
                                source: "chronometer-symbolic"
                                isMask: true
                                color: K.Theme.textColor
                                Layout.preferredWidth: K.Units.iconSizes.smallMedium
                                Layout.preferredHeight: Layout.preferredWidth
                            }
                            C.Label {
                                text: "Record"
                                font.weight: Font.DemiBold
                                Layout.rightMargin: K.Units.smallSpacing
                            }
                            C.Button {
                                Layout.fillWidth: true; Layout.preferredWidth: 1
                                text: "Off"
                                down: pressed || !Backend.isRecording
                                onClicked: Backend.stop()
                            }
                            C.Button {
                                Layout.fillWidth: true; Layout.preferredWidth: 1
                                text: "On"
                                down: pressed || (Backend.isRecording && !root.stopsAt)
                                onClicked: Backend.startOpen()
                            }
                            C.Button {
                                visible: !timeEntry.visible
                                Layout.fillWidth: true; Layout.preferredWidth: 1.4
                                text: root.stopsAt ? ("Until " + Logic.fmtClock(root.stopsAt)) : "Set time"
                                down: pressed || root.stopsAt > 0
                                onClicked: {
                                    timeEntry.text = ""
                                    timeEntry.visible = true
                                    timeEntry.forceActiveFocus()
                                }
                                QQC2.ToolTip.text: "Record until a time (15:30) or for a while (30m, 2h)"
                                QQC2.ToolTip.visible: hovered
                                QQC2.ToolTip.delay: K.Units.toolTipDelay
                            }
                            C.TextField {
                                id: timeEntry
                                readonly property double parsedTs: Logic.nextTimeSec(text, Date.now())
                                visible: false
                                placeholderText: "15:30 or 2h"
                                Layout.fillWidth: true; Layout.preferredWidth: 1.4
                                color: !text || parsedTs ? K.Theme.textColor : K.Theme.negativeTextColor
                                onAccepted: {
                                    // Read the time again: the field may have been open for a while.
                                    const ts = Logic.nextTimeSec(text, Date.now())
                                    if (ts) Backend.startUntil(ts)
                                    if (ts || !text.trim()) visible = false
                                }
                                onActiveFocusChanged: if (!activeFocus) visible = false
                                Keys.onEscapePressed: visible = false
                            }
                        }

                        RowLayout {
                            visible: root.monitorStatusLine.length > 0
                            Layout.fillWidth: true
                            spacing: K.Units.smallSpacing
                            C.Label {
                                Layout.fillWidth: true
                                textFormat: Text.PlainText
                                text: root.monitorStatusLine
                                opacity: 0.78
                                font: K.Theme.smallFont
                                wrapMode: Text.WordWrap
                            }
                            C.ToolButton {
                                visible: !!Backend.session && !Backend.isRecording
                                icon.name: "edit-clear-symbolic"
                                onClicked: Backend.reset()
                                QQC2.ToolTip.text: "Clear the view. Saved sessions stay in History."
                                QQC2.ToolTip.visible: hovered
                            }
                        }

                        // Laptop-only battery summary line (hidden automatically on desktop)
                        C.Label {
                            visible: root.batteryStatusLine.length > 0
                            Layout.fillWidth: true
                            text: root.batteryStatusLine
                            font: K.Theme.smallFont
                            color: K.Theme.highlightColor
                        }
                    }

                    // Battery summary when viewing a saved laptop session
                    C.Label {
                        visible: Backend.viewingHistory && root.batteryStatusLine.length > 0
                        Layout.fillWidth: true
                        text: root.batteryStatusLine
                        font: K.Theme.smallFont
                        color: K.Theme.highlightColor
                    }

                    // --- The answer in one sentence, and shortages of the whole computer if any ---
                    ColumnLayout {
                        visible: root.answer.text.length > 0 || Backend.shortages.length > 0
                        Layout.fillWidth: true
                        spacing: K.Units.smallSpacing

                        Repeater {
                            model: Backend.shortages
                            delegate: RowLayout {
                                id: srow
                                required property var modelData
                                Layout.fillWidth: true
                                spacing: K.Units.smallSpacing
                                K.Icon {
                                    source: "dialog-warning-symbolic"
                                    isMask: true
                                    color: K.Theme.neutralTextColor
                                    Layout.preferredWidth: K.Units.iconSizes.small
                                    Layout.preferredHeight: Layout.preferredWidth
                                    Layout.alignment: Qt.AlignTop
                                }
                                C.Label {
                                    Layout.fillWidth: true
                                    text: Logic.shortageText(srow.modelData)
                                    textFormat: Text.PlainText
                                    wrapMode: Text.WordWrap
                                    color: K.Theme.neutralTextColor
                                }
                            }
                        }

                        C.Label {
                            // "Nothing unusual" would contradict a shortage.
                            visible: root.answer.found || (root.answer.text.length > 0 && Backend.shortages.length === 0)
                            Layout.fillWidth: true
                            text: root.answer.text
                            textFormat: Text.PlainText
                            wrapMode: Text.WordWrap
                            font.weight: root.answer.found ? Font.DemiBold : Font.Normal
                            opacity: root.answer.found ? 1 : 0.78
                        }
                    }

                    // --- Segmented strips timeline (......!...!...) ---
                    StripTimeline {
                        visible: Backend.segments.length > 1
                        Layout.fillWidth: true
                        segments: Backend.segments
                        selectedIndices: Backend.selectedSegments
                        onSegmentsChosen: indices => Backend.selectSegments(indices)
                    }

                    // --- Spikes (grouped by app, worst first by default; clickable to inspect individual spikes) ---
                    K.Separator { visible: root.visibleSpikes.length > 0; Layout.fillWidth: true }
                    ColumnLayout {
                        visible: root.visibleSpikes.length > 0
                        Layout.fillWidth: true
                        spacing: K.Units.smallSpacing

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: K.Units.smallSpacing
                            K.Icon {
                                source: "dialog-warning-symbolic"
                                isMask: true
                                color: K.Theme.neutralTextColor
                                Layout.preferredWidth: K.Units.iconSizes.smallMedium
                                Layout.preferredHeight: Layout.preferredWidth
                            }
                            C.Label {
                                text: root.spikeViewMode === 0
                                    ? ("Spikes (" + root.visibleSpikes.length + " · " + root.groupedSpikes.length + (root.groupedSpikes.length === 1 ? " app)" : " apps)"))
                                    : ("Spikes (" + root.visibleSpikes.length + ")")
                                font.weight: Font.DemiBold
                                Layout.fillWidth: true
                                elide: Text.ElideRight
                            }
                            C.ToolButton {
                                text: root.spikeViewMode === 0 ? "Timeline" : "By app"
                                onClicked: root.cfg.lastSpikeView = (root.spikeViewMode === 0 ? 1 : 0)
                                QQC2.ToolTip.text: root.spikeViewMode === 0
                                    ? "Show spikes in the order they happened, latest first"
                                    : "Group spikes by app, worst first"
                                QQC2.ToolTip.visible: hovered
                            }
                            C.ToolButton {
                                visible: !Backend.viewingHistory
                                text: "Clear"
                                onClicked: root.clearSpikes()
                            }
                        }

                        // Mode 0 (default): Grouped per app / OpenDeck plugin, worst culprits first
                        Repeater {
                            model: spikeGroupsModel
                            delegate: ColumnLayout {
                                id: sgrp
                                required property string itemId
                                readonly property var grp: root.spikeGroupsById[itemId] || ({ app_id: itemId, app_name: itemId, app_kind: "app", count: 0, peak_cpu: 0, peak_gpu: 0, total_secs: 0, has_anomaly: false, events: [] })
                                readonly property bool open: root.expandedSpikeAppId === itemId
                                Layout.fillWidth: true
                                spacing: 2

                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: K.Units.smallSpacing

                                    Item {
                                        Layout.fillWidth: true
                                        implicitHeight: sgRow.implicitHeight

                                        RowLayout {
                                            id: sgRow
                                            anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter }
                                            spacing: K.Units.smallSpacing

                                            C.Label {
                                                text: sgrp.open ? "▾" : "▸"
                                                opacity: 0.7
                                                font: K.Theme.smallFont
                                            }
                                            ColumnLayout {
                                                Layout.fillWidth: true
                                                spacing: 0
                                                RowLayout {
                                                    Layout.fillWidth: true
                                                    spacing: K.Units.smallSpacing
                                                    C.Label {
                                                        text: sgrp.grp.app_name
                                                        textFormat: Text.PlainText
                                                        font.weight: Font.DemiBold
                                                        elide: Text.ElideRight
                                                        Layout.fillWidth: true
                                                    }
                                                    Rectangle {
                                                        visible: sgrp.grp.app_kind === "opendeck_plugin"
                                                        radius: 3
                                                        color: Qt.alpha(K.Theme.highlightColor, 0.18)
                                                        implicitWidth: sgOd.implicitWidth + 8
                                                        implicitHeight: sgOd.implicitHeight + 2
                                                        C.Label {
                                                            id: sgOd
                                                            anchors.centerIn: parent
                                                            text: "Deck plugin"
                                                            font.pixelSize: Math.max(9, K.Theme.smallFont.pixelSize - 1)
                                                            color: K.Theme.highlightColor
                                                        }
                                                    }
                                                }
                                                C.Label {
                                                    Layout.fillWidth: true
                                                    text: Logic.spikeGroupSummary(sgrp.grp)
                                                    textFormat: Text.PlainText
                                                    font: K.Theme.smallFont
                                                    color: K.Theme.neutralTextColor
                                                    opacity: 0.9
                                                    elide: Text.ElideRight
                                                }
                                            }
                                        }

                                        MouseArea {
                                            anchors.fill: parent
                                            cursorShape: Qt.PointingHandCursor
                                            onClicked: root.expandedSpikeAppId = (sgrp.open ? "" : sgrp.itemId)
                                        }
                                    }

                                    RuleButton {
                                        readonly property var st: Logic.ruleState(sgrp.itemId, Backend.rules, Backend.session)
                                        visible: Backend.isRecording || st.focusedAlways
                                        icon.name: "zoom-in-symbolic"
                                        down: pressed || st.focused
                                        opacity: st.focused ? 1.0 : 0.72
                                        tip: Logic.focusTip(st, Backend.rules.focus_ms, Backend.rules.normal_ms)
                                        onChosen: always => root.clickRule("focus", sgrp.itemId, sgrp.grp.app_name, always)
                                    }
                                    RuleButton {
                                        icon.name: "view-hidden"
                                        opacity: 0.72
                                        tip: Logic.ignoreTip({ ignored: false })
                                        onChosen: always => root.clickRule("ignore", sgrp.itemId, sgrp.grp.app_name, always)
                                    }
                                }

                                // Expanded individual spike list for this app/plugin
                                Rectangle {
                                    visible: sgrp.open
                                    Layout.fillWidth: true
                                    Layout.leftMargin: K.Units.largeSpacing
                                    radius: 5
                                    color: Qt.alpha(K.Theme.textColor, 0.06)
                                    implicitHeight: evCol.implicitHeight + K.Units.smallSpacing * 2

                                    ColumnLayout {
                                        id: evCol
                                        anchors { left: parent.left; right: parent.right; top: parent.top; margins: K.Units.smallSpacing }
                                        spacing: 2

                                        Repeater {
                                            model: sgrp.grp.events.slice(0, 12)
                                            delegate: C.Label {
                                                required property var modelData
                                                Layout.fillWidth: true
                                                font: K.Theme.smallFont
                                                opacity: 0.85
                                                text: Logic.fmtClockSec(modelData.ts)
                                                    + " · " + modelData.metric.toUpperCase() + " " + Math.round(modelData.peak_value) + "%"
                                                    + " for " + Math.round(modelData.duration_secs) + " s"
                                                    + (modelData.kind === "anomaly" ? " (sudden jump)" : "")
                                                    + (Backend.segments.length > 1 ? (" · part #" + (modelData.segment_idx + 1)) : "")
                                            }
                                        }
                                        C.Label {
                                            visible: sgrp.grp.events.length > 12
                                            font: K.Theme.smallFont
                                            opacity: 0.65
                                            text: "+ " + (sgrp.grp.events.length - 12) + " earlier spikes"
                                        }
                                    }
                                }
                            }
                        }

                        // Mode 1: Chronological spike timeline
                        Repeater {
                            model: root.spikeViewMode === 1
                                ? root.visibleSpikes.slice(0, root.cfg.maxSpikeRows + root.moreSpikes)
                                : []
                            delegate: RowLayout {
                                required property var modelData
                                Layout.fillWidth: true
                                spacing: K.Units.smallSpacing
                                C.Label {
                                    Layout.fillWidth: true
                                    font: K.Theme.smallFont
                                    wrapMode: Text.Wrap
                                    textFormat: Text.PlainText
                                    text: Logic.fmtClockSec(modelData.ts) + " · " + modelData.app_name
                                        + " · " + modelData.metric.toUpperCase() + " " + Math.round(modelData.peak_value) + "%"
                                        + " (" + Math.round(modelData.duration_secs) + " s"
                                        + (modelData.kind === "anomaly" ? ", sudden" : "") + ")"
                                }
                                RuleButton {
                                    readonly property var st: Logic.ruleState(modelData.app_id, Backend.rules, Backend.session)
                                    visible: Backend.isRecording || st.focusedAlways
                                    icon.name: "zoom-in-symbolic"
                                    down: pressed || st.focused
                                    opacity: st.focused ? 1.0 : 0.72
                                    tip: Logic.focusTip(st, Backend.rules.focus_ms, Backend.rules.normal_ms)
                                    onChosen: always => root.clickRule("focus", modelData.app_id, modelData.app_name, always)
                                }
                            }
                        }

                        RowLayout {
                            readonly property int totalItems: root.spikeViewMode === 0 ? root.groupedSpikes.length : root.visibleSpikes.length
                            readonly property int next: Logic.nextRows(totalItems, root.cfg.maxSpikeRows + root.moreSpikes)
                            visible: totalItems > root.cfg.maxSpikeRows
                            Layout.fillWidth: true
                            Item { Layout.fillWidth: true }
                            C.ToolButton {
                                visible: root.moreSpikes > 0
                                text: "Show fewer"
                                onClicked: root.moreSpikes = 0
                            }
                            C.ToolButton {
                                visible: parent.next > 0
                                text: "Show " + parent.next + " more"
                                onClicked: root.moreSpikes += parent.next
                            }
                        }
                    }

                    // --- Apps & OpenDeck plugins list ---
                    K.Separator { visible: !!Backend.session; Layout.fillWidth: true }
                    ColumnLayout {
                        visible: !!Backend.session
                        Layout.fillWidth: true
                        spacing: K.Units.smallSpacing

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: K.Units.smallSpacing

                            C.Label {
                                text: "Apps"
                                font.weight: Font.DemiBold
                            }
                            Item { Layout.fillWidth: true }

                            // Sizes of our own: Plasma's depend on themselves and fill the log with warnings.
                            C.ComboBox {
                                model: ["Grouped", "Individual", "Pinned", "Focused", "OpenDeck", "System"]
                                currentIndex: root.filterIdx
                                onActivated: { root.cfg.lastView = currentIndex; root.moreApps = 0 }
                                implicitWidth: K.Units.gridUnit * 6
                                implicitHeight: implicitContentHeight + topPadding + bottomPadding
                            }

                            C.ComboBox {
                                readonly property int inUse: Logic.indexOfValue(model, "sort", root.sortIdx)
                                textRole: "text"
                                model: Logic.sortChoices(Backend.hasBattery)
                                currentIndex: inUse
                                // The list grows once a battery is found, which would lose the choice.
                                onModelChanged: currentIndex = Qt.binding(() => inUse)
                                onActivated: index => root.cfg.lastSort = model[index].sort
                                implicitWidth: K.Units.gridUnit * 6
                                implicitHeight: implicitContentHeight + topPadding + bottomPadding
                            }
                        }

                        C.Label {
                            visible: root.filteredApps.length === 0
                            Layout.fillWidth: true
                            opacity: 0.72
                            font: K.Theme.smallFont
                            wrapMode: Text.WordWrap
                            text: Backend.isRecording && Backend.apps.length === 0
                                ? "Taking the first readings…"
                                : "No apps in this view."
                        }

                        Repeater {
                            model: appsModel
                            delegate: AppRow {
                                required property string itemId
                                readonly property var entry: root.appsById[itemId] || ({ id: itemId, name: itemId, kind: "app" })
                                app: entry
                                hasBattery: Backend.hasBattery && root.cfg.showBatteryRow
                                expanded: root.expandedAppId === itemId
                                normalMs: Backend.rules?.normal_ms || 2000
                                focusMs: Backend.rules?.focus_ms || 500
                                onToggleExpanded: id => root.expandedAppId = (root.expandedAppId === id ? "" : id)
                                onPinToggled: (id, pin) => Backend.setAppRule(pin ? "pin" : "unpin", id)
                                recording: Backend.isRecording
                                cpuThreads: Backend.session?.cpu_threads || 0
                                onRuleClicked: (rule, id, name, ctrl) => root.clickRule(rule, id, name, ctrl)
                            }
                        }

                        RowLayout {
                            readonly property int next: Logic.nextRows(root.filteredApps.length, root.cfg.maxRows + root.moreApps)
                            visible: root.filteredApps.length > root.cfg.maxRows || root.ignoredCount > 0
                            Layout.fillWidth: true
                            C.ToolButton {
                                visible: parent.next > 0
                                text: "+" + parent.next + " quieter apps"
                                onClicked: root.moreApps += parent.next
                            }
                            C.ToolButton {
                                visible: root.moreApps > 0 && root.filteredApps.length > root.cfg.maxRows
                                text: "Show fewer"
                                onClicked: root.moreApps = 0
                            }
                            Item { Layout.fillWidth: true }
                            C.ToolButton {
                                visible: root.ignoredCount > 0
                                text: root.showIgnored ? "Hide ignored" : ("Show " + root.ignoredCount + " ignored")
                                onClicked: root.showIgnored = !root.showIgnored
                            }
                        }
                    }

                    Item { implicitHeight: K.Units.smallSpacing }
                }
            }
        }
    }
}
