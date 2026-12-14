//! Windows ViGEmBus 用户态虚拟 XInput 手柄管理模块。
//!
//! 职责：
//! - 通过 Win32 SetupAPI + `CreateFileW` + `DeviceIoControl` 直接与已安装的 Nefarius ViGEmBus v1.x
//!   驱动交互，无需加载第三方动态链接库；
//! - 提供跨平台、零 unsafe 的 ViGEmBus / XUSB 二进制 IOCTL 负载编码函数；
//! - 通过可替换的 [`GamepadBackend`] 抽象与 [`GamepadManager`] 状态机管理最多 4 槽位虚拟
//!   Xbox 360 手柄的热插拔、防乱序 `seq` 过滤、观摩模式拦截与断连/析构自动归零拔出；
//! - 在未安装 ViGEmBus 驱动或非 Windows 平台上优雅降级为空操作后端，不影响主机正常启动。

use std::mem::size_of;

use telekin_protocol::{GamepadState, MAX_GAMEPAD_SLOTS};

/// ViGEmBus 驱动对外展示名称（用于 `HostFeatureState::gamepad_driver`）。
pub const VIGEM_DRIVER_NAME: &str = "ViGEmBus";

/// Nefarius ViGEmBus v1.x 设备接口 GUID 文本形式。
pub const VIGEM_BUS_INTERFACE_GUID_STR: &str = "{96E42B22-F5E9-42F8-B043-ED0F932F014F}";

/// Nefarius ViGEmBus v1.x 设备接口 GUID。
#[cfg(windows)]
pub const VIGEM_BUS_INTERFACE_GUID: windows::core::GUID = windows::core::GUID::from_values(
    0x96E4_2B22,
    0xF5E9,
    0x42F8,
    [0xB0, 0x43, 0xED, 0x0F, 0x93, 0x2F, 0x01, 0x4F],
);

/// ViGEmBus 通用 ABI 版本号。
pub const VIGEM_COMMON_VERSION: u32 = 0x0001;

/// ViGEmBus 目标设备类型：有线 Xbox 360 控制器（XUSB）。
pub const XBOX360_TARGET_TYPE: u32 = 0;

/// Xbox 360 虚拟控制器默认 Microsoft VID。
pub const XBOX360_VENDOR_ID: u16 = 0x045E;

/// Xbox 360 虚拟控制器默认 PID。
pub const XBOX360_PRODUCT_ID: u16 = 0x028E;

/// 校验 ViGEmBus 内核驱动 ABI 版本的 IOCTL。
pub const IOCTL_VIGEM_CHECK_VERSION: u32 = 0x002A_0004;

/// 插入虚拟控制器的 IOCTL。
pub const IOCTL_VIGEM_PLUGIN_TARGET: u32 = 0x002A_0008;

/// 拔出虚拟控制器的 IOCTL。
pub const IOCTL_VIGEM_UNPLUG_TARGET: u32 = 0x002A_000C;

/// 提交 Xbox 360 XUSB 输入报告的 IOCTL。
pub const IOCTL_XUSB_SUBMIT_REPORT: u32 = 0x002A_0010;

const DRIVER_UNAVAILABLE_MESSAGE: &str = "ViGEmBus 虚拟手柄驱动未安装或不可用";

/// `IOCTL_VIGEM_CHECK_VERSION` 负载结构（8 字节）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VigemCheckVersion {
    pub size: u32,
    pub version: u32,
}

/// `IOCTL_VIGEM_PLUGIN_TARGET` 负载结构（16 字节）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VigemPluginTarget {
    pub size: u32,
    pub serial_no: u32,
    pub target_type: u32,
    pub vendor_id: u16,
    pub product_id: u16,
}

/// `IOCTL_VIGEM_UNPLUG_TARGET` 负载结构（8 字节）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VigemUnplugTarget {
    pub size: u32,
    pub serial_no: u32,
}

/// Xbox 360 XUSB 瞬时按键与轴状态结构（12 字节）。
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct XusbReport {
    pub w_buttons: u16,
    pub b_left_trigger: u8,
    pub b_right_trigger: u8,
    pub s_thumb_lx: i16,
    pub s_thumb_ly: i16,
    pub s_thumb_rx: i16,
    pub s_thumb_ry: i16,
}

