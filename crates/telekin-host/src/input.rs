//! Windows 键鼠输入注入与防卡键管理模块。
//!
//! 职责：
//! - 将控制端归一化坐标 `(0.0..=1.0)` 精确映射到目标显示器在 Windows 虚拟桌面中的绝对坐标；
//! - 将 Web 标准 `KeyboardEvent.code` 物理键码转换为 Win32 虚拟键码与硬件扫描码；
//! - 跟踪仍按下的键鼠输入，供失焦释放请求、会话断开和注入器析构时清理；
//! - 同步 Caps Lock、Num Lock 和 Scroll Lock 的开关状态；
//! - 支持 `disabled` 观摩模式，并在切屏后按新的显示器坐标映射指针。
//!
//! 相对指针位移保留亚像素余量，Unicode 文本通过键盘事件输入。
//! 使用 `telekin_protocol` 的键鼠数据和显示器描述，通过 Win32 `SendInput` 注入。
//! DataChannel 的消息解析、输入路由和断连处理由 WebRTC 会话负责。

use std::collections::{BTreeMap, HashSet};

use telekin_protocol::{
    MAX_TOUCH_POINTS, MonitorInfo, MouseButtonKind, TouchEventPhase, TouchPoint,
    clamp_normalized_coord, sanitize_touch_points,
};

const DEFAULT_TOUCH_PRESSURE: u32 = 512;
const DEFAULT_TOUCH_RADIUS: i32 = 8;

/// 虚拟桌面边界矩形（多显示器环境下 `left`/`top` 可能为负数）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VirtualDesktopBounds {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

/// 单个 Web `KeyboardEvent.code` 对应的 Win32 键盘映射。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WinKeyMapping {
    pub vk: u16,
    pub scan: u16,
    pub extended: bool,
}

/// 将目标显示器内的归一化坐标 `(nx, ny)` 映射为 Win32 `SendInput` 绝对虚拟桌面坐标 `[0, 65535]`。
///
/// 使用 `MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK` 时，Win32 坐标系覆盖整个虚拟桌面矩形。
pub fn map_normalized_to_virtual_desktop(
    nx: f64,
    ny: f64,
    monitor: &MonitorInfo,
    desktop: VirtualDesktopBounds,
) -> (i32, i32) {
    let cx = clamp_normalized_coord(nx);
    let cy = clamp_normalized_coord(ny);

    let mon_w = monitor.width.max(1) as f64;
    let mon_h = monitor.height.max(1) as f64;
    let pixel_x = monitor.left as f64 + cx * (mon_w - 1.0);
    let pixel_y = monitor.top as f64 + cy * (mon_h - 1.0);

    let desk_w = desktop.width.max(2) as f64;
    let desk_h = desktop.height.max(2) as f64;

    let norm_x = ((pixel_x - desktop.left as f64) / (desk_w - 1.0)).clamp(0.0, 1.0);
    let norm_y = ((pixel_y - desktop.top as f64) / (desk_h - 1.0)).clamp(0.0, 1.0);

    (
        (norm_x * 65535.0).round() as i32,
        (norm_y * 65535.0).round() as i32,
    )
}

/// 将目标显示器内的归一化坐标 `(nx, ny)` 映射为物理虚拟桌面像素坐标（兼容多屏负原点）。
pub fn map_normalized_to_monitor_pixel(nx: f64, ny: f64, monitor: &MonitorInfo) -> (i32, i32) {
    let cx = clamp_normalized_coord(nx);
    let cy = clamp_normalized_coord(ny);
    let mon_w = monitor.width.max(1) as f64;
    let mon_h = monitor.height.max(1) as f64;
    let pixel_x = monitor
        .left
        .saturating_add((cx * (mon_w - 1.0)).round() as i32);
    let pixel_y = monitor
        .top
        .saturating_add((cy * (mon_h - 1.0)).round() as i32);
    (pixel_x, pixel_y)
}

/// 将 Web `KeyboardEvent.code` 映射为 Win32 虚拟键码、扫描码和扩展键标记。未知键码返回 `None`。
pub fn map_web_code_to_win_key(code: &str) -> Option<WinKeyMapping> {
    let m = |vk: u16, scan: u16, extended: bool| Some(WinKeyMapping { vk, scan, extended });
    match code {
        // 字母键 A-Z
        "KeyA" => m(0x41, 0x1E, false),
        "KeyB" => m(0x42, 0x30, false),
        "KeyC" => m(0x43, 0x2E, false),
        "KeyD" => m(0x44, 0x20, false),
        "KeyE" => m(0x45, 0x12, false),
        "KeyF" => m(0x46, 0x21, false),
        "KeyG" => m(0x47, 0x22, false),
        "KeyH" => m(0x48, 0x23, false),
        "KeyI" => m(0x49, 0x17, false),
        "KeyJ" => m(0x4A, 0x24, false),
        "KeyK" => m(0x4B, 0x25, false),
        "KeyL" => m(0x4C, 0x26, false),
        "KeyM" => m(0x4D, 0x32, false),
        "KeyN" => m(0x4E, 0x31, false),
        "KeyO" => m(0x4F, 0x18, false),
        "KeyP" => m(0x50, 0x19, false),
        "KeyQ" => m(0x51, 0x10, false),
        "KeyR" => m(0x52, 0x13, false),
        "KeyS" => m(0x53, 0x1F, false),
        "KeyT" => m(0x54, 0x14, false),
        "KeyU" => m(0x55, 0x16, false),
        "KeyV" => m(0x56, 0x2F, false),
        "KeyW" => m(0x57, 0x11, false),
        "KeyX" => m(0x58, 0x2D, false),
        "KeyY" => m(0x59, 0x15, false),
        "KeyZ" => m(0x5A, 0x2C, false),

        // 主键盘数字 0-9
        "Digit1" => m(0x31, 0x02, false),
        "Digit2" => m(0x32, 0x03, false),
        "Digit3" => m(0x33, 0x04, false),
        "Digit4" => m(0x34, 0x05, false),
        "Digit5" => m(0x35, 0x06, false),
        "Digit6" => m(0x36, 0x07, false),
        "Digit7" => m(0x37, 0x08, false),
        "Digit8" => m(0x38, 0x09, false),
        "Digit9" => m(0x39, 0x0A, false),
        "Digit0" => m(0x30, 0x0B, false),

        // 功能键 F1-F12
        "F1" => m(0x70, 0x3B, false),
        "F2" => m(0x71, 0x3C, false),
        "F3" => m(0x72, 0x3D, false),
        "F4" => m(0x73, 0x3E, false),
        "F5" => m(0x74, 0x3F, false),
        "F6" => m(0x75, 0x40, false),
        "F7" => m(0x76, 0x41, false),
        "F8" => m(0x77, 0x42, false),
        "F9" => m(0x78, 0x43, false),
        "F10" => m(0x79, 0x44, false),
        "F11" => m(0x7A, 0x57, false),
        "F12" => m(0x7B, 0x58, false),

        // 标点与编辑键
        "Enter" => m(0x0D, 0x1C, false),
        "Escape" => m(0x1B, 0x01, false),
        "Backspace" => m(0x08, 0x0E, false),
        "Tab" => m(0x09, 0x0F, false),
        "Space" => m(0x20, 0x39, false),
        "Minus" => m(0xBD, 0x0C, false),
        "Equal" => m(0xBB, 0x0D, false),
        "BracketLeft" => m(0xDB, 0x1A, false),
        "BracketRight" => m(0xDD, 0x1B, false),
        "Backslash" => m(0xDC, 0x2B, false),
        "Semicolon" => m(0xBA, 0x27, false),
        "Quote" => m(0xDE, 0x28, false),
        "Backquote" => m(0xC0, 0x29, false),
        "Comma" => m(0xBC, 0x33, false),
        "Period" => m(0xBE, 0x34, false),
        "Slash" => m(0xBF, 0x35, false),
        "CapsLock" => m(0x14, 0x3A, false),
        "PrintScreen" => m(0x2C, 0x37, true),
        "ScrollLock" => m(0x91, 0x46, false),
        "Pause" => m(0x13, 0x45, false),

        // 导航与方向键（扩展扫描码）
        "Insert" => m(0x2D, 0x52, true),
        "Delete" => m(0x2E, 0x53, true),
        "Home" => m(0x24, 0x47, true),
        "End" => m(0x23, 0x4F, true),
        "PageUp" => m(0x21, 0x49, true),
        "PageDown" => m(0x22, 0x51, true),
        "ArrowRight" => m(0x27, 0x4D, true),
        "ArrowLeft" => m(0x25, 0x4B, true),
        "ArrowDown" => m(0x28, 0x50, true),
        "ArrowUp" => m(0x26, 0x48, true),

        // 修饰键
        "ControlLeft" => m(0xA2, 0x1D, false),
        "ControlRight" => m(0xA3, 0x1D, true),
        "ShiftLeft" => m(0xA0, 0x2A, false),
        "ShiftRight" => m(0xA1, 0x36, false),
        "AltLeft" => m(0xA4, 0x38, false),
        "AltRight" => m(0xA5, 0x38, true),
        "MetaLeft" => m(0x5B, 0x5B, true),
        "MetaRight" => m(0x5C, 0x5C, true),
        "ContextMenu" => m(0x5D, 0x5D, true),

        // 数字小键盘
        "NumLock" => m(0x90, 0x45, true),
        "NumpadDivide" => m(0x6F, 0x35, true),
        "NumpadMultiply" => m(0x6A, 0x37, false),
        "NumpadSubtract" => m(0x6D, 0x4A, false),
        "NumpadAdd" => m(0x6B, 0x4E, false),
        "NumpadEnter" => m(0x0D, 0x1C, true),
        "NumpadDecimal" => m(0x6E, 0x53, false),
        "Numpad0" => m(0x60, 0x52, false),
        "Numpad1" => m(0x61, 0x4F, false),
        "Numpad2" => m(0x62, 0x50, false),
        "Numpad3" => m(0x63, 0x51, false),
        "Numpad4" => m(0x64, 0x4B, false),
        "Numpad5" => m(0x65, 0x4C, false),
        "Numpad6" => m(0x66, 0x4D, false),
        "Numpad7" => m(0x67, 0x47, false),
        "Numpad8" => m(0x68, 0x48, false),
        "Numpad9" => m(0x69, 0x49, false),
        _ => None,
    }
}

