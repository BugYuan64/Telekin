//! Windows 屏幕采集与显示器枚举模块。
//!
//! 职责：
//! - 启用 Per-Monitor V2 DPI 感知，确保采集分辨率与虚拟桌面坐标为真实物理像素；
//! - 枚举 Windows 显示器列表并将主显示器排序至索引 0；
//! - 优先使用 DXGI Desktop Duplication (D3D11) 高速捕获桌面帧，不可用时自动回退至 GDI `BitBlt`；
//! - 提供内置合成动态测试画面源 (`SyntheticCapturer`)，便于无物理屏或自动化端到端联调。
//!
//! 通过 `windows` 调用 Win32 图形 API，并用 `telekin_protocol::MonitorInfo` 描述目标显示器。
//! 向编码管线交付紧密排列的 BGRA 帧，帧率控制和缩放由下游处理。

use telekin_protocol::MonitorInfo;
use tracing::{info, warn};

/// 单帧捕获图像（32 位 BGRA 紧密排列，步长 = `width * 4`）。
#[derive(Debug, Clone)]
pub struct CapturedFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// 供视频管线独占使用的采集接口，各实现返回同一 BGRA 帧格式。
pub trait FrameSource: Send {
    /// 采集一帧 BGRA 画面。DXGI 等待超时时复用缓存帧，采集失败时返回错误。
    fn capture_frame(&mut self) -> Result<CapturedFrame, String>;
    /// 当前采集器输出的画面尺寸 `(width, height)`。
    fn dimensions(&self) -> (u32, u32);
    /// 当前采集后端名称（用于日志与遥测）。
    fn backend_name(&self) -> &'static str;
}

/// 在进程启动早期请求 Per-Monitor V2 DPI 感知，使 Win32 坐标对应物理像素。系统拒绝时继续启动。
pub fn enable_dpi_awareness() {
    #[cfg(windows)]
    {
        use windows::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
        };
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
    }
}

/// 枚举主机显示器，优先将主屏排在首位。测试模式或系统枚举无结果时提供 1280×720 的显示器描述。
pub fn enumerate_monitors(test_pattern: bool) -> Vec<MonitorInfo> {
    if test_pattern {
        return vec![MonitorInfo {
            index: 0,
            name: "Telekin Synthetic 720p".to_string(),
            width: 1280,
            height: 720,
            left: 0,
            top: 0,
            primary: true,
        }];
    }

    #[cfg(windows)]
    {
        let monitors = win_capture::enumerate_windows_monitors();
        if !monitors.is_empty() {
            return monitors;
        }
    }

    vec![MonitorInfo {
        index: 0,
        name: "Default Display".to_string(),
        width: 1280,
        height: 720,
        left: 0,
        top: 0,
        primary: true,
    }]
}

/// 在 Windows 上优先创建 DXGI 采集器，初始化失败后尝试 GDI 并传播 GDI 错误。
/// 测试模式和非 Windows 平台使用合成画面源。
pub fn create_frame_source(monitor: &MonitorInfo, test_pattern: bool) -> Result<Box<dyn FrameSource>, String> {
    if test_pattern {
        info!(width = monitor.width, height = monitor.height, "启用合成动态测试画面采集器");
        return Ok(Box::new(SyntheticCapturer::new(monitor.width, monitor.height)));
    }

    #[cfg(windows)]
    {
        match win_capture::DxgiCapturer::new(monitor) {
            Ok(dxgi) => {
                info!(
                    monitor = monitor.index,
                    width = monitor.width,
                    height = monitor.height,
                    "屏幕采集已启动: DXGI Desktop Duplication"
                );
                Ok(Box::new(dxgi))
            }
            Err(err) => {
                warn!(
                    monitor = monitor.index,
                    reason = %err,
                    "DXGI Desktop Duplication 初始化失败，自动回退至 GDI BitBlt 采集"
                );
                let gdi = win_capture::GdiCapturer::new(monitor)?;
                Ok(Box::new(gdi))
            }
        }
    }

    #[cfg(not(windows))]
    {
        Ok(Box::new(SyntheticCapturer::new(monitor.width, monitor.height)))
    }
}

/// 合成动画测试画面源：渲染深色渐变背景、动态移动亮块与进度扫描条，用于验证端到端实时画面。
pub struct SyntheticCapturer {
    width: u32,
    height: u32,
    frame_index: u64,
    buffer: Vec<u8>,
}

impl SyntheticCapturer {
    /// 创建合成画面源，宽高分别至少为 320 和 240，并向下取为偶数。
    pub fn new(width: u32, height: u32) -> Self {
        let w = width.max(320) & !1;
        let h = height.max(240) & !1;
        Self {
            width: w,
            height: h,
            frame_index: 0,
            buffer: vec![0u8; (w * h * 4) as usize],
        }
    }
}

