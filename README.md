# Telekin

Telekin 是一个面向多端远程桌面控制的工程项目，核心采用 **WebRTC P2P 打洞（ICE / STUN / TURN）+ 邮箱账号设备自动绑定 + 同账号单设备控制与单被控端互斥独占** 架构，服务端与 Windows 被控端使用 Rust，网页控制端使用 React/TypeScript。

## 客户端下载（GitHub Releases）

可直接从 [Telekin Releases (v0.4.2)](https://github.com/BugYuan64/Telekin/releases/tag/v0.4.2) 单独下载各平台客户端安装包：

| 平台 | 客户端形态 | 直接下载链接 |
| --- | --- | --- |
| **Windows (x64)** | 控/被控一体桌面端（NSIS 安装包，推荐） | [Telekin-v0.4.2-Windows-x64-setup.exe](https://github.com/BugYuan64/Telekin/releases/download/v0.4.2/Telekin-v0.4.2-Windows-x64-setup.exe) |
| **Windows (x64)** | 控/被控一体桌面端（MSI 安装包） | [Telekin-v0.4.2-Windows-x64.msi](https://github.com/BugYuan64/Telekin/releases/download/v0.4.2/Telekin-v0.4.2-Windows-x64.msi) |
| **Android (ARM64 + ARMv7)** | 手机远程控制端（已签名通用 APK） | [Telekin-v0.4.2-Android-universal.apk](https://github.com/BugYuan64/Telekin/releases/download/v0.4.2/Telekin-v0.4.2-Android-universal.apk) |

## 功能与演进阶段

### 已实现（阶段一 + 阶段二 + 阶段三核心解耦架构）
- **Rust 共享协议 (`telekin-protocol`, v2)**：邮箱/密码与设备标识校验、令牌 SHA-256 摘要、账号资料与绑定设备摘要（含在线/离线、当前占用控制端名称与控制态）、WebRTC 双 DataChannel 控制帧及 `already_controlling` / `host_busy` 互斥错误码。
- **Rust 信令与账号服务端 (`telekin-signaling`)**：
  - 基于 **Argon2id** 的邮箱注册、登录、会话令牌签发/过期校验/主动注销与登录失败滑动窗口限流；
  - 原子落盘的持久化账号与设备绑定仓储（`<data_dir>/accounts.json`）；
  - 按账号严格隔离的设备目录与广播（`/api/devices`、`DELETE /api/devices/{host_id}` 与 `/api/ice-servers` 均强制要求 Bearer Token，防止未登录探测设备与 TURN 凭据）；
  - 服务端双重强制执行**「同一账号一次只能控制一台设备」**与**「一台设备同时只能被一个控制端控制」**：同控制端切机支持显式确认后断开旧会话并切换；若目标设备已被其他控制端占用，直接拒绝并返回 `host_busy`（即使携带 `force_switch` 也不允许抢占），直至原控制端释放。
- **Rust Windows 被控端 (`telekin-host`)**：
  - 使用邮箱与密码登录信令服务并**自动将本机绑定至该账号下**，登录成功后自动缓存本地会话令牌供后续重启免密重连；
  - Per-Monitor V2 DPI 感知、DXGI Desktop Duplication / GDI `BitBlt` 抓屏并实时合成 Windows 系统光标（含彩色/Alpha 与经典异或光标，静止帧同样重绘光标）、120ms 轻量级系统光标形态推送（13 类形态）、FFmpeg 自动硬件 H.264 编码（最高 120 FPS / 50 Mbps，`h264_amf` / `h264_nvenc` / `h264_qsv` / `h264_mf` / `libx264`）、WASAPI Loopback 48kHz Opus 音频、`SendInput` 多屏绝对/相对鼠标位移（含亚像素余量累积）、键盘长按连发、Caps/Num/ScrollLock 状态同步、Win32 `KEYEVENTF_UNICODE` 直接文本输入（不覆盖剪贴板）与断连防卡键、Win32 双向剪贴板同步。
- **React + TypeScript 网页控制端 (`apps/web`)**：
  - 邮箱注册与登录界面、登录态持久化与退出登录；
  - 本账号名下绑定设备目录（顶部状态概览 KPI、可折叠绑定命令指南与四态设备卡：本端控制中 / 已被其他控制端占用并锁定 / 在线可连 / 离线已绑定），支持一键连接、解绑设备、同端切机确认条与细腻的视图/卡片/弹窗交互动效；
  - 高阶远程控屏与键鼠/触控体验：可折叠全屏悬浮 HUD（支持顶部边缘移入自动唤出）、多显示器一键切换、4 档画质预设（流畅/均衡/超清/原画高刷 120 FPS）、适应窗口/铺满裁剪/1:1 原画与 1×–4× 缩放平移、弱网自适应降码与自动恢复、Pointer Lock 相对鼠标与全屏系统键透传（`navigator.keyboard.lock()`）、远端光标形态同步与防双光标重影开关、持久化键鼠灵敏度/滚轮速度/自然滚动偏好、锁定键同步与一键重置键鼠、移动端双指捏合缩放/滚轮、右键点按模式、拖拽锁定、粘滞修饰键（`Ctrl`/`Alt`/`Shift`/`Win`）、不覆盖剪贴板的直输 Unicode 文本以及可拖拽贴边快捷悬浮球；
  - 系统音频播放、双向剪贴板面板、实时 RTT/FPS/分辨率/码率/ICE 路径 HUD、自定义 STUN/TURN、固定图标列可折叠/隐藏侧栏及亮暗双主题语义令牌编辑器。
- **Tauri v2 跨端原生客户端 (`apps/web/src-tauri`)**：
  - **Windows 控/被控一体桌面端**：进程内直接嵌入 `telekin-host`，登录后在「我的设备」顶部一键开启/停止本机被控服务（复用当前登录令牌，无需重复输入密码），支持系统托盘常驻、关闭主窗口最小化到托盘保持在线、硬件编码/显示器环境检测及防本机自连保护；
- **Android 原生控制端 (`apps/android` + `crates/telekin-core` + `crates/telekin-ffi`)**：
  - 基于 Jetpack Compose + Rust 跨平台控制端内核（UniFFI 绑定）+ `MediaCodec` 硬件视频解码 + 48kHz Opus 低延迟音频（`minSdk 29` / Android 10+，ARM64 + ARMv7 通用 APK）；
  - 完整对齐网页端高阶远控能力：沉浸鼠标 / 相对触控双模式、虚拟 8 向摇杆与径向技能轮盘及多套键位方案编辑器、可编辑命名快捷键与可中断多步宏引擎、H.264 / HEVC (H.265) / AV1 / 4:4:4 / HDR10 画质与设备能力协商、Android Keystore 加密会话存储（禁止明文回退与明文 `ws://` 传输）及 Android 15 前台服务配额安全退出；
  - **GitHub Actions 双端自动发布 (`.github/workflows/release.yml`)**：推送 `v*` 标签自动并行构建 Windows NSIS/MSI 与 Android 已签名 APK（强制校验 UniFFI 绑定一致性与发布签名 Secrets，拒绝临时自签）并发布带独立下载链接的 GitHub Release。
- **阶段三解耦高阶能力（Windows Service + 虚拟屏/隐私黑屏 + 4:4:4 / HDR10 / H.265 / AV1 媒体管线）**：
  - **Windows Service 与安全桌面接管 (`telekin-host/src/service.rs`)**：提供 `telekin-host service install|uninstall|status|run` 子命令、SCM 生命周期管理、`OpenInputDesktop`/`SetThreadDesktop` 安全桌面切换与动态加载 `sas.dll` 的真实 `SendSAS`（`Ctrl+Alt+Del`），并在 Tauri 桌面端提供权限与服务管理 IPC；
  - **虚拟显示器与零驱动隐私黑屏 (`telekin-host/src/display.rs` + `drivers/telekin-vdd/`)**：探测已安装的 IddCx 虚拟显示器驱动并支持动态分辨率/刷新率切换与断连自动恢复；在 Windows 10 2004+ / Windows 11 上基于 `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` 实现对物理屏全黑、远端 DXGI 正常采集的隐私黑屏与 `Drop` 自动撤幕；另提供独立解耦的 `drivers/telekin-vdd/` UMDF 2 / IddCx 1.4 C++ 驱动参考源码与 WDK 编译签名指南；
  - **4:4:4 / HDR10 / H.265 / AV1 双通道解耦媒体引擎 (`telekin-protocol/src/media_frame.rs` + `telekin-host/src/media_transport.rs` + `apps/web/src/media/`)**：默认保留 WebRTC H.264 4:2:0 零开销通路；当选择 H.264 4:4:4、H.265 10-bit HDR10 或 AV1 时，自动切换至 24 字节小端二进制分片通道 `media_raw`（含 8 MiB 待组装字节预算与防过期丢弃）与浏览器/WebView2 原生 WebCodecs `VideoDecoder` `<canvas>` 渲染器（带实测帧率统计、瞬态关键帧自恢复与失败自动回退）；
  - **AI Agent 全栈接入（二合一观测 + MCP Server + 内置 Agent + 三方互斥与进度总结）**：
    - **二合一桌面观测 (`observation_image.rs` + `ui_tree.rs`)**：纯 Rust 双线性缩放与 JPEG/PNG 压缩（含可选 Set-of-Mark `[eN]` 编号框与缩放坐标等比映射）+ 独立 MTA COM 线程带超时保护的 Windows UIA 控件树采集（自动剪枝、密码框 `IsPassword` 零读取脱敏、健康度路由推荐与 `Sparse`/`TimedOut` 自动视觉降级）；支持 `ClickElement` / `InvokeElement` / `SetElementValue` 原生 UIA Pattern 与像素坐标无缝回退；
    - **严格三方互斥与人工一键抢占 (`agent_hub.rs` + `desktop_controller.rs`)**：宿主级唯一 `AgentControlHub` 强制保证 **「人工 (Human)」「内置 Agent (BuiltinAgent)」「外部 MCP Agent (ExternalAgent)」** 同一时刻最多只有一个持有桌面控制权；人工可随时一键抢回控制权（瞬间中断拖拽与在途大模型请求、释放全部按键并暂停外部 Agent，直至人工显式恢复权限）；
    - **标准 MCP Server (`crates/telekin-mcp` + `ipc_server.rs`)**：实现 MCP `2024-11-05` JSON-RPC 2.0 `stdio` 服务端（暴露 12 个桌面观测/控件树/键鼠/剪贴板/进度汇报工具，支持多模态 `image + text` 返回），经 Windows 命名管道 IPC（默认 `\\.\pipe\telekin-host-ipc`）接入运行中的 `telekin-host` 并具备断连自动释放租约防死锁保护；
    - **主机进程内内置 Agent (`builtin_agent.rs`) 与前端「AI 助手」控制台 (`RemoteAgentDrawer.tsx`)**：无需 MCP/IPC 即可在主机进程内直调 `DesktopController`，支持任意 OpenAI 兼容多模态接口（Claude/OpenAI/Gemini/Qwen-VL/本地 UI-TARS 等）与干跑模式；内置 Agent 与外部 MCP Agent 均实时推送步骤时间线、进度条、通道统计（控件树 vs 视觉）与最终操控总结至网页/桌面/手机端界面。

### 已知部署与环境边界（未内置预编译内核驱动）
- `drivers/telekin-vdd/` 仅提供可编译的 UMDF 2 / IddCx 源码与 INF 模板，仓库不随包分发未签名驱动二进制（需借助 Windows WDK 编译并完成测试签名或微软签名后加载，或配合已签名的社区 IddCx 驱动使用）；
- 真实 UAC 弹窗与锁屏输入密码接管需以管理员权限安装并运行 `TelekinHostService`（`SYSTEM` 权限）；
- 10-bit HDR10 编码当前对桌面 BGRA 帧附加 BT.2020 / PQ 色彩元数据与 10-bit 编码输出，原生 16-bit/10-bit DXGI HDR 桌面采集留作后续增强。

## 实际目录结构

```text
Telekin/
├── .gitignore
├── .github/workflows/release.yml
├── Cargo.toml
├── README.md
├── 项目最终架构.md
├── 阶段步骤实现.md
├── config/
│   ├── host.example.toml
│   └── signaling.example.toml
├── deploy/
│   ├── Dockerfile.prebuilt
│   ├── Dockerfile.server
│   ├── compose.example.yaml
│   ├── telekin.example.caddy
│   └── turnserver.example.conf
├── crates/
│   ├── telekin-protocol/
│   │   ├── Cargo.toml
│   │   └── src/ (lib.rs, agent.rs, auth.rs, control.rs, ice.rs, ipc.rs, media_frame.rs, signaling.rs)
│   ├── telekin-core/
│   │   ├── Cargo.toml
│   │   ├── src/ (lib.rs, auth_http.rs, error.rs, input.rs, session.rs, signaling_ws.rs, types.rs, controller/, media/)
│   │   └── tests/host_loopback.rs
│   ├── telekin-ffi/
│   │   ├── Cargo.toml
│   │   └── src/ (lib.rs, bin/uniffi-bindgen.rs)
│   ├── telekin-signaling/
│   │   ├── Cargo.toml
│   │   ├── src/ (lib.rs, main.rs, accounts.rs, config.rs, http.rs, registry.rs, ws.rs)
│   │   └── tests/signaling_flow.rs
│   ├── telekin-host/
│   │   ├── Cargo.toml
│   │   └── src/ (lib.rs, main.rs, agent_hub.rs, audio.rs, builtin_agent.rs, capture.rs, clipboard.rs, config.rs, desktop_controller.rs, display.rs, encoder.rs, input.rs, ipc_server.rs, media_transport.rs, observation_image.rs, rtc.rs, service.rs, signaling.rs, ui_tree.rs)
│   └── telekin-mcp/
│       ├── Cargo.toml
│       └── src/ (lib.rs, main.rs)
├── drivers/
│   └── telekin-vdd/
│       └── (README.md, TelekinVdd.inf, Driver.h, Driver.cpp)
└── apps/
    ├── android/
    │   ├── build.gradle.kts, settings.gradle.kts, gradlew, gradlew.bat
    │   └── app/ (build.gradle.kts, proguard-rules.pro, src/main/java/, src/main/jniLibs/, src/test/)
    └── web/
        ├── .env.example
        ├── index.html
        ├── package.json
        ├── tsconfig.json
        ├── vite.config.ts
        ├── src-tauri/
        │   ├── Cargo.toml, build.rs, tauri.conf.json
        │   ├── capabilities/default.json
        │   ├── icons/ (Windows/macOS/Android/iOS 全套应用图标)
        │   └── src/ (lib.rs, main.rs, host_service.rs, system_bridge.rs, tray.rs)
        └── src/
            ├── App.tsx, main.tsx, vite-env.d.ts
            ├── __tests__/core.test.ts
            ├── copy/zhCN.ts
            ├── desktop/tauriBridge.ts
            ├── media/ (MediaCodecProbe.ts, MediaFrameAssembler.ts, WebCodecsRenderer.ts)
            ├── protocol/messages.ts
            ├── rtc/ (authApi.ts, signalingClient.ts, remoteSession.ts)
            ├── theme/themeStore.ts
            ├── styles/global.css
            └── components/
                ├── auth/AuthView.tsx
                ├── shell/AppShell.tsx
                ├── devices/ (DevicesView.tsx, LocalHostPanel.tsx)
                ├── remote/ (RemoteViewport.tsx, RemoteFloatingHud.tsx, RemoteDrawers.tsx, RemoteAgentDrawer.tsx, RemoteTouchBar.tsx, RemoteDraggableBall.tsx, RemoteInputMath.ts)
                └── settings/SettingsView.tsx
```

## 环境要求

- **Rust 工具链**：`rustc` / `cargo`（Windows 支持 `x86_64-pc-windows-gnu` + MinGW GCC 或 `x86_64-pc-windows-msvc`）
- **Node.js**：Node.js 20+ 与 `npm`
- **FFmpeg**：用于被控端自动探测显卡硬件编码及系统音频 Opus 编码
- **Android 原生构建（可选，构建 `apps/android` 时需要）**：JDK 17（Gradle 8.9 要求 JDK 17/21）、Android SDK 36、NDK 27.2、`cargo-ndk` 及 Rust Android target（`aarch64-linux-android`、`armv7-linux-androideabi`）

> **Windows GNU 工具链非 ASCII 路径提示**：若仓库所在路径包含中文等非 ASCII 字符，运行任何 `cargo test` / `cargo build` / `cargo ndk` 命令前，请务必将 `CARGO_TARGET_DIR` 指向纯 ASCII 路径（避免 GNU 链接器/输出路径非 UTF-8 报错）：
> ```powershell
> $env:CARGO_TARGET_DIR = "$env:TEMP\telekin-target"
> ```

## 配置模板（非秘密）

- `config/signaling.example.toml`：监听地址、`data_dir` 账号持久化目录、登录限流、令牌有效期与 STUN/TURN 列表（所有密钥与主机使用占位符）。
- `config/host.example.toml`：信令地址 `<SIGNALING_HOST>`、登录邮箱 `<ACCOUNT_EMAIL>`、密码 `<ACCOUNT_PASSWORD>`、设备 ID `<HOST_ID>` 与音视频开关。
- `apps/web/.env.example`：前后端分离部署时的默认信令地址模板。

## 构建、启动与验证

### 1. 构建测试前端与 Rust 后端

```powershell
Set-Location apps/web
npm install
npm run test
npm run build

Set-Location ../..
$env:CARGO_TARGET_DIR = "$env:TEMP\telekin-target"
cargo test --workspace
cargo build --workspace
```

### 1.5 构建与测试 Android 原生控制端 (`apps/android`)

```powershell
# 1. 交叉编译 Rust 控制端核心库（API 29+ / arm64-v8a + armeabi-v7a）
$env:ANDROID_NDK_HOME = "<ANDROID_SDK_DIR>\ndk\27.2.12479018"
$env:CARGO_TARGET_DIR = "$env:TEMP\telekin-target-ndk"
cargo ndk -t arm64-v8a -t armeabi-v7a -P 29 `
  -o apps/android/app/src/main/jniLibs `
  build --release -p telekin-ffi

# 2. 重新生成或校验 UniFFI Kotlin 绑定，并执行 Debug/Release 单测与打包（需 JDK 17）
$env:JAVA_HOME = "<JDK_17_HOME>"
Set-Location apps/android
.\gradlew.bat :app:verifyUniffiBindings :app:testDebugUnitTest :app:testReleaseUnitTest :app:assembleRelease --no-daemon
```

> **发布签名说明**：本地或 CI 打签名 Release 包时，需配置 `TELEKIN_KEYSTORE_PATH` / `TELEKIN_KEYSTORE_PASSWORD` / `TELEKIN_KEY_ALIAS` / `TELEKIN_KEY_PASSWORD`（GitHub Actions 中为 `ANDROID_KEYSTORE_BASE64` 等 Secrets）。CI 缺失签名 Secrets 时会直接失败退出，严禁回退生成临时自签证书。

### 2. 启动信令服务（同时托管网页前端）

```powershell
& "$env:TEMP\telekin-target\debug\telekin-signaling.exe" `
  --listen 0.0.0.0:9000 `
  --data-dir ./data `
  --static-dir apps/web/dist
```

### 3. 在被控 Windows 电脑登录账号并自动绑定

先在网页控制端注册邮箱账号（或在首次启动被控端时追加 `--register`），然后在被控 Windows 上运行：

```powershell
& "$env:TEMP\telekin-target\debug\telekin-host.exe" `
  --signaling-url wss://<SIGNALING_HOST>/ws `
  --email <ACCOUNT_EMAIL> `
  --password <ACCOUNT_PASSWORD> `
  --host-id my-win-pc `
  --display-name "My Windows PC"
```

首次登录成功后，访问令牌会自动缓存到本地会话文件，后续重启同机被控端可省略 `--password` 直接免密重连上线。在网页控制端登录同一邮箱即可在「我的设备」中一键控制在线设备（同一账号一次只能控制一台，切换时支持一键断开旧会话并切至新设备）。

### 4. 接入外部 MCP Agent 或使用内置 AI Agent

- **外部 MCP 客户端（如 Codex / Claude Desktop / Antigravity）**：`telekin-host` 默认监听 Windows 命名管道 `\\.\pipe\telekin-host-ipc`（可通过 `--ipc-pipe` 定制或 `--no-ipc` 关闭）。将 `telekin-mcp.exe` 配为 stdio MCP Server 即可调用 12 个桌面观测（压缩截图 + Windows UIA 控件树）与语义/坐标操控工具，人类可在网页/手机端实时围观进度与总结并随时一键接管：
  ```powershell
  & "$env:TEMP\telekin-target\debug\telekin-mcp.exe" `
    --ipc-pipe "\\.\pipe\telekin-host-ipc" `
    --actor-name "my-mcp-agent"
  ```
- **内置 AI Agent**：在远程桌面工作台点击 **「AI 助手」** 抽屉，输入任务目标并配置 OpenAI 兼容多模态接口（或在被控端设置环境变量 `TELEKIN_AGENT_API_BASE`、`TELEKIN_AGENT_API_KEY`、`TELEKIN_AGENT_MODEL`）即可由主机进程内直接驱动，与外部 MCP Agent 及人工保持严格三方互斥。

### 5. Docker + Caddy 生产部署（含低内存 VPS 方案）

- **标准多阶段构建**：参考 `deploy/Dockerfile.server` 与 `deploy/compose.example.yaml`（需挂载持久化数据卷 `./data:/app/data:rw` 保存账号与设备绑定记录）。
- **低内存 VPS 预编译构建**：在本地使用 `rustup target add x86_64-unknown-linux-musl` + `CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld` 交叉编译静态 Linux 二进制，与 `apps/web/dist` 一同上传至 VPS，通过 `deploy/Dockerfile.prebuilt`（基于 `alpine:latest`）秒级打包。
- **反向代理与 TURN 中继**：按 `deploy/telekin.example.caddy` 配置共享 Caddy 站点并平滑重载；手机 4G/5G 对称型 NAT 场景可启用 `deploy/turnserver.example.conf` 并在云防火墙放行 TCP/UDP `3478` 与中继 UDP 端口段（默认 `49160-49200`）。
