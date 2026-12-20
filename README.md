# Telekin

Telekin 是一个 **Android 控制 Windows 桌面** 的远程桌面工程：内核统一使用 Rust 编写，**无账号登录、无网页控制端、服务端零持久化**，通过 **Windows 展示一次性二维码 + Android 扫码绑定 + Ed25519 设备签名鉴权** 建立 WebRTC P2P/TURN 低延迟远控。

## 核心特性

- **统一 Rust 内核**：协议、配对、Ed25519 签名、信令、WebRTC、抓屏/编码/音频、输入编码、剪贴板与画质策略均在 Rust workspace 中，三端共享同一套 `telekin-protocol` v3。
- **二维码绑定（无账号）**：
  - Windows 被控端生成 `host_id` + Ed25519 密钥对（仅存本机 `%APPDATA%\Telekin\host-identity.json`），展示 `telekin://pair?d=...` 二维码；
  - Android 扫码后生成/使用本机控制端 Ed25519 身份，发起 `PairRequest`；
  - Windows 弹窗选择 **允许本次 / 始终信任 / 拒绝**；「始终信任」写入本机 `trusted-controllers.json`，后续通过挑战签名自动重连；
  - 已绑定电脑列表仅保存在 Android 本机 Keystore 加密存储（`PairingStore`），服务端不保存任何账号、设备目录或配对记录。
- **Android 交互**：
  - 手绘墨线极简风主题（米白纸面、粗墨线、唯一亮蓝强调、手写标题、Lucide 线性图标与极简动效）与桌面端统一；首页扫描二维码绑定（相机预览带矩形二维码锁定框、亮蓝扫描光束、识别成功/等待确认/绑定成功实时反馈、识别后手电筒补光与失败重试），点击已绑定电脑的「进入」；
  - **主页面顶部实时显示电脑窗口**（仅展示，不响应点击），通过「手机全屏横屏观看」按钮进入全屏横屏操控；下方提供**竖屏触摸板**（拖动移指针、轻点左键、长按左键拖拽、双指滚动，底部左右两半为中键/右键按住），鼠标交互统一封装在单例 `MouseController` 中，横竖屏共用；全屏触控板：单指拖动移指针、轻点左键、长按左键按住并可拖动，右下角常驻「右键」「中键」按钮；断开后返回主页面；
  - 完整保留远程核心设置：画质档位（流畅 / 高清 / 超清 / 原画）与帧率（15–60 FPS，解锁最高 120 FPS）、自定义码率/最大宽度、H.264 / H.265 / AV1、4:2:0 / 4:4:4、8-bit / 10-bit HDR10、设备解码能力自动钳制与运行时降级、自适应码率、多显示器切换、触控手势、虚拟鼠标键、PC 键盘与文本输入、剪贴板（纯文本 + 主机富文本/图片回传）、文件传输、Opus 音频与 AEC/静音被控端、隐私黑屏、Ctrl+Alt+Del（SAS）、请求关键帧；
  - **Agent 交互面板**：实时显示人工 / 内置 Agent / 外部 MCP Agent 三方控制权与纪元，支持一键人工接管、外部 MCP 授权开关、内置 Agent 任务派发（目标、观测模式、最大步数、试运行、API 覆盖）、取消任务、进度条/步骤时间线、操控总结与近期任务历史。
- **Windows 被控端**：手绘墨线极简风无边框 Tauri 静态页（无 React/Node，米白纸面、粗墨线、Lucide 图标与极简动效，顶部可拖动并带自定义最小化/关闭到托盘按钮）：窗口带 3px 墨线外框与被控状态页：主界面只保留设备状态、「允许远程连接」开关与「绑定设备」按钮；点击后弹出「设备绑定码」二维码弹窗（倒计时/刷新/复制配对链接，手机扫描后实时显示蓝框扫描线/等待确认/成功动效）；被手机控制时隐藏主界面，显示「正在被操控」与本次连接实时操控时长；已绑定手机、Windows 服务与 Agent/MCP 开关、高级文件目录收进窗口右上角齿轮设置，最小化/关闭按钮贴齐窗口右上角；信令服务器固定内置，编码器固定 auto，**裁剪静态版 FFmpeg 随安装包内置**（用户无需另装）。系统托盘常驻。内核保留 DXGI/GDI 抓屏 + 系统光标合成、全量编码（AMF/NVENC/QSV/MF/x264 与 H.264/H.265 AV1/4:4:4/HDR10 媒体通道）、GPU NV12 转换、WASAPI Loopback + Opus 音频高级模式、SendInput 键鼠/文本/触控输入、剪贴板富文本/图片、文件传输、虚拟显示器/隐私黑屏、Windows 服务/SAS、游戏手柄/虚拟 HID 驱动与 GPU 策略。
- **Agent 辅助远控（保留）**：`telekin-host` 内置 `AgentControlHub`、`DesktopController`、二合一观测（缩放截图 + Windows UIA 控件树）、`builtin_agent` 与 Windows 命名管道 IPC 服务；外部 Agent 可通过独立 crate `telekin-mcp`（MCP `2024-11-05` stdio，12 个桌面观测/控制工具）经 `\\.\pipe\telekin-host-ipc` 接入；人工、内置 Agent、外部 MCP Agent 三方严格互斥，人工可随时一键抢占。
- **服务端零持久化（东京 VPS 可选部署）**：`telekin-signaling` 仅提供 `GET /api/health` 与 `GET /ws`，只在内存维护在线主机/会话/挑战状态并转发信令；无账号、无邮件、无数据库、无设备目录、无静态前端。重启后两端凭本地身份自动重连。

