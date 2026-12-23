pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Window
import QtQuick.Layouts
import Quickshell
import Quickshell.Wayland
import qs.Common
import qs.Services
import qs.DCommon.Common
import qs.DCommon.Widgets

FloatingWindow {
    id: window
    visible: true

    property bool settingsOpen: false
    property bool beautyOpen: false
    property bool cameraSheetOpen: false
    property string toastText: ""
    property bool toastVisible: false
    property real focusX: 0
    property real focusY: 0
    property bool focusVisible: false
    property alias captureRoot: contentRoot

    readonly property bool landscape: width > height
    readonly property real dpr: Screen.devicePixelRatio > 0 ? Screen.devicePixelRatio : 1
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

    function showToast(text) {
        if (!text)
            return;
        toastText = text;
        toastVisible = true;
        toastTimer.restart();
    }

    function formatElapsed(ms) {
        const total = Math.max(0, Math.floor(ms / 1000));
        const minutes = Math.floor(total / 60);
        const seconds = total % 60;
        return String(minutes).padStart(2, "0") + ":" + String(seconds).padStart(2, "0");
    }

    function closeOverlays() {
        settingsOpen = false;
        beautyOpen = false;
        cameraSheetOpen = false;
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
        interval: 2600
        onTriggered: window.toastVisible = false
    }

    Timer {
        id: focusTimer
        interval: 1500
        onTriggered: {
            window.focusVisible = false;
            Camera.dismissFocus();
        }
    }

    WindowBlur {
        targetWindow: window
        blurEnabled: Theme.translucentWindows
        blurWidth: window.width
        blurHeight: window.height
    }

    Item {
        id: contentRoot
        anchors.fill: parent

    Rectangle {
        anchors.fill: parent
        color: Theme.surface
    }

    // Full-bleed viewfinder behind the glass controls.
    CameraPreviewSurface {
        id: previewSurface
        anchors.fill: parent
    }

    // Empty / loading / error state in the same Dux glass language.
    Item {
        anchors.fill: parent
        visible: !Camera.streaming

        Rectangle {
            anchors.fill: parent
            color: Theme.withAlpha(Theme.surface, 0.88)
        }

        Column {
            anchors.centerIn: parent
            width: Math.min(460, window.width - 48)
            spacing: Style.spacingL

            Rectangle {
                anchors.horizontalCenter: parent.horizontalCenter
                width: 112
                height: 112
                radius: 36
                color: Theme.withAlpha(Theme.primaryContainer, 0.55)
                border.width: 1
                border.color: Theme.edgeColor

                DIcon {
                    anchors.centerIn: parent
                    name: Camera.opening ? "photo_camera" : "camera_alt"
                    size: 48
                    color: Theme.onPrimaryContainer
                }
            }

            StyledText {
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                text: Camera.opening ? "正在唤醒 Y900 相机" : (Camera.errorMessage !== "" ? "相机暂不可用" : "Dux 相机")
                color: Theme.surfaceText
                font.pixelSize: Style.fontSizeXXLarge
                font.weight: Style.fontWeightMedium
                wrapMode: Text.WordWrap
            }

            StyledText {
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                text: Camera.errorMessage !== "" ? Camera.errorMessage : (Camera.opening ? "Braun 正在连接 CAMSS 与 GPU ISP…" : "将连接 Braun 相机服务和 Iris 硬件编码器")
                color: Theme.surfaceVariantText
                font.pixelSize: Style.fontSizeMedium
                wrapMode: Text.WordWrap
            }

            DLoadingIndicator {
                anchors.horizontalCenter: parent.horizontalCenter
                width: 44
                height: 44
                visible: Camera.opening
                running: Camera.opening
            }

            Row {
                anchors.horizontalCenter: parent.horizontalCenter
                spacing: Style.spacingS

                DButton {
                    visible: Camera.errorMessage !== ""
                    text: "重试"
                    iconName: "refresh"
                    variant: "tonal"
                    buttonHeight: Style.buttonHeightM
                    onClicked: {
                        Camera.errorMessage = "";
                        Camera.refreshCameras();
                    }
                }
                DButton {
                    text: "打开图库"
                    iconName: "photo_library"
                    variant: "outlined"
                    buttonHeight: Style.buttonHeightM
                    onClicked: Camera.openGallery()
                }
            }

            StyledText {
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                text: "GPU ISP · Iris V4L2 硬件编码 · Dux 图库联动"
                color: Theme.withAlpha(Theme.surfaceVariantText, 0.72)
                font.pixelSize: Style.fontSizeSmall
            }
        }
    }

    // Top readability scrim.
    Rectangle {
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        height: 190
        gradient: Gradient {
            GradientStop { position: 0.0; color: Theme.withAlpha(Theme.scrim, 0.68) }
            GradientStop { position: 0.55; color: Theme.withAlpha(Theme.scrim, 0.24) }
            GradientStop { position: 1.0; color: "transparent" }
        }
    }

    // Bottom readability scrim.
    Rectangle {
        anchors.bottom: parent.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        height: 300
        gradient: Gradient {
            GradientStop { position: 0.0; color: "transparent" }
            GradientStop { position: 0.45; color: Theme.withAlpha(Theme.scrim, 0.30) }
            GradientStop { position: 1.0; color: Theme.withAlpha(Theme.scrim, 0.78) }
        }
    }

    // Rule-of-thirds grid, matching the stock composition aid.
    Item {
        anchors.fill: parent
        visible: SettingsData.showGrid && Camera.streaming
        opacity: 0.42

        Repeater {
            model: [1, 2]
            Rectangle {
                required property var modelData
                x: window.width * modelData / 3
                y: 0
                width: 1
                height: window.height
                color: "#ffffff"
                opacity: 0.7
            }
        }
        Repeater {
            model: [1, 2]
            Rectangle {
                required property var modelData
                x: 0
                y: window.height * modelData / 3
                width: window.width
                height: 1
                color: "#ffffff"
                opacity: 0.7
            }
        }
    }

    // Tap-to-focus surface behind the controls. Pinch controls zoom.
    Item {
        id: previewGestureArea
        anchors.fill: parent
        visible: Camera.streaming

        TapHandler {
            id: focusTap
            acceptedButtons: Qt.LeftButton
            onTapped: eventPoint => {
                if (!Camera.streaming)
                    return;
                if (window.settingsOpen || window.beautyOpen || window.cameraSheetOpen)
                    return;
                const p = previewSurface.normalizePoint(eventPoint.position.x,
                                                        eventPoint.position.y);
                Camera.focusAt(p.x, p.y);
            }
        }

        PinchHandler {
            id: pinch
            target: null
            onActiveChanged: {
                if (!active)
                    return;
            }
            onScaleChanged: {
                if (Camera.streaming)
                    Camera.setZoom(Camera.zoom * scale);
            }
        }
    }

    Item {
        id: focusMarker
        z: 20
        visible: window.focusVisible
        x: window.focusX - width / 2
        y: window.focusY - height / 2
        width: 62
        height: 62
        opacity: 0.95
        scale: visible ? 1.0 : 1.35

        Rectangle {
            anchors.centerIn: parent
            width: 62
            height: 62
            radius: 31
            color: "transparent"
            border.width: 2
            border.color: Camera.focusState === "error" || Camera.focusState === "timeout"
                ? Theme.error : Theme.primary
        }

        Rectangle {
            visible: String(Camera.focusStatusText) !== ""
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.top: parent.bottom
            anchors.topMargin: 8
            width: Math.min(260, window.width - 32)
            height: focusStatusLabel.implicitHeight + 10
            radius: 10
            color: Theme.withAlpha(Theme.inverseSurface, 0.88)

            StyledText {
                id: focusStatusLabel
                anchors.centerIn: parent
                width: Math.min(244, window.width - 48)
                horizontalAlignment: Text.AlignHCenter
                text: Camera.focusStatusText
                color: Theme.inverseOnSurface
                font.pixelSize: Style.fontSizeSmall
                wrapMode: Text.WordWrap
            }
        }

        Behavior on opacity {
            enabled: !Style.reduceMotion
            NumberAnimation { duration: 180 }
        }
        Behavior on scale {
            enabled: !Style.reduceMotion
            DAnim { duration: 220; easing.bezierCurve: Style.expressiveCurves.expressiveFastSpatial }
        }
    }

    FloatingWindowControls {
        id: windowControls
        targetWindow: window
    }

    // Top chrome: drag surface + Dux glass controls.
    Item {
        id: topChrome
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        height: 76
        z: 40

        MouseArea {
            anchors.fill: parent
            anchors.rightMargin: 280
            enabled: !window.settingsOpen && !window.beautyOpen && !window.cameraSheetOpen
            onPressed: windowControls.tryStartMove()
            onDoubleClicked: windowControls.tryToggleMaximize()
        }

        Row {
            anchors.left: parent.left
            anchors.leftMargin: Style.spacingM
            anchors.verticalCenter: parent.verticalCenter
            spacing: Style.spacingS

            Rectangle {
                height: 44
                width: brandRow.implicitWidth + Style.spacingL * 2
                radius: Style.cornerRadiusFull
                color: Theme.withAlpha(Theme.surfaceContainerHigh, 0.78)
                border.width: 1
                border.color: Theme.edgeColor

                Row {
                    id: brandRow
                    anchors.centerIn: parent
                    spacing: Style.spacingS

                    DIcon {
                        name: "camera"
                        size: 20
                        color: Theme.primary
                        anchors.verticalCenter: parent.verticalCenter
                    }
                    StyledText {
                        text: "Dux 相机"
                        color: Theme.surfaceText
                        font.pixelSize: Style.fontSizeLarge
                        font.weight: Style.fontWeightMedium
                        anchors.verticalCenter: parent.verticalCenter
                    }
                }
            }

            DIconButton {
                buttonSize: 40
                iconSize: 20
                iconName: "photo_library"
                variant: "tonal"
                tooltipText: "打开 Dux 图库"
                onClicked: Camera.openGallery()
            }
        }

        Rectangle {
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.verticalCenter: parent.verticalCenter
            height: 44
            width: cameraChip.implicitWidth + Style.spacingL * 2
            radius: Style.cornerRadiusFull
            color: Theme.withAlpha(Theme.surfaceContainerHigh, 0.78)
            border.width: 1
            border.color: Theme.edgeColor
            visible: Camera.cameras.length > 0

            DButton {
                id: cameraChip
                anchors.centerIn: parent
                text: Camera.activeCameraLabel
                iconName: Camera.currentCamera() && Camera.currentCamera().facing === "front" ? "person" : "photo_camera"
                variant: "text"
                buttonHeight: 36
                textColor: Theme.surfaceText
                iconColor: Theme.primary
                onClicked: {
                    window.cameraSheetOpen = !window.cameraSheetOpen;
                    window.beautyOpen = false;
                }
            }
        }

        Row {
            anchors.right: parent.right
            anchors.rightMargin: Style.spacingM
            anchors.verticalCenter: parent.verticalCenter
            spacing: Style.spacingS

            Rectangle {
                height: 44
                width: toolRow.implicitWidth + Style.spacingS * 2
                radius: Style.cornerRadiusFull
                color: Theme.withAlpha(Theme.surfaceContainerHigh, 0.78)
                border.width: 1
                border.color: Theme.edgeColor

                Row {
                    id: toolRow
                    anchors.centerIn: parent
                    spacing: 2

                    DIconButton {
                        buttonSize: 38
                        iconSize: 20
                        iconName: "face_retouching_natural"
                        checkable: true
                        checked: window.beautyOpen
                        tooltipText: "美颜与人像"
                        onClicked: {
                            window.beautyOpen = !window.beautyOpen;
                            window.cameraSheetOpen = false;
                        }
                    }
                    DIconButton {
                        buttonSize: 38
                        iconSize: 20
                        iconName: "grid_on"
                        checkable: true
                        checked: SettingsData.showGrid
                        tooltipText: "构图网格"
                        onClicked: {
                            SettingsData.showGrid = !SettingsData.showGrid;
                            SettingsData.save();
                        }
                    }
                    DIconButton {
                        buttonSize: 38
                        iconSize: 20
                        iconName: "settings"
                        tooltipText: "设置"
                        onClicked: {
                            window.settingsOpen = true;
                            window.beautyOpen = false;
                            window.cameraSheetOpen = false;
                        }
                    }
                    DIconButton {
                        buttonSize: 38
                        iconSize: 20
                        iconName: window.fullscreen ? "fullscreen_exit" : "fullscreen"
                        tooltipText: window.fullscreen ? "退出全屏" : "全屏"
                        onClicked: window.fullscreen = !window.fullscreen
                    }
                    DActionButton {
                        buttonSize: 38
                        iconSize: 18
                        iconName: "close"
                        iconColor: Theme.surfaceVariantText
                        tooltipText: "关闭"
                        onClicked: Backend.quit()
                    }
                }
            }
        }
    }

    // Recording status pill under the top bar.
    Rectangle {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.top: parent.top
        anchors.topMargin: 88
        height: 34
        width: recRow.implicitWidth + Style.spacingL * 2
        radius: Style.cornerRadiusFull
        visible: Camera.recording
        color: Theme.withAlpha(Theme.errorContainer, 0.88)
        border.width: 1
        border.color: Theme.withAlpha(Theme.error, 0.45)
        z: 35

        Row {
            id: recRow
            anchors.centerIn: parent
            spacing: Style.spacingS

            Rectangle {
                width: 9
                height: 9
                radius: 4.5
                color: Theme.error
                anchors.verticalCenter: parent.verticalCenter
                SequentialAnimation on opacity {
                    loops: Animation.Infinite
                    NumberAnimation { from: 1; to: 0.25; duration: 650 }
                    NumberAnimation { from: 0.25; to: 1; duration: 650 }
                }
            }
            StyledText {
                text: "REC " + window.formatElapsed(Camera.recordingElapsedMs)
                color: Theme.onErrorContainer
                font.pixelSize: Style.fontSizeMedium
                font.weight: Style.fontWeightMedium
                font.family: Theme.defaultMonoFontFamily
                anchors.verticalCenter: parent.verticalCenter
            }
            StyledText {
                text: Camera.activeCodec === "hevc" ? "HEVC · Iris" : "H.264 · Iris"
                color: Theme.withAlpha(Theme.onErrorContainer, 0.82)
                font.pixelSize: Style.fontSizeSmall
                anchors.verticalCenter: parent.verticalCenter
            }
        }
    }

    // Zoom pills.
    Rectangle {
        anchors.right: parent.right
        anchors.rightMargin: Style.spacingL
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 238
        width: zoomRow.implicitWidth + Style.spacingS * 2
        height: 40
        radius: Style.cornerRadiusFull
        color: Theme.withAlpha(Theme.surfaceContainerHigh, 0.72)
        border.width: 1
        border.color: Theme.edgeColor
        visible: Camera.streaming && !window.beautyOpen && !window.settingsOpen && !window.cameraSheetOpen
        z: 30

        Row {
            id: zoomRow
            anchors.centerIn: parent
            spacing: 2

            Repeater {
                model: [1.0, 1.5, 2.0]
                DButton {
                    required property var modelData
                    text: modelData === 1.0 ? "1x" : (modelData === 2.0 ? "2x" : "1.5x")
                    variant: Math.abs(Camera.zoom - modelData) < 0.06 ? "filled" : "text"
                    buttonHeight: 32
                    minimumWidth: 42
                    horizontalPadding: Style.spacingS
                    onClicked: Camera.setZoom(modelData)
                }
            }
        }
    }

    // Camera picker glass sheet.
    Rectangle {
        id: cameraSheet
        visible: window.cameraSheetOpen
        anchors.top: parent.top
        anchors.topMargin: 86
        anchors.horizontalCenter: parent.horizontalCenter
        width: Math.min(420, window.width - 32)
        height: cameraSheetColumn.implicitHeight + Style.spacingL * 2
        radius: Style.cornerRadiusXL
        color: Theme.withAlpha(Theme.surfaceContainerLow, 0.90)
        border.width: 1
        border.color: Theme.edgeColor
        z: 55

        Column {
            id: cameraSheetColumn
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Style.spacingL
            spacing: Style.spacingS

            RowLayout {
                width: parent.width
                height: 32

                StyledText {
                    text: "镜头"
                    color: Theme.surfaceText
                    font.pixelSize: Style.fontSizeLarge
                    font.weight: Style.fontWeightMedium
                }
                Item { Layout.fillWidth: true }
                DIconButton {
                    buttonSize: 30
                    iconSize: 18
                    iconName: "close"
                    Layout.alignment: Qt.AlignVCenter
                    onClicked: window.cameraSheetOpen = false
                }
            }

            Repeater {
                model: Camera.cameras
                DButton {
                    required property var modelData
                    width: parent.width
                    text: Camera.displayName(modelData)
                    iconName: modelData.facing === "front" ? "person" : "photo_camera"
                    variant: Camera.cameraId === modelData.id ? "tonal" : "text"
                    buttonHeight: Style.buttonHeightM
                    onClicked: {
                        Camera.setCamera(modelData.id);
                        window.cameraSheetOpen = false;
                    }
                }
            }

            StyledText {
                width: parent.width
                text: "Braun 相机服务 · GPU ISP"
                color: Theme.surfaceVariantText
                font.pixelSize: Style.fontSizeSmall
            }
        }
    }

    // Beauty panel: live GPU shader controls, inspired by the stock Beauty sheet.
    Rectangle {
        id: beautyPanel
        visible: window.beautyOpen
        anchors.right: parent.right
        anchors.rightMargin: Style.spacingL
        anchors.top: parent.top
        anchors.topMargin: 88
        width: Math.min(340, window.width - 32)
        height: beautyColumn.implicitHeight + Style.spacingL * 2
        radius: Style.cornerRadiusXL
        color: Theme.withAlpha(Theme.surfaceContainerLow, 0.92)
        border.width: 1
        border.color: Theme.edgeColor
        z: 55

        Column {
            id: beautyColumn
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Style.spacingL
            spacing: Style.spacingS

            RowLayout {
                width: parent.width
                height: 34

                StyledText {
                    text: "美颜复刻"
                    color: Theme.surfaceText
                    font.pixelSize: Style.fontSizeLarge
                    font.weight: Style.fontWeightMedium
                }
                Item { Layout.fillWidth: true }
                DToggle {
                    hideText: true
                    checked: SettingsData.beautyEnabled
                    Layout.alignment: Qt.AlignVCenter
                    onToggled: value => {
                        SettingsData.beautyEnabled = value;
                        SettingsData.save();
                    }
                }
            }

            StyledText {
                width: parent.width
                text: "实时皮肤蒙版美颜 · 关闭开关查看原图，或使用原图对照同时停用降噪/滤镜"
                color: Theme.surfaceVariantText
                font.pixelSize: Style.fontSizeSmall
                wrapMode: Text.WordWrap
            }

            DButton {
                width: parent.width
                text: Camera.compareOriginal ? "原图对照：开（点按恢复美颜）" : "原图对照（关闭美颜/降噪/滤镜）"
                iconName: "compare"
                variant: Camera.compareOriginal ? "filled" : "outlined"
                buttonHeight: Style.buttonHeightS
                onClicked: Camera.compareOriginal = !Camera.compareOriginal
            }

            RowLayout {
                width: parent.width
                StyledText {
                    text: "磨皮"
                    color: Theme.surfaceText
                    font.pixelSize: Style.fontSizeMedium
                }
                Item { Layout.fillWidth: true }
                StyledText {
                    text: SettingsData.beautySmooth + "%"
                    color: Theme.primary
                    font.pixelSize: Style.fontSizeMedium
                }
            }
            DSlider {
                id: smoothSlider
                width: parent.width
                minimum: 0
                maximum: 100
                onSliderValueChanged: newValue => {
                    SettingsData.beautySmooth = newValue;
                    SettingsData.save();
                }
            }
            Binding {
                target: smoothSlider
                property: "value"
                value: SettingsData.beautySmooth
                restoreMode: Binding.RestoreNone
            }

            RowLayout {
                width: parent.width
                StyledText {
                    text: "美白"
                    color: Theme.surfaceText
                    font.pixelSize: Style.fontSizeMedium
                }
                Item { Layout.fillWidth: true }
                StyledText {
                    text: SettingsData.beautyWhiten + "%"
                    color: Theme.primary
                    font.pixelSize: Style.fontSizeMedium
                }
            }
            DSlider {
                id: whitenSlider
                width: parent.width
                minimum: 0
                maximum: 100
                onSliderValueChanged: newValue => {
                    SettingsData.beautyWhiten = newValue;
                    SettingsData.save();
                }
            }
            Binding {
                target: whitenSlider
                property: "value"
                value: SettingsData.beautyWhiten
                restoreMode: Binding.RestoreNone
            }

            RowLayout {
                width: parent.width
                StyledText {
                    text: "红润"
                    color: Theme.surfaceText
                    font.pixelSize: Style.fontSizeMedium
                }
                Item { Layout.fillWidth: true }
                StyledText {
                    text: SettingsData.beautyRosy + "%"
                    color: Theme.primary
                    font.pixelSize: Style.fontSizeMedium
                }
            }
            DSlider {
                id: rosySlider
                width: parent.width
                minimum: 0
                maximum: 100
                onSliderValueChanged: newValue => {
                    SettingsData.beautyRosy = newValue;
                    SettingsData.save();
                }
            }
            Binding {
                target: rosySlider
                property: "value"
                value: SettingsData.beautyRosy
                restoreMode: Binding.RestoreNone
            }

            StyledText {
                text: "滤镜"
                color: Theme.surfaceText
                font.pixelSize: Style.fontSizeMedium
            }
            Row {
                spacing: Style.spacingS

                Repeater {
                    model: window.filterOptions
                    DButton {
                        required property var modelData
                        text: modelData.label
                        variant: SettingsData.beautyFilter === modelData.key ? "filled" : "tonal"
                        buttonHeight: Style.buttonHeightS
                        minimumWidth: 64
                        onClicked: {
                            SettingsData.beautyFilter = modelData.key;
                            SettingsData.save();
                        }
                    }
                }
            }

            StyledText {
                text: "原厂 BST 滤镜（预览/拍照/录像）"
                color: Theme.surfaceText
                font.pixelSize: Style.fontSizeMedium
            }
            Flow {
                width: parent.width
                spacing: Style.spacingXS

                Repeater {
                    model: window.stockFilterOptions
                    DButton {
                        required property var modelData
                        text: modelData.label
                        variant: SettingsData.stockFilter === modelData.value ? "filled" : "tonal"
                        buttonHeight: Style.buttonHeightS
                        minimumWidth: 32
                        onClicked: {
                            SettingsData.stockFilter = modelData.value;
                            SettingsData.save();
                        }
                    }
                }
            }

            RowLayout {
                width: parent.width
                StyledText {
                    text: "单摄虚化（BST，人像/录像预览）"
                    color: Theme.surfaceText
                    font.pixelSize: Style.fontSizeMedium
                }
                Item { Layout.fillWidth: true }
                DToggle {
                    hideText: true
                    checked: SettingsData.stockBokeh
                    Layout.alignment: Qt.AlignVCenter
                    onToggled: value => {
                        SettingsData.stockBokeh = value;
                        SettingsData.save();
                    }
                }
            }

            Row {
                width: parent.width
                spacing: Style.spacingS

                DButton {
                    text: "全部重置"
                    iconName: "refresh"
                    variant: "outlined"
                    buttonHeight: Style.buttonHeightS
                    onClicked: {
                        SettingsData.resetToDefault(["beautyEnabled", "beautySmooth", "beautyWhiten", "beautyRosy", "beautyFilter", "stockFilter", "stockBokeh"]);
                    }
                }
                DButton {
                    text: "完成"
                    variant: "tonal"
                    buttonHeight: Style.buttonHeightS
                    onClicked: window.beautyOpen = false
                }
            }
        }
    }

    // Professional controls: manual shutter/ISO/WB and auto EV bias through
    // Braun's extended Controls request (braun 2026.12.23+).
    Rectangle {
        id: proPanel
        visible: Camera.mode === "pro" && Camera.streaming && !window.settingsOpen && !window.beautyOpen
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: bottomDeck.top
        anchors.bottomMargin: Style.spacingS
        width: Math.min(window.width - 32, 620)
        height: proColumn.implicitHeight + Style.spacingM * 2
        radius: Style.cornerRadiusXL
        color: Theme.withAlpha(Theme.surfaceContainerLow, 0.90)
        border.width: 1
        border.color: Theme.edgeColor
        z: 35

        Column {
            id: proColumn
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Style.spacingM
            spacing: Style.spacingS

            RowLayout {
                width: parent.width
                StyledText {
                    text: "专业模式"
                    color: Theme.surfaceText
                    font.pixelSize: Style.fontSizeMedium
                    font.weight: Style.fontWeightMedium
                }
                Item { Layout.fillWidth: true }
                StyledText {
                    text: Camera.proManual ? "手动曝光" : "自动曝光"
                    color: Theme.primary
                    font.pixelSize: Style.fontSizeSmall
                }
                DToggle {
                    hideText: true
                    checked: Camera.proManual
                    Layout.alignment: Qt.AlignVCenter
                    onToggled: value => {
                        Camera.proManual = value;
                        Camera.sendControls();
                    }
                }
            }
            RowLayout {
                width: parent.width
                StyledText { text: "EV " + (Camera.proEv >= 0 ? "+" : "") + Camera.proEv.toFixed(1); color: Theme.surfaceText; font.pixelSize: Style.fontSizeSmall }
                DSlider {
                    id: proEvSlider
                    Layout.fillWidth: true
                    minimum: -20
                    maximum: 20
                    step: 5
                    onSliderValueChanged: newValue => {
                        Camera.proEv = newValue / 10.0;
                        if (!Camera.proManual) Camera.sendControls();
                    }
                }
                Binding { target: proEvSlider; property: "value"; value: Math.round(Camera.proEv * 10); restoreMode: Binding.RestoreNone }
            }
            RowLayout {
                visible: Camera.proManual
                width: parent.width
                StyledText { text: "快门 " + Camera.proExposureMs.toFixed(0) + " ms"; color: Theme.surfaceText; font.pixelSize: Style.fontSizeSmall }
                DSlider {
                    id: proExposureSlider
                    Layout.fillWidth: true
                    minimum: 1
                    maximum: 32
                    step: 1
                    onSliderValueChanged: newValue => {
                        Camera.proExposureMs = newValue;
                        Camera.sendControls();
                    }
                }
                Binding { target: proExposureSlider; property: "value"; value: Math.round(Camera.proExposureMs); restoreMode: Binding.RestoreNone }
            }
            RowLayout {
                visible: Camera.proManual
                width: parent.width
                StyledText { text: "ISO " + Camera.proGain.toFixed(1) + "x"; color: Theme.surfaceText; font.pixelSize: Style.fontSizeSmall }
                DSlider {
                    id: proGainSlider
                    Layout.fillWidth: true
                    minimum: 10
                    maximum: 155
                    step: 5
                    onSliderValueChanged: newValue => {
                        Camera.proGain = newValue / 10.0;
                        Camera.sendControls();
                    }
                }
                Binding { target: proGainSlider; property: "value"; value: Math.round(Camera.proGain * 10); restoreMode: Binding.RestoreNone }
            }
            RowLayout {
                width: parent.width
                StyledText { text: Camera.proWbAuto ? "白平衡 自动" : ("白平衡 " + Camera.proWbCt.toFixed(0) + " K"); color: Theme.surfaceText; font.pixelSize: Style.fontSizeSmall }
                DSlider {
                    id: proWbSlider
                    Layout.fillWidth: true
                    enabled: !Camera.proWbAuto
                    minimum: 2500
                    maximum: 8000
                    step: 100
                    onSliderValueChanged: newValue => {
                        Camera.proWbCt = newValue;
                        Camera.sendControls();
                    }
                }
                Binding { target: proWbSlider; property: "value"; value: Math.round(Camera.proWbCt); restoreMode: Binding.RestoreNone }
                DToggle {
                    hideText: true
                    checked: Camera.proWbAuto
                    onToggled: value => {
                        Camera.proWbAuto = value;
                        Camera.sendControls();
                    }
                }
            }
        }
    }

    // Bottom controls.
    Item {
        id: bottomDeck
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        height: 218
        z: 30

        // Mode pill, scrollable on narrow windows.
        Rectangle {
            id: modePill
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: shutterRow.top
            anchors.bottomMargin: Style.spacingM
            width: Math.min(window.width - 32, 520)
            height: 48
            radius: Style.cornerRadiusFull
            color: Theme.withAlpha(Theme.surfaceContainerHigh, 0.76)
            border.width: 1
            border.color: Theme.edgeColor

            Flickable {
                id: modeFlick
                anchors.fill: parent
                contentWidth: modeRow.width
                contentHeight: height
                clip: true
                interactive: contentWidth > width
                boundsBehavior: Flickable.StopAtBounds

                Row {
                    id: modeRow
                    x: Math.max(Style.spacingXS, (modeFlick.width - width) / 2)
                    height: modeFlick.height
                    spacing: 2

                    Repeater {
                        model: window.modes
                        DButton {
                            required property var modelData
                            anchors.verticalCenter: parent.verticalCenter
                            text: modelData.label
                            iconName: modelData.icon
                            variant: Camera.mode === modelData.key ? "filled" : "text"
                            buttonHeight: 38
                            minimumWidth: 0
                            horizontalPadding: Style.spacingM
                            onClicked: Camera.setMode(modelData.key)
                        }
                    }
                }
            }
        }

        Row {
            id: shutterRow
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 26
            spacing: window.landscape ? 54 : 30

            // Gallery shortcut / last capture thumbnail.
            Rectangle {
                anchors.verticalCenter: parent.verticalCenter
                width: 58
                height: 58
                radius: 20
                color: Theme.withAlpha(Theme.surfaceContainerHigh, 0.78)
                border.width: 1
                border.color: Theme.edgeColor
                clip: true

                Image {
                    id: lastThumb
                    anchors.fill: parent
                    anchors.margins: 3
                    source: Camera.lastThumbPath !== "" ? "file://" + Camera.lastThumbPath : ""
                    fillMode: Image.PreserveAspectCrop
                    sourceSize.width: 160
                    sourceSize.height: 160
                    asynchronous: true
                    cache: false
                    visible: status === Image.Ready
                }
                DIcon {
                    anchors.centerIn: parent
                    visible: !lastThumb.visible
                    name: "photo_library"
                    size: 24
                    color: Theme.surfaceVariantText
                }
                TapHandler {
                    onTapped: Camera.openGallery()
                }
            }

            // Shutter / record button.
            Item {
                id: shutter
                anchors.verticalCenter: parent.verticalCenter
                width: 86
                height: 86

                Rectangle {
                    id: shutterRing
                    anchors.fill: parent
                    radius: 43
                    color: Theme.withAlpha(Theme.scrim, 0.25)
                    border.width: 4
                    border.color: Camera.mode === "video" && Camera.recording ? Theme.error : Theme.surfaceText
                }

                Rectangle {
                    id: shutterInside
                    anchors.centerIn: parent
                    width: Camera.recording ? 30 : 66
                    height: width
                    radius: Camera.recording ? 9 : width / 2
                    color: {
                        if (Camera.mode === "video" || Camera.recording)
                            return Camera.recording ? Theme.error : "#ff5b55";
                        return Theme.surfaceText;
                    }
                    border.width: Camera.mode === "video" && !Camera.recording ? 3 : 0
                    border.color: "#ff5b55"

                    Behavior on width {
                        enabled: !Style.reduceMotion
                        DAnim { duration: 220; easing.bezierCurve: Style.expressiveCurves.expressiveFastSpatial }
                    }
                    Behavior on radius {
                        enabled: !Style.reduceMotion
                        DAnim { duration: 220; easing.bezierCurve: Style.expressiveCurves.expressiveFastSpatial }
                    }
                }

                TapHandler {
                    onPressedChanged: {
                        shutter.scale = pressed ? 0.93 : 1.0;
                    }
                    onTapped: Camera.shoot()
                }

                Behavior on scale {
                    enabled: !Style.reduceMotion
                    DAnim { duration: 160 }
                }
            }

            // Camera flip.
            DIconButton {
                anchors.verticalCenter: parent.verticalCenter
                buttonSize: 58
                iconSize: 24
                variant: "tonal"
                iconName: "flip_camera_android"
                tooltipText: "切换前后镜头"
                enabled: Camera.cameras.length > 1 && !Camera.recording
                onClicked: Camera.cycleCamera()
            }
        }

        StyledText {
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 2
            text: Camera.mode === "video"
                  ? (Camera.recording ? "点击停止并封装 MP4" : "点击开始 Iris 硬件编码")
                  : (Camera.mode === "portrait" ? "人像美颜 · GPU 皮肤蒙版与柔化" : "轻点画面对焦")
            color: Theme.withAlpha(Theme.surfaceText, 0.62)
            font.pixelSize: Style.fontSizeSmall
        }
    }

    // Settings sheet.
    Item {
        anchors.fill: parent
        visible: window.settingsOpen
        z: 80

        Rectangle {
            anchors.fill: parent
            color: Theme.withAlpha(Theme.scrim, 0.48)
            TapHandler {
                onTapped: window.settingsOpen = false
            }
        }

        Rectangle {
            id: settingsCard
            anchors.centerIn: parent
            width: Math.min(620, window.width - 32)
            height: Math.min(620, window.height - 64)
            radius: Style.cornerRadiusXXL
            color: Theme.withAlpha(Theme.surfaceContainerLow, 0.96)
            border.width: 1
            border.color: Theme.edgeColor

            Column {
                anchors.fill: parent
                anchors.margins: Style.spacingL
                spacing: Style.spacingM

                RowLayout {
                    width: parent.width
                    height: 40

                    StyledText {
                        text: "相机设置"
                        color: Theme.surfaceText
                        font.pixelSize: Style.fontSizeXLarge
                        font.weight: Style.fontWeightMedium
                    }
                    Item { Layout.fillWidth: true }
                    DIconButton {
                        buttonSize: 34
                        iconSize: 20
                        iconName: "close"
                        Layout.alignment: Qt.AlignVCenter
                        onClicked: window.settingsOpen = false
                    }
                }

                Flickable {
                    width: parent.width
                    height: parent.height - 40
                    contentHeight: settingsColumn.implicitHeight + Style.spacingL
                    clip: true
                    boundsBehavior: Flickable.StopAtBounds

                    Column {
                        id: settingsColumn
                        width: parent.width
                        spacing: Style.spacingM

                        StyledText {
                            text: "主题与外观"
                            color: Theme.primary
                            font.pixelSize: Style.fontSizeMedium
                            font.weight: Style.fontWeightMedium
                        }
                        Row {
                            spacing: Style.spacingS
                            Repeater {
                                model: [
                                    { "key": "auto", "label": "跟随壁纸" },
                                    { "key": "light", "label": "浅色" },
                                    { "key": "dark", "label": "深色" }
                                ]
                                DButton {
                                    required property var modelData
                                    text: modelData.label
                                    variant: SettingsData.themeMode === modelData.key ? "filled" : "tonal"
                                    buttonHeight: Style.buttonHeightS
                                    onClicked: {
                                        SettingsData.themeMode = modelData.key;
                                        SettingsData.save();
                                    }
                                }
                            }
                        }

                        RowLayout {
                            width: parent.width
                            StyledText {
                                text: "窗口玻璃不透明度"
                                color: Theme.surfaceText
                                font.pixelSize: Style.fontSizeMedium
                            }
                            Item { Layout.fillWidth: true }
                            StyledText {
                                text: Math.round(SettingsData.windowTransparency * 100) + "%"
                                color: Theme.primary
                                font.pixelSize: Style.fontSizeMedium
                            }
                        }
                        DSlider {
                            id: transparencySlider
                            width: parent.width
                            minimum: 55
                            maximum: 100
                            step: 5
                            onSliderValueChanged: newValue => {
                                SettingsData.windowTransparency = newValue / 100.0;
                                SettingsData.save();
                            }
                        }
                        Binding {
                            target: transparencySlider
                            property: "value"
                            value: Math.round(SettingsData.windowTransparency * 100)
                            restoreMode: Binding.RestoreNone
                        }

                        Row {
                            width: parent.width
                            height: 40

                            Column {
                                width: parent.width - 70
                                StyledText {
                                    text: "构图网格"
                                    color: Theme.surfaceText
                                    font.pixelSize: Style.fontSizeMedium
                                }
                                StyledText {
                                    text: "显示九宫格辅助线"
                                    color: Theme.surfaceVariantText
                                    font.pixelSize: Style.fontSizeSmall
                                }
                            }
                            DToggle {
                                anchors.verticalCenter: parent.verticalCenter
                                hideText: true
                                checked: SettingsData.showGrid
                                onToggled: value => {
                                    SettingsData.showGrid = value;
                                    SettingsData.save();
                                }
                            }
                        }

                        StyledText {
                            text: "录像编码 · 硬件优先"
                            color: Theme.primary
                            font.pixelSize: Style.fontSizeMedium
                            font.weight: Style.fontWeightMedium
                        }
                        Row {
                            spacing: Style.spacingS
                            Repeater {
                                model: [
                                    { "key": "h264", "label": "H.264 High" },
                                    { "key": "hevc", "label": "HEVC Main" }
                                ]
                                DButton {
                                    required property var modelData
                                    text: modelData.label
                                    variant: SettingsData.videoCodec === modelData.key ? "filled" : "tonal"
                                    buttonHeight: Style.buttonHeightS
                                    enabled: !Camera.recording
                                    onClicked: {
                                        SettingsData.videoCodec = modelData.key;
                                        SettingsData.save();
                                    }
                                }
                            }
                        }
                        StyledText {
                            width: parent.width
                            text: "Iris V4L2 硬件编码器 /dev/video16，直接写入 MP4，不启动 ffmpeg/GStreamer 软件管线。"
                            color: Theme.surfaceVariantText
                            font.pixelSize: Style.fontSizeSmall
                            wrapMode: Text.WordWrap
                        }
                        Row {
                            width: parent.width
                            height: 48

                            Column {
                                width: parent.width - 70
                                StyledText {
                                    text: "录像录音"
                                    color: Theme.surfaceText
                                    font.pixelSize: Style.fontSizeMedium
                                }
                                StyledText {
                                    text: "默认输入源 48 kHz 立体声 · FDK AAC-LC 128 kbps 直接写入 MP4"
                                    color: Theme.surfaceVariantText
                                    font.pixelSize: Style.fontSizeSmall
                                }
                            }
                            DToggle {
                                anchors.verticalCenter: parent.verticalCenter
                                hideText: true
                                checked: SettingsData.recordAudio
                                enabled: !Camera.recording
                                onToggled: value => {
                                    SettingsData.recordAudio = value;
                                    SettingsData.save();
                                }
                            }
                        }

                        StyledText {
                            text: "图库联动"
                            color: Theme.primary
                            font.pixelSize: Style.fontSizeMedium
                            font.weight: Style.fontWeightMedium
                        }
                        StyledText {
                            width: parent.width
                            text: "照片保存到 ~/Pictures/DuxCamera，录像保存到 ~/Videos/DuxCamera；拍照完成后自动通知 Dux 图库刷新。"
                            color: Theme.surfaceVariantText
                            font.pixelSize: Style.fontSizeSmall
                            wrapMode: Text.WordWrap
                        }
                        Row {
                            spacing: Style.spacingS
                            DButton {
                                text: "打开 Dux 图库"
                                iconName: "photo_library"
                                variant: "tonal"
                                buttonHeight: Style.buttonHeightS
                                onClicked: Camera.openGallery()
                            }
                            DButton {
                                text: "立即重扫图库"
                                iconName: "refresh"
                                variant: "outlined"
                                buttonHeight: Style.buttonHeightS
                                onClicked: Quickshell.execDetached(["dgallery", "ipc", "library.scan"])
                            }
                        }

                        StyledText {
                            text: "人像与算法状态"
                            color: Theme.primary
                            font.pixelSize: Style.fontSizeMedium
                            font.weight: Style.fontWeightMedium
                        }
                        StyledText {
                            width: parent.width
                            text: "预览美颜：GPU Shader；保存照片/录像：CPU 烘焙同一套磨皮/美白/红润/滤镜\n原厂算法库：" + (Camera.algoStatus && Camera.algoStatus.stock_libraries ? (Camera.algoStatus.stock_libraries.note || Camera.algoStatus.stock_libraries.reason || "未装载") : "待检测") + "\nArcSoft HDRD：" + (Camera.hdrError !== "" ? Camera.hdrError : (Camera.hdrEngine !== "" ? ("分数 " + Camera.hdrScore.toFixed(3) + " / " + Camera.hdrScore2.toFixed(3) + " · 类别 " + Camera.hdrClass + " · Y " + Camera.hdrYMean.toFixed(1)) : "尚未检测")) + "\nBST 场景：" + (Camera.sceneError !== "" ? Camera.sceneError : (Camera.sceneBusy ? "检测中…" : Camera.sceneLabel)) + "\nBST 效果：" + (Camera.algoStatus && Camera.algoStatus.bst ? (Camera.algoStatus.bst.available ? (Camera.algoStatus.bst.note || "滤镜/虚化已接线") : (Camera.algoStatus.bst.note || "未准备")) : "待检测")
                            color: Theme.surfaceVariantText
                            font.pixelSize: Style.fontSizeSmall
                            wrapMode: Text.WordWrap
                        }
                        Rectangle {
                            width: 150
                            height: 36
                            radius: 18
                            color: Theme.primary
                            visible: Camera.ready
                            StyledText {
                                anchors.centerIn: parent
                                text: Camera.hdrBusy ? "检测中…" : "检测 HDR 场景"
                                color: Theme.surfaceText
                                font.pixelSize: Style.fontSizeSmall
                            }
                            MouseArea {
                                anchors.fill: parent
                                onClicked: Camera.detectHdr()
                            }
                        }
                    }
                }
            }
        }
    }

    // Lightweight toast.
    Rectangle {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 232
        visible: window.toastVisible
        height: 40
        width: Math.min(window.width - 40, 560)
        radius: Style.cornerRadiusFull
        color: Theme.withAlpha(Theme.inverseSurface, 0.94)
        z: 90

        StyledText {
            id: toastLabel
            anchors.centerIn: parent
            width: parent.width - 40
            text: window.toastText
            color: Theme.inverseOnSurface
            font.pixelSize: Style.fontSizeMedium
            elide: Text.ElideRight
            horizontalAlignment: Text.AlignHCenter
        }
    }
    }
}