/// `IOCTL_XUSB_SUBMIT_REPORT` 负载结构（20 字节）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XusbSubmitReport {
    pub size: u32,
    pub serial_no: u32,
    pub report: XusbReport,
}

const _: () = assert!(size_of::<VigemCheckVersion>() == 8);
const _: () = assert!(size_of::<VigemPluginTarget>() == 16);
const _: () = assert!(size_of::<VigemUnplugTarget>() == 8);
const _: () = assert!(size_of::<XusbReport>() == 12);
const _: () = assert!(size_of::<XusbSubmitReport>() == 20);

/// 编码 `IOCTL_VIGEM_CHECK_VERSION` 小端二进制负载（8 字节）。
pub fn encode_vigem_check_version(version: u32) -> [u8; 8] {
    let mut out = [0u8; 8];
    out[0..4].copy_from_slice(&8u32.to_le_bytes());
    out[4..8].copy_from_slice(&version.to_le_bytes());
    out
}

/// 编码 `IOCTL_VIGEM_PLUGIN_TARGET` 小端二进制负载（16 字节，Xbox 360 有线手柄）。
pub fn encode_vigem_plugin_target(serial_no: u32) -> [u8; 16] {
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&16u32.to_le_bytes());
    out[4..8].copy_from_slice(&serial_no.to_le_bytes());
    out[8..12].copy_from_slice(&XBOX360_TARGET_TYPE.to_le_bytes());
    out[12..14].copy_from_slice(&XBOX360_VENDOR_ID.to_le_bytes());
    out[14..16].copy_from_slice(&XBOX360_PRODUCT_ID.to_le_bytes());
    out
}

/// 编码 `IOCTL_VIGEM_UNPLUG_TARGET` 小端二进制负载（8 字节）。
pub fn encode_vigem_unplug_target(serial_no: u32) -> [u8; 8] {
    let mut out = [0u8; 8];
    out[0..4].copy_from_slice(&8u32.to_le_bytes());
    out[4..8].copy_from_slice(&serial_no.to_le_bytes());
    out
}

/// 编码 `IOCTL_XUSB_SUBMIT_REPORT` 小端二进制负载（20 字节）。
pub fn encode_xusb_submit_report(serial_no: u32, state: &GamepadState) -> [u8; 20] {
    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&20u32.to_le_bytes());
    out[4..8].copy_from_slice(&serial_no.to_le_bytes());
    out[8..10].copy_from_slice(&state.buttons.to_le_bytes());
    out[10] = state.left_trigger;
    out[11] = state.right_trigger;
    out[12..14].copy_from_slice(&state.thumb_lx.to_le_bytes());
    out[14..16].copy_from_slice(&state.thumb_ly.to_le_bytes());
    out[16..18].copy_from_slice(&state.thumb_rx.to_le_bytes());
    out[18..20].copy_from_slice(&state.thumb_ry.to_le_bytes());
    out
}

/// 虚拟手柄驱动探测摘要，供 `HostFeatureState` 上报能力。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GamepadDriverInfo {
    pub available: bool,
    pub driver_name: Option<String>,
    pub max_slots: u8,
}

/// 探测主机是否已安装并可通信的 ViGEmBus 虚拟手柄驱动。
pub fn probe_gamepad_driver() -> GamepadDriverInfo {
    #[cfg(windows)]
    {
        if VigemBusBackend::try_open().is_ok() {
            return GamepadDriverInfo {
                available: true,
                driver_name: Some(VIGEM_DRIVER_NAME.to_string()),
                max_slots: MAX_GAMEPAD_SLOTS,
            };
        }
    }
    GamepadDriverInfo::default()
}

/// 可替换的虚拟手柄注入后端抽象，便于无驱动环境下进行单元测试。
pub trait GamepadBackend: Send {
    fn driver_name(&self) -> Option<&'static str>;
    fn connect_slot(&mut self, slot: u8) -> Result<(), String>;
    fn disconnect_slot(&mut self, slot: u8) -> Result<(), String>;
    fn submit_state(&mut self, state: &GamepadState) -> Result<(), String>;
    fn disconnect_all(&mut self);
}

