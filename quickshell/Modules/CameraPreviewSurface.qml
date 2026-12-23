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

    // Map a tap in surface coordinates to normalized frame coordinates, and
    // back for the focus ring, so touch ROI and overlay geometry both follow
    // the cover/letterboxed previewFrame rather than the whole window.
    function normalizePoint(x, y) {
        const fx = (x - previewFrame.x) / Math.max(1, previewFrame.width);
        const fy = (y - previewFrame.y) / Math.max(1, previewFrame.height);
        return {
            "x": Math.max(0.0, Math.min(1.0, fx)),
            "y": Math.max(0.0, Math.min(1.0, fy))
        };
    }

    function framePoint(nx, ny) {
        return {
            "x": previewFrame.x + Math.max(0.0, Math.min(1.0, nx)) * previewFrame.width,
            "y": previewFrame.y + Math.max(0.0, Math.min(1.0, ny)) * previewFrame.height
        };
    }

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
            visible: Camera.streaming && Camera.faceRects.length > 0
            z: 5

            Repeater {
                model: Camera.faceRects
                Rectangle {
                    required property var modelData
                    x: modelData.x * faceOverlay.width
                    y: modelData.y * faceOverlay.height
                    width: modelData.w * faceOverlay.width
                    height: modelData.h * faceOverlay.height
                    visible: width > 4 && height > 4
                    radius: 8
                    color: Theme.withAlpha(Theme.primary, 0.08)
                    border.width: 2
                    border.color: Theme.primary
                    antialiasing: true
                }
            }
        }
    }
}
