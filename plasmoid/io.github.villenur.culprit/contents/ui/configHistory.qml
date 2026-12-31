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
            Kirigami.FormData.label: "Remove old history after"
            textRole: "text"
            valueRole: "days"
            model: [
                { text: "3 days", days: 3 },
                { text: "1 week (default)", days: 7 },
                { text: "2 weeks", days: 14 },
                { text: "30 days", days: 30 },
                { text: "Never", days: 0 }
            ]
            currentIndex: {
                const d = Backend.rules.retention_days
                for (let i = 0; i < model.length; i++) if (model[i].days === d) return i
                return 1
            }
            onActivated: Backend.setRuleOption("retention_days", currentValue)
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
            C.Button {
                text: "Remove expired now"
                icon.name: "edit-clear-history"
                onClicked: Backend.pruneHistory()
            }
        }

        Hint {
            text: "Sessions starred with Keep in History are never deleted automatically, so you can hold onto baseline runs when comparing older and newer versions of an app. Runs shorter than 30 seconds are skipped unless you star them. Settings here apply right away."
        }
    }
}
