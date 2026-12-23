pragma ComponentBehavior: Bound

import QtQuick
import qs.Common
import qs.Services
import qs.DCommon.Common
import qs.DCommon.Widgets

// Open-canvas M3 Expressive empty / waking / error state (no 1px border boxes).
Item {
    id: root

    signal retryRequested
    signal openGalleryRequested

    readonly property bool isError: !Camera.opening && Camera.errorMessage !== ""

    Rectangle {
        anchors.fill: parent
        color: Theme.withAlpha(Theme.surface, 0.94)
    }

    Column {
        anchors.centerIn: parent
        width: Math.min(440, root.width - 48)
        spacing: Style.spacingL

        Item {
            anchors.horizontalCenter: parent.horizontalCenter
            width: 132
            height: 132

            DMaterialShape {
                anchors.centerIn: parent
                width: 124
                height: 124
                shape: "cookie7"
                color: root.isError
                    ? Theme.withAlpha(Theme.errorContainer, 0.72)
                    : Theme.withAlpha(Style.primaryContainer, 0.56)
                rotation: Camera.opening ? 18 : 0

                Behavior on rotation {
                    enabled: !Style.reduceMotion
                    NumberAnimation { duration: 480; easing.type: Easing.OutCubic }
                }
            }

            DMaterialShape {
                anchors.centerIn: parent
                width: 82
                height: 82
                shape: "softBurst"
                color: root.isError
                    ? Theme.withAlpha(Theme.error, 0.22)
                    : Theme.withAlpha(Style.primary, 0.20)
            }

            DIcon {
                anchors.centerIn: parent
                name: root.isError ? "videocam_off" : (Camera.opening ? "photo_camera" : "camera")
                size: 40
                color: root.isError ? Theme.onErrorContainer : Style.onPrimaryContainer
            }
        }

        Column {
            width: parent.width
            spacing: Style.spacingXS

            StyledText {
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                text: Camera.opening ? "正在唤醒相机" : (root.isError ? "相机暂不可用" : "Dux 相机")
                color: Theme.surfaceText
                font.pixelSize: Style.fontSizeXXLarge
                font.weight: Style.fontWeightMedium
                wrapMode: Text.WordWrap
            }

            StyledText {
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                text: root.isError
                    ? Camera.errorMessage
                    : (Camera.opening
                        ? "Braun 正在连接 CAMSS 与 GPU ISP…"
                        : "等待连接 Braun 相机服务与 Iris 硬件编码器")
                color: Theme.surfaceVariantText
                font.pixelSize: Style.fontSizeMedium
                wrapMode: Text.WordWrap
            }
        }

        DLoadingIndicator {
            anchors.horizontalCenter: parent.horizontalCenter
            width: 40
            height: 40
            visible: Camera.opening
            running: Camera.opening
        }

        Row {
            anchors.horizontalCenter: parent.horizontalCenter
            spacing: Style.spacingS

            DButton {
                visible: root.isError
                text: "重试连接"
                iconName: "refresh"
                variant: "filled"
                buttonHeight: Style.buttonHeightM
                onClicked: root.retryRequested()
            }

            DButton {
                text: "打开图库"
                iconName: "photo_library"
                variant: root.isError ? "tonal" : "filled"
                buttonHeight: Style.buttonHeightM
                onClicked: root.openGalleryRequested()
            }
        }

        Row {
            anchors.horizontalCenter: parent.horizontalCenter
            spacing: Style.spacingS

            Repeater {
                model: ["GPU ISP", "Iris V4L2", "Dux 图库"]
                delegate: Rectangle {
                    id: capChip
                    required property string modelData
                    height: 24
                    width: capLbl.implicitWidth + 16
                    radius: 12
                    color: Theme.withAlpha(Style.surfaceContainerHigh, Theme.isLightMode ? 0.85 : 0.62)

                    StyledText {
                        id: capLbl
                        anchors.centerIn: parent
                        text: capChip.modelData
                        color: Theme.surfaceVariantText
                        font.pixelSize: Style.fontSizeXSmall
                    }
                }
            }
        }
    }
}
