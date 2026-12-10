# Telekin

Telekin 是一个面向多端远程桌面控制的工程项目，核心采用 **WebRTC P2P 打洞（ICE / STUN / TURN）+ 邮箱账号设备自动绑定 + 同账号单设备控制与单被控端互斥独占** 架构，服务端与 Windows 被控端使用 Rust，网页控制端使用 React/TypeScript。

## 功能与演进阶段

### 已实现（阶段一：网页版增强 MVP + 邮箱账号体系）
- **Rust 共享协议 (`telekin-protocol`, v2)**：邮箱/密码与设备标识校验、令牌 SHA-256 摘要、账号资料与绑定设备摘要（含在线/离线、当前占用控制端名称与控制态）、WebRTC 双 DataChannel 控制帧及 `already_controlling` / `host_busy` 互斥错误码。
- **Rust 信令与账号服务端 (`telekin-signaling`)**：
  - 基于 **Argon2id** 的邮箱注册、登录、会话令牌签发/过期校验/主动注销与登录失败滑动窗口限流；
  - 原子落盘的持久化账号与设备绑定仓储（`<data_dir>/accounts.json`）；
  - 按账号严格隔离的设备目录与广播（`/api/devices`、`DELETE /api/devices/{host_id}` 与 `/api/ice-servers` 均强制要求 Bearer Token，防止未登录探测设备与 TURN 凭据）；
  - 服务端双重强制执行**「同一账号一次只能控制一台设备」**与**「一台设备同时只能被一个控制端控制」**：同控制端切机支持显式确认后断开旧会话并切换；若目标设备已被其他控制端占用，直接拒绝并返回 `host_busy`（即使携带 `force_switch` 也不允许抢占），直至原控制端释放。
- **Rust Windows 被控端 (`telekin-host`)**：
  - 使用邮箱与密码登录信令服务并**自动将本机绑定至该账号下**，登录成功后自动缓存本地会话令牌供后续重启免密重连；
  - Per-Monitor V2 DPI 感知、DXGI Desktop Duplication 抓屏（自动回退 GDI `BitBlt`，另含 `--test-pattern`）、FFmpeg 自动硬件 H.264 编码（`h264_amf` / `h264_nvenc` / `h264_qsv` / `h264_mf` / `libx264`）、WASAPI Loopback 48kHz Opus 音频、`SendInput` 多屏键鼠注入与断连防卡键、Win32 双向剪贴板同步。
- **React + TypeScript 网页控制端 (`apps/web`)**：
  - 邮箱注册与登录界面、登录态持久化与退出登录；
  - 本账号名下绑定设备目录（顶部状态概览 KPI、可折叠绑定命令指南与四态设备卡：本端控制中 / 已被其他控制端占用并锁定 / 在线可连 / 离线已绑定），支持一键连接、解绑设备、同端切机确认条与细腻的视图/卡片/弹窗交互动效；
  - PC 键鼠与手机直触/触控板双模式、系统音频播放、双向剪贴板面板、实时 RTT/FPS/分辨率/码率/ICE 路径 HUD、自定义 STUN/TURN、固定图标列可折叠/隐藏侧栏及亮暗双主题语义令牌编辑器。

### 规划中（尚未实现）
- **阶段二**：基于 **Tauri v2** 复用 `apps/web` 与 `telekin-protocol` 打包 Windows 桌面控制端与 Android App 控制端。
- **阶段三**：Windows Service 锁屏/UAC 接管、IddCx 虚拟显示器驱动、H.265/AV1 与 4:4:4 色度采样扩展。

## 实际目录结构

```text
Telekin/
├── .gitignore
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
│   │   └── src/ (lib.rs, auth.rs, control.rs, ice.rs, signaling.rs)
│   ├── telekin-signaling/
│   │   ├── Cargo.toml
│   │   ├── src/ (lib.rs, main.rs, accounts.rs, config.rs, http.rs, registry.rs, ws.rs)
│   │   └── tests/signaling_flow.rs
│   └── telekin-host/
│       ├── Cargo.toml
│       └── src/ (lib.rs, main.rs, audio.rs, capture.rs, clipboard.rs, config.rs, encoder.rs, input.rs, rtc.rs, signaling.rs)
└── apps/
    └── web/
        ├── .env.example
        ├── index.html
        ├── package.json
        ├── tsconfig.json
        ├── vite.config.ts
        └── src/
            ├── App.tsx, main.tsx, vite-env.d.ts
            ├── __tests__/core.test.ts
            ├── copy/zhCN.ts
            ├── protocol/messages.ts
            ├── rtc/ (authApi.ts, signalingClient.ts, remoteSession.ts)
            ├── theme/themeStore.ts
            ├── styles/global.css
            └── components/
                ├── auth/AuthView.tsx
                ├── shell/AppShell.tsx
                ├── devices/DevicesView.tsx
                ├── remote/RemoteViewport.tsx
                └── settings/SettingsView.tsx
```

## 环境要求

- **Rust 工具链**：`rustc` / `cargo`（Windows 支持 `x86_64-pc-windows-gnu` + MinGW GCC 或 `x86_64-pc-windows-msvc`）
- **Node.js**：Node.js 20+ 与 `npm`
- **FFmpeg**：用于被控端自动探测显卡硬件编码及系统音频 Opus 编码

> **Windows GNU 工具链路径提示**：若项目目录含中文等非 ASCII 字符，构建前请设置纯 ASCII 构建目录：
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

### 4. Docker + Caddy 生产部署（含低内存 VPS 方案）

- **标准多阶段构建**：参考 `deploy/Dockerfile.server` 与 `deploy/compose.example.yaml`（需挂载持久化数据卷 `./data:/app/data:rw` 保存账号与设备绑定记录）。
- **低内存 VPS 预编译构建**：在本地使用 `rustup target add x86_64-unknown-linux-musl` + `CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld` 交叉编译静态 Linux 二进制，与 `apps/web/dist` 一同上传至 VPS，通过 `deploy/Dockerfile.prebuilt`（基于 `alpine:latest`）秒级打包。
- **反向代理与 TURN 中继**：按 `deploy/telekin.example.caddy` 配置共享 Caddy 站点并平滑重载；手机 4G/5G 对称型 NAT 场景可启用 `deploy/turnserver.example.conf` 并在云防火墙放行 TCP/UDP `3478` 与中继 UDP 端口段（默认 `49160-49200`）。
