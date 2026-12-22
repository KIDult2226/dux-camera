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
    readonly property bool beautyActive: SettingsData.beautyEnabled &&
        (SettingsData.beautySmooth > 0 || SettingsData.beautyWhiten > 0 ||
         SettingsData.beautyRosy > 0 || SettingsData.beautyFilter !== "natural")

    function beautyVector() {
        return Qt.vector4d(
            SettingsData.beautySmooth / 100.0,
            SettingsData.beautyWhiten / 100.0,
            SettingsData.beautyRosy / 100.0,
            SettingsData.beautyEnabled ? 1.0 : 0.0
        );
    }
    function lookVector() {
        let warmth = 0.18;
        let mode = 0;
        if (SettingsData.beautyFilter === "warm") {
            warmth = 0.6;
            mode = 1;
        } else if (SettingsData.beautyFilter === "zrdy") {
            warmth = 0.25;
            mode = 2;
        }
        return Qt.vector4d(warmth, 0.0, 1.02, mode);
    }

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
    }

    ShaderEffectSource {
        id: sourceTexture
        sourceItem: root.beautyActive ? previewFrame : null
        live: root.beautyActive
        hideSource: root.beautyActive
        recursive: false
        smooth: true
        sourceRect: Qt.rect(0, 0, previewFrame.width, previewFrame.height)
        textureSize: Qt.size(Math.max(1, Math.min(2048, Math.round(previewFrame.width * (Screen.devicePixelRatio || 1)))),
                              Math.max(1, Math.min(2048, Math.round(previewFrame.height * (Screen.devicePixelRatio || 1)))))
    }

    ShaderEffect {
        id: effect
        visible: root.beautyActive
        x: previewFrame.x
        y: previewFrame.y
        width: previewFrame.width
        height: previewFrame.height
        property variant source: sourceTexture
        property vector4d beauty: root.beautyVector()
        property vector4d look: root.lookVector()
        property vector4d texelInfo: Qt.vector4d(
            1.0 / Math.max(1, Camera.previewWidth),
            1.0 / Math.max(1, Camera.previewHeight),
            0.0, 0.0)
        fragmentShader: Qt.resolvedUrl("../Common/Shaders/beauty.frag.qsb")
    }
}
