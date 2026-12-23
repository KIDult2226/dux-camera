pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Window
import Quickshell
import Quickshell.Wayland
import qs.Common
import qs.Services
import qs.DCommon.Common
import qs.DCommon.Widgets

// Dux Camera MainWindow — orchestrates the 4-layer UI architecture specified in docs/UI_SPEC.md:
// L0 Viewfinder & gestures, L1 Ambient status, L2 Adaptive capture deck, L3 Exclusive overlays.
FloatingWindow {
    id: window
    visible: true

    // Strictly one L3 overlay open at a time: "" | "lens" | "beauty" | "settings"
    property string activeOverlay: ""
    property string toastText: ""
    property bool toastVisible: false
    property real focusX: 0
    property real focusY: 0
    property bool focusVisible: false
    property real pinchStartZoom: 1.0
    property alias captureRoot: contentRoot

    // Layout breakpoints from docs/UI_SPEC.md
    readonly property bool railLayout: width >= 760 && width > height
    readonly property bool compact: width < 520
    readonly property real dpr: Screen.devicePixelRatio > 0 ? Screen.devicePixelRatio : 1
    readonly property bool beautyActiveDot: SettingsData.stockFilter >= 0
        || (SettingsData.beautyEnabled && (SettingsData.beautyFilter !== "natural" || SettingsData.beautySmooth > 0 || SettingsData.beautyWhiten > 0 || SettingsData.beautyRosy > 0))
    readonly property var modes: [
        { "key": "night", "label": "夜景", "icon": "nights_stay" },
        { "key": "portrait", "label": "人像", "icon": "person" },
        { "key": "photo", "label": "拍照", "icon": "photo_camera" },
        { "key": "video", "label": "录像", "icon": "videocam" },
        { "key": "pro", "label": "专业", "icon": "tune" }
    ]
    readonly property var filterOptions: [
        { "key": "natural", "label": "原生" },
        { "key": "warm", "label": "暖阳" },
        { "key": "zrdy", "label": "清透" }
    ]
    readonly property var stockFilterOptions: [
        { "value": -1, "label": "关" },
        { "value": 0, "label": "Cool" },
        { "value": 1, "label": "Film" },
        { "value": 2, "label": "Fresh" },
        { "value": 3, "label": "LOMO" },
        { "value": 4, "label": "New York" },
        { "value": 5, "label": "Pink" },
        { "value": 6, "label": "Sakura" },
        { "value": 7, "label": "Sunny" }
    ]

    function toggleOverlay(name) {
        activeOverlay = (activeOverlay === name) ? "" : name;
    }

    function closeOverlays() {
        activeOverlay = "";
    }

    function showToast(text) {
        if (!text)
            return;
        toastText = text;
        toastVisible = true;
        toastTimer.restart();
    }

    title: I18n.tr("Dux 相机", "window title")
    implicitWidth: 1180
    implicitHeight: 800
    minimumSize: Qt.size(400, 560)
    color: "transparent"
    surfaceFormat.opaque: false

    onClosed: Backend.quit()

    Connections {
        target: Camera
        function onToast(text) {
            window.showToast(text);
        }
        function onFocusRequested(x, y) {
            const p = previewSurface.framePoint(x, y);
            window.focusX = p.x;
            window.focusY = p.y;
            window.focusVisible = true;
            if (Camera.focusState === "scanning")
                focusTimer.stop();
            else
                focusTimer.restart();
        }
        function onFocusStateChanged() {
            if (Camera.focusState === "idle") {
                window.focusVisible = false;
                focusTimer.stop();
                return;
            }
            window.focusVisible = true;
            if (Camera.focusState === "scanning")
                focusTimer.stop();
            else
                focusTimer.restart();
        }
    }

    Timer {
        id: toastTimer
        interval: 2500
        onTriggered: window.toastVisible = false
    }

    Timer {
        id: focusTimer
        interval: 1400
        onTriggered: {
            window.focusVisible = false;
            Camera.dismissFocus();
        }
    }

    WindowBlur {
        targetWindow: window
        // The live viewfinder fills the window; compositor blur behind it is
        // wasted GPU work and hurts preview frame pacing on Y900.
        blurEnabled: Theme.translucentWindows && !Camera.streaming
        blurWidth: window.width
        blurHeight: window.height
    }

    FloatingWindowControls {
        id: windowControls
        targetWindow: window
    }

    Item {
        id: contentRoot
        anchors.fill: parent
        focus: true
        Component.onCompleted: forceActiveFocus()

        Keys.onPressed: event => {
            if (event.key === Qt.Key_Comma && (event.modifiers & Qt.ControlModifier)) {
                window.toggleOverlay("settings");
                event.accepted = true;
                return;
            }
            if (event.key === Qt.Key_Escape) {
                if (window.activeOverlay !== "") {
                    window.closeOverlays();
                    event.accepted = true;
                    return;
                }
                if (window.fullscreen) {
                    window.fullscreen = false;
                    event.accepted = true;
                    return;
                }
            }
            if (event.key === Qt.Key_F11) {
                window.fullscreen = !window.fullscreen;
                event.accepted = true;
                return;
            }
            if (window.activeOverlay !== "")
                return;
            switch (event.key) {
            case Qt.Key_Space:
            case Qt.Key_Return:
            case Qt.Key_Enter:
                Camera.shoot();
                event.accepted = true;
                break;
            case Qt.Key_G:
                SettingsData.showGrid = !SettingsData.showGrid;
                SettingsData.save();
                event.accepted = true;
                break;
            case Qt.Key_B:
                window.toggleOverlay("beauty");
                event.accepted = true;
                break;
            case Qt.Key_C:
                if (!Camera.recording && Camera.cameras.length > 1)
                    Camera.cycleCamera();
                event.accepted = true;
                break;
            case Qt.Key_1: Camera.setMode("night"); event.accepted = true; break;
            case Qt.Key_2: Camera.setMode("portrait"); event.accepted = true; break;
            case Qt.Key_3: Camera.setMode("photo"); event.accepted = true; break;
            case Qt.Key_4: Camera.setMode("video"); event.accepted = true; break;
            case Qt.Key_5: Camera.setMode("pro"); event.accepted = true; break;
            }
        }

        // L0 Base canvas
        Rectangle {
            anchors.fill: parent
            color: Theme.surface
        }

        // L0 Full-bleed live viewfinder (untouched SHM render path)
        CameraPreviewSurface {
            id: previewSurface
            anchors.fill: parent
        }

        // L0 Subtle rule-of-thirds composition grid
        Item {
            anchors.fill: parent
            visible: SettingsData.showGrid && Camera.streaming
            opacity: 0.34
            z: 8

            Repeater {
                model: [1, 2]
                Rectangle {
                    required property int modelData
                    x: contentRoot.width * modelData / 3
                    y: 0
                    width: 1
                    height: contentRoot.height
                    color: "#ffffff"
                }
            }
            Repeater {
                model: [1, 2]
                Rectangle {
                    required property int modelData
                    x: 0
                    y: contentRoot.height * modelData / 3
                    width: contentRoot.width
                    height: 1
                    color: "#ffffff"
                }
            }
        }

        // L0 Tap-to-focus + Pinch-to-zoom (fixes cumulative zoom bug!)
        Item {
            id: previewGestureArea
            anchors.fill: parent
            visible: Camera.streaming
            z: 10

            TapHandler {
                acceptedButtons: Qt.LeftButton
                enabled: window.activeOverlay === ""
                onTapped: eventPoint => {
                    if (!Camera.streaming)
                        return;
                    const p = eventPoint.position;
                    const n = previewSurface.normalizePoint(p.x, p.y);
                    Camera.focusAt(n.x, n.y);
                }
            }

            PinchHandler {
                target: null
                enabled: window.activeOverlay === ""
                onActiveChanged: {
                    if (active)
                        window.pinchStartZoom = Camera.zoom;
                }
                onActiveScaleChanged: {
                    if (active && Camera.streaming)
                        Camera.setZoom(window.pinchStartZoom * activeScale);
                }
            }
        }

        // L0 Precision focus reticle (animated square corner brackets + center dot)
        Item {
            id: focusMarker
            z: 15
            visible: opacity > 0.01
            opacity: window.focusVisible ? 1 : 0
            scale: window.focusVisible ? 1.0 : 1.32
            x: window.focusX - width / 2
            y: window.focusY - height / 2
            width: 64
            height: 64
            readonly property color markerColor:
                Camera.focusState === "error" || Camera.focusState === "timeout"
                    ? Theme.error : Style.primary

            Behavior on opacity {
                enabled: !Style.reduceMotion
                NumberAnimation { duration: 150; easing.type: Easing.OutCubic }
            }
            Behavior on scale {
                enabled: !Style.reduceMotion
                NumberAnimation {
                    duration: 200
                    easing.type: Easing.BezierSpline
                    easing.bezierCurve: Style.expressiveCurves.expressiveFastSpatial
                }
            }

            Rectangle {
                anchors.fill: parent
                radius: 10
                color: "transparent"
                border.width: 1
                border.color: Qt.rgba(1, 1, 1, 0.25)
            }

            Rectangle { x: 0; y: 0; width: 14; height: 2.5; radius: 1; color: focusMarker.markerColor }
            Rectangle { x: 0; y: 0; width: 2.5; height: 14; radius: 1; color: focusMarker.markerColor }
            Rectangle { anchors.right: parent.right; y: 0; width: 14; height: 2.5; radius: 1; color: focusMarker.markerColor }
            Rectangle { anchors.right: parent.right; y: 0; width: 2.5; height: 14; radius: 1; color: focusMarker.markerColor }
            Rectangle { x: 0; anchors.bottom: parent.bottom; width: 14; height: 2.5; radius: 1; color: focusMarker.markerColor }
            Rectangle { x: 0; anchors.bottom: parent.bottom; width: 2.5; height: 14; radius: 1; color: focusMarker.markerColor }
            Rectangle { anchors.right: parent.right; anchors.bottom: parent.bottom; width: 14; height: 2.5; radius: 1; color: focusMarker.markerColor }
            Rectangle { anchors.right: parent.right; anchors.bottom: parent.bottom; width: 2.5; height: 14; radius: 1; color: focusMarker.markerColor }

            Rectangle {
                anchors.centerIn: parent
                width: 4
                height: 4
                radius: 2
                color: focusMarker.markerColor
            }

            Rectangle {
                visible: String(Camera.focusStatusText) !== ""
                anchors.horizontalCenter: parent.horizontalCenter
                anchors.top: parent.bottom
                anchors.topMargin: 10
                width: Math.min(260, contentRoot.width - 32)
                height: focusStatusLabel.implicitHeight + 12
                radius: 10
                color: Theme.withAlpha(Theme.inverseSurface, 0.88)

                StyledText {
                    id: focusStatusLabel
                    anchors.centerIn: parent
                    width: Math.min(244, contentRoot.width - 48)
                    horizontalAlignment: Text.AlignHCenter
                    text: Camera.focusStatusText
                    color: Theme.inverseOnSurface
                    font.pixelSize: Style.fontSizeSmall
                    wrapMode: Text.WordWrap
                }
            }
        }

        // Empty / waking / error open canvas (shown when preview is not streaming)
        CameraEmptyState {
            anchors.fill: parent
            z: 20
            visible: !Camera.streaming
            onRetryRequested: {
                Camera.errorMessage = "";
                Camera.refreshCameras();
            }
            onOpenGalleryRequested: Camera.openGallery()
        }

        // L1 Restrained edge scrims (much lighter than old 190/300px black wash!)
        Rectangle {
            anchors.top: parent.top
            anchors.left: parent.left
            anchors.right: parent.right
            height: 108
            visible: Camera.streaming
            z: 22
            gradient: Gradient {
                GradientStop { position: 0.0; color: Theme.withAlpha(Theme.scrim, 0.46) }
                GradientStop { position: 1.0; color: "transparent" }
            }
        }

        Rectangle {
            visible: Camera.streaming && window.railLayout
            anchors.top: parent.top
            anchors.bottom: parent.bottom
            anchors.right: parent.right
            width: 190
            z: 22
            gradient: Gradient {
                orientation: Gradient.Horizontal
                GradientStop { position: 0.0; color: "transparent" }
                GradientStop { position: 1.0; color: Theme.withAlpha(Theme.scrim, 0.48) }
            }
        }

        Rectangle {
            visible: Camera.streaming && !window.railLayout
            anchors.bottom: parent.bottom
            anchors.left: parent.left
            anchors.right: parent.right
            height: 186
            z: 22
            gradient: Gradient {
                GradientStop { position: 0.0; color: "transparent" }
                GradientStop { position: 1.0; color: Theme.withAlpha(Theme.scrim, 0.56) }
            }
        }

        // L2 Adaptive capture deck (only visible while preview is streaming)
        ShutterDeck {
            id: shutterDeck
            anchors.fill: parent
            z: 35
            visible: Camera.streaming
            railLayout: window.railLayout
            modes: window.modes
            showAuxControls: window.activeOverlay === ""
            onShootRequested: Camera.shoot()
            onFlipRequested: Camera.cycleCamera()
            onGalleryRequested: Camera.openGallery()
            onModeSelected: key => Camera.setMode(key)
            onZoomSelected: val => Camera.setZoom(val)
        }

        // L2 Pro mode single-parameter control strip
        ProControlStrip {
            id: proStrip
            z: 36
            active: Camera.mode === "pro" && Camera.streaming && window.activeOverlay === ""
            anchors.bottom: parent.bottom
            anchors.bottomMargin: window.railLayout ? 20 : 186
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.horizontalCenterOffset: window.railLayout ? -98 : 0
        }

        // L2 Top darkroom chrome
        CameraTopBar {
            id: topBar
            anchors.top: parent.top
            anchors.left: parent.left
            anchors.right: parent.right
            z: 45
            railLayout: window.railLayout
            compact: window.compact
            activeOverlay: window.activeOverlay
            beautyActiveDot: window.beautyActiveDot
            windowFullscreen: window.fullscreen
            dragEnabled: window.activeOverlay === ""
            onDragRequested: windowControls.tryStartMove()
            onToggleMaximizeRequested: windowControls.tryToggleMaximize()
            onLensPickerToggled: window.toggleOverlay("lens")
            onBeautyToggled: window.toggleOverlay("beauty")
            onGridToggled: {
                SettingsData.showGrid = !SettingsData.showGrid;
                SettingsData.save();
            }
            onSettingsToggled: window.toggleOverlay("settings")
            onFullscreenToggled: window.fullscreen = !window.fullscreen
            onCloseRequested: Backend.quit()
        }

        // L3 Shared scrim for click-outside dismissal (covers viewfinder + L2 controls).
        Rectangle {
            anchors.fill: parent
            z: 58
            visible: opacity > 0.01
            opacity: window.activeOverlay !== "" ? 1 : 0
            color: Theme.withAlpha(Theme.scrim, window.activeOverlay === "settings" ? 0.50 : 0.22)

            Behavior on opacity {
                enabled: !Style.reduceMotion
                NumberAnimation { duration: 140; easing.type: Easing.OutCubic }
            }

            TapHandler {
                onTapped: window.closeOverlays()
            }
        }

        // L3 Lens picker popover (under top-left lens chip)
        CameraLensPopover {
            z: 65
            open: window.activeOverlay === "lens"
            anchors.top: topBar.bottom
            anchors.topMargin: 6
            anchors.left: parent.left
            anchors.leftMargin: window.compact ? 12 : 16
            onCloseRequested: window.closeOverlays()
            onCameraSelected: id => {
                Camera.setCamera(id);
                window.closeOverlays();
            }
        }

        // L3 Unified Beauty & Filter drawer (explicit x/y/w/h — zero conflicting anchor bindings!)
        BeautyFilterDrawer {
            z: 65
            open: window.activeOverlay === "beauty"
            filterOptions: window.filterOptions
            stockFilterOptions: window.stockFilterOptions
            width: window.railLayout ? 316 : Math.min(460, contentRoot.width - 24)
            height: window.railLayout
                ? Math.min(contentRoot.height - 96, 536)
                : Math.min(contentRoot.height - 220, 380)
            x: window.railLayout
                ? (contentRoot.width - width - 28)
                : Math.round((contentRoot.width - width) / 2)
            y: window.railLayout
                ? Math.round((contentRoot.height - height) / 2)
                : Math.max(66, contentRoot.height - height - 20)
            onCloseRequested: window.closeOverlays()
        }

        // L3 Camera settings modal sheet
        CameraSettingsSheet {
            z: 75
            open: window.activeOverlay === "settings"
            anchors.centerIn: parent
            onCloseRequested: window.closeOverlays()
        }

        // L1 Transient inverse toast pill
        Rectangle {
            id: toastPill
            z: 90
            visible: opacity > 0.01
            opacity: window.toastVisible ? 1 : 0
            scale: window.toastVisible ? 1.0 : 0.94
            anchors.bottom: parent.bottom
            anchors.bottomMargin: {
                if (window.railLayout)
                    return Camera.mode === "pro" && Camera.streaming ? 82 : 28;
                return 194;
            }
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.horizontalCenterOffset: window.railLayout ? -90 : 0
            height: 38
            width: Math.min(window.railLayout ? contentRoot.width - 220 : contentRoot.width - 36, toastLabel.implicitWidth + 32)
            radius: 19
            color: Theme.withAlpha(Theme.inverseSurface, 0.94)

            Behavior on opacity {
                enabled: !Style.reduceMotion
                NumberAnimation { duration: 130; easing.type: Easing.OutCubic }
            }
            Behavior on scale {
                enabled: !Style.reduceMotion
                NumberAnimation { duration: 150; easing.type: Easing.OutCubic }
            }

            StyledText {
                id: toastLabel
                anchors.centerIn: parent
                width: Math.min(toastPill.width - 28, implicitWidth)
                text: window.toastText
                color: Theme.inverseOnSurface
                font.pixelSize: Style.fontSizeSmall + 1
                elide: Text.ElideRight
                horizontalAlignment: Text.AlignHCenter
            }
        }
    }
}
