#!/usr/bin/env bash
# Build and run the direct-load probe against extracted stock arm64 libraries.
# Intended to run on the ARM64 board, not on x86_64.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
STOCK="${1:-$ROOT/stock}"
OUT="${2:-/tmp/dux-stock-probe}"
rm -rf "$OUT"
mkdir -p "$OUT/shims" "$OUT/logs" "$OUT/libs"
cp -a "$STOCK/libs/." "$OUT/libs/"
python3 "$ROOT/tools/stock-algo-probe/clear_versions.py" "$OUT/libs/"*.so > "$OUT/logs/versions.log"

cc -shared -fPIC -O2 "$ROOT/tools/stock-algo-probe/shim_log.c" -ldl \
  -Wl,-soname,liblog.so -o "$OUT/shims/liblog.so"
for abi in libc libm libdl; do
  cc -shared -fPIC -O2 "$ROOT/tools/stock-algo-probe/shim_abi.c" \
    -Wl,--version-script="$ROOT/tools/stock-algo-probe/abi.map" \
    -Wl,-soname,"$abi.so" -o "$OUT/shims/$abi.so"
done
ln -sf /usr/lib/libEGL.so.1 "$OUT/shims/libEGL.so"
ln -sf /usr/lib/libGLESv2.so.2 "$OUT/shims/libGLESv2.so"
ln -sf /usr/lib/libGLESv2.so.2 "$OUT/shims/libGLESv3.so"
# Android-specific libs are not needed for the arm64 control flow under test;
# keep empty stubs so DT_NEEDED resolves before the real symbol table is used.
ln -sf "$OUT/shims/liblog.so" "$OUT/shims/libandroid.so"
ln -sf "$OUT/shims/liblog.so" "$OUT/shims/libjnigraphics.so"

cc -O2 "$ROOT/tools/stock-algo-probe/probe.c" -ldl -o "$OUT/probe"
export LD_LIBRARY_PATH="$OUT/shims:$OUT/libs${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export LD_PRELOAD="$OUT/shims/liblog.so:/usr/lib/libm.so.6"
"$OUT/probe" "$OUT/libs" 2>&1 | tee "$OUT/logs/probe.log"
