# Stock algorithm library direct-load probe

Goal: determine whether the stock Lenovo/ZUI camera algorithm `.so` files can
be loaded and called directly on Y900 Linux/glibc instead of reverse
engineering or rewriting them.

## Result (2026-12-23, Y900 aarch64)

All probed ARM64 libraries `dlopen` successfully in a glibc process after:

1. Clearing Android ELF symbol versions (`.gnu.version` / `.gnu.version_r`
   references to `LIBC`/`LIBM`/`LIBDL`/`LIBLOG`/`LIBANDROID`) with
   `clear_versions.py`.
2. Providing a small bionic compatibility shim (`shim_log.c`, `shim_abi.c`)
   for `__android_log_*`, `__sF`/stdio, `__system_property_get`,
   `__pthread_cleanup_push/pop`, etc. This shim is not a replacement for
   bionic; it only covers the symbols these libraries reference.
3. Zeroing `DT_INIT_ARRAYSZ` with `skip_init_array.py` on test copies. The
   stock libraries' C++/TFLite static constructors call bionic-specific
   runtime pieces and crash in `dlopen` if executed. The exported C/JNI entry
   points can still be resolved afterwards.

Probed libraries:

| Library | Result |
|---|---|
| `libarcsoft_hdr_detection.so` | loads; exports `ARC_HDRD_Init/Process/Uninit/GetVersion` |
| `libbst_singlebokeh.so` | loads; JNI + `lcaf::BstSingleBokehCore::init/process` + `BSTAIBokehInit/Render` |
| `libbst_ai_scene_jni.so` | loads; JNI + `BSTAISceneInit/Render` |
| `libjniBstFilter.so` | loads; JNI + `bstFilterInit/bstProcessFilter` |
| `libBSTDSLR.so` | loads; `BSTAISceneInit/Render/GetVersion` |
| `libNvEffectSdkCore.so` (Meishe) | loads with the above + cleanup stubs; `JNI_OnLoad` |

`probe.c` reports `LOAD OK` for all six and exits 0 when run with the shim
preloaded. Process exit must use `_exit` (or skip destructors), because
skipped constructors leave destructor state invalid.

## Wired: ArcSoft HDRD (2026-12-23)

`src/bin/duxcamera-stock.rs` + `src/stock.rs` run `ARC_HDRD_Init/Process/Uninit`
in an isolated helper process (LD_LIBRARY_PATH shims + LD_PRELOAD log shim, then
`_exit` to skip broken destructors). The wrapper mirrors the stock JNI
`HDRPreviewYuv` call: format `0x802` two-plane Y/UV (`width,height`), output
`uint32_t out[2]` scores and a class int. Dux Camera's `algo.detect_hdr` IPC
feeds the current 800x600 preview frame; verified on Y900 (init=0, process=0,
~4 ms/frame, raw score returned).

`duxcamera stock-prepare SRC_DIR` creates patched private copies in
`~/.local/share/dux-camera/stock/libs`; package ships clean-room shims in
`/usr/lib/dux-camera/stock-shims`.

## Not yet done

- BST AI scene / single bokeh / filter and Meishe beauty: only direct-load
  probed; JNI entry points still need their native object/context and asset
  plumbing (or C++ ABI shims) reconstructed.
- Constructors are still skipped for test copies; a proper bionic-compatible
  init is needed only if a library's algorithm state requires static C++
  constructors (ArcSoft HDRD works without them; see above).
- The clean-room GPU beauty shader in `quickshell/Common/Shaders/beauty.frag`
  is the current preview implementation; it is independent of these binaries.

## Reproduce

Only run on copies of stock libraries extracted locally from the device
owner's firmware; do not commit them.

```sh
# On the board, with stock libs copied to /tmp/dux-stock-probe/libs
./tools/stock-algo-probe/run-probe.sh
```
