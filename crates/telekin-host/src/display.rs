//! 显示模式回滚与独立的 Windows 隐私遮罩控制。

#[cfg(windows)]
use std::collections::BTreeMap;
#[cfg(windows)]
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU8, Ordering},
};

use serde::Serialize;
use telekin_protocol::{MonitorInfo, PrivacyScreenMode};

/// 单台主机允许挂载的虚拟显示器上限。
pub const MAX_VIRTUAL_MONITORS: u32 = telekin_protocol::MAX_VIRTUAL_MONITORS;

#[derive(Debug, Clone, Default, Serialize)]
pub struct VirtualDisplaySummary {
    pub driver_name: Option<String>,
    pub virtual_monitor_count: u32,
}

pub trait PrivacyScreenController: Send + Sync {
    fn set_enabled(&self, enabled: bool) -> Result<PrivacyScreenMode, String>;
    fn current_mode(&self) -> PrivacyScreenMode;
}

pub struct DwmPrivacyScreen {
    #[cfg(windows)]
    thread: Arc<Mutex<Option<win::PrivacyThreadHandle>>>,
    #[cfg(windows)]
    mode: Arc<AtomicU8>,
}

impl Default for DwmPrivacyScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl DwmPrivacyScreen {
    pub fn new() -> Self {
        Self {
            #[cfg(windows)]
            thread: Arc::new(Mutex::new(None)),
            #[cfg(windows)]
            mode: Arc::new(AtomicU8::new(0)),
        }
    }
}

impl PrivacyScreenController for DwmPrivacyScreen {
    /// 串行化开关操作，关闭时等待遮罩线程清理窗口。
    fn set_enabled(&self, enabled: bool) -> Result<PrivacyScreenMode, String> {
        #[cfg(windows)]
        {
            let mut thread = self
                .thread
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if enabled && self.current_mode() == PrivacyScreenMode::DwmCurtain {
                return Ok(PrivacyScreenMode::DwmCurtain);
            }
            if let Some(previous) = thread.take() {
                previous.stop()?;
            }
            if enabled {
                *thread = Some(win::PrivacyThreadHandle::start(Arc::clone(&self.mode))?);
                return Ok(self.current_mode());
            }
        }
        #[cfg(not(windows))]
        if enabled {
            return Err("DWM 隐私遮罩仅在 Windows 上可用".into());
        }
        Ok(PrivacyScreenMode::Off)
    }

    fn current_mode(&self) -> PrivacyScreenMode {
        #[cfg(windows)]
        if self.mode.load(Ordering::Acquire) == win::CURTAIN_ACTIVE {
            return PrivacyScreenMode::DwmCurtain;
        }
        PrivacyScreenMode::Off
    }
}

impl Drop for DwmPrivacyScreen {
    fn drop(&mut self) {
        if let Err(error) = self.set_enabled(false) {
            tracing::warn!(%error, "关闭隐私遮罩失败");
        }
    }
}

pub struct DisplayTopologyManager {
    #[cfg(windows)]
    originals: BTreeMap<String, win::DisplayMode>,
    #[cfg(windows)]
    created_virtual_outputs: Vec<String>,
}

impl Default for DisplayTopologyManager {
    fn default() -> Self {
        Self::new()
    }
}

impl DisplayTopologyManager {
    pub fn new() -> Self {
        Self {
            #[cfg(windows)]
            originals: BTreeMap::new(),
            #[cfg(windows)]
            created_virtual_outputs: Vec::new(),
        }
    }

    /// 汇总 Windows 识别到的虚拟驱动和连接到桌面的虚拟输出。
    pub fn probe_virtual_display() -> VirtualDisplaySummary {
        #[cfg(windows)]
        return win::probe_virtual_display();
        #[cfg(not(windows))]
        VirtualDisplaySummary::default()
    }

