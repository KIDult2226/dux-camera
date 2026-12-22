//@ pragma Env QT_WAYLAND_DISABLE_WINDOWDECORATION=1
//@ pragma Env QSG_RENDER_LOOP=threaded
//@ pragma Env QT_QUICK_CONTROLS_STYLE=Material
//@ pragma UseQApplication
//@ pragma AppId dev.kidult.camera
//@ pragma RenderControl
//@ pragma DiskCache

pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Wayland
import qs.Common
import qs.DCommon.Common as DC
import qs.Modules
import qs.Services

ShellRoot {
    id: root

    readonly property string appId: "dev.kidult.camera"
    readonly property var ownToplevel: {
        const values = ToplevelManager.toplevels?.values ?? [];
        return values.find(toplevel => toplevel.appId === appId) ?? null;
    }

    function showWindow() {
        if (!windowLoader.active) {
            windowLoader.active = true;
            return;
        }
        const item = windowLoader.item;
        if (item)
            item.visible = true;
        if (!ownToplevel)
            return;
        if (ownToplevel.minimized)
            ownToplevel.minimized = false;
        ownToplevel.activate();
    }

    Component.onCompleted: {
        DC.Style.theme = Theme;
        DC.Style.settings = SettingsData;
        DC.I18n.backend = I18n;
        DC.Paths.backend = Paths;
        DC.Log.backend = Log;
        DC.Host.session = SessionService;
        DC.Host.cache = CacheData;
        Quickshell.watchFiles = Quickshell.env("DUXCAMERA_DISABLE_HOT_RELOAD") !== "1";
    }

    Connections {
        target: Backend
        function onShowRequested() {
            root.showWindow();
        }
    }

    LazyLoader {
        id: windowLoader
        active: Quickshell.env("DUXCAMERA_START_HIDDEN") !== "1"
        MainWindow {}
    }
}
