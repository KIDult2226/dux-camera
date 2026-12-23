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
| `libNvEffectSdkCore.so` (Meishe) | loads with clear_versions + shims; `JNI_OnLoad`; keep init_array |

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
  10. Applied in `camera.shoot` and live preview/video.
- **Live preview + video**: the backend runs persistent `duxcamera-bst
  serve-filter` and `serve-bokeh` helper processes (one per engine, lazy
  spawned on `camera.effects`). Each camera frame is released back to Braun
  immediately, converted BGRA->NV12, processed (bokeh first, then filter),
  converted NV12->BGRA, published to the shared preview ring, and forwarded to
  the hardware recorder. `camera.effects` updates the active filter/bokeh
  configuration without reopening the camera. The helper reserves a duplicate
  protocol fd and redirects stock-library stdout logs to stderr so library
  `printf` output cannot desync the binary protocol.
  - Filter worker: ~4–5 ms per 600x800/800x600 frame.
  - Bokeh worker (live): stock Haar face boxes on a background thread plus a
    bounded separable background blur (~10–13 ms/frame after the initial
    detection) so preview/video stay at camera rate. Photo bokeh still uses
    the stock `BSTAI_still` CPU model (~125–250 ms/frame).
    The stock `BSTAI_preview` model returns -9 on the CPU render path; its
    texture-preview path (`isTexPreview=true` plus GL input/output texture
    IDs) requires a GLES context and the stock texture pipeline. A standalone
    GLES 3.2 harness reached `BSTAIBokehPrepare` but crashed inside Mesa
    gallium before producing output, so live preview intentionally uses the
    bounded blur until that stock GPU path is re-verified.
  - Recorder timestamps: when effects lower the frame delivery rate, the
    recorder repeats the previous NV12 frame until the next camera frame
    reaches the wall-clock target at the requested fps, keeping MP4 duration
    and AAC edit-list alignment correct.
  - QML: `camera.effects` is sent after camera open and on mode/stock-filter/
    bokeh changes; photo filter is selectable in 拍照/人像/专业 etc, bokeh is
    enabled in 人像 and 录像 modes.

Photo post-processing (`stock::process_photo_stock`) decodes the saved JPEG to
NV12 (`native/beauty.c`), runs bokeh then the optional stock filter, and
re-encodes at JPEG quality 95. Under qemu user-mode OpenMP in the stock filter
crashes in `__emutls_get_address`; `duxcamera-bst` supports `DUXCAMERA_BST_NO_OMP=1`
to patch `GOMP_parallel` to a direct call, and the backend sets it for filter
helper spawns (still uses the same LUTs, single-threaded).

## Wired: Meishe stock front beauty (2026-12-24)

`native/meishe.c` is an isolated helper (`duxcamera-meishe`) that loads the
private `libNvEffectSdkCore.so` copy (cleared bionic symbol versions; its
libc++ static constructors are kept, unlike the older probe) with a small
clean-room fake JNIEnv implementing the Context/PackageManager/
SharedPreferences/ByteBuffer/ClassLoader callbacks the SDK touches during
license verification and rendering. The helper provides:

- Android asset shim (`AAssetManager_open/read/seek` backed by
  `DUXCAMERA_STOCK_ASSETS`), license verification via `com_zui_camera.lic`,
  `nativeInit`, `nativeCreateEffectRenderCore`, `nativeCreateVideoEffect("Beauty")`.
- EGL surfaceless GLES 3.2 render core (`EGL_PLATFORM=surfaceless`, freedreno
  Adreno 830), running the stock `Beauty` effect in the exact NV21/limited
  range/Rec.601 capture-buffer path (`nativeRenderEffectWithBuffer`).
- Per-frame `Strength` (smooth), `Whitening`, `Reddening` parameters from the
  system beauty profile; `Default Beauty Enabled=false`, `Whitening Lut
  Enabled=true` as the stock `MeisheEffect.setGeneralBeautySupport` path.
- Binary stdio protocol carrying NV21 frames (BT.601 conversion happens in
  `src/nv12.rs`/`native/beauty.c`); `src/meishe.rs` spawns it lazily for the
  front camera and stops it when the front stream closes. Broker falls back
  to the clean-room formula only if the stock helper/libs/assets are missing.
- Native bionic/glibc shim additions: filesystem-backed AAsset manager,
  `nl_langinfo` guard for libc++ locale, and a 56-byte bionic
  `pthread_attr_t` side table translated to glibc's 64-byte attr at
  `pthread_create`.

The stock beauty helper applies to every non-Dux front-camera caller through
`org.braun`/v4l2/PipeWire/DroidLoom; Dux keeps its own adjustable clean-room
parameters (it sends the broker Configure override). Runtime benchmark of the
stock effect (excluding pipe/copy): 800x600 ~4-5 ms/frame, 1632x1224 ~6 ms/frame,
helper RSS ~95-100 MB while active and exits with the front stream. Dux
live/photo clean-room beauty remains available as the app's free-parameter
path; Meishe's own preview texture path is not used because the capture
buffer path already works headlessly and avoids the earlier Mesa texture crash.

## Not yet done

- Live bokeh with a detected face is CPU-bound (~7 fps at 800x600); recording
  fills gaps with repeated frames, so the video's effective face-bokeh update
  rate is lower than 30 fps. The 600x800 OV02B10 preview is processed at its
  native preview size.
- Meishe beauty parameters beyond Strength/Whitening/Reddening (face shape,
  big eyes, AI beauty presets, Meishe filters) remain unwired; TB522FU's
  `MEISHE_BEAUTY` feature uses the basic beauty strength path.
- Static C++ constructors are still skipped for the private library copies;
  BST bokeh/scene need selective `.init_array` entries (`safe`), while the
  filter path works without them.
- Stock scene IDs 15/unknown map to 未识别; 8/10/11 labels come from the stock
  `str_bst_ai_scene_*` resource table and still need real-scene confirmation.

## Reproduce

Only run on copies of stock libraries extracted locally from the device
owner's firmware; do not commit them.

```sh
# On the board, with stock libs copied to /tmp/dux-stock-probe/libs
./tools/stock-algo-probe/run-probe.sh
```