    /// 创建并挂载新的虚拟显示器，在会话断开时由 `restore_all` 自动卸载恢复。
    pub fn create_virtual_display(
        &mut self,
        monitors: &[MonitorInfo],
        width: u32,
        height: u32,
        refresh_hz: u32,
    ) -> Result<String, String> {
        validate_display_mode(width, height, refresh_hz)?;
        let summary = Self::probe_virtual_display();
        if summary.driver_name.is_none() {
            return Err(
                "未检测到 IddCx 虚拟屏驱动（如 Telekin Virtual Display / Parsec VDD），安装后即可创建虚拟屏；当前仍支持物理屏分辨率切换与断开自动恢复"
                    .into(),
            );
        }
        validate_virtual_monitor_limit(summary.virtual_monitor_count)?;

        #[cfg(windows)]
        {
            let Some(device_name) = win::find_unattached_virtual_output() else {
                return Ok(
                    "已检测到的虚拟显示器输出均已启用，可直接通过分辨率/刷新率模式切换调整当前虚拟屏"
                        .into(),
                );
            };
            let pos_x = monitors
                .iter()
                .map(|m| m.left.saturating_add(m.width as i32))
                .max()
                .unwrap_or(0);
            let pos_y = monitors
                .iter()
                .find(|m| m.primary)
                .or_else(|| monitors.first())
                .map(|m| m.top)
                .unwrap_or(0);
            win::attach_virtual_output(
                &device_name,
                pos_x,
                pos_y,
                win::DisplayMode {
                    width,
                    height,
                    refresh_hz,
                },
            )?;
            if !self
                .created_virtual_outputs
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&device_name))
            {
                self.created_virtual_outputs.push(device_name.clone());
            }
            Ok(format!(
                "已创建虚拟显示器 {device_name}（{width}×{height} @ {refresh_hz} Hz）"
            ))
        }
        #[cfg(not(windows))]
        {
            let _ = monitors;
            Err("虚拟显示器管理仅在 Windows 上可用".into())
        }
    }

    /// 移除并卸载指定的虚拟显示器（保护唯一屏幕与物理屏幕不被误删）。
    pub fn remove_virtual_display(
        &mut self,
        monitors: &[MonitorInfo],
        monitor_index: u32,
    ) -> Result<String, String> {
        if monitors.len() <= 1 {
            return Err("当前远程连接仅有该虚拟屏，无法删除".into());
        }
        let target = monitors
            .iter()
            .find(|monitor| monitor.index == monitor_index)
            .ok_or_else(|| "找不到指定的显示器".to_string())?;

        #[cfg(windows)]
        {
            let Some(device_name) = win::resolve_virtual_monitor_device(&target.name) else {
                return Err("该显示器为物理屏幕，仅支持删除虚拟显示器".into());
            };
            win::detach_display(&device_name)?;
            self.created_virtual_outputs
                .retain(|existing| !existing.eq_ignore_ascii_case(&device_name));
            self.originals
                .retain(|existing, _| !existing.eq_ignore_ascii_case(&device_name));
            Ok(format!("已移除虚拟显示器 {device_name}"))
        }
        #[cfg(not(windows))]
        {
            let _ = target;
            Err("虚拟显示器管理仅在 Windows 上可用".into())
        }
    }

    /// 通过采集枚举使用的 GDI 设备名定位显示器，首次成功切换时记录原始模式。
    pub fn apply_mode(
        &mut self,
        monitor: &MonitorInfo,
        width: u32,
        height: u32,
        refresh_hz: u32,
    ) -> Result<String, String> {
        validate_display_mode(width, height, refresh_hz)?;
        #[cfg(windows)]
        {
            let (device_name, original) = win::current_mode(&monitor.name)?;
            win::apply_mode(
                &device_name,
                win::DisplayMode {
                    width,
                    height,
                    refresh_hz,
                },
            )?;
            self.originals
                .entry(device_name.clone())
                .or_insert(original);
            Ok(format!(
                "显示器 {device_name} 已切换至 {width}×{height} @ {refresh_hz} Hz"
            ))
        }
        #[cfg(not(windows))]
        {
            let _ = monitor;
            Err("显示模式切换仅在 Windows 上可用".into())
        }
    }

    /// 尝试卸载本会话创建的虚拟屏并恢复全部显示器原始模式，保留失败项供显式重试或 Drop 重试。
    pub fn restore_all(&mut self) -> Result<String, String> {
        #[cfg(windows)]
        {
            let mut failures = Vec::new();
            let mut remaining_created = Vec::new();
            for output in self.created_virtual_outputs.drain(..) {
                match win::detach_display(&output) {
                    Ok(()) => {
                        self.originals
                            .retain(|existing, _| !existing.eq_ignore_ascii_case(&output));
                    }
                    Err(error) => {
                        failures.push(error);
                        remaining_created.push(output);
                    }
                }
            }
            self.created_virtual_outputs = remaining_created;

            self.originals
                .retain(|name, mode| match win::apply_mode(name, *mode) {
                    Ok(()) => false,
                    Err(error) => {
                        failures.push(error);
                        true
                    }
                });
            if !failures.is_empty() {
                return Err(format!("恢复显示模式失败（{}）", failures.join("；")));
            }
        }
        Ok("原始显示模式已恢复".into())
    }
}