impl FrameSource for SyntheticCapturer {
    /// 按帧序号更新测试图案，并返回独立的 BGRA 帧缓冲。
    fn capture_frame(&mut self) -> Result<CapturedFrame, String> {
        let w = self.width as usize;
        let h = self.height as usize;
        let t = self.frame_index as usize;
        self.frame_index = self.frame_index.wrapping_add(1);

        let box_size = 96usize.min(w / 4).min(h / 4);
        let box_x = (t * 7) % (w - box_size).max(1);
        let max_box_y = h.saturating_sub(box_size) as isize;
        let center_y = (h / 2) as isize - (box_size / 2) as isize;
        let wave_offset = ((t as f64 * 0.08).sin() * (h as f64 * 0.25)) as isize;
        let box_y = (center_y + wave_offset).clamp(0, max_box_y) as usize;
        let bar_x = (t * 11) % w.max(1);

        for y in 0..h {
            let row_offset = y * w * 4;
            let grad_b = (28 + (y * 64) / h.max(1)) as u8;
            let grad_g = (18 + (y * 36) / h.max(1)) as u8;
            let grad_r = (14 + (y * 20) / h.max(1)) as u8;

            for x in 0..w {
                let idx = row_offset + x * 4;
                let in_box =
                    x >= box_x && x < box_x + box_size && y >= box_y && y < box_y + box_size;
                let in_bar = y >= h.saturating_sub(14) && x < bar_x;
                let on_grid = (x % 80 == 0) || (y % 80 == 0);

                if in_box {
                    self.buffer[idx] = 248;
                    self.buffer[idx + 1] = 189;
                    self.buffer[idx + 2] = 56;
                    self.buffer[idx + 3] = 255;
                } else if in_bar {
                    self.buffer[idx] = 94;
                    self.buffer[idx + 1] = 197;
                    self.buffer[idx + 2] = 34;
                    self.buffer[idx + 3] = 255;
                } else if on_grid {
                    self.buffer[idx] = 68;
                    self.buffer[idx + 1] = 52;
                    self.buffer[idx + 2] = 38;
                    self.buffer[idx + 3] = 255;
                } else {
                    self.buffer[idx] = grad_b;
                    self.buffer[idx + 1] = grad_g;
                    self.buffer[idx + 2] = grad_r;
                    self.buffer[idx + 3] = 255;
                }
            }
        }

        Ok(CapturedFrame {
            width: self.width,
            height: self.height,
            bgra: self.buffer.clone(),
        })
    }

    fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn backend_name(&self) -> &'static str {
        "synthetic"
    }
}

#[cfg(windows)]
mod win_capture {
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr::{copy_nonoverlapping, null_mut};

