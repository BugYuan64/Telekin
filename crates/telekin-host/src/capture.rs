//! Windows 屏幕采集与显示器枚举模块。
//!
//! 职责：
//! - 启用 Per-Monitor V2 DPI 感知，确保采集分辨率与虚拟桌面坐标为真实物理像素；
//! - 枚举 Windows 显示器列表并将主显示器排序至索引 0；
//! - 优先使用 DXGI Desktop Duplication (D3D11) 高速捕获桌面帧，不可用时自动回退至 GDI `BitBlt`；
//! - 在 Windows 采集帧中合成系统光标，包括依赖桌面背景的异或光标；
//! - 识别 Windows 系统光标形状，供控制通道上报；
//! - 提供内置合成动态测试画面源 (`SyntheticCapturer`)，便于无物理屏或自动化端到端联调。
//!
//! 通过 `windows` 调用 Win32 图形 API，并用 `telekin_protocol::MonitorInfo` 描述目标显示器。
//! 向编码管线交付紧密排列的 BGRA 帧，帧率控制和缩放由下游处理。

use telekin_protocol::{CursorShapeKind, MonitorInfo};
use tracing::{info, warn};

/// 按系统句柄识别光标形状，隐藏或空句柄报告 `Hidden`，未知句柄报告 `Default`。
pub fn classify_cursor_handle(
    handle: isize,
    showing: bool,
    table: &[(isize, CursorShapeKind)],
) -> CursorShapeKind {
    if !showing || handle == 0 {
        return CursorShapeKind::Hidden;
    }
    table
        .iter()
        .find_map(|&(known_handle, shape)| (known_handle == handle).then_some(shape))
        .unwrap_or(CursorShapeKind::Default)
}

/// 查询当前 Windows 光标形状，系统查询失败时使用默认形状。
#[cfg(windows)]
pub fn detect_windows_cursor_shape() -> CursorShapeKind {
    use std::sync::OnceLock;

    use windows::Win32::UI::WindowsAndMessaging::{
        CURSOR_SHOWING, CURSORINFO, GetCursorInfo, IDC_APPSTARTING, IDC_ARROW, IDC_CROSS, IDC_HAND,
        IDC_IBEAM, IDC_NO, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, IDC_WAIT,
        LoadCursorW,
    };

    static CURSOR_HANDLES: OnceLock<Vec<(isize, CursorShapeKind)>> = OnceLock::new();
    let table = CURSOR_HANDLES.get_or_init(|| {
        use CursorShapeKind::*;

        [
            (IDC_IBEAM, Text),
            (IDC_HAND, Pointer),
            (IDC_SIZEALL, Move),
            (IDC_WAIT, Wait),
            (IDC_APPSTARTING, Progress),
            (IDC_CROSS, Crosshair),
            (IDC_SIZEWE, EwResize),
            (IDC_SIZENS, NsResize),
            (IDC_SIZENWSE, NwseResize),
            (IDC_SIZENESW, NeswResize),
            (IDC_NO, NotAllowed),
            (IDC_ARROW, Default),
        ]
        .into_iter()
        .filter_map(|(id, shape)| {
            let cursor = unsafe { LoadCursorW(None, id) }.ok()?;
            (!cursor.is_invalid()).then_some((cursor.0 as isize, shape))
        })
        .collect()
    });

    let mut info = CURSORINFO {
        cbSize: std::mem::size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetCursorInfo(&mut info) }.is_err() {
        return CursorShapeKind::Default;
    }
    let showing = (info.flags.0 & CURSOR_SHOWING.0) != 0;
    classify_cursor_handle(info.hCursor.0 as isize, showing, table)
}

/// 在非 Windows 平台使用默认光标形状。
#[cfg(not(windows))]
pub fn detect_windows_cursor_shape() -> CursorShapeKind {
    CursorShapeKind::Default
}

