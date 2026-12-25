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
    property string camerasSignature: ""
    property string cameraId: ""
    property string cameraName: ""
    property bool userSelectedCamera: false
    property bool cameraListBusy: false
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
    property double recordingStartedAtMs: 0
    property double recordingElapsedMs: 0
    property bool focusRingVisible: false
    property real focusX: 0
    property real focusY: 0
    property string focusState: "idle"
    property string focusStatusText: ""
    property int focusSeq: 0
    property bool compareOriginal: false
    property string faceRectsSignature: ""
    property string faceError: ""

    signal toast(string text)
    signal focusRequested(real x, real y)

    readonly property bool ready: streaming && !opening
    readonly property string activeCodec: SettingsData.videoCodec === "hevc" ? "hevc" : "h264"
    readonly property string activeCameraLabel: {
        const c = currentCamera();
        return c ? displayName(c) : (cameraId !== "" ? cameraId : "相机");
    }

    function findCamera(list, id) {
        if (!id || !Array.isArray(list))
            return null;
        for (const camera of list) {
            if (camera && camera.id === id)
                return camera;
        }
        return null;
    }

    function currentCamera() {
        const found = root.findCamera(root.cameras, root.cameraId);
        if (found)
            return found;
        return root.preferredCamera(root.cameras);
    }

    function isMainBack(camera) {
        return Boolean(camera && camera.facing === "back" && camera.role === "main");
    }

    function isAuxiliary(camera) {
        return Boolean(camera && (camera.role === "auxiliary" ||
            (!camera.role && String(camera.id || "").indexOf("ov02b10") >= 0)));
    }

    function sensorLabel(camera) {
        const id = String(camera && camera.id ? camera.id : "");
        if (id.indexOf("ov13b10") >= 0)
            return "OV13B10";
        if (id.indexOf("ov02b10") >= 0)
            return "OV02B10";
        if (id.indexOf("sc820acs") >= 0)
            return "SC820ACS";
        return String(camera && camera.name ? camera.name : id);
    }

    function displayName(camera) {
        if (!camera)
            return "相机";
        const id = String(camera.id || "");
        const facing = String(camera.facing || "");
        const role = String(camera.role || "");
        const sensor = root.sensorLabel(camera);
        if (facing === "front" || id.indexOf("sc820acs") >= 0)
            return "前置 · " + sensor;
        if (facing === "external")
            return "外接 · " + sensor;
        if (facing === "back") {
            if (role === "main" || id.indexOf("ov13b10") >= 0)
                return "后置主摄 · " + sensor;
            if (role === "ultrawide")
                return "后置超广角 · " + sensor;
            if (role === "telephoto")
                return "后置长焦 · " + sensor;
            if (root.isAuxiliary(camera))
                return "后置副摄 · " + sensor;
            return "后置 · " + sensor;
        }
        return sensor;
    }

    function preferredCamera(list) {
        // A late-probed main camera wins over an auto-selected auxiliary.
        for (const camera of list) {
            if (root.isMainBack(camera))
                return camera;
        }
        for (const camera of list) {
            if (camera && camera.facing === "back" && !root.isAuxiliary(camera))
                return camera;
        }
        for (const camera of list) {
            if (camera && camera.facing === "back")
                return camera;
        }
        return list.length > 0 ? list[0] : null;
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
        Backend.subscribe("camera.focus.done", _data => {
            if (root.focusState !== "scanning")
                return;
            focusTimeoutTimer.stop();
            root.focusState = "done";
            root.focusStatusText = "对焦完成";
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
            root.faceRectsSignature = "[]";
            root.faceBusy = false;
            root.faceError = "";
            root.focusState = "idle";
            root.focusStatusText = "";
            root.focusSeq += 1;
            focusTimeoutTimer.stop();
        });
        Backend.subscribe("camera.failed", data => {
            root.opening = false;
            root.streaming = false;
            root.recording = false;
            root.recordingBusy = false;
            root.faceRects = [];
            root.faceRectsSignature = "[]";
            root.faceBusy = false;
            root.focusState = "idle";
            root.focusStatusText = "";
            focusTimeoutTimer.stop();
            root.errorMessage = data && data.error ? String(data.error) : "相机发生错误";
            root.toast(root.errorMessage);
        });
        Backend.subscribe("photo.captured", _data => {
            root.photoBusy = true;
        });
        Backend.subscribe("recording.saved", data => {
            root.recording = false;
            root.recordingBusy = false;
            if (data && data.path) {
                root.videoSummary = data;
                root.lastVideoPath = data.path;
                root.lastThumbPath = data.path;
            }
        });
        Backend.subscribe("recording.failed", data => {
            root.recording = false;
            root.recordingBusy = false;
            const err = data && data.error ? String(data.error) : "录像失败";
            root.errorMessage = err;
            root.toast(err);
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
        if (!Backend.connected || root.cameraListBusy)
            return;
        root.cameraListBusy = true;
        Backend.call("camera.list", null, res => {
            root.cameraListBusy = false;
            if (res.error) {
                root.errorMessage = String(res.error);
                return;
            }
            const list = Array.isArray(res) ? res : [];
            const signature = JSON.stringify(list);
            if (signature !== root.camerasSignature) {
                root.camerasSignature = signature;
                root.cameras = list;
            }
            if (list.length === 0) {
                root.errorMessage = "Braun 没有发现相机";
                return;
            }
            // Never switch away from an active recording; the timer retries
            // once recording stops.
            if (root.recording)
                return;
            const current = root.findCamera(list, root.cameraId);
            if (root.userSelectedCamera) {
                if (current)
                    return;
                // The manually selected camera disappeared: fall back to the
                // preferred camera and resume automatic selection.
                root.userSelectedCamera = false;
            }
            const main = list.find(camera => root.isMainBack(camera));
            if (current) {
                if (!main || root.isMainBack(current))
                    return;
                // Auto-selected auxiliary/front camera: upgrade to the main
                // camera that just appeared.
                root.openCamera(main.id);
                return;
            }
            const chosen = root.preferredCamera(list);
            if (chosen)
                root.openCamera(chosen.id);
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
        root.faceRects = [];
        root.faceRectsSignature = "[]";
        root.faceBusy = false;
        root.faceError = "";
        root.focusState = "idle";
        root.focusStatusText = "";
        root.focusSeq += 1;
        focusTimeoutTimer.stop();
        root.cameraId = id;
        const selected = root.findCamera(root.cameras, id);
        root.cameraName = selected ? displayName(selected) : id;
        Backend.call("camera.open", {
            "id": id,
            "mirror_front": SettingsData.mirrorFront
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
        if (next) {
            root.userSelectedCamera = true;
            root.openCamera(next.id);
        }
    }

    function setCamera(id) {
        if (root.opening)
            return;
        if (!root.findCamera(root.cameras, id))
            return;
        root.userSelectedCamera = true;
        if (id !== root.cameraId)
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
            "enabled": SettingsData.beautyEnabled && !root.compareOriginal,
            "smooth": SettingsData.beautySmooth,
            "whiten": SettingsData.beautyWhiten,
            "rosy": SettingsData.beautyRosy,
            "filter": SettingsData.beautyFilter
        };
    }

    function effectsPayload() {
        return {
            "stock_filter": root.compareOriginal ? -1 : SettingsData.stockFilter,
            "filter_strength": 10,
            "bokeh": !root.compareOriginal && SettingsData.stockBokeh && (root.mode === "portrait" || root.mode === "video"),
            "beauty": root.beautyPayload(),
            // Braun's GPU preview already demosaics, tone-maps and runs
            // motion-adaptive temporal denoise; never stack the CPU luma
            // blur on top of it by default.
            "denoise": false
        }
    }

    function applyEffects() {
        if (!Backend.connected || root.cameraId === "")
            return;
        Backend.call("camera.effects", root.effectsPayload(), res => {
            if (res.error)
                root.errorMessage = String(res.error);
        });
    }

    function applyMirrorFront() {
        if (!Backend.connected || root.cameraId === "")
            return;
        Backend.call("camera.mirror", {
            "mirror_front": SettingsData.mirrorFront
        }, res => {
            if (res.error && res.error !== "no camera is open")
                root.errorMessage = String(res.error);
        });
    }

    function shoot() {
        if (root.opening || !root.streaming)
            return;
        // In video mode the shutter toggles recording, including stopping an
        // active recording; the old recording guard above it made stop
        // unreachable from the shutter and keyboard shortcut.
        if (root.mode === "video") {
            root.toggleRecording();
            return;
        }
        if (root.photoBusy || root.recording)
            return;
        root.photoBusy = true;
        const bokeh = !root.compareOriginal && root.mode === "portrait" && SettingsData.stockBokeh;
        const shootMode = (root.mode === "night" || root.sceneId === 8)
            ? "night"
            : ((root.hdrClass > 0 || root.hdrScore >= 0.45) ? "hdr" : "auto");
        Backend.call("camera.shoot", {
            "beauty": root.beautyPayload(),
            "bokeh": bokeh,
            "stock_filter": root.compareOriginal ? -1 : SettingsData.stockFilter,
            "filter_strength": 10,
            "shoot_mode": shootMode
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
                "stock_filter": root.compareOriginal ? -1 : SettingsData.stockFilter,
                "filter_strength": 10,
                "bokeh": !root.compareOriginal && SettingsData.stockBokeh && (root.mode === "portrait" || root.mode === "video"),
                "denoise": false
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
        if (!root.streaming || root.opening)
            return;
        const nx = Number(x);
        const ny = Number(y);
        if (!Number.isFinite(nx) || !Number.isFinite(ny))
            return;
        const cx = Math.max(0.0, Math.min(1.0, nx));
        const cy = Math.max(0.0, Math.min(1.0, ny));
        root.focusX = cx;
        root.focusY = cy;
        root.focusRingVisible = true;
        root.focusSeq += 1;
        const seq = root.focusSeq;
        if (root.lensAvailable) {
            root.focusState = "scanning";
            root.focusStatusText = "正在对焦扫描…";
            focusTimeoutTimer.restart();
        } else {
            root.focusState = "pending";
            root.focusStatusText = "";
            focusTimeoutTimer.stop();
        }
        root.focusRequested(cx, cy);
        Backend.call("camera.focus", {
            "x": cx,
            "y": cy
        }, res => {
            if (seq !== root.focusSeq)
                return;
            if (!res || res.error) {
                focusTimeoutTimer.stop();
                root.focusState = "error";
                root.focusStatusText = "对焦失败";
                root.toast("对焦失败");
                return;
            }
            if (res.fixed_focus) {
                focusTimeoutTimer.stop();
                root.focusState = "fixed";
                root.focusStatusText = "定焦镜头 · 已锁定";
                root.toast("定焦镜头 · 已锁定");
                return;
            }
            if (res.lens) {
                root.focusState = "scanning";
                root.focusStatusText = "正在对焦扫描…";
                focusTimeoutTimer.restart();
                return;
            }
            focusTimeoutTimer.stop();
            root.focusState = "error";
            root.focusStatusText = "对焦状态未知";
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
            // capture through xdg-open.
            Quickshell.execDetached(["xdg-open", root.lastThumbPath]);
            return;
        }
        Quickshell.execDetached(["dgallery"]);
    }

    function sanitizeFaceRects(list) {
        const out = [];
        if (!Array.isArray(list))
            return out;
        for (const face of list) {
            if (!face)
                continue;
            const x = Number(face.x);
            const y = Number(face.y);
            const w = Number(face.w);
            const h = Number(face.h);
            if (![x, y, w, h].every(Number.isFinite))
                continue;
            const cx = Math.max(0.0, Math.min(1.0, x));
            const cy = Math.max(0.0, Math.min(1.0, y));
            const ex = Math.max(0.0, Math.min(1.0, x + w));
            const ey = Math.max(0.0, Math.min(1.0, y + h));
            const cw = ex - cx;
            const ch = ey - cy;
            if (cw <= 0.001 || ch <= 0.001)
                continue;
            out.push({
                "x": cx,
                "y": cy,
                "w": cw,
                "h": ch
            });
        }
        return out;
    }

    function detectFaces() {
        if (!root.ready || root.faceBusy)
            return;
        root.faceBusy = true;
        Backend.call("algo.detect_faces", null, res => {
            root.faceBusy = false;
            if (!res || res.error) {
                root.faceError = res && res.error ? String(res.error) : "";
                if (root.faceRects.length > 0) {
                    root.faceRectsSignature = "[]";
                    root.faceRects = [];
                }
                return;
            }
            root.faceError = "";
            const faces = root.sanitizeFaceRects(res.faces);
            const signature = JSON.stringify(faces);
            if (signature !== root.faceRectsSignature) {
                root.faceRectsSignature = signature;
                root.faceRects = faces;
            }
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
    onCompareOriginalChanged: root.applyEffects()

    Timer {
        id: hdrFirstTimer
        interval: 900
        onTriggered: root.detectHdr()
    }

    Timer {
        id: hdrPollTimer
        interval: 7000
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
        interval: 20000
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
        interval: 1100
        repeat: true
        running: root.ready && !root.recording
        onTriggered: root.detectFaces()
    }

    Timer {
        id: focusTimeoutTimer
        interval: 12000
        onTriggered: {
            if (root.focusState !== "scanning")
                return;
            root.focusState = "timeout";
            root.focusStatusText = "对焦未确认 · 扫描超时";
            root.toast("对焦扫描超时，请重新点击");
        }
    }

    Timer {
        id: cameraRefreshTimer
        interval: 2500
        repeat: true
        running: Backend.connected
        onTriggered: {
            if (!root.opening)
                root.refreshCameras();
        }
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
