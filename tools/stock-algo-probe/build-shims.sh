#!/usr/bin/env bash
# Build the clean-room bionic/version shim used when dlopen-ing the stock
# ArcSoft HDRD library outside an Android runtime. These are our own sources
# from this directory, not vendor binaries.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
DEST="${1:?usage: build-shims.sh DEST_DIR}"
mkdir -p "$DEST"
CC="${CC:-cc}"
"$CC" -shared -fPIC -O2 -pthread "$HERE/shim_log.c" -ldl -Wl,-soname,liblog.so -o "$DEST/liblog.so"
for abi in libc libm libdl; do
  "$CC" -shared -fPIC -O2 "$HERE/shim_abi.c" \
    -Wl,--version-script="$HERE/abi.map" \
    -Wl,-soname,"$abi.so" -o "$DEST/$abi.so"
done
ln -sf /usr/lib/libEGL.so.1 "$DEST/libEGL.so"
ln -sf /usr/lib/libGLESv2.so.2 "$DEST/libGLESv2.so"
ln -sf /usr/lib/libGLESv2.so.2 "$DEST/libGLESv3.so"
ln -sf liblog.so "$DEST/libandroid.so"
ln -sf liblog.so "$DEST/libjnigraphics.so"
