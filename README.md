# Dux Camera

Y900 / Lenovo TB522FU 的原生相机与硬件录像应用，采用 Rust 后端 + Qt Quick/QML 前端（Dux Shell 组件与 matugen 主题），面向低内存、无 ffmpeg/GStreamer 的日常使用。

## 当前能力

- **预览**：通过 Braun 相机服务打开 `ov02b10` / `ov13b10` / `sc820acs`，共享内存帧环读取 800×600 BGRA 预览；QML 插件 `DuxCamera` 用 `QtRhi` 直接上传纹理，不经过 QImage/CPU 拷贝。
- **拍照**：请求 Braun JPEG，保存到 `~/Pictures/DuxCamera/IMG_*.jpg`，显示最近拍摄缩略图，点击缩略图打开 Dux 图库。
- **硬件录像**：直接 V4L2 `/dev/video16`（Iris 编码器）状态化 M2M，NV12 输入 → H.264/HEVC，内置纯 Rust MP4 封装（ftyp/moov/mdat、PTS/DTS、样本表）。无 ffmpeg/GStreamer 子进程。保存到 `~/Videos/DuxCamera/VID_*.mp4`。
- **录像期间拍照**：支持录像中抓拍 JPEG（`camera.shoot` 与录像并行），状态机防止重复触发。
- **UI**：全屏取景 + Dux 玻璃控件，Plain 模式条（夜景/人像/拍照/录像/专业）、变焦 1×/1.5×/2×、前后摄切换、对焦环、构图网格、三摄选择、设置面板（主题/透明度/网格/HEVC/图库刷新）、美颜面板（磨皮/美白/红润/滤镜）。
- **GPU 美颜预览**：`quickshell/Common/Shaders/beauty.frag` → `beauty.frag.qsb`，单 pass 5×5 皮肤蒙版柔化、美白、红润、暖阳/清透滤镜；`beauty_enabled` 关闭或三项为 0 且原生滤镜时走零拷贝原始预览路径。
- **Dux 联动**：`matugen`/Dux 主题、`settings.json` 持久化；拍照后刷新图库。

## 重要边界（当前迭代）

- **美颜目前仅作用于实时预览**；保存的 JPEG 与录像仍是相机原始输出（未把 GPU 美颜烘焙到保存文件/视频）。下一阶段通过原厂闭源算法库或后端 shader 合成接入。
- **录像目前是视频轨 MP4**，音频轨（WCD939x/PipeWire）尚未混入；HEVC/H.264 由 Iris 硬件编码，视频 30 fps。
- **专业模式**当前复用自动拍照链路（未提供手动 ISO/快门/白平衡 UI）；夜景模式同样走拍照链路。
- **闭源算法库**：研究探测表明 ArcSoft、BST、Meishe 等 ARM64 原厂 `.so` 可在 glibc 下通过 ELF 版本改写 + bionic shim + 跳过静态构造函数加载；但 JNI/算法入口接线尚未集成到应用。详见 `docs/stock-algorithm-probe.md`。原厂 `.so` 与模型不随本仓库/包分发。
- 本应用面向 Y900（aarch64）的 Braun 服务；其他机器无 `/dev/video16` 或 Braun 时只能查看 UI。

## 构建

依赖：Rust ≤1.100（`cargo`）、Qt 6（Qt6Quick/Qt6Qml/Qt6Gui/Qt6Core，`moc`、`pkg-config`）、`libdux-qt-runtime.so.0` 运行时、`braun` 服务（实机运行）。

```sh
# 1) Rust 后端
cargo build --release --locked
# 2) QML 预览插件
make -C plugins/duxcameraplugin OUT="$PWD/quickshell/Plugins/DuxCamera/libduxcameraplugin.so"
# 3) 运行（需要 Wayland 会话；自动启动后端 + libdux-qt-runtime）
./target/release/duxcamera run
```

调试/自定义 QML 目录：`duxcamera run -c PATH`；只启动后端：`duxcamera backend [--socket PATH]`；IPC：`duxcamera ipc camera.list`、`duxcamera ipc camera.open id=ov02b10`；命令行硬件验证：`duxcamera list`、`duxcamera photo ov02b10 out.jpg`、`duxcamera record ov02b10 out.mp4 --seconds 3 --codec h264`、`duxcamera enc-test out.h264 --frames 60`。

Arch 打包配方与 ARM64 源缓存流程见 `y900-local-pkgs/packages/dux-camera/`（板端 `build_local.py` 原生构建，不发布公共 CI）。

## 实机验证（2026-12-23，Y900）

- 二进制：`target/release/duxcamera`（aarch64，静态链接 libc/libgcc + QT runtime 动态加载）。
- 后端硬件：`duxcamera list` 枚举 `sc820acs` / `ov13b10` / `ov02b10`；`photo` 生成可打开 JPEG；`record --seconds 3 --codec h264` 与 `hevc` 生成可解析 MP4，Iris 样本 0 丢帧；`enc-test` 通过 `/dev/video16`。
- QML 端到端（真实 backend + 真实相机，offscreen 测试壳跑 `Camera.qml`/`Backend.qml`）：自动连接、打开 `ov02b10`、收到 800×600 预览帧；`Camera.shoot()`→`IMG_*.jpg`（550742 B）；`recording.start/stop`→3.5 s H.264 MP4 `VID_*.mp4`（3940583 B，105 样本，30 fps，0 丢帧）。
- 布局截图（offscreen 软件渲染真实 QML + 合成帧）：主界面、美颜面板、设置面板均验证加载；GPU Shader 路径需在真实 Wayland/GPU 窗口显示时渲染（软件 offscreen 无 ShaderEffect）。
- 原厂库直接加载探测：`libarcsoft_hdr_detection.so`、`libbst_singlebokeh.so`、`libbst_ai_scene_jni.so`、`libjniBstFilter.so`、`libBSTDSLR.so`、`libNvEffectSdkCore.so` 均在 glibc + 改版本 + 跳构造后 `dlopen` 成功（probe_rc=0）；具体 API/JNI 接线见 `docs/stock-algorithm-probe.md`。

## 目录

- `src/`：Rust backend（Braun 协议、共享帧环、V4L2 Iris 编码、MP4、Unix socket JSON 协议）、CLI。
- `native/iris_enc.c`：V4L2 M2M 硬件编码 C 封装。
- `plugins/duxcameraplugin/`：Qt Quick `CameraPreview` 插件（QtRhi/QSG 纹理节点）。
- `quickshell/`：QML UI、服务单例、主题/设置、shader。
- `dux-qml-common/`：Dux QML 公共组件子模块（MIT）。
- `tools/stock-algo-probe/`：原厂闭源库加载探测脚本/探针（不包含原厂二进制）。
- `docs/`：算法探测记录。
