import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as K
import org.kde.plasma.components as C
import "logic.js" as Logic

// Segmented run timeline: ......!...!.............!..!
// Click a part to inspect it (click again to return to whole session).
// Shift+click toggles multiple parts; Alt+click selects a range between two parts.
ColumnLayout {
    id: root
    property var segments: []
    property var selectedIndices: [] // [] = whole session
    property int anchorIndex: -1
    signal segmentsChosen(var indices)

    readonly property double totalSecs: {
        let s = 0
        for (let i = 0; i < (segments || []).length; i++) s += Math.max(1, segments[i].active_secs || 0)
        return Math.max(1, s)
    }

    onSegmentsChanged: {
        if ((selectedIndices || []).length === 0) anchorIndex = -1
    }

    spacing: K.Units.smallSpacing

    C.Label {
        text: Logic.formatSelectedSegmentsLabel(root.selectedIndices, root.segments)
        font: K.Theme.smallFont
        opacity: 0.78
        Layout.fillWidth: true
        elide: Text.ElideRight
    }

    // Proportional strip bar with interrupt markers (!) between strips
    RowLayout {
        Layout.fillWidth: true
        spacing: 2

        Repeater {
            model: root.segments
            delegate: RowLayout {
                id: item
                required property var modelData
                required property int index
                readonly property bool hasSelection: (root.selectedIndices || []).length > 0
                readonly property bool chosen: hasSelection && root.selectedIndices.indexOf(index) >= 0
                readonly property double weight: Math.max(0.06, Math.max(1, modelData.active_secs || 0) / root.totalSecs)

                Layout.fillWidth: true
                Layout.preferredWidth: Math.max(18, Math.round(weight * 260))
                spacing: 2

                // Interrupt marker (!) before strips cut by sleep, pause, Plasma exit, or manual split
                Rectangle {
                    visible: item.index > 0
                    implicitWidth: 10
                    implicitHeight: 16
                    radius: 3
                    color: Qt.alpha(K.Theme.neutralTextColor, 0.22)
                    C.Label {
                        anchors.centerIn: parent
                        text: "!"
                        font.pixelSize: 10
                        font.weight: Font.Bold
                        color: K.Theme.neutralTextColor
                    }
                    MouseArea {
                        id: markHover
                        anchors.fill: parent
                        hoverEnabled: true
                    }
                    QQC2.ToolTip.visible: markHover.containsMouse
                    QQC2.ToolTip.text: Logic.cutLabel(item.modelData.cut_reason) + " at " + Logic.fmtClock(item.modelData.start_ts)
                }

                // Clickable strip bar
                Rectangle {
                    Layout.fillWidth: true
                    implicitHeight: 16
                    radius: 4
                    color: item.chosen
                        ? K.Theme.highlightColor
                        : !item.hasSelection
                            ? Qt.alpha(K.Theme.highlightColor, 0.55)
                            : Qt.alpha(K.Theme.textColor, 0.16)
                    border.width: item.chosen ? 1 : 0
                    border.color: K.Theme.textColor

                    // Subtle spike indicator dot inside strip if spikes happened here
                    Rectangle {
                        visible: (item.modelData.spike_count || 0) > 0
                        anchors.centerIn: parent
                        width: 5
                        height: 5
                        radius: 3
                        color: K.Theme.negativeTextColor
                    }

                    MouseArea {
                        id: stripArea
                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: mouse => {
                            const shiftHeld = (mouse.modifiers & Qt.ShiftModifier) !== 0
                            const altHeld = (mouse.modifiers & Qt.AltModifier) !== 0
                            const ctrlHeld = (mouse.modifiers & Qt.ControlModifier) !== 0
                            const res = Logic.updateSegmentSelection(
                                root.selectedIndices,
                                root.anchorIndex,
                                item.index,
                                shiftHeld,
                                altHeld,
                                ctrlHeld,
                                (root.segments || []).length
                            )
                            root.anchorIndex = res.anchor
                            root.segmentsChosen(res.selected)
                        }
                    }
                    QQC2.ToolTip.visible: stripArea.containsMouse
                    QQC2.ToolTip.text: "Part #" + (item.index + 1)
                        + " (" + Logic.cutShort(item.modelData.cut_reason) + ") · "
                        + Logic.fmtDuration(item.modelData.active_secs)
                        + ((item.modelData.spike_count || 0) > 0 ? (" · " + item.modelData.spike_count + (item.modelData.spike_count === 1 ? " spike" : " spikes")) : "")
                        + "\nClick: show only this part, or all again\nShift+click: add or remove · Alt+click: a range"
                }
            }
        }
    }
}
