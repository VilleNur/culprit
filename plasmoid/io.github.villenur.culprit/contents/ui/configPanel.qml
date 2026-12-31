import QtQuick
import QtQuick.Controls as C
import org.kde.kirigami as Kirigami
import org.kde.kcmutils as KCM

KCM.SimpleKCM {
    id: page
    property alias cfg_showRecDot: opt_showRecDot.checked
    property alias cfg_showSpikeTint: opt_showSpikeTint.checked
    property alias cfg_showTimeInPanel: opt_showTimeInPanel.checked
    property alias cfg_middleClick: opt_middleClick.currentIndex

    Kirigami.FormLayout {
        C.CheckBox {
            id: opt_showRecDot
            Kirigami.FormData.label: "Icon"
            text: "Show a small red dot while recording"
        }
        C.CheckBox {
            id: opt_showSpikeTint
            text: "Tint the icon when a spike has been caught"
        }
        C.CheckBox {
            id: opt_showTimeInPanel
            text: "Show elapsed session time beside the icon"
        }
        Item { Kirigami.FormData.isSection: true }
        C.ComboBox {
            id: opt_middleClick
            Kirigami.FormData.label: "Middle-click"
            model: ["Start or stop monitoring", "Copy report"]
        }
        Item { Kirigami.FormData.isSection: true }
        Hint {
            text: "Panel and Pop-up options apply to this panel only. Monitoring rules, pinned apps, and history are shared across all panels and the culprit command."
        }
    }
}
