import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.kirigami as K
import org.kde.plasma.components as C
import "logic.js" as Logic

// One session in History: what it was, and its Keep, Name, Compare and Delete buttons.
ColumnLayout {
    id: root
    property var meta: ({})
    required property var view // the HistoryView, which holds what is being edited or compared
    property bool current: false // not a finished, saved session: only Keep and Name make sense

    readonly property bool isBaseline: root.view.baselineId === root.meta.id
    readonly property bool isTarget: root.view.compareTargetIds.indexOf(root.meta.id) >= 0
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
                text: (root.meta.label ? root.meta.label + " · " : "") + Logic.fmtDateShort(root.meta.start_ts)
                textFormat: Text.PlainText
                font.weight: root.meta.keep || root.isBaseline ? Font.DemiBold : Font.Normal
                elide: Text.ElideRight
            }
            C.Label {
                Layout.fillWidth: true
                text: Logic.fmtDuration(root.meta.active_secs)
                    + " · " + root.meta.segment_count + (root.meta.segment_count === 1 ? " part" : " parts")
                    + (root.meta.finding === null ? " · Nothing unusual" : "")
                    + (root.meta.avg_watts != null ? (" · " + root.meta.avg_watts + " W") : "")
                font: K.Theme.smallFont
                opacity: 0.75
            }
            C.Label {
                visible: !!root.meta.finding
                Layout.fillWidth: true
                text: root.meta.finding || ""
                textFormat: Text.PlainText
                wrapMode: Text.WordWrap
                font: K.Theme.smallFont
                color: K.Theme.neutralTextColor
            }
        }

        // Open & inspect this saved session in the main view
        C.ToolButton {
            visible: !root.current
            icon.name: "document-open-symbolic"
            onClicked: root.view.openSession(root.meta.id)
            QQC2.ToolTip.text: "Open this session to inspect its apps and spikes"
            QQC2.ToolTip.visible: hovered
        }

        // Keep (prevent auto-pruning)
        C.ToolButton {
            icon.name: root.meta.keep ? "rating" : "rating-unrated"
            down: pressed || !!root.meta.keep
            onClicked: Backend.keepSession(root.meta.id, !root.meta.keep)
            QQC2.ToolTip.text: root.meta.keep ? "Kept: never deleted automatically" : (root.meta.label ? "Named sessions are never deleted automatically either" : "Keep this session: never delete it automatically")
            QQC2.ToolTip.visible: hovered
        }

        // Inline label editor
        C.ToolButton {
            icon.name: "document-edit-symbolic"
            onClicked: {
                const open = root.view.editingLabelId !== root.meta.id
                root.view.editingLabelId = open ? root.meta.id : ""
                if (open) {
                    lblField.text = root.meta.label || ""
                    lblField.forceActiveFocus()
                }
            }
            QQC2.ToolTip.text: "Name this session (e.g. MyApp v2.0)"
            QQC2.ToolTip.visible: hovered
        }

        // Baseline / Multi-session Compare toggle
        C.Button {
            visible: !root.current
            text: !root.view.baselineId
                ? "Baseline"
                : (root.isBaseline ? "Baseline" : (root.isTarget ? "Comparing" : "+ Compare"))
            down: pressed || root.isBaseline || root.isTarget
            onClicked: {
                if (!root.view.baselineId) {
                    root.view.baselineId = root.meta.id
                    root.view.compareTargetIds = []
                } else if (root.isBaseline) {
                    root.view.clearComparison()
                } else {
                    root.view.toggleCompareTarget(root.meta.id)
                }
            }
            QQC2.ToolTip.text: !root.view.baselineId
                ? "Set this session as the baseline to compare others against"
                : (root.isBaseline ? "Click to clear baseline" : (root.isTarget ? "Remove from comparison" : "Add this session to the comparison against the baseline"))
            QQC2.ToolTip.visible: hovered
        }

        C.ToolButton {
            visible: !root.current
            icon.name: "edit-delete-symbolic"
            onClicked: root.view.confirmDeleteId = (root.view.confirmDeleteId === root.meta.id ? "" : root.meta.id)
            QQC2.ToolTip.text: "Delete session"
            QQC2.ToolTip.visible: hovered
        }
    }

    RowLayout {
        visible: root.view.confirmDeleteId === root.meta.id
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
                root.view.confirmDeleteId = ""
                if (root.isBaseline) root.view.clearComparison()
                else if (root.isTarget) root.view.toggleCompareTarget(root.meta.id)
                Backend.deleteSession(root.meta.id)
            }
        }
        C.Button {
            text: "Cancel"
            onClicked: root.view.confirmDeleteId = ""
        }
    }

    RowLayout {
        visible: root.view.editingLabelId === root.meta.id
        Layout.fillWidth: true
        C.TextField {
            id: lblField
            Layout.fillWidth: true
            placeholderText: "e.g. MyApp v2.0"
            Component.onCompleted: text = root.meta.label || ""
            Keys.onEscapePressed: root.view.editingLabelId = ""
            onAccepted: {
                Backend.labelSession(root.meta.id, text.trim())
                root.view.editingLabelId = ""
            }
        }
        C.Button {
            text: "Save"
            onClicked: {
                Backend.labelSession(root.meta.id, lblField.text.trim())
                root.view.editingLabelId = ""
            }
        }
    }
}
