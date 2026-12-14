//! Windows 虚拟 HID（VHF）键鼠输入报告编码与设备通道模块。
//!
//! 职责：
//! - 定义与 `drivers/telekin-vhid/Driver.h` 字节级对齐的自定义 IOCTL 与 USB HID 报告编码器；
//! - 将 Win32 [`WinKeyMapping`] 映射为标准 USB HID Usage Page `0x07` 键码与修饰键位掩码；
//! - 通过 [`HidStateTracker`] 维护 6KRO 按下键位、修饰键与 5 键鼠标状态，生成完整报告；
//! - 在 Windows 上通过 `CreateFileW` + `DeviceIoControl` 连接 `\\.\TelekinVhid` 并提交报告，
//!   驱动未安装时返回 `None`，供 [`crate::input`] 透明回退至 Win32 `SendInput`。

use telekin_protocol::MouseButtonKind;

use crate::input::WinKeyMapping;

/// Telekin UMDF2 VHF 虚拟键鼠驱动的用户态符号链接路径。
pub const TELEKIN_VHID_DEVICE_PATH: &str = r"\\.\TelekinVhid";

/// 虚拟 HID 驱动对外展示名称。
pub const TELEKIN_VHID_DRIVER_NAME: &str = "Telekin Virtual HID";

/// Telekin Virtual HID 用户态/驱动控制协议版本。
pub const TELEKIN_VHID_PROTOCOL_VERSION: u32 = 1;

/// `CTL_CODE(FILE_DEVICE_UNKNOWN=0x22, 0x800, METHOD_BUFFERED=0, FILE_ANY_ACCESS=0)`
pub const IOCTL_TELEKIN_VHID_PING: u32 = 0x0022_2000;

/// `CTL_CODE(FILE_DEVICE_UNKNOWN=0x22, 0x801, METHOD_BUFFERED=0, FILE_ANY_ACCESS=0)`
pub const IOCTL_TELEKIN_VHID_KEYBOARD: u32 = 0x0022_2004;

/// `CTL_CODE(FILE_DEVICE_UNKNOWN=0x22, 0x802, METHOD_BUFFERED=0, FILE_ANY_ACCESS=0)`
pub const IOCTL_TELEKIN_VHID_MOUSE_REL: u32 = 0x0022_2008;

/// `CTL_CODE(FILE_DEVICE_UNKNOWN=0x22, 0x803, METHOD_BUFFERED=0, FILE_ANY_ACCESS=0)`
pub const IOCTL_TELEKIN_VHID_MOUSE_ABS: u32 = 0x0022_200C;

/// 键盘报告 ID（9 字节：Report ID + Modifiers + Reserved + 6KRO Keys）。
pub const HID_REPORT_ID_KEYBOARD: u8 = 1;

/// 相对鼠标报告 ID（8 字节：Report ID + Buttons + DeltaX + DeltaY + Wheel + HWheel）。
pub const HID_REPORT_ID_MOUSE_REL: u8 = 2;

/// 绝对指针报告 ID（8 字节：Report ID + Buttons + X + Y + Wheel + HWheel）。
pub const HID_REPORT_ID_MOUSE_ABS: u8 = 3;

/// 绝对指针 HID 逻辑坐标上限（`0..=32767`）。
pub const HID_ABS_MAX: u16 = 32767;

/// 相对鼠标单包 HID 逻辑位移上下界（`-32767..=32767`）。
pub const HID_REL_MAX: i32 = 32767;

/// USB HID 滚轮单包逻辑上下界（`-127..=127`）。
pub const HID_WHEEL_MAX: i32 = 127;

/// Win32 单格滚轮增量 `WHEEL_DELTA`。
pub const WIN32_WHEEL_DELTA: i32 = 120;

// 标准 USB HID Boot Keyboard 修饰键位掩码（Usage 0xE0..=0xE7）。
pub const HID_MOD_LEFT_CTRL: u8 = 0x01;
pub const HID_MOD_LEFT_SHIFT: u8 = 0x02;
pub const HID_MOD_LEFT_ALT: u8 = 0x04;
pub const HID_MOD_LEFT_GUI: u8 = 0x08;
pub const HID_MOD_RIGHT_CTRL: u8 = 0x10;
pub const HID_MOD_RIGHT_SHIFT: u8 = 0x20;
pub const HID_MOD_RIGHT_ALT: u8 = 0x40;
pub const HID_MOD_RIGHT_GUI: u8 = 0x80;

// 标准 5 键 HID 鼠标按键位掩码（Usage Page 0x09, Button 1..=5）。
pub const HID_MOUSE_BTN_LEFT: u8 = 0x01;
pub const HID_MOUSE_BTN_RIGHT: u8 = 0x02;
pub const HID_MOUSE_BTN_MIDDLE: u8 = 0x04;
pub const HID_MOUSE_BTN_BACK: u8 = 0x08;
pub const HID_MOUSE_BTN_FORWARD: u8 = 0x10;

/// USB HID 标准 6KRO 键盘输入报告（编码后固定 9 字节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HidKeyboardReport {
    pub report_id: u8,
    pub modifiers: u8,
    pub reserved: u8,
    pub keys: [u8; 6],
}

