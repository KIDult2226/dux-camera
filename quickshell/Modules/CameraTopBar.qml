pragma ComponentBehavior: Bound

import QtQuick
import qs.Common
import qs.Services
import qs.DCommon.Common
import qs.DCommon.Widgets

// L2/L1 borderless top darkroom bar: lens picker chip, optional ambient status pill,
// live REC capsule when recording, restrained tool pill, and bare window controls.
Item {
    id: root

    property bool railLayout: true
    property bool compact: false
    property string activeOverlay: ""
    property bool beautyActiveDot: false
    property bool windowFullscreen: false
    property bool dragEnabled: true

    signal dragRequested
    signal toggleMaximizeRequested
    signal lensPickerToggled
    signal beautyToggled
    signal gridToggled
    signal settingsToggled
    signal fullscreenToggled
    signal closeRequested

    readonly property bool hasAmbientBadge: Camera.streaming && !Camera.recording && (
        (Camera.sceneLabel !== "" && Camera.sceneLabel !== "场景未识别" && Camera.sceneError === "")
        || (Camera.hdrEngine !== "" && Camera.hdrScore >= 0.45 && Camera.hdrError === "")
    )

    function shortCameraLabel() {
        const c = Camera.currentCamera();
        if (!c)
            return Camera.cameraId !== "" ? Camera.cameraId : "相机";
        const id = String(c.id || "");
        if (id.indexOf("sc820acs") >= 0)
            return "前置镜头";
        if (id.indexOf("ov13b10") >= 0)
            return "后置主摄";
        if (id.indexOf("ov02b10") >= 0)
            return "后置广角";
        return c.facing === "front" ? "前置镜头" : "后置镜头";
    }

    function formatElapsed(ms) {
        const total = Math.max(0, Math.floor(ms / 1000));
        const minutes = Math.floor(total / 60);
        const seconds = total % 60;
        return String(minutes).padStart(2, "0") + ":" + String(seconds).padStart(2, "0");
    }

    height: 60

    // Window drag handle spans the open center between left and right control clusters.
    MouseArea {
        anchors.fill: parent
        anchors.leftMargin: leftCluster.width + 24
        anchors.rightMargin: rightCluster.width + 24
        enabled: root.dragEnabled
        onPressed: root.dragRequested()
        onDoubleClicked: root.toggleMaximizeRequested()
    }

    // Left cluster: compact lens switcher + optional ambient scene/HDR pill.
    Row {
        id: leftCluster
        anchors.left: parent.left
        anchors.leftMargin: root.compact ? 12 : 16
        anchors.verticalCenter: parent.verticalCenter
        spacing: Style.spacingS

        // Compact brand / lens selector pill (no 1px border!)
        Rectangle {
            height: 40
            width: lensRow.implicitWidth + 20
            radius: 20
            color: lensHover.hovered || root.activeOverlay === "lens"
                ? Theme.withAlpha(Style.surfaceContainerHighest, 0.88)
                : Theme.withAlpha(Style.surfaceContainerHigh, 0.70)
            visible: Camera.cameras.length > 0 || !Camera.streaming

            Behavior on color {
                enabled: !Style.reduceMotion
                ColorAnimation { duration: 120 }
            }

            HoverHandler {
                id: lensHover
                acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad | PointerDevice.Stylus
            }

            Row {
                id: lensRow
                anchors.centerIn: parent
                spacing: 6

                DIcon {
                    anchors.verticalCenter: parent.verticalCenter
                    name: Camera.cameras.length > 0
                        ? (Camera.currentCamera()?.facing === "front" ? "person" : "photo_camera")
                        : "camera"
                    size: 18
                    color: Style.primary
                }
                StyledText {
                    anchors.verticalCenter: parent.verticalCenter
                    text: Camera.cameras.length > 0 ? root.shortCameraLabel() : "Dux 相机"
                    color: Theme.surfaceText
                    font.pixelSize: Style.fontSizeSmall + 1
                    font.weight: Style.fontWeightMedium
                }
                DIcon {
                    anchors.verticalCenter: parent.verticalCenter
                    visible: Camera.cameras.length > 1
                    name: root.activeOverlay === "lens" ? "expand_less" : "expand_more"
                    size: 16
                    color: Style.onSurfaceVariant
                }
            }

            TapHandler {
                enabled: Camera.cameras.length > 0
                onTapped: root.lensPickerToggled()
            }
        }

        // L1 Ambient context badge (only shown when real scene/HDR data is available).
        Rectangle {
            visible: root.hasAmbientBadge && !root.compact
            anchors.verticalCenter: parent.verticalCenter
            height: 30
            width: badgeRow.implicitWidth + 16
            radius: 15
            color: Theme.withAlpha(Style.surfaceContainerHigh, 0.62)

            Row {
                id: badgeRow
                anchors.centerIn: parent
                spacing: 6

                Rectangle {
                    anchors.verticalCenter: parent.verticalCenter
                    width: 6
                    height: 6
                    radius: 3
                    color: Style.primary
                }

                StyledText {
                    anchors.verticalCenter: parent.verticalCenter
                    visible: Camera.sceneLabel !== "" && Camera.sceneLabel !== "场景未识别" && Camera.sceneError === ""
                    text: Camera.sceneLabel
                    color: Theme.surfaceText
                    font.pixelSize: Style.fontSizeXSmall + 1
                }

                StyledText {
                    anchors.verticalCenter: parent.verticalCenter
                    visible: Camera.hdrEngine !== "" && Camera.hdrScore >= 0.45 && Camera.hdrError === ""
                    text: "HDR"
                    color: Style.primary
                    font.pixelSize: Style.fontSizeXSmall + 1
                    font.weight: Style.fontWeightMedium
                }
            }
        }
    }

    // Center live REC status pill (drops beneath bar on narrow windows to keep generous breathing room).
    Rectangle {
        id: recPill
        anchors.horizontalCenter: parent.horizontalCenter
        y: root.compact ? (root.height + 6) : Math.round((root.height - height) / 2)
        height: 34
        width: recRow.implicitWidth + 24
        radius: 17
        visible: opacity > 0.01
        opacity: Camera.recording ? 1 : 0
        scale: Camera.recording ? 1.0 : 0.92
        color: Theme.withAlpha(Theme.errorContainer, 0.90)

        Behavior on opacity {
            enabled: !Style.reduceMotion
            NumberAnimation { duration: 140; easing.type: Easing.OutCubic }
        }
        Behavior on scale {
            enabled: !Style.reduceMotion
            NumberAnimation { duration: 160; easing.type: Easing.OutCubic }
        }

        Row {
            id: recRow
            anchors.centerIn: parent
            spacing: 8

            Rectangle {
                width: 8
                height: 8
                radius: 4
                color: "#ff5252"
                anchors.verticalCenter: parent.verticalCenter
                SequentialAnimation on opacity {
                    running: Camera.recording && !Style.reduceMotion
                    loops: Animation.Infinite
                    NumberAnimation { from: 1.0; to: 0.25; duration: 600 }
                    NumberAnimation { from: 0.25; to: 1.0; duration: 600 }
                }
            }

            StyledText {
                anchors.verticalCenter: parent.verticalCenter
                text: "REC " + root.formatElapsed(Camera.recordingElapsedMs)
                color: Theme.onErrorContainer
                font.family: Theme.defaultMonoFontFamily
                font.pixelSize: Style.fontSizeSmall + 1
                font.weight: Style.fontWeightMedium
            }

            StyledText {
                anchors.verticalCenter: parent.verticalCenter
                visible: !root.compact
                text: Camera.activeCodec === "hevc" ? "HEVC" : "H.264"
                color: Theme.withAlpha(Theme.onErrorContainer, 0.78)
                font.pixelSize: Style.fontSizeXSmall + 1
            }
        }
    }

    // Right cluster: single borderless tool pill + bare window actions (matches DMS & dux-gallery).
    Row {
        id: rightCluster
        anchors.right: parent.right
        anchors.rightMargin: root.compact ? 10 : 14
        anchors.verticalCenter: parent.verticalCenter
        spacing: 6

        Rectangle {
            height: 40
            width: toolInner.implicitWidth + 8
            radius: 20
            color: Theme.withAlpha(Style.surfaceContainerHigh, 0.70)

            Row {
                id: toolInner
                anchors.centerIn: parent
                spacing: 2

                Item {
                    width: 36
                    height: 36

                    DIconButton {
                        anchors.centerIn: parent
                        buttonSize: 34
                        iconSize: 19
                        iconName: "face_retouching_natural"
                        checkable: true
                        checked: root.activeOverlay === "beauty"
                        tooltipText: "美颜与滤镜 (B)"
                        onClicked: root.beautyToggled()
                    }

                    Rectangle {
                        visible: root.beautyActiveDot && root.activeOverlay !== "beauty"
                        anchors.top: parent.top
                        anchors.right: parent.right
                        anchors.topMargin: 5
                        anchors.rightMargin: 5
                        width: 6
                        height: 6
                        radius: 3
                        color: Style.primary
                    }
                }

                DIconButton {
                    buttonSize: 34
                    iconSize: 19
                    iconName: "grid_on"
                    checkable: true
                    checked: SettingsData.showGrid
                    tooltipText: "构图网格 (G)"
                    onClicked: root.gridToggled()
                }

                DIconButton {
                    buttonSize: 34
                    iconSize: 19
                    iconName: "settings"
                    checkable: true
                    checked: root.activeOverlay === "settings"
                    tooltipText: "设置 (Ctrl+,)"
                    onClicked: root.settingsToggled()
                }
            }
        }

        Row {
            anchors.verticalCenter: parent.verticalCenter
            spacing: 2

            DActionButton {
                visible: !root.compact
                buttonSize: 34
                iconSize: 18
                iconName: root.windowFullscreen ? "fullscreen_exit" : "fullscreen"
                iconColor: Theme.withAlpha(Theme.surfaceText, 0.86)
                tooltipText: root.windowFullscreen ? "退出全屏 (Esc/F11)" : "全屏 (F11)"
                onClicked: root.fullscreenToggled()
            }

            DActionButton {
                buttonSize: 34
                iconSize: 18
                iconName: "close"
                iconColor: Theme.withAlpha(Theme.surfaceText, 0.86)
                tooltipText: "关闭"
                onClicked: root.closeRequested()
            }
        }
    }
}
