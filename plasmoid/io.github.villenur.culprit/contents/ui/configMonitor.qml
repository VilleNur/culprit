import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as C
import org.kde.kirigami as Kirigami
import org.kde.kcmutils as KCM

KCM.SimpleKCM {
    id: page
    property bool unlockSleepRisk: Backend.rules.inhibit_sleep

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
        C.SpinBox {
            Kirigami.FormData.label: "Heavy CPU spike (%)"
            from: 10; to: 95; stepSize: 5
            value: Math.round(Backend.rules.cpu_spike_pct)
            onValueModified: Backend.setRuleOption("cpu_spike_pct", value)
        }
        C.SpinBox {
            Kirigami.FormData.label: "Heavy GPU spike (%)"
            from: 10; to: 95; stepSize: 5
            value: Math.round(Backend.rules.gpu_spike_pct)
            onValueModified: Backend.setRuleOption("gpu_spike_pct", value)
        }
        C.SpinBox {
            Kirigami.FormData.label: "Sudden CPU jump for quiet apps (%)"
            from: 20; to: 500; stepSize: 5
            value: Math.round((Backend.rules.anomaly_cpu_pct || 4.5) * 10)
            editable: true
            validator: DoubleValidator { bottom: 2.0; top: 50.0; decimals: 1 }
            textFromValue: function(val, locale) { return (val / 10).toFixed(1) }
            valueFromText: function(txt, locale) {
                const n = Number(String(txt || "").replace(",", "."))
                return isNaN(n) ? 45 : Math.round(n * 10)
            }
            onValueModified: Backend.setRuleOption("anomaly_cpu_pct", (value / 10).toFixed(1))
        }
        Hint {
            text: "CPU % is measured across all cores combined (100% = every core at 100%). On a 16-thread CPU, one runaway thread uses about 6.2%, so 4.5% catches single-thread hangs."
        }
        C.SpinBox {
            Kirigami.FormData.label: "Sudden GPU jump for quiet apps (%)"
            from: 5; to: 60; stepSize: 1
            value: Math.round(Backend.rules.anomaly_gpu_pct)
            onValueModified: Backend.setRuleOption("anomaly_gpu_pct", value)
        }
        C.SpinBox {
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
        Kirigami.InlineMessage {
            Kirigami.FormData.label: "Sleep safety"
            Layout.fillWidth: true
            visible: true
            type: Backend.rules.inhibit_sleep ? Kirigami.MessageType.Warning : Kirigami.MessageType.Information
            text: Backend.rules.inhibit_sleep
                ? "Sleep blocking is ON: your computer will not sleep automatically while a monitoring session runs."
                : "Strictly sleep-safe (recommended): Culprit never blocks sleep. Time spent asleep is excluded and a new part starts after wake."
        }
        C.CheckBox {
            text: "Unlock advanced sleep-blocking option"
            checked: page.unlockSleepRisk
            onToggled: {
                page.unlockSleepRisk = checked
                if (!checked && Backend.rules.inhibit_sleep) {
                    Backend.setRuleOption("inhibit_sleep", false)
                }
            }
        }
        C.CheckBox {
            visible: page.unlockSleepRisk
            text: "Block automatic sleep while monitoring (uses systemd-inhibit — not recommended on battery)"
            checked: Backend.rules.inhibit_sleep
            onToggled: Backend.setRuleOption("inhibit_sleep", checked)
        }

        Item { Kirigami.FormData.isSection: true }
        Hint {
            text: "Settings on this page are shared across all panels and saved right away."
        }
    }
}