/// 按 Caps Lock、Num Lock、Scroll Lock 的顺序返回需要切换的物理键码。
pub fn lock_key_toggles_needed(
    current: (bool, bool, bool),
    desired: (bool, bool, bool),
) -> Vec<&'static str> {
    [
        ("CapsLock", current.0, desired.0),
        ("NumLock", current.1, desired.1),
        ("ScrollLock", current.2, desired.2),
    ]
    .into_iter()
    .filter_map(|(code, current, desired)| (current != desired).then_some(code))
    .collect()
}

/// 单个多点触控接触点的注入状态阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchContactState {
    Down,
    Update,
    Up,
    Cancel,
}

/// 单个待注入的物理像素级多点触控接触点。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TouchContact {
    pub id: u32,
    pub x: i32,
    pub y: i32,
    pub state: TouchContactState,
    pub pressure: u32,
    pub radius_x: i32,
    pub radius_y: i32,
}

/// 单个输入事件。Unicode 单元一次提交按下和抬起；多点触控以整帧接触点列表提交。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputEvent {
    AbsoluteMove(i32, i32),
    RelativeMove(i32, i32),
    MouseButton(MouseButtonKind, bool),
    Wheel { horizontal: bool, amount: i32 },
    Key(WinKeyMapping, bool),
    Unicode(u16),
    TouchFrame(Vec<TouchContact>),
}

/// 查询当前主机平台是否支持原生多点触控注入。
pub fn host_supports_multi_touch() -> bool {
    platform::supports_multi_touch()
}

/// 返回当前主机默认激活的键鼠输入后端名称（`"virtual_hid"` 或 `"send_input"`）。
pub fn active_input_backend_name() -> &'static str {
    if crate::vhid::probe_virtual_hid_driver().is_some() {
        "virtual_hid"
    } else {
        "send_input"
    }
}

/// 提供可替换的系统输入及状态查询，便于在无桌面副作用的环境中验证执行结果。
pub trait InputBackend: Send {
    /// 返回平台实际接受的事件数。
    fn send(&mut self, event: InputEvent) -> u32;

    /// 返回当前输入后端标识（如 `"virtual_hid"`、`"send_input"` 或 `"custom"`）。
    fn backend_name(&self) -> &'static str {
        "custom"
    }

    fn virtual_desktop_bounds(&self) -> Option<VirtualDesktopBounds> {
        None
    }

    fn lock_key_states(&self) -> Option<(bool, bool, bool)> {
        None
    }

    fn supports_multi_touch(&self) -> bool {
        false
    }
}

struct SystemInputBackend {
    vhid: Option<crate::vhid::VirtualHidClient>,
}

impl SystemInputBackend {
    fn new() -> Self {
        Self {
            vhid: crate::vhid::VirtualHidClient::try_open(),
        }
    }
}

impl InputBackend for SystemInputBackend {
    fn backend_name(&self) -> &'static str {
        if self.vhid.is_some() {
            "virtual_hid"
        } else {
            "send_input"
        }
    }

    fn send(&mut self, event: InputEvent) -> u32 {
        match event {
            InputEvent::AbsoluteMove(x, y) => {
                if let Some(client) = self.vhid.as_mut() {
                    match client.send_mouse_move_absolute(x, y) {
                        Ok(()) => return 1,
                        Err(err) => {
                            tracing::debug!(%err, "Virtual HID 绝对指针提交失败，回退至 SendInput");
                        }
                    }
                }
                platform::send_mouse_move(x, y)
            }
            InputEvent::RelativeMove(x, y) => {
                if let Some(client) = self.vhid.as_mut() {
                    match client.send_mouse_move_relative(x, y) {
                        Ok(()) => return 1,
                        Err(err) => {
                            tracing::debug!(%err, "Virtual HID 相对位移提交失败，回退至 SendInput");
                        }
                    }
                }
                platform::send_mouse_move_relative(x, y)
            }
            InputEvent::MouseButton(button, pressed) => {
                if let Some(client) = self.vhid.as_mut() {
                    match client.send_mouse_button(button, pressed) {
                        Ok(()) => return 1,
                        Err(err) => {
                            tracing::debug!(%err, "Virtual HID 鼠标按键提交失败，回退至 SendInput");
                        }
                    }
                }
                platform::send_mouse_button(button, pressed)
            }
            InputEvent::Wheel { horizontal, amount } => {
                if let Some(client) = self.vhid.as_mut() {
                    match client.send_mouse_wheel(horizontal, amount) {
                        Ok(()) => return 1,
                        Err(err) => {
                            tracing::debug!(%err, "Virtual HID 滚轮提交失败，回退至 SendInput");
                        }
                    }
                }
                platform::send_mouse_wheel(horizontal, amount)
            }
            InputEvent::Key(mapping, pressed) => {
                if let Some(client) = self.vhid.as_mut() {
                    match client.send_key(mapping, pressed) {
                        Ok(true) => return 1,
                        Ok(false) => {}
                        Err(err) => {
                            tracing::debug!(%err, "Virtual HID 按键提交失败，回退至 SendInput");
                        }
                    }
                }
                platform::send_key(mapping, pressed)
            }
            InputEvent::Unicode(unit) => platform::send_unicode_unit(unit),
            InputEvent::TouchFrame(contacts) => platform::send_touch_frame(&contacts),
        }
    }

    fn virtual_desktop_bounds(&self) -> Option<VirtualDesktopBounds> {
        platform::virtual_desktop_bounds()
    }

    fn lock_key_states(&self) -> Option<(bool, bool, bool)> {
        #[cfg(windows)]
        return Some(platform::query_lock_key_states());
        #[cfg(not(windows))]
        None
    }

    fn supports_multi_touch(&self) -> bool {
        platform::supports_multi_touch()
    }
}

