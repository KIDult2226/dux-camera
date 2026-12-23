#!/usr/bin/env bash
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

cp -a "$root/tests/qml/mock/." "$tmp/"
cp "$root/quickshell/Services/Camera.qml" "$tmp/qs/Services/Camera.qml"
cp "$root/tests/qml/tst_camera.qml" "$tmp/tst_camera.qml"

if [ -x /usr/lib/qt6/bin/qmltestrunner ]; then
    runner=/usr/lib/qt6/bin/qmltestrunner
else
    runner=$(command -v qmltestrunner)
fi

QT_QPA_PLATFORM=offscreen QML_IMPORT_PATH="$tmp" "$runner" -input "$tmp/tst_camera.qml" "$@"
