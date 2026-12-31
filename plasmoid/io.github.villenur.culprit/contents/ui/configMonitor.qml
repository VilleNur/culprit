import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as C
import org.kde.kirigami as Kirigami
import org.kde.kcmutils as KCM
import "logic.js" as Logic

KCM.SimpleKCM {
    id: page
    property bool customChosen: false
    readonly property var levels: ["low", "normal", "high", "custom"]
    readonly property string level: customChosen ? "custom" : (Backend.rules.sensitivity || "normal")

    Component.onCompleted: Backend.refresh()

    Kirigami.FormLayout {
        C.CheckBox {
            Kirigami.FormData.label: "Session lifetime"
            text: "Keep running across Plasma restarts"
            checked: Backend.rules.persistent
            onToggled: Backend.setRuleOption("persistent", checked)
        }
        Hint {
            text: "Persistent runs cleanly start a new part after sleep or a Plasma restart. When unchecked, restarting Plasma ends the session. Either way, nothing runs while Monitoring is Off. Changes take effect on the next session."
        }

        Item { Kirigami.FormData.isSection: true }
        C.ComboBox {
            Kirigami.FormData.label: "Check every"
            textRole: "text"
            valueRole: "ms"
            model: [
                { text: "0.5 seconds", ms: 500 },
                { text: "1 second", ms: 1000 },
                { text: "2 seconds (default)", ms: 2000 },
                { text: "5 seconds", ms: 5000 }
            ]
            currentIndex: {
                const v = Backend.rules.normal_ms
                for (let i = 0; i < model.length; i++) if (model[i].ms === v) return i
                return 2
            }
            onActivated: Backend.setRuleOption("normal_ms", currentValue)
        }
        C.ComboBox {
            Kirigami.FormData.label: "Focused apps every"
            textRole: "text"
            valueRole: "ms"
            model: [
                { text: "0.25 seconds", ms: 250 },
                { text: "0.5 seconds (default)", ms: 500 },
                { text: "1 second", ms: 1000 }
            ]
            currentIndex: {
                const v = Backend.rules.focus_ms
                for (let i = 0; i < model.length; i++) if (model[i].ms === v) return i
                return 1
            }
            onActivated: Backend.setRuleOption("focus_ms", currentValue)
        }
        C.CheckBox {
            text: "Only watch focused apps (ignore everything else)"
            checked: Backend.rules.focus_only
            onToggled: Backend.setRuleOption("focus_only", checked)
        }

        Item { Kirigami.FormData.isSection: true }
        C.ComboBox {
            Kirigami.FormData.label: "Spike sensitivity"
            model: ["Low: only big ones", "Normal (default)", "High: small ones too", "Custom"]
            currentIndex: page.levels.indexOf(page.level)
            onActivated: index => {
                page.customChosen = page.levels[index] === "custom"
                if (!page.customChosen) Backend.setRuleOption("sensitivity", page.levels[index])
            }
        }
        Hint {
            visible: page.level !== "custom"
            text: Logic.sensitivityText(Backend.rules)
        }
        C.SpinBox {
            visible: page.level === "custom"
            Kirigami.FormData.label: "Heavy CPU spike (%)"
            from: 10; to: 95; stepSize: 5
            value: Math.round(Backend.rules.cpu_spike_pct)
            onValueModified: Backend.setRuleOption("cpu_spike_pct", value)
        }
        C.SpinBox {
            visible: page.level === "custom"
            Kirigami.FormData.label: "Heavy GPU spike (%)"
            from: 10; to: 95; stepSize: 5
            value: Math.round(Backend.rules.gpu_spike_pct)
            onValueModified: Backend.setRuleOption("gpu_spike_pct", value)
        }
        DecimalSpinBox {
            visible: page.level === "custom"
            Kirigami.FormData.label: "Sudden CPU jump for quiet apps (%)"
            from: 20; to: 500; stepSize: 5
            value: Math.round((Backend.rules.anomaly_cpu_pct || 4.5) * 10)
            onValueModified: Backend.setRuleOption("anomaly_cpu_pct", (value / 10).toFixed(1))
        }
        Hint {
            visible: page.level === "custom"
            text: "CPU % is measured across all cores combined (100% = every core at 100%). On a 16-thread CPU, one runaway thread uses about 6.2%, so 4.5% catches single-thread hangs."
        }
        C.SpinBox {
            visible: page.level === "custom"
            Kirigami.FormData.label: "Sudden GPU jump for quiet apps (%)"
            from: 5; to: 60; stepSize: 1
            value: Math.round(Backend.rules.anomaly_gpu_pct)
            onValueModified: Backend.setRuleOption("anomaly_gpu_pct", value)
        }
        C.SpinBox {
            visible: page.level === "custom"
            Kirigami.FormData.label: "Minimum spike length (seconds)"
            from: 1; to: 30; stepSize: 1
            value: Math.round(Backend.rules.spike_min_secs)
            onValueModified: Backend.setRuleOption("spike_min_secs", value)
        }
        C.CheckBox {
            Kirigami.FormData.label: "Notifications"
            text: "Send a desktop notification when a spike is caught"
            checked: Backend.rules.notify_spikes
            onToggled: Backend.setRuleOption("notify_spikes", checked)
        }

        Item { Kirigami.FormData.isSection: true }
        C.CheckBox {
            Kirigami.FormData.label: "Sleep"
            text: "Keep the computer awake while monitoring"
            checked: Backend.rules.inhibit_sleep
            onToggled: Backend.setRuleOption("inhibit_sleep", checked)
        }
        Kirigami.InlineMessage {
            Layout.fillWidth: true
            Layout.preferredWidth: Kirigami.Units.gridUnit * 24
            visible: Backend.rules.inhibit_sleep
            type: Kirigami.MessageType.Warning
            text: "The computer won't go to sleep by itself during a session. On a laptop this can empty the battery."
        }

        Item { Kirigami.FormData.isSection: true }
        Hint {
            text: "Settings on this page are shared across all panels and saved right away."
        }
    }
}
