import QtQuick
import QtQuick.Window
import qs.Common
import qs.Services
import qs.DCommon.Common
import DuxCamera 1.0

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
                Rectangle {
                    required property var modelData
                    x: modelData.x * faceOverlay.width
                    y: modelData.y * faceOverlay.height
                    width: modelData.w * faceOverlay.width
                    height: modelData.h * faceOverlay.height
                    radius: 8
                    color: "transparent"
                    border.width: 2
                    border.color: Theme.primary
                    opacity: 0.95
                }
            }
        }
    }
}