/// 维护目标显示器与仍按下的输入，供所有权变更和析构时清理。
pub struct InputInjector {
    disabled: bool,
    active_monitor: MonitorInfo,
    backend: Box<dyn InputBackend>,
    pressed_keys: HashSet<String>,
    pressed_buttons: HashSet<u8>,
    active_touches: BTreeMap<u32, (i32, i32)>,
    rel_rem_x: f64,
    rel_rem_y: f64,
    failed_events: u64,
}

impl InputInjector {
    /// 创建绑定到指定显示器的系统输入注入器。
    pub fn new(active_monitor: MonitorInfo, disabled: bool) -> Self {
        Self::with_backend(active_monitor, disabled, Box::new(SystemInputBackend::new()))
    }

    /// 使用可替换后端，同时保留观摩模式和按下状态管理。
    pub fn with_backend(
        active_monitor: MonitorInfo,
        disabled: bool,
        backend: Box<dyn InputBackend>,
    ) -> Self {
        Self {
            disabled,
            active_monitor,
            backend,
            pressed_keys: HashSet::new(),
            pressed_buttons: HashSet::new(),
            active_touches: BTreeMap::new(),
            rel_rem_x: 0.0,
            rel_rem_y: 0.0,
            failed_events: 0,
        }
    }

    /// 更新后续指针事件使用的活动显示器。
    pub fn set_active_monitor(&mut self, monitor: MonitorInfo) {
        self.active_monitor = monitor;
    }

    pub fn active_monitor(&self) -> &MonitorInfo {
        &self.active_monitor
    }

    pub fn is_disabled(&self) -> bool {
        self.disabled
    }

