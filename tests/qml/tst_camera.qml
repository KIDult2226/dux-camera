import QtQuick
import QtTest
import Quickshell
import qs.Services
import qs.Common

TestCase {
    id: test
    name: "RearCameraLogic"
    when: windowShown

    function reset() {
        Backend.calls = [];
        Camera.cameras = [];
        Camera.camerasSignature = "";
        Camera.cameraId = "";
        Camera.cameraName = "";
        Camera.userSelectedCamera = false;
        Camera.cameraListBusy = false;
        Camera.opening = false;
        Camera.streaming = false;
        Camera.recording = false;
        Camera.lensAvailable = false;
        Camera.focusState = "idle";
        Camera.focusStatusText = "";
        Camera.compareOriginal = false;
        Camera.mode = "portrait";
        Camera.lastThumbPath = "";
        SettingsData.beautyEnabled = true;
        SettingsData.beautyFilter = "natural";
        SettingsData.stockFilter = 4;
        SettingsData.stockBokeh = true;
        SettingsData.mirrorFront = true;
    }

    function cam(id, facing, role) {
        return { "id": id, "name": id, "facing": facing, "role": role,
                 "width": 1600, "height": 1200, "lens": id.indexOf("ov13b10") >= 0 };
    }

    function respondOpen(expectedId, lens) {
        const call = Backend.takeCall("camera.open");
        verify(call, "camera.open requested for " + expectedId);
        compare(call.params.id, expectedId);
        call.callback({ "id": expectedId, "sensor_width": 1600, "sensor_height": 1200,
                        "lens": lens, "frame_ring": "/dev/shm/mock.frame" });
        compare(Camera.cameraId, expectedId);
        compare(Camera.lensAvailable, lens);
        Backend.emit("preview.frame", { "path": "/dev/shm/mock.frame", "width": 800, "height": 600, "sequence": 1 });
        verify(Camera.streaming);
    }

    function test_labels_and_default_selection() {
        reset();
        const aux = cam("ov02b10", "back", "auxiliary");
        const main = cam("ov13b10", "back", "main");
        const front = cam("sc820acs", "front", "");
        compare(Camera.displayName(aux), "后置副摄 · OV02B10");
        compare(Camera.displayName(main), "后置主摄 · OV13B10");
        compare(Camera.displayName(front), "前置 · SC820ACS");
        const auxNoRole = cam("ov02b10", "back", "");
        compare(Camera.displayName(auxNoRole), "后置副摄 · OV02B10", "legacy role-less OV02B10 must not pose as main");
        compare(Camera.displayName(cam("ov02b10", "back", "ultrawide")), "后置超广角 · OV02B10");
        compare(Camera.preferredCamera([aux, front, main]).id, "ov13b10");
        compare(Camera.preferredCamera([aux]).id, "ov02b10");
        compare(Camera.preferredCamera([auxNoRole, main]).id, "ov13b10");
    }

    function test_late_main_upgrade_and_manual_selection() {
        reset();
        const aux = cam("ov02b10", "back", "auxiliary");
        const main = cam("ov13b10", "back", "main");
        const front = cam("sc820acs", "front", "");
        Camera.refreshCameras();
        verify(Backend.respond("camera.list", [aux, front]));
        respondOpen("ov02b10", false);
        // main appears late on refresh: auto-selected aux upgrades to main
        Camera.refreshCameras();
        verify(Backend.respond("camera.list", [aux, main, front]));
        respondOpen("ov13b10", true);
        // manual selection to front survives refresh with main present
        Camera.setCamera("sc820acs");
        verify(Camera.userSelectedCamera);
        respondOpen("sc820acs", false);
        Camera.refreshCameras();
        verify(Backend.respond("camera.list", [aux, main, front]));
        compare(Backend.takeCall("camera.open"), null, "manual selection must not be overridden by refresh");
        // manual aux selection also survives
        Camera.setCamera("ov02b10");
        verify(Camera.userSelectedCamera);
        respondOpen("ov02b10", false);
        Camera.refreshCameras();
        verify(Backend.respond("camera.list", [aux, main, front]));
        compare(Backend.takeCall("camera.open"), null, "manual aux choice must survive refresh");
        // disappearing manual camera falls back to preferred main
        Camera.refreshCameras();
        verify(Backend.respond("camera.list", [main, front]));
        compare(Camera.userSelectedCamera, false);
        respondOpen("ov13b10", true);
    }

    function test_tapping_current_aux_locks_manual_choice() {
        reset();
        const aux = cam("ov02b10", "back", "auxiliary");
        const main = cam("ov13b10", "back", "main");
        Camera.refreshCameras();
        verify(Backend.respond("camera.list", [aux]));
        respondOpen("ov02b10", false);
        Camera.setCamera("ov02b10");
        verify(Camera.userSelectedCamera, "tapping the current aux camera is a manual choice");
        compare(Backend.takeCall("camera.open"), null, "same camera is not reopened");
        Camera.refreshCameras();
        verify(Backend.respond("camera.list", [aux, main]));
        compare(Backend.takeCall("camera.open"), null, "manual aux choice survives late main");
    }

    function test_focus_states_and_roi() {
        reset();
        Camera.streaming = true;
        Camera.opening = false;
        Camera.lensAvailable = false;
        let requested = null;
        Camera.focusRequested.connect((x, y) => { requested = { "x": x, "y": y }; });
        Camera.focusAt(0.25, 0.75);
        compare(Camera.focusState, "pending");
        let call = Backend.takeCall("camera.focus");
        verify(call);
        compare(call.params.x, 0.25);
        compare(call.params.y, 0.75);
        call.callback({ "ok": true, "lens": false, "fixed_focus": true });
        compare(Camera.focusState, "fixed");
        compare(Camera.focusStatusText, "定焦镜头 · 已锁定");
        // lens camera: out-of-range tap is clamped and Braun scan state shows
        Camera.lensAvailable = true;
        Camera.focusAt(5.0, -2.0);
        call = Backend.takeCall("camera.focus");
        verify(call);
        compare(call.params.x, 1.0);
        compare(call.params.y, 0.0);
        compare(Camera.focusState, "scanning");
        compare(requested.x, 1.0);
        compare(requested.y, 0.0);
        call.callback({ "ok": true, "lens": true, "fixed_focus": false });
        compare(Camera.focusState, "scanning", "scan state stays until timeout; no fake lock");
        // failure path must show error, not success
        Camera.focusAt(0.5, 0.5);
        call = Backend.takeCall("camera.focus");
        verify(call);
        call.callback({ "error": "send Braun request failed" });
        compare(Camera.focusState, "error");
        compare(Camera.focusStatusText, "对焦失败");
    }

    function test_video_shutter_toggles_recording() {
        reset();
        Camera.streaming = true;
        Camera.opening = false;
        Camera.previewWidth = 1402;
        Camera.previewHeight = 1040;
        Camera.mode = "video";
        Camera.shoot();
        let start = Backend.takeCall("recording.start");
        verify(start, "video shutter must start recording");
        start.callback({ "path": "/tmp/Videos/VID_test.mp4", "codec": "hevc", "device": "/dev/video16", "audio": true });
        compare(Camera.recording, true);
        // The same shutter / Space shortcut must stop an active recording.
        Camera.shoot();
        let stop = Backend.takeCall("recording.stop");
        verify(stop, "video shutter must stop an active recording");
        stop.callback({ "path": "/tmp/Videos/VID_test.mp4", "samples": 60 });
        compare(Camera.recording, false);
    }

    function test_focus_done_event_reports_braun_completion() {
        reset();
        Camera.streaming = true;
        Camera.opening = false;
        Camera.lensAvailable = true;
        Camera.focusAt(0.4, 0.6);
        const call = Backend.takeCall("camera.focus");
        verify(call);
        call.callback({ "ok": true, "lens": true, "fixed_focus": false });
        compare(Camera.focusState, "scanning");
        Backend.emit("camera.focus.done", { "x": 0.4, "y": 0.6, "position": 352 });
        compare(Camera.focusState, "done");
        compare(Camera.focusStatusText, "对焦完成");
        Camera.focusState = "idle";
        Camera.focusStatusText = "";
        Backend.emit("camera.focus.done", { "x": 0.4, "y": 0.6, "position": 352 });
        compare(Camera.focusState, "idle", "stale focus completion must not reopen the ring");
    }

    function test_compare_original_disables_all_processing() {
        reset();
        Camera.cameraId = "ov13b10";
        Camera.compareOriginal = false;
        Camera.mode = "portrait";
        let fx = Camera.effectsPayload();
        compare(fx.beauty.enabled, true);
        compare(fx.denoise, true);
        compare(fx.stock_filter, 4);
        compare(fx.bokeh, true);
        Camera.compareOriginal = true;
        fx = Camera.effectsPayload();
        compare(fx.beauty.enabled, false);
        compare(fx.denoise, false);
        compare(fx.stock_filter, -1);
        compare(fx.bokeh, false);
        const applied = Backend.lastCall("camera.effects");
        verify(applied !== null, "compare mode applies effects");
        compare(applied.params.denoise, false);
        compare(applied.params.beauty.enabled, false);
    }

    function test_face_rects_sanitize_refresh() {
        reset();
        Camera.streaming = true;
        let fresh = Camera.sanitizeFaceRects([
            { "x": -0.1, "y": 0.2, "w": 0.4, "h": 0.5 },
            { "x": 0.9, "y": 0.9, "w": 0.5, "h": 0.5 },
            { "x": 0.1, "y": 0.1, "w": 0, "h": 0.2 },
            { "x": "bad", "y": 0.1, "w": 0.1, "h": 0.1 }
        ]);
        compare(fresh.length, 2);
        compare(fresh[0].x, 0);
        compare(fresh[0].w, 0.3);
        compare(fresh[1].x, 0.9);
        compare(fresh[1].w, 0.1);
        compare(fresh[1].h, 0.1);
        // error clears stale boxes
        Camera.faceRects = [{ "x": 0.1, "y": 0.1, "w": 0.2, "h": 0.2 }];
        Camera.faceRectsSignature = JSON.stringify(Camera.faceRects);
        Backend.calls = [];
        Camera.faceBusy = false;
        Camera.detectFaces();
        verify(Backend.respond("algo.detect_faces", { "error": "helper missing" }));
        compare(Camera.faceRects.length, 0);
        compare(Camera.faceError, "helper missing");
    }

    function test_lens_scan_timeout_is_not_success() {
        reset();
        Camera.streaming = true;
        Camera.opening = false;
        Camera.lensAvailable = true;
        Camera.focusAt(0.4, 0.6);
        const call = Backend.takeCall("camera.focus");
        verify(call);
        call.callback({ "ok": true, "lens": true, "fixed_focus": false });
        compare(Camera.focusState, "scanning");
        tryCompare(Camera, "focusState", "timeout", 14000);
        verify(Camera.focusStatusText.indexOf("超时") >= 0);
        compare(Camera.focusStatusText.indexOf("已锁定"), -1, "timeout must not claim a lock");
    }

    function test_front_mirror_preference_reaches_backend() {
        reset();
        SettingsData.mirrorFront = false;
        const front = cam("sc820acs", "front", "");
        Camera.cameras = [front];
        Camera.openCamera("sc820acs");
        const open = Backend.takeCall("camera.open");
        verify(open);
        compare(open.params.mirror_front, false);
        open.callback({ "id": "sc820acs", "sensor_width": 1632, "sensor_height": 1224,
                        "lens": false, "frame_ring": "/dev/shm/mock.frame" });
        SettingsData.mirrorFront = true;
        Camera.applyMirrorFront();
        const mirror = Backend.takeCall("camera.mirror");
        verify(mirror);
        compare(mirror.params.mirror_front, true);
        mirror.callback({ "ok": true });
        Camera.opening = false;
    }

    function test_thumbnail_uses_xdg_open_and_gallery_fallback() {
        reset();
        Quickshell.detached = [];
        Camera.lastThumbPath = "/home/user/Pictures/DuxCamera/IMG_1.jpg";
        Camera.openGallery();
        compare(Quickshell.detached.length, 1);
        compare(Quickshell.detached[0][0], "xdg-open");
        compare(Quickshell.detached[0][1], Camera.lastThumbPath);
        Quickshell.detached = [];
        Camera.lastThumbPath = "";
        Camera.openGallery();
        compare(Quickshell.detached.length, 1);
        compare(Quickshell.detached[0][0], "dgallery");
    }
}
