import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as K
import org.kde.plasma.components as C

// Focus or Ignore button: a click is for this session, Ctrl+click is for good.
C.ToolButton {
    id: button

    property string tip
    signal chosen(bool always)

    property bool ctrlHeld: false

    onClicked: {
        const always = ctrlHeld
        ctrlHeld = false
        chosen(always)
    }

    QQC2.ToolTip.text: tip
    QQC2.ToolTip.visible: hovered
    QQC2.ToolTip.delay: K.Units.toolTipDelay

    // Only notes the Ctrl key: the press goes on to the button.
    MouseArea {
        anchors.fill: parent
        onPressed: mouse => {
            button.ctrlHeld = (mouse.modifiers & Qt.ControlModifier) !== 0
            mouse.accepted = false
        }
    }
}