impl Default for HidKeyboardReport {
    fn default() -> Self {
        Self {
            report_id: HID_REPORT_ID_KEYBOARD,
            modifiers: 0,
            reserved: 0,
            keys: [0; 6],
        }
    }
}

impl HidKeyboardReport {
    /// 编码为与驱动 `TELEKIN_VHID_KEYBOARD_REPORT` 对齐的 9 字节报告。
    pub const fn encode(&self) -> [u8; 9] {
        [
            self.report_id,
            self.modifiers,
            self.reserved,
            self.keys[0],
            self.keys[1],
            self.keys[2],
            self.keys[3],
            self.keys[4],
            self.keys[5],
        ]
    }
}

/// USB HID 相对鼠标输入报告（编码后固定 8 字节，支持 16 位相对位移与双轴滚轮）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HidRelativeMouseReport {
    pub report_id: u8,
    pub buttons: u8,
    pub dx: i16,
    pub dy: i16,
    pub wheel: i8,
    pub hwheel: i8,
}

impl Default for HidRelativeMouseReport {
    fn default() -> Self {
        Self {
            report_id: HID_REPORT_ID_MOUSE_REL,
            buttons: 0,
            dx: 0,
            dy: 0,
            wheel: 0,
            hwheel: 0,
        }
    }
}

impl HidRelativeMouseReport {
    /// 编码为与驱动 `TELEKIN_VHID_MOUSE_REL_REPORT` 对齐的 8 字节小端报告。
    pub const fn encode(&self) -> [u8; 8] {
        let dx = self.dx.to_le_bytes();
        let dy = self.dy.to_le_bytes();
        [
            self.report_id,
            self.buttons,
            dx[0],
            dx[1],
            dy[0],
            dy[1],
            self.wheel as u8,
            self.hwheel as u8,
        ]
    }
}

/// USB HID 绝对指针输入报告（编码后固定 8 字节，坐标范围 `0..=32767`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HidAbsoluteMouseReport {
    pub report_id: u8,
    pub buttons: u8,
    pub x: u16,
    pub y: u16,
    pub wheel: i8,
    pub hwheel: i8,
}

impl Default for HidAbsoluteMouseReport {
    fn default() -> Self {
        Self {
            report_id: HID_REPORT_ID_MOUSE_ABS,
            buttons: 0,
            x: 0,
            y: 0,
            wheel: 0,
            hwheel: 0,
        }
    }
}

impl HidAbsoluteMouseReport {
    /// 编码为与驱动 `TELEKIN_VHID_MOUSE_ABS_REPORT` 对齐的 8 字节小端报告。
    pub const fn encode(&self) -> [u8; 8] {
        let x = self.x.to_le_bytes();
        let y = self.y.to_le_bytes();
        [
            self.report_id,
            self.buttons,
            x[0],
            x[1],
            y[0],
            y[1],
            self.wheel as u8,
            self.hwheel as u8,
        ]
    }
}

/// USB HID Usage Page `0x07`（Keyboard/Keypad）键位表示。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HidKeyUsage {
    /// 修饰键位掩码（`0x01` LCtrl .. `0x80` RGui）。
    Modifier(u8),
    /// 普通 6KRO 键位 Usage ID。
    Key(u8),
}