impl Drop for DisplayTopologyManager {
    fn drop(&mut self) {
        if let Err(error) = self.restore_all() {
            tracing::warn!(%error, "退出时恢复显示模式失败");
        }
    }
}

/// 根据适配器描述或 ID 识别常见虚拟显示驱动。
pub fn is_virtual_adapter_description(desc: &str) -> bool {
    let desc = desc.to_ascii_lowercase();
    [
        "virtual display",
        "iddcx",
        "mttvdd",
        "parsec",
        "sudovda",
        "telekinvdd",
        "telekin virtual",
        "gameviewer virtual",
        "mumu virtual",
        "indirect display",
    ]
    .iter()
    .any(|name| desc.contains(name))
}

/// 校验当前虚拟显示器数量是否已达上限。
pub fn validate_virtual_monitor_limit(virtual_monitor_count: u32) -> Result<(), String> {
    if virtual_monitor_count >= MAX_VIRTUAL_MONITORS {
        return Err(format!(
            "屏幕数量已达上限（最多 {MAX_VIRTUAL_MONITORS} 块虚拟屏）"
        ));
    }
    Ok(())
}

/// 调整 Windows 原生窗口透明度（用于 Tauri 悬浮小窗，自动裁剪至 `0.35..=1.0`）。
pub fn set_window_opacity(hwnd: isize, opacity: f64) -> Result<(), String> {
    let clamped = if opacity.is_finite() {
        opacity.clamp(0.35, 1.0)
    } else {
        1.0
    };
    #[cfg(windows)]
    {
        win::set_window_opacity(hwnd, clamped)
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, clamped);
        Ok(())
    }
}

