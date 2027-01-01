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
            text: "Red dot while recording"
        }
        C.CheckBox {
            id: opt_showSpikeTint
            text: "Orange icon after a spike, while recording"
        }
        C.CheckBox {
            id: opt_showTimeInPanel
            text: "Recording time beside the icon"
        }
        Item { Kirigami.FormData.isSection: true }
        C.ComboBox {
            id: opt_middleClick
            Kirigami.FormData.label: "Middle-click"
            model: ["Start or stop recording", "Copy report"]
        }
        Item { Kirigami.FormData.isSection: true }
        Hint {
            text: "Panel and Pop-up & Hover are for this panel only, after you press Apply. The settings on the other pages are shared by all panels and apply right away."
        }
    }
}
