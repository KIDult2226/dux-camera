pragma ComponentBehavior: Bound

import QtQuick
import qs.Common
import qs.Services
import qs.DCommon.Common
import qs.DCommon.Widgets

// L2 Leica/Pixel-style Pro parameter strip: compact readout chips with ONE
// active slider revealed at a time so >75% of the viewfinder stays unobstructed.
Item {
    id: root

    property bool active: false
    property string activeParam: "" // "" | "ev" | "shutter" | "iso" | "wb"

    visible: opacity > 0.01
    opacity: active ? 1 : 0
    height: stripCol.implicitHeight
    width: Math.min(parent ? parent.width - 32 : 520, 520)

    Behavior on opacity {
        enabled: !Style.reduceMotion
        NumberAnimation { duration: 150; easing.type: Easing.OutCubic }
    }

    onActiveChanged: {
        if (!active)
            activeParam = "";
    }

    function toggleParam(key) {
        activeParam = (activeParam === key) ? "" : key;
    }

    function evLabel() {
        return (Camera.proEv >= 0 ? "+" : "") + Camera.proEv.toFixed(1);
    }

    Column {
        id: stripCol
        width: parent.width
        spacing: 8

        // Active single-parameter slider card (expanded only when a chip is selected).
        Rectangle {
            id: sliderCard
            anchors.horizontalCenter: parent.horizontalCenter
            width: Math.min(parent.width, 420)
            height: sliderInner.implicitHeight + 20
            radius: Style.cornerRadiusXL
            color: Theme.withAlpha(Style.surfaceContainerLow, 0.90)
            visible: opacity > 0.01
            opacity: root.activeParam !== "" ? 1 : 0

            Behavior on opacity {
                enabled: !Style.reduceMotion
                NumberAnimation { duration: 120; easing.type: Easing.OutCubic }
            }

            Column {
                id: sliderInner
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                anchors.margins: 14
                spacing: 6

                Item {
                    width: parent.width
                    height: 24

                    StyledText {
                        anchors.left: parent.left
                        anchors.verticalCenter: parent.verticalCenter
                        text: {
                            switch (root.activeParam) {
                            case "ev": return "曝光补偿 EV";
                            case "shutter": return "快门速度";
                            case "iso": return "感光增益 ISO";
                            case "wb": return "色温白平衡";
                            default: return "";
                            }
                        }
                        color: Theme.surfaceText
                        font.pixelSize: Style.fontSizeSmall
                        font.weight: Style.fontWeightMedium
                    }

                    DButton {
                        visible: root.activeParam === "wb"
                        anchors.right: parent.right
                        anchors.verticalCenter: parent.verticalCenter
                        text: Camera.proWbAuto ? "自动" : "手动"
                        variant: Camera.proWbAuto ? "filled" : "tonal"
                        buttonHeight: 24
                        minimumWidth: 52
                        horizontalPadding: 10
                        onClicked: {
                            Camera.proWbAuto = !Camera.proWbAuto;
                            Camera.sendControls();
                        }
                    }

                    StyledText {
                        visible: root.activeParam !== "wb"
                        anchors.right: parent.right
                        anchors.verticalCenter: parent.verticalCenter
                        text: {
                            switch (root.activeParam) {
                            case "ev": return root.evLabel();
                            case "shutter": return Camera.proExposureMs.toFixed(0) + " ms";
                            case "iso": return Camera.proGain.toFixed(1) + "x";
                            default: return "";
                            }
                        }
                        color: Style.primary
                        font.family: Theme.defaultMonoFontFamily
                        font.pixelSize: Style.fontSizeSmall
                        font.weight: Style.fontWeightMedium
                    }
                }

                // EV slider
                Item {
                    width: parent.width
                    height: 30
                    visible: root.activeParam === "ev"
                    DSlider {
                        id: evSlider
                        anchors.fill: parent
                        minimum: -20
                        maximum: 20
                        step: 5
                        showValue: false
                        onSliderValueChanged: newValue => {
                            Camera.proEv = newValue / 10.0;
                            if (!Camera.proManual)
                                Camera.sendControls();
                        }
                    }
                    Binding { target: evSlider; property: "value"; value: Math.round(Camera.proEv * 10); restoreMode: Binding.RestoreNone }
                }

                // Shutter slider
                Item {
                    width: parent.width
                    height: 30
                    visible: root.activeParam === "shutter"
                    DSlider {
                        id: shutterSlider
                        anchors.fill: parent
                        minimum: 1
                        maximum: 32
                        step: 1
                        showValue: false
                        onSliderValueChanged: newValue => {
                            Camera.proExposureMs = newValue;
                            Camera.sendControls();
                        }
                    }
                    Binding { target: shutterSlider; property: "value"; value: Math.round(Camera.proExposureMs); restoreMode: Binding.RestoreNone }
                }

                // ISO / Gain slider
                Item {
                    width: parent.width
                    height: 30
                    visible: root.activeParam === "iso"
                    DSlider {
                        id: gainSlider
                        anchors.fill: parent
                        minimum: 10
                        maximum: 155
                        step: 5
                        showValue: false
                        onSliderValueChanged: newValue => {
                            Camera.proGain = newValue / 10.0;
                            Camera.sendControls();
                        }
                    }
                    Binding { target: gainSlider; property: "value"; value: Math.round(Camera.proGain * 10); restoreMode: Binding.RestoreNone }
                }

                // White balance slider
                Item {
                    width: parent.width
                    height: 30
                    visible: root.activeParam === "wb"
                    DSlider {
                        id: wbSlider
                        anchors.fill: parent
                        enabled: !Camera.proWbAuto
                        minimum: 2500
                        maximum: 8000
                        step: 100
                        showValue: false
                        onSliderValueChanged: newValue => {
                            Camera.proWbCt = newValue;
                            Camera.sendControls();
                        }
                    }
                    Binding { target: wbSlider; property: "value"; value: Math.round(Camera.proWbCt); restoreMode: Binding.RestoreNone }
                }
            }
        }

        // Compact readout chip bar
        Rectangle {
            anchors.horizontalCenter: parent.horizontalCenter
            height: 46
            width: Math.min(parent.width, chipRow.implicitWidth + 14)
            radius: 23
            color: Theme.withAlpha(Style.surfaceContainerHigh, 0.78)

            Row {
                id: chipRow
                anchors.centerIn: parent
                spacing: 4

                // AE / M toggle chip
                Rectangle {
                    anchors.verticalCenter: parent.verticalCenter
                    height: 34
                    width: modeTxt.implicitWidth + 20
                    radius: 17
                    color: Camera.proManual ? Style.primary : Theme.withAlpha(Style.surfaceContainerHighest, 0.75)

                    Behavior on color {
                        enabled: !Style.reduceMotion
                        ColorAnimation { duration: 120 }
                    }

                    StyledText {
                        id: modeTxt
                        anchors.centerIn: parent
                        text: Camera.proManual ? "M" : "AE"
                        color: Camera.proManual ? Style.onPrimary : Theme.surfaceText
                        font.family: Theme.defaultMonoFontFamily
                        font.pixelSize: Style.fontSizeSmall
                        font.weight: Style.fontWeightMedium
                    }

                    TapHandler {
                        onTapped: {
                            Camera.proManual = !Camera.proManual;
                            if (!Camera.proManual && (root.activeParam === "shutter" || root.activeParam === "iso"))
                                root.activeParam = "ev";
                            Camera.sendControls();
                        }
                    }
                }

                Repeater {
                    model: [
                        { "key": "ev", "label": "EV", "val": root.evLabel(), "shown": true },
                        { "key": "shutter", "label": "S", "val": Camera.proExposureMs.toFixed(0) + "ms", "shown": Camera.proManual },
                        { "key": "iso", "label": "ISO", "val": Camera.proGain.toFixed(1) + "x", "shown": Camera.proManual },
                        { "key": "wb", "label": "WB", "val": Camera.proWbAuto ? "自动" : (Camera.proWbCt.toFixed(0) + "K"), "shown": true }
                    ]
                    delegate: Rectangle {
                        id: chip
                        required property var modelData
                        readonly property bool selected: root.activeParam === modelData.key
                        visible: modelData.shown
                        anchors.verticalCenter: parent.verticalCenter
                        height: 34
                        width: inner.implicitWidth + 18
                        radius: 17
                        color: selected ? Theme.withAlpha(Style.primary, 0.24) : "transparent"

                        Behavior on color {
                            enabled: !Style.reduceMotion
                            ColorAnimation { duration: 120 }
                        }

                        Row {
                            id: inner
                            anchors.centerIn: parent
                            spacing: 4

                            StyledText {
                                anchors.verticalCenter: parent.verticalCenter
                                text: chip.modelData.label
                                color: chip.selected ? Style.primary : Theme.surfaceVariantText
                                font.pixelSize: Style.fontSizeXSmall
                                font.weight: Style.fontWeightMedium
                            }

                            StyledText {
                                anchors.verticalCenter: parent.verticalCenter
                                text: chip.modelData.val
                                color: chip.selected ? Style.primary : Theme.surfaceText
                                font.family: Theme.defaultMonoFontFamily
                                font.pixelSize: Style.fontSizeXSmall + 1
                                font.weight: Style.fontWeightMedium
                            }
                        }

                        TapHandler {
                            onTapped: root.toggleParam(chip.modelData.key)
                        }
                    }
                }
            }
        }
    }
}