    /// 返回当前注入器正在使用的输入后端名称。
    pub fn backend_name(&self) -> &'static str {
        self.backend.backend_name()
    }

    /// 累计未被平台接受的事件数，用于识别部分注入。
    pub(crate) fn failed_events(&self) -> u64 {
        self.failed_events
    }

    fn send(&mut self, event: InputEvent) -> u32 {
        let expected: u32 = match &event {
            InputEvent::Unicode(_) => 2,
            InputEvent::TouchFrame(contacts) => contacts.len() as u32,
            _ => 1,
        };
        let accepted = self.backend.send(event);
        self.failed_events = self
            .failed_events
            .wrapping_add(u64::from(expected.saturating_sub(accepted)));
        accepted
    }

    /// 将目标屏的归一化位置映射到虚拟桌面。
    pub fn move_mouse(&mut self, nx: f64, ny: f64) -> u32 {
        if self.disabled {
            return 0;
        }
        let monitor = &self.active_monitor;
        let desktop = self
            .backend
            .virtual_desktop_bounds()
            .unwrap_or(VirtualDesktopBounds {
                left: monitor.left,
                top: monitor.top,
                width: monitor.width as i32,
                height: monitor.height as i32,
            });
        let (abs_x, abs_y) = map_normalized_to_virtual_desktop(nx, ny, monitor, desktop);
        self.send(InputEvent::AbsoluteMove(abs_x, abs_y))
    }

    /// 注入相对位移并保留小数余量。
    pub fn move_mouse_relative(&mut self, dx: f64, dy: f64) -> u32 {
        if self.disabled || !dx.is_finite() || !dy.is_finite() {
            return 0;
        }
        let step_x = accumulate_relative_delta(&mut self.rel_rem_x, dx);
        let step_y = accumulate_relative_delta(&mut self.rel_rem_y, dy);
        if step_x == 0 && step_y == 0 {
            return 0;
        }
        self.send(InputEvent::RelativeMove(step_x, step_y))
    }

    /// 注入按下或抬起事件，仅跟踪平台接受的状态变化。
    pub fn mouse_button(
        &mut self,
        button: MouseButtonKind,
        pressed: bool,
        nx: Option<f64>,
        ny: Option<f64>,
    ) -> u32 {
        if self.disabled {
            return 0;
        }
        let mut count = 0;
        if let (Some(x), Some(y)) = (nx, ny) {
            count = self.move_mouse(x, y);
            if pressed && count == 0 {
                // 定位失败时仍继续注入按键：宁可落在当前光标位置，也不能让中键/右键静默丢失。
                tracing::debug!(
                    ?button,
                    x,
                    y,
                    "鼠标按键附带定位未被平台接受，仍在当前光标位置注入按键"
                );
            }
        }
        let accepted = self.send(InputEvent::MouseButton(button, pressed));
        if accepted != 0 {
            if pressed {
                self.pressed_buttons.insert(button_id(button));
            } else {
                self.pressed_buttons.remove(&button_id(button));
            }
        }
        count + accepted
    }

    /// 将浏览器滚动增量裁剪为 Win32 滚轮量，垂直轴方向取反。
    pub fn mouse_wheel(&mut self, delta_x: f64, delta_y: f64) -> u32 {
        if self.disabled {
            return 0;
        }
        let mut count = 0;
        for (horizontal, delta) in [(false, -delta_y), (true, delta_x)] {
            let amount = delta.clamp(-1200.0, 1200.0).round() as i32;
            if amount != 0 {
                count += self.send(InputEvent::Wheel { horizontal, amount });
            }
        }
        count
    }

    /// 转发物理键事件及长按重复事件，按下集合用于清理。
    pub fn key_event(&mut self, code: &str, pressed: bool) -> u32 {
        if self.disabled {
            return 0;
        }
        let Some(mapping) = map_web_code_to_win_key(code) else {
            return 0;
        };
        let accepted = self.send(InputEvent::Key(mapping, pressed));
        if accepted != 0 {
            if pressed {
                self.pressed_keys.insert(code.to_string());
            } else {
                self.pressed_keys.remove(code);
            }
        }
        accepted
    }

    /// 仅切换实际状态与目标不一致的锁定键。
    pub fn sync_lock_keys(&mut self, caps_lock: bool, num_lock: bool, scroll_lock: bool) -> u32 {
        if self.disabled {
            return 0;
        }
        let Some(current) = self.backend.lock_key_states() else {
            return 0;
        };
        lock_key_toggles_needed(current, (caps_lock, num_lock, scroll_lock))
            .into_iter()
            .map(|code| self.tap_key(code))
            .sum()
    }

    /// 通过键盘事件输入至多 4096 个 UTF-16 单元。
    pub fn type_unicode_text(&mut self, text: &str) -> u32 {
        if self.disabled {
            return 0;
        }
        unicode_text_actions(text)
            .map(|action| match action {
                TextAction::Unicode(unit) => self.send(InputEvent::Unicode(unit)),
                TextAction::Key(code) => self.tap_key(code),
            })
            .sum()
    }

    /// 按下当前未持有的组合键。按下失败时停止，最后逆序释放本次按下的键。
    pub fn shortcut(&mut self, codes: &[String]) -> u32 {
        if self.disabled {
            return 0;
        }
        let mut pressed_here = Vec::new();
        let mut count = 0;
        for code in codes {
            if self.pressed_keys.contains(code) || map_web_code_to_win_key(code).is_none() {
                continue;
            }
            let accepted = self.key_event(code, true);
            if accepted == 0 {
                break;
            }
            count += accepted;
            pressed_here.push(code);
        }
        count
            + pressed_here
                .into_iter()
                .rev()
                .map(|code| self.key_event(code, false))
                .sum::<u32>()
    }

    /// 按下并抬起单键，保留已持有的键状态。
    pub(crate) fn tap_key(&mut self, code: &str) -> u32 {
        if self.pressed_keys.contains(code) {
            return 0;
        }
        let down = self.key_event(code, true);
        if down == 0 {
            return 0;
        }
        down + self.key_event(code, false)
    }

    /// 将活动显示器内的像素映射为归一化坐标，越界时不注入。
    pub fn move_at_pixel(&mut self, px_x: i32, px_y: i32, monitor_w: u32, monitor_h: u32) -> u32 {
        pixel_to_normalized(px_x, px_y, monitor_w, monitor_h)
            .map_or(0, |(nx, ny)| self.move_mouse(nx, ny))
    }

    /// 定位成功后在该像素位置单击。
    pub fn send_input_click_at_pixel(
        &mut self,
        px_x: i32,
        px_y: i32,
        monitor_w: u32,
        monitor_h: u32,
        button: MouseButtonKind,
    ) -> u32 {
        let moved = self.move_at_pixel(px_x, px_y, monitor_w, monitor_h);
        if moved == 0 {
            return 0;
        }
        moved + self.click_button(button)
    }

    /// 在同一像素位置连续单击两次，首个按键循环失败时停止。
    pub fn double_click(
        &mut self,
        px_x: i32,
        px_y: i32,
        monitor_w: u32,
        monitor_h: u32,
        button: MouseButtonKind,
    ) -> u32 {
        let first = self.send_input_click_at_pixel(px_x, px_y, monitor_w, monitor_h, button);
        if first != 3 {
            return first;
        }
        first + self.click_button(button)
    }

    fn click_button(&mut self, button: MouseButtonKind) -> u32 {
        let down = self.mouse_button(button, true, None, None);
        if down == 0 {
            return 0;
        }
        down + self.mouse_button(button, false, None, None)
    }

    /// 定位成功后在该像素位置注入滚轮事件。
    pub fn scroll_at_pixel(
        &mut self,
        pixel: (i32, i32),
        dimensions: (u32, u32),
        delta_x: f64,
        delta_y: f64,
    ) -> u32 {
        let moved = self.move_at_pixel(pixel.0, pixel.1, dimensions.0, dimensions.1);
        if moved == 0 {
            return 0;
        }
        moved + self.mouse_wheel(delta_x, delta_y)
    }

    /// 注入多点触控帧，并补齐全部活跃触点以满足 Win32 `InjectTouchInput` 整帧语义。
    pub fn touch_event(&mut self, phase: TouchEventPhase, points: &[TouchPoint]) -> u32 {
        if self.disabled {
            return 0;
        }
        let sanitized = sanitize_touch_points(points);
        let monitor = self.active_monitor.clone();
        let mut frame = Vec::with_capacity(MAX_TOUCH_POINTS);

        match phase {
            TouchEventPhase::Down | TouchEventPhase::Move => {
                if sanitized.is_empty() {
                    return 0;
                }
                let mut payload_ids = HashSet::with_capacity(sanitized.len());
                for point in &sanitized {
                    let (x, y) = map_normalized_to_monitor_pixel(point.x, point.y, &monitor);
                    let pressure = touch_point_pressure(point);
                    let radius_x = touch_point_radius(point.radius_x);
                    let radius_y = touch_point_radius(point.radius_y);

                    if let Some(coords) = self.active_touches.get_mut(&point.id) {
                        *coords = (x, y);
                        payload_ids.insert(point.id);
                        frame.push(TouchContact {
                            id: point.id,
                            x,
                            y,
                            state: TouchContactState::Update,
                            pressure,
                            radius_x,
                            radius_y,
                        });
                    } else if self.active_touches.len() < MAX_TOUCH_POINTS {
                        self.active_touches.insert(point.id, (x, y));
                        payload_ids.insert(point.id);
                        frame.push(TouchContact {
                            id: point.id,
                            x,
                            y,
                            state: TouchContactState::Down,
                            pressure,
                            radius_x,
                            radius_y,
                        });
                    }
                }
                if !frame.is_empty() {
                    for (&id, &(x, y)) in &self.active_touches {
                        if !payload_ids.contains(&id) {
                            frame.push(TouchContact {
                                id,
                                x,
                                y,
                                state: TouchContactState::Update,
                                pressure: DEFAULT_TOUCH_PRESSURE,
                                radius_x: DEFAULT_TOUCH_RADIUS,
                                radius_y: DEFAULT_TOUCH_RADIUS,
                            });
                        }
                    }
                }
            }
            TouchEventPhase::Up | TouchEventPhase::Cancel => {
                let end_state = match phase {
                    TouchEventPhase::Up => TouchContactState::Up,
                    TouchEventPhase::Cancel => TouchContactState::Cancel,
                    _ => unreachable!(),
                };
                if sanitized.is_empty() {
                    for (id, (x, y)) in std::mem::take(&mut self.active_touches) {
                        frame.push(TouchContact {
                            id,
                            x,
                            y,
                            state: end_state,
                            pressure: DEFAULT_TOUCH_PRESSURE,
                            radius_x: DEFAULT_TOUCH_RADIUS,
                            radius_y: DEFAULT_TOUCH_RADIUS,
                        });
                    }
                } else {
                    for point in &sanitized {
                        if self.active_touches.remove(&point.id).is_some() {
                            let (x, y) =
                                map_normalized_to_monitor_pixel(point.x, point.y, &monitor);
                            frame.push(TouchContact {
                                id: point.id,
                                x,
                                y,
                                state: end_state,
                                pressure: touch_point_pressure(point),
                                radius_x: touch_point_radius(point.radius_x),
                                radius_y: touch_point_radius(point.radius_y),
                            });
                        }
                    }
                    if !frame.is_empty() {
                        for (&id, &(x, y)) in &self.active_touches {
                            frame.push(TouchContact {
                                id,
                                x,
                                y,
                                state: TouchContactState::Update,
                                pressure: DEFAULT_TOUCH_PRESSURE,
                                radius_x: DEFAULT_TOUCH_RADIUS,
                                radius_y: DEFAULT_TOUCH_RADIUS,
                            });
                        }
                    }
                }
            }
        }

        frame.sort_by_key(|contact| contact.id);
        frame.truncate(MAX_TOUCH_POINTS);
        if frame.is_empty() {
            return 0;
        }
        self.send(InputEvent::TouchFrame(frame))
    }

    /// 补发抬起/取消事件并清零位移余量，失败的键鼠释放保留以便重试。
    pub fn release_all(&mut self) -> u32 {
        self.rel_rem_x = 0.0;
        self.rel_rem_y = 0.0;
        let mut keys: Vec<_> = self.pressed_keys.iter().cloned().collect();
        keys.sort_unstable();
        let mut buttons: Vec<_> = self.pressed_buttons.iter().copied().collect();
        buttons.sort_unstable();
        let key_count: u32 = keys.iter().map(|code| self.key_event(code, false)).sum();
        let button_count: u32 = buttons
            .into_iter()
            .filter_map(button_from_id)
            .map(|button| self.mouse_button(button, false, None, None))
            .sum();
        let touch_count = if self.active_touches.is_empty() {
            0
        } else {
            self.touch_event(TouchEventPhase::Cancel, &[])
        };
        key_count + button_count + touch_count
    }
}

/// 将观测图像的首尾像素映射到显示器首尾，单像素轴归一化为零。
fn pixel_to_normalized(x: i32, y: i32, width: u32, height: u32) -> Option<(f64, f64)> {
    let x = u32::try_from(x).ok()?;
    let y = u32::try_from(y).ok()?;
    if x >= width || y >= height {
        return None;
    }
    Some((
        f64::from(x) / f64::from((width - 1).max(1)),
        f64::from(y) / f64::from((height - 1).max(1)),
    ))
}

impl Drop for InputInjector {
    /// 在会话丢弃注入器时补发仍按下输入的抬起事件。
    fn drop(&mut self) {
        self.release_all();
    }
}

/// 将有限位移限制在单轴 ±2000 像素，向零取整并积累未注入的部分。
fn accumulate_relative_delta(remainder: &mut f64, delta: f64) -> i32 {
    let total = *remainder + delta.clamp(-2000.0, 2000.0);
    let step = total.trunc() as i32;
    *remainder = total - f64::from(step);
    step
}