/// 校验分辨率范围、像素对齐和刷新率范围。
fn validate_display_mode(width: u32, height: u32, refresh_hz: u32) -> Result<(), String> {
    if !(640..=7680).contains(&width) || !(480..=4320).contains(&height) {
        return Err("分辨率范围为 640×480 至 7680×4320".into());
    }
    if !width.is_multiple_of(2) || !height.is_multiple_of(2) {
        return Err("显示宽度和高度必须为偶数".into());
    }
    if !(24..=240).contains(&refresh_hz) {
        return Err("显示刷新率范围为 24 至 240 Hz".into());
    }
    Ok(())
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc::{SyncSender, sync_channel};
    use std::thread::{self, JoinHandle};

    use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINTL, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        BLACK_BRUSH, CDS_FULLSCREEN, CDS_NORESET, CDS_TYPE, CDS_UPDATEREGISTRY,
        ChangeDisplaySettingsExW, DEVMODEW, DISP_CHANGE_SUCCESSFUL,
        DISPLAY_DEVICE_ATTACHED_TO_DESKTOP, DISPLAY_DEVICEW, DM_DISPLAYFREQUENCY, DM_PELSHEIGHT,
        DM_PELSWIDTH, DM_POSITION, ENUM_CURRENT_SETTINGS, EnumDisplayDevicesW,
        EnumDisplaySettingsW, GetStockObject, HBRUSH,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{Error, PCWSTR};

    use super::*;

    #[derive(Clone, Copy)]
    pub(super) struct DisplayMode {
        pub width: u32,
        pub height: u32,
        pub refresh_hz: u32,
    }

    fn adapters() -> impl Iterator<Item = DISPLAY_DEVICEW> {
        (0..).map_while(|index| {
            let mut device = DISPLAY_DEVICEW {
                cb: size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            unsafe { EnumDisplayDevicesW(None, index, &mut device, 0) }
                .as_bool()
                .then_some(device)
        })
    }

    fn device_string(wide: &[u16]) -> String {
        let end = wide.iter().position(|&ch| ch == 0).unwrap_or(wide.len());
        String::from_utf16_lossy(&wide[..end])
    }

    fn is_virtual_adapter(adapter: &DISPLAY_DEVICEW) -> bool {
        let description = device_string(&adapter.DeviceString);
        let id = device_string(&adapter.DeviceID);
        is_virtual_adapter_description(&description)
            || is_virtual_adapter_description(&id)
            || id.to_ascii_lowercase().starts_with(r"root\display")
    }

    pub(super) fn probe_virtual_display() -> VirtualDisplaySummary {
        let mut summary = VirtualDisplaySummary::default();
        for adapter in adapters() {
            if is_virtual_adapter(&adapter) {
                let description = device_string(&adapter.DeviceString);
                let id = device_string(&adapter.DeviceID);
                summary.driver_name.get_or_insert({
                    if description.is_empty() {
                        id
                    } else {
                        description
                    }
                });
                if adapter.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP != 0 {
                    summary.virtual_monitor_count += 1;
                }
            }
        }
        summary
    }

    pub(super) fn find_unattached_virtual_output() -> Option<String> {
        adapters()
            .find(|adapter| {
                is_virtual_adapter(adapter)
                    && (adapter.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP) == 0
            })
            .map(|adapter| device_string(&adapter.DeviceName))
            .filter(|name| !name.is_empty())
    }

    pub(super) fn resolve_virtual_monitor_device(name: &str) -> Option<String> {
        adapters()
            .find(|adapter| {
                is_virtual_adapter(adapter)
                    && device_string(&adapter.DeviceName).eq_ignore_ascii_case(name)
            })
            .map(|adapter| device_string(&adapter.DeviceName))
    }

    pub(super) fn attach_virtual_output(
        name: &str,
        pos_x: i32,
        pos_y: i32,
        mode: DisplayMode,
    ) -> Result<(), String> {
        let device: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let mut settings = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            dmFields: DM_POSITION | DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY,
            dmPelsWidth: mode.width,
            dmPelsHeight: mode.height,
            dmDisplayFrequency: mode.refresh_hz,
            ..Default::default()
        };
        settings.Anonymous1.Anonymous2.dmPosition = POINTL { x: pos_x, y: pos_y };

        let staged = unsafe {
            ChangeDisplaySettingsExW(
                PCWSTR(device.as_ptr()),
                Some(&settings),
                None,
                CDS_UPDATEREGISTRY | CDS_NORESET,
                None,
            )
        };
        if staged != DISP_CHANGE_SUCCESSFUL {
            return Err(format!(
                "挂载虚拟显示器 {name}（{}×{} @ {} Hz）失败（Windows 显示状态码 {}）",
                mode.width, mode.height, mode.refresh_hz, staged.0
            ));
        }

        let committed = unsafe { ChangeDisplaySettingsExW(None, None, None, CDS_TYPE(0), None) };
        if committed != DISP_CHANGE_SUCCESSFUL {
            return Err(format!(
                "提交虚拟显示器 {name} 拓扑变更失败（Windows 显示状态码 {}）",
                committed.0
            ));
        }
        Ok(())
    }

    pub(super) fn detach_display(name: &str) -> Result<(), String> {
        let device: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let mut settings = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            dmFields: DM_PELSWIDTH | DM_PELSHEIGHT | DM_POSITION,
            dmPelsWidth: 0,
            dmPelsHeight: 0,
            ..Default::default()
        };
        settings.Anonymous1.Anonymous2.dmPosition = POINTL { x: 0, y: 0 };

        let result = unsafe {
            ChangeDisplaySettingsExW(
                PCWSTR(device.as_ptr()),
                Some(&settings),
                None,
                CDS_UPDATEREGISTRY,
                None,
            )
        };
        if result != DISP_CHANGE_SUCCESSFUL {
            return Err(format!(
                "卸载虚拟显示器 {name} 失败（Windows 显示状态码 {}）",
                result.0
            ));
        }
        Ok(())
    }

    pub(super) fn set_window_opacity(hwnd: isize, clamped_opacity: f64) -> Result<(), String> {
        if hwnd == 0 {
            return Err("无效的窗口句柄".into());
        }
        let hwnd = HWND(hwnd as *mut c_void);
        let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) };
        let layered_style = ex_style | WS_EX_LAYERED.0 as i32;
        if layered_style != ex_style {
            unsafe {
                SetWindowLongW(hwnd, GWL_EXSTYLE, layered_style);
            }
        }
        let alpha = if clamped_opacity >= 0.995 {
            255u8
        } else {
            (clamped_opacity * 255.0).round().clamp(0.0, 255.0) as u8
        };
        unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA) }
            .map_err(|error| format!("设置窗口透明度失败（{error}）"))
    }

    pub(super) fn current_mode(name: &str) -> Result<(String, DisplayMode), String> {
        let device = adapters()
            .find(|adapter| {
                adapter.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP != 0
                    && device_string(&adapter.DeviceName).eq_ignore_ascii_case(name)
            })
            .ok_or_else(|| format!("找不到已连接的显示器 {name}"))?;
        let mut mode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        if !unsafe {
            EnumDisplaySettingsW(
                PCWSTR(device.DeviceName.as_ptr()),
                ENUM_CURRENT_SETTINGS,
                &mut mode,
            )
        }
        .as_bool()
        {
            return Err(format!("读取显示器 {name} 的当前模式失败"));
        }
        Ok((
            device_string(&device.DeviceName),
            DisplayMode {
                width: mode.dmPelsWidth,
                height: mode.dmPelsHeight,
                refresh_hz: mode.dmDisplayFrequency,
            },
        ))
    }

    /// 临时应用显示模式，保留注册表中的启动设置。
    pub(super) fn apply_mode(name: &str, mode: DisplayMode) -> Result<(), String> {
        let device: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let settings = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            dmFields: DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY,
            dmPelsWidth: mode.width,
            dmPelsHeight: mode.height,
            dmDisplayFrequency: mode.refresh_hz,
            ..Default::default()
        };
        let result = unsafe {
            ChangeDisplaySettingsExW(
                PCWSTR(device.as_ptr()),
                Some(&settings),
                None,
                CDS_FULLSCREEN,
                None,
            )
        };
        if result != DISP_CHANGE_SUCCESSFUL {
            return Err(format!(
                "显示器 {name} 切换至 {}×{} @ {} Hz 失败（Windows 显示状态码 {}）",
                mode.width, mode.height, mode.refresh_hz, result.0
            ));
        }
        Ok(())
    }

    pub(super) const CURTAIN_ACTIVE: u8 = 1;
    const STOP_TIMER_ID: usize = 1;

    pub(super) struct PrivacyThreadHandle {
        hwnd: usize,
        stopping: Arc<AtomicBool>,
        join: JoinHandle<()>,
    }

    impl PrivacyThreadHandle {
        /// 等待创建结果，确保启动失败时线程已经销毁窗口并退出。
        pub(super) fn start(mode: Arc<AtomicU8>) -> Result<Self, String> {
            let (ready_tx, ready_rx) = sync_channel(1);
            let stopping = Arc::new(AtomicBool::new(false));
            let stop_signal = Arc::clone(&stopping);
            let join = thread::Builder::new()
                .name("telekin-privacy".into())
                .spawn(move || {
                    if let Err(error) = run_curtain(&ready_tx, &mode, &stop_signal) {
                        let _ = ready_tx.send(Err(error));
                    }
                })
                .map_err(|error| format!("启动隐私遮罩线程失败（{error}）"))?;
            match ready_rx.recv() {
                Ok(Ok(hwnd)) => Ok(Self {
                    hwnd,
                    stopping,
                    join,
                }),
                result => {
                    let _ = join.join();
                    Err(result
                        .ok()
                        .and_then(Result::err)
                        .unwrap_or_else(|| "隐私遮罩线程提前退出".into()))
                }
            }
        }

        /// WM_CLOSE 正常唤醒消息泵，定时器处理消息投递失败的情况。
        pub(super) fn stop(self) -> Result<(), String> {
            if !self.join.is_finished() {
                self.stopping.store(true, Ordering::Release);
                let _ = unsafe {
                    PostMessageW(HWND(self.hwnd as *mut _), WM_CLOSE, WPARAM(0), LPARAM(0))
                };
            }
            self.join.join().map_err(|_| "隐私遮罩线程异常退出".into())
        }
    }

    struct CurtainWindow(HWND);
    impl Drop for CurtainWindow {
        fn drop(&mut self) {
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }

    struct CurtainClass<'a> {
        name: &'a [u16],
        instance: HINSTANCE,
    }
    impl Drop for CurtainClass<'_> {
        fn drop(&mut self) {
            let _ = unsafe { UnregisterClassW(PCWSTR(self.name.as_ptr()), self.instance) };
        }
    }

    struct ActiveCurtain<'a>(&'a AtomicU8);
    impl Drop for ActiveCurtain<'_> {
        fn drop(&mut self) {
            self.0.store(0, Ordering::Release);
        }
    }

    /// 将遮罩铺满当前虚拟桌面，包含位于主屏左侧或上方的显示器。
    fn show_curtain(hwnd: HWND) -> windows::core::Result<()> {
        unsafe {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        }
    }

    /// 拓扑变化时调整已显示的遮罩，创建期间等待捕获排除校验完成后再显示。
    unsafe extern "system" fn curtain_proc(
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
            WM_DISPLAYCHANGE => {
                if unsafe { IsWindowVisible(hwnd).as_bool() }
                    && let Err(error) = show_curtain(hwnd)
                {
                    tracing::warn!(%error, "调整隐私遮罩覆盖范围失败");
                }
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
    }

    /// 旧版 Windows 会把排除捕获降级为捕获黑屏，因此先检查真实的系统构建号。
    fn supports_capture_exclusion() -> bool {
        #[repr(C)]
        struct VersionInfo {
            size: u32,
            major: u32,
            minor: u32,
            build: u32,
            platform: u32,
            service_pack: [u16; 128],
        }
        #[link(name = "ntdll")]
        unsafe extern "system" {
            fn RtlGetVersion(version: *mut VersionInfo) -> i32;
        }
        let mut version = VersionInfo {
            size: size_of::<VersionInfo>() as u32,
            major: 0,
            minor: 0,
            build: 0,
            platform: 0,
            service_pack: [0; 128],
        };
        (unsafe { RtlGetVersion(&mut version) }) == 0
            && (version.major, version.build) >= (10, 19041)
    }

    /// 在同一线程创建、显示和销毁窗口。捕获排除确认前保持隐藏。
    fn run_curtain(
        ready: &SyncSender<Result<usize, String>>,
        mode: &AtomicU8,
        stopping: &AtomicBool,
    ) -> Result<(), String> {
        if !supports_capture_exclusion() {
            return Err("隐私遮罩的捕获排除需要 Windows 10 2004 或更高版本".into());
        }
        let width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
        let height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
        if width <= 0 || height <= 0 {
            return Err("当前桌面没有可用的显示区域，无法启用隐私遮罩".into());
        }
        let _active = ActiveCurtain(mode);
        let instance = unsafe { GetModuleHandleW(None) }
            .map_err(|error| format!("获取隐私遮罩模块失败（{error}）"))?;
        let instance = HINSTANCE(instance.0);
        let thread_id = unsafe { GetCurrentThreadId() };
        let class_name: Vec<u16> = format!("TelekinPrivacyCurtain-{thread_id}")
            .encode_utf16()
            .chain([0])
            .collect();
        let class = WNDCLASSW {
            lpfnWndProc: Some(curtain_proc),
            hInstance: instance,
            hbrBackground: HBRUSH(unsafe { GetStockObject(BLACK_BRUSH) }.0),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        if unsafe { RegisterClassW(&class) } == 0 {
            return Err(format!("注册隐私遮罩窗口类失败（{}）", Error::from_win32()));
        }
        let _class = CurtainClass {
            name: &class_name,
            instance,
        };
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE,
                class.lpszClassName,
                None,
                WS_POPUP,
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                width,
                height,
                None,
                None,
                instance,
                None,
            )
        }
        .map(CurtainWindow)
        .map_err(|error| format!("创建隐私遮罩窗口失败（{error}）"))?;
        let hwnd = window.0;
        unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA) }
            .map_err(|error| format!("设置隐私遮罩透明度失败（{error}）"))?;
        let mut affinity = 0;
        unsafe {
            SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)
                .and_then(|()| GetWindowDisplayAffinity(hwnd, &mut affinity))
        }
        .map_err(|error| format!("无法将隐私遮罩排除在屏幕捕获之外（{error}）"))?;
        if affinity != WDA_EXCLUDEFROMCAPTURE.0 {
            return Err("Windows 未启用隐私遮罩的捕获排除".into());
        }
        if unsafe { SetTimer(hwnd, STOP_TIMER_ID, 250, None) } == 0 {
            return Err(format!(
                "创建隐私遮罩停止定时器失败（{}）",
                Error::from_win32()
            ));
        }
        show_curtain(hwnd).map_err(|error| format!("显示隐私遮罩失败（{error}）"))?;
        mode.store(CURTAIN_ACTIVE, Ordering::Release);
        if ready.send(Ok(hwnd.0 as usize)).is_err() {
            return Ok(());
        }

        let mut message = MSG::default();
        while !stopping.load(Ordering::Acquire) {
            let result = unsafe { GetMessageW(&mut message, None, 0, 0) }.0;
            if result == -1 {
                tracing::warn!(error = %Error::from_win32(), "隐私遮罩消息泵失败");
                break;
            }
            if result == 0 || (message.hwnd == hwnd && message.message == WM_CLOSE) {
                break;
            }
            unsafe { DispatchMessageW(&message) };
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use telekin_protocol::MonitorInfo;

    use super::{
        DisplayTopologyManager, MAX_VIRTUAL_MONITORS, is_virtual_adapter_description,
        validate_display_mode, validate_virtual_monitor_limit,
    };

    fn sample_monitor(index: u32, name: &str, primary: bool) -> MonitorInfo {
        MonitorInfo {
            index,
            name: name.to_string(),
            width: 1920,
            height: 1080,
            left: (index as i32) * 1920,
            top: 0,
            primary,
        }
    }

    #[test]
    fn identifies_virtual_adapters_case_insensitively() {
        for description in [
            "Virtual Display Adapter",
            "IddCx",
            "MTTVDD",
            "Parsec",
            "SudoVDA",
            "TelekinVDD",
            "Telekin Virtual Monitor",
            "GameViewer Virtual",
            "MuMu Virtual",
            "Indirect Display",
        ] {
            assert!(is_virtual_adapter_description(description), "{description}");
        }
        assert!(!is_virtual_adapter_description("NVIDIA GeForce RTX"));
        assert!(!is_virtual_adapter_description(""));
    }

    #[test]
    fn validates_display_mode_bounds_and_even_dimensions() {
        for mode in [(640, 480, 24), (7680, 4320, 240), (1920, 1080, 60)] {
            assert!(
                validate_display_mode(mode.0, mode.1, mode.2).is_ok(),
                "{mode:?}"
            );
        }
        for mode in [
            (638, 480, 24),
            (7682, 480, 24),
            (640, 478, 24),
            (640, 4322, 24),
            (641, 480, 24),
            (640, 481, 24),
            (640, 480, 23),
            (640, 480, 241),
        ] {
            assert!(
                validate_display_mode(mode.0, mode.1, mode.2).is_err(),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn validates_virtual_monitor_limit() {
        for count in 0..MAX_VIRTUAL_MONITORS {
            assert!(validate_virtual_monitor_limit(count).is_ok());
        }
        let err = validate_virtual_monitor_limit(MAX_VIRTUAL_MONITORS).unwrap_err();
        assert_eq!(err, "屏幕数量已达上限（最多 4 块虚拟屏）");
        assert!(validate_virtual_monitor_limit(MAX_VIRTUAL_MONITORS + 1).is_err());
    }

    #[test]
    fn remove_virtual_display_guards_sole_screen_and_missing_monitor() {
        let mut manager = DisplayTopologyManager::new();
        let single = vec![sample_monitor(0, r"\\.\DISPLAY1", true)];
        let err = manager.remove_virtual_display(&single, 0).unwrap_err();
        assert_eq!(err, "当前远程连接仅有该虚拟屏，无法删除");

        let empty: Vec<MonitorInfo> = Vec::new();
        assert_eq!(
            manager.remove_virtual_display(&empty, 0).unwrap_err(),
            "当前远程连接仅有该虚拟屏，无法删除"
        );

        let dual = vec![
            sample_monitor(0, r"\\.\DISPLAY1", true),
            sample_monitor(1, r"\\.\DISPLAY2", false),
        ];
        assert_eq!(
            manager.remove_virtual_display(&dual, 99).unwrap_err(),
            "找不到指定的显示器"
        );
    }

    #[test]
    fn create_virtual_display_rejects_invalid_dimensions_before_driver_probe() {
        let mut manager = DisplayTopologyManager::new();
        let monitors = vec![sample_monitor(0, r"\\.\DISPLAY1", true)];
        assert!(
            manager
                .create_virtual_display(&monitors, 320, 240, 60)
                .is_err()
        );
        assert!(
            manager
                .create_virtual_display(&monitors, 1921, 1080, 60)
                .is_err()
        );
        assert!(
            manager
                .create_virtual_display(&monitors, 1920, 1080, 10)
                .is_err()
        );
    }
}