/// 将 Win32 键盘映射转换为 USB HID Usage Page `0x07` 用法；无法映射的键返回 `None`。
pub fn win_key_to_hid_usage(mapping: WinKeyMapping) -> Option<HidKeyUsage> {
    use HidKeyUsage::{Key, Modifier};

    match mapping.vk {
        // 字母键 A-Z -> 0x04..=0x1D
        0x41..=0x5A => Some(Key((mapping.vk - 0x41) as u8 + 0x04)),

        // 主键盘数字 1-9 -> 0x1E..=0x26，0 -> 0x27
        0x31..=0x39 => Some(Key((mapping.vk - 0x31) as u8 + 0x1E)),
        0x30 => Some(Key(0x27)),

        // 回车（通过 extended 区分主键盘 Enter 与小键盘 NumpadEnter）
        0x0D => Some(Key(if mapping.extended { 0x58 } else { 0x28 })),

        // 编辑与常用控制键
        0x1B => Some(Key(0x29)), // Escape
        0x08 => Some(Key(0x2A)), // Backspace
        0x09 => Some(Key(0x2B)), // Tab
        0x20 => Some(Key(0x2C)), // Space
        0xBD => Some(Key(0x2D)), // Minus
        0xBB => Some(Key(0x2E)), // Equal
        0xDB => Some(Key(0x2F)), // BracketLeft
        0xDD => Some(Key(0x30)), // BracketRight
        0xDC => Some(Key(0x31)), // Backslash
        0xBA => Some(Key(0x33)), // Semicolon
        0xDE => Some(Key(0x34)), // Quote
        0xC0 => Some(Key(0x35)), // Backquote
        0xBC => Some(Key(0x36)), // Comma
        0xBE => Some(Key(0x37)), // Period
        0xBF => Some(Key(0x38)), // Slash
        0x14 => Some(Key(0x39)), // CapsLock

        // 功能键 F1-F12 -> 0x3A..=0x45，F13-F24 -> 0x68..=0x73
        0x70..=0x7B => Some(Key((mapping.vk - 0x70) as u8 + 0x3A)),
        0x7C..=0x87 => Some(Key((mapping.vk - 0x7C) as u8 + 0x68)),

        // 系统与导航方向键
        0x2C => Some(Key(0x46)), // PrintScreen
        0x91 => Some(Key(0x47)), // ScrollLock
        0x13 => Some(Key(0x48)), // Pause
        0x2D => Some(Key(0x49)), // Insert
        0x24 => Some(Key(0x4A)), // Home
        0x21 => Some(Key(0x4B)), // PageUp
        0x2E => Some(Key(0x4C)), // Delete
        0x23 => Some(Key(0x4D)), // End
        0x22 => Some(Key(0x4E)), // PageDown
        0x27 => Some(Key(0x4F)), // ArrowRight
        0x25 => Some(Key(0x50)), // ArrowLeft
        0x28 => Some(Key(0x51)), // ArrowDown
        0x26 => Some(Key(0x52)), // ArrowUp

        // 数字小键盘
        0x90 => Some(Key(0x53)), // NumLock
        0x6F => Some(Key(0x54)), // NumpadDivide
        0x6A => Some(Key(0x55)), // NumpadMultiply
        0x6D => Some(Key(0x56)), // NumpadSubtract
        0x6B => Some(Key(0x57)), // NumpadAdd
        0x61..=0x69 => Some(Key((mapping.vk - 0x61) as u8 + 0x59)), // Numpad1..=Numpad9
        0x60 => Some(Key(0x62)), // Numpad0
        0x6E => Some(Key(0x63)), // NumpadDecimal

        // 应用菜单键
        0x5D => Some(Key(0x65)), // ContextMenu

        // 修饰键（左/右精确区分，同时兼容通用 VK_SHIFT/CONTROL/MENU）
        0xA2 => Some(Modifier(HID_MOD_LEFT_CTRL)),
        0xA3 => Some(Modifier(HID_MOD_RIGHT_CTRL)),
        0x11 => Some(Modifier(if mapping.extended {
            HID_MOD_RIGHT_CTRL
        } else {
            HID_MOD_LEFT_CTRL
        })),
        0xA0 => Some(Modifier(HID_MOD_LEFT_SHIFT)),
        0xA1 => Some(Modifier(HID_MOD_RIGHT_SHIFT)),
        0x10 => Some(Modifier(if mapping.scan == 0x36 {
            HID_MOD_RIGHT_SHIFT
        } else {
            HID_MOD_LEFT_SHIFT
        })),
        0xA4 => Some(Modifier(HID_MOD_LEFT_ALT)),
        0xA5 => Some(Modifier(HID_MOD_RIGHT_ALT)),
        0x12 => Some(Modifier(if mapping.extended {
            HID_MOD_RIGHT_ALT
        } else {
            HID_MOD_LEFT_ALT
        })),
        0x5B => Some(Modifier(HID_MOD_LEFT_GUI)),
        0x5C => Some(Modifier(HID_MOD_RIGHT_GUI)),

        _ => None,
    }
}

/// 将协议鼠标按键映射为 HID 5 键位掩码。
pub const fn mouse_button_to_hid_bit(button: MouseButtonKind) -> u8 {
    match button {
        MouseButtonKind::Left => HID_MOUSE_BTN_LEFT,
        MouseButtonKind::Right => HID_MOUSE_BTN_RIGHT,
        MouseButtonKind::Middle => HID_MOUSE_BTN_MIDDLE,
        MouseButtonKind::Back => HID_MOUSE_BTN_BACK,
        MouseButtonKind::Forward => HID_MOUSE_BTN_FORWARD,
    }
}

/// 将任意 32 位相对位移拆分为不超出 `[-32767, 32767]` 的有序 `i16` 增量分片。
pub fn split_relative_mouse_deltas(dx: i32, dy: i32) -> Vec<(i16, i16)> {
    let mut rem_x = dx;
    let mut rem_y = dy;
    let mut chunks = Vec::new();
    while rem_x != 0 || rem_y != 0 {
        let step_x = rem_x.clamp(-HID_REL_MAX, HID_REL_MAX);
        let step_y = rem_y.clamp(-HID_REL_MAX, HID_REL_MAX);
        chunks.push((step_x as i16, step_y as i16));
        rem_x -= step_x;
        rem_y -= step_y;
    }
    chunks
}

/// 将 Win32 绝对虚拟桌面坐标 `[0, 65535]` 线性缩放为 HID 绝对指针坐标 `[0, 32767]`。
pub fn scale_win32_abs_to_hid(coord: i32) -> u16 {
    let clamped = coord.clamp(0, 65535) as u32;
    ((clamped * u32::from(HID_ABS_MAX) + 32767) / 65535) as u16
}

