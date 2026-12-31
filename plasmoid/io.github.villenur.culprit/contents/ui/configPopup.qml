import QtQuick
import QtQuick.Controls as C
import org.kde.kirigami as Kirigami
import org.kde.kcmutils as KCM

KCM.SimpleKCM {
    id: page
    property alias cfg_hoverMode: opt_hoverMode.currentIndex
    property alias cfg_rowActionStyle: opt_rowActionStyle.currentIndex
    property alias cfg_defaultFilter: opt_defaultFilter.currentIndex
    property alias cfg_defaultSort: opt_defaultSort.currentIndex
    property alias cfg_maxRows: opt_maxRows.value
    property alias cfg_spikeViewMode: opt_spikeViewMode.currentIndex
    property alias cfg_maxSpikeRows: opt_maxSpikeRows.value
    property alias cfg_shortStep: opt_shortStep.value
    property alias cfg_longStep: opt_longStep.value
    property alias cfg_showBatteryRow: opt_showBatteryRow.checked

    Kirigami.FormLayout {
        C.ComboBox {
            id: opt_hoverMode
            Kirigami.FormData.label: "When the mouse is over the widget"
            model: [
                "Show nothing (default)",
                "Pinned apps and latest spike",
                "Top 3 apps and latest spike"
            ]
        }
        C.ComboBox {
            id: opt_rowActionStyle
            Kirigami.FormData.label: "Buttons beside each app"
            model: [
                "Pin, Focus, and Ignore icons (default)",
                "Compact Actions menu"
            ]
        }
        Item { Kirigami.FormData.isSection: true }
        C.ComboBox {
            id: opt_defaultFilter
            Kirigami.FormData.label: "Default filter"
            model: ["Apps & plugins (default)", "All (including system)", "Pinned", "Focused", "OpenDeck plugins", "System only"]
        }
        C.ComboBox {
            id: opt_defaultSort
            Kirigami.FormData.label: "Default sort"
            model: ["Smart (balanced)", "CPU time", "CPU %", "GPU %", "RAM peak", "Context switches/s", "Spikes"]
        }
        C.SpinBox {
            id: opt_maxRows
            Kirigami.FormData.label: "Apps shown"
            from: 4
            to: 40
        }
        C.ComboBox {
            id: opt_spikeViewMode
            Kirigami.FormData.label: "Spikes list"
            model: [
                "Grouped by app, worst first (default)",
                "Latest events (timeline)"
            ]
        }
        C.SpinBox {
            id: opt_maxSpikeRows
            Kirigami.FormData.label: "Spike rows shown"
            from: 2
            to: 15
        }
        Item { Kirigami.FormData.isSection: true }
        C.SpinBox {
            id: opt_shortStep
            Kirigami.FormData.label: "Short button (minutes)"
            from: 5
            to: 120
            stepSize: 5
        }
        C.SpinBox {
            id: opt_longStep
            Kirigami.FormData.label: "Long button (minutes)"
            from: 15
            to: 480
            stepSize: 15
        }
        C.CheckBox {
            id: opt_showBatteryRow
            visible: Backend.hasBattery
            Kirigami.FormData.label: "Laptop"
            text: "Show battery drain, watts, and estimated battery share"
        }
        Item { Kirigami.FormData.isSection: true }
        Hint {
            text: "Click any app in the pop-up to see its full stats, top threads, open files, and GPU engines."
        }
    }
}
