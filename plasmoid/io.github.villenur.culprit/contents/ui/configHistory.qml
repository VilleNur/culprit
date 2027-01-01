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
        ChoiceBox {
            Kirigami.FormData.label: "Keep important sessions for"
            setting: "retention_days"
            key: "days"
            fallback: 30
            choices: [
                { text: "1 week", days: 7 },
                { text: "2 weeks", days: 14 },
                { text: "30 days (default)", days: 30 },
                { text: "90 days", days: 90 },
                { text: "Always", days: 0 }
            ]
        }

        ChoiceBox {
            Kirigami.FormData.label: "Keep quiet sessions for"
            setting: "quiet_days"
            key: "days"
            fallback: 2
            choices: [
                { text: "1 day", days: 1 },
                { text: "2 days (default)", days: 2 },
                { text: "1 week", days: 7 },
                { text: "30 days", days: 30 },
                { text: "Always", days: 0 }
            ]
        }

        Hint {
            text: "A session is important if an app stood out in it, or if memory, graphics memory or the disk ran short. History shows why. Sessions you star or name are never deleted automatically. Old ones are deleted when a recording ends."
        }

        Item { Kirigami.FormData.isSection: true }
        C.CheckBox {
            Kirigami.FormData.label: "Trends"
            text: "Follow pinned and always focused apps from session to session"
            checked: Backend.rules.track_trends
            onToggled: Backend.setRuleOption("track_trends", checked)
        }

        Item { Kirigami.FormData.isSection: true }

        RowLayout {
            Kirigami.FormData.label: "Stored data"
            C.Label {
                text: Backend.historyCount + (Backend.historyCount === 1 ? " saved session · " : " saved sessions · ") + Logic.fmtBytes(Backend.storageBytes)
            }
        }
    }
}
