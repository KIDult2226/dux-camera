pragma ComponentBehavior: Bound

import QtQuick
import qs.Common
import qs.Services
import qs.DCommon.Common
import qs.DCommon.Widgets

// L3 Unified Beauty & Filter drawer: two tabs (滤镜 | 美颜), zero 1px borders,
// docked beside the capture deck so the user sees live preview changes clearly.
Rectangle {
    id: root

    property bool open: false
    property string activeTab: "filter" // "filter" | "beauty"
    property var filterOptions: []
    property var stockFilterOptions: []

    signal closeRequested

    visible: opacity > 0.01
    opacity: open ? 1 : 0
    scale: open ? 1.0 : 0.95
    radius: Style.cornerRadiusXL
    color: Theme.withAlpha(Style.surfaceContainerLow, 0.93)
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
        level: Style.elevationLevel3
        targetColor: root.color
        targetRadius: root.radius
        shadowEnabled: Style.elevationEnabled
    }

    // Absorb taps so scrim click-outside doesn't close when adjusting sliders.
    TapHandler {}

    Column {
        id: drawerCol
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        anchors.margins: 16
        spacing: 12

        // Segmented header: tabs + close button
        Item {
            width: parent.width
            height: 36

            Rectangle {
                anchors.left: parent.left
                anchors.verticalCenter: parent.verticalCenter
                height: 34
                width: tabRow.implicitWidth + 6
                radius: 17
                color: Style.surfaceContainerHigh

                Row {
                    id: tabRow
                    anchors.centerIn: parent
                    spacing: 2

                    Repeater {
                        model: [
                            { "key": "filter", "label": "滤镜" },
                            { "key": "beauty", "label": "美颜" }
                        ]
                        delegate: Rectangle {
                            id: seg
                            required property var modelData
                            readonly property bool selected: root.activeTab === modelData.key
                            height: 28
                            width: 68
                            radius: 14
                            color: selected ? Style.primary : "transparent"

                            Behavior on color {
                                enabled: !Style.reduceMotion
                                ColorAnimation { duration: 120 }
                            }

                            StyledText {
                                anchors.centerIn: parent
                                text: seg.modelData.label
                                color: seg.selected ? Style.onPrimary : Style.onSurfaceVariant
                                font.pixelSize: Style.fontSizeSmall
                                font.weight: seg.selected ? Style.fontWeightMedium : Font.Normal
                            }

                            TapHandler {
                                onTapped: root.activeTab = seg.modelData.key
                            }
                        }
                    }
                }
            }

            DIconButton {
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                buttonSize: 30
                iconSize: 18
                iconName: "close"
                iconColor: Style.onSurfaceVariant
                onClicked: root.closeRequested()
            }
        }

        // Scrollable tab content
        DFlickable {
            width: parent.width
            height: Math.max(80, parent.height - 92)
            contentWidth: width
            contentHeight: root.activeTab === "filter" ? filterTab.implicitHeight + 8 : beautyTab.implicitHeight + 8
            clip: true
            fadeEdges: false

            // -------- TAB 1: Filters --------
            Column {
                id: filterTab
                width: parent.width
                visible: root.activeTab === "filter"
                spacing: 14

                Column {
                    width: parent.width
                    spacing: 8

                    StyledText {
                        text: "人像氛围"
                        color: Style.primary
                        font.pixelSize: Style.fontSizeXSmall + 1
                        font.weight: Style.fontWeightMedium
                    }

                    Row {
                        width: parent.width
                        spacing: 6

                        Repeater {
                            model: root.filterOptions
                            delegate: Rectangle {
                                id: moodChip
                                required property var modelData
                                readonly property bool selected: SettingsData.beautyFilter === modelData.key
                                readonly property real itemW: (filterTab.width - 12) / 3
                                width: itemW
                                height: 38
                                radius: 14
                                color: selected ? Style.primary : Style.surfaceContainerHigh

                                Behavior on color {
                                    enabled: !Style.reduceMotion
                                    ColorAnimation { duration: 110 }
                                }

                                StyledText {
                                    anchors.centerIn: parent
                                    text: moodChip.modelData.label
                                    color: moodChip.selected ? Style.onPrimary : Style.surfaceText
                                    font.pixelSize: Style.fontSizeSmall
                                    font.weight: moodChip.selected ? Style.fontWeightMedium : Font.Normal
                                }

                                TapHandler {
                                    onTapped: {
                                        SettingsData.beautyFilter = moodChip.modelData.key;
                                        SettingsData.save();
                                    }
                                }
                            }
                        }
                    }
                }

                Column {
                    width: parent.width
                    spacing: 8

                    StyledText {
                        text: "原厂 BST 色彩滤镜"
                        color: Style.primary
                        font.pixelSize: Style.fontSizeXSmall + 1
                        font.weight: Style.fontWeightMedium
                    }

                    Flow {
                        width: parent.width
                        spacing: 6

                        Repeater {
                            model: root.stockFilterOptions
                            delegate: Rectangle {
                                id: lutChip
                                required property var modelData
                                readonly property bool selected: SettingsData.stockFilter === modelData.value
                                height: 34
                                width: Math.max(58, lutTxt.implicitWidth + 22)
                                radius: 17
                                color: selected ? Style.primary : Style.surfaceContainerHigh

                                Behavior on color {
                                    enabled: !Style.reduceMotion
                                    ColorAnimation { duration: 110 }
                                }

                                StyledText {
                                    id: lutTxt
                                    anchors.centerIn: parent
                                    text: lutChip.modelData.label
                                    color: lutChip.selected ? Style.onPrimary : Style.surfaceText
                                    font.pixelSize: Style.fontSizeXSmall + 1
                                    font.weight: lutChip.selected ? Style.fontWeightMedium : Font.Normal
                                }

                                TapHandler {
                                    onTapped: {
                                        SettingsData.stockFilter = lutChip.modelData.value;
                                        SettingsData.save();
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // -------- TAB 2: Beauty --------
            Column {
                id: beautyTab
                width: parent.width
                visible: root.activeTab === "beauty"
                spacing: 10

                // Master beauty switch card
                Rectangle {
                    width: parent.width
                    height: 52
                    radius: 16
                    color: Style.surfaceContainerHigh

                    Row {
                        anchors.fill: parent
                        anchors.leftMargin: 14
                        anchors.rightMargin: 12

                        Column {
                            anchors.verticalCenter: parent.verticalCenter
                            width: Math.max(60, parent.width - 64)
                            spacing: 1
                            StyledText {
                                text: "实时美颜"
                                color: Style.surfaceText
                                font.pixelSize: Style.fontSizeSmall + 1
                                font.weight: Style.fontWeightMedium
                            }
                            StyledText {
                                text: "皮肤蒙版与边缘保护"
                                color: Style.surfaceVariantText
                                font.pixelSize: Style.fontSizeXSmall
                            }
                        }

                        DToggle {
                            anchors.verticalCenter: parent.verticalCenter
                            hideText: true
                            checked: SettingsData.beautyEnabled
                            onToggled: value => {
                                SettingsData.beautyEnabled = value;
                                SettingsData.save();
                            }
                        }
                    }
                }

                // Original-frame comparison: bypass beauty, denoise, bokeh and stock filter
                Rectangle {
                    width: parent.width
                    height: 52
                    radius: 16
                    color: Style.surfaceContainerHigh

                    Row {
                        anchors.fill: parent
                        anchors.leftMargin: 14
                        anchors.rightMargin: 12

                        Column {
                            anchors.verticalCenter: parent.verticalCenter
                            width: Math.max(60, parent.width - 64)
                            spacing: 1
                            StyledText {
                                text: "原图对照"
                                color: Style.surfaceText
                                font.pixelSize: Style.fontSizeSmall + 1
                                font.weight: Style.fontWeightMedium
                            }
                            StyledText {
                                text: "同时停用美颜、降噪、虚化与滤镜"
                                color: Style.surfaceVariantText
                                font.pixelSize: Style.fontSizeXSmall
                            }
                        }

                        DToggle {
                            anchors.verticalCenter: parent.verticalCenter
                            hideText: true
                            checked: Camera.compareOriginal
                            onToggled: value => {
                                Camera.compareOriginal = value;
                            }
                        }
                    }
                }

                // Sliders card
                Rectangle {
                    width: parent.width
                    height: slidersInner.implicitHeight + 24
                    radius: 16
                    color: Style.surfaceContainerHigh
                    opacity: SettingsData.beautyEnabled ? 1.0 : 0.45

                    Column {
                        id: slidersInner
                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.top: parent.top
                        anchors.margins: 12
                        spacing: 8

                        // Smooth
                        Item {
                            width: parent.width
                            height: 20
                            StyledText { anchors.left: parent.left; anchors.verticalCenter: parent.verticalCenter; text: "磨皮"; color: Style.surfaceText; font.pixelSize: Style.fontSizeSmall }
                            StyledText {
                                anchors.right: parent.right
                                anchors.verticalCenter: parent.verticalCenter
                                text: SettingsData.beautySmooth + "%"
                                color: Style.primary
                                font.family: Theme.defaultMonoFontFamily
                                font.pixelSize: Style.fontSizeSmall
                            }
                        }
                        DSlider {
                            id: smoothSlider
                            width: parent.width
                            enabled: SettingsData.beautyEnabled
                            minimum: 0
                            maximum: 100
                            showValue: false
                            onSliderValueChanged: newValue => {
                                SettingsData.beautySmooth = newValue;
                                SettingsData.save();
                            }
                        }
                        Binding { target: smoothSlider; property: "value"; value: SettingsData.beautySmooth; restoreMode: Binding.RestoreNone }

                        // Whiten
                        Item {
                            width: parent.width
                            height: 20
                            StyledText { anchors.left: parent.left; anchors.verticalCenter: parent.verticalCenter; text: "美白"; color: Style.surfaceText; font.pixelSize: Style.fontSizeSmall }
                            StyledText {
                                anchors.right: parent.right
                                anchors.verticalCenter: parent.verticalCenter
                                text: SettingsData.beautyWhiten + "%"
                                color: Style.primary
                                font.family: Theme.defaultMonoFontFamily
                                font.pixelSize: Style.fontSizeSmall
                            }
                        }
                        DSlider {
                            id: whitenSlider
                            width: parent.width
                            enabled: SettingsData.beautyEnabled
                            minimum: 0
                            maximum: 100
                            showValue: false
                            onSliderValueChanged: newValue => {
                                SettingsData.beautyWhiten = newValue;
                                SettingsData.save();
                            }
                        }
                        Binding { target: whitenSlider; property: "value"; value: SettingsData.beautyWhiten; restoreMode: Binding.RestoreNone }

                        // Rosy
                        Item {
                            width: parent.width
                            height: 20
                            StyledText { anchors.left: parent.left; anchors.verticalCenter: parent.verticalCenter; text: "红润"; color: Style.surfaceText; font.pixelSize: Style.fontSizeSmall }
                            StyledText {
                                anchors.right: parent.right
                                anchors.verticalCenter: parent.verticalCenter
                                text: SettingsData.beautyRosy + "%"
                                color: Style.primary
                                font.family: Theme.defaultMonoFontFamily
                                font.pixelSize: Style.fontSizeSmall
                            }
                        }
                        DSlider {
                            id: rosySlider
                            width: parent.width
                            enabled: SettingsData.beautyEnabled
                            minimum: 0
                            maximum: 100
                            showValue: false
                            onSliderValueChanged: newValue => {
                                SettingsData.beautyRosy = newValue;
                                SettingsData.save();
                            }
                        }
                        Binding { target: rosySlider; property: "value"; value: SettingsData.beautyRosy; restoreMode: Binding.RestoreNone }
                    }
                }

                // Bokeh toggle row
                Rectangle {
                    width: parent.width
                    height: 52
                    radius: 16
                    color: Style.surfaceContainerHigh

                    Row {
                        anchors.fill: parent
                        anchors.leftMargin: 14
                        anchors.rightMargin: 12

                        Column {
                            anchors.verticalCenter: parent.verticalCenter
                            width: Math.max(60, parent.width - 64)
                            spacing: 1
                            StyledText {
                                text: "单摄背景虚化"
                                color: Style.surfaceText
                                font.pixelSize: Style.fontSizeSmall + 1
                                font.weight: Style.fontWeightMedium
                            }
                            StyledText {
                                text: "人像与录像模式生效"
                                color: Style.surfaceVariantText
                                font.pixelSize: Style.fontSizeXSmall
                            }
                        }

                        DToggle {
                            anchors.verticalCenter: parent.verticalCenter
                            hideText: true
                            checked: SettingsData.stockBokeh
                            onToggled: value => {
                                SettingsData.stockBokeh = value;
                                SettingsData.save();
                            }
                        }
                    }
                }
            }
        }

        // Bottom actions
        Row {
            width: parent.width
            spacing: 8

            DButton {
                width: (parent.width - 8) / 2
                text: "重置"
                iconName: "refresh"
                variant: "tonal"
                buttonHeight: Style.buttonHeightXS + 4
                onClicked: SettingsData.resetToDefault([
                    "beautyEnabled", "beautySmooth", "beautyWhiten",
                    "beautyRosy", "beautyFilter", "stockFilter", "stockBokeh"
                ])
            }

            DButton {
                width: (parent.width - 8) / 2
                text: "完成"
                variant: "filled"
                buttonHeight: Style.buttonHeightXS + 4
                onClicked: root.closeRequested()
            }
        }
    }
}
