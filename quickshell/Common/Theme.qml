pragma Singleton
pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Io
import qs.DCommon.Common
import "../DCommon/Common/StockTheme.js" as StockTheme
import "../DCommon/Common/Accents.js" as Accents
import "../DCommon/Common/Tonal.js" as Tonal

// Theme follows Dux Modular Shell's published Material colors and typography.
// DMS writes ~/.cache/dms/dms-colors.json and dms-typography.json; older DMS
// used ~/.cache/DankMaterialShell. Without DMS the bundled StockTheme is used.
Singleton {
    id: root

    readonly property string themeMode: SettingsData.themeMode
    property bool useLegacyDmsCache: false
    property var matugenColors: ({})
    property bool colorsLoaded: false
    property var typography: ({})
    property bool typographyLoaded: false

    readonly property string homeDir: {
        const home = Quickshell.env("HOME");
        return home && home !== "" ? home : "/home";
    }
    readonly property string xdgCacheDir: {
        const flatpakId = Quickshell.env("FLATPAK_ID");
        if (!flatpakId || flatpakId === "")
            return Quickshell.env("XDG_CACHE_HOME") || (homeDir + "/.cache");
        const hostXdg = Quickshell.env("HOST_XDG_CACHE_HOME");
        if (hostXdg && hostXdg !== "")
            return hostXdg;
        return homeDir + "/.cache";
    }
    readonly property string dmsColorsPath: xdgCacheDir + (useLegacyDmsCache ? "/DankMaterialShell" : "/dms") + "/dms-colors.json"
    readonly property string dmsTypographyPath: xdgCacheDir + "/dms/dms-typography.json"

    readonly property bool isLightMode: {
        if (themeMode === "light")
            return true;
        if (themeMode === "dark")
            return false;
        if (matugenColors && matugenColors.mode)
            return matugenColors.mode === "light";
        return false;
    }

    readonly property var base: StockTheme.getPreset("purple", isLightMode)

    function dmsColor(key, fallback) {
        const mode = isLightMode ? "light" : "dark";
        const colors = matugenColors && matugenColors.colors;
        const current = colors && colors[mode];
        if (current && current[key])
            return current[key];
        return fallback;
    }

    // Color roles consumed by DCommon's Style singleton.
    readonly property color primary: dmsColor("primary", base.primary)
    readonly property color primaryText: dmsColor("on_primary", base.primaryText || "#000000")
    readonly property color primaryContainer: dmsColor("primary_container", base.surfaceContainerHigh || base.surfaceContainer)
    readonly property color secondary: dmsColor("secondary", base.secondary || base.primary)
    readonly property color secondaryContainer: dmsColor("secondary_container", base.surfaceContainerHigh || base.surfaceContainer)
    readonly property color tertiary: dmsColor("tertiary", base.primary)
    readonly property color tertiaryContainer: dmsColor("tertiary_container", base.surfaceContainerHigh || base.surfaceContainer)
    readonly property color surface: dmsColor("surface", base.surface)
    readonly property color surfaceText: dmsColor("on_surface", base.surfaceText)
    readonly property color surfaceVariant: dmsColor("surface_variant", base.surfaceVariant)
    readonly property color surfaceVariantText: dmsColor("on_surface_variant", base.surfaceVariantText)
    readonly property color surfaceTint: dmsColor("surface_tint", base.surfaceTint || primary)
    readonly property color surfaceBright: dmsColor("surface_bright", base.surfaceContainerHighest || base.surface)
    readonly property color surfaceDim: dmsColor("surface_dim", base.surface)
    readonly property color background: dmsColor("background", base.surface)
    readonly property color backgroundText: dmsColor("on_background", base.surfaceText)
    readonly property color outline: dmsColor("outline", base.outline)
    readonly property color outlineVariant: dmsColor("outline_variant", base.outline)
    readonly property color surfaceContainerLowest: dmsColor("surface_container_lowest", base.surface)
    readonly property color surfaceContainerLow: dmsColor("surface_container_low", base.surfaceContainer)
    readonly property color surfaceContainer: dmsColor("surface_container", base.surfaceContainer)
    readonly property color surfaceContainerHigh: dmsColor("surface_container_high", base.surfaceContainerHigh)
    readonly property color surfaceContainerHighest: dmsColor("surface_container_highest", base.surfaceContainerHighest)
    readonly property color inverseSurface: dmsColor("inverse_surface", "#E6E0E9")
    readonly property color inverseOnSurface: dmsColor("inverse_on_surface", "#322F35")
    readonly property color scrim: dmsColor("scrim", "#000000")
    readonly property color error: dmsColor("error", base.error)
    readonly property color errorText: dmsColor("on_error", "#000000")
    readonly property color errorContainer: dmsColor("error_container", "#8C1D18")
    readonly property color errorContainerText: dmsColor("on_error_container", "#F9DEDC")
    readonly property color warning: base.warning || "#FF9800"
    readonly property color info: base.info || "#2196F3"
    readonly property color success: base.success || "#4CAF50"
    // QML parses `on<Role>` declarations as signal handlers when they carry a
    // binding; DCommon's Style (and Dux Files) assign these roles through
    // Binding elements instead.
    property color onSurface
    property color onSurfaceVariant
    property color onPrimary
    property color onPrimaryContainer
    property color onSecondaryContainer
    property color onTertiaryContainer
    property color onError
    property color onErrorContainer
    property color onSelectedContainer
    readonly property real windowTransparency: Math.max(0.55, Math.min(1.0, SettingsData.windowTransparency))
    readonly property bool translucentWindows: windowTransparency < 0.999
    readonly property real floatingWindowTransparency: windowTransparency
    readonly property real popupTransparency: windowTransparency
    readonly property real tonalTintAlpha: 0.16
    readonly property real groupedListGap: 3
    readonly property real groupedListInnerRadius: 4
    readonly property real groupedListOuterRadius: 20

    function withAlpha(c, a) {
        return Qt.rgba(c.r, c.g, c.b, Math.max(0, Math.min(1, a)));
    }

    readonly property var surfaceLadder: Tonal.surfaceLadder(surface, surfaceContainerLow, surfaceContainer, surfaceContainerHigh, surfaceContainerHighest)
    readonly property var accents: Accents.derive(primary, isLightMode, null)
    function accent(name) {
        return accents[name] ?? null;
    }

    readonly property color windowSurface: withAlpha(surfaceLadder.host, windowTransparency)
    readonly property color floatingWindowSurface: windowSurface
    readonly property color paneSurface: withAlpha(surfaceLadder.card, Math.min(1, windowTransparency + 0.08))
    readonly property color paneSurfaceStrong: withAlpha(surfaceLadder.card, Math.min(1, windowTransparency + 0.14))
    readonly property color floatingPillSurface: withAlpha(surfaceContainerHigh, isLightMode ? 0.92 : 0.88)
    readonly property color cardSurface: surfaceLadder.card
    readonly property color chipSurface: surfaceLadder.chip
    readonly property color hostSurface: surfaceLadder.host
    readonly property color edgeColor: withAlpha(outlineVariant, isLightMode ? 0.35 : 0.22)
    readonly property color onSurface_12: withAlpha(surfaceText, 0.12)
    readonly property color onSurface_38: withAlpha(surfaceText, 0.38)

    readonly property list<QtObject> roleBindings: [
        Binding {
            target: root
            property: "onSurface"
            value: root.surfaceText
        },
        Binding {
            target: root
            property: "onSurfaceVariant"
            value: root.surfaceVariantText
        },
        Binding {
            target: root
            property: "onPrimary"
            value: root.primaryText
        },
        Binding {
            target: root
            property: "onPrimaryContainer"
            value: root.dmsColor("on_primary_container", root.surfaceText)
        },
        Binding {
            target: root
            property: "onSecondaryContainer"
            value: root.dmsColor("on_secondary_container", root.surfaceText)
        },
        Binding {
            target: root
            property: "onTertiaryContainer"
            value: root.dmsColor("on_tertiary_container", root.surfaceText)
        },
        Binding {
            target: root
            property: "onError"
            value: root.errorText
        },
        Binding {
            target: root
            property: "onErrorContainer"
            value: root.errorContainerText
        },
        Binding {
            target: root
            property: "onSelectedContainer"
            value: root.surfaceText
        }
    ]

    // Typography and shape following DMS where available.
    property real fontScale: typographyLoaded && typography.fontScale ? typography.fontScale : 1.0
    property string defaultFontFamily: typographyLoaded && typography.fontFamily ? typography.fontFamily : Fonts.sans
    property string defaultMonoFontFamily: typographyLoaded && typography.monoFontFamily ? typography.monoFontFamily : Fonts.mono
    property string defaultDisplayFontFamily: typographyLoaded && typography.displayFontFamily ? typography.displayFontFamily : Fonts.display
    readonly property real fontSizeXSmall: Math.round(fontScale * 10)
    readonly property real fontSizeSmall: Math.round(fontScale * 12)
    readonly property real fontSizeMedium: Math.round(fontScale * 14)
    readonly property real fontSizeLarge: Math.round(fontScale * 16)
    readonly property real fontSizeXLarge: Math.round(fontScale * 20)
    readonly property real fontSizeXXLarge: Math.round(fontScale * 28)
    readonly property real fontSizeDisplay: Math.round(fontScale * 36)
    readonly property real fontSizeDisplayLarge: Math.round(fontScale * 57)
    readonly property bool reduceMotion: SettingsData.reduceMotion
    readonly property real selectedContainerTint: 0.2

    readonly property var springSpecs: ({
        "fastSpatial": [800, 33.9],
        "defaultSpatial": [380, 31.2],
        "slowSpatial": [200, 22.6],
        "fastEffects": [3800, 123.3],
        "defaultEffects": [1600, 80],
        "slowEffects": [800, 56.6]
    })
    readonly property var springDampingScales: [1.22, 1.0, 0.82]
    readonly property int springBounce: 1

    function springPreset(name) {
        const spec = springSpecs[name] || springSpecs.defaultSpatial;
        const dampingScale = name.endsWith("Spatial") ? (springDampingScales[springBounce] ?? 1) : 1;
        return {
            "stiffness": spec[0],
            "damping": spec[1] * dampingScale,
            "mass": 1
        };
    }

    function elevationOffsetXFor(level, direction, fallback) {
        return level?.offsetX ?? 0;
    }

    function elevationOffsetYFor(level, direction, fallback) {
        return level?.offsetY ?? (fallback ?? 0);
    }

    function elevationShadowColor(level) {
        return Qt.rgba(0, 0, 0, level?.alpha ?? 0.3);
    }

    function elevationAmbient(level) {
        return {
            "blurPx": (level?.blurPx ?? 0) * 1.75,
            "spreadPx": 1,
            "alpha": (level?.alpha ?? 0.3) * 0.5
        };
    }

    FileView {
        id: colorsView
        path: root.dmsColorsPath
        blockLoading: false
        watchChanges: true
        printErrors: false

        onLoaded: {
            try {
                const text = colorsView.text();
                if (!text)
                    return;
                root.matugenColors = JSON.parse(text);
                root.colorsLoaded = true;
            } catch (e) {
                console.warn("dux-camera: ignoring unreadable DMS colors:", e);
                root.colorsLoaded = false;
            }
        }

        onFileChanged: colorsView.reload()

        onLoadFailed: function (error) {
            if (!root.useLegacyDmsCache) {
                root.useLegacyDmsCache = true;
                return;
            }
            root.colorsLoaded = false;
        }
    }

    FileView {
        id: typographyView
        path: root.dmsTypographyPath
        blockLoading: false
        watchChanges: true
        printErrors: false

        onLoaded: {
            try {
                const text = typographyView.text();
                if (!text)
                    return;
                root.typography = JSON.parse(text);
                root.typographyLoaded = true;
            } catch (e) {
                root.typographyLoaded = false;
            }
        }

        onFileChanged: typographyView.reload()

        onLoadFailed: function (error) {
            root.typographyLoaded = false;
        }
    }
}