/// 未安装驱动或非 Windows 平台使用的空操作后端。
#[derive(Debug, Default)]
pub struct NullGamepadBackend;

impl GamepadBackend for NullGamepadBackend {
    fn driver_name(&self) -> Option<&'static str> {
        None
    }

    fn connect_slot(&mut self, _slot: u8) -> Result<(), String> {
        Err(DRIVER_UNAVAILABLE_MESSAGE.to_string())
    }

    fn disconnect_slot(&mut self, _slot: u8) -> Result<(), String> {
        Ok(())
    }

    fn submit_state(&mut self, _state: &GamepadState) -> Result<(), String> {
        Err(DRIVER_UNAVAILABLE_MESSAGE.to_string())
    }

    fn disconnect_all(&mut self) {}
}

fn validate_slot(slot: u8) -> Result<usize, String> {
    if slot >= MAX_GAMEPAD_SLOTS {
        return Err(format!(
            "无效的手柄槽位 {slot}（有效范围 0..{MAX_GAMEPAD_SLOTS}）"
        ));
    }
    Ok(usize::from(slot))
}

fn seq_is_newer(candidate: u32, current: u32) -> bool {
    candidate == 0 || current == 0 || (candidate.wrapping_sub(current) as i32) > 0
}

/// 会话级虚拟 XInput 手柄槽位管理器，负责热插拔、乱序过滤与析构清理。
pub struct GamepadManager {
    disabled: bool,
    backend: Box<dyn GamepadBackend>,
    connected_slots: [bool; MAX_GAMEPAD_SLOTS as usize],
    last_seq: [u32; MAX_GAMEPAD_SLOTS as usize],
}

impl GamepadManager {
    /// 创建虚拟手柄管理器。未禁用输入时在 Windows 上自动探测 ViGEmBus，不可用时优雅降级。
    pub fn new(disabled: bool) -> Self {
        if disabled {
            return Self::with_backend(true, Box::new(NullGamepadBackend));
        }

        #[cfg(windows)]
        let backend: Box<dyn GamepadBackend> = match VigemBusBackend::try_open() {
            Ok(bus) => Box::new(bus),
            Err(err) => {
                tracing::debug!(%err, "未检测到 ViGEmBus 虚拟手柄驱动，虚拟手柄保持禁用状态");
                Box::new(NullGamepadBackend)
            }
        };

        #[cfg(not(windows))]
        let backend: Box<dyn GamepadBackend> = Box::new(NullGamepadBackend);

        Self::with_backend(false, backend)
    }

    /// 使用自定义后端构造管理器（供单元测试与扩展后端复用）。
    pub fn with_backend(disabled: bool, backend: Box<dyn GamepadBackend>) -> Self {
        Self {
            disabled,
            backend,
            connected_slots: [false; MAX_GAMEPAD_SLOTS as usize],
            last_seq: [0; MAX_GAMEPAD_SLOTS as usize],
        }
    }

    /// 返回当前管理器是否处于观摩/禁用输入模式。
    pub fn is_disabled(&self) -> bool {
        self.disabled
    }

    /// 返回当前已连接的虚拟手柄槽位快照。
    pub fn connected_slots(&self) -> [bool; MAX_GAMEPAD_SLOTS as usize] {
        self.connected_slots
    }

    /// 返回当前实例可用的虚拟手柄驱动能力摘要。
    pub fn driver_info(&self) -> GamepadDriverInfo {
        if self.disabled {
            return GamepadDriverInfo::default();
        }
        match self.backend.driver_name() {
            Some(name) => GamepadDriverInfo {
                available: true,
                driver_name: Some(name.to_string()),
                max_slots: MAX_GAMEPAD_SLOTS,
            },
            None => GamepadDriverInfo::default(),
        }
    }

    /// 插入或拔出指定槽位（`0..MAX_GAMEPAD_SLOTS`），重复相同操作保持幂等。
    pub fn set_slot_connected(&mut self, slot: u8, connected: bool) -> Result<(), String> {
        let idx = validate_slot(slot)?;
        if self.disabled {
            return Ok(());
        }

        if connected {
            if self.connected_slots[idx] {
                return Ok(());
            }
            self.backend.connect_slot(slot)?;
            self.connected_slots[idx] = true;
            self.last_seq[idx] = 0;
            Ok(())
        } else {
            if !self.connected_slots[idx] {
                self.last_seq[idx] = 0;
                return Ok(());
            }
            let neutral = GamepadState {
                slot,
                ..Default::default()
            };
            let _ = self.backend.submit_state(&neutral);
            self.backend.disconnect_slot(slot)?;
            self.connected_slots[idx] = false;
            self.last_seq[idx] = 0;
            Ok(())
        }
    }

