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

`duxcamera-bst` adds direct C/C++ bridges for the BST libraries:

- **Scene** (`libBSTDSLR.so` + `libbst_ai_scene_jni.so` + `control_param_DSLR_test_encode.txt`):
  `duxcamera-bst scene ... --frame-type 0 --init-entries safe`; runs the stock
  `BstAISceneCore` on an 800x600 NV12 preview frame (larger frames are
  downscaled). `algo.detect_scene` returns scene ID 0..10 with the stock
  Chinese labels (15/other = 未识别); UI polls it every 12 s while streaming.
- **Single-camera bokeh** (`libBSTSingleAIBokeh.so` + `libbst_singlebokeh.so` +
  `bstsinglebokeh/{bst_aibokeh.cfg,BSTAI_still}` + `face.xml`): `BstSingleBokeh::init/setParam/doProcess`
  with `--frame-type 1 --init-entries safe`. A built-in Rust Haar evaluator
  reads the stock `assets/face.xml` (no OpenCV dependency), groups overlapping
  windows, and passes `[x,y,w,h]` face rects to `setParam`; no-face returns
  `-100` and the photo worker keeps the original. No-face is tested on the
  public astronaut image (auto 1 face on 512 and 1600x1200; output background
  blurred, face sharp) and on a real Y900 3264x2448 still (0 faces -> ret -100).
- **Photo pipeline order**: bokeh face detection runs on the decoded original
  NV12 before the stock filter, then the selected filter is applied to the
  bokeh result. This avoids filter tone shifts creating Haar false positives.
- **Stock filter** (`libBSTFilter.so` + `bst/filter/bst_filter_config.cfg`):
  `bstFilterInit` / `bstProcessFilter` with NV12 input/output, `filter-no`
  0..7 (stock effect IDs 1..8, `BstFilterMap` + 100 - 100) and stock strength
  10. Filter runs in `camera.shoot` only when a stock filter is selected.
  **Photo-only boundary**: filter/bokeh are not applied to video or live preview.

Photo post-processing (`stock::process_photo_stock`) decodes the saved JPEG to
NV12 (`native/beauty.c`), runs the optional stock filter then bokeh, and
re-encodes at JPEG quality 95. Under qemu user-mode OpenMP in the stock filter
crashes in `__emutls_get_address`; `duxcamera-bst` supports `DUXCAMERA_BST_NO_OMP=1`
to patch `GOMP_parallel` to a direct call, and the backend sets it for filter
helper spawns (still uses the same LUTs, single-threaded).

## Not yet done

- Meishe beauty (`libNvEffectSdkCore.so`) remains direct-load / `JNI_OnLoad`
  probed only; no JavaVM/effect parameter plumbing yet.
- Static C++ constructors are still skipped for the private library copies;
  BST bokeh/scene need selective `.init_array` entries (`safe`), while the
  filter path works without them.
- The clean-room GPU beauty shader in `quickshell/Common/Shaders/beauty.frag`
  remains independent of these binaries; stock filter/bokeh are photo-only.
- Stock scene IDs 15/unknown map to 未识别; 8/10/11 labels come from the stock
  `str_bst_ai_scene_*` resource table and still need real-scene confirmation.

## Reproduce

Only run on copies of stock libraries extracted locally from the device
owner's firmware; do not commit them.

```sh
# On the board, with stock libs copied to /tmp/dux-stock-probe/libs
./tools/stock-algo-probe/run-probe.sh
```
