pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Window
import qs.Common
import qs.Services
import qs.DCommon.Common
import DuxCamera 1.0

// L0 Viewfinder surface. Preserves the zero-copy CameraPreview SHM pipeline
// untouched while rendering lightweight corner-bracket face tracking reticles.
Item {
    id: root

    property Item previewItem: preview
    property real frameAspect: {
        if (Camera.previewWidth > 0 && Camera.previewHeight > 0)
            return Camera.previewWidth / Camera.previewHeight;
        return 4.0 / 3.0;
    }
    property bool cover: true
    clip: true
    visible: Camera.framePath !== ""

    Item {
        id: stage
        anchors.fill: parent
        clip: true

        Item {
            id: previewFrame
            readonly property real viewportAspect: stage.width / Math.max(1, stage.height)
            width: root.cover && root.frameAspect > viewportAspect ? stage.height * root.frameAspect : (root.cover ? stage.width : Math.min(stage.width, stage.height * root.frameAspect))
            height: root.cover && root.frameAspect < viewportAspect ? stage.width / root.frameAspect : (root.cover ? stage.height : width / root.frameAspect)
            x: (stage.width - width) / 2
            y: (stage.height - height) / 2

            CameraPreview {
                id: preview
                anchors.fill: parent
                shmPath: Camera.framePath
                frameSeq: Camera.frameSeq
            }
        }

        // Refined viewfinder corner brackets for detected faces (lightweight, zero shader cost).
        Item {
            id: faceOverlay
            x: previewFrame.x
            y: previewFrame.y
            width: previewFrame.width
            height: previewFrame.height
            clip: true
            visible: Camera.faceRects.length > 0
            z: 5

            Repeater {
                model: Camera.faceRects
                delegate: Item {
                    id: faceBox
                    required property var modelData
                    readonly property real tick: Math.max(10, Math.min(22, Math.min(width, height) * 0.22))
                    readonly property color tickColor: Qt.rgba(1, 1, 1, 0.88)
                    x: modelData.x * faceOverlay.width
                    y: modelData.y * faceOverlay.height
                    width: modelData.w * faceOverlay.width
                    height: modelData.h * faceOverlay.height

                    // Subtle translucent inner stroke
                    Rectangle {
                        anchors.fill: parent
                        radius: 6
                        color: "transparent"
                        border.width: 1
                        border.color: Qt.rgba(1, 1, 1, 0.16)
                    }

                    // Four precision corner ticks
                    Rectangle { x: 0; y: 0; width: faceBox.tick; height: 2; radius: 1; color: faceBox.tickColor }
                    Rectangle { x: 0; y: 0; width: 2; height: faceBox.tick; radius: 1; color: faceBox.tickColor }
                    Rectangle { anchors.right: parent.right; y: 0; width: faceBox.tick; height: 2; radius: 1; color: faceBox.tickColor }
                    Rectangle { anchors.right: parent.right; y: 0; width: 2; height: faceBox.tick; radius: 1; color: faceBox.tickColor }
                    Rectangle { x: 0; anchors.bottom: parent.bottom; width: faceBox.tick; height: 2; radius: 1; color: faceBox.tickColor }
                    Rectangle { x: 0; anchors.bottom: parent.bottom; width: 2; height: faceBox.tick; radius: 1; color: faceBox.tickColor }
                    Rectangle { anchors.right: parent.right; anchors.bottom: parent.bottom; width: faceBox.tick; height: 2; radius: 1; color: faceBox.tickColor }
                    Rectangle { anchors.right: parent.right; anchors.bottom: parent.bottom; width: 2; height: faceBox.tick; radius: 1; color: faceBox.tickColor }
                }
            }
        }
    }
}
