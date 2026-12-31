import QtQuick
import QtTest
import "../plasmoid/io.github.villenur.culprit/contents/ui" as Culprit

// Run it also with LC_NUMERIC=fi_FI.UTF-8, where the decimal mark is a comma.
TestCase {
    name: "CulpritControlTests"
    when: windowShown
    visible: true
    width: 300
    height: 120

    Culprit.DecimalSpinBox { id: number; from: 20; to: 500; stepSize: 5; value: 45 }
    Culprit.RuleButton { id: button; y: 60; width: 40; height: 40; icon.name: "view-hidden"; tip: "Hide" }
    SignalSpy { id: spy; target: button; signalName: "chosen" }

    function test_decimals_with_a_point_or_a_comma() {
        const typed = { "6.5": 65, "6,5": 65, "12": 120, "7.": 70, "99": 500 }
        for (const text in typed) {
            number.value = 45
            number.contentItem.forceActiveFocus()
            number.contentItem.selectAll()
            keyClick(Qt.Key_Delete)
            for (const ch of text) keyClick(ch)
            keyClick(Qt.Key_Return)
            compare(number.value, typed[text], Qt.locale().name + " " + text)
        }
    }

    function test_ctrl_click_is_for_good() {
        mouseClick(button)
        mouseClick(button, 20, 20, Qt.LeftButton, Qt.ControlModifier)
        mouseClick(button)
        compare(spy.count, 3)
        compare(spy.signalArguments.map(a => a[0]).join(), "false,true,false")
    }
}
