import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as C
import org.kde.kirigami as Kirigami
import org.kde.kcmutils as KCM
import "logic.js" as Logic

KCM.SimpleKCM {
    id: page

    property string searchQuery: ""
    property bool openActive: true
    property bool openApps: true
    property bool openDeck: true
    property bool openSystem: false

    readonly property bool searching: searchQuery.trim().length > 0
    readonly property var grouped: Logic.groupRulesBySection(Backend.rules, searchQuery)
    readonly property int totalCount: grouped.active.length + grouped.apps.length + grouped.opendeck.length + grouped.system.length

    Component.onCompleted: Backend.refresh()

    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing

        C.Label {
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            text: "Every app, OpenDeck plugin and system service seen so far. Pin keeps it at the top and follows it in Trends. Focus also checks it more often, with more details. Ignore hides it and its spikes. These stay until you change them, and apply right away."
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            C.TextField {
                id: searchField
                Layout.fillWidth: true
                placeholderText: "Search…"
                text: page.searchQuery
                onTextChanged: page.searchQuery = text
            }
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            C.Label {
                text: "Remove from this list when not seen for"
                font: Kirigami.Theme.smallFont
            }
            ChoiceBox {
                setting: "forget_inactive_days"
                key: "days"
                fallback: 30
                choices: [
                    { text: "1 week", days: 7 },
                    { text: "2 weeks", days: 14 },
                    { text: "30 days (default)", days: 30 },
                    { text: "90 days", days: 90 },
                    { text: "Never", days: 0 }
                ]
            }
        }

        Hint {
            text: "Only this list is cleaned, not the apps themselves. Those with Pin, Focus or Ignore always stay."
        }

        C.Label {
            visible: page.totalCount === 0
            text: page.searching
                ? "No apps match your search."
                : "No apps yet. Start a recording first."
            opacity: 0.72
        }

        // Reusable collapsible banner + rows section
        component RuleSection: ColumnLayout {
            id: sec
            required property string title
            required property string iconName
            required property var items
            property bool expanded: true
            visible: items.length > 0
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            Rectangle {
                Layout.fillWidth: true
                radius: 5
                color: Qt.alpha(Kirigami.Theme.textColor, 0.08)
                implicitHeight: hdrRow.implicitHeight + Kirigami.Units.smallSpacing * 2

                RowLayout {
                    id: hdrRow
                    anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; leftMargin: Kirigami.Units.smallSpacing + 2; rightMargin: Kirigami.Units.smallSpacing + 2 }
                    spacing: Kirigami.Units.smallSpacing

                    C.Label {
                        text: (sec.expanded || page.searching) ? "▾" : "▸"
                        font: Kirigami.Theme.smallFont
                        opacity: 0.75
                    }
                    Kirigami.Icon {
                        source: sec.iconName
                        isMask: true
                        color: Kirigami.Theme.textColor
                        Layout.preferredWidth: Kirigami.Units.iconSizes.small
                        Layout.preferredHeight: Layout.preferredWidth
                    }
                    C.Label {
                        text: sec.title + " (" + sec.items.length + ")"
                        font.weight: Font.DemiBold
                        Layout.fillWidth: true
                    }
                }

                MouseArea {
                    anchors.fill: parent
                    cursorShape: Qt.PointingHandCursor
                    onClicked: sec.expanded = !sec.expanded
                }
            }

            Repeater {
                model: (sec.expanded || page.searching) ? sec.items : []
                delegate: ColumnLayout {
                    id: row
                    required property var modelData
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.smallSpacing

                    Kirigami.Separator { Layout.fillWidth: true; opacity: 0.45 }

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Kirigami.Units.smallSpacing

                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 0
                            C.Label {
                                text: row.modelData.name
                                textFormat: Text.PlainText
                                font.weight: Font.DemiBold
                                elide: Text.ElideRight
                                Layout.fillWidth: true
                            }
                            C.Label {
                                readonly property string ago: Logic.fmtAgo(row.modelData.last_seen_ts)
                                text: row.modelData.id + (ago ? (" · seen " + ago) : "")
                                textFormat: Text.PlainText
                                font: Kirigami.Theme.smallFont
                                opacity: 0.65
                                elide: Text.ElideRight
                                Layout.fillWidth: true
                            }
                        }

                        C.CheckBox {
                            text: "Pin"
                            checked: row.modelData.pinned
                            onToggled: Backend.setAppRule(checked ? "pin" : "unpin", row.modelData.id)
                        }
                        C.CheckBox {
                            visible: row.modelData.id !== "group:system"
                            text: "Focus"
                            checked: row.modelData.focused
                            onToggled: Backend.setAppRule(checked ? "focus" : "unfocus", row.modelData.id)
                        }
                        C.CheckBox {
                            text: "Ignore"
                            checked: row.modelData.ignored
                            onToggled: Backend.setAppRule(checked ? "ignore" : "unignore", row.modelData.id)
                        }
                        C.ToolButton {
                            icon.name: "edit-delete-symbolic"
                            onClicked: Backend.setAppRule("forget", row.modelData.id)
                            C.ToolTip.text: "Remove from this list, with its Pin, Focus and Ignore"
                            C.ToolTip.visible: hovered
                        }
                    }
                }
            }
        }

        RuleSection {
            title: "Pinned, Focused & Ignored"
            iconName: "pin"
            items: page.grouped.active
            expanded: page.openActive
        }

        RuleSection {
            title: "Apps"
            iconName: "application-x-executable-symbolic"
            items: page.grouped.apps
            expanded: page.openApps
        }

        RuleSection {
            title: "OpenDeck plugins"
            iconName: "input-dialpad-symbolic"
            items: page.grouped.opendeck
            expanded: page.openDeck
        }

        RuleSection {
            title: "System"
            iconName: "preferences-system-symbolic"
            items: page.grouped.system
            expanded: page.openSystem
        }
    }
}