## 目录结构

```text
Telekin/
├── Cargo.toml                     # Rust workspace（protocol / signaling / host / core / ffi / mcp）
├── crates/
│   ├── telekin-protocol/          # 共享协议 v3：pairing QR/Ed25519、signaling、control、quality、ice、agent、ipc、media_frame
│   ├── telekin-signaling/         # 零持久化内存信令/配对中继服务
│   ├── telekin-host/              # Windows 被控端内核：身份/二维码、Agent Hub/IPC/内置 Agent、抓屏/全量编码/音频/输入/剪贴板/文件/虚拟屏/服务/RTC
│   ├── telekin-core/              # 控制端内核：配对、挑战签名、WebRTC Offerer、全量媒体解包、输入编码、Agent/文件/隐私控制
│   ├── telekin-ffi/               # UniFFI 薄绑定（Android Kotlin 调用）
│   └── telekin-mcp/               # 外部 MCP stdio Server（经命名管道接入被测端）
├── apps/
│   ├── android/                   # 原生 Jetpack Compose 控制端（CameraX+ZXing 扫码、MediaCodec、Keystore、Agent 面板）
│   └── windows-host/              # 极简 Tauri 被控端壳（静态 HTML，无 React/Node；服务/能力/Agent 管道管理）
├── drivers/                       # 虚拟显示器（IddCx）驱动脚手架与说明
├── config/                        # signaling / host 示例配置
├── deploy/                        # Docker / Caddy / coturn 模板
└── .github/workflows/release.yml  # Windows Host + Android APK 发布
```

## 构建与测试

### Rust workspace

```powershell
$env:CARGO_TARGET_DIR = "$env:TEMP\telekin-target"   # Windows GNU 非 ASCII 路径建议
cargo test --workspace
cargo build --workspace
```

### Windows 被控端（Tauri 极简壳）

```powershell
cd apps/windows-host
cargo tauri dev            # 开发运行
cargo tauri build --bundles nsis,msi
```

也可直接以命令行方式运行内核或管理 Windows 服务：

```powershell
cargo run -p telekin-host -- --signaling-url wss://<SIGNALING_HOST>/ws
cargo run -p telekin-host -- service install     # 安装 Windows 服务（需管理员）
cargo run -p telekin-host -- service status      # 查看权限/服务/SAS 能力
```

Windows 桌面被控端已将裁剪静态版 FFmpeg 8.1.4（`apps/windows-host/resources/ffmpeg.exe`，约 34.4 MiB，含 H.264/H.265/AV1 软硬件编码器与 libopus）随 Tauri 安装包内置，许可与源码说明位于 `apps/windows-host/resources/FFMPEG_NOTICE.txt` 及 `resources/licenses/`；最终用户无需另装 FFmpeg。直接命令行运行 `telekin-host` 做开发调试时仍可通过 `--ffmpeg-path` 或系统 PATH 指定 FFmpeg。

外部 MCP Agent 工具（可选）：

```powershell
cargo run -p telekin-mcp -- --ipc-pipe '\\.\pipe\telekin-host-ipc'
# 无实体机/独立测试时可使用进程内模拟主机：
cargo run -p telekin-mcp -- --standalone --test-pattern --disable-input
```

### Android 控制端