    use telekin_protocol::MonitorInfo;
    use tracing::warn;
    use windows::Win32::Foundation::{BOOL, LPARAM, RECT};
    use windows::Win32::Graphics::Direct3D::{
        D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0,
    };
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
        D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
        D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT,
        DXGI_OUTDUPL_FRAME_INFO, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput1,
        IDXGIOutputDuplication, IDXGIResource,
    };
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC,
        CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, EnumDisplayMonitors, GetDC,
        GetMonitorInfoW, HBITMAP, HDC, HGDIOBJ, HMONITOR, MONITORINFOEXW, ReleaseDC, SRCCOPY,
        SelectObject,
    };
    use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
    use windows::core::Interface;

    use super::{CapturedFrame, FrameSource};

    /// 通过 `EnumDisplayMonitors` 枚举全部 Windows 物理/虚拟显示器，主显示器固定排首位。
    pub fn enumerate_windows_monitors() -> Vec<MonitorInfo> {
        let mut raw_list: Vec<MonitorInfo> = Vec::new();
        /// 将可读的显示器信息写入同步枚举期间借出的列表，单个显示器查询失败时继续枚举。
        unsafe extern "system" fn callback(
            hmonitor: HMONITOR,
            _hdc: HDC,
            _rect: *mut RECT,
            data: LPARAM,
        ) -> BOOL {
            let list = unsafe { &mut *(data.0 as *mut Vec<MonitorInfo>) };
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            if unsafe { GetMonitorInfoW(hmonitor, &mut info.monitorInfo as *mut _ as *mut _).as_bool() }
            {
                let r = info.monitorInfo.rcMonitor;
                let width = (r.right - r.left).max(1) as u32;
                let height = (r.bottom - r.top).max(1) as u32;
                let name_end = info
                    .szDevice
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(info.szDevice.len());
                let name = String::from_utf16_lossy(&info.szDevice[..name_end]);
                let primary = (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;
                list.push(MonitorInfo {
                    index: 0,
                    name,
                    width,
                    height,
                    left: r.left,
                    top: r.top,
                    primary,
                });
            }
            BOOL(1)
        }

        unsafe {
            let _ = EnumDisplayMonitors(
                HDC::default(),
                None,
                Some(callback),
                LPARAM(&mut raw_list as *mut Vec<MonitorInfo> as isize),
            );
        }

        raw_list.sort_by(|a, b| {
            b.primary
                .cmp(&a.primary)
                .then(a.left.cmp(&b.left))
                .then(a.top.cmp(&b.top))
        });
        for (idx, item) in raw_list.iter_mut().enumerate() {
            item.index = idx as u32;
        }
        raw_list
    }

    /// 基于 D3D11 + DXGI Desktop Duplication 的高速桌面捕获器。
    pub struct DxgiCapturer {
        monitor: MonitorInfo,
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        duplication: Option<IDXGIOutputDuplication>,
        staging: Option<ID3D11Texture2D>,
        width: u32,
        height: u32,
        last_frame: Vec<u8>,
        fallback_gdi: Option<GdiCapturer>,
    }

    // D3D11/DXGI 捕获对象仅在单个专用捕获线程内独占使用
    unsafe impl Send for DxgiCapturer {}

    impl DxgiCapturer {
        /// 按桌面坐标和尺寸查找 DXGI 输出，匹配后在对应适配器上初始化。查找或初始化失败时由调用方回退 GDI。
        pub fn new(monitor: &MonitorInfo) -> Result<Self, String> {
            unsafe {
                let factory: IDXGIFactory1 =
                    CreateDXGIFactory1().map_err(|e| format!("CreateDXGIFactory1 失败: {e}"))?;

                let mut adapter_idx = 0u32;
                while let Ok(adapter) = factory.EnumAdapters1(adapter_idx) {
                    adapter_idx += 1;
                    let mut output_idx = 0u32;
                    while let Ok(output) = adapter.EnumOutputs(output_idx) {
                        output_idx += 1;
                        let Ok(desc) = output.GetDesc() else {
                            continue;
                        };
                        let r = desc.DesktopCoordinates;
                        if r.left == monitor.left
                            && r.top == monitor.top
                            && (r.right - r.left) as u32 == monitor.width
                            && (r.bottom - r.top) as u32 == monitor.height
                        {
                            return Self::init_on_adapter(monitor, &adapter, &output);
                        }
                    }
                }
            }
            Err(format!(
                "未在 DXGI 输出中找到匹配坐标 ({}, {}, {}x{}) 的显示器",
                monitor.left, monitor.top, monitor.width, monitor.height
            ))
        }

        /// 在输出所属适配器上创建设备、桌面复制接口和首个 CPU 读回纹理，任一步失败均返回错误。
        fn init_on_adapter(
            monitor: &MonitorInfo,
            adapter: &IDXGIAdapter1,
            output: &windows::Win32::Graphics::Dxgi::IDXGIOutput,
        ) -> Result<Self, String> {
            unsafe {
                let feature_levels = [D3D_FEATURE_LEVEL_11_0];
                let mut device: Option<ID3D11Device> = None;
                let mut context: Option<ID3D11DeviceContext> = None;
                D3D11CreateDevice(
                    adapter,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    None,
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&feature_levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
                .map_err(|e| format!("D3D11CreateDevice 失败: {e}"))?;

                let device = device.ok_or_else(|| "D3D11Device 为空".to_string())?;
                let context = context.ok_or_else(|| "D3D11DeviceContext 为空".to_string())?;

                let output1: IDXGIOutput1 = output
                    .cast()
                    .map_err(|e| format!("转换 IDXGIOutput1 失败: {e}"))?;
                let duplication = output1
                    .DuplicateOutput(&device)
                    .map_err(|e| format!("DuplicateOutput 失败: {e}"))?;

                let dup_desc = duplication.GetDesc();
                let width = dup_desc.ModeDesc.Width.max(monitor.width);
                let height = dup_desc.ModeDesc.Height.max(monitor.height);

                let staging = create_staging_texture(&device, width, height)?;

                Ok(Self {
                    monitor: monitor.clone(),
                    device,
                    context,
                    duplication: Some(duplication),
                    staging: Some(staging),
                    width,
                    height,
                    last_frame: vec![0u8; (width * height * 4) as usize],
                    fallback_gdi: None,
                })
            }
        }

        /// 放弃当前桌面复制接口，按需创建并复用 GDI 采集器，返回首帧或 GDI 错误。
        fn activate_gdi_fallback(&mut self) -> Result<CapturedFrame, String> {
            self.duplication = None;
            if self.fallback_gdi.is_none() {
                self.fallback_gdi = Some(GdiCapturer::new(&self.monitor)?);
            }
            self.fallback_gdi
                .as_mut()
                .expect("fallback initialized")
                .capture_frame()
        }
    }

    /// 创建与桌面 BGRA 纹理同尺寸的 D3D11 暂存纹理，供 CPU 映射读回。
    fn create_staging_texture(
        device: &ID3D11Device,
        width: u32,
        height: u32,
    ) -> Result<ID3D11Texture2D, String> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut tex: Option<ID3D11Texture2D> = None;
        unsafe {
            device
                .CreateTexture2D(&desc, None, Some(&mut tex))
                .map_err(|e| format!("创建 D3D11 Staging 纹理失败: {e}"))?;
        }
        tex.ok_or_else(|| "D3D11 Staging 纹理为空".to_string())
    }

    impl FrameSource for DxgiCapturer {
        /// 逐行移除 GPU 纹理的行填充，取得桌面帧后即使复制失败也会尝试归还帧。
        /// 等待超时复用缓存，取得桌面帧的其他错误触发 GDI 回退。
        fn capture_frame(&mut self) -> Result<CapturedFrame, String> {
            if let Some(gdi) = &mut self.fallback_gdi {
                return gdi.capture_frame();
            }

            let Some(duplication) = &self.duplication else {
                return self.activate_gdi_fallback();
            };

            unsafe {
                let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
                let mut resource: Option<IDXGIResource> = None;
                match duplication.AcquireNextFrame(16, &mut frame_info, &mut resource) {
                    Ok(()) => {
                        let copy_result = (|| -> Result<(), String> {
                            let res = resource.ok_or_else(|| "DXGI 帧资源为空".to_string())?;
                            let tex: ID3D11Texture2D = res
                                .cast()
                                .map_err(|e| format!("转换桌面纹理失败: {e}"))?;

                            let mut tex_desc = D3D11_TEXTURE2D_DESC::default();
                            tex.GetDesc(&mut tex_desc);
                            if tex_desc.Width != self.width || tex_desc.Height != self.height {
                                self.width = tex_desc.Width;
                                self.height = tex_desc.Height;
                                self.staging = Some(create_staging_texture(
                                    &self.device,
                                    self.width,
                                    self.height,
                                )?);
                                self.last_frame
                                    .resize((self.width * self.height * 4) as usize, 0);
                            }

                            let staging = self
                                .staging
                                .as_ref()
                                .ok_or_else(|| "Staging 纹理缺失".to_string())?;
                            self.context.CopyResource(staging, &tex);

                            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                            self.context
                                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                                .map_err(|e| format!("映射 Staging 纹理失败: {e}"))?;

                            let row_bytes = (self.width * 4) as usize;
                            let src_pitch = mapped.RowPitch as usize;
                            let src_base = mapped.pData as *const u8;
                            for y in 0..(self.height as usize) {
                                let src = src_base.add(y * src_pitch);
                                let dst = self.last_frame.as_mut_ptr().add(y * row_bytes);
                                copy_nonoverlapping(src, dst, row_bytes);
                            }
                            self.context.Unmap(staging, 0);
                            Ok(())
                        })();

                        let _ = duplication.ReleaseFrame();
                        copy_result?;

                        Ok(CapturedFrame {
                            width: self.width,
                            height: self.height,
                            bgra: self.last_frame.clone(),
                        })
                    }
                    Err(err) if err.code() == DXGI_ERROR_WAIT_TIMEOUT => {
                        // 画面静止未刷新时复用上一帧，保持恒定帧率节拍
                        Ok(CapturedFrame {
                            width: self.width,
                            height: self.height,
                            bgra: self.last_frame.clone(),
                        })
                    }
                    Err(err) if err.code() == DXGI_ERROR_ACCESS_LOST => {
                        warn!("DXGI 捕获会话失效（桌面切换/锁屏），切换至 GDI BitBlt 兜底");
                        self.activate_gdi_fallback()
                    }
                    Err(err) => {
                        warn!(error = %err, "DXGI AcquireNextFrame 异常，切换至 GDI 兜底");
                        self.activate_gdi_fallback()
                    }
                }
            }
        }

        fn dimensions(&self) -> (u32, u32) {
            if let Some(gdi) = &self.fallback_gdi {
                gdi.dimensions()
            } else {
                (self.width, self.height)
            }
        }

        fn backend_name(&self) -> &'static str {
            if self.fallback_gdi.is_some() {
                "gdi-fallback"
            } else {
                "dxgi-dd"
            }
        }
    }

    /// 基于 GDI `BitBlt` 的通用兜底桌面捕获器（兼容虚拟显示适配器与桌面切换场景）。
    pub struct GdiCapturer {
        left: i32,
        top: i32,
        width: u32,
        height: u32,
        screen_dc: HDC,
        mem_dc: HDC,
        dib: HBITMAP,
        old_obj: HGDIOBJ,
        bits_ptr: *const u8,
    }

    unsafe impl Send for GdiCapturer {}

    impl GdiCapturer {
        /// 为指定显示器矩形创建自顶向下的 32 位 BGRA DIB，创建失败时释放已取得的设备上下文和位图。
        pub fn new(monitor: &MonitorInfo) -> Result<Self, String> {
            unsafe {
                let screen_dc = GetDC(None);
                if screen_dc.is_invalid() {
                    return Err("GetDC(桌面) 失败".to_string());
                }
                let mem_dc = CreateCompatibleDC(screen_dc);
                if mem_dc.is_invalid() {
                    let _ = ReleaseDC(None, screen_dc);
                    return Err("CreateCompatibleDC 失败".to_string());
                }

                let bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: monitor.width as i32,
                        // 负高度表示 top-down DIB，扫描行从上到下排列，无需垂直翻转
                        biHeight: -(monitor.height as i32),
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };

                let mut bits: *mut c_void = null_mut();
                let dib = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                    .map_err(|e| {
                        let _ = DeleteDC(mem_dc);
                        let _ = ReleaseDC(None, screen_dc);
                        format!("CreateDIBSection 失败: {e}")
                    })?;

                if bits.is_null() {
                    let _ = DeleteObject(dib);
                    let _ = DeleteDC(mem_dc);
                    let _ = ReleaseDC(None, screen_dc);
                    return Err("CreateDIBSection 返回空像素指针".to_string());
                }

                let old_obj = SelectObject(mem_dc, dib);
                Ok(Self {
                    left: monitor.left,
                    top: monitor.top,
                    width: monitor.width,
                    height: monitor.height,
                    screen_dc,
                    mem_dc,
                    dib,
                    old_obj,
                    bits_ptr: bits as *const u8,
                })
            }
        }
    }

    impl FrameSource for GdiCapturer {
        /// 将目标桌面矩形复制到 DIB，再返回独立的 BGRA 帧。`BitBlt` 失败时返回错误。
        fn capture_frame(&mut self) -> Result<CapturedFrame, String> {
            let byte_len = (self.width * self.height * 4) as usize;
            let mut bgra = vec![0u8; byte_len];
            unsafe {
                BitBlt(
                    self.mem_dc,
                    0,
                    0,
                    self.width as i32,
                    self.height as i32,
                    self.screen_dc,
                    self.left,
                    self.top,
                    SRCCOPY | CAPTUREBLT,
                )
                .map_err(|e| format!("GDI BitBlt 截屏失败: {e}"))?;
                copy_nonoverlapping(self.bits_ptr, bgra.as_mut_ptr(), byte_len);
            }
            Ok(CapturedFrame {
                width: self.width,
                height: self.height,
                bgra,
            })
        }

        fn dimensions(&self) -> (u32, u32) {
            (self.width, self.height)
        }

        fn backend_name(&self) -> &'static str {
            "gdi"
        }
    }

    impl Drop for GdiCapturer {
        /// 先恢复内存设备上下文原选入的对象，再释放位图及两个设备上下文。
        fn drop(&mut self) {
            unsafe {
                let _ = SelectObject(self.mem_dc, self.old_obj);
                let _ = DeleteObject(self.dib);
                let _ = DeleteDC(self.mem_dc);
                let _ = ReleaseDC(None, self.screen_dc);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_capturer_runs_full_sine_cycle_without_overflow() {
        let mut cap = SyntheticCapturer::new(320, 240);
        for _ in 0..120 {
            let frame = cap.capture_frame().expect("capture synthetic frame");
            assert_eq!(frame.width, 320);
            assert_eq!(frame.height, 240);
            assert_eq!(frame.bgra.len(), 320 * 240 * 4);
        }
    }

    #[test]
    fn monitor_enumeration_returns_valid_primary_monitor() {
        let monitors = enumerate_monitors(false);
        assert!(!monitors.is_empty());
        assert!(monitors[0].width >= 64);
        assert!(monitors[0].height >= 64);
    }
}