    /// 更新指定槽位的瞬时手柄状态；驱动可用时按需自动插入，并按 `seq` 丢弃过时乱序包。
    pub fn update_state(&mut self, state: GamepadState) -> Result<(), String> {
        let idx = validate_slot(state.slot)?;
        if self.disabled {
            return Ok(());
        }
        if self.backend.driver_name().is_none() {
            return Err(DRIVER_UNAVAILABLE_MESSAGE.to_string());
        }

        if !seq_is_newer(state.seq, self.last_seq[idx]) {
            return Ok(());
        }

        if !self.connected_slots[idx] {
            self.backend.connect_slot(state.slot)?;
            self.connected_slots[idx] = true;
        }

        self.backend.submit_state(&state)?;
        if state.seq != 0 {
            self.last_seq[idx] = state.seq;
        }
        Ok(())
    }

    /// 将所有已连接槽位的按键/摇杆归零并全部拔出，防止会话断开后残余输入。
    pub fn release_all(&mut self) {
        if self.disabled {
            return;
        }
        for slot in 0..MAX_GAMEPAD_SLOTS {
            let idx = usize::from(slot);
            if self.connected_slots[idx] {
                let neutral = GamepadState {
                    slot,
                    ..Default::default()
                };
                let _ = self.backend.submit_state(&neutral);
                let _ = self.backend.disconnect_slot(slot);
                self.connected_slots[idx] = false;
            }
            self.last_seq[idx] = 0;
        }
        self.backend.disconnect_all();
    }
}

impl Drop for GamepadManager {
    fn drop(&mut self) {
        self.release_all();
    }
}

#[cfg(windows)]
mod win {
    use std::mem::{offset_of, size_of};