/// 将 Win32 `WHEEL_DELTA`（120/格）转换为 HID 有符号 8 位滚轮步进序列（每包 `[-127, 127]`）。
pub fn win32_wheel_to_hid_steps(amount: i32) -> Vec<i8> {
    if amount == 0 {
        return Vec::new();
    }
    let sign = amount.signum();
    let mag = amount.unsigned_abs();
    let total_notches = if mag < WIN32_WHEEL_DELTA as u32 {
        1i32
    } else {
        (((mag.saturating_add(WIN32_WHEEL_DELTA as u32 / 2)) / WIN32_WHEEL_DELTA as u32)
            .min((HID_WHEEL_MAX as u32) * 16)) as i32
    };
    let mut rem = total_notches.saturating_mul(sign);
    let mut steps = Vec::new();
    while rem != 0 {
        let step = rem.clamp(-HID_WHEEL_MAX, HID_WHEEL_MAX);
        steps.push(step as i8);
        rem -= step;
    }
    steps
}

/// 跟踪当前按住的修饰键、6KRO 键位与 5 键鼠标状态，生成完整 USB HID 报告。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HidStateTracker {
    modifiers: u8,
    keys: [u8; 6],
    buttons: u8,
}

impl HidStateTracker {
    /// 创建空白 HID 状态跟踪器。
    pub const fn new() -> Self {
        Self {
            modifiers: 0,
            keys: [0; 6],
            buttons: 0,
        }
    }

    pub const fn modifiers(&self) -> u8 {
        self.modifiers
    }

    pub const fn pressed_keys(&self) -> [u8; 6] {
        self.keys
    }

    pub const fn mouse_buttons(&self) -> u8 {
        self.buttons
    }

    pub fn is_any_held(&self) -> bool {
        self.modifiers != 0 || self.buttons != 0 || self.keys.iter().any(|&k| k != 0)
    }

    /// 返回当前键位状态的 9 字节键盘报告快照。
    pub const fn keyboard_report(&self) -> HidKeyboardReport {
        HidKeyboardReport {
            report_id: HID_REPORT_ID_KEYBOARD,
            modifiers: self.modifiers,
            reserved: 0,
            keys: self.keys,
        }
    }

    /// 更新修饰键或 6KRO 普通键的按下/抬起状态，并返回最新键盘报告。
    pub fn update_key(&mut self, usage: HidKeyUsage, pressed: bool) -> HidKeyboardReport {
        match usage {
            HidKeyUsage::Modifier(mask) => {
                if pressed {
                    self.modifiers |= mask;
                } else {
                    self.modifiers &= !mask;
                }
            }
            HidKeyUsage::Key(0) => {}
            HidKeyUsage::Key(usage_id) => {
                if pressed {
                    if !self.keys.contains(&usage_id)
                        && let Some(slot) = self.keys.iter_mut().find(|slot| **slot == 0)
                    {
                        *slot = usage_id;
                    }
                } else if let Some(pos) = self.keys.iter().position(|&k| k == usage_id) {
                    for idx in pos..5 {
                        self.keys[idx] = self.keys[idx + 1];
                    }
                    self.keys[5] = 0;
                }
            }
        }
        self.keyboard_report()
    }

    /// 更新鼠标按键状态并返回携带完整按键位掩码的相对鼠标报告。
    pub fn update_mouse_button(
        &mut self,
        button: MouseButtonKind,
        pressed: bool,
    ) -> HidRelativeMouseReport {
        let bit = mouse_button_to_hid_bit(button);
        if pressed {
            self.buttons |= bit;
        } else {
            self.buttons &= !bit;
        }
        HidRelativeMouseReport {
            report_id: HID_REPORT_ID_MOUSE_REL,
            buttons: self.buttons,
            dx: 0,
            dy: 0,
            wheel: 0,
            hwheel: 0,
        }
    }

    /// 生成一组携带当前鼠标按键位掩码的相对移动报告（自动拆分大位移）。
    pub fn relative_mouse_reports(&self, dx: i32, dy: i32) -> Vec<HidRelativeMouseReport> {
        split_relative_mouse_deltas(dx, dy)
            .into_iter()
            .map(|(step_x, step_y)| HidRelativeMouseReport {
                report_id: HID_REPORT_ID_MOUSE_REL,
                buttons: self.buttons,
                dx: step_x,
                dy: step_y,
                wheel: 0,
                hwheel: 0,
            })
            .collect()
    }

    /// 生成携带当前鼠标按键位掩码的绝对指针报告（输入为 Win32 `[0, 65535]`）。
    pub fn absolute_mouse_report(&self, win32_abs_x: i32, win32_abs_y: i32) -> HidAbsoluteMouseReport {
        HidAbsoluteMouseReport {
            report_id: HID_REPORT_ID_MOUSE_ABS,
            buttons: self.buttons,
            x: scale_win32_abs_to_hid(win32_abs_x),
            y: scale_win32_abs_to_hid(win32_abs_y),
            wheel: 0,
            hwheel: 0,
        }
    }

    /// 生成携带当前鼠标按键位掩码的滚轮报告序列。
    pub fn wheel_reports(&self, horizontal: bool, win32_amount: i32) -> Vec<HidRelativeMouseReport> {
        win32_wheel_to_hid_steps(win32_amount)
            .into_iter()
            .map(|step| HidRelativeMouseReport {
                report_id: HID_REPORT_ID_MOUSE_REL,
                buttons: self.buttons,
                dx: 0,
                dy: 0,
                wheel: if horizontal { 0 } else { step },
                hwheel: if horizontal { step } else { 0 },
            })
            .collect()
    }

