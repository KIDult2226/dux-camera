pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import qs.Common
import qs.Services
import qs.DCommon.Common
import qs.DCommon.Widgets

// L3 DMS Settings-styled modal sheet: grouped borderless tonal cards, proper DButton
// semantics (fixes old primary-background / surfaceText contrast bug), clean diagnostics.
Rectangle {
    id: root

    property bool open: false
    signal closeRequested

    visible: opacity > 0.01
    opacity: open ? 1 : 0
    scale: open ? 1.0 : 0.95
    width: Math.min(560, parent ? parent.width - 32 : 560)
    height: Math.min(620, parent ? parent.height - 56 : 620)
    radius: Style.cornerRadiusXXL
    color: Theme.withAlpha(Style.surfaceContainerLow, 0.96)
    clip: true

    Behavior on opacity {
        enabled: !Style.reduceMotion
        NumberAnimation { duration: 150; easing.type: Easing.OutCubic }
    }
    Behavior on scale {
        enabled: !Style.reduceMotion
        NumberAnimation {
            duration: 190
            easing.type: Easing.BezierSpline
            easing.bezierCurve: Style.expressiveCurves.expressiveFastSpatial
        }
    }

    ElevationShadow {
        anchors.fill: parent
        z: -1
        level: Style.elevationLevel4
        targetColor: root.color
        targetRadius: root.radius
        shadowEnabled: Style.elevationEnabled
    }

    // Absorb taps inside modal card so scrim click-outside does not dismiss.
    TapHandler {}

    Column {
        anchors.fill: parent
        anchors.margins: Style.spacingL
        spacing: Style.spacingM

        // Modal header
        Item {
            width: parent.width
            height: 38

            StyledText {
                anchors.left: parent.left
                anchors.verticalCenter: parent.verticalCenter
                text: "相机设置"
                color: Style.surfaceText
                font.pixelSize: Style.fontSizeXLarge
                font.weight: Style.fontWeightMedium
            }

            DIconButton {
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                buttonSize: 34
                iconSize: 20
                iconName: "close"
                iconColor: Style.onSurfaceVariant
                onClicked: root.closeRequested()
            }
        }

        DFlickable {
            width: parent.width
            height: parent.height - 38 - Style.spacingM
            contentWidth: width
            contentHeight: contentCol.implicitHeight + Style.spacingL
            clip: true
            fadeEdges: false

            Column {
                id: contentCol
                width: parent.width
                spacing: Style.spacingL

                // -------- Section: 外观与取景 --------
                Column {
                    width: parent.width
                    spacing: Theme.groupedListGap

                    StyledText {
                        text: "外观与取景"
                        color: Style.primary
                        font.pixelSize: Style.fontSizeSmall
                        font.weight: Style.fontWeightMedium
                        bottomPadding: 5
                    }

                    // Theme mode
                    Rectangle {
                        width: contentCol.width
                        height: 60
                        topLeftRadius: 20; topRightRadius: 20; bottomLeftRadius: 4; bottomRightRadius: 4
                        color: Style.surfaceContainerHigh

                        Row {
                            anchors.fill: parent
                            anchors.leftMargin: 16
                            anchors.rightMargin: 12
                            spacing: 8

                            StyledText {
                                anchors.verticalCenter: parent.verticalCenter
                                width: Math.max(60, parent.width - themeRow.implicitWidth - 16)
                                text: "界面主题"
                                color: Style.surfaceText
                                font.pixelSize: Style.fontSizeMedium
                            }

                            Row {
                                id: themeRow
                                anchors.verticalCenter: parent.verticalCenter
                                spacing: 4
                                Repeater {
                                    model: [
                                        { "key": "auto", "label": "跟随壁纸" },
                                        { "key": "light", "label": "浅色" },
                                        { "key": "dark", "label": "深色" }
                                    ]
                                    delegate: DButton {
                                        required property var modelData
                                        text: modelData.label
                                        variant: SettingsData.themeMode === modelData.key ? "filled" : "tonal"
                                        buttonHeight: 30
                                        minimumWidth: 0
                                        horizontalPadding: 12
                                        onClicked: {
                                            SettingsData.themeMode = modelData.key;
                                            SettingsData.save();
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // Glass opacity
                    Rectangle {
                        width: contentCol.width
                        height: 76
                        topLeftRadius: 4; topRightRadius: 4; bottomLeftRadius: 4; bottomRightRadius: 4
                        color: Style.surfaceContainerHigh

                        Column {
                            anchors.fill: parent
                            anchors.leftMargin: 16
                            anchors.rightMargin: 16
                            anchors.topMargin: 12
                            spacing: 6

                            Item {
                                width: parent.width
                                height: 22
                                StyledText { anchors.left: parent.left; anchors.verticalCenter: parent.verticalCenter; text: "浮层玻璃不透明度"; color: Style.surfaceText; font.pixelSize: Style.fontSizeMedium }
                                StyledText {
                                    anchors.right: parent.right
                                    anchors.verticalCenter: parent.verticalCenter
                                    text: Math.round(SettingsData.windowTransparency * 100) + "%"
                                    color: Style.primary
                                    font.family: Theme.defaultMonoFontFamily
                                    font.pixelSize: Style.fontSizeMedium
                                }
                            }
                            DSlider {
                                id: transSlider
                                width: parent.width
                                minimum: 55
                                maximum: 100
                                step: 5
                                showValue: false
                                onSliderValueChanged: newValue => {
                                    SettingsData.windowTransparency = newValue / 100.0;
                                    SettingsData.save();
                                }
                            }
                            Binding {
                                target: transSlider
                                property: "value"
                                value: Math.round(SettingsData.windowTransparency * 100)
                                restoreMode: Binding.RestoreNone
                            }
                        }
                    }

                    // Rule of thirds grid
                    Rectangle {
                        width: contentCol.width
                        height: 60
                        topLeftRadius: 4; topRightRadius: 4; bottomLeftRadius: 4; bottomRightRadius: 4
                        color: Style.surfaceContainerHigh

                        Row {
                            anchors.fill: parent
                            anchors.leftMargin: 16
                            anchors.rightMargin: 12

                            Column {
                                anchors.verticalCenter: parent.verticalCenter
                                width: Math.max(80, parent.width - 64)
                                spacing: 1
                                StyledText { text: "构图九宫格"; color: Style.surfaceText; font.pixelSize: Style.fontSizeMedium }
                                StyledText { text: "取景器三分线辅助构图 (G)"; color: Style.surfaceVariantText; font.pixelSize: Style.fontSizeXSmall }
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
                    }

                    // Front camera mirroring
                    Rectangle {
                        width: contentCol.width
                        height: 60
                        topLeftRadius: 4; topRightRadius: 4; bottomLeftRadius: 20; bottomRightRadius: 20
                        color: Style.surfaceContainerHigh

                        Row {
                            anchors.fill: parent
                            anchors.leftMargin: 16
                            anchors.rightMargin: 12

                            Column {
                                anchors.verticalCenter: parent.verticalCenter
                                width: Math.max(80, parent.width - 64)
                                spacing: 1
                                StyledText { text: "前置镜像"; color: Style.surfaceText; font.pixelSize: Style.fontSizeMedium }
                                StyledText { text: "前置预览/录像/照片水平镜像 (Braun 原生约定)"; color: Style.surfaceVariantText; font.pixelSize: Style.fontSizeXSmall }
                            }
                            DToggle {
                                anchors.verticalCenter: parent.verticalCenter
                                hideText: true
                                checked: SettingsData.mirrorFront
                                onToggled: value => {
                                    SettingsData.mirrorFront = value;
                                    SettingsData.save();
                                    Camera.applyMirrorFront();
                                }
                            }
                        }
                    }
                }

                // -------- Section: 录像与编码 --------
                Column {
                    width: parent.width
                    spacing: Theme.groupedListGap

                    StyledText {
                        text: "录像与硬件编码"
                        color: Style.primary
                        font.pixelSize: Style.fontSizeSmall
                        font.weight: Style.fontWeightMedium
                        bottomPadding: 5
                    }

                    Rectangle {
                        width: contentCol.width
                        height: 64
                        topLeftRadius: 20; topRightRadius: 20; bottomLeftRadius: 4; bottomRightRadius: 4
                        color: Style.surfaceContainerHigh

                        Row {
                            anchors.fill: parent
                            anchors.leftMargin: 16
                            anchors.rightMargin: 12

                            Column {
                                anchors.verticalCenter: parent.verticalCenter
                                width: Math.max(80, parent.width - codecRow.implicitWidth - 16)
                                spacing: 1
                                StyledText { text: "视频编码格式"; color: Style.surfaceText; font.pixelSize: Style.fontSizeMedium }
                                StyledText { text: "Iris V4L2 硬件编码 /dev/video16"; color: Style.surfaceVariantText; font.pixelSize: Style.fontSizeXSmall }
                            }

                            Row {
                                id: codecRow
                                anchors.verticalCenter: parent.verticalCenter
                                spacing: 4
                                Repeater {
                                    model: [
                                        { "key": "h264", "label": "H.264" },
                                        { "key": "hevc", "label": "HEVC" }
                                    ]
                                    delegate: DButton {
                                        required property var modelData
                                        text: modelData.label
                                        variant: SettingsData.videoCodec === modelData.key ? "filled" : "tonal"
                                        buttonHeight: 30
                                        minimumWidth: 64
                                        horizontalPadding: 12
                                        enabled: !Camera.recording
                                        onClicked: {
                                            SettingsData.videoCodec = modelData.key;
                                            SettingsData.save();
                                        }
                                    }
                                }
                            }
                        }
                    }

                    Rectangle {
                        width: contentCol.width
                        height: 62
                        topLeftRadius: 4; topRightRadius: 4; bottomLeftRadius: 20; bottomRightRadius: 20
                        color: Style.surfaceContainerHigh

                        Row {
                            anchors.fill: parent
                            anchors.leftMargin: 16
                            anchors.rightMargin: 12

                            Column {
                                anchors.verticalCenter: parent.verticalCenter
                                width: Math.max(80, parent.width - 64)
                                spacing: 1
                                StyledText { text: "录制立体声音频"; color: Style.surfaceText; font.pixelSize: Style.fontSizeMedium }
                                StyledText { text: "48 kHz · AAC-LC 128 kbps 直写 MP4"; color: Style.surfaceVariantText; font.pixelSize: Style.fontSizeXSmall }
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
                    }
                }

                // -------- Section: 存储与图库联动 --------
                Column {
                    width: parent.width
                    spacing: Theme.groupedListGap

                    StyledText {
                        text: "存储与图库联动"
                        color: Style.primary
                        font.pixelSize: Style.fontSizeSmall
                        font.weight: Style.fontWeightMedium
                        bottomPadding: 5
                    }

                    Rectangle {
                        width: contentCol.width
                        height: storageCol.implicitHeight + 28
                        radius: 20
                        color: Style.surfaceContainerHigh

                        Column {
                            id: storageCol
                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.top: parent.top
                            anchors.margins: 14
                            spacing: 10

                            StyledText {
                                width: parent.width
                                text: "照片保存至 ~/Pictures/DuxCamera，录像保存至 ~/Videos/DuxCamera；拍摄完成后自动通知 Dux 图库刷新。"
                                color: Style.surfaceVariantText
                                font.pixelSize: Style.fontSizeSmall
                                wrapMode: Text.WordWrap
                            }

                            Row {
                                spacing: 8
                                DButton {
                                    text: "打开 Dux 图库"
                                    iconName: "photo_library"
                                    variant: "tonal"
                                    buttonHeight: Style.buttonHeightS
                                    onClicked: Camera.openGallery()
                                }
                                DButton {
                                    text: "重扫图库"
                                    iconName: "refresh"
                                    variant: "outlined"
                                    buttonHeight: Style.buttonHeightS
                                    onClicked: Quickshell.execDetached(["dgallery", "ipc", "library.scan"])
                                }
                            }
                        }
                    }
                }

                // -------- Section: 算法与诊断 --------
                Column {
                    width: parent.width
                    spacing: Theme.groupedListGap

                    StyledText {
                        text: "算法与状态诊断"
                        color: Style.primary
                        font.pixelSize: Style.fontSizeSmall
                        font.weight: Style.fontWeightMedium
                        bottomPadding: 5
                    }

                    Rectangle {
                        width: contentCol.width
                        height: diagCol.implicitHeight + 28
                        radius: 20
                        color: Style.surfaceContainerHigh

                        Column {
                            id: diagCol
                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.top: parent.top
                            anchors.margins: 14
                            spacing: 8

                            Repeater {
                                model: [
                                    {
                                        "k": "原厂算法库",
                                        "v": Camera.algoStatus?.stock_libraries?.note || Camera.algoStatus?.stock_libraries?.reason || "未装载"
                                    },
                                    {
                                        "k": "ArcSoft HDRD",
                                        "v": Camera.hdrError !== "" ? Camera.hdrError : (Camera.hdrEngine !== "" ? ("分数 " + Camera.hdrScore.toFixed(3) + " / 类别 " + Camera.hdrClass + " · Y " + Camera.hdrYMean.toFixed(1)) : "尚未检测")
                                    },
                                    {
                                        "k": "BST 场景",
                                        "v": Camera.sceneError !== "" ? Camera.sceneError : (Camera.sceneBusy ? "检测中…" : Camera.sceneLabel)
                                    },
                                    {
                                        "k": "BST 效果",
                                        "v": Camera.algoStatus?.bst?.available ? (Camera.algoStatus.bst.note || "滤镜/虚化已接线") : (Camera.algoStatus?.bst?.note || "待检测")
                                    }
                                ]
                                delegate: Row {
                                    required property var modelData
                                    width: diagCol.width
                                    spacing: 12

                                    StyledText {
                                        width: 100
                                        text: modelData.k
                                        color: Style.surfaceVariantText
                                        font.pixelSize: Style.fontSizeSmall
                                    }
                                    StyledText {
                                        width: Math.max(80, parent.width - 112)
                                        text: modelData.v
                                        color: Style.surfaceText
                                        font.pixelSize: Style.fontSizeSmall
                                        wrapMode: Text.WordWrap
                                    }
                                }
                            }

                            DButton {
                                visible: Camera.ready
                                text: Camera.hdrBusy ? "检测中…" : "检测 HDR 场景"
                                iconName: "hdr_on"
                                variant: "filled"
                                enabled: !Camera.hdrBusy
                                buttonHeight: Style.buttonHeightS
                                onClicked: Camera.detectHdr()
                            }
                        }
                    }
                }
            }
        }
    }
}