    use telekin_protocol::{GamepadState, MAX_GAMEPAD_SLOTS};
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, HDEVINFO, SP_DEVICE_INTERFACE_DATA,
        SP_DEVICE_INTERFACE_DETAIL_DATA_W, SetupDiDestroyDeviceInfoList,
        SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
    };
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::IO::DeviceIoControl;
    use windows::core::PCWSTR;

    use super::{
        GamepadBackend, IOCTL_VIGEM_CHECK_VERSION, IOCTL_VIGEM_PLUGIN_TARGET,
        IOCTL_VIGEM_UNPLUG_TARGET, IOCTL_XUSB_SUBMIT_REPORT, VIGEM_BUS_INTERFACE_GUID,
        VIGEM_COMMON_VERSION, VIGEM_DRIVER_NAME, encode_vigem_check_version,
        encode_vigem_plugin_target, encode_vigem_unplug_target, encode_xusb_submit_report,
        validate_slot,
    };

    struct DevInfoSet(HDEVINFO);

    impl Drop for DevInfoSet {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                let _ = unsafe { SetupDiDestroyDeviceInfoList(self.0) };
            }
        }
    }

    struct OwnedHandle(HANDLE);

    // SAFETY: Win32 设备文件句柄可在拥有者线程间转移，本结构体独占生命周期并在 Drop 中关闭。
    unsafe impl Send for OwnedHandle {}

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                let _ = unsafe { CloseHandle(self.0) };
            }
        }
    }

    /// 纯 Rust Win32 SetupAPI + IOCTL ViGEmBus v1.x 虚拟手柄后端。
    pub struct VigemBusBackend {
        handle: OwnedHandle,
        connected_slots: [bool; MAX_GAMEPAD_SLOTS as usize],
    }

    impl VigemBusBackend {
        /// 枚举并打开 ViGEmBus 设备接口，通过 `IOCTL_VIGEM_CHECK_VERSION` 校验驱动版本。
        pub fn try_open() -> Result<Self, String> {
            let dev_info = unsafe {
                SetupDiGetClassDevsW(
                    Some(&VIGEM_BUS_INTERFACE_GUID),
                    PCWSTR::null(),
                    HWND::default(),
                    DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
                )
            }
            .map_err(|err| format!("枚举 ViGEmBus 设备接口集失败: {err}"))?;
            let dev_info = DevInfoSet(dev_info);

            let mut member_index = 0u32;
            let mut last_error = String::from("未检测到已安装的 ViGEmBus 设备接口");

            loop {
                let mut iface_data = SP_DEVICE_INTERFACE_DATA {
                    cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                    ..Default::default()
                };
                if unsafe {
                    SetupDiEnumDeviceInterfaces(
                        dev_info.0,
                        None,
                        &VIGEM_BUS_INTERFACE_GUID,
                        member_index,
                        &mut iface_data,
                    )
                }
                .is_err()
                {
                    break;
                }
                member_index = member_index.saturating_add(1);

                let mut required_size = 0u32;
                let _ = unsafe {
                    SetupDiGetDeviceInterfaceDetailW(
                        dev_info.0,
                        &iface_data,
                        None,
                        0,
                        Some(&mut required_size),
                        None,
                    )
                };
                if (required_size as usize) < size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() {
                    last_error = format!("ViGEmBus 设备接口路径长度异常: {required_size}");
                    continue;
                }

                let word_count = (required_size as usize).div_ceil(size_of::<u32>());
                let mut buffer = vec![0u32; word_count];
                let detail_ptr = buffer
                    .as_mut_ptr()
                    .cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
                unsafe {
                    std::ptr::addr_of_mut!((*detail_ptr).cbSize)
                        .write_unaligned(size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32);
                }

                let buffer_bytes = (buffer.len() * size_of::<u32>()) as u32;
                if let Err(err) = unsafe {
                    SetupDiGetDeviceInterfaceDetailW(
                        dev_info.0,
                        &iface_data,
                        Some(detail_ptr),
                        buffer_bytes,
                        None,
                        None,
                    )
                } {
                    last_error = format!("获取 ViGEmBus 设备路径失败: {err}");
                    continue;
                }

                let path_offset = offset_of!(SP_DEVICE_INTERFACE_DETAIL_DATA_W, DevicePath);
                let max_u16_len =
                    (required_size as usize).saturating_sub(path_offset) / size_of::<u16>();
                if max_u16_len == 0 {
                    continue;
                }

                let wide_slice = unsafe {
                    let path_ptr = (detail_ptr as *const u8).add(path_offset).cast::<u16>();
                    std::slice::from_raw_parts(path_ptr, max_u16_len)
                };
                let nul_pos = wide_slice
                    .iter()
                    .position(|&ch| ch == 0)
                    .unwrap_or(wide_slice.len());
                let mut device_path = Vec::with_capacity(nul_pos + 1);
                device_path.extend_from_slice(&wide_slice[..nul_pos]);
                device_path.push(0);

                let handle = match unsafe {
                    CreateFileW(
                        PCWSTR(device_path.as_ptr()),
                        (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
                        FILE_SHARE_READ | FILE_SHARE_WRITE,
                        None,
                        OPEN_EXISTING,
                        FILE_ATTRIBUTE_NORMAL,
                        HANDLE::default(),
                    )
                } {
                    Ok(handle) => OwnedHandle(handle),
                    Err(err) => {
                        last_error = format!("打开 ViGEmBus 设备失败: {err}");
                        continue;
                    }
                };

                let backend = Self {
                    handle,
                    connected_slots: [false; MAX_GAMEPAD_SLOTS as usize],
                };
                let version_payload = encode_vigem_check_version(VIGEM_COMMON_VERSION);
                match backend.device_io_control(IOCTL_VIGEM_CHECK_VERSION, &version_payload) {
                    Ok(()) => return Ok(backend),
                    Err(err) => last_error = err,
                }
            }

            Err(last_error)
        }

        fn device_io_control(&self, ioctl: u32, input: &[u8]) -> Result<(), String> {
            let mut bytes_returned = 0u32;
            unsafe {
                DeviceIoControl(
                    self.handle.0,
                    ioctl,
                    Some(input.as_ptr().cast()),
                    input.len() as u32,
                    None,
                    0,
                    Some(&mut bytes_returned),
                    None,
                )
            }
            .map_err(|err| format!("ViGEmBus IOCTL 0x{ioctl:08X} 失败: {err}"))
        }
    }

    impl GamepadBackend for VigemBusBackend {
        fn driver_name(&self) -> Option<&'static str> {
            Some(VIGEM_DRIVER_NAME)
        }

        fn connect_slot(&mut self, slot: u8) -> Result<(), String> {
            let idx = validate_slot(slot)?;
            if self.connected_slots[idx] {
                return Ok(());
            }
            let serial_no = u32::from(slot) + 1;
            let payload = encode_vigem_plugin_target(serial_no);
            self.device_io_control(IOCTL_VIGEM_PLUGIN_TARGET, &payload)?;
            self.connected_slots[idx] = true;
            Ok(())
        }

        fn disconnect_slot(&mut self, slot: u8) -> Result<(), String> {
            let idx = validate_slot(slot)?;
            if !self.connected_slots[idx] {
                return Ok(());
            }
            let serial_no = u32::from(slot) + 1;
            let payload = encode_vigem_unplug_target(serial_no);
            self.device_io_control(IOCTL_VIGEM_UNPLUG_TARGET, &payload)?;
            self.connected_slots[idx] = false;
            Ok(())
        }

        fn submit_state(&mut self, state: &GamepadState) -> Result<(), String> {
            let idx = validate_slot(state.slot)?;
            if !self.connected_slots[idx] {
                return Err(format!("虚拟手柄槽位 {} 尚未连接", state.slot));
            }
            let serial_no = u32::from(state.slot) + 1;
            let payload = encode_xusb_submit_report(serial_no, state);
            self.device_io_control(IOCTL_XUSB_SUBMIT_REPORT, &payload)
        }

        fn disconnect_all(&mut self) {
            for slot in 0..MAX_GAMEPAD_SLOTS {
                let idx = usize::from(slot);
                if self.connected_slots[idx] {
                    let serial_no = u32::from(slot) + 1;
                    let neutral = GamepadState {
                        slot,
                        ..Default::default()
                    };
                    let _ = self.device_io_control(
                        IOCTL_XUSB_SUBMIT_REPORT,
                        &encode_xusb_submit_report(serial_no, &neutral),
                    );
                    let _ = self.device_io_control(
                        IOCTL_VIGEM_UNPLUG_TARGET,
                        &encode_vigem_unplug_target(serial_no),
                    );
                    self.connected_slots[idx] = false;
                }
            }
        }
    }

    impl Drop for VigemBusBackend {
        fn drop(&mut self) {
            self.disconnect_all();
        }
    }
}