/// 单帧捕获图像（32 位 BGRA 紧密排列，步长 = `width * 4`）。
#[derive(Debug, Clone)]
pub struct CapturedFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// 将直通道 Alpha 的 BGRA 光标混入桌面帧，保留桌面的 Alpha 字节。
/// 两个缓冲区均为紧密排列的像素，尺寸无效、缓冲区过短或完全离屏时跳过。
#[allow(clippy::too_many_arguments)]
pub fn blend_cursor_bgra(
    frame_bgra: &mut [u8],
    frame_w: u32,
    frame_h: u32,
    cursor_bgra: &[u8],
    cursor_w: u32,
    cursor_h: u32,
    dst_x: i32,
    dst_y: i32,
) {
    let Some(rows) =
        cursor_rows([frame_w, frame_h], [cursor_w, cursor_h], dst_x, dst_y).filter(|_| {
            bgra_len(frame_w, frame_h).is_some_and(|len| frame_bgra.len() >= len)
                && bgra_len(cursor_w, cursor_h).is_some_and(|len| cursor_bgra.len() >= len)
        })
    else {
        return;
    };
    for (frame_start, cursor_start, len) in rows {
        let frame = frame_bgra[frame_start..frame_start + len]
            .as_chunks_mut::<4>()
            .0
            .iter_mut();
        let cursor = cursor_bgra[cursor_start..cursor_start + len]
            .as_chunks::<4>()
            .0;
        for (dst, src) in frame.zip(cursor) {
            let alpha = u16::from(src[3]);
            for channel in 0..3 {
                dst[channel] = ((u16::from(src[channel]) * alpha
                    + u16::from(dst[channel]) * (255 - alpha)
                    + 127)
                    / 255) as u8;
            }
        }
    }
}

/// 检查紧密排列 BGRA 图像的字节数是否能在本机地址空间表示。
fn bgra_len(width: u32, height: u32) -> Option<usize> {
    (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)
}

/// 验证 DXGI 映射的行跨度、源偏移和目标容量，返回每行实际复制的 BGRA 字节数。
#[cfg(any(windows, test))]
fn validate_copy_bounds(
    row_pitch: usize,
    width: u32,
    height: u32,
    dst_len: usize,
) -> Result<usize, String> {
    let row_bytes = bgra_len(width, 1)
        .filter(|&len| len > 0)
        .ok_or_else(|| "无效的 DXGI 帧行宽".to_string())?;
    bgra_len(width, height)
        .filter(|&len| len > 0 && len <= dst_len)
        .ok_or_else(|| "DXGI 帧尺寸无效或目标缓冲区不足".to_string())?;
    if row_pitch < row_bytes {
        return Err("DXGI 映射行跨度小于帧行宽".to_string());
    }
    if row_pitch
        .checked_mul(height as usize - 1)
        .and_then(|offset| offset.checked_add(row_bytes))
        .is_none_or(|span| span > isize::MAX as usize)
    {
        return Err("DXGI 映射行偏移超出地址范围".to_string());
    }
    Ok(row_bytes)
}