/// 文本输入产生的 UTF-16 单元或完整的物理按键动作。
#[derive(Debug, PartialEq, Eq)]
enum TextAction {
    Unicode(u16),
    Key(&'static str),
}

/// 按原始 UTF-16 长度计数，合并 CRLF 并在字符边界截断，保留完整代理对。
fn unicode_text_actions(text: &str) -> impl Iterator<Item = TextAction> + '_ {
    let mut chars = text.chars().peekable();
    let mut budget = 4096;
    std::iter::from_fn(move || {
        if budget == 0 {
            return None;
        }
        let ch = chars.next()?;
        let crlf = ch == '\r' && chars.peek() == Some(&'\n');
        let len = ch.len_utf16() + usize::from(crlf);
        if len > budget {
            budget = 0;
            return None;
        }
        budget -= len;
        if crlf {
            chars.next();
        }
        Some(match ch {
            '\r' | '\n' => [Some(TextAction::Key("Enter")), None],
            '\t' => [Some(TextAction::Key("Tab")), None],
            ch if ch.is_control() => [None, None],
            ch => {
                let mut units = [0; 2];
                let encoded = ch.encode_utf16(&mut units);
                [
                    Some(TextAction::Unicode(encoded[0])),
                    encoded.get(1).copied().map(TextAction::Unicode),
                ]
            }
        })
    })
    .flatten()
    .flatten()
}

/// 将协议鼠标按键转换为可存入按下集合的固定 ID。
fn button_id(button: MouseButtonKind) -> u8 {
    match button {
        MouseButtonKind::Left => 0,
        MouseButtonKind::Right => 1,
        MouseButtonKind::Middle => 2,
        MouseButtonKind::Back => 3,
        MouseButtonKind::Forward => 4,
    }
}

/// 将按下集合中的 ID 还原成用于释放的协议按键，未知 ID 返回 `None`。
fn button_from_id(id: u8) -> Option<MouseButtonKind> {
    match id {
        0 => Some(MouseButtonKind::Left),
        1 => Some(MouseButtonKind::Right),
        2 => Some(MouseButtonKind::Middle),
        3 => Some(MouseButtonKind::Back),
        4 => Some(MouseButtonKind::Forward),
        _ => None,
    }
}

/// 将协议触控压力 `[0.0, 1.0]` 映射为 Win32 `[0, 1024]`，缺省使用 `512`。
fn touch_point_pressure(point: &TouchPoint) -> u32 {
    point
        .pressure
        .map_or(DEFAULT_TOUCH_PRESSURE, |p| {
            (p.clamp(0.0, 1.0) * 1024.0).round() as u32
        })
        .clamp(0, 1024)
}

/// 将协议触控半径裁剪到 Win32 合理像素范围 `[2, 120]`。
fn touch_point_radius(radius: Option<f32>) -> i32 {
    radius
        .map_or(DEFAULT_TOUCH_RADIUS, |r| r.round() as i32)
        .clamp(2, 120)
}

#[cfg(windows)]
mod platform {
    use std::mem::size_of;
    use std::sync::OnceLock;

