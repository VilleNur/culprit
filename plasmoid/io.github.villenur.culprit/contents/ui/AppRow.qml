import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as K
import org.kde.plasma.components as C
import "logic.js" as Logic

// Modeled on Battery widget's "Programs keeping the PC awake" row,
// with persistent parent-owned expand state and inline Pin / Focus / Ignore buttons.
ColumnLayout {
    id: root
    required property var app
    required property bool hasBattery
    required property int rowActionStyle // 0 = Inline Pin/Focus/Ignore icons, 1 = Actions menu
    required property bool expanded
    property int normalMs: 2000
    property int focusMs: 500
    property bool recording: true

    signal toggleExpanded(string appId)
    signal pinToggled(string appId, bool pin)
    // rule: "focus" or "ignore". ctrl: for good instead of this session.
    signal ruleClicked(string rule, string appId, string name, bool ctrl)

    readonly property bool isSystemGroup: root.app.kind === "system_group"
    property bool showAllSysMembers: false
    property var sysMembersById: ({})
    ListModel { id: sysMembersModel }

    function syncSysMembers() {
        if (!isSystemGroup) {
            if (sysMembersModel.count > 0) sysMembersModel.clear()
            return
        }
        const all = root.app._members || []
        const list = showAllSysMembers ? all.slice(0, 40) : all.slice(0, 10)
        const map = {}
        const want = {}
        for (let i = 0; i < list.length; i++) {
            map[list[i].id] = list[i]
            want[list[i].id] = true
        }
        sysMembersById = map
        for (let i = sysMembersModel.count - 1; i >= 0; i--) {
            if (!want[sysMembersModel.get(i).itemId]) sysMembersModel.remove(i)
        }
        for (let i = 0; i < list.length; i++) {
            const id = list[i].id
            let found = -1
            for (let j = i; j < sysMembersModel.count; j++) {
                if (sysMembersModel.get(j).itemId === id) { found = j; break }
            }
            if (found === i) continue
            if (found > i) sysMembersModel.move(found, i, 1)
            else sysMembersModel.insert(i, { itemId: id })
        }
    }

    onAppChanged: syncSysMembers()
    onShowAllSysMembersChanged: syncSysMembers()
    Component.onCompleted: syncSysMembers()

    function stateOf(a) {
        return { focused: !!a._focused, focusedAlways: !!a._focusedAlways, ignored: !!a._ignored, ignoredAlways: !!a._ignoredAlways }
    }
    // Focus changes how an app is measured, so without a recording there is nothing to start.
    function canFocus(a) { return recording || !!a._focusedAlways }

    Layout.fillWidth: true
    spacing: K.Units.smallSpacing

    RowLayout {
        Layout.fillWidth: true
        spacing: K.Units.smallSpacing

        // Clickable left+middle area toggles expanded details (state lives on parent so refreshes never collapse it)
        Item {
            Layout.fillWidth: true
            implicitHeight: leftRow.implicitHeight

            RowLayout {
                id: leftRow
                anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter }
                spacing: K.Units.largeSpacing

                K.Icon {
                    source: root.app.icon || (root.app.kind === "opendeck_plugin" ? "input-dialpad-symbolic" : "application-x-executable-symbolic")
                    fallback: "application-x-executable-symbolic"
                    opacity: root.app._ignored ? 0.45 : 1.0
                    Layout.preferredWidth: K.Units.iconSizes.smallMedium
                    Layout.preferredHeight: Layout.preferredWidth
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: K.Units.smallSpacing

                        C.Label {
                            text: root.app.name || root.app.id
                            textFormat: Text.PlainText
                            font.weight: root.app._focused || root.app._pinned || root.app._systemAlert ? Font.DemiBold : Font.Normal
                            color: root.app._systemAlert && !root.app._ignored ? K.Theme.negativeTextColor : K.Theme.textColor
                            opacity: root.app._ignored ? 0.55 : 1.0
                            elide: Text.ElideRight
                            Layout.fillWidth: true
                        }

                        Rectangle {
                            visible: root.app.kind === "system" || root.isSystemGroup
                            radius: 3
                            color: root.app._systemAlert
                                ? Qt.alpha(K.Theme.negativeTextColor, 0.22)
                                : Qt.alpha(K.Theme.textColor, 0.12)
                            implicitWidth: sysLbl.implicitWidth + 8
                            implicitHeight: sysLbl.implicitHeight + 2
                            C.Label {
                                id: sysLbl
                                anchors.centerIn: parent
                                text: root.isSystemGroup
                                    ? (root.app._systemAlert ? ("High · " + (root.app._memberCount || 0)) : ((root.app._memberCount || 0) + " services"))
                                    : (root.app._systemAlert ? "System · high" : "System")
                                font.pixelSize: Math.max(9, K.Theme.smallFont.pixelSize - 1)
                                font.weight: root.app._systemAlert ? Font.DemiBold : Font.Normal
                                color: root.app._systemAlert ? K.Theme.negativeTextColor : Qt.alpha(K.Theme.textColor, 0.78)
                            }
                        }

                        Rectangle {
                            visible: root.app.kind === "opendeck_plugin" || root.app.kind === "opendeck_host"
                            radius: 3
                            color: Qt.alpha(K.Theme.highlightColor, 0.18)
                            implicitWidth: odLbl.implicitWidth + 8
                            implicitHeight: odLbl.implicitHeight + 2
                            C.Label {
                                id: odLbl
                                anchors.centerIn: parent
                                text: root.app.kind === "opendeck_host" ? "OpenDeck" : "Deck plugin"
                                font.pixelSize: Math.max(9, K.Theme.smallFont.pixelSize - 1)
                                color: K.Theme.highlightColor
                            }
                        }

                        Rectangle {
                            visible: !!root.app._focused
                            radius: 3
                            color: Qt.alpha(K.Theme.positiveTextColor, 0.2)
                            implicitWidth: focLbl.implicitWidth + 8
                            implicitHeight: focLbl.implicitHeight + 2
                            C.Label {
                                id: focLbl
                                anchors.centerIn: parent
                                text: "Focus"
                                font.pixelSize: Math.max(9, K.Theme.smallFont.pixelSize - 1)
                                color: K.Theme.positiveTextColor
                            }
                        }
                    }

                    C.Label {
                        Layout.fillWidth: true
                        text: Logic.appSummaryLine(root.app, root.hasBattery)
                        textFormat: Text.PlainText
                        wrapMode: Text.Wrap
                        opacity: root.app._ignored ? 0.45 : 0.78
                        font: K.Theme.smallFont
                    }

                    C.Label {
                        readonly property string sub: Logic.appSubLine(root.app)
                        visible: sub.length > 0
                        Layout.fillWidth: true
                        text: sub
                        textFormat: Text.PlainText
                        wrapMode: Text.Wrap
                        opacity: root.app._ignored ? 0.4 : 0.65
                        color: (root.app.spike_count || 0) > 0 ? K.Theme.neutralTextColor : K.Theme.textColor
                        font: K.Theme.smallFont
                    }
                }
            }

            MouseArea {
                anchors.fill: parent
                cursorShape: Qt.PointingHandCursor
                onClicked: root.toggleExpanded(root.app.id)
            }
        }

        // Default (style 0): Pin, Focus, and Ignore buttons all visible right at the end of the row
        RowLayout {
            visible: root.rowActionStyle === 0
            spacing: 2

            C.ToolButton {
                icon.name: "pin"
                down: pressed || !!root.app._pinned
                opacity: root.app._pinned ? 1.0 : 0.65
                onClicked: root.pinToggled(root.app.id, !root.app._pinned)
                QQC2.ToolTip.text: root.app._pinned
                    ? "Pinned to top of list — click to unpin"
                    : (root.isSystemGroup
                        ? "Pin System to top of list and track system services in trends"
                        : "Pin to top of list and track across sessions")
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: K.Units.toolTipDelay
            }

            RuleButton {
                visible: !root.isSystemGroup && root.canFocus(root.app)
                icon.name: "zoom-in-symbolic"
                down: pressed || !!root.app._focused
                opacity: root.app._focused ? 1.0 : 0.65
                tip: Logic.focusTip(root.stateOf(root.app), root.focusMs, root.normalMs)
                onChosen: always => root.ruleClicked("focus", root.app.id, root.app.name, always)
            }

            RuleButton {
                icon.name: root.app._ignored ? "view-visible" : "view-hidden"
                down: pressed || !!root.app._ignored
                opacity: root.app._ignored ? 1.0 : 0.65
                tip: Logic.ignoreTip(root.stateOf(root.app))
                onChosen: always => root.ruleClicked("ignore", root.app.id, root.app.name, always)
            }
        }

        // Style 1: Compact Actions menu button
        C.Button {
            id: menuBtn
            visible: root.rowActionStyle === 1
            text: root.app._ignored ? "Ignored ▾" : (root.app._focused ? "Focused ▾" : (root.app._pinned ? "Pinned ▾" : "Actions ▾"))
            onClicked: actionMenu.open()
            C.Menu {
                id: actionMenu
                y: menuBtn.height
                C.MenuItem {
                    text: root.app._pinned ? "Unpin" : "Pin to top"
                    icon.name: "pin"
                    onTriggered: root.pinToggled(root.app.id, !root.app._pinned)
                }
                C.MenuSeparator {}
                C.MenuItem {
                    visible: !root.isSystemGroup && root.canFocus(root.app)
                    height: visible ? implicitHeight : 0
                    text: root.app._focused ? "Stop focusing" : "Focus for this session"
                    icon.name: "zoom-in-symbolic"
                    onTriggered: root.ruleClicked("focus", root.app.id, root.app.name, false)
                }
                C.MenuItem {
                    visible: !root.isSystemGroup && root.canFocus(root.app) && !root.app._focusedAlways
                    height: visible ? implicitHeight : 0
                    text: "Always focus"
                    icon.name: "zoom-in-symbolic"
                    onTriggered: root.ruleClicked("focus", root.app.id, root.app.name, true)
                }
                C.MenuSeparator {}
                C.MenuItem {
                    text: root.app._ignored ? "Stop ignoring" : "Ignore for this session"
                    icon.name: root.app._ignored ? "view-visible" : "view-hidden"
                    onTriggered: root.ruleClicked("ignore", root.app.id, root.app.name, false)
                }
                C.MenuItem {
                    visible: !root.app._ignoredAlways
                    height: visible ? implicitHeight : 0
                    text: "Always ignore"
                    icon.name: "view-hidden"
                    onTriggered: root.ruleClicked("ignore", root.app.id, root.app.name, true)
                }
                C.MenuSeparator {}
                C.MenuItem {
                    text: root.expanded ? "Hide details" : "Show details"
                    icon.name: "help-about-symbolic"
                    onTriggered: root.toggleExpanded(root.app.id)
                }
            }
        }
    }

    // Inline expandable detail card (stays open until you click it or open another app)
    Rectangle {
        visible: root.expanded
        Layout.fillWidth: true
        Layout.leftMargin: K.Units.iconSizes.smallMedium + K.Units.largeSpacing
        radius: 6
        color: Qt.alpha(K.Theme.textColor, 0.06)
        implicitHeight: detailCol.implicitHeight + K.Units.largeSpacing

        ColumnLayout {
            id: detailCol
            anchors {
                left: parent.left; right: parent.right; top: parent.top
                margins: K.Units.smallSpacing + 2
            }
            spacing: K.Units.smallSpacing

            // Normal app details (or system group summary)
            C.Label {
                visible: !root.isSystemGroup
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                font: K.Theme.smallFont
                opacity: 0.85
                text: {
                    const gpuMem = (root.app.vram_peak_bytes || 0) > 0
                        ? (" · VRAM peak " + Logic.fmtBytes(root.app.vram_peak_bytes))
                        : ((root.app.gtt_peak_bytes || 0) > 0
                            ? (" · Shared GPU mem " + Logic.fmtBytes(root.app.gtt_peak_bytes))
                            : "")
                    return "CPU: avg " + (root.app.cpu_avg_pct || 0).toFixed(2) + "% (of all cores) · peak "
                        + (root.app.cpu_peak_pct || 0).toFixed(1) + "% · total "
                        + Logic.fmtDuration(root.app.cpu_secs || 0)
                        + "\nRAM: avg " + Logic.fmtBytes(root.app.ram_avg_bytes)
                        + " · peak " + Logic.fmtBytes(root.app.ram_peak_bytes)
                        + (Logic.fmtDeltaBytes(root.app.ram_delta_bytes) ? (" · change " + Logic.fmtDeltaBytes(root.app.ram_delta_bytes)) : "")
                        + "\nGPU: avg " + (root.app.gpu_avg_pct || 0).toFixed(2) + "% · peak "
                        + (root.app.gpu_peak_pct || 0).toFixed(1) + "%" + gpuMem
                        + "\nContext switches: " + (root.app.wakeups_per_sec || 0).toFixed(1) + "/s"
                        + (root.app._focused ? " (all threads)" : " (main thread)")
                        + " · Disk read / write: "
                        + Logic.fmtBytes(root.app.io_read_bytes) + " / " + Logic.fmtBytes(root.app.io_write_bytes)
                        + " · Processes: " + (root.app.proc_last || 0) + " (peak " + (root.app.proc_peak || 0) + ")"
                }
            }

            // Rolled-up System group: lists individual system services worst-first (problematic ones at top!)
            ColumnLayout {
                visible: root.isSystemGroup
                Layout.fillWidth: true
                spacing: 4

                C.Label {
                    text: "System services (heaviest & spiking first):"
                    font: K.Theme.smallFont
                    opacity: 0.72
                }

                Repeater {
                    model: sysMembersModel
                    delegate: RowLayout {
                        id: smem
                        required property string itemId
                        readonly property var member: root.sysMembersById[itemId] || ({ id: itemId, name: itemId })
                        Layout.fillWidth: true
                        spacing: K.Units.smallSpacing

                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 0
                            C.Label {
                                Layout.fillWidth: true
                                text: smem.member.name
                                textFormat: Text.PlainText
                                font.pixelSize: K.Theme.smallFont.pixelSize
                                font.weight: smem.member._systemAlert ? Font.DemiBold : Font.Normal
                                color: smem.member._systemAlert ? K.Theme.negativeTextColor : K.Theme.textColor
                                elide: Text.ElideRight
                            }
                            C.Label {
                                Layout.fillWidth: true
                                text: Logic.appSummaryLine(smem.member, root.hasBattery)
                                    + ((smem.member.spike_count || 0) > 0 ? (" · " + smem.member.spike_count + (smem.member.spike_count === 1 ? " spike" : " spikes")) : "")
                                textFormat: Text.PlainText
                                font.pixelSize: Math.max(9, K.Theme.smallFont.pixelSize - 1)
                                opacity: 0.75
                                elide: Text.ElideRight
                            }
                        }

                        C.ToolButton {
                            icon.name: "pin"
                            opacity: 0.65
                            onClicked: root.pinToggled(smem.itemId, true)
                            QQC2.ToolTip.text: "Pin " + smem.member.name + " to the top of Apps"
                            QQC2.ToolTip.visible: hovered
                        }
                        RuleButton {
                            visible: root.canFocus(smem.member)
                            icon.name: "zoom-in-symbolic"
                            opacity: 0.65
                            tip: Logic.focusTip(root.stateOf(smem.member), root.focusMs, root.normalMs)
                            onChosen: always => root.ruleClicked("focus", smem.itemId, smem.member.name, always)
                        }
                        RuleButton {
                            icon.name: "view-hidden"
                            opacity: 0.65
                            tip: Logic.ignoreTip(root.stateOf(smem.member))
                            onChosen: always => root.ruleClicked("ignore", smem.itemId, smem.member.name, always)
                        }
                    }
                }

                C.ToolButton {
                    readonly property int count: (root.app._members || []).length
                    visible: count > 10
                    text: root.showAllSysMembers ? "Show fewer" : ("Show " + (count - 10) + " quieter system services")
                    onClicked: root.showAllSysMembers = !root.showAllSysMembers
                }
            }

            // Grouped child processes — always visible when an app bundles multiple processes
            C.Label {
                readonly property var ch: root.app.child_names || []
                visible: ch.length > 1
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                font: K.Theme.smallFont
                opacity: 0.78
                text: "Grouped processes: " + ch.join(", ")
            }

            // Focused-only deep diagnostics (threads, open files, GPU engine split)
            C.Label {
                visible: (!!root.app._focused || (root.app.focused_samples || 0) > 0) && text.length > 0
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                font: K.Theme.smallFont
                color: K.Theme.positiveTextColor
                text: {
                    let lines = []
                    if (root.app.fd_last !== null && root.app.fd_last !== undefined) {
                        lines.push("Open files: " + root.app.fd_last + " (started at " + (root.app.fd_first ?? "?") + ", peak " + (root.app.fd_peak ?? "?") + ")")
                    }
                    const ge = root.app.gpu_engines || {}
                    const vid = (ge.video_secs || 0) + (ge.dec_secs || 0) + (ge.enc_secs || 0)
                    if ((ge.gfx_secs || 0) + vid > 0.01) {
                        lines.push("GPU engines: 3D " + (ge.gfx_secs || 0).toFixed(2) + " s · video " + vid.toFixed(2) + " s")
                    }
                    const th = root.app.top_threads || []
                    if (th.length > 0) {
                        lines.push("Top threads: " + th.slice(0, 3).map(t => t.name + " " + t.cpu_pct.toFixed(1) + "%").join(", "))
                    }
                    return lines.join("\n")
                }
            }
        }
    }
}
