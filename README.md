> [!IMPORTANT]
> **Y900 / TB522FU / SM8750 project** — maintained by [KIDult2226](https://github.com/KIDult2226) · part of the [Y900 / TB522FU Linux porting hub](https://github.com/KIDult2226/y900-porting).
>
> **Compared with upstream/original:** self-built application (no upstream fork); replaces the stock camera flow with a low-memory Rust + Qt Quick/QML Dux camera using Braun and Iris directly.
>
> **通用 / Universal**
> - Rust backend + Qt Quick/QML Dux UI with matugen theming; `QtRhi` preview texture upload without QImage copies; pure-Rust MP4 muxer; no ffmpeg/GStreamer child processes; ROI focus state machine; clean-room live beauty/bokeh pipeline and optional stock algorithm bridge.
>
> **Y900 / 8E (SM8750) 专用 / specific**
> - Y900 Braun services (`ov02b10`/`ov13b10`/`sc820acs`), `/dev/video16` Iris hardware H.264/HEVC recording, AAC audio via PulseAudio + libfdk-aac, live stock beauty/bokeh, ArcSoft HDRD/BST filters and Meishe front-beauty broker; 3x tablet controls, recording + still capture, front-mirror control; validated on Y900.
>
> **Branch**: `main` (packaged commit `8cf420e`) · **Public repo**: [`KIDult2226/dux-camera`](https://github.com/KIDult2226/dux-camera) · **Release**: [`y900-device-support-20261230`](https://github.com/KIDult2226/y900-porting/releases/tag/y900-device-support-20261230) (`dux-camera-0.1.0.r47.g8cf420e-1-aarch64.pkg.tar.zst`); firmware and stock `.so` assets are not redistributed.

---

# Dux Camera

Y900 / Lenovo TB522FU 的原生相机与硬件录像应用，采用 Rust 后端 + Qt Quick/QML 前端（Dux Shell 组件与 matugen 主题），面向低内存、无 ffmpeg/GStreamer 的日常使用。

## 当前能力

- **预览**：通过 Braun 相机服务打开 `ov02b10` / `ov13b10` / `sc820acs`，共享内存帧环读取 800×600 BGRA 预览；QML 插件 `DuxCamera` 用 `QtRhi` 直接上传纹理，不经过 QImage/CPU 拷贝。
- **拍照**：请求 Braun JPEG，保存到 `~/Pictures/DuxCamera/IMG_*.jpg`，显示最近拍摄缩略图，点击缩略图用系统默认图库/图片查看器（`xdg-open`）打开该照片。
- **硬件录像**：直接 V4L2 `/dev/video16`（Iris 编码器）状态化 M2M，NV12 输入 → H.264/HEVC，内置纯 Rust MP4 封装（ftyp/moov/mdat、PTS/DTS、样本表）。无 ffmpeg/GStreamer 子进程。保存到 `~/Videos/DuxCamera/VID_*.mp4`。
- **录像音频**：默认从 PipeWire/PulseAudio 默认输入源采集 48 kHz 立体声（`libpulse-simple` 直接进程内采集），`libfdk-aac` 编码 AAC-LC 128 kbps，写入 MP4 第二轨（mp4a/esds）；设置面板可关闭（`recordAudio`，关闭后仅视频轨）；CLI `record` 默认带音频，可用 `--no-audio` 关闭。
- **录像期间拍照**：支持录像中抓拍 JPEG（`camera.shoot` 与录像并行），状态机防止重复触发。
- **对焦反馈**：后端按 Braun `Opened.lens`（媒体图 `MEDIA_ENT_F_LENS` + `V4L2_CID_FOCUS_ABSOLUTE`）区分镜头。`lens:true`（如 OV13B10）时点击 ROI 把归一化坐标发给 Braun `Focus(x,y)` 对比度扫描，聚焦环持续显示「正在对焦扫描…」，Braun 无完成回包，12 s 未确认显示「对焦未确认 · 扫描超时」，绝不伪造锁定成功；发送失败显示「对焦失败」。`lens:false`（OV02B10/SC820ACS）返回 `fixed_focus:true`，显示 1.5 s 聚焦环与「定焦镜头 · 已锁定」说明。
- **UI**：全屏取景 + Dux 玻璃控件，Plain 模式条（夜景/人像/拍照/录像/专业）、变焦 1×/1.5×/2×、前后摄切换、对焦环、构图网格、三摄选择、设置面板（主题/透明度/网格/HEVC/录音/图库刷新）、美颜面板（磨皮/美白/红润/滤镜/原图对照）。相机列表每 2.5 s 刷新：有 `facing=back, role=main`（OV13B10）时自动优先选择，主摄晚到时从自动选中的副摄/前摄升级；手动切换后不再被刷新覆盖；OV02B10 显示为「后置副摄」或按 `role=ultrawide` 显示「后置超广角」，不冒充主摄。
- **实时美颜预览**：后端 `LiveStockProcessor` 对每帧 BGRA 先做 3×3 可分离亮度降噪（`dx_denoise_bgra`，仅平滑亮度并保留 3/8 原始亮度细节，色度 R-Y/B-Y 不变，不跨边缘渗色），再应用 `native/beauty.c` 的皮肤蒙版柔化、美白、红润；默认 `natural` 不做全画面暖色/饱和度偏移，非皮肤像素保持不变，只有显式暖阳/清透滤镜才加全局 look。预览与录像共用同一处理帧；`beauty_enabled` 关闭或三项为 0 且无滤镜时不计算，「原图对照」开关同时停用美颜、降噪、虚化与原厂滤镜用于干净对照。QML 负责显示与美颜面板调节，不再叠加旧 `beauty.frag` shader。
- **实时人像虚化**：预览/录像由 `serve-bokeh` 常驻 worker 用原厂 `face.xml` Haar 人脸框驱动快速分离式背景虚化（人脸框后台线程刷新，约 10–13 ms/帧），避免原厂 `BSTAI_still` CPU 模型 125–250 ms/帧阻塞 30 fps 预览与 Iris 录像；拍照仍由 `duxcamera-bst bokeh` 调用原厂 `BstSingleBokeh`（`BSTAI_still`）完整处理。
- **美颜烘焙**：保存 JPEG 时用 `libjpeg-turbo` 解码/重编码，按与预览相同的皮肤蒙版/柔化/美白/红润/滤镜公式处理（`native/beauty.c`，-O3 -ffast-math）；录像使用 live 管线的同一处理后帧，不再重复烘焙。
- **Dux 联动**：`matugen`/Dux 主题、`settings.json` 持久化；拍照后刷新图库。
- **前置镜像（与 Droidloom/原生一致）**：Droidloom Camera2 HAL 把 Braun 已镜像的前置预览水平翻转回 sensor 正向再交给 Android，Android 相机 app 在预览显示层自行镜像；本机 `braun` 的前置预览与 JPEG 本身均为镜像（上游 phonewave 已改为只镜像预览、不镜像照片）。Dux 直接消费 Braun 原生帧，因此默认 `mirrorFront=true` 保持 Braun 原生镜像，预览、录像、照片、美颜、虚化、原厂滤镜与对焦坐标系一致；设置面板「前置镜像」关闭时，后端在帧环/录像、拍照 JPEG（turbojpeg）统一水平翻转，并把 Braun `Focus(x,y)` 的 x 映射为 `1-x`。`camera.open`/`camera.mirror` 携带 `mirror_front`，`camera.opened` 返回 `facing`。

## 重要边界（当前迭代）

- **专业/夜景模式**：Braun 服务当前协议仅有 `Open/Close/Focus/Zoom/Shoot/Release`，没有手动 ISO/快门/白平衡/曝光补偿或夜景多帧输入；因此专业/夜景模式仍复用自动拍照/录像链路，未伪造传感器手动参数。
- **录像分辨率**：Braun 预览帧固定 800×600（sensor 1600×1200），当前 MP4 视频轨为 800×600@30fps；更高分辨率录像需要 Braun/ISP 提供更大帧或直接走 CamX/ISP 管线。
- **美颜处理代价**：照片为 CPU 单张处理（1600×1200 级，几百毫秒内）；实时预览 1600×1200 美颜用可分离 3-tap 实现，-O3 -ffast-math 后板端实测与关闭时同为约 22 fps；关闭美颜退回首帧原始链路。
- **录像音频同步**：音频与视频轨起点相差约几十毫秒（PulseAudio 首帧缓冲延迟），未写入 edit list 精确剪辑；播放器可正常播放。
- **闭源算法库**：ArcSoft HDRD（`algo.detect_hdr`）已接线；BST AI 场景（`algo.detect_scene`，预览 800×600）、单摄虚化（人像拍照/人像与录像实时预览与录像）和原厂滤镜 0..7（Cool/Film/Fresh/LOMO/New York/Pink/Sakura/Sunny，预览/拍照/录像）已接入 `duxcamera-bst` 持久 worker；预览人脸检测 `algo.detect_faces` 返回归一化框并叠加到 QML 画面；Meishe 原厂美颜已通过 `duxcamera-meishe` 隔离 helper 接线（最小 JNIEnv/EGL surfaceless/许可证/资产包管线），由系统相机 broker 对所有非 Dux 前摄调用统一应用；Dux 仍保有自己的可调 clean-room 参数。原厂 `.so`/模型/许可证不随包分发，见 `docs/stock-algorithm-probe.md`。
- 本应用面向 Y900（aarch64）的 Braun 服务；其他机器无 `/dev/video16` 或 Braun 时只能查看 UI。


## 原厂算法接线与专业控制

- **ArcSoft HDRD**（`libarcsoft_hdr_detection.so` + `libmpbase.so`）：已通过 `src/stock.rs` + `src/bin/duxcamera-stock.rs` 接入 `algo.status` / `algo.detect_hdr` IPC，并在 QML 中显示原始分数/类别，可用于 HDR 场景提示。原厂库不随包分发；把固件解包目录传给 `duxcamera stock-prepare <SRC_DIR>`，它会在 `~/.local/share/dux-camera/stock/{libs,assets}` 生成清除 Android ELF 版本引用的私有库副本（BST/ArcSoft 继续跳过 bionic 静态构造，Meishe 保留其 libc++ 构造以便美颜初始化），并复制 BST/Meishe 所需模型、LUT 与许可证（shim 由包安装到 `/usr/lib/dux-camera/stock-shims`）。也可用 `DUXCAMERA_STOCK_DIR` 覆盖目录。
- **BST AI 场景 / 单摄虚化 / 原厂滤镜**：`src/bin/duxcamera-bst.rs` 直接调用原厂 C/C++ 入口：`BstAISceneCore`（预览场景 ID 0..10 + 未识别）、`BstSingleBokeh`（人像 mode 拍照/预览/录像，未检测到人脸保留原图）、`bstFilterInit/bstProcessFilter`（滤镜 0..7，原厂强度 10）。后端在预览相机线程通过 `serve-filter` / `serve-bokeh` 持久 worker 处理 NV12 帧并发布到共享帧环，录像复用同一处理后帧；拍照仍在保存 JPEG 后按需处理。BST 预览内置人脸检测读取 `assets/face.xml`（Rust Haar）；`duxcamera-bst faces` 与后端 `algo.detect_faces` 每 850 ms 采样预览帧，QML 在 `CameraPreviewSurface` 叠加人脸框。录像在慢速效果（人脸虚化约 110–150 ms/帧）下会用上一帧补齐时间戳，保持 MP4 与音频时长正确。预览虚化使用 still 模型（原厂 preview 模型 CPU 路径返回 -9）；滤镜约 4–5 ms/帧，无脸虚化约 10 ms/帧。Meishe 美颜仍未接线。
- **专业/夜景**：需配套新版 `braun`（`2026.12.23.r16+`）的 `Controls` 协议扩展。`camera.controls` IPC 支持手动快门（微秒）、模拟增益、手动白平衡色温，以及自动 EV 补偿；专业模式面板提供手动开关、EV、快门、ISO、白平衡控制，夜景模式调用 `ev=+0.8` 让 Braun 自动曝光与其 16 帧包围合成变亮。旧版 Braun 会拒绝或忽略该扩展。
- **录像分辨率**：Braun `PREVIEW_CELLS` 提升到 2048 后，前置 SC820ACS 预览/录像为 1632×1224@30fps（Iris 硬件 H.264/HEVC，2 秒 60 帧 0 丢帧实测），后置 OV02B10 仍为 800×600（2×2 cell 预览设计的上限；全传感器 1600×1200 预览需另写逐像素 demosaic shader）。

## 构建

依赖：Rust ≤1.100（`cargo`）、Qt 6（Qt6Quick/Qt6Qml/Qt6Gui/Qt6Core，`moc`、`pkg-config`）、`libdux-qt-runtime.so.0` 运行时、`braun` 服务（实机运行）、`libpulse`/`libpulse-simple`、`libfdk-aac`、`libturbojpeg`。

```sh
# 1) Rust 后端
cargo build --release --locked
# 2) QML 预览插件
make -C plugins/duxcameraplugin OUT="$PWD/quickshell/Plugins/DuxCamera/libduxcameraplugin.so"
# 3) 运行（需要 Wayland 会话；自动启动后端 + libdux-qt-runtime）
./target/release/duxcamera run
```

调试/自定义 QML 目录：`duxcamera run -c PATH`；只启动后端：`duxcamera backend [--socket PATH]`；IPC：`duxcamera ipc camera.list`、`duxcamera ipc camera.open id=ov02b10`；命令行硬件验证：`duxcamera list`、`duxcamera photo ov02b10 out.jpg`、`duxcamera record ov02b10 out.mp4 --seconds 3 --codec h264`、`duxcamera enc-test out.h264 --frames 60`。

主机侧检查（不需要相机/板端）：`cargo check --locked`、`cargo test --locked`、`tests/qml/run.sh`（Qt6 offscreen + mock Backend 验证 Camera.qml 主摄选择/手动保持/对焦状态/原图对照/人脸框清洗/缩略图 `xdg-open`）。`src/stock.rs` 与 `src/face_haar.rs` 的公开样张测试由 `DUXCAMERA_TEST_FACE_BGRA` / `DUX_FACE_XML` 等环境变量启用。

Arch 打包配方与 ARM64 源缓存流程见 `y900-local-pkgs/packages/dux-camera/`（板端 `build_local.py` 原生构建，不发布公共 CI）。

## 实机验证（2026-12-23，Y900）

- 二进制：`target/release/duxcamera`（aarch64，静态链接 libc/libgcc + QT runtime 动态加载）。
- 后端硬件：`duxcamera list` 枚举 `sc820acs` / `ov13b10` / `ov02b10`；`photo` 生成可打开 JPEG；`record --seconds 3 --codec h264` 与 `hevc` 生成可解析 MP4，Iris 样本 0 丢帧；`enc-test` 通过 `/dev/video16`。
- QML 端到端（真实 backend + 真实相机，offscreen 测试壳跑 `Camera.qml`/`Backend.qml`）：自动连接、打开 `ov02b10`、收到 800×600 预览帧；`Camera.shoot()`→`IMG_*.jpg`（550742 B）；`recording.start/stop`→3.5 s H.264 MP4 `VID_*.mp4`（3940583 B，105 样本，30 fps，0 丢帧）。
- 音频+美颜后端实测（真实 backend、相机、Iris、PulseAudio、libfdk-aac、libjpeg-turbo，2026-12-23 迭代）：
  - 照片：raw `890992 B` 对比美颜烘焙 `507299 B`（同为 1600×1200，同一 JPEG 量化表，像素均值差 R/G/B `8.14/5.66/10.65`；美颜照片事件 `beauty:true`，raw `beauty:false`）。
  - 录像：`recording.start` 带 `audio:true` + `beauty:{enabled:true,smooth:45,whiten:30,rosy:25,filter:"natural"}` → 3.233 s、97 帧 H.264 800×600@30fps、0 丢帧、`beauty:true`；MP4 第二轨为 AAC-LC 48 kHz stereo 128 kbps、148 帧、3.157 s；`ffprobe` 识别 `aac (LC)`；`volumedetect` mean `-44.1 dB` / max `-11.4 dB`。
  - HEVC+音频 CLI：2.033 s、61 帧 HEVC Main + 91 帧 AAC；`--no-audio`：1.033 s 仅 H.264 视频轨。
- 布局截图（offscreen 软件渲染真实 QML + 合成帧）：主界面、美颜面板、设置面板均验证加载；GPU Shader 路径需在真实 Wayland/GPU 窗口显示时渲染（软件 offscreen 无 ShaderEffect）。
- 原厂库直接加载探测：`libarcsoft_hdr_detection.so`、`libbst_singlebokeh.so`、`libbst_ai_scene_jni.so`、`libjniBstFilter.so`、`libBSTDSLR.so`、`libNvEffectSdkCore.so` 均在 glibc + 改版本 + 跳构造后 `dlopen` 成功（probe_rc=0）；具体 API/JNI 接线见 `docs/stock-algorithm-probe.md`。

## 目录

- `src/`：Rust backend（Braun 协议、共享帧环、V4L2 Iris 编码、MP4、Unix socket JSON 协议）、CLI。
- `native/iris_enc.c`：V4L2 M2M 硬件编码 C 封装。
- `native/audio_enc.c`：PulseAudio/PipeWire 采集 + FDK AAC-LC 编码 C 封装。
- `native/beauty.c`：与预览 shader 同公式的 CPU 美颜烘焙 + turbojpeg JPEG 读写。
- `plugins/duxcameraplugin/`：Qt Quick `CameraPreview` 插件（QtRhi/QSG 纹理节点）。
- `quickshell/`：QML UI、服务单例、主题/设置、shader。
- `dux-qml-common/`：Dux QML 公共组件子模块（MIT）。
- `tools/stock-algo-probe/`：原厂闭源库加载探测脚本/探针（不包含原厂二进制）。
- `docs/`：算法探测记录。