#[cfg(windows)]
pub use win::VigemBusBackend;

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum RecordedOp {
        Connect(u8),
        Disconnect(u8),
        Submit(GamepadState),
        DisconnectAll,
    }

    #[derive(Clone)]
    struct RecordingGamepadBackend {
        driver: Option<&'static str>,
        ops: Arc<Mutex<Vec<RecordedOp>>>,
    }

    impl RecordingGamepadBackend {
        fn new(driver: Option<&'static str>) -> Self {
            Self {
                driver,
                ops: Arc::new(Mutex::new(Vec::new())),
            }
        }

        fn ops(&self) -> Vec<RecordedOp> {
            self.ops.lock().unwrap().clone()
        }
    }

    impl GamepadBackend for RecordingGamepadBackend {
        fn driver_name(&self) -> Option<&'static str> {
            self.driver
        }

        fn connect_slot(&mut self, slot: u8) -> Result<(), String> {
            if self.driver.is_none() {
                return Err(DRIVER_UNAVAILABLE_MESSAGE.to_string());
            }
            self.ops.lock().unwrap().push(RecordedOp::Connect(slot));
            Ok(())
        }

        fn disconnect_slot(&mut self, slot: u8) -> Result<(), String> {
            self.ops.lock().unwrap().push(RecordedOp::Disconnect(slot));
            Ok(())
        }

        fn submit_state(&mut self, state: &GamepadState) -> Result<(), String> {
            if self.driver.is_none() {
                return Err(DRIVER_UNAVAILABLE_MESSAGE.to_string());
            }
            self.ops.lock().unwrap().push(RecordedOp::Submit(*state));
            Ok(())
        }

        fn disconnect_all(&mut self) {
            self.ops.lock().unwrap().push(RecordedOp::DisconnectAll);
        }
    }

    #[test]
    fn encodes_vigem_ioctl_binary_layouts_exactly() {
        assert_eq!(IOCTL_VIGEM_CHECK_VERSION, 0x002A_0004);
        assert_eq!(IOCTL_VIGEM_PLUGIN_TARGET, 0x002A_0008);
        assert_eq!(IOCTL_VIGEM_UNPLUG_TARGET, 0x002A_000C);
        assert_eq!(IOCTL_XUSB_SUBMIT_REPORT, 0x002A_0010);

        assert_eq!(
            encode_vigem_check_version(VIGEM_COMMON_VERSION),
            [0x08, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00]
        );

        assert_eq!(
            encode_vigem_plugin_target(1),
            [
                0x10, 0x00, 0x00, 0x00, // size = 16
                0x01, 0x00, 0x00, 0x00, // serial_no = 1
                0x00, 0x00, 0x00, 0x00, // target_type = Xbox360Wired (0)
                0x5E, 0x04, // vendor_id = 0x045E
                0x8E, 0x02, // product_id = 0x028E
            ]
        );

        assert_eq!(
            encode_vigem_unplug_target(3),
            [0x08, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00]
        );

        let state = GamepadState {
            slot: 1,
            seq: 42,
            buttons: 0x1001, // A + DPad Up
            left_trigger: 0x80,
            right_trigger: 0xFF,
            thumb_lx: -32768,
            thumb_ly: 32767,
            thumb_rx: -1234,
            thumb_ry: 5678,
        };
        assert_eq!(
            encode_xusb_submit_report(2, &state),
            [
                0x14, 0x00, 0x00, 0x00, // size = 20
                0x02, 0x00, 0x00, 0x00, // serial_no = 2
                0x01, 0x10, // w_buttons = 0x1001 LE
                0x80, // b_left_trigger
                0xFF, // b_right_trigger
                0x00, 0x80, // s_thumb_lx = -32768 LE
                0xFF, 0x7F, // s_thumb_ly = 32767 LE
                0x2E, 0xFB, // s_thumb_rx = -1234 LE
                0x2E, 0x16, // s_thumb_ry = 5678 LE
            ]
        );
    }

    #[test]
    fn validates_four_slots_and_idempotent_connect_disconnect() {
        let backend = RecordingGamepadBackend::new(Some(VIGEM_DRIVER_NAME));
        let mut manager = GamepadManager::with_backend(false, Box::new(backend.clone()));

        assert_eq!(
            manager.driver_info(),
            GamepadDriverInfo {
                available: true,
                driver_name: Some(VIGEM_DRIVER_NAME.to_string()),
                max_slots: MAX_GAMEPAD_SLOTS,
            }
        );

        assert!(manager.set_slot_connected(MAX_GAMEPAD_SLOTS, true).is_err());
        assert!(
            manager
                .update_state(GamepadState {
                    slot: MAX_GAMEPAD_SLOTS,
                    ..Default::default()
                })
                .is_err()
        );

        for slot in 0..MAX_GAMEPAD_SLOTS {
            assert!(manager.set_slot_connected(slot, true).is_ok());
            // 重复连接保持幂等，不再调用后端。
            assert!(manager.set_slot_connected(slot, true).is_ok());
        }
        assert_eq!(manager.connected_slots(), [true, true, true, true]);

        // 断开槽位 2 会先提交归零报告再拔出，重复断开不触发二次调用。
        assert!(manager.set_slot_connected(2, false).is_ok());
        assert!(manager.set_slot_connected(2, false).is_ok());
        assert_eq!(manager.connected_slots(), [true, true, false, true]);

        let ops = backend.ops();
        assert_eq!(
            ops,
            vec![
                RecordedOp::Connect(0),
                RecordedOp::Connect(1),
                RecordedOp::Connect(2),
                RecordedOp::Connect(3),
                RecordedOp::Submit(GamepadState {
                    slot: 2,
                    ..Default::default()
                }),
                RecordedOp::Disconnect(2),
            ]
        );
    }

    #[test]
    fn auto_connects_on_first_state_and_drops_stale_seq_packets() {
        let backend = RecordingGamepadBackend::new(Some(VIGEM_DRIVER_NAME));
        let mut manager = GamepadManager::with_backend(false, Box::new(backend.clone()));

        let s1 = GamepadState {
            slot: 0,
            seq: 10,
            buttons: 0x1000,
            ..Default::default()
        };
        let stale = GamepadState {
            slot: 0,
            seq: 9,
            buttons: 0x2000,
            ..Default::default()
        };
        let duplicate = GamepadState {
            slot: 0,
            seq: 10,
            buttons: 0x4000,
            ..Default::default()
        };
        let s2 = GamepadState {
            slot: 0,
            seq: 11,
            buttons: 0x8000,
            thumb_lx: 12000,
            ..Default::default()
        };
        let unsequenced = GamepadState {
            slot: 0,
            seq: 0,
            buttons: 0x0010,
            ..Default::default()
        };

        assert!(manager.update_state(s1).is_ok());
        assert!(manager.update_state(stale).is_ok());
        assert!(manager.update_state(duplicate).is_ok());
        assert!(manager.update_state(s2).is_ok());
        assert!(manager.update_state(unsequenced).is_ok());
        assert_eq!(manager.connected_slots(), [true, false, false, false]);

        assert_eq!(
            backend.ops(),
            vec![
                RecordedOp::Connect(0),
                RecordedOp::Submit(s1),
                RecordedOp::Submit(s2),
                RecordedOp::Submit(unsequenced),
            ]
        );
    }

    #[test]
    fn drop_zeros_and_unplugs_all_connected_controllers() {
        let backend = RecordingGamepadBackend::new(Some(VIGEM_DRIVER_NAME));
        {
            let mut manager = GamepadManager::with_backend(false, Box::new(backend.clone()));
            let state = GamepadState {
                slot: 1,
                seq: 1,
                buttons: 0x1000,
                left_trigger: 255,
                ..Default::default()
            };
            assert!(manager.update_state(state).is_ok());
            assert!(manager.set_slot_connected(3, true).is_ok());
        }

        assert_eq!(
            backend.ops(),
            vec![
                RecordedOp::Connect(1),
                RecordedOp::Submit(GamepadState {
                    slot: 1,
                    seq: 1,
                    buttons: 0x1000,
                    left_trigger: 255,
                    ..Default::default()
                }),
                RecordedOp::Connect(3),
                RecordedOp::Submit(GamepadState {
                    slot: 1,
                    ..Default::default()
                }),
                RecordedOp::Disconnect(1),
                RecordedOp::Submit(GamepadState {
                    slot: 3,
                    ..Default::default()
                }),
                RecordedOp::Disconnect(3),
                RecordedOp::DisconnectAll,
            ]
        );
    }

    #[test]
    fn disabled_and_unavailable_modes_guard_backend_calls() {
        let backend = RecordingGamepadBackend::new(Some(VIGEM_DRIVER_NAME));
        {
            let mut disabled = GamepadManager::with_backend(true, Box::new(backend.clone()));
            assert!(disabled.is_disabled());
            assert_eq!(disabled.driver_info(), GamepadDriverInfo::default());
            assert!(disabled.set_slot_connected(0, true).is_ok());
            assert!(
                disabled
                    .update_state(GamepadState {
                        slot: 0,
                        seq: 1,
                        buttons: 0x1000,
                        ..Default::default()
                    })
                    .is_ok()
            );
            assert_eq!(disabled.connected_slots(), [false; 4]);
        }
        // 禁用模式下即使 Drop 也不会触碰后端设备。
        assert!(backend.ops().is_empty());

        let mut unavailable = GamepadManager::with_backend(false, Box::new(NullGamepadBackend));
        assert_eq!(unavailable.driver_info(), GamepadDriverInfo::default());
        assert!(unavailable.set_slot_connected(0, true).is_err());
        assert!(
            unavailable
                .update_state(GamepadState {
                    slot: 0,
                    seq: 1,
                    buttons: 0x1000,
                    ..Default::default()
                })
                .is_err()
        );
        assert!(unavailable.set_slot_connected(0, false).is_ok());
    }
}
