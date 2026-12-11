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
        }
    }

    /// 汇总 Windows 识别到的虚拟驱动和连接到桌面的虚拟输出。
    pub fn probe_virtual_display() -> VirtualDisplaySummary {
        #[cfg(windows)]
        return win::probe_virtual_display();
        #[cfg(not(windows))]
        VirtualDisplaySummary::default()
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

    /// 尝试恢复全部显示器，保留失败项供显式重试或 Drop 重试。
    pub fn restore_all(&mut self) -> Result<String, String> {
        #[cfg(windows)]
        {
            let mut failures = Vec::new();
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
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc::{SyncSender, sync_channel};
    use std::thread::{self, JoinHandle};

    use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        BLACK_BRUSH, CDS_FULLSCREEN, ChangeDisplaySettingsExW, DEVMODEW, DISP_CHANGE_SUCCESSFUL,
        DISPLAY_DEVICE_ATTACHED_TO_DESKTOP, DISPLAY_DEVICEW, DM_DISPLAYFREQUENCY, DM_PELSHEIGHT,
        DM_PELSWIDTH, ENUM_CURRENT_SETTINGS, EnumDisplayDevicesW, EnumDisplaySettingsW,
        GetStockObject, HBRUSH,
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

    pub(super) fn probe_virtual_display() -> VirtualDisplaySummary {
        let mut summary = VirtualDisplaySummary::default();
        for adapter in adapters() {
            let description = device_string(&adapter.DeviceString);
            let id = device_string(&adapter.DeviceID);
            if is_virtual_adapter_description(&description)
                || is_virtual_adapter_description(&id)
                || id.to_ascii_lowercase().starts_with(r"root\display")
            {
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
    use super::{is_virtual_adapter_description, validate_display_mode};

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
}