```powershell
# 1. 交叉编译 Rust 控制内核（API 29+ / arm64-v8a + armeabi-v7a）
$env:CARGO_TARGET_DIR = "$env:TEMP\telekin-target-ndk"
cargo ndk -t arm64-v8a -t armeabi-v7a -P 29 `
  -o apps/android/app/src/main/jniLibs `
  build --release -p telekin-ffi

# 2. 重新生成/校验 UniFFI Kotlin 绑定并构建 APK
cd apps/android
.\gradlew.bat :app:verifyUniffiBindings :app:testDebugUnitTest :app:assembleDebug
```

> 发布签名：需配置 `TELEKIN_KEYSTORE_PATH` / `TELEKIN_KEYSTORE_PASSWORD` / `TELEKIN_KEY_ALIAS` / `TELEKIN_KEY_PASSWORD`（或 CI Secrets `ANDROID_KEYSTORE_BASE64` 等）；缺失时 CI 失败而不会生成临时自签证书。

### 信令服务端

```powershell
cargo run -p telekin-signaling -- --config config/signaling.local.toml
# 或 Docker：docker compose -f deploy/compose.example.yaml up -d
```
`GET /api/health` 返回 `protocol_version: 3`、`persistent_storage: false` 与在线主机数。

## 使用流程

1. 在 Windows 启动 Telekin 被控端（安装包已内置 FFmpeg），自动连接信令服务并显示二维码。
2. Android 首次打开 → 点击「扫码绑定」→ 扫描电脑二维码 → 在 Windows 弹窗选择「允许本次」或「始终信任」。
3. Android 首页显示已绑定电脑，点击「进入」→ 进入主页面（顶部实时显示电脑窗口）。
4. 点击电脑窗口或「手机全屏横屏观看」→ 全屏横屏操控；全屏 HUD 可打开控制中心调整操作手感、完整画质/编解码/帧率/码率/显示器/音频/隐私屏/SAS、剪贴板与文件传输、Agent 控制权与任务。
5. 解绑：Android 首页卡片可解除绑定（本机删除记录并尽力通知电脑端）；Windows 可移除已绑定手机或全部移除。
6. 可选：Windows 界面「Windows 服务与 Host 能力」卡片可安装/卸载 SCM 服务、探测 SAS/虚拟显示器/编码能力；设置中的 IPC 开关控制 `telekin-mcp` 命名管道是否开启。

## 配置模板

- `config/signaling.example.toml`：仅 `listen_addr` 与 `[[ice_servers]]`（无账号/数据库/邮件/静态目录）。
- `config/host.example.toml`：信令地址、显示名、画质/帧率/码率、编码器、音频/剪贴板/文件接收目录、GPU 策略、Agent IPC 管道、FFmpeg 路径、二维码有效期。
- `deploy/`：Docker 镜像（无前端构建）、Compose（无 data 卷）、Caddy（HTTPS/WSS 反代）、coturn 模板。
- **TURN 端口**：跨网络连接需在云服务商防火墙放行 UDP `3478`（TURN 监听）与 UDP `49160-49200`（coturn 中继端口段），来源 `0.0.0.0/0`；当前 `webrtc-ice 0.12` 只使用 TURN over UDP（`turn:...?transport=udp`），不支持 TURN TCP/TLS。仅放行 TCP 80/443 时，手机与电脑在不同网络下会因缺少 relay 候选而连接失败。

## 说明

- 协议版本 v3 为二维码配对/设备签名版本，与旧 v2 账号版不兼容；升级后需重新扫码绑定。
- 已移除：旧版网页控制端 `apps/web`、账号注册/登录/在线设备目录、服务端数据库/邮件/数据卷、Android 键位映射/虚拟摇杆/技能轮盘/宏/快捷指令等按确认精简的交互功能。
- 已保留并恢复：Agent 辅助远控栈（主机 `AgentControlHub`/`desktop_controller`/`builtin_agent`/`observation_image`/`ui_tree`/`ipc_server` + `telekin-mcp` + Android Agent 面板）、Windows 服务/SAS、虚拟显示器/隐私屏、文件传输、剪贴板富文本/图片、WASAPI 高级音频、游戏手柄/虚拟 HID、驱动与 GPU 策略、HEVC/AV1/4:4:4/HDR10/WebCodecs 媒体通道。
- 服务端部署：2026-12-19 已按零持久化架构重新部署东京 VPS 生产实例（仅重建 `telekin-signaling`，保留原 ICE/TURN 配置与共享反代，未重启 `telekin-coturn` 与 Caddy）；健康检查返回 `protocol_version=3`、`persistent_storage=false`，旧 `/` 与 `/api/devices` 返回 404。