    use telekin_protocol::{MAX_TOUCH_POINTS, MouseButtonKind};
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
        KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSE_EVENT_FLAGS,
        MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
        MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
        MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN,
        MOUSEEVENTF_XUP, MOUSEINPUT, SendInput, VIRTUAL_KEY, VK_CAPITAL, VK_NUMLOCK, VK_SCROLL,
    };
    use windows::Win32::UI::Input::Pointer::{
        InitializeTouchInjection, InjectTouchInput, POINTER_FLAG_CANCELED, POINTER_FLAG_DOWN,
        POINTER_FLAG_INCONTACT, POINTER_FLAG_INRANGE, POINTER_FLAG_UP, POINTER_FLAG_UPDATE,
        POINTER_TOUCH_INFO, TOUCH_FEEDBACK_DEFAULT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, PT_TOUCH, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN, TOUCH_MASK_CONTACTAREA, TOUCH_MASK_PRESSURE,
    };

    use super::{TouchContact, TouchContactState, VirtualDesktopBounds, WinKeyMapping};

    static TOUCH_INJECTION_READY: OnceLock<bool> = OnceLock::new();

    /// 惰性初始化 Win32 多点触控注入能力并返回是否可用。
    pub fn supports_multi_touch() -> bool {
        *TOUCH_INJECTION_READY.get_or_init(|| {
            unsafe { InitializeTouchInjection(MAX_TOUCH_POINTS as u32, TOUCH_FEEDBACK_DEFAULT) }
                .is_ok()
        })
    }

    /// 通过 Win32 `InjectTouchInput` 一次提交整帧多点触控接触点，返回接受的触点数。
    pub fn send_touch_frame(contacts: &[TouchContact]) -> u32 {
        if !supports_multi_touch() || contacts.is_empty() {
            return 0;
        }
        let win_contacts: Vec<POINTER_TOUCH_INFO> = contacts
            .iter()
            .take(MAX_TOUCH_POINTS)
            .map(|contact| {
                let mut info = POINTER_TOUCH_INFO::default();
                info.pointerInfo.pointerType = PT_TOUCH;
                info.pointerInfo.pointerId = contact.id;
                info.pointerInfo.ptPixelLocation = POINT {
                    x: contact.x,
                    y: contact.y,
                };
                info.pointerInfo.pointerFlags = match contact.state {
                    TouchContactState::Down => {
                        POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT
                    }
                    TouchContactState::Update => {
                        POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT
                    }
                    TouchContactState::Up => POINTER_FLAG_UP,
                    TouchContactState::Cancel => POINTER_FLAG_UP | POINTER_FLAG_CANCELED,
                };
                let rx = contact.radius_x.clamp(2, 120);
                let ry = contact.radius_y.clamp(2, 120);
                info.touchMask = TOUCH_MASK_CONTACTAREA | TOUCH_MASK_PRESSURE;
                info.rcContact = RECT {
                    left: contact.x.saturating_sub(rx),
                    top: contact.y.saturating_sub(ry),
                    right: contact.x.saturating_add(rx),
                    bottom: contact.y.saturating_add(ry),
                };
                info.pressure = contact.pressure.clamp(0, 1024);
                info
            })
            .collect();

        if unsafe { InjectTouchInput(&win_contacts) }.is_ok() {
            win_contacts.len() as u32
        } else {
            0
        }
    }

    /// 从 Win32 系统指标取得虚拟桌面的物理像素边界，尺寸无效时返回 `None`。
    pub fn virtual_desktop_bounds() -> Option<VirtualDesktopBounds> {
        unsafe {
            let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
            let height = GetSystemMetrics(SM_CYVIRTUALSCREEN);
            if width > 0 && height > 0 {
                Some(VirtualDesktopBounds {
                    left,
                    top,
                    width,
                    height,
                })
            } else {
                None
            }
        }
    }

    /// 将绝对坐标按完整虚拟桌面范围提交给 `SendInput`，返回接受的事件数。
    pub fn send_mouse_move(abs_x: i32, abs_y: i32) -> u32 {
        send_mouse_motion(abs_x, abs_y, MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK)
    }

    /// 提交相对位移，由 Windows 按相对鼠标事件处理。
    pub fn send_mouse_move_relative(dx: i32, dy: i32) -> u32 {
        send_mouse_motion(dx, dy, MOUSE_EVENT_FLAGS(0))
    }

    /// 根据坐标标记提交绝对位置或相对位移，返回接受的事件数。
    fn send_mouse_motion(x: i32, y: i32, coordinate_flags: MOUSE_EVENT_FLAGS) -> u32 {
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: x,
                    dy: y,
                    mouseData: 0,
                    dwFlags: MOUSEEVENTF_MOVE | coordinate_flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        unsafe { SendInput(&[input], size_of::<INPUT>() as i32) }
    }

    /// 注入鼠标按键，侧键通过 `mouseData` 区分前进与后退，返回接受的事件数。
    pub fn send_mouse_button(button: MouseButtonKind, pressed: bool) -> u32 {
        let (flags, mouse_data): (MOUSE_EVENT_FLAGS, u32) = match (button, pressed) {
            (MouseButtonKind::Left, true) => (MOUSEEVENTF_LEFTDOWN, 0),
            (MouseButtonKind::Left, false) => (MOUSEEVENTF_LEFTUP, 0),
            (MouseButtonKind::Right, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
            (MouseButtonKind::Right, false) => (MOUSEEVENTF_RIGHTUP, 0),
            (MouseButtonKind::Middle, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
            (MouseButtonKind::Middle, false) => (MOUSEEVENTF_MIDDLEUP, 0),
            (MouseButtonKind::Back, true) => (MOUSEEVENTF_XDOWN, 0x0001),
            (MouseButtonKind::Back, false) => (MOUSEEVENTF_XUP, 0x0001),
            (MouseButtonKind::Forward, true) => (MOUSEEVENTF_XDOWN, 0x0002),
            (MouseButtonKind::Forward, false) => (MOUSEEVENTF_XUP, 0x0002),
        };
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: mouse_data,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        unsafe { SendInput(&[input], size_of::<INPUT>() as i32) }
    }

    /// 按指定轴提交有符号滚动量，保留 `mouseData` 中的符号位并返回接受的事件数。
    pub fn send_mouse_wheel(horizontal: bool, amount: i32) -> u32 {
        let flags = if horizontal {
            MOUSEEVENTF_HWHEEL
        } else {
            MOUSEEVENTF_WHEEL
        };
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: amount as u32,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        unsafe { SendInput(&[input], size_of::<INPUT>() as i32) }
    }

    /// 一次提交 UTF-16 单元的按下与抬起事件，返回接受的事件数。
    pub fn send_unicode_unit(unit: u16) -> u32 {
        let inputs = [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP].map(|flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
        unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) }
    }

    /// 读取 Caps Lock、Num Lock、Scroll Lock 的低位开关状态。
    pub(super) fn query_lock_key_states() -> (bool, bool, bool) {
        let [caps_lock, num_lock, scroll_lock] = [VK_CAPITAL, VK_NUMLOCK, VK_SCROLL]
            .map(|vk| unsafe { GetAsyncKeyState(i32::from(vk.0)) & 1 != 0 });
        (caps_lock, num_lock, scroll_lock)
    }

    /// 按 Win32 键映射设置扩展键和抬起标记并注入，返回接受的事件数。
    pub fn send_key(mapping: WinKeyMapping, pressed: bool) -> u32 {
        let mut flags = KEYBD_EVENT_FLAGS(0);
        if mapping.extended {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        if !pressed {
            flags |= KEYEVENTF_KEYUP;
        }
        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(mapping.vk),
                    wScan: mapping.scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        unsafe { SendInput(&[input], size_of::<INPUT>() as i32) }
    }
}

#[cfg(not(windows))]
mod platform {
    use telekin_protocol::MouseButtonKind;

    use super::{TouchContact, VirtualDesktopBounds, WinKeyMapping};

    /// 在非 Windows 平台返回不支持原生多点触控注入。
    pub fn supports_multi_touch() -> bool {
        false
    }
    /// 在非 Windows 平台忽略多点触控帧。
    pub fn send_touch_frame(_contacts: &[TouchContact]) -> u32 {
        0
    }

    /// 在非 Windows 平台返回 `None`，由调用方使用目标显示器矩形。
    pub fn virtual_desktop_bounds() -> Option<VirtualDesktopBounds> {
        None
    }
    /// 在非 Windows 平台忽略指针移动。
    pub fn send_mouse_move(_abs_x: i32, _abs_y: i32) -> u32 {
        0
    }
    /// 在非 Windows 平台忽略相对位移。
    pub fn send_mouse_move_relative(_dx: i32, _dy: i32) -> u32 {
        0
    }
    /// 在非 Windows 平台忽略 Unicode 输入。
    pub fn send_unicode_unit(_unit: u16) -> u32 {
        0
    }
    /// 在非 Windows 平台忽略鼠标按键。
    pub fn send_mouse_button(_button: MouseButtonKind, _pressed: bool) -> u32 {
        0
    }
    /// 在非 Windows 平台忽略滚轮事件。
    pub fn send_mouse_wheel(_horizontal: bool, _amount: i32) -> u32 {
        0
    }
    /// 在非 Windows 平台忽略键盘事件。
    pub fn send_key(_mapping: WinKeyMapping, _pressed: bool) -> u32 {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Default)]
    struct RecordingInput(std::sync::Arc<std::sync::Mutex<Vec<InputEvent>>>);

    impl InputBackend for RecordingInput {
        fn send(&mut self, event: InputEvent) -> u32 {
            let accepted = match &event {
                InputEvent::Unicode(_) => 2,
                InputEvent::TouchFrame(contacts) => contacts.len() as u32,
                _ => 1,
            };
            self.0.lock().unwrap().push(event);
            accepted
        }

        fn virtual_desktop_bounds(&self) -> Option<VirtualDesktopBounds> {
            Some(VirtualDesktopBounds {
                left: -1920,
                top: -1080,
                width: 3840,
                height: 2160,
            })
        }
    }

    /// 拒绝所有指针移动但接受按键事件的后端，用于验证中键/右键点击不会因定位失败被丢弃。
    struct RejectMoveInput(std::sync::Arc<std::sync::Mutex<Vec<InputEvent>>>);

    impl InputBackend for RejectMoveInput {
        fn send(&mut self, event: InputEvent) -> u32 {
            match &event {
                InputEvent::AbsoluteMove(..) | InputEvent::RelativeMove(..) => 0,
                _ => {
                    self.0.lock().unwrap().push(event);
                    1
                }
            }
        }
    }

    fn secondary_monitor() -> MonitorInfo {
        MonitorInfo {
            index: 1,
            name: "Upper Left".into(),
            left: -1920,
            top: -1080,
            width: 1920,
            height: 1080,
            primary: false,
        }
    }

    #[test]
    fn shortcut_preserves_previously_held_modifier_and_key() {
        let backend = RecordingInput::default();
        let mut input =
            InputInjector::with_backend(secondary_monitor(), false, Box::new(backend.clone()));
        let key = |code, pressed| InputEvent::Key(map_web_code_to_win_key(code).unwrap(), pressed);
        assert_eq!(input.key_event("ControlLeft", true), 1);
        assert_eq!(input.key_event("KeyA", true), 1);
        assert_eq!(
            input.shortcut(&[
                "ControlLeft".into(),
                "KeyA".into(),
                "KeyC".into(),
                "KeyC".into()
            ]),
            2
        );
        assert_eq!(input.release_all(), 2);
        assert_eq!(
            *backend.0.lock().unwrap(),
            vec![
                key("ControlLeft", true),
                key("KeyA", true),
                key("KeyC", true),
                key("KeyC", false),
                key("ControlLeft", false),
                key("KeyA", false)
            ]
        );
    }

    #[test]
    fn pixel_click_maps_scaled_observation_on_negative_origin_monitor() {
        let backend = RecordingInput::default();
        let mut input =
            InputInjector::with_backend(secondary_monitor(), false, Box::new(backend.clone()));
        let button = MouseButtonKind::Left;
        assert_eq!(input.send_input_click_at_pixel(0, 0, 960, 540, button), 3);
        assert_eq!(input.double_click(959, 539, 960, 540, button), 5);
        assert_eq!(
            input.send_input_click_at_pixel(960, 539, 960, 540, button),
            0
        );
        assert_eq!(input.send_input_click_at_pixel(-1, 0, 960, 540, button), 0);
        assert_eq!(input.send_input_click_at_pixel(0, 0, 0, 0, button), 0);
        let events = backend.0.lock().unwrap();
        assert_eq!(events.len(), 8);
        assert_eq!(events[0], InputEvent::AbsoluteMove(0, 0));
        assert_eq!(events[3], InputEvent::AbsoluteMove(32759, 32752));
        assert_eq!(pixel_to_normalized(0, 0, 1, 1), Some((0.0, 0.0)));
    }

    #[test]
    fn middle_and_right_buttons_are_injected_even_when_positioning_fails() {
        let backend = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut input = InputInjector::with_backend(
            secondary_monitor(),
            false,
            Box::new(RejectMoveInput(backend.clone())),
        );
        // 按下时附带的绝对定位返回 0，但按下与抬起仍必须送达平台。
        assert_eq!(input.mouse_button(MouseButtonKind::Middle, true, Some(0.4), Some(0.5)), 1);
        assert_eq!(input.mouse_button(MouseButtonKind::Middle, false, Some(0.4), Some(0.5)), 1);
        assert_eq!(input.mouse_button(MouseButtonKind::Right, true, Some(0.4), Some(0.5)), 1);
        assert_eq!(input.mouse_button(MouseButtonKind::Right, false, Some(0.4), Some(0.5)), 1);
        assert_eq!(
            *backend.lock().unwrap(),
            vec![
                InputEvent::MouseButton(MouseButtonKind::Middle, true),
                InputEvent::MouseButton(MouseButtonKind::Middle, false),
                InputEvent::MouseButton(MouseButtonKind::Right, true),
                InputEvent::MouseButton(MouseButtonKind::Right, false),
            ]
        );
    }

    #[test]
    fn lock_key_toggles_include_only_mismatches() {
        assert!(lock_key_toggles_needed((true, false, true), (true, false, true)).is_empty());
        assert_eq!(
            lock_key_toggles_needed((true, false, false), (false, false, true)),
            ["CapsLock", "ScrollLock"]
        );
        assert_eq!(
            lock_key_toggles_needed((false, true, false), (true, false, true)),
            ["CapsLock", "NumLock", "ScrollLock"]
        );
    }

    #[test]
    fn maps_all_lock_keys() {
        for (code, vk, scan, extended) in [
            ("CapsLock", 0x14, 0x3A, false),
            ("NumLock", 0x90, 0x45, true),
            ("ScrollLock", 0x91, 0x46, false),
        ] {
            assert_eq!(
                map_web_code_to_win_key(code),
                Some(WinKeyMapping { vk, scan, extended })
            );
        }
    }

    #[test]
    fn maps_single_and_multi_monitor_coordinates() {
        let primary = MonitorInfo {
            index: 0,
            name: "Primary".to_string(),
            width: 1920,
            height: 1080,
            left: 0,
            top: 0,
            primary: true,
        };
        let single_desk = VirtualDesktopBounds {
            left: 0,
            top: 0,
            width: 1920,
            height: 1080,
        };
        assert_eq!(
            map_normalized_to_virtual_desktop(0.0, 0.0, &primary, single_desk),
            (0, 0)
        );
        assert_eq!(
            map_normalized_to_virtual_desktop(1.0, 1.0, &primary, single_desk),
            (65535, 65535)
        );

        // 左侧扩展副屏（left = -1920），总虚拟桌面宽 3840
        let left_monitor = MonitorInfo {
            index: 1,
            name: "Left".to_string(),
            width: 1920,
            height: 1080,
            left: -1920,
            top: 0,
            primary: false,
        };
        let dual_desk = VirtualDesktopBounds {
            left: -1920,
            top: 0,
            width: 3840,
            height: 1080,
        };
        let (x0, y0) = map_normalized_to_virtual_desktop(0.0, 0.5, &left_monitor, dual_desk);
        assert_eq!(x0, 0);
        assert!((y0 - 32768).abs() <= 1);
    }

    #[test]
    fn relative_mouse_accumulates_fractional_deltas() {
        let mut remainder = 0.0;
        assert_eq!(accumulate_relative_delta(&mut remainder, 0.75), 0);
        assert_eq!(remainder, 0.75);
        assert_eq!(accumulate_relative_delta(&mut remainder, 0.5), 1);
        assert_eq!(remainder, 0.25);
        assert_eq!(accumulate_relative_delta(&mut remainder, -1.5), -1);
        assert_eq!(remainder, -0.25);
        assert_eq!(accumulate_relative_delta(&mut remainder, -9000.0), -2000);
        assert_eq!(remainder, -0.25);
        assert_eq!(accumulate_relative_delta(&mut remainder, 9000.0), 1999);
        assert_eq!(remainder, 0.75);
    }

    #[test]
    fn unicode_text_splitting_handles_cjk_and_newlines() {
        use TextAction::{Key, Unicode};

        assert_eq!(
            unicode_text_actions("中文\r\n😀\n\t！").collect::<Vec<_>>(),
            [
                Unicode(0x4e2d),
                Unicode(0x6587),
                Key("Enter"),
                Unicode(0xd83d),
                Unicode(0xde00),
                Key("Enter"),
                Key("Tab"),
                Unicode(0xff01),
            ]
        );
        assert_eq!(unicode_text_actions(&"中".repeat(4097)).count(), 4096);
        assert_eq!(
            unicode_text_actions(&("a".repeat(4095) + "😀")).count(),
            4095
        );
        assert_eq!(
            unicode_text_actions(&("a".repeat(4094) + "😀")).count(),
            4096
        );
    }

    #[test]
    fn maps_common_web_key_codes() {
        let a = map_web_code_to_win_key("KeyA").expect("KeyA");
        assert_eq!(a.vk, 0x41);
        assert!(!a.extended);

        let del = map_web_code_to_win_key("Delete").expect("Delete");
        assert_eq!(del.vk, 0x2E);
        assert!(del.extended);

        assert!(map_web_code_to_win_key("UnknownCustomKey").is_none());
    }

    fn touch_point(id: u32, x: f64, y: f64) -> TouchPoint {
        TouchPoint {
            id,
            x,
            y,
            pressure: None,
            radius_x: None,
            radius_y: None,
        }
    }

    #[test]
    fn maps_normalized_coords_to_monitor_pixels_with_negative_origin() {
        let monitor = secondary_monitor();
        assert_eq!(
            map_normalized_to_monitor_pixel(0.0, 0.0, &monitor),
            (-1920, -1080)
        );
        assert_eq!(
            map_normalized_to_monitor_pixel(1.0, 1.0, &monitor),
            (-1, -1)
        );
        assert_eq!(
            map_normalized_to_monitor_pixel(0.5, 0.5, &monitor),
            (-960, -540)
        );
        assert_eq!(
            map_normalized_to_monitor_pixel(-0.5, 2.0, &monitor),
            (-1920, -1)
        );
        assert_eq!(
            map_normalized_to_monitor_pixel(f64::NAN, f64::INFINITY, &monitor),
            (-1920, -1080)
        );
    }

    #[test]
    fn multi_touch_down_move_partial_up_and_final_up_lifecycle() {
        let backend = RecordingInput::default();
        let mut input =
            InputInjector::with_backend(secondary_monitor(), false, Box::new(backend.clone()));

        // Finger 1 down at top-left of negative-origin monitor.
        let p1 = TouchPoint {
            id: 1,
            x: 0.0,
            y: 0.0,
            pressure: Some(0.75),
            radius_x: Some(15.0),
            radius_y: Some(1.0),
        };
        assert_eq!(input.touch_event(TouchEventPhase::Down, &[p1]), 1);

        // Finger 2 down while finger 1 stays down -> finger 1 must emit Update!
        let p2 = touch_point(2, 1.0, 1.0);
        assert_eq!(input.touch_event(TouchEventPhase::Down, &[p2]), 2);

        // Move both fingers; finger 3 appears mid-stream and emits Down.
        let p1_moved = touch_point(1, 0.5, 0.5);
        let p3_mid = touch_point(3, 0.25, 0.25);
        assert_eq!(
            input.touch_event(TouchEventPhase::Move, &[p1_moved, p3_mid]),
            3
        );

        // Partial Up lifts finger 2 and finger 3 -> remaining finger 1 emits Update!
        assert_eq!(
            input.touch_event(TouchEventPhase::Up, &[p2, p3_mid]),
            3
        );

        // Final Up lifts finger 1 -> zero active contacts remain.
        assert_eq!(input.touch_event(TouchEventPhase::Up, &[p1_moved]), 1);

        // Duplicate Up after lift is ignored.
        assert_eq!(input.touch_event(TouchEventPhase::Up, &[p1_moved]), 0);

        let events = backend.0.lock().unwrap();
        assert_eq!(events.len(), 5);
        assert_eq!(
            events[0],
            InputEvent::TouchFrame(vec![TouchContact {
                id: 1,
                x: -1920,
                y: -1080,
                state: TouchContactState::Down,
                pressure: 768,
                radius_x: 15,
                radius_y: 2,
            }])
        );
        assert_eq!(
            events[1],
            InputEvent::TouchFrame(vec![
                TouchContact {
                    id: 1,
                    x: -1920,
                    y: -1080,
                    state: TouchContactState::Update,
                    pressure: DEFAULT_TOUCH_PRESSURE,
                    radius_x: DEFAULT_TOUCH_RADIUS,
                    radius_y: DEFAULT_TOUCH_RADIUS,
                },
                TouchContact {
                    id: 2,
                    x: -1,
                    y: -1,
                    state: TouchContactState::Down,
                    pressure: DEFAULT_TOUCH_PRESSURE,
                    radius_x: DEFAULT_TOUCH_RADIUS,
                    radius_y: DEFAULT_TOUCH_RADIUS,
                },
            ])
        );
        assert_eq!(
            events[2],
            InputEvent::TouchFrame(vec![
                TouchContact {
                    id: 1,
                    x: -960,
                    y: -540,
                    state: TouchContactState::Update,
                    pressure: DEFAULT_TOUCH_PRESSURE,
                    radius_x: DEFAULT_TOUCH_RADIUS,
                    radius_y: DEFAULT_TOUCH_RADIUS,
                },
                TouchContact {
                    id: 2,
                    x: -1,
                    y: -1,
                    state: TouchContactState::Update,
                    pressure: DEFAULT_TOUCH_PRESSURE,
                    radius_x: DEFAULT_TOUCH_RADIUS,
                    radius_y: DEFAULT_TOUCH_RADIUS,
                },
                TouchContact {
                    id: 3,
                    x: -1440,
                    y: -810,
                    state: TouchContactState::Down,
                    pressure: DEFAULT_TOUCH_PRESSURE,
                    radius_x: DEFAULT_TOUCH_RADIUS,
                    radius_y: DEFAULT_TOUCH_RADIUS,
                },
            ])
        );
        assert_eq!(
            events[3],
            InputEvent::TouchFrame(vec![
                TouchContact {
                    id: 1,
                    x: -960,
                    y: -540,
                    state: TouchContactState::Update,
                    pressure: DEFAULT_TOUCH_PRESSURE,
                    radius_x: DEFAULT_TOUCH_RADIUS,
                    radius_y: DEFAULT_TOUCH_RADIUS,
                },
                TouchContact {
                    id: 2,
                    x: -1,
                    y: -1,
                    state: TouchContactState::Up,
                    pressure: DEFAULT_TOUCH_PRESSURE,
                    radius_x: DEFAULT_TOUCH_RADIUS,
                    radius_y: DEFAULT_TOUCH_RADIUS,
                },
                TouchContact {
                    id: 3,
                    x: -1440,
                    y: -810,
                    state: TouchContactState::Up,
                    pressure: DEFAULT_TOUCH_PRESSURE,
                    radius_x: DEFAULT_TOUCH_RADIUS,
                    radius_y: DEFAULT_TOUCH_RADIUS,
                },
            ])
        );
        assert_eq!(
            events[4],
            InputEvent::TouchFrame(vec![TouchContact {
                id: 1,
                x: -960,
                y: -540,
                state: TouchContactState::Up,
                pressure: DEFAULT_TOUCH_PRESSURE,
                radius_x: DEFAULT_TOUCH_RADIUS,
                radius_y: DEFAULT_TOUCH_RADIUS,
            }])
        );
    }

    #[test]
    fn release_all_cancels_all_active_touches_without_stuck_contacts() {
        let backend = RecordingInput::default();
        let mut input =
            InputInjector::with_backend(secondary_monitor(), false, Box::new(backend.clone()));

        assert_eq!(
            input.touch_event(
                TouchEventPhase::Down,
                &[touch_point(4, 0.0, 0.0), touch_point(9, 1.0, 1.0)]
            ),
            2
        );
        assert_eq!(input.release_all(), 2);
        // Second release_all emits nothing because all touches were cleared.
        assert_eq!(input.release_all(), 0);

        let events = backend.0.lock().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(
            events[1],
            InputEvent::TouchFrame(vec![
                TouchContact {
                    id: 4,
                    x: -1920,
                    y: -1080,
                    state: TouchContactState::Cancel,
                    pressure: DEFAULT_TOUCH_PRESSURE,
                    radius_x: DEFAULT_TOUCH_RADIUS,
                    radius_y: DEFAULT_TOUCH_RADIUS,
                },
                TouchContact {
                    id: 9,
                    x: -1,
                    y: -1,
                    state: TouchContactState::Cancel,
                    pressure: DEFAULT_TOUCH_PRESSURE,
                    radius_x: DEFAULT_TOUCH_RADIUS,
                    radius_y: DEFAULT_TOUCH_RADIUS,
                },
            ])
        );
    }

    #[test]
    fn touch_enforces_max_touch_points_and_disabled_guard() {
        let backend = RecordingInput::default();
        let mut disabled_input =
            InputInjector::with_backend(secondary_monitor(), true, Box::new(backend.clone()));
        assert_eq!(
            disabled_input.touch_event(TouchEventPhase::Down, &[touch_point(1, 0.5, 0.5)]),
            0
        );
        assert!(backend.0.lock().unwrap().is_empty());

        let mut input =
            InputInjector::with_backend(secondary_monitor(), false, Box::new(backend.clone()));
        let many: Vec<TouchPoint> = (1..=15).map(|id| touch_point(id, 0.5, 0.5)).collect();
        assert_eq!(
            input.touch_event(TouchEventPhase::Down, &many),
            MAX_TOUCH_POINTS as u32
        );
        // Adding an 11th contact while at capacity is ignored.
        assert_eq!(
            input.touch_event(TouchEventPhase::Down, &[touch_point(99, 0.2, 0.2)]),
            0
        );
        // Empty Up lifts all active contacts cleanly.
        assert_eq!(
            input.touch_event(TouchEventPhase::Up, &[]),
            MAX_TOUCH_POINTS as u32
        );
        let events = backend.0.lock().unwrap();
        assert_eq!(events.len(), 2);
        match &events[0] {
            InputEvent::TouchFrame(contacts) => {
                assert_eq!(contacts.len(), MAX_TOUCH_POINTS);
                assert!(
                    contacts
                        .iter()
                        .all(|c| c.state == TouchContactState::Down)
                );
            }
            other => panic!("expected TouchFrame, got {other:?}"),
        }
        match &events[1] {
            InputEvent::TouchFrame(contacts) => {
                assert_eq!(contacts.len(), MAX_TOUCH_POINTS);
                assert!(contacts.iter().all(|c| c.state == TouchContactState::Up));
            }
            other => panic!("expected TouchFrame, got {other:?}"),
        }
    }

    #[test]
    fn reports_input_backend_names_for_custom_and_system_backends() {
        let custom = InputInjector::with_backend(
            secondary_monitor(),
            false,
            Box::new(RecordingInput::default()),
        );
        assert_eq!(custom.backend_name(), "custom");

        let fallback_system = SystemInputBackend { vhid: None };
        assert_eq!(fallback_system.backend_name(), "send_input");

        let active = active_input_backend_name();
        assert!(matches!(active, "virtual_hid" | "send_input"));
    }
}
