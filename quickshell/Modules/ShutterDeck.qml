pragma ComponentBehavior: Bound

import QtQuick
import qs.Common
import qs.Services
import qs.DCommon.Common
import qs.DCommon.Widgets

// L2 Adaptive capture deck:
// - Landscape tablet/desktop (railLayout === true): Right-edge vertical thumb rail
//   with sleek beside-rail mode column and integrated zoom pill.
// - Portrait / narrow window (railLayout === false): Compact bottom floating deck.
Item {
    id: root

    property bool railLayout: true
    property var modes: []
    property bool showAuxControls: true

    signal shootRequested
    signal flipRequested
    signal galleryRequested
    signal modeSelected(string key)
    signal zoomSelected(real value)

    readonly property var zoomPresets: [1.0, 1.5, 2.0]
    readonly property bool isVideoMode: Camera.mode === "video"
    readonly property bool isPresetZoom: {
        for (const p of zoomPresets) {
            if (Math.abs(Camera.zoom - p) < 0.06)
                return true;
        }
        return false;
    }

    function zoomLabel(v) {
        if (Math.abs(v - Math.round(v)) < 0.05)
            return Math.round(v) + "x";
        return v.toFixed(1) + "x";
    }

    // Shared M3 Expressive morphing shutter button component.
    component ShutterButton: Item {
        id: shutterItem
        width: 80
        height: 80
        property bool pressedDown: false
        scale: pressedDown ? 0.92 : 1.0

        Behavior on scale {
            enabled: !Style.reduceMotion
            NumberAnimation {
                duration: 150
                easing.type: Easing.BezierSpline
                easing.bezierCurve: Style.expressiveCurves.expressiveFastSpatial
            }
        }

        // Precision outer ring
        Rectangle {
            anchors.fill: parent
            radius: 40
            color: Theme.withAlpha(Theme.scrim, 0.22)
            border.width: 3.5
            border.color: Camera.recording ? "#ff5252" : "#ffffff"

            Behavior on border.color {
                enabled: !Style.reduceMotion
                ColorAnimation { duration: 150 }
            }
        }

        // Morphing inner disc (circle photo <-> coral video <-> rounded-square active REC)
        Rectangle {
            anchors.centerIn: parent
            width: Camera.recording ? 28 : 64
            height: width
            radius: Camera.recording ? 8 : width / 2
            color: {
                if (Camera.recording)
                    return "#e53935";
                if (root.isVideoMode)
                    return "#ff5252";
                return "#ffffff";
            }
            opacity: (Camera.streaming && !Camera.photoBusy) ? 1.0 : 0.65

            Behavior on width {
                enabled: !Style.reduceMotion
                NumberAnimation {
                    duration: 210
                    easing.type: Easing.BezierSpline
                    easing.bezierCurve: Style.expressiveCurves.expressiveFastSpatial
                }
            }
            Behavior on radius {
                enabled: !Style.reduceMotion
                NumberAnimation {
                    duration: 210
                    easing.type: Easing.BezierSpline
                    easing.bezierCurve: Style.expressiveCurves.expressiveFastSpatial
                }
            }
            Behavior on color {
                enabled: !Style.reduceMotion
                ColorAnimation { duration: 160 }
            }
        }

        TapHandler {
            enabled: Camera.streaming
            onPressedChanged: shutterItem.pressedDown = pressed
            onTapped: root.shootRequested()
        }
    }

    // Shared circular / rounded-square last-capture thumbnail button.
    component GalleryThumb: Rectangle {
        id: gThumb
        width: 50
        height: 50
        radius: 16
        color: Theme.withAlpha(Style.surfaceContainerHigh, 0.72)
        clip: true
        scale: gTap.pressed ? 0.92 : 1.0

        Behavior on scale {
            enabled: !Style.reduceMotion
            NumberAnimation { duration: 130; easing.type: Easing.OutCubic }
        }

        readonly property bool videoThumb: {
            const p = String(Camera.lastThumbPath).toLowerCase();
            return p.endsWith(".mp4") || p.endsWith(".mkv") || p.endsWith(".mov");
        }
        Image {
            id: thumbImg
            anchors.fill: parent
            anchors.margins: 2
            source: Camera.lastThumbPath !== "" && !gThumb.videoThumb
                ? "file://" + Camera.lastThumbPath : ""
            fillMode: Image.PreserveAspectCrop
            sourceSize.width: 128
            sourceSize.height: 128
            asynchronous: true
            cache: false
            visible: status === Image.Ready
        }

        DIcon {
            anchors.centerIn: parent
            visible: !thumbImg.visible
            name: gThumb.videoThumb ? "movie" : "photo_library"
            size: 22
            color: Theme.surfaceText
        }

        TapHandler {
            id: gTap
            onTapped: root.galleryRequested()
        }
    }

    // Shared camera flip button.
    component FlipButton: Rectangle {
        id: fBtn
        width: 50
        height: 50
        radius: 25
        color: fHover.hovered
            ? Theme.withAlpha(Style.surfaceContainerHighest, 0.86)
            : Theme.withAlpha(Style.surfaceContainerHigh, 0.72)
        opacity: enabled ? 1.0 : 0.42
        scale: fTap.pressed ? 0.92 : 1.0

        Behavior on scale {
            enabled: !Style.reduceMotion
            NumberAnimation { duration: 130; easing.type: Easing.OutCubic }
        }
        Behavior on color {
            enabled: !Style.reduceMotion
            ColorAnimation { duration: 120 }
        }

        HoverHandler {
            id: fHover
            acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad | PointerDevice.Stylus
        }

        DIcon {
            anchors.centerIn: parent
            name: "flip_camera_android"
            size: 22
            color: Theme.surfaceText
        }

        TapHandler {
            id: fTap
            enabled: fBtn.enabled
            onTapped: root.flipRequested()
        }
    }

    // ---------------- LANDSCAPE RIGHT-HAND VERTICAL RAIL ----------------
    Item {
        id: railContainer
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        anchors.right: parent.right
        width: 112
        visible: root.railLayout

        Column {
            anchors.centerIn: parent
            spacing: 40

            FlipButton {
                anchors.horizontalCenter: parent.horizontalCenter
                enabled: Camera.cameras.length > 1 && !Camera.recording
            }

            ShutterButton {
                anchors.horizontalCenter: parent.horizontalCenter
            }

            GalleryThumb {
                anchors.horizontalCenter: parent.horizontalCenter
            }
        }
    }

    // Beside-rail vertical mode pill & zoom strip (landscape only).
    Column {
        id: railAux
        visible: root.railLayout && root.showAuxControls && Camera.streaming
        anchors.right: railContainer.left
        anchors.rightMargin: 12
        anchors.verticalCenter: parent.verticalCenter
        spacing: 14

        // Vertical zoom pill
        Rectangle {
            anchors.horizontalCenter: parent.horizontalCenter
            width: 52
            height: vZoomCol.implicitHeight + 8
            radius: 26
            color: Theme.withAlpha(Style.surfaceContainerHigh, 0.68)

            Column {
                id: vZoomCol
                anchors.centerIn: parent
                spacing: 2

                Repeater {
                    model: root.zoomPresets.slice().reverse()
                    delegate: Rectangle {
                        id: vZoomItem
                        required property real modelData
                        readonly property bool active: Math.abs(Camera.zoom - modelData) < 0.06
                        width: 42
                        height: 32
                        radius: 16
                        color: active ? Style.primary : "transparent"

                        Behavior on color {
                            enabled: !Style.reduceMotion
                            ColorAnimation { duration: 120 }
                        }

                        StyledText {
                            anchors.centerIn: parent
                            text: root.zoomLabel(vZoomItem.modelData)
                            color: vZoomItem.active ? Style.onPrimary : Theme.surfaceText
                            font.family: Theme.defaultMonoFontFamily
                            font.pixelSize: Style.fontSizeXSmall + 1
                            font.weight: vZoomItem.active ? Style.fontWeightMedium : Font.Normal
                        }

                        TapHandler {
                            onTapped: root.zoomSelected(vZoomItem.modelData)
                        }
                    }
                }

                // Live readout when pinched between presets
                Rectangle {
                    visible: !root.isPresetZoom
                    width: 42
                    height: 26
                    radius: 13
                    color: Theme.withAlpha(Style.primary, 0.25)

                    StyledText {
                        anchors.centerIn: parent
                        text: root.zoomLabel(Camera.zoom)
                        color: Style.primary
                        font.family: Theme.defaultMonoFontFamily
                        font.pixelSize: Style.fontSizeXSmall
                        font.weight: Style.fontWeightMedium
                    }
                }
            }
        }

        // Vertical mode capsule
        Rectangle {
            anchors.horizontalCenter: parent.horizontalCenter
            width: 68
            height: vModeCol.implicitHeight + 10
            radius: 24
            color: Theme.withAlpha(Style.surfaceContainerHigh, 0.68)

            Column {
                id: vModeCol
                anchors.centerIn: parent
                spacing: 2

                Repeater {
                    model: root.modes
                    delegate: Rectangle {
                        id: vModeItem
                        required property var modelData
                        readonly property bool active: Camera.mode === modelData.key
                        width: 58
                        height: 38
                        radius: 19
                        color: active ? Style.primary : "transparent"

                        Behavior on color {
                            enabled: !Style.reduceMotion
                            ColorAnimation { duration: 140 }
                        }

                        StyledText {
                            anchors.centerIn: parent
                            text: vModeItem.modelData.label
                            color: vModeItem.active ? Style.onPrimary : Theme.withAlpha(Theme.surfaceText, 0.88)
                            font.pixelSize: Style.fontSizeSmall
                            font.weight: vModeItem.active ? Style.fontWeightMedium : Font.Normal
                        }

                        TapHandler {
                            onTapped: root.modeSelected(vModeItem.modelData.key)
                        }
                    }
                }
            }
        }
    }

    // ---------------- PORTRAIT / NARROW BOTTOM DECK ----------------
    Item {
        id: bottomContainer
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        height: 174
        visible: !root.railLayout

        // Integrated zoom pills directly above mode strip.
        Rectangle {
            id: hZoomPill
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: hModePill.top
            anchors.bottomMargin: 10
            visible: root.showAuxControls && Camera.streaming
            height: 36
            width: hZoomRow.implicitWidth + 8
            radius: 18
            color: Theme.withAlpha(Style.surfaceContainerHigh, 0.70)

            Row {
                id: hZoomRow
                anchors.centerIn: parent
                spacing: 2

                Repeater {
                    model: root.zoomPresets
                    delegate: Rectangle {
                        id: hZoomItem
                        required property real modelData
                        readonly property bool active: Math.abs(Camera.zoom - modelData) < 0.06
                        height: 28
                        width: 44
                        radius: 14
                        color: active ? Style.primary : "transparent"

                        Behavior on color {
                            enabled: !Style.reduceMotion
                            ColorAnimation { duration: 120 }
                        }

                        StyledText {
                            anchors.centerIn: parent
                            text: root.zoomLabel(hZoomItem.modelData)
                            color: hZoomItem.active ? Style.onPrimary : Theme.surfaceText
                            font.family: Theme.defaultMonoFontFamily
                            font.pixelSize: Style.fontSizeXSmall + 1
                            font.weight: hZoomItem.active ? Style.fontWeightMedium : Font.Normal
                        }

                        TapHandler {
                            onTapped: root.zoomSelected(hZoomItem.modelData)
                        }
                    }
                }

                Rectangle {
                    visible: !root.isPresetZoom
                    height: 28
                    width: 44
                    radius: 14
                    color: Theme.withAlpha(Style.primary, 0.25)

                    StyledText {
                        anchors.centerIn: parent
                        text: root.zoomLabel(Camera.zoom)
                        color: Style.primary
                        font.family: Theme.defaultMonoFontFamily
                        font.pixelSize: Style.fontSizeXSmall
                        font.weight: Style.fontWeightMedium
                    }
                }
            }
        }

        // Scrollable horizontal mode pill.
        Rectangle {
            id: hModePill
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: hShutterRow.top
            anchors.bottomMargin: 12
            width: Math.min(parent.width - 24, hModeRow.implicitWidth + 12)
            height: 44
            radius: 22
            color: Theme.withAlpha(Style.surfaceContainerHigh, 0.72)

            Flickable {
                anchors.fill: parent
                anchors.margins: 4
                contentWidth: hModeRow.implicitWidth
                contentHeight: height
                clip: true
                interactive: contentWidth > width
                boundsBehavior: Flickable.StopAtBounds

                Row {
                    id: hModeRow
                    x: Math.max(0, (parent.width - width) / 2)
                    height: parent.height
                    spacing: 2

                    Repeater {
                        model: root.modes
                        delegate: Rectangle {
                            id: hModeItem
                            required property var modelData
                            readonly property bool active: Camera.mode === modelData.key
                            height: 36
                            width: Math.max(58, hModeTxt.implicitWidth + 24)
                            radius: 18
                            color: active ? Style.primary : "transparent"

                            Behavior on color {
                                enabled: !Style.reduceMotion
                                ColorAnimation { duration: 140 }
                            }

                            StyledText {
                                id: hModeTxt
                                anchors.centerIn: parent
                                text: hModeItem.modelData.label
                                color: hModeItem.active ? Style.onPrimary : Theme.withAlpha(Theme.surfaceText, 0.88)
                                font.pixelSize: Style.fontSizeSmall + 1
                                font.weight: hModeItem.active ? Style.fontWeightMedium : Font.Normal
                            }

                            TapHandler {
                                onTapped: root.modeSelected(hModeItem.modelData.key)
                            }
                        }
                    }
                }
            }
        }

        // Primary capture row: Thumb <-> Shutter <-> Flip.
        Row {
            id: hShutterRow
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 20
            spacing: Math.max(28, Math.min(64, (parent.width - 180) * 0.25))

            GalleryThumb { anchors.verticalCenter: parent.verticalCenter }
            ShutterButton { anchors.verticalCenter: parent.verticalCenter }
            FlipButton {
                anchors.verticalCenter: parent.verticalCenter
                enabled: Camera.cameras.length > 1 && !Camera.recording
            }
        }
    }
}
