import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as C
import org.kde.kirigami as Kirigami

C.Label {
    Layout.fillWidth: true
    // Without this a long text makes the whole form wider than the window.
    Layout.preferredWidth: Kirigami.Units.gridUnit * 24
    wrapMode: Text.WordWrap
    opacity: 0.72
    font: Kirigami.Theme.smallFont
}