/// 计算裁剪后的逐行字节范围，返回桌面起点、光标起点和共同字节数。
fn cursor_rows(
    [frame_w, frame_h]: [u32; 2],
    [cursor_w, cursor_h]: [u32; 2],
    dst_x: i32,
    dst_y: i32,
) -> Option<impl Iterator<Item = (usize, usize, usize)>> {
    let (x, y) = (i64::from(dst_x), i64::from(dst_y));
    let left = x.max(0);
    let top = y.max(0);
    let right = (x + i64::from(cursor_w)).min(i64::from(frame_w));
    let bottom = (y + i64::from(cursor_h)).min(i64::from(frame_h));
    if left >= right || top >= bottom {
        return None;
    }
    bgra_len(frame_w, frame_h)?;
    bgra_len(cursor_w, cursor_h)?;
    let len = (right - left) as usize * 4;
    Some((top..bottom).map(move |row| {
        let frame_start = (row as usize * frame_w as usize + left as usize) * 4;
        let cursor_start = ((row - y) as usize * cursor_w as usize + (left - x) as usize) * 4;
        (frame_start, cursor_start, len)
    }))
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
pub fn create_frame_source(
    monitor: &MonitorInfo,
    test_pattern: bool,
) -> Result<Box<dyn FrameSource>, String> {
    if test_pattern {
        info!(
            width = monitor.width,
            height = monitor.height,
            "启用合成动态测试画面采集器"
        );
        return Ok(Box::new(SyntheticCapturer::new(
            monitor.width,
            monitor.height,
        )));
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
        Ok(Box::new(SyntheticCapturer::new(
            monitor.width,
            monitor.height,
        )))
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
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr::{NonNull, copy_nonoverlapping, null_mut};
    use std::slice;

    use telekin_protocol::MonitorInfo;
    use tracing::warn;
    use windows::Win32::Foundation::{BOOL, LPARAM, RECT};
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0};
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
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC,
        CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, EnumDisplayMonitors, GdiFlush,
        GetClipBox, GetDC, GetMonitorInfoW, GetObjectW, HBITMAP, HDC, HGDIOBJ, HMONITOR,
        MONITORINFOEXW, NULLREGION, RGN_ERROR, ReleaseDC, SRCCOPY, SelectObject,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CURSOR_SHOWING, CURSORINFO, DI_NORMAL, DrawIconEx, GetCursorInfo, GetIconInfo, HICON,
        ICONINFO, MONITORINFOF_PRIMARY,
    };
    use windows::core::Interface;

    use super::{
        CapturedFrame, FrameSource, bgra_len, blend_cursor_bgra, cursor_rows, validate_copy_bounds,
    };

    /// 独占设备上下文及其选入的 32 位 BGRA 位图。绘制后先刷新 GDI，再访问像素。
    struct Dib {
        dc: HDC,
        bitmap: HBITMAP,
        old_obj: HGDIOBJ,
        bits: NonNull<u8>,
        len: usize,
    }

    impl Dib {
        /// 创建自顶向下的位图，创建或选入失败均释放当前已分配的 Win32 资源。
        fn new(reference_dc: HDC, width: u32, height: u32) -> Result<Self, String> {
            let len = bgra_len(width, height)
                .filter(|&len| len > 0 && len <= isize::MAX as usize)
                .ok_or_else(|| "无效的 BGRA 位图尺寸".to_string())?;
            let (Ok(width), Ok(height)) = (i32::try_from(width), i32::try_from(height)) else {
                return Err("BGRA 位图尺寸超出 GDI 范围".to_string());
            };
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            unsafe {
                let dc = CreateCompatibleDC(reference_dc);
                if dc.is_invalid() {
                    return Err("CreateCompatibleDC 失败".to_string());
                }
                let mut bits = null_mut();
                let bitmap = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                    .map_err(|err| {
                        let _ = DeleteDC(dc);
                        format!("CreateDIBSection 失败: {err}")
                    })?;
                let Some(bits) = NonNull::new(bits.cast()) else {
                    let _ = DeleteObject(bitmap);
                    let _ = DeleteDC(dc);
                    return Err("CreateDIBSection 返回空像素指针".to_string());
                };
                let old_obj = SelectObject(dc, bitmap);
                if old_obj.is_invalid() {
                    let _ = DeleteObject(bitmap);
                    let _ = DeleteDC(dc);
                    return Err("SelectObject 失败".to_string());
                }
                Ok(Self {
                    dc,
                    bitmap,
                    old_obj,
                    bits,
                    len,
                })
            }
        }

        /// 获取已完成绘制的像素，切片借用期间不再向设备上下文绘制。
        fn pixels(&self) -> &[u8] {
            unsafe { slice::from_raw_parts(self.bits.as_ptr(), self.len) }
        }

        /// 在下一次绘制前填充背景，GDI 的上一批操作必须已刷新。
        fn clear(&mut self, value: u8) {
            unsafe { self.bits.as_ptr().write_bytes(value, self.len) };
        }
    }

    impl Drop for Dib {
        /// 先将位图从设备上下文中换出，再释放 Win32 资源。
        fn drop(&mut self) {
            unsafe {
                let _ = SelectObject(self.dc, self.old_obj);
                let _ = DeleteObject(self.bitmap);
                let _ = DeleteDC(self.dc);
            }
        }
    }

    /// 持有 `GetIconInfo` 分配的掩码和颜色位图，任何退出路径均释放它们。
    #[derive(Default)]
    struct CursorIconInfo(ICONINFO);

    impl Drop for CursorIconInfo {
        fn drop(&mut self) {
            unsafe {
                for bitmap in [self.0.hbmMask, self.0.hbmColor] {
                    if !bitmap.is_invalid() {
                        let _ = DeleteObject(bitmap);
                    }
                }
            }
        }
    }

    /// 当前可见光标的位置和原生尺寸，坐标已按热点和显示器原点转换。
    struct Cursor {
        icon: HICON,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    }

    impl Cursor {
        /// 查询当前系统光标。隐藏、查询失败或光标整体离屏时返回空值。
        fn visible(width: u32, height: u32, monitor_left: i32, monitor_top: i32) -> Option<Self> {
            unsafe {
                let mut info = CURSORINFO {
                    cbSize: size_of::<CURSORINFO>() as u32,
                    ..Default::default()
                };
                GetCursorInfo(&mut info).ok()?;
                if info.flags.0 & CURSOR_SHOWING.0 == 0 || info.hCursor.is_invalid() {
                    return None;
                }
                let icon = HICON(info.hCursor.0);
                let mut icon_info = CursorIconInfo::default();
                GetIconInfo(icon, &mut icon_info.0).ok()?;
                let monochrome = icon_info.0.hbmColor.is_invalid();
                let bitmap = if monochrome {
                    icon_info.0.hbmMask
                } else {
                    icon_info.0.hbmColor
                };
                let mut desc = BITMAP::default();
                let size = size_of::<BITMAP>() as i32;
                if GetObjectW(
                    bitmap,
                    size,
                    Some((&mut desc as *mut BITMAP).cast::<c_void>()),
                ) != size
                {
                    return None;
                }
                let cursor_w = u32::try_from(desc.bmWidth).ok()?;
                // 单色位图上下两半分别是 AND 和 XOR 掩码。
                let cursor_h = u32::try_from(desc.bmHeight).ok()? / if monochrome { 2 } else { 1 };
                let x = i32::try_from(
                    i64::from(info.ptScreenPos.x)
                        - i64::from(monitor_left)
                        - i64::from(icon_info.0.xHotspot),
                )
                .ok()?;
                let y = i32::try_from(
                    i64::from(info.ptScreenPos.y)
                        - i64::from(monitor_top)
                        - i64::from(icon_info.0.yHotspot),
                )
                .ok()?;
                let _ = cursor_rows([width, height], [cursor_w, cursor_h], x, y)?;
                Some(Self {
                    icon,
                    x,
                    y,
                    width: cursor_w,
                    height: cursor_h,
                })
            }
        }

        /// 按光标原生尺寸绘制，目标 DC 自动裁剪超出边界的部分。
        fn draw(&self, dc: HDC, x: i32, y: i32) -> windows::core::Result<()> {
            unsafe { DrawIconEx(dc, x, y, self.icon, 0, 0, 0, None, DI_NORMAL) }
        }
    }

    /// 直接在 GDI 采集位图上绘制系统光标，使用 DC 的裁剪边界判断是否相交。
    fn draw_cursor_on_dc(mem_dc: HDC, monitor_left: i32, monitor_top: i32) {
        let mut clip = RECT::default();
        let region = unsafe { GetClipBox(mem_dc, &mut clip) };
        if region == RGN_ERROR || region == NULLREGION {
            return;
        }
        if let Some(cursor) = Cursor::visible(
            clip.right as u32,
            clip.bottom as u32,
            monitor_left,
            monitor_top,
        ) {
            let _ = cursor.draw(mem_dc, cursor.x, cursor.y);
        }
    }

    /// 同一采集线程的光标绘制缓冲区，尺寸变化时才重建 DIB。
    struct CursorSurface {
        width: u32,
        height: u32,
        dib: Dib,
        black: Vec<u8>,
        sprite: Vec<u8>,
    }

    impl CursorSurface {
        /// 在纯色背景上绘制，刷新后才允许 CPU 读取或再次填充位图。
        fn draw_on_background(&mut self, cursor: &Cursor, background: u8) -> bool {
            self.dib.clear(background);
            let drawn = cursor.draw(self.dib.dc, 0, 0).is_ok();
            let flushed = unsafe { GdiFlush().as_bool() };
            drawn && flushed
        }
    }

    thread_local! {
        static CURSOR_SURFACE: RefCell<Option<CursorSurface>> = const { RefCell::new(None) };
    }

    /// 用黑白背景恢复颜色与透明度，并将依赖背景的旧式 XOR 像素应用到当前桌面。
    fn overlay_windows_cursor(
        frame_bgra: &mut [u8],
        width: u32,
        height: u32,
        monitor_left: i32,
        monitor_top: i32,
    ) {
        let Some(cursor) = Cursor::visible(width, height, monitor_left, monitor_top) else {
            return;
        };
        if !bgra_len(width, height).is_some_and(|len| frame_bgra.len() >= len) {
            return;
        }
        CURSOR_SURFACE.with_borrow_mut(|cached| {
            if !cached
                .as_ref()
                .is_some_and(|s| (s.width, s.height) == (cursor.width, cursor.height))
            {
                let Ok(dib) = Dib::new(HDC::default(), cursor.width, cursor.height) else {
                    return;
                };
                *cached = Some(CursorSurface {
                    width: cursor.width,
                    height: cursor.height,
                    black: vec![0; dib.len],
                    sprite: vec![0; dib.len],
                    dib,
                });
            }
            let Some(surface) = cached.as_mut() else {
                return;
            };
            if !surface.draw_on_background(&cursor, 0) {
                return;
            }
            surface.black.copy_from_slice(surface.dib.pixels());
            if !surface.draw_on_background(&cursor, 255) {
                return;
            }

            let white = surface.dib.pixels();
            let black = &surface.black;
            // 透明度来自两个背景的差值，黑底颜色已预乘，需还原后再混合。
            for ((pixel, black), white) in surface
                .sprite
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(black.as_chunks::<4>().0)
                .zip(white.as_chunks::<4>().0)
            {
                let transmission = white[0].saturating_sub(black[0]);
                let alpha = 255 - transmission;
                if alpha == 0 || (0..3).any(|channel| white[channel] < black[channel]) {
                    pixel[3] = 0;
                    continue;
                }
                let divisor = u16::from(alpha);
                for channel in 0..3 {
                    pixel[channel] =
                        ((u16::from(black[channel]) * 255 + divisor / 2) / divisor).min(255) as u8;
                }
                pixel[3] = alpha;
            }
            blend_cursor_bgra(
                frame_bgra,
                width,
                height,
                &surface.sprite,
                cursor.width,
                cursor.height,
                cursor.x,
                cursor.y,
            );

            // 黑底比白底亮的像素含 XOR 操作，用两次绘制恢复 AND 掩码与 XOR 值。
            if let Some(rows) = cursor_rows(
                [width, height],
                [cursor.width, cursor.height],
                cursor.x,
                cursor.y,
            ) {
                for (frame_start, cursor_start, len) in rows {
                    let dst = frame_bgra[frame_start..frame_start + len]
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut();
                    let black = black[cursor_start..cursor_start + len].as_chunks::<4>().0;
                    let white = white[cursor_start..cursor_start + len].as_chunks::<4>().0;
                    for ((dst, black), white) in dst.zip(black).zip(white) {
                        if (0..3).any(|channel| white[channel] < black[channel]) {
                            for channel in 0..3 {
                                dst[channel] = (dst[channel] & (black[channel] ^ white[channel]))
                                    ^ black[channel];
                            }
                        }
                    }
                }
            }
        });
    }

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
            if unsafe {
                GetMonitorInfoW(hmonitor, &mut info.monitorInfo as *mut _ as *mut _).as_bool()
            } {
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

                let frame_len = dxgi_frame_len(width, height)?;
                let staging = create_staging_texture(&device, width, height)?;

                Ok(Self {
                    monitor: monitor.clone(),
                    device,
                    context,
                    duplication: Some(duplication),
                    staging: Some(staging),
                    width,
                    height,
                    last_frame: vec![0u8; frame_len],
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

        /// 在独立输出帧上绘制实时光标，静止桌面仍可复用干净的缓存。
        fn frame_with_cursor(&self) -> CapturedFrame {
            let mut bgra = self.last_frame.clone();
            overlay_windows_cursor(
                &mut bgra,
                self.width,
                self.height,
                self.monitor.left,
                self.monitor.top,
            );
            CapturedFrame {
                width: self.width,
                height: self.height,
                bgra,
            }
        }
    }

    /// 计算可分配为单个字节缓冲区的紧密 BGRA 帧长度。
    fn dxgi_frame_len(width: u32, height: u32) -> Result<usize, String> {
        bgra_len(width, height)
            .filter(|&len| len > 0 && len <= isize::MAX as usize)
            .ok_or_else(|| "无效的 DXGI 帧尺寸".to_string())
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
                match duplication.AcquireNextFrame(8, &mut frame_info, &mut resource) {
                    Ok(()) => {
                        let copy_result = (|| -> Result<(), String> {
                            let res = resource.ok_or_else(|| "DXGI 帧资源为空".to_string())?;
                            let tex: ID3D11Texture2D =
                                res.cast().map_err(|e| format!("转换桌面纹理失败: {e}"))?;

                            let mut tex_desc = D3D11_TEXTURE2D_DESC::default();
                            tex.GetDesc(&mut tex_desc);
                            let (new_w, new_h) = (tex_desc.Width, tex_desc.Height);
                            if (new_w, new_h) != (self.width, self.height) {
                                let checked_bgra_len = dxgi_frame_len(new_w, new_h)?;
                                let new_staging =
                                    create_staging_texture(&self.device, new_w, new_h)?;
                                let new_buf = vec![0u8; checked_bgra_len];
                                // 纹理和缓冲均准备成功后再提交尺寸，分配失败时下一帧仍会重试。
                                self.staging = Some(new_staging);
                                self.last_frame = new_buf;
                                self.width = new_w;
                                self.height = new_h;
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

                            let src_pitch = mapped.RowPitch as usize;
                            let result = validate_copy_bounds(
                                src_pitch,
                                self.width,
                                self.height,
                                self.last_frame.len(),
                            )
                            .and_then(|row_bytes| {
                                let src_base = mapped.pData.cast::<u8>();
                                if src_base.is_null() {
                                    return Err("DXGI 映射返回空指针".to_string());
                                }
                                for y in 0..self.height as usize {
                                    let src = src_base.add(y * src_pitch);
                                    let dst = self.last_frame.as_mut_ptr().add(y * row_bytes);
                                    copy_nonoverlapping(src, dst, row_bytes);
                                }
                                Ok(())
                            });
                            // 校验失败时仍须解除映射，再由外层归还桌面复制帧。
                            self.context.Unmap(staging, 0);
                            result
                        })();

                        let _ = duplication.ReleaseFrame();
                        copy_result?;

                        Ok(self.frame_with_cursor())
                    }
                    Err(err) if err.code() == DXGI_ERROR_WAIT_TIMEOUT => {
                        // 画面静止未刷新时复用上一帧，保持恒定帧率节拍
                        Ok(self.frame_with_cursor())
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
        dib: Dib,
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
                let dib = Dib::new(screen_dc, monitor.width, monitor.height).inspect_err(|_| {
                    let _ = ReleaseDC(None, screen_dc);
                })?;
                Ok(Self {
                    left: monitor.left,
                    top: monitor.top,
                    width: monitor.width,
                    height: monitor.height,
                    screen_dc,
                    dib,
                })
            }
        }
    }

    impl FrameSource for GdiCapturer {
        /// 在复用的 DIB 中捕获桌面并绘制光标，再复制到独立输出帧。GDI 复制失败时返回错误。
        fn capture_frame(&mut self) -> Result<CapturedFrame, String> {
            unsafe {
                BitBlt(
                    self.dib.dc,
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
                draw_cursor_on_dc(self.dib.dc, self.left, self.top);
                if !GdiFlush().as_bool() {
                    return Err("GDI 刷新采集位图失败".to_string());
                }
            }
            Ok(CapturedFrame {
                width: self.width,
                height: self.height,
                bgra: self.dib.pixels().to_vec(),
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
        /// 释放桌面设备上下文，内存 DIB 随字段析构。
        fn drop(&mut self) {
            unsafe {
                let _ = ReleaseDC(None, self.screen_dc);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_dxgi_copy_bounds() {
        assert_eq!(validate_copy_bounds(16, 3, 2, 24), Ok(12));
        assert!(validate_copy_bounds(11, 3, 2, 24).is_err());
        assert!(validate_copy_bounds(16, 3, 2, 23).is_err());
        assert!(validate_copy_bounds(usize::MAX, 3, 2, 24).is_err());
        assert!(validate_copy_bounds(16, 3, 0, 24).is_err());
    }

    #[test]
    fn classifies_hidden_standard_and_unknown_cursor_handles() {
        use CursorShapeKind::{Default, Hidden, Pointer, Text};

        let table = [(1, Text), (2, Pointer)];
        assert_eq!(classify_cursor_handle(1, false, &table), Hidden);
        assert_eq!(classify_cursor_handle(0, true, &table), Hidden);
        assert_eq!(classify_cursor_handle(2, true, &table), Pointer);
        assert_eq!(classify_cursor_handle(3, true, &table), Default);
    }

    #[test]
    fn blend_cursor_bgra_clips_and_composites() {
        let base = [20, 40, 60, 255];
        let cursor = [1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 220, 140, 60, 128];
        let mut frame = [base, base, base, base].concat();
        blend_cursor_bgra(&mut frame, 2, 2, &cursor, 2, 2, -1, -1);
        assert_eq!(frame, [[120, 90, 60, 255], base, base, base].concat());
        blend_cursor_bgra(&mut frame, 2, 2, &cursor, 2, 2, 1, 1);
        let expected = [[120, 90, 60, 255], base, base, [1, 2, 3, 255]].concat();
        assert_eq!(frame, expected);
        blend_cursor_bgra(&mut frame, 2, 2, &cursor, 2, 2, i32::MIN, i32::MAX);
        blend_cursor_bgra(&mut frame, 2, 2, &cursor[..4], 2, 2, 0, 0);
        assert_eq!(frame, expected);
    }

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
