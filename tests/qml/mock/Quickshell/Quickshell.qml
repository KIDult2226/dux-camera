pragma Singleton
import QtQuick

QtObject {
    property var detached: []

    function env(name) {
        return "";
    }

    function execDetached(args) {
        detached.push(args);
        return 0;
    }
}
