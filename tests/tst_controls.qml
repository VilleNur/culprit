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

    Culprit.CulpritIcon { id: idle; x: 60; y: 60; width: 48; height: 48 }
    Culprit.CulpritIcon { id: changing; x: 120; y: 60; width: 48; height: 48 }

    function test_the_icon_is_plain_unless_recording() {
        const inside = Qt.point(21, 21)
        wait(100)
        const plain = grabImage(idle)
        changing.spiked = true
        wait(100)
        verify(grabImage(changing).equals(plain), "spikes of a stopped recording don't show")
        changing.recording = true
        wait(100)
        const caught = grabImage(changing)
        verify(!caught.equals(plain))
        verify(!Qt.colorEqual(caught.pixel(inside.x, inside.y), plain.pixel(inside.x, inside.y)), "the magnifying glass isn't empty")
        changing.spiked = false
        wait(100)
        verify(!grabImage(changing).equals(caught), "a spike changes the colour")
        changing.recording = false
        wait(100)
        verify(grabImage(changing).equals(plain), "plain again after the recording")
    }

    function test_ctrl_click_is_for_good() {
        mouseClick(button)
        mouseClick(button, 20, 20, Qt.LeftButton, Qt.ControlModifier)
        mouseClick(button)
        compare(spy.count, 3)
        compare(spy.signalArguments.map(a => a[0]).join(), "false,true,false")
    }
}