    /// 清空全部按住的键鼠状态并返回对应的归零报告。
    pub fn reset(&mut self) -> (HidKeyboardReport, HidRelativeMouseReport) {
        self.modifiers = 0;
        self.keys = [0; 6];
        self.buttons = 0;
        (HidKeyboardReport::default(), HidRelativeMouseReport::default())
    }
}

/// 探测本机是否已安装并响应 ping 的 Telekin Virtual HID 驱动。
pub fn probe_virtual_hid_driver() -> Option<&'static str> {
    VirtualHidClient::try_open().map(|_| TELEKIN_VHID_DRIVER_NAME)
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::mem::size_of;

    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::IO::DeviceIoControl;
    use windows::core::PCWSTR;

    use super::{IOCTL_TELEKIN_VHID_PING, TELEKIN_VHID_DEVICE_PATH, TELEKIN_VHID_PROTOCOL_VERSION};

    pub(super) struct OwnedHandle(pub(super) HANDLE);

    // SAFETY: Win32 同步设备句柄由 OwnedHandle 独占并在 Drop 时关闭，可安全跨线程转移。
    unsafe impl Send for OwnedHandle {}

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                let _ = unsafe { CloseHandle(self.0) };
            }
        }
    }

    pub(super) fn open_and_ping() -> Option<OwnedHandle> {
        let wide: Vec<u16> = TELEKIN_VHID_DEVICE_PATH
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let handle = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                HANDLE::default(),
            )
        }
        .ok()?;
        let owned = OwnedHandle(handle);

        let mut version = 0u32;
        let mut bytes_returned = 0u32;
        let ping_ok = unsafe {
            DeviceIoControl(
                owned.0,
                IOCTL_TELEKIN_VHID_PING,
                None,
                0,
                Some((&mut version as *mut u32).cast::<c_void>()),
                size_of::<u32>() as u32,
                Some(&mut bytes_returned),
                None,
            )
        }
        .is_ok();

        if !ping_ok {
            return None;
        }
        if bytes_returned == size_of::<u32>() as u32 && version != TELEKIN_VHID_PROTOCOL_VERSION {
            tracing::warn!(
                driver_version = version,
                expected_version = TELEKIN_VHID_PROTOCOL_VERSION,
                "Telekin Virtual HID 协议版本不匹配，回退至 SendInput"
            );
            return None;
        }

        Some(owned)
    }

    pub(super) fn send_ioctl(handle: &OwnedHandle, ioctl: u32, payload: &[u8]) -> Result<(), String> {
        let mut bytes_returned = 0u32;
        unsafe {
            DeviceIoControl(
                handle.0,
                ioctl,
                Some(payload.as_ptr().cast::<c_void>()),
                payload.len() as u32,
                None,
                0,
                Some(&mut bytes_returned),
                None,
            )
        }
        .map_err(|err| format!("TelekinVhid IOCTL 0x{ioctl:08X} 失败: {err}"))
    }
}

/// Telekin Virtual HID 用户态设备客户端，支持状态化键鼠 HID 报告提交与析构清理。
pub struct VirtualHidClient {
    #[cfg(windows)]
    handle: win::OwnedHandle,
    #[cfg(not(windows))]
    _unsupported: (),
    state: HidStateTracker,
}

const _: fn() = || {
    fn assert_send<T: Send>() {}
    assert_send::<VirtualHidClient>();
};

