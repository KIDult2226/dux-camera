pragma Singleton
pragma ComponentBehavior: Bound

import QtQuick
import QtCore
import Quickshell

Singleton {
    id: root

    readonly property url home: StandardPaths.standardLocations(StandardPaths.HomeLocation)[0]
    readonly property url xdgCache: StandardPaths.standardLocations(StandardPaths.GenericCacheLocation)[0]
    readonly property url cache: `${xdgCache}/dux-camera`
    readonly property url imagecache: `${cache}/imagecache`
    readonly property bool ready: true

    function stringify(path) {
        const raw = String(path ?? "");
        try {
            return decodeURIComponent(raw);
        } catch (e) {
            return raw.replace(/%20/g, " ");
        }
    }

    function strip(path) {
        return stringify(path).replace(/^file:\/\//, "");
    }

    function mkdir(path) {
        const dir = strip(path);
        if (dir)
            Quickshell.execDetached(["mkdir", "-p", dir]);
    }

    function resolveIconPath(iconName) {
        return "";
    }

    function copyPathToClipboard(path) {
        Quickshell.clipboardText = path;
    }

    Component.onCompleted: mkdir(imagecache)
}
