import QtQuick
import QtQuick.Controls as C
import org.kde.kirigami as Kirigami
import org.kde.kcmutils as KCM

KCM.SimpleKCM {
    id: page
    property alias cfg_hoverMode: opt_hoverMode.currentIndex
    property alias cfg_maxRows: opt_maxRows.value
    property alias cfg_maxSpikeRows: opt_maxSpikeRows.value
    property alias cfg_showBatteryRow: opt_showBatteryRow.checked

    Kirigami.FormLayout {
        C.ComboBox {
            id: opt_hoverMode
            Kirigami.FormData.label: "When the mouse is over the widget"
            model: [
                "Show nothing (default)",
                "Pinned and focused apps, latest spike",
                "Top 3 apps, latest spike"
            ]
        }
        Item { Kirigami.FormData.isSection: true }
        C.SpinBox {
            id: opt_maxRows
            Kirigami.FormData.label: "Apps in the list"
            from: 4
            to: 40
        }
        C.SpinBox {
            id: opt_maxSpikeRows
            Kirigami.FormData.label: "Rows in the spike list"
            from: 2
            to: 15
        }
        Item { Kirigami.FormData.isSection: true }
        C.CheckBox {
            id: opt_showBatteryRow
            visible: Backend.hasBattery
            Kirigami.FormData.label: "Laptop"
            text: "Show battery use, watts and the estimated share of each app"
        }
        Item { Kirigami.FormData.isSection: true }
        Hint {
            text: "The pop-up remembers the view, the sorting and the spike list you used last. Click an app to see all its numbers. Focus and Ignore last for the session, or for good with Ctrl+click. Pin always stays."
        }
    }
}
