import QtQuick
import org.kde.kirigami as K

// Custom Breeze-matched panel icon: a magnifying glass inspecting a resource spike pulse.
Item {
    id: icon
    property bool recording: false
    property bool spiked: false
    property bool showSpikeTint: true
    property bool showRecDot: true

    readonly property color frameColor: {
        if (spiked && showSpikeTint) return K.Theme.neutralTextColor
        if (recording) return K.Theme.highlightColor
        return K.Theme.textColor
    }
    readonly property color waveColor: {
        if (spiked && showSpikeTint) return K.Theme.negativeTextColor
        if (recording) return K.Theme.positiveTextColor
        return Qt.alpha(K.Theme.textColor, 0.72)
    }

    onRecordingChanged: canvas.requestPaint()
    onSpikedChanged: canvas.requestPaint()
    onShowSpikeTintChanged: canvas.requestPaint()
    onFrameColorChanged: canvas.requestPaint()
    onWaveColorChanged: canvas.requestPaint()
    onWidthChanged: canvas.requestPaint()
    onHeightChanged: canvas.requestPaint()

    Canvas {
        id: canvas
        anchors.fill: parent
        renderStrategy: Canvas.Cooperative

        onPaint: {
            const ctx = getContext("2d")
            ctx.reset()
            ctx.clearRect(0, 0, width, height)
            const s = Math.min(width, height) / 24.0
            ctx.scale(s, s)
            ctx.lineCap = "round"
            ctx.lineJoin = "round"

            if (icon.recording || (icon.spiked && icon.showSpikeTint)) {
                ctx.beginPath()
                ctx.arc(10.5, 10.5, 7.2, 0, Math.PI * 2)
                ctx.fillStyle = Qt.alpha(icon.frameColor, 0.14)
                ctx.fill()
            }

            ctx.beginPath()
            ctx.moveTo(16.1, 16.1)
            ctx.lineTo(21.4, 21.4)
            ctx.strokeStyle = icon.frameColor
            ctx.lineWidth = 2.4
            ctx.stroke()

            ctx.beginPath()
            ctx.arc(10.5, 10.5, 7.2, 0, Math.PI * 2)
            ctx.strokeStyle = icon.frameColor
            ctx.lineWidth = 1.9
            ctx.stroke()

            ctx.beginPath()
            if (icon.spiked || icon.recording) {
                ctx.moveTo(5.6, 11.2)
                ctx.lineTo(7.9, 11.2)
                ctx.lineTo(9.4, 6.0)
                ctx.lineTo(11.6, 14.6)
                ctx.lineTo(13.1, 9.6)
                ctx.lineTo(15.4, 11.2)
            } else {
                ctx.moveTo(5.8, 11.0)
                ctx.lineTo(8.3, 11.0)
                ctx.lineTo(9.8, 8.2)
                ctx.lineTo(11.4, 12.8)
                ctx.lineTo(12.8, 10.3)
                ctx.lineTo(15.2, 11.0)
            }
            ctx.strokeStyle = icon.waveColor
            ctx.lineWidth = 1.7
            ctx.stroke()
        }
    }

    Rectangle {
        visible: icon.showRecDot && icon.recording
        width: 5
        height: 5
        radius: 2.5
        anchors { right: parent.right; top: parent.top }
        color: K.Theme.negativeTextColor
    }
}
