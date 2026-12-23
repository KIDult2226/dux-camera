# Third-party notices

Dux Camera is MIT-licensed. It dynamically uses the following components; none
of the proprietary Lenovo/ZUI camera binaries are included in this repository.

- **dux-qml-common** (`dux-qml-common/`, git submodule): MIT License,
  Copyright (c) 2025-2026 Avenge Media LLC. Provides the shared Dux QML
  components, theme bindings, `DSocket`, and `JsonStore`.
- **libdux-qt-runtime / quickshell** (runtime dependency, not vendored):
  LGPL-3.0-only. `duxcamera run` loads `libdux-qt-runtime.so.0` through
  `libloading` and passes the bundled QML tree to `dqr_main`.
- **Qt 6** (runtime dependency, not vendored): Qt6Quick/Qt6Qml/Qt6Gui/Qt6Core,
  dynamically linked by `libduxcameraplugin.so`.
- **Rust crates** (see `Cargo.lock`): `libc` (MIT/Apache-2.0), `libloading`
  (ISC), `serde` / `serde_json` (MIT/Apache-2.0), `zbus` and its transitive
  dependencies (MIT). Cargo downloads them from crates.io at build time.
- **Braun** (runtime service, not vendored): local TB522FU camera daemon. This
  app talks to it over the Braun control/stream protocol; it does not link
  Braun code.
- **PipeWire / PulseAudio** (`libpulse`, `libpulse-simple` runtime
  dependencies, not vendored): default capture source for AAC audio recording,
  used through `native/audio_enc.c` under LGPL-2.1.
- **FDK AAC** (`libfdk-aac`, runtime dependency, not vendored): AAC-LC
  encoder through its C API; Fraunhofer FDK AAC license (BSD-style).
- **libjpeg-turbo** (`libturbojpeg`, runtime dependency, not vendored):
  JPEG decode/encode for beauty baking; BSD-3-Clause/IJG/zlib license.
- **Iris V4L2 encoder** (`/dev/video16`): kernel driver interface, accessed
  directly with Linux V4L2 IOCTLs from `native/iris_enc.c`.
- **Stock algorithm libraries** (`libarcsoft_*`, `libBST*`, `libbst_*`,
  `libNvEffectSdkCore.so`, etc.): proprietary Lenovo/ZUI binaries. They are
  **not shipped** with Dux Camera. `tools/stock-algo-probe/` is research
  tooling that operates on copies supplied locally by the device owner; see
  `docs/stock-algorithm-probe.md` for the compatibility findings.
- **Beauty shader** (`quickshell/Common/Shaders/beauty.frag`): original
  clean-room GLSL written for this project; no vendor shader or model asset is
  copied. The CPU bake (`native/beauty.c`) is a clean-room reimplementation of
  the same formulas using the same constants.
- **Beauty CPU filter** (`native/beauty.c`): original code; uses
  `libjpeg-turbo` for JPEG I/O and floats only, no vendor assets.
