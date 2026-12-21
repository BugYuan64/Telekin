//! Telekin Windows 被控端核心库入口。
//!
//! 提供配置、Windows 桌面采集、系统音频回采、键鼠注入和剪贴板同步，
//! 通过 FFmpeg 编码并由 Tokio 和 `webrtc-rs` 驱动远程会话。
//! `telekin_protocol` 定义信令和控制消息，可执行入口负责组装启动参数并驱动信令循环。

pub mod agent_hub;
pub mod audio;
pub mod builtin_agent;
pub mod capture;
pub mod clipboard;
pub mod config;
pub mod desktop_controller;
pub mod display;
pub mod encoder;
pub mod file_transfer;
pub mod gamepad;
pub mod gpu_policy;
pub mod identity;
pub mod input;
pub mod ipc_server;
pub mod media_transport;
pub mod net;
pub mod observation_image;
pub mod rtc;
pub mod service;
pub mod signaling;
pub mod ui_tree;
pub mod vhid;
