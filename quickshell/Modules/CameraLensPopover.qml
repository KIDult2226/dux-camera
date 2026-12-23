pragma ComponentBehavior: Bound

import QtQuick
import qs.Common
import qs.Services
import qs.DCommon.Common
import qs.DCommon.Widgets

// L3 grouped-row lens selector popover anchored beneath the top-left lens pill.
Rectangle {
    id: root

    property bool open: false
    signal closeRequested
    signal cameraSelected(string id)

    visible: opacity > 0.01
    opacity: open ? 1 : 0
    scale: open ? 1.0 : 0.94
    transformOrigin: Item.TopLeft
    width: Math.min(312, parent ? parent.width - 28 : 312)
    height: sheetCol.implicitHeight + 28
    radius: Style.cornerRadiusXL
    color: Theme.withAlpha(Style.surfaceContainerLow, 0.94)

    Behavior on opacity {
        enabled: !Style.reduceMotion
        NumberAnimation { duration: 140; easing.type: Easing.OutCubic }
    }
    Behavior on scale {
        enabled: !Style.reduceMotion
        NumberAnimation {
            duration: 180
            easing.type: Easing.BezierSpline
            easing.bezierCurve: Style.expressiveCurves.expressiveFastSpatial
        }
    }

    ElevationShadow {
        anchors.fill: parent
        z: -1
        level: Style.elevationLevel3
        targetColor: root.color
        targetRadius: root.radius
        shadowEnabled: Style.elevationEnabled
    }

    // Absorb taps inside popover so background scrim does not dismiss it.
    TapHandler {}

    Column {
        id: sheetCol
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.margins: 14
        spacing: 8

        Item {
            width: parent.width
            height: 28

            StyledText {
                anchors.left: parent.left
                anchors.verticalCenter: parent.verticalCenter
                text: "选择镜头"
                color: Style.surfaceText
                font.pixelSize: Style.fontSizeMedium + 1
                font.weight: Style.fontWeightMedium
            }

            DIconButton {
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                buttonSize: 28
                iconSize: 16
                iconName: "close"
                iconColor: Style.onSurfaceVariant
                onClicked: root.closeRequested()
            }
        }

        Column {
            width: parent.width
            spacing: Theme.groupedListGap

            Repeater {
                model: Camera.cameras
                delegate: Rectangle {
                    id: lensRow
                    required property var modelData
                    required property int index
                    readonly property bool selected: Camera.cameraId === modelData.id
                    readonly property bool isFirst: index === 0
                    readonly property bool isLast: index === Camera.cameras.length - 1
                    width: sheetCol.width
                    height: 54
                    topLeftRadius: isFirst ? 16 : 4
                    topRightRadius: isFirst ? 16 : 4
                    bottomLeftRadius: isLast ? 16 : 4
                    bottomRightRadius: isLast ? 16 : 4
                    color: selected
                        ? Style.primary
                        : (itemHover.hovered ? Style.surfaceContainerHighest : Style.surfaceContainerHigh)

                    Behavior on color {
                        enabled: !Style.reduceMotion
                        ColorAnimation { duration: 110 }
                    }

                    HoverHandler {
                        id: itemHover
                        acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad | PointerDevice.Stylus
                    }

                    Row {
                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.verticalCenter: parent.verticalCenter
                        anchors.margins: 12
                        spacing: 10

                        Rectangle {
                            width: 34
                            height: 34
                            radius: 17
                            anchors.verticalCenter: parent.verticalCenter
                            color: lensRow.selected
                                ? Theme.withAlpha(Style.onPrimary, 0.16)
                                : Style.surfaceContainerHighest

                            DIcon {
                                anchors.centerIn: parent
                                name: lensRow.modelData.facing === "front" ? "person" : "photo_camera"
                                size: 18
                                color: lensRow.selected ? Style.onPrimary : Style.primary
                            }
                        }

                        Column {
                            anchors.verticalCenter: parent.verticalCenter
                            width: Math.max(80, parent.width - 78)
                            spacing: 1

                            StyledText {
                                width: parent.width
                                text: Camera.displayName(lensRow.modelData)
                                color: lensRow.selected ? Style.onPrimary : Style.surfaceText
                                font.pixelSize: Style.fontSizeSmall + 1
                                font.weight: Style.fontWeightMedium
                                elide: Text.ElideRight
                            }

                            StyledText {
                                width: parent.width
                                text: lensRow.modelData.facing === "front" ? "前置自拍" : (lensRow.modelData.role === "wide" ? "超广角取景" : "后置主摄")
                                color: lensRow.selected ? Theme.withAlpha(Style.onPrimary, 0.78) : Style.surfaceVariantText
                                font.pixelSize: Style.fontSizeXSmall
                                elide: Text.ElideRight
                            }
                        }

                        DIcon {
                            anchors.verticalCenter: parent.verticalCenter
                            visible: lensRow.selected
                            name: "check"
                            size: 18
                            color: Style.onPrimary
                        }
                    }

                    TapHandler {
                        enabled: !Camera.recording
                        onTapped: root.cameraSelected(lensRow.modelData.id)
                    }
                }
            }
        }

        StyledText {
            visible: Camera.sensorWidth > 0 && Camera.sensorHeight > 0
            text: "传感器 " + Camera.sensorWidth + "×" + Camera.sensorHeight + (Camera.lensAvailable ? " · AF 就绪" : " · 定焦")
            color: Style.surfaceVariantText
            font.family: Theme.defaultMonoFontFamily
            font.pixelSize: Style.fontSizeXSmall
            leftPadding: 4
            topPadding: 2
        }
    }
}
