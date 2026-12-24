pragma Singleton
pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import qs.DCommon.Common

Singleton {
    id: root

    readonly property string configDir: {
        const xdg = Quickshell.env("XDG_CONFIG_HOME");
        if (xdg && xdg !== "")
            return xdg + "/dux-camera";
        const home = Quickshell.env("HOME") || "/home";
        return home + "/.config/dux-camera";
    }

    property bool reduceMotion: false
    property int springBounce: 1
    property bool enableRippleEffects: true
    property string themeMode: "auto"
    property real windowTransparency: 0.82
    property bool showGrid: false
    property bool mirrorFront: true
    property string videoCodec: "h264"
    property bool recordAudio: true
    property bool beautyEnabled: false
    property int beautySmooth: 45
    property int beautyWhiten: 30
    property int beautyRosy: 25
    property string beautyFilter: "natural"
    property int stockFilter: -1
    property bool stockBokeh: false
    property bool autoSaveGallery: true
    property bool focusSound: false

    readonly property JsonStore store: JsonStore {
        id: settingsStore
        path: root.configDir + "/settings.json"
        name: "settings"
        parse: text => {
            const data = settingsStore.objectFrom(text);
            if (!data)
                return;
            // Schema 1 shipped with preview beauty/denoise/bokeh enabled by
            // default, which stacked CPU blur on Braun's GPU ISP. Migrate
            // those legacy files to the GPU-only preview defaults while
            // keeping slider values for explicit re-enabling.
            const legacy = typeof data.settingsVersion !== "number";
            if (typeof data.reduceMotion === "boolean")
                root.reduceMotion = data.reduceMotion;
            if (typeof data.springBounce === "number")
                root.springBounce = data.springBounce;
            if (typeof data.themeMode === "string")
                root.themeMode = data.themeMode;
            if (typeof data.windowTransparency === "number")
                root.windowTransparency = Math.max(0.55, Math.min(1.0, data.windowTransparency));
            if (typeof data.showGrid === "boolean")
                root.showGrid = data.showGrid;
            if (typeof data.mirrorFront === "boolean")
                root.mirrorFront = data.mirrorFront;
            if (typeof data.videoCodec === "string")
                root.videoCodec = data.videoCodec;
            if (typeof data.recordAudio === "boolean")
                root.recordAudio = data.recordAudio;
            if (typeof data.beautyEnabled === "boolean" && !legacy)
                root.beautyEnabled = data.beautyEnabled;
            if (typeof data.beautySmooth === "number")
                root.beautySmooth = Math.max(0, Math.min(100, data.beautySmooth));
            if (typeof data.beautyWhiten === "number")
                root.beautyWhiten = Math.max(0, Math.min(100, data.beautyWhiten));
            if (typeof data.beautyRosy === "number")
                root.beautyRosy = Math.max(0, Math.min(100, data.beautyRosy));
            if (typeof data.beautyFilter === "string")
                root.beautyFilter = data.beautyFilter;
            if (typeof data.stockFilter === "number")
                root.stockFilter = Math.max(-1, Math.min(7, Math.round(data.stockFilter)));
            if (typeof data.stockBokeh === "boolean" && !legacy)
                root.stockBokeh = data.stockBokeh;
            if (typeof data.autoSaveGallery === "boolean")
                root.autoSaveGallery = data.autoSaveGallery;
            if (typeof data.focusSound === "boolean")
                root.focusSound = data.focusSound;
        }
        serialize: () => JSON.stringify({
            "settingsVersion": 2,
            "reduceMotion": root.reduceMotion,
            "springBounce": root.springBounce,
            "themeMode": root.themeMode,
            "windowTransparency": root.windowTransparency,
            "showGrid": root.showGrid,
            "mirrorFront": root.mirrorFront,
            "videoCodec": root.videoCodec,
            "recordAudio": root.recordAudio,
            "beautyEnabled": root.beautyEnabled,
            "beautySmooth": root.beautySmooth,
            "beautyWhiten": root.beautyWhiten,
            "beautyRosy": root.beautyRosy,
            "beautyFilter": root.beautyFilter,
            "stockFilter": root.stockFilter,
            "stockBokeh": root.stockBokeh,
            "autoSaveGallery": root.autoSaveGallery,
            "focusSound": root.focusSound
        }, null, 2)
    }

    function save() {
        store.save();
    }

    function hasSetting(key) {
        return key in root;
    }

    function isDefault(keys) {
        for (const key of keys || []) {
            if (key === "themeMode" && root.themeMode !== "auto")
                return false;
            if (key === "windowTransparency" && Math.abs(root.windowTransparency - 0.82) > 0.001)
                return false;
            if (key === "reduceMotion" && root.reduceMotion !== false)
                return false;
            if (key === "beautyEnabled" && root.beautyEnabled !== false)
                return false;
            if (key === "beautySmooth" && root.beautySmooth !== 45)
                return false;
            if (key === "beautyWhiten" && root.beautyWhiten !== 30)
                return false;
            if (key === "beautyRosy" && root.beautyRosy !== 25)
                return false;
            if (key === "beautyFilter" && root.beautyFilter !== "natural")
                return false;
            if (key === "stockFilter" && root.stockFilter !== -1)
                return false;
            if (key === "stockBokeh" && root.stockBokeh !== false)
                return false;
            if (key === "showGrid" && root.showGrid !== false)
                return false;
            if (key === "videoCodec" && root.videoCodec !== "h264")
                return false;
            if (key === "recordAudio" && root.recordAudio !== true)
                return false;
        }
        return true;
    }

    function resetToDefault(keys) {
        const wanted = keys || Object.keys(root);
        for (const key of wanted) {
            switch (key) {
            case "themeMode":
                root.themeMode = "auto";
                break;
            case "windowTransparency":
                root.windowTransparency = 0.82;
                break;
            case "reduceMotion":
                root.reduceMotion = false;
                break;
            case "beautyEnabled":
                root.beautyEnabled = false;
                break;
            case "beautySmooth":
                root.beautySmooth = 45;
                break;
            case "beautyWhiten":
                root.beautyWhiten = 30;
                break;
            case "beautyRosy":
                root.beautyRosy = 25;
                break;
            case "beautyFilter":
                root.beautyFilter = "natural";
                break;
            case "stockFilter":
                root.stockFilter = -1;
                break;
            case "stockBokeh":
                root.stockBokeh = false;
                break;
            case "showGrid":
                root.showGrid = false;
                break;
            case "videoCodec":
                root.videoCodec = "h264";
                break;
            case "recordAudio":
                root.recordAudio = true;
                break;
            }
        }
        root.save();
    }
}