impl VirtualHidClient {
    /// 尝试打开 `\\.\TelekinVhid` 并通过 `IOCTL_TELEKIN_VHID_PING` 校验驱动可用性。
    pub fn try_open() -> Option<Self> {
        #[cfg(windows)]
        {
            let handle = win::open_and_ping()?;
            Some(Self {
                handle,
                state: HidStateTracker::new(),
            })
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    /// 读取当前跟踪的 HID 键鼠按下状态。
    pub const fn state(&self) -> &HidStateTracker {
        &self.state
    }

    /// 直接提交 9 字节键盘 HID 报告。
    pub fn send_keyboard_report(&self, report: HidKeyboardReport) -> Result<(), String> {
        let payload = report.encode();
        self.send_raw_ioctl(IOCTL_TELEKIN_VHID_KEYBOARD, &payload)
    }

    /// 直接提交 8 字节相对鼠标 HID 报告。
    pub fn send_relative_mouse_report(&self, report: HidRelativeMouseReport) -> Result<(), String> {
        let payload = report.encode();
        self.send_raw_ioctl(IOCTL_TELEKIN_VHID_MOUSE_REL, &payload)
    }

    /// 直接提交 8 字节绝对指针 HID 报告。
    pub fn send_absolute_mouse_report(&self, report: HidAbsoluteMouseReport) -> Result<(), String> {
        let payload = report.encode();
        self.send_raw_ioctl(IOCTL_TELEKIN_VHID_MOUSE_ABS, &payload)
    }

    /// 通过虚拟 HID 注入物理按键。若按键无 HID 映射则返回 `Ok(false)` 以便调用方回退 `SendInput`。
    pub fn send_key(&mut self, mapping: WinKeyMapping, pressed: bool) -> Result<bool, String> {
        let Some(usage) = win_key_to_hid_usage(mapping) else {
            return Ok(false);
        };
        let mut next = self.state;
        let report = next.update_key(usage, pressed);
        self.send_keyboard_report(report)?;
        self.state = next;
        Ok(true)
    }

    /// 通过虚拟 HID 注入相对鼠标位移（大位移自动分片提交）。
    pub fn send_mouse_move_relative(&mut self, dx: i32, dy: i32) -> Result<(), String> {
        for report in self.state.relative_mouse_reports(dx, dy) {
            self.send_relative_mouse_report(report)?;
        }
        Ok(())
    }

    /// 通过虚拟 HID 注入绝对鼠标坐标（输入为 Win32 `[0, 65535]`）。
    pub fn send_mouse_move_absolute(&mut self, abs_x: i32, abs_y: i32) -> Result<(), String> {
        let report = self.state.absolute_mouse_report(abs_x, abs_y);
        self.send_absolute_mouse_report(report)
    }

    /// 通过虚拟 HID 注入鼠标按键状态变更。
    pub fn send_mouse_button(
        &mut self,
        button: MouseButtonKind,
        pressed: bool,
    ) -> Result<(), String> {
        let mut next = self.state;
        let report = next.update_mouse_button(button, pressed);
        self.send_relative_mouse_report(report)?;
        self.state = next;
        Ok(())
    }

    /// 通过虚拟 HID 注入垂直或水平滚轮事件（输入为 Win32 `WHEEL_DELTA` 单位）。
    pub fn send_mouse_wheel(&mut self, horizontal: bool, amount: i32) -> Result<(), String> {
        for report in self.state.wheel_reports(horizontal, amount) {
            self.send_relative_mouse_report(report)?;
        }
        Ok(())
    }

    /// 释放当前由虚拟 HID 持有的全部键盘修饰键、6KRO 按键与鼠标按键。
    pub fn release_all(&mut self) {
        if !self.state.is_any_held() {
            return;
        }
        let (kb_zero, mouse_zero) = self.state.reset();
        let _ = self.send_keyboard_report(kb_zero);
        let _ = self.send_relative_mouse_report(mouse_zero);
    }

    fn send_raw_ioctl(&self, ioctl: u32, payload: &[u8]) -> Result<(), String> {
        #[cfg(windows)]
        {
            win::send_ioctl(&self.handle, ioctl, payload)
        }
        #[cfg(not(windows))]
        {
            let _ = (ioctl, payload);
            Err("Telekin Virtual HID 仅在 Windows 上可用".to_string())
        }
    }
}

impl Drop for VirtualHidClient {
    fn drop(&mut self) {
        self.release_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::map_web_code_to_win_key;

    #[test]
    fn ioctl_codes_and_report_binary_layouts_match_driver_abi() {
        assert_eq!(IOCTL_TELEKIN_VHID_PING, 0x0022_2000);
        assert_eq!(IOCTL_TELEKIN_VHID_KEYBOARD, 0x0022_2004);
        assert_eq!(IOCTL_TELEKIN_VHID_MOUSE_REL, 0x0022_2008);
        assert_eq!(IOCTL_TELEKIN_VHID_MOUSE_ABS, 0x0022_200C);

        let kb = HidKeyboardReport {
            report_id: HID_REPORT_ID_KEYBOARD,
            modifiers: HID_MOD_LEFT_CTRL | HID_MOD_LEFT_SHIFT,
            reserved: 0,
            keys: [0x04, 0x06, 0, 0, 0, 0], // A + C
        };
        assert_eq!(kb.encode(), [1, 0x03, 0, 0x04, 0x06, 0, 0, 0, 0]);

        let rel = HidRelativeMouseReport {
            report_id: HID_REPORT_ID_MOUSE_REL,
            buttons: HID_MOUSE_BTN_LEFT | HID_MOUSE_BTN_BACK,
            dx: -258,
            dy: 513,
            wheel: -1,
            hwheel: 2,
        };
        assert_eq!(
            rel.encode(),
            [
                2,    // report_id
                0x09, // Left (0x01) | Back (0x08)
                0xFE, 0xFE, // -258 LE
                0x01, 0x02, // 513 LE
                0xFF, // -1i8
                0x02, // +2i8
            ]
        );

        let abs = HidAbsoluteMouseReport {
            report_id: HID_REPORT_ID_MOUSE_ABS,
            buttons: HID_MOUSE_BTN_RIGHT | HID_MOUSE_BTN_FORWARD,
            x: 16384,
            y: 32767,
            wheel: 1,
            hwheel: -3,
        };
        assert_eq!(
            abs.encode(),
            [
                3,    // report_id
                0x12, // Right (0x02) | Forward (0x10)
                0x00, 0x40, // 16384 LE
                0xFF, 0x7F, // 32767 LE
                0x01, // +1i8
                0xFD, // -3i8
            ]
        );
    }

    #[test]
    fn maps_all_standard_web_keys_and_modifiers_to_hid_usages() {
        let expected_cases = [
            ("KeyA", HidKeyUsage::Key(0x04)),
            ("KeyZ", HidKeyUsage::Key(0x1D)),
            ("Digit1", HidKeyUsage::Key(0x1E)),
            ("Digit9", HidKeyUsage::Key(0x26)),
            ("Digit0", HidKeyUsage::Key(0x27)),
            ("Enter", HidKeyUsage::Key(0x28)),
            ("NumpadEnter", HidKeyUsage::Key(0x58)),
            ("Escape", HidKeyUsage::Key(0x29)),
            ("Backspace", HidKeyUsage::Key(0x2A)),
            ("Tab", HidKeyUsage::Key(0x2B)),
            ("Space", HidKeyUsage::Key(0x2C)),
            ("Minus", HidKeyUsage::Key(0x2D)),
            ("Equal", HidKeyUsage::Key(0x2E)),
            ("BracketLeft", HidKeyUsage::Key(0x2F)),
            ("BracketRight", HidKeyUsage::Key(0x30)),
            ("Backslash", HidKeyUsage::Key(0x31)),
            ("Semicolon", HidKeyUsage::Key(0x33)),
            ("Quote", HidKeyUsage::Key(0x34)),
            ("Backquote", HidKeyUsage::Key(0x35)),
            ("Comma", HidKeyUsage::Key(0x36)),
            ("Period", HidKeyUsage::Key(0x37)),
            ("Slash", HidKeyUsage::Key(0x38)),
            ("CapsLock", HidKeyUsage::Key(0x39)),
            ("F1", HidKeyUsage::Key(0x3A)),
            ("F12", HidKeyUsage::Key(0x45)),
            ("PrintScreen", HidKeyUsage::Key(0x46)),
            ("ScrollLock", HidKeyUsage::Key(0x47)),
            ("Pause", HidKeyUsage::Key(0x48)),
            ("Insert", HidKeyUsage::Key(0x49)),
            ("Home", HidKeyUsage::Key(0x4A)),
            ("PageUp", HidKeyUsage::Key(0x4B)),
            ("Delete", HidKeyUsage::Key(0x4C)),
            ("End", HidKeyUsage::Key(0x4D)),
            ("PageDown", HidKeyUsage::Key(0x4E)),
            ("ArrowRight", HidKeyUsage::Key(0x4F)),
            ("ArrowLeft", HidKeyUsage::Key(0x50)),
            ("ArrowDown", HidKeyUsage::Key(0x51)),
            ("ArrowUp", HidKeyUsage::Key(0x52)),
            ("NumLock", HidKeyUsage::Key(0x53)),
            ("NumpadDivide", HidKeyUsage::Key(0x54)),
            ("NumpadMultiply", HidKeyUsage::Key(0x55)),
            ("NumpadSubtract", HidKeyUsage::Key(0x56)),
            ("NumpadAdd", HidKeyUsage::Key(0x57)),
            ("Numpad1", HidKeyUsage::Key(0x59)),
            ("Numpad9", HidKeyUsage::Key(0x61)),
            ("Numpad0", HidKeyUsage::Key(0x62)),
            ("NumpadDecimal", HidKeyUsage::Key(0x63)),
            ("ContextMenu", HidKeyUsage::Key(0x65)),
            ("ControlLeft", HidKeyUsage::Modifier(HID_MOD_LEFT_CTRL)),
            ("ShiftLeft", HidKeyUsage::Modifier(HID_MOD_LEFT_SHIFT)),
            ("AltLeft", HidKeyUsage::Modifier(HID_MOD_LEFT_ALT)),
            ("MetaLeft", HidKeyUsage::Modifier(HID_MOD_LEFT_GUI)),
            ("ControlRight", HidKeyUsage::Modifier(HID_MOD_RIGHT_CTRL)),
            ("ShiftRight", HidKeyUsage::Modifier(HID_MOD_RIGHT_SHIFT)),
            ("AltRight", HidKeyUsage::Modifier(HID_MOD_RIGHT_ALT)),
            ("MetaRight", HidKeyUsage::Modifier(HID_MOD_RIGHT_GUI)),
        ];

        for (code, expected) in expected_cases {
            let mapping = map_web_code_to_win_key(code)
                .unwrap_or_else(|| panic!("expected WinKeyMapping for {code}"));
            assert_eq!(
                win_key_to_hid_usage(mapping),
                Some(expected),
                "unexpected HID usage for {code}"
            );
        }

        // 未定义 VK 码返回 None，便于调用方透明回退 SendInput。
        assert_eq!(
            win_key_to_hid_usage(WinKeyMapping {
                vk: 0xFF,
                scan: 0,
                extended: false
            }),
            None
        );
    }

    #[test]
    fn tracks_6kro_keys_modifiers_and_mouse_buttons_without_duplicates() {
        let mut tracker = HidStateTracker::new();
        assert!(!tracker.is_any_held());

        // 修饰键组合
        let r = tracker.update_key(HidKeyUsage::Modifier(HID_MOD_LEFT_CTRL), true);
        assert_eq!(r.modifiers, HID_MOD_LEFT_CTRL);
        let r = tracker.update_key(HidKeyUsage::Modifier(HID_MOD_RIGHT_ALT), true);
        assert_eq!(r.modifiers, HID_MOD_LEFT_CTRL | HID_MOD_RIGHT_ALT);

        // 连续按下 7 个普通键（6KRO 上限忽略第 7 个，重复按下不占新槽位）
        for usage in [0x04, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A] {
            tracker.update_key(HidKeyUsage::Key(usage), true);
        }
        assert_eq!(tracker.pressed_keys(), [0x04, 0x05, 0x06, 0x07, 0x08, 0x09]);
        assert!(tracker.is_any_held());

        // 释放中间键后自动左移紧凑排列，腾出第 6 槽位
        let r = tracker.update_key(HidKeyUsage::Key(0x06), false);
        assert_eq!(r.keys, [0x04, 0x05, 0x07, 0x08, 0x09, 0x00]);
        let r = tracker.update_key(HidKeyUsage::Key(0x0A), true);
        assert_eq!(r.keys, [0x04, 0x05, 0x07, 0x08, 0x09, 0x0A]);

        // 鼠标 5 键掩码
        for (btn, expected_mask) in [
            (MouseButtonKind::Left, 0x01),
            (MouseButtonKind::Right, 0x03),
            (MouseButtonKind::Middle, 0x07),
            (MouseButtonKind::Back, 0x0F),
            (MouseButtonKind::Forward, 0x1F),
        ] {
            let mr = tracker.update_mouse_button(btn, true);
            assert_eq!(mr.buttons, expected_mask);
        }
        let mr = tracker.update_mouse_button(MouseButtonKind::Middle, false);
        assert_eq!(mr.buttons, 0x1B);

        // reset 一次性清零全部键盘与鼠标状态
        let (kb_zero, mouse_zero) = tracker.reset();
        assert_eq!(kb_zero, HidKeyboardReport::default());
        assert_eq!(mouse_zero, HidRelativeMouseReport::default());
        assert!(!tracker.is_any_held());
    }

    #[test]
    fn splits_large_relative_moves_scales_absolute_coords_and_maps_wheels() {
        assert!(split_relative_mouse_deltas(0, 0).is_empty());
        assert_eq!(split_relative_mouse_deltas(12, -34), vec![(12, -34)]);
        assert_eq!(
            split_relative_mouse_deltas(70_000, -40_000),
            vec![(32767, -32767), (32767, -7233), (4466, 0)]
        );
        let chunks = split_relative_mouse_deltas(70_000, -40_000);
        assert_eq!(chunks.iter().map(|(x, _)| i32::from(*x)).sum::<i32>(), 70_000);
        assert_eq!(chunks.iter().map(|(_, y)| i32::from(*y)).sum::<i32>(), -40_000);

        // 绝对坐标 [0..65535] -> [0..32767]
        assert_eq!(scale_win32_abs_to_hid(-100), 0);
        assert_eq!(scale_win32_abs_to_hid(0), 0);
        assert_eq!(scale_win32_abs_to_hid(32768), 16384);
        assert_eq!(scale_win32_abs_to_hid(65535), 32767);
        assert_eq!(scale_win32_abs_to_hid(99999), 32767);

        let mut tracker = HidStateTracker::new();
        tracker.update_mouse_button(MouseButtonKind::Left, true);
        let abs = tracker.absolute_mouse_report(65535, 32768);
        assert_eq!(abs.report_id, HID_REPORT_ID_MOUSE_ABS);
        assert_eq!(abs.buttons, HID_MOUSE_BTN_LEFT);
        assert_eq!(abs.x, 32767);
        assert_eq!(abs.y, 16384);

        // 滚轮映射（保留当前按键状态）
        assert!(win32_wheel_to_hid_steps(0).is_empty());
        assert_eq!(win32_wheel_to_hid_steps(30), vec![1]);
        assert_eq!(win32_wheel_to_hid_steps(-30), vec![-1]);
        assert_eq!(win32_wheel_to_hid_steps(240), vec![2]);
        assert_eq!(win32_wheel_to_hid_steps(-360), vec![-3]);
        assert_eq!(win32_wheel_to_hid_steps(120 * 200), vec![127, 73]);

        let v_wheels = tracker.wheel_reports(false, -240);
        assert_eq!(
            v_wheels,
            vec![HidRelativeMouseReport {
                report_id: HID_REPORT_ID_MOUSE_REL,
                buttons: HID_MOUSE_BTN_LEFT,
                dx: 0,
                dy: 0,
                wheel: -2,
                hwheel: 0,
            }]
        );
        let h_wheels = tracker.wheel_reports(true, 120);
        assert_eq!(
            h_wheels,
            vec![HidRelativeMouseReport {
                report_id: HID_REPORT_ID_MOUSE_REL,
                buttons: HID_MOUSE_BTN_LEFT,
                dx: 0,
                dy: 0,
                wheel: 0,
                hwheel: 1,
            }]
        );
    }
}
