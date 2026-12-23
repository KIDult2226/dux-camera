pragma Singleton
pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import qs.Common
import qs.Services
import qs.DCommon.Common

Singleton {
    id: root

    property var cameras: []
    property string cameraId: ""
    property string cameraName: ""
    property bool opening: false
    property bool streaming: false
    property bool recording: false
    property bool recordingBusy: false
    property bool photoBusy: false
    property string errorMessage: ""
    property string framePath: ""
    property int frameSeq: 0
    property int previewWidth: 0
    property int previewHeight: 0
    property int sensorWidth: 0
    property int sensorHeight: 0
    property bool lensAvailable: false
    property string lastPhotoPath: ""
    property string lastVideoPath: ""
    property string lastThumbPath: ""
    property var videoSummary: ({})
    property var algoStatus: ({})
    property real hdrScore: 0
    property real hdrScore2: 0
    property int hdrClass: -1
    property real hdrYMean: 0
    property string hdrEngine: ""
    property string hdrError: ""
    property bool hdrBusy: false
    property int sceneId: -1
    property string sceneLabel: "场景未识别"
    property string sceneError: ""
    property bool sceneBusy: false
    property var faceRects: []
    property bool faceBusy: false
    property bool proManual: false
    property real proEv: 0
    property real proExposureMs: 10
    property real proGain: 1
    property bool proWbAuto: true
    property real proWbCt: 5000
    property real zoom: 1.0
    property string mode: "photo"
    property int recordingStartedAtMs: 0
    property int recordingElapsedMs: 0
    property bool focusRingVisible: false
    property real focusX: 0
    property real focusY: 0

    signal toast(string text)
    signal focusRequested(real x, real y)

    readonly property bool ready: streaming && !opening
    readonly property string activeCodec: SettingsData.videoCodec === "hevc" ? "hevc" : "h264"
    readonly property string activeCameraLabel: {
        const c = currentCamera();
        return c ? displayName(c) : (cameraId !== "" ? cameraId : "相机");
    }

    function currentCamera() {
        for (const camera of root.cameras) {
            if (camera.id === root.cameraId)
                return camera;
        }
        return root.cameras.length > 0 ? root.cameras[0] : null;
    }

    function displayName(camera) {
        if (!camera)
            return "相机";
        const id = String(camera.id || "");
        if (id.indexOf("sc820acs") >= 0)
            return "前置 · SC820ACS";
        if (id.indexOf("ov13b10") >= 0)
            return "后置主摄 · OV13B10";
        if (id.indexOf("ov02b10") >= 0)
            return "后置广角 · OV02B10";
        return String(camera.name || id) + (camera.facing === "front" ? " · 前置" : (camera.facing === "back" ? " · 后置" : ""));
    }

    function registerEvents() {
        Backend.subscribe("preview.frame", data => {
            if (!data)
                return;
            root.framePath = data.path || root.framePath;
            root.frameSeq = data.sequence || 0;
            root.previewWidth = data.width || root.previewWidth;
            root.previewHeight = data.height || root.previewHeight;
            if (!root.streaming) {
                root.streaming = true;
                root.opening = false;
                root.errorMessage = "";
                hdrFirstTimer.restart();
                sceneFirstTimer.restart();
                faceFirstTimer.restart();
                root.applyEffects();
                if (root.mode === "night")
                    root.sendControlsRaw(false, 0.8, 0, 0, 0);
                else if (root.mode === "pro")
                    root.sendControls();
            }
        });
        Backend.subscribe("camera.opened", data => {
            if (!data)
                return;
            root.sensorWidth = data.width || root.sensorWidth;
            root.sensorHeight = data.height || root.sensorHeight;
            root.lensAvailable = Boolean(data.lens);
        });
        Backend.subscribe("camera.closed", _data => {
            root.streaming = false;
            root.opening = false;
            root.recording = false;
            root.recordingBusy = false;
            root.framePath = "";
            root.previewWidth = 0;
            root.previewHeight = 0;
            root.photoBusy = false;
            root.hdrError = "";
            root.sceneError = "";
            root.sceneId = -1;
            root.sceneLabel = "场景未识别";
            root.faceRects = [];
            root.faceBusy = false;
        });
        Backend.subscribe("camera.failed", data => {
            root.opening = false;
            root.streaming = false;
            root.recording = false;
            root.recordingBusy = false;
            root.errorMessage = data && data.error ? String(data.error) : "相机发生错误";
            root.toast(root.errorMessage);
        });
        Backend.subscribe("photo.captured", _data => {
            root.photoBusy = true;
        });
        Backend.subscribe("photo.saved", data => {
            root.photoBusy = false;
            if (data && data.path) {
                root.lastPhotoPath = data.path;
                root.lastThumbPath = data.path;
                const beauty = data.beauty ? " · 美颜" : "";
                const bokeh = data.bokeh ? " · 虚化" : "";
                const stockFilter = data.stock_filter_applied ? (" · 原厂滤镜 " + data.stock_filter) : "";
                const warnings = data.warnings && data.warnings.length > 0 ? (" · " + data.warnings[0]) : "";
                root.toast("已保存 · " + data.path.split("/").pop() + beauty + bokeh + stockFilter + warnings);
            }
        });
        Backend.subscribe("photo.failed", data => {
            root.photoBusy = false;
            const error = data && data.error ? String(data.error) : "保存照片失败";
            root.errorMessage = error;
            root.toast(error);
        });
        Backend.subscribe("recording.started", data => {
            root.recording = true;
            root.recordingBusy = false;
            if (data && data.path)
                root.lastVideoPath = data.path;
        });
        Backend.subscribe("recording.saved", data => {
            root.recording = false;
            root.recordingBusy = false;
            root.recordingElapsedMs = 0;
            if (data) {
                root.videoSummary = data;
                if (data.path) {
                    root.lastVideoPath = data.path;
                    root.lastThumbPath = data.path;
                }
                const secs = ((data.duration_ms || 0) / 1000).toFixed(1);
                const detail = data.dropped ? (" · 丢帧 " + data.dropped) : "";
                const sound = data.audio ? (" · " + String(data.audio.codec || "aac").toUpperCase() + " " + data.audio.sample_rate / 1000 + "k") : (data.audio_error ? " · 音频失败" : "");
                const beauty = data.beauty ? " · 美颜已烘焙" : "";
                root.toast("硬件编码完成 · " + secs + " 秒 · " + (data.codec || "") + sound + beauty + detail);
            }
        });
        Backend.subscribe("recording.failed", data => {
            root.recording = false;
            root.recordingBusy = false;
            const error = data && data.error ? String(data.error) : "录像失败";
            root.errorMessage = error;
            root.toast(error);
        });
    }

    function refreshAlgoStatus() {
        Backend.call("algo.status", null, res => {
            if (!res.error)
                root.algoStatus = res;
        });
    }

    function detectHdr() {
        if (!Backend.connected || !root.streaming || root.hdrBusy)
            return;
        root.hdrBusy = true;
        Backend.call("algo.detect_hdr", null, res => {
            root.hdrBusy = false;
            if (res.error) {
                root.hdrError = String(res.error);
                return;
            }
            root.hdrError = "";
            root.hdrScore = Number(res.score || 0);
            root.hdrScore2 = Number(res.score2 || 0);
            root.hdrClass = Number(res.class || 0);
            root.hdrYMean = Number(res.y_mean || 0);
            root.hdrEngine = String(res.engine || "arcsoft-hdrd");
        });
    }

    function detectScene() {
        if (!Backend.connected || !root.streaming || root.sceneBusy)
            return;
        if (!root.algoStatus || !root.algoStatus.bst || !root.algoStatus.bst.available)
            return;
        root.sceneBusy = true;
        Backend.call("algo.detect_scene", null, res => {
            root.sceneBusy = false;
            if (res.error) {
                root.sceneError = String(res.error);
                return;
            }
            root.sceneError = "";
            root.sceneId = Number(res.scene !== undefined ? res.scene : -1);
            root.sceneLabel = String(res.scene_label || "场景未识别");
        });
    }

    function refreshCameras() {
        if (!Backend.connected)
            return;
        Backend.call("camera.list", null, res => {
            if (res.error) {
                root.errorMessage = String(res.error);
                return;
            }
            const list = Array.isArray(res) ? res : [];
            root.cameras = list;
            if (list.length === 0) {
                root.errorMessage = "Braun 没有发现相机";
                return;
            }
            const existing = root.currentCamera();
            if (root.cameraId === "" || !existing || existing.id !== root.cameraId) {
                let chosen = null;
                for (const camera of list) {
                    if (camera.facing === "back" && camera.role === "main") {
                        chosen = camera;
                        break;
                    }
                }
                if (!chosen) {
                    for (const camera of list) {
                        if (camera.facing === "back") {
                            chosen = camera;
                            break;
                        }
                    }
                }
                if (!chosen)
                    chosen = list[0];
                root.openCamera(chosen.id);
            }
        });
    }

    function openCamera(id) {
        if (!id || root.opening)
            return;
        root.opening = true;
        root.streaming = false;
        root.errorMessage = "";
        root.framePath = "";
        root.frameSeq = 0;
        root.previewWidth = 0;
        root.previewHeight = 0;
        root.cameraId = id;
        const selected = currentCamera();
        root.cameraName = selected ? displayName(selected) : id;
        Backend.call("camera.open", {
            "id": id
        }, res => {
            if (res.error) {
                root.opening = false;
                root.streaming = false;
                root.errorMessage = String(res.error);
                root.toast(root.errorMessage);
                return;
            }
            root.sensorWidth = res.sensor_width || 0;
            root.sensorHeight = res.sensor_height || 0;
            root.lensAvailable = Boolean(res.lens);
            root.framePath = res.frame_ring || root.framePath;
            root.applyEffects();
        });
    }

    function cycleCamera() {
        if (root.opening || root.cameras.length < 2)
            return;
        let index = -1;
        for (let i = 0; i < root.cameras.length; i++) {
            if (root.cameras[i].id === root.cameraId) {
                index = i;
                break;
            }
        }
        const next = root.cameras[(index + 1) % root.cameras.length];
        if (next)
            root.openCamera(next.id);
    }

    function setCamera(id) {
        if (id !== root.cameraId && !root.opening)
            root.openCamera(id);
    }

    function sendControlsRaw(manual, ev, exposureUs, gain, wbCt) {
        if (!Backend.connected || !root.streaming)
            return;
        Backend.call("camera.controls", {
            "manual": manual,
            "ev": ev,
            "exposure_us": exposureUs,
            "gain": gain,
            "wb_ct": wbCt
        }, res => {
            if (res.error) {
                root.errorMessage = String(res.error);
                root.toast(root.errorMessage);
            }
        });
    }

    function sendControls() {
        root.sendControlsRaw(
            root.proManual,
            root.mode === "night" ? 0.8 : (root.mode === "pro" ? root.proEv : 0),
            root.proManual ? root.proExposureMs * 1000 : 0,
            root.proManual ? root.proGain : 0,
            root.proWbAuto ? 0 : root.proWbCt
        );
    }

    function setMode(nextMode) {
        if (root.recording && nextMode !== "video")
            root.toggleRecording();
        root.mode = nextMode;
        if (nextMode === "night") {
            root.sendControlsRaw(false, 0.8, 0, 0, 0);
        } else if (nextMode === "pro") {
            root.sendControls();
        } else {
            root.sendControlsRaw(false, 0, 0, 0, 0);
        }
    }

    function beautyPayload() {
        return {
            "enabled": SettingsData.beautyEnabled,
            "smooth": SettingsData.beautySmooth,
            "whiten": SettingsData.beautyWhiten,
            "rosy": SettingsData.beautyRosy,
            "filter": SettingsData.beautyFilter
        };
    }

    function effectsPayload() {
        return {
            "stock_filter": SettingsData.stockFilter,
            "filter_strength": 10,
            "bokeh": SettingsData.stockBokeh && (root.mode === "portrait" || root.mode === "video"),
            "beauty": root.beautyPayload(),
            "denoise": true
        };
    }

    function applyEffects() {
        if (!Backend.connected || root.cameraId === "")
            return;
        Backend.call("camera.effects", root.effectsPayload(), res => {
            if (res.error)
                root.errorMessage = String(res.error);
        });
    }

    function shoot() {
        if (root.photoBusy || root.recording || root.opening || !root.streaming)
            return;
        if (root.mode === "video") {
            root.toggleRecording();
            return;
        }
        root.photoBusy = true;
        const bokeh = root.mode === "portrait" && SettingsData.stockBokeh;
        Backend.call("camera.shoot", {
            "beauty": root.beautyPayload(),
            "bokeh": bokeh,
            "stock_filter": SettingsData.stockFilter,
            "filter_strength": 10
        }, res => {
            if (res.error) {
                root.photoBusy = false;
                root.errorMessage = String(res.error);
                root.toast(root.errorMessage);
            }
        });
    }

    function toggleRecording() {
        if (root.recordingBusy || root.opening || !root.streaming)
            return;
        if (!root.recording) {
            if (root.previewWidth === 0 || root.previewHeight === 0) {
                root.toast("等待预览稳定后再开始录像");
                return;
            }
            root.recordingBusy = true;
            Backend.call("recording.start", {
                "codec": root.activeCodec,
                "fps": 30,
                "bitrate": root.activeCodec === "hevc" ? 8000000 : 8000000,
                "gop": 60,
                "audio": SettingsData.recordAudio,
                "beauty": root.beautyPayload(),
                "stock_filter": SettingsData.stockFilter,
                "filter_strength": 10,
                "bokeh": SettingsData.stockBokeh && (root.mode === "portrait" || root.mode === "video"),
                "beauty": root.beautyPayload(),
                "denoise": true
            }, res => {
                if (res.error) {
                    root.recordingBusy = false;
                    root.recording = false;
                    root.errorMessage = String(res.error);
                    root.toast(root.errorMessage);
                    return;
                }
                root.recording = true;
                root.recordingBusy = false;
                root.recordingStartedAtMs = Date.now();
                root.recordingElapsedMs = 0;
                root.lastVideoPath = res.path || "";
                root.toast("Iris 硬件编码 · " + String(res.codec || "").toUpperCase() + " · " + (res.device || "/dev/video16") + (res.audio ? " · AAC" : " · 静音"));
            });
        } else {
            root.recordingBusy = true;
            Backend.call("recording.stop", null, res => {
                root.recordingBusy = false;
                if (res.error) {
                    root.recording = false;
                    root.errorMessage = String(res.error);
                    root.toast(root.errorMessage);
                    return;
                }
                root.recording = false;
                root.videoSummary = res;
                if (res.path) {
                    root.lastVideoPath = res.path;
                    root.lastThumbPath = res.path;
                }
            });
        }
    }

    function focusAt(x, y) {
        root.focusX = x;
        root.focusY = y;
        root.focusRingVisible = true;
        root.focusRequested(x, y);
        if (root.streaming)
            Backend.call("camera.focus", {"x": x, "y": y}, res => {
                if (res && res.fixed_focus)
                    root.toast("定焦镜头 · 已锁定");
            });
    }

    function setZoom(value) {
        const z = Math.max(1.0, Math.min(4.0, value));
        if (Math.abs(z - root.zoom) < 0.01)
            return;
        root.zoom = z;
        if (root.streaming)
            Backend.call("camera.zoom", {"zoom": z}, null);
    }

    function openGallery() {
        if (root.lastThumbPath !== "") {
            // Let the desktop's default image/gallery handler open the exact
            // capture; fall back to Dux Gallery's IPC if xdg-open is absent.
            Quickshell.execDetached(["xdg-open", root.lastThumbPath]);
            return;
        }
        Quickshell.execDetached(["dgallery"]);
    }

    function detectFaces() {
        if (!root.ready || root.faceBusy)
            return;
        root.faceBusy = true;
        Backend.call("algo.detect_faces", null, res => {
            root.faceBusy = false;
            if (!res || res.error) {
                root.faceRects = [];
                return;
            }
            root.faceRects = Array.isArray(res.faces) ? res.faces : [];
        });
    }

    function dismissFocus() {
        root.focusRingVisible = false;
    }

    Component.onCompleted: {
        registerEvents();
        if (Backend.connected) {
            refreshCameras();
            refreshAlgoStatus();
        }
    }

    Connections {
        target: Backend
        function onConnectedChanged() {
            if (Backend.connected) {
                root.refreshCameras();
                root.refreshAlgoStatus();
            }
        }
    }

    Connections {
        target: SettingsData
        function onStockFilterChanged() {
            root.applyEffects();
        }
        function onStockBokehChanged() {
            root.applyEffects();
        }
        function onBeautyEnabledChanged() {
            root.applyEffects();
        }
        function onBeautySmoothChanged() {
            root.applyEffects();
        }
        function onBeautyWhitenChanged() {
            root.applyEffects();
        }
        function onBeautyRosyChanged() {
            root.applyEffects();
        }
        function onBeautyFilterChanged() {
            root.applyEffects();
        }
    }

    onModeChanged: root.applyEffects()

    Timer {
        id: hdrFirstTimer
        interval: 900
        onTriggered: root.detectHdr()
    }

    Timer {
        id: hdrPollTimer
        interval: 5000
        repeat: true
        running: root.ready && !root.recording
        onTriggered: root.detectHdr()
    }

    Timer {
        id: sceneFirstTimer
        interval: 1600
        onTriggered: root.detectScene()
    }

    Timer {
        id: scenePollTimer
        interval: 12000
        repeat: true
        running: root.ready && !root.recording
        onTriggered: root.detectScene()
    }

    Timer {
        id: faceFirstTimer
        interval: 700
        onTriggered: root.detectFaces()
    }

    Timer {
        id: facePollTimer
        interval: 850
        repeat: true
        running: root.ready
        onTriggered: root.detectFaces()
    }

    Timer {
        interval: 250
        repeat: true
        running: root.recording
        onTriggered: {
            if (root.recordingStartedAtMs > 0)
                root.recordingElapsedMs = Date.now() - root.recordingStartedAtMs;
        }
    }
}
