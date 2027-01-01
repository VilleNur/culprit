import QtQuick
import QtQuick.Controls as C
import "logic.js" as Logic

// A settings list for one number in Backend.rules, such as days or milliseconds.
C.ComboBox {
    id: root
    required property string setting
    required property string key // the number in each choice: "days" or "ms"
    required property var choices
    property string unit: key
    property int fallback: 0
    // Its own property, so that the list is made again only when the number changes.
    readonly property int current: Backend.rules?.[setting] ?? fallback

    textRole: "text"
    valueRole: key
    model: Logic.withCurrent(choices, key, current, unit)
    currentIndex: Logic.indexOfValue(model, key, current)
    onModelChanged: currentIndex = Qt.binding(() => Logic.indexOfValue(root.model, root.key, root.current))
    onActivated: Backend.setRuleOption(setting, currentValue)
}
