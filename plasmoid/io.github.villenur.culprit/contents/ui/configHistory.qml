import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as C
import org.kde.kirigami as Kirigami
import org.kde.kcmutils as KCM
import "logic.js" as Logic

KCM.SimpleKCM {
    id: page

    Component.onCompleted: Backend.refresh()

    Kirigami.FormLayout {
        C.ComboBox {
            Kirigami.FormData.label: "Keep important sessions for"
            textRole: "text"
            valueRole: "days"
            model: [
                { text: "1 week", days: 7 },
                { text: "2 weeks", days: 14 },
                { text: "30 days (default)", days: 30 },
                { text: "90 days", days: 90 },
                { text: "Always", days: 0 }
            ]
            currentIndex: {
                const d = Backend.rules.retention_days
                for (let i = 0; i < model.length; i++) if (model[i].days === d) return i
                return 2
            }
            onActivated: Backend.setRuleOption("retention_days", currentValue)
        }

        C.ComboBox {
            Kirigami.FormData.label: "Keep quiet sessions for"
            textRole: "text"
            valueRole: "days"
            model: [
                { text: "1 day", days: 1 },
                { text: "2 days (default)", days: 2 },
                { text: "1 week", days: 7 },
                { text: "30 days", days: 30 },
                { text: "Always", days: 0 }
            ]
            currentIndex: {
                const d = Backend.rules.quiet_days
                for (let i = 0; i < model.length; i++) if (model[i].days === d) return i
                return 1
            }
            onActivated: Backend.setRuleOption("quiet_days", currentValue)
        }

        C.CheckBox {
            Kirigami.FormData.label: "Trends"
            text: "Keep compact trend snapshots for pinned and focused apps"
            checked: Backend.rules.track_trends
            onToggled: Backend.setRuleOption("track_trends", checked)
        }

        Item { Kirigami.FormData.isSection: true }

        RowLayout {
            Kirigami.FormData.label: "Stored data"
            C.Label {
                text: Backend.historyCount + " saved session(s) · " + Logic.fmtBytes(Backend.storageBytes)
            }
        }

        Hint {
            text: "A session is important if an app stood out in it, or if memory, graphics memory or the disk ran short. History shows why. Sessions you star or name are never deleted automatically. Settings here apply right away."
        }
    }
}
