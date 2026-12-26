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
//! 向编码管线交付紧密排列的 BGRA 帧，或在 DXGI 后端启用 D3D11 VideoProcessor GPU NV12 转换与缩放。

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

/// 独立于视频帧的光标快照，坐标相对于选中的显示器。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HostCursorState {
    pub x: f64,
    pub y: f64,
    pub shape: CursorShapeKind,
    pub visible: bool,
    /// 当前系统光标图标句柄（用于判断位图外观是否变化，隐藏或查询失败时为 0）。
    pub icon_handle: isize,
}

/// 主机端光标位图资产：控制端据此按系统真实外观与热点绘制远端光标。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostCursorAsset {
    pub width: u32,
    pub height: u32,
    pub hotspot_x: i32,
    pub hotspot_y: i32,
    /// 顶行优先、紧密排列的 BGRA 像素，Alpha 为直通道值。
    pub bgra: Vec<u8>,
}

/// 将光标位图编码为 base64 RGBA PNG，供控制通道下发。
pub fn encode_cursor_png(asset: &HostCursorAsset) -> Option<String> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    let width = u16::try_from(asset.width).ok()?;
    let height = u16::try_from(asset.height).ok()?;
    let mut rgba = Vec::with_capacity(asset.bgra.len());
    for pixel in asset.bgra.as_chunks::<4>().0 {
        rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
    }
    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, u32::from(width), u32::from(height));
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&rgba).ok()?;
        writer.finish().ok()?;
    }
    Some(STANDARD.encode(png_bytes))
}

/// 查询当前系统光标的位图资产；隐藏、不可提取或尺寸异常时返回空值。
#[cfg(windows)]
pub fn detect_cursor_asset() -> Option<HostCursorAsset> {
    win_capture::cursor_asset()
}

#[cfg(not(windows))]
pub fn detect_cursor_asset() -> Option<HostCursorAsset> {
    None
}

pub fn normalize_cursor_position(
    screen_x: i32,
    screen_y: i32,
    monitor: &MonitorInfo,
) -> (f64, f64) {
    let axis = |pos: i32, origin: i32, size: u32| {
        ((f64::from(pos) - f64::from(origin)) / f64::from(size.saturating_sub(1).max(1)))
            .clamp(0.0, 1.0)
    };
    (
        axis(screen_x, monitor.left, monitor.width),
        axis(screen_y, monitor.top, monitor.height),
    )
}

/// 用一次系统查询同时读取位置、可见性、形状与图标句柄。
#[cfg(windows)]
fn cursor_snapshot() -> Option<(i32, i32, CursorShapeKind, bool, isize)> {
    use std::sync::OnceLock;

    use windows::Win32::UI::WindowsAndMessaging::{
        CURSOR_SHOWING, CURSORINFO, GetCursorInfo, IDC_APPSTARTING, IDC_ARROW, IDC_CROSS, IDC_HAND,
        IDC_IBEAM, IDC_NO, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE,
        IDC_WAIT, LoadCursorW,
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
    unsafe { GetCursorInfo(&mut info) }.ok()?;
    let showing = (info.flags.0 & CURSOR_SHOWING.0) != 0;
    let handle = info.hCursor.0 as isize;
    let shape = classify_cursor_handle(handle, showing, table);
    Some((
        info.ptScreenPos.x,
        info.ptScreenPos.y,
        shape,
        showing,
        handle,
    ))
}

#[cfg(not(windows))]
fn cursor_snapshot() -> Option<(i32, i32, CursorShapeKind, bool, isize)> {
    None
}

/// 查询当前 Windows 光标形状，系统查询失败时使用默认形状。
pub fn detect_windows_cursor_shape() -> CursorShapeKind {
    cursor_snapshot().map_or(CursorShapeKind::Default, |(_, _, shape, _, _)| shape)
}

pub fn detect_windows_cursor_state(monitor: &MonitorInfo) -> HostCursorState {
    if let Some((x, y, shape, visible, icon_handle)) = cursor_snapshot() {
        let (x, y) = normalize_cursor_position(x, y, monitor);
        HostCursorState {
            x,
            y,
            shape,
            visible,
            icon_handle,
        }
    } else {
        HostCursorState {
            x: 0.5,
            y: 0.5,
            shape: CursorShapeKind::Default,
            visible: true,
            icon_handle: 0,
        }
    }
}

/// 采集帧交付给编码管线的像素格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FramePixelFormat {
    /// 32 位 BGRA 紧密排列（每帧 `width * height * 4` 字节）。
    #[default]
    Bgra,
    /// 8-bit 4:2:0 半平面 NV12 紧密排列（Y 平面 `width * height` + 交错 UV 平面 `width * (height / 2)`，总计 `width * height * 3 / 2` 字节）。
    Nv12,
}

/// 借用采集器持有的帧缓冲，避免复制整帧（全高清 BGRA 约 8MB，NV12 约 3MB）。
///
/// `bgra` 字段保留原名以兼容既有调用方，其实际像素排布由 `FrameSource::pixel_format()` 决定。
pub enum CapturedFrameRef<'a> {
    Frame {
        width: u32,
        height: u32,
        /// 紧密排列的像素字节切片，布局与 `source.pixel_format()` 一致（BGRA 或 NV12）。
        bgra: &'a [u8],
    },
    /// 本次等待期间没有画面变更。
    Unchanged,
}

pub type FramePixels<'a> = (u32, u32, &'a [u8]);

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

/// 计算紧密排列 8-bit 4:2:0 NV12 图像的字节数（要求宽高均为不小于 2 的偶数）。
pub fn nv12_len(width: u32, height: u32) -> Option<usize> {
    if width < 2 || height < 2 || !width.is_multiple_of(2) || !height.is_multiple_of(2) {
        return None;
    }
    let w = width as usize;
    let h = height as usize;
    let y_len = w.checked_mul(h)?;
    let uv_len = w.checked_mul(h / 2)?;
    y_len.checked_add(uv_len)
}

/// 验证 DXGI 映射的 NV12 行跨度、源偏移和目标容量，返回每行实际复制的字节数（`width as usize`）。
pub fn validate_nv12_copy_bounds(
    row_pitch: usize,
    width: u32,
    height: u32,
    dst_len: usize,
) -> Result<usize, String> {
    let required_len = nv12_len(width, height)
        .filter(|&len| len <= isize::MAX as usize)
        .ok_or_else(|| "无效的 NV12 帧尺寸（宽高须为不小于 2 的偶数）".to_string())?;
    if dst_len < required_len {
        return Err("NV12 目标缓冲区不足".to_string());
    }
    let row_bytes = width as usize;
    if row_pitch < row_bytes {
        return Err("NV12 映射行跨度小于帧行宽".to_string());
    }
    let total_rows = (height as usize)
        .checked_add((height as usize) / 2)
        .ok_or_else(|| "NV12 总行数溢出".to_string())?;
    if row_pitch
        .checked_mul(total_rows - 1)
        .and_then(|offset| offset.checked_add(row_bytes))
        .is_none_or(|span| span > isize::MAX as usize)
    {
        return Err("NV12 映射行偏移超出地址范围".to_string());
    }
    Ok(row_bytes)
}

/// 从可能包含行尾填充的 NV12 源表面复制 Y 与交错 UV 平面到紧密排列的目标缓冲区 `dst`。
///
/// # Safety
/// - `src_base` 必须非空，且指向至少包含 `src_pitch * (height + height / 2 - 1) + width`
///   字节连续可读内存的有效区域（调用期间不得发生并发写入）。
/// - `src_base` 指向的源内存区域不得与 `dst` 重叠。
pub unsafe fn copy_nv12_planes(
    src_base: *const u8,
    src_pitch: usize,
    width: u32,
    height: u32,
    dst: &mut [u8],
) -> Result<(), String> {
    let row_bytes = validate_nv12_copy_bounds(src_pitch, width, height, dst.len())?;
    if src_base.is_null() {
        return Err("NV12 源指针为空".to_string());
    }
    let h = height as usize;
    let uv_h = h / 2;
    let dst_base = dst.as_mut_ptr();
    // SAFETY: `validate_nv12_copy_bounds` 已保证 `row_bytes == width`、`src_pitch >= row_bytes`、
    // `dst.len() >= width * (h + uv_h)` 且源/目标字节跨度不超过 `isize::MAX`；
    // 调用方契约保证 `src_base` 可读范围完整且与 `dst` 不重叠。
    unsafe {
        if src_pitch == row_bytes {
            std::ptr::copy_nonoverlapping(src_base, dst_base, row_bytes * (h + uv_h));
        } else {
            for y in 0..h {
                let src = src_base.add(y * src_pitch);
                let dst_row = dst_base.add(y * row_bytes);
                std::ptr::copy_nonoverlapping(src, dst_row, row_bytes);
            }
            let src_uv_base = src_base.add(h * src_pitch);
            let dst_uv_base = dst_base.add(h * row_bytes);
            for y in 0..uv_h {
                let src = src_uv_base.add(y * src_pitch);
                let dst_row = dst_uv_base.add(y * row_bytes);
                std::ptr::copy_nonoverlapping(src, dst_row, row_bytes);
            }
        }
    }
    Ok(())
}

/// 将 scRGB 线性光 8-bit 分量按 sRGB 传输函数编码回 sRGB 8-bit（HDR 桌面下 DXGI 桌面复制的 BGRA8 为线性光值）。
#[cfg(any(windows, test))]
fn linear_to_srgb_byte(value: u8) -> u8 {
    let c = f64::from(value) / 255.0;
    let encoded = if c <= 0.003_130_8 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (encoded.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// 就地校正紧密排列 BGRA 帧的 R/G/B 通道（线性光 -> sRGB，保留 Alpha）。
#[cfg(any(windows, test))]
fn apply_linear_to_srgb_bgra(frame: &mut [u8]) {
    static LUT: std::sync::LazyLock<[u8; 256]> = std::sync::LazyLock::new(|| {
        let mut lut = [0u8; 256];
        for (slot, i) in lut.iter_mut().zip(0..=255u8) {
            *slot = linear_to_srgb_byte(i);
        }
        lut
    });
    for px in frame.chunks_exact_mut(4) {
        px[0] = LUT[usize::from(px[0])];
        px[1] = LUT[usize::from(px[1])];
        px[2] = LUT[usize::from(px[2])];
    }
}

/// 将全范围 BGRA 像素按 BT.709 演播室范围定点公式转换为 `(Y, U, V)`。
#[inline]
fn bgra_to_bt709_yuv(b: u8, g: u8, r: u8) -> (u8, u8, u8) {
    let r = i32::from(r);
    let g = i32::from(g);
    let b = i32::from(b);
    let y = (16 + ((47 * r + 157 * g + 16 * b + 128) >> 8)).clamp(16, 235) as u8;
    let u = (128 + ((-26 * r - 87 * g + 112 * b + 128) >> 8)).clamp(16, 240) as u8;
    let v = (128 + ((112 * r - 102 * g - 10 * b + 128) >> 8)).clamp(16, 240) as u8;
    (y, u, v)
}

/// 将 BT.709 演播室范围 `(Y, U, V)` 近似还原为全范围 `[B, G, R]`，供 NV12 异或光标使用。
#[cfg(any(windows, test))]
#[inline]
fn bt709_yuv_to_bgr(y: u8, u: u8, v: u8) -> [u8; 3] {
    let c = i32::from(y) - 16;
    let d = i32::from(u) - 128;
    let e = i32::from(v) - 128;
    let r = ((298 * c + 459 * e + 128) >> 8).clamp(0, 255) as u8;
    let g = ((298 * c - 55 * d - 136 * e + 128) >> 8).clamp(0, 255) as u8;
    let b = ((298 * c + 541 * d + 128) >> 8).clamp(0, 255) as u8;
    [b, g, r]
}

/// 将直通道 Alpha 的 BGRA 光标精灵混入紧密排列的 BT.709 演播室范围 NV12 帧。
/// Y 平面逐像素混合，UV 平面按 2x2 色度块精确加权混合；尺寸无效、缓冲区过短或完全离屏时跳过。
#[allow(clippy::too_many_arguments)]
pub fn blend_cursor_nv12(
    frame_nv12: &mut [u8],
    frame_w: u32,
    frame_h: u32,
    cursor_bgra: &[u8],
    cursor_w: u32,
    cursor_h: u32,
    dst_x: i32,
    dst_y: i32,
) {
    let Some(frame_len) = nv12_len(frame_w, frame_h).filter(|&len| frame_nv12.len() >= len) else {
        return;
    };
    if !bgra_len(cursor_w, cursor_h).is_some_and(|len| cursor_bgra.len() >= len) {
        return;
    }
    let (x, y) = (i64::from(dst_x), i64::from(dst_y));
    let left = x.max(0);
    let top = y.max(0);
    let right = (x + i64::from(cursor_w)).min(i64::from(frame_w));
    let bottom = (y + i64::from(cursor_h)).min(i64::from(frame_h));
    if left >= right || top >= bottom {
        return;
    }

    let fw = frame_w as usize;
    let fh = frame_h as usize;
    let cw = cursor_w as usize;
    let (y_plane, uv_plane) = frame_nv12[..frame_len].split_at_mut(fw * fh);

    for fy in top..bottom {
        let frame_row = fy as usize * fw;
        let cursor_row = (fy - y) as usize * cw;
        for fx in left..right {
            let cursor_idx = (cursor_row + (fx - x) as usize) * 4;
            let alpha = cursor_bgra[cursor_idx + 3];
            if alpha == 0 {
                continue;
            }
            let (src_y, _, _) = bgra_to_bt709_yuv(
                cursor_bgra[cursor_idx],
                cursor_bgra[cursor_idx + 1],
                cursor_bgra[cursor_idx + 2],
            );
            let y_idx = frame_row + fx as usize;
            if alpha == 255 {
                y_plane[y_idx] = src_y;
            } else {
                let a = u16::from(alpha);
                y_plane[y_idx] =
                    ((u16::from(src_y) * a + u16::from(y_plane[y_idx]) * (255 - a) + 127) / 255)
                        as u8;
            }
        }
    }

    let uv_left = (left / 2) as usize;
    let uv_right = ((right + 1) / 2) as usize;
    let uv_top = (top / 2) as usize;
    let uv_bottom = ((bottom + 1) / 2) as usize;

    for cy in uv_top..uv_bottom {
        for cx in uv_left..uv_right {
            let mut sum_a = 0u32;
            let mut sum_u = 0u32;
            let mut sum_v = 0u32;

            for dy in 0..2 {
                let fy = (cy * 2 + dy) as i64;
                if fy < top || fy >= bottom {
                    continue;
                }
                let cursor_row = (fy - y) as usize * cw;
                for dx in 0..2 {
                    let fx = (cx * 2 + dx) as i64;
                    if fx < left || fx >= right {
                        continue;
                    }
                    let cursor_idx = (cursor_row + (fx - x) as usize) * 4;
                    let alpha = u32::from(cursor_bgra[cursor_idx + 3]);
                    if alpha == 0 {
                        continue;
                    }
                    let (_, src_u, src_v) = bgra_to_bt709_yuv(
                        cursor_bgra[cursor_idx],
                        cursor_bgra[cursor_idx + 1],
                        cursor_bgra[cursor_idx + 2],
                    );
                    sum_a += alpha;
                    sum_u += alpha * u32::from(src_u);
                    sum_v += alpha * u32::from(src_v);
                }
            }

            if sum_a == 0 {
                continue;
            }
            let uv_idx = cy * fw + cx * 2;
            let remain = 1020 - sum_a;
            uv_plane[uv_idx] =
                ((sum_u + remain * u32::from(uv_plane[uv_idx]) + 510) / 1020) as u8;
            uv_plane[uv_idx + 1] =
                ((sum_v + remain * u32::from(uv_plane[uv_idx + 1]) + 510) / 1020) as u8;
        }
    }
}

/// 将黑白双底绘制恢复出的 XOR 光标像素应用到 NV12 帧的 Y 与 2x2 UV 平面。
#[cfg(any(windows, test))]
#[allow(clippy::too_many_arguments)]
fn apply_cursor_xor_nv12(
    frame_nv12: &mut [u8],
    frame_w: u32,
    frame_h: u32,
    black_bgra: &[u8],
    white_bgra: &[u8],
    cursor_w: u32,
    cursor_h: u32,
    dst_x: i32,
    dst_y: i32,
) {
    let Some(frame_len) = nv12_len(frame_w, frame_h).filter(|&len| frame_nv12.len() >= len) else {
        return;
    };
    if !bgra_len(cursor_w, cursor_h)
        .is_some_and(|len| black_bgra.len() >= len && white_bgra.len() >= len)
    {
        return;
    }
    let (x, y) = (i64::from(dst_x), i64::from(dst_y));
    let left = x.max(0);
    let top = y.max(0);
    let right = (x + i64::from(cursor_w)).min(i64::from(frame_w));
    let bottom = (y + i64::from(cursor_h)).min(i64::from(frame_h));
    if left >= right || top >= bottom {
        return;
    }

    let fw = frame_w as usize;
    let fh = frame_h as usize;
    let cw = cursor_w as usize;
    let (y_plane, uv_plane) = frame_nv12[..frame_len].split_at_mut(fw * fh);

    let uv_left = (left / 2) as usize;
    let uv_right = ((right + 1) / 2) as usize;
    let uv_top = (top / 2) as usize;
    let uv_bottom = ((bottom + 1) / 2) as usize;

    for cy in uv_top..uv_bottom {
        for cx in uv_left..uv_right {
            let uv_idx = cy * fw + cx * 2;
            let orig_u = uv_plane[uv_idx];
            let orig_v = uv_plane[uv_idx + 1];
            let mut sum_u = 0u32;
            let mut sum_v = 0u32;
            let mut xor_count = 0u32;

            for dy in 0..2 {
                let fy = (cy * 2 + dy) as i64;
                if fy < top || fy >= bottom {
                    continue;
                }
                for dx in 0..2 {
                    let fx = (cx * 2 + dx) as i64;
                    if fx < left || fx >= right {
                        continue;
                    }
                    let cursor_idx = ((fy - y) as usize * cw + (fx - x) as usize) * 4;
                    let b_px = &black_bgra[cursor_idx..cursor_idx + 4];
                    let w_px = &white_bgra[cursor_idx..cursor_idx + 4];
                    if (0..3).any(|ch| w_px[ch] < b_px[ch]) {
                        let y_idx = fy as usize * fw + fx as usize;
                        let mut bgr = bt709_yuv_to_bgr(y_plane[y_idx], orig_u, orig_v);
                        for ch in 0..3 {
                            bgr[ch] = (bgr[ch] & (b_px[ch] ^ w_px[ch])) ^ b_px[ch];
                        }
                        let (ny, nu, nv) = bgra_to_bt709_yuv(bgr[0], bgr[1], bgr[2]);
                        y_plane[y_idx] = ny;
                        sum_u += u32::from(nu);
                        sum_v += u32::from(nv);
                        xor_count += 1;
                    }
                }
            }

            if xor_count > 0 {
                let keep = 4 - xor_count;
                uv_plane[uv_idx] = ((sum_u + keep * u32::from(orig_u) + 2) / 4) as u8;
                uv_plane[uv_idx + 1] = ((sum_v + keep * u32::from(orig_v) + 2) / 4) as u8;
            }
        }
    }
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

/// 按采集源尺寸 `(src_w, src_h)` 与输出帧尺寸 `(out_w, out_h)` 等比缩放光标尺寸，
/// 避免高分屏在 GPU 缩屏输出 NV12（如 2.5K/4K 降至 720p）后把未缩放的系统光标贴到小画幅上显得过大。
#[cfg(any(windows, test))]
fn scale_cursor_dimensions(
    cursor_w: u32,
    cursor_h: u32,
    src_w: u32,
    src_h: u32,
    out_w: u32,
    out_h: u32,
) -> (u32, u32) {
    if cursor_w == 0 || cursor_h == 0 || src_w == 0 || src_h == 0 || out_w == 0 || out_h == 0 {
        return (cursor_w.max(1), cursor_h.max(1));
    }
    if out_w == src_w && out_h == src_h {
        return (cursor_w, cursor_h);
    }
    let scaled_w = ((u64::from(cursor_w) * u64::from(out_w) + u64::from(src_w) / 2)
        / u64::from(src_w))
        .clamp(1, u64::from(out_w)) as u32;
    let scaled_h = ((u64::from(cursor_h) * u64::from(out_h) + u64::from(src_h) / 2)
        / u64::from(src_h))
        .clamp(1, u64::from(out_h)) as u32;
    (scaled_w, scaled_h)
}

/// 光标精灵缓存键：按系统光标句柄与目标渲染尺寸标识可复用的已提取精灵。
#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CursorSpriteCacheKey {
    icon_handle: isize,
    width: u32,
    height: u32,
}

/// 跟踪当前 `CursorSurface` 中已提取的光标精灵键与 XOR 标志，避免逐帧重复 GDI 绘制与像素扫描。
#[cfg(any(windows, test))]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct CursorSpriteCache {
    key: Option<CursorSpriteCacheKey>,
    has_xor: bool,
}

#[cfg(any(windows, test))]
impl CursorSpriteCache {
    fn get(&self, key: CursorSpriteCacheKey) -> Option<bool> {
        (self.key == Some(key)).then_some(self.has_xor)
    }

    fn store(&mut self, key: CursorSpriteCacheKey, has_xor: bool) {
        self.key = Some(key);
        self.has_xor = has_xor;
    }

    fn invalidate(&mut self) {
        self.key = None;
        self.has_xor = false;
    }
}

/// 供视频管线独占使用的采集接口，各实现返回同一 BGRA 帧格式。
pub trait FrameSource: Send {
    /// 采集一帧 BGRA 画面。DXGI 等待超时时复用缓存帧，采集失败时返回错误。
    fn capture_frame(&mut self) -> Result<CapturedFrame, String> {
        let (width, height, bgra) = match self.capture_frame_ref(true, 8)? {
            CapturedFrameRef::Frame {
                width,
                height,
                bgra,
            } => (width, height, bgra),
            CapturedFrameRef::Unchanged => {
                self.repeat_last_frame_ref(true)?.ok_or("暂无可用桌面帧")?
            }
        };
        Ok(CapturedFrame {
            width,
            height,
            bgra: bgra.to_vec(),
        })
    }
    fn capture_frame_ref(
        &mut self,
        embed_cursor: bool,
        wait_timeout_ms: u32,
    ) -> Result<CapturedFrameRef<'_>, String>;
    fn repeat_last_frame_ref(
        &mut self,
        embed_cursor: bool,
    ) -> Result<Option<FramePixels<'_>>, String>;
    /// 当前采集器输出的画面尺寸 `(width, height)`。
    fn dimensions(&self) -> (u32, u32);
    /// 当前采集后端名称（用于日志与遥测）。
    fn backend_name(&self) -> &'static str;
    /// 当前采集器交付的像素格式（默认 BGRA）。
    fn pixel_format(&self) -> FramePixelFormat {
        FramePixelFormat::Bgra
    }
    /// 请求采集器输出目标尺寸与像素格式（例如在 DXGI 后端启用 GPU NV12 转换与缩放）。
    ///
    /// 返回采集器实际将通过 `capture_frame_ref` / `repeat_last_frame_ref` 交付的
    /// `(out_width, out_height, actual_pixel_format)`。
    fn configure_output(
        &mut self,
        _target_width: u32,
        _target_height: u32,
        _prefer_nv12: bool,
    ) -> (u32, u32, FramePixelFormat) {
        let (w, h) = self.dimensions();
        (w, h, self.pixel_format())
    }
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
    /// 按帧序号原地更新测试图案，借出 BGRA 帧缓冲。
    fn capture_frame_ref(
        &mut self,
        _embed_cursor: bool,
        _wait_timeout_ms: u32,
    ) -> Result<CapturedFrameRef<'_>, String> {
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

        Ok(CapturedFrameRef::Frame {
            width: self.width,
            height: self.height,
            bgra: &self.buffer,
        })
    }
    fn repeat_last_frame_ref(
        &mut self,
        _embed_cursor: bool,
    ) -> Result<Option<FramePixels<'_>>, String> {
        Ok(Some((self.width, self.height, &self.buffer)))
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
    use std::mem::{ManuallyDrop, size_of};
    use std::ptr::{NonNull, copy_nonoverlapping, null_mut};
    use std::slice;

    use std::time::{Duration, Instant};
    use telekin_protocol::MonitorInfo;
    use tracing::{info, warn};
    use windows::Win32::Foundation::{BOOL, LPARAM, RECT};
    use windows::Win32::Graphics::Direct3D::{
        D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_UNKNOWN,
        D3D_FEATURE_LEVEL_11_0, ID3DBlob,
    };
    use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_CULL_NONE,
        D3D11_FILL_SOLID, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_RASTERIZER_DESC,
        D3D11_SDK_VERSION, D3D11_SUBRESOURCE_DATA, D3D11_TEX2D_VPIV, D3D11_TEX2D_VPOV,
        D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11_VIEWPORT,
        D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, D3D11_VIDEO_PROCESSOR_COLOR_SPACE,
        D3D11_VIDEO_PROCESSOR_CONTENT_DESC, D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT,
        D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC,
        D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC,
        D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_STREAM,
        D3D11_VIDEO_USAGE_OPTIMAL_SPEED, D3D11_VPIV_DIMENSION_TEXTURE2D,
        D3D11_VPOV_DIMENSION_TEXTURE2D, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
        ID3D11DepthStencilView, ID3D11PixelShader, ID3D11RasterizerState,
        ID3D11RenderTargetView, ID3D11ShaderResourceView, ID3D11Texture2D,
        ID3D11VertexShader, ID3D11VideoContext, ID3D11VideoDevice, ID3D11VideoProcessor,
        ID3D11VideoProcessorInputView, ID3D11VideoProcessorOutputView,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_FORMAT_R16G16B16A16_FLOAT,
        DXGI_RATIONAL, DXGI_SAMPLE_DESC,
    };
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT,
        DXGI_OUTDUPL_FRAME_INFO, IDXGIAdapter, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput1,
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
        CapturedFrameRef, CursorSpriteCache, CursorSpriteCacheKey, FramePixelFormat, FramePixels,
        FrameSource, HostCursorAsset, apply_cursor_xor_nv12, apply_linear_to_srgb_bgra, bgra_len,
        blend_cursor_bgra,
        blend_cursor_nv12, copy_nv12_planes, cursor_rows, nv12_len, scale_cursor_dimensions,
        validate_copy_bounds,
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

    /// 系统光标的图标句柄、原生尺寸、热点与屏幕坐标。
    struct CursorIcon {
        icon: HICON,
        screen_x: i32,
        screen_y: i32,
        width: u32,
        height: u32,
        hotspot_x: i32,
        hotspot_y: i32,
    }

    impl CursorIcon {
        /// 查询当前系统光标图标；隐藏或查询失败时返回空值。
        fn query() -> Option<Self> {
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
                let width = u32::try_from(desc.bmWidth).ok()?;
                // 单色位图上下两半分别是 AND 和 XOR 掩码。
                let height = u32::try_from(desc.bmHeight).ok()? / if monochrome { 2 } else { 1 };
                Some(Self {
                    icon,
                    screen_x: info.ptScreenPos.x,
                    screen_y: info.ptScreenPos.y,
                    width,
                    height,
                    hotspot_x: i32::try_from(icon_info.0.xHotspot).unwrap_or(0),
                    hotspot_y: i32::try_from(icon_info.0.yHotspot).unwrap_or(0),
                })
            }
        }
    }

    /// 提取当前系统光标位图，供控制端按真实外观与热点绘制远端光标。
    /// 依赖桌面背景的旧式 XOR 光标与超大指针无法可靠还原，此时返回空值由客户端按形状绘制。
    pub(super) fn cursor_asset() -> Option<HostCursorAsset> {
        let icon = CursorIcon::query()?;
        if icon.width == 0 || icon.height == 0 || icon.width > 256 || icon.height > 256 {
            return None;
        }
        let cursor = Cursor {
            icon: icon.icon,
            x: 0,
            y: 0,
            width: icon.width,
            height: icon.height,
        };
        let mut sprite = Vec::new();
        with_cursor_surface(icon.width, icon.height, |surface| {
            if surface.capture_sprite(&cursor) == Some(false) {
                sprite = surface.sprite.clone();
            }
        });
        if sprite.is_empty() {
            return None;
        }
        Some(HostCursorAsset {
            width: icon.width,
            height: icon.height,
            hotspot_x: icon.hotspot_x,
            hotspot_y: icon.hotspot_y,
            bgra: sprite,
        })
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
            let icon = CursorIcon::query()?;
            let x = i32::try_from(
                i64::from(icon.screen_x) - i64::from(monitor_left) - i64::from(icon.hotspot_x),
            )
            .ok()?;
            let y = i32::try_from(
                i64::from(icon.screen_y) - i64::from(monitor_top) - i64::from(icon.hotspot_y),
            )
            .ok()?;
            let _ = cursor_rows([width, height], [icon.width, icon.height], x, y)?;
            Some(Self {
                icon: icon.icon,
                x,
                y,
                width: icon.width,
                height: icon.height,
            })
        }

        /// 按光标原生尺寸绘制，目标 DC 自动裁剪超出边界的部分。
        fn draw(&self, dc: HDC, x: i32, y: i32) -> windows::core::Result<()> {
            self.draw_scaled(dc, x, y, self.width, self.height)
        }

        /// 按目标像素尺寸绘制系统光标；目标尺寸与原生一致时传 0 使用原生尺寸，缩屏时交由 GDI 按目标尺寸高质量绘制。
        fn draw_scaled(
            &self,
            dc: HDC,
            x: i32,
            y: i32,
            target_w: u32,
            target_h: u32,
        ) -> windows::core::Result<()> {
            let (cx, cy) = if target_w == self.width && target_h == self.height {
                (0, 0)
            } else {
                (
                    i32::try_from(target_w).unwrap_or(0),
                    i32::try_from(target_h).unwrap_or(0),
                )
            };
            unsafe { DrawIconEx(dc, x, y, self.icon, cx, cy, 0, None, DI_NORMAL) }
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

    /// 同一采集线程的光标绘制缓冲区，尺寸变化时才重建 DIB，并按 `(句柄, 宽, 高)` 缓存提取结果。
    struct CursorSurface {
        width: u32,
        height: u32,
        dib: Dib,
        black: Vec<u8>,
        sprite: Vec<u8>,
        cache: CursorSpriteCache,
    }

    impl CursorSurface {
        /// 在纯色背景上绘制，刷新后才允许 CPU 读取或再次填充位图。
        fn draw_on_background(&mut self, cursor: &Cursor, background: u8) -> bool {
            self.dib.clear(background);
            let drawn = cursor
                .draw_scaled(self.dib.dc, 0, 0, self.width, self.height)
                .is_ok();
            let flushed = unsafe { GdiFlush().as_bool() };
            drawn && flushed
        }

        /// 用黑白两次绘制恢复直通道 Alpha 光标精灵，返回是否存在 XOR 反转像素。
        /// 同一光标句柄与目标尺寸命中缓存时直接复用，跳过 `DrawIconEx`、`GdiFlush` 与像素提取循环。
        fn capture_sprite(&mut self, cursor: &Cursor) -> Option<bool> {
            let key = CursorSpriteCacheKey {
                icon_handle: cursor.icon.0 as isize,
                width: self.width,
                height: self.height,
            };
            if let Some(has_xor) = self.cache.get(key) {
                return Some(has_xor);
            }
            self.cache.invalidate();
            if !self.draw_on_background(cursor, 0) {
                return None;
            }
            self.black.copy_from_slice(self.dib.pixels());
            if !self.draw_on_background(cursor, 255) {
                return None;
            }

            let white = self.dib.pixels();
            let black = &self.black;
            let mut has_xor = false;
            // 透明度来自两个背景的差值，黑底颜色已预乘，需还原后再混合。
            for ((pixel, black), white) in self
                .sprite
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(black.as_chunks::<4>().0)
                .zip(white.as_chunks::<4>().0)
            {
                if (0..3).any(|channel| white[channel] < black[channel]) {
                    has_xor = true;
                    pixel[3] = 0;
                    continue;
                }
                let transmission = white[0].saturating_sub(black[0]);
                let alpha = 255 - transmission;
                if alpha == 0 {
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
            self.cache.store(key, has_xor);
            Some(has_xor)
        }
    }

    thread_local! {
        static CURSOR_SURFACE: RefCell<Option<CursorSurface>> = const { RefCell::new(None) };
    }

    /// 复用当前线程的光标 DIB，目标尺寸变化时重建并执行回调。
    fn with_cursor_surface(target_w: u32, target_h: u32, f: impl FnOnce(&mut CursorSurface)) {
        CURSOR_SURFACE.with_borrow_mut(|cached| {
            if !cached
                .as_ref()
                .is_some_and(|s| (s.width, s.height) == (target_w, target_h))
            {
                let Ok(dib) = Dib::new(HDC::default(), target_w, target_h) else {
                    return;
                };
                *cached = Some(CursorSurface {
                    width: target_w,
                    height: target_h,
                    black: vec![0; dib.len],
                    sprite: vec![0; dib.len],
                    dib,
                    cache: CursorSpriteCache::default(),
                });
            }
            if let Some(surface) = cached.as_mut() {
                f(surface);
            }
        });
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
        with_cursor_surface(cursor.width, cursor.height, |surface| {
            let Some(has_xor) = surface.capture_sprite(&cursor) else {
                return;
            };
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

            if !has_xor {
                return;
            }
            let white = surface.dib.pixels();
            let black = &surface.black;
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

    /// 在 NV12 输出帧上叠加系统光标：按 `(out_w / src_w, out_h / src_h)` 同步缩放坐标与光标尺寸，并同时处理 Alpha 与 XOR 像素。
    fn overlay_windows_cursor_nv12(
        frame_nv12: &mut [u8],
        src_w: u32,
        src_h: u32,
        out_w: u32,
        out_h: u32,
        monitor_left: i32,
        monitor_top: i32,
    ) {
        if src_w == 0 || src_h == 0 {
            return;
        }
        let Some(cursor) = Cursor::visible(src_w, src_h, monitor_left, monitor_top) else {
            return;
        };
        if !nv12_len(out_w, out_h).is_some_and(|len| frame_nv12.len() >= len) {
            return;
        }
        let scaled_x = ((i64::from(cursor.x) * i64::from(out_w)) / i64::from(src_w))
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        let scaled_y = ((i64::from(cursor.y) * i64::from(out_h)) / i64::from(src_h))
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        let (scaled_w, scaled_h) =
            scale_cursor_dimensions(cursor.width, cursor.height, src_w, src_h, out_w, out_h);

        with_cursor_surface(scaled_w, scaled_h, |surface| {
            let Some(has_xor) = surface.capture_sprite(&cursor) else {
                return;
            };
            blend_cursor_nv12(
                frame_nv12,
                out_w,
                out_h,
                &surface.sprite,
                scaled_w,
                scaled_h,
                scaled_x,
                scaled_y,
            );
            if has_xor {
                apply_cursor_xor_nv12(
                    frame_nv12,
                    out_w,
                    out_h,
                    &surface.black,
                    surface.dib.pixels(),
                    scaled_w,
                    scaled_h,
                    scaled_x,
                    scaled_y,
                );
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

    /// HDR 桌面下 DXGI Desktop Duplication 交付的 BGRA8 为线性光（scRGB）数值；
    /// 在全屏三角形绘制中执行 linear -> sRGB 传输函数编码，输出写回 VideoProcessor 的 BGRA 输入纹理。
    struct GpuSrgbEncodePass {
        linear_in: ID3D11Texture2D,
        linear_srv: ID3D11ShaderResourceView,
        target_rtv: ID3D11RenderTargetView,
        vertex_shader: ID3D11VertexShader,
        pixel_shader: ID3D11PixelShader,
        rasterizer_state: ID3D11RasterizerState,
        viewport: D3D11_VIEWPORT,
    }

    impl GpuSrgbEncodePass {
        fn new(
            device: &ID3D11Device,
            width: u32,
            height: u32,
            target: &ID3D11Texture2D,
        ) -> Result<Self, String> {
            const SHADER_SOURCE: &str = r#"
struct VSOut { float4 pos : SV_Position; };
VSOut VSMain(uint id : SV_VertexID) {
    VSOut o;
    float2 p = float2((id << 1) & 2, id & 2);
    o.pos = float4(p * 2.0 - 1.0, 0.0, 1.0);
    return o;
}
Texture2D<float4> Src : register(t0);
float4 PSMain(VSOut i) : SV_Target0 {
    int2 xy = int2(i.pos.xy);
    float3 c = saturate(Src.Load(int3(xy, 0)).rgb);
    float3 s = (c <= 0.0031308) ? c * 12.92 : 1.055 * pow(c, 1.0 / 2.4) - 0.055;
    return float4(s, 1.0);
}
"#;
            let compile = |entry: &[u8], profile: &[u8]| -> Result<ID3DBlob, String> {
                let mut blob: Option<ID3DBlob> = None;
                let mut errors: Option<ID3DBlob> = None;
                let result = unsafe {
                    D3DCompile(
                        SHADER_SOURCE.as_ptr().cast(),
                        SHADER_SOURCE.len(),
                        windows::core::PCSTR::from_raw(b"telekin_srgb_encode\0".as_ptr()),
                        None,
                        None,
                        windows::core::PCSTR::from_raw(entry.as_ptr()),
                        windows::core::PCSTR::from_raw(profile.as_ptr()),
                        0,
                        0,
                        &mut blob,
                        Some(&mut errors),
                    )
                };
                if let Err(err) = result {
                    let detail = errors
                        .map(|blob| unsafe {
                            let ptr = blob.GetBufferPointer().cast::<u8>();
                            let len = blob.GetBufferSize();
                            String::from_utf8_lossy(std::slice::from_raw_parts(ptr, len)).into_owned()
                        })
                        .unwrap_or_default();
                    return Err(format!("编译 sRGB 着色器失败: {err} {detail}"));
                }
                blob.ok_or_else(|| "sRGB 着色器字节码为空".to_string())
            };
            let vs_blob = compile(b"VSMain\0", b"vs_5_0\0")?;
            let ps_blob = compile(b"PSMain\0", b"ps_5_0\0")?;
            let vs_bytes = unsafe {
                std::slice::from_raw_parts(vs_blob.GetBufferPointer().cast::<u8>(), vs_blob.GetBufferSize())
            };
            let ps_bytes = unsafe {
                std::slice::from_raw_parts(ps_blob.GetBufferPointer().cast::<u8>(), ps_blob.GetBufferSize())
            };
            let linear_desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            unsafe {
                let mut linear_in: Option<ID3D11Texture2D> = None;
                device
                    .CreateTexture2D(&linear_desc, None, Some(&mut linear_in))
                    .map_err(|e| format!("创建 sRGB 线性输入纹理失败: {e}"))?;
                let linear_in = linear_in.ok_or_else(|| "sRGB 线性输入纹理为空".to_string())?;
                let mut linear_srv: Option<ID3D11ShaderResourceView> = None;
                device
                    .CreateShaderResourceView(&linear_in, None, Some(&mut linear_srv))
                    .map_err(|e| format!("创建 sRGB 线性输入 SRV 失败: {e}"))?;
                let linear_srv = linear_srv.ok_or_else(|| "sRGB 线性输入 SRV 为空".to_string())?;
                let mut target_rtv: Option<ID3D11RenderTargetView> = None;
                device
                    .CreateRenderTargetView(target, None, Some(&mut target_rtv))
                    .map_err(|e| format!("创建 sRGB 输出 RTV 失败: {e}"))?;
                let target_rtv = target_rtv.ok_or_else(|| "sRGB 输出 RTV 为空".to_string())?;
                let mut vertex_shader: Option<ID3D11VertexShader> = None;
                device
                    .CreateVertexShader(vs_bytes, None, Some(&mut vertex_shader))
                    .map_err(|e| format!("创建 sRGB 顶点着色器失败: {e}"))?;
                let vertex_shader = vertex_shader.ok_or_else(|| "sRGB 顶点着色器为空".to_string())?;
                let mut pixel_shader: Option<ID3D11PixelShader> = None;
                device
                    .CreatePixelShader(ps_bytes, None, Some(&mut pixel_shader))
                    .map_err(|e| format!("创建 sRGB 像素着色器失败: {e}"))?;
                let pixel_shader = pixel_shader.ok_or_else(|| "sRGB 像素着色器为空".to_string())?;
                let rasterizer_desc = D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_NONE,
                    DepthClipEnable: true.into(),
                    ..Default::default()
                };
                let mut rasterizer_state: Option<ID3D11RasterizerState> = None;
                device
                    .CreateRasterizerState(&rasterizer_desc, Some(&mut rasterizer_state))
                    .map_err(|e| format!("创建 sRGB 光栅化状态失败: {e}"))?;
                let rasterizer_state =
                    rasterizer_state.ok_or_else(|| "sRGB 光栅化状态为空".to_string())?;
                Ok(Self {
                    linear_in,
                    linear_srv,
                    target_rtv,
                    vertex_shader,
                    pixel_shader,
                    rasterizer_state,
                    viewport: D3D11_VIEWPORT {
                        TopLeftX: 0.0,
                        TopLeftY: 0.0,
                        Width: width as f32,
                        Height: height as f32,
                        MinDepth: 0.0,
                        MaxDepth: 1.0,
                    },
                })
            }
        }

        /// 将 DXGI 线性 BGRA 纹理编码为 sRGB 并写入绑定到 VideoProcessor 的目标 BGRA 纹理。
        fn run(
            &self,
            context: &ID3D11DeviceContext,
            src_tex: &ID3D11Texture2D,
        ) -> Result<(), String> {
            unsafe {
                context.CopyResource(&self.linear_in, src_tex);
                context.OMSetRenderTargets(
                    Some(&[Some(self.target_rtv.clone())]),
                    None::<&ID3D11DepthStencilView>,
                );
                context.RSSetViewports(Some(&[self.viewport]));
                context.RSSetState(&self.rasterizer_state);
                context.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                context.VSSetShader(&self.vertex_shader, None);
                context.PSSetShader(&self.pixel_shader, None);
                context.PSSetShaderResources(0, Some(&[Some(self.linear_srv.clone())]));
                context.Draw(3, 0);
                context.PSSetShaderResources(0, Some(&[None]));
                context.OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
            }
            Ok(())
        }
    }

    /// 使用 D3D11 VideoProcessor 在 GPU 上完成全范围 BGRA -> BT.709 演播室范围 NV12 转换与缩放。
    pub(super) struct GpuNv12Converter {
        video_context: ID3D11VideoContext,
        processor: ID3D11VideoProcessor,
        bgra_in: ID3D11Texture2D,
        input_view: ID3D11VideoProcessorInputView,
        nv12_rt: ID3D11Texture2D,
        output_view: ID3D11VideoProcessorOutputView,
        nv12_staging: ID3D11Texture2D,
        srgb_pass: Option<GpuSrgbEncodePass>,
        src_width: u32,
        src_height: u32,
        out_width: u32,
        out_height: u32,
    }

    impl GpuNv12Converter {
        #[cfg(test)]
        pub(super) fn new(
            device: &ID3D11Device,
            context: &ID3D11DeviceContext,
            src_width: u32,
            src_height: u32,
            out_width: u32,
            out_height: u32,
        ) -> Result<Self, String> {
            Self::new_with_options(
                device, context, src_width, src_height, out_width, out_height, false,
            )
        }

        pub(super) fn new_with_options(
            device: &ID3D11Device,
            context: &ID3D11DeviceContext,
            src_width: u32,
            src_height: u32,
            out_width: u32,
            out_height: u32,
            linear_to_srgb: bool,
        ) -> Result<Self, String> {
            if src_width == 0 || src_height == 0 {
                return Err("无效的 GPU NV12 输入尺寸".to_string());
            }
            if nv12_len(out_width, out_height)
                .filter(|&len| len <= isize::MAX as usize)
                .is_none()
            {
                return Err("无效的 GPU NV12 输出尺寸（宽高须为不小于 2 的偶数）".to_string());
            }
            let (Ok(src_w_i32), Ok(src_h_i32), Ok(out_w_i32), Ok(out_h_i32)) = (
                i32::try_from(src_width),
                i32::try_from(src_height),
                i32::try_from(out_width),
                i32::try_from(out_height),
            ) else {
                return Err("GPU NV12 尺寸超出 RECT 范围".to_string());
            };

            let video_device: ID3D11VideoDevice = device
                .cast()
                .map_err(|e| format!("查询 ID3D11VideoDevice 失败: {e}"))?;
            let video_context: ID3D11VideoContext = context
                .cast()
                .map_err(|e| format!("查询 ID3D11VideoContext 失败: {e}"))?;

            let content_desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: DXGI_RATIONAL {
                    Numerator: 60,
                    Denominator: 1,
                },
                InputWidth: src_width,
                InputHeight: src_height,
                OutputFrameRate: DXGI_RATIONAL {
                    Numerator: 60,
                    Denominator: 1,
                },
                OutputWidth: out_width,
                OutputHeight: out_height,
                Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
            };

            let enumerator = unsafe { video_device.CreateVideoProcessorEnumerator(&content_desc) }
                .map_err(|e| format!("CreateVideoProcessorEnumerator 失败: {e}"))?;

            let bgra_support = unsafe {
                enumerator.CheckVideoProcessorFormat(DXGI_FORMAT_B8G8R8A8_UNORM)
            }
            .map_err(|e| format!("检查 BGRA VideoProcessor 输入格式失败: {e}"))?;
            if (bgra_support & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT.0 as u32) == 0 {
                return Err("当前 D3D11 VideoProcessor 不支持 BGRA 输入".to_string());
            }
            let nv12_support =
                unsafe { enumerator.CheckVideoProcessorFormat(DXGI_FORMAT_NV12) }
                    .map_err(|e| format!("检查 NV12 VideoProcessor 输出格式失败: {e}"))?;
            if (nv12_support & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT.0 as u32) == 0 {
                return Err("当前 D3D11 VideoProcessor 不支持 NV12 输出".to_string());
            }

            let processor = unsafe { video_device.CreateVideoProcessor(&enumerator, 0) }
                .map_err(|e| format!("CreateVideoProcessor 失败: {e}"))?;

            // 预建持久 GPU BGRA 输入纹理与 VideoProcessorInputView，避免逐帧创建 COM 视图，
            // 并规避部分 WDDM/AMD 驱动拒绝直接对 DXGI 共享纹理或 SHADER_RESOURCE 纹理建视图的问题。
            let vpiv_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV {
                        MipSlice: 0,
                        ArraySlice: 0,
                    },
                },
            };
            let create_bgra_input = |bind_flags: u32| -> Result<(ID3D11Texture2D, ID3D11VideoProcessorInputView, u32), String> {
                let in_desc = D3D11_TEXTURE2D_DESC {
                    Width: src_width,
                    Height: src_height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: bind_flags,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                };
                let mut bgra_in: Option<ID3D11Texture2D> = None;
                unsafe { device.CreateTexture2D(&in_desc, None, Some(&mut bgra_in)) }
                    .map_err(|e| format!("创建 GPU BGRA 输入纹理失败: {e}"))?;
                let bgra_in = bgra_in.ok_or_else(|| "GPU BGRA 输入纹理为空".to_string())?;
                let mut input_view: Option<ID3D11VideoProcessorInputView> = None;
                unsafe {
                    video_device.CreateVideoProcessorInputView(
                        &bgra_in,
                        &enumerator,
                        &vpiv_desc,
                        Some(&mut input_view),
                    )
                }
                .map_err(|e| format!("CreateVideoProcessorInputView 失败: {e}"))?;
                let input_view =
                    input_view.ok_or_else(|| "D3D11VideoProcessorInputView 为空".to_string())?;
                Ok((bgra_in, input_view, bind_flags))
            };
            let (bgra_in, input_view, bgra_bind_flags) =
                create_bgra_input(D3D11_BIND_RENDER_TARGET.0 as u32)
                    .or_else(|_| create_bgra_input(0))?;

            let rt_desc = D3D11_TEXTURE2D_DESC {
                Width: out_width,
                Height: out_height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut nv12_rt: Option<ID3D11Texture2D> = None;
            unsafe { device.CreateTexture2D(&rt_desc, None, Some(&mut nv12_rt)) }
                .map_err(|e| format!("创建 GPU NV12 RenderTarget 纹理失败: {e}"))?;
            let nv12_rt = nv12_rt.ok_or_else(|| "GPU NV12 RenderTarget 纹理为空".to_string())?;

            let vpov_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                },
            };
            let mut output_view: Option<ID3D11VideoProcessorOutputView> = None;
            unsafe {
                video_device.CreateVideoProcessorOutputView(
                    &nv12_rt,
                    &enumerator,
                    &vpov_desc,
                    Some(&mut output_view),
                )
            }
            .map_err(|e| format!("CreateVideoProcessorOutputView 失败: {e}"))?;
            let output_view =
                output_view.ok_or_else(|| "D3D11VideoProcessorOutputView 为空".to_string())?;

            let staging_desc = D3D11_TEXTURE2D_DESC {
                Width: out_width,
                Height: out_height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut nv12_staging: Option<ID3D11Texture2D> = None;
            unsafe { device.CreateTexture2D(&staging_desc, None, Some(&mut nv12_staging)) }
                .map_err(|e| format!("创建 NV12 Staging 纹理失败: {e}"))?;
            let nv12_staging =
                nv12_staging.ok_or_else(|| "NV12 Staging 纹理为空".to_string())?;

            // 输入：全范围 RGB (0-255)；输出：BT.709 (bit 2) + 演播室范围 16-235 (bits 4..5 = 1)。
            let in_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 };
            let out_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                _bitfield: (1 << 2) | (1 << 4),
            };
            let src_rect = RECT {
                left: 0,
                top: 0,
                right: src_w_i32,
                bottom: src_h_i32,
            };
            let dst_rect = RECT {
                left: 0,
                top: 0,
                right: out_w_i32,
                bottom: out_h_i32,
            };

            unsafe {
                video_context.VideoProcessorSetStreamFrameFormat(
                    &processor,
                    0,
                    D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                );
                video_context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
                video_context.VideoProcessorSetStreamColorSpace(&processor, 0, &in_cs);
                video_context.VideoProcessorSetOutputColorSpace(&processor, &out_cs);
                video_context.VideoProcessorSetStreamSourceRect(
                    &processor,
                    0,
                    true,
                    Some(&src_rect),
                );
                video_context.VideoProcessorSetStreamDestRect(
                    &processor,
                    0,
                    true,
                    Some(&dst_rect),
                );
                video_context.VideoProcessorSetOutputTargetRect(
                    &processor,
                    true,
                    Some(&dst_rect),
                );
            }

            let srgb_pass = if linear_to_srgb {
                if bgra_bind_flags & (D3D11_BIND_RENDER_TARGET.0 as u32) == 0 {
                    return Err("GPU sRGB 编码需要可渲染的 BGRA 输入纹理".to_string());
                }
                Some(GpuSrgbEncodePass::new(device, src_width, src_height, &bgra_in)?)
            } else {
                None
            };

            Ok(Self {
                video_context,
                processor,
                bgra_in,
                input_view,
                nv12_rt,
                output_view,
                nv12_staging,
                srgb_pass,
                src_width,
                src_height,
                out_width,
                out_height,
            })
        }

        /// 将源 BGRA GPU 纹理经 VideoProcessor 转换缩放至 NV12，并读回紧密排列的 CPU 缓冲区。
        #[cfg(test)]
        pub(super) fn convert_to_nv12(
            &self,
            context: &ID3D11DeviceContext,
            src_tex: &ID3D11Texture2D,
            dst: &mut [u8],
        ) -> Result<(), String> {
            self.convert_to_nv12_with_input(context, src_tex, false, dst)
        }

        /// 与 [`Self::convert_to_nv12`] 相同；`linear_input=true` 时先对 HDR 线性 BGRA 做 sRGB 编码。
        pub(super) fn convert_to_nv12_with_input(
            &self,
            context: &ID3D11DeviceContext,
            src_tex: &ID3D11Texture2D,
            linear_input: bool,
            dst: &mut [u8],
        ) -> Result<(), String> {
            let required_len = nv12_len(self.out_width, self.out_height)
                .ok_or_else(|| "无效的 NV12 输出尺寸".to_string())?;
            if dst.len() < required_len {
                return Err("NV12 目标缓冲区不足".to_string());
            }

            if linear_input {
                let pass = self
                    .srgb_pass
                    .as_ref()
                    .ok_or_else(|| "GPU sRGB 编码管线未初始化".to_string())?;
                pass.run(context, src_tex)?;
            } else {
                // 显存内零拷贝到已绑定 InputView 的持久 BGRA 纹理（对 DXGI 共享纹理同样安全）。
                unsafe {
                    context.CopyResource(&self.bgra_in, src_tex);
                }
            }

            // `D3D11_VIDEO_PROCESSOR_STREAM.pInputSurface` 使用 `ManuallyDrop`，
            // Blt 返回后无论成功与否都立即释放克隆出的 COM 引用，避免泄漏。
            let mut streams = [D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(Some(self.input_view.clone())),
                ..Default::default()
            }];
            let blt_result = unsafe {
                let res = self.video_context.VideoProcessorBlt(
                    &self.processor,
                    &self.output_view,
                    0,
                    &streams,
                );
                ManuallyDrop::drop(&mut streams[0].pInputSurface);
                res
            };
            blt_result.map_err(|e| format!("VideoProcessorBlt 失败: {e}"))?;

            unsafe {
                context.CopyResource(&self.nv12_staging, &self.nv12_rt);
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                context
                    .Map(&self.nv12_staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .map_err(|e| format!("映射 NV12 Staging 纹理失败: {e}"))?;
                let copy_result = copy_nv12_planes(
                    mapped.pData.cast::<u8>(),
                    mapped.RowPitch as usize,
                    self.out_width,
                    self.out_height,
                    dst,
                );
                // 校验或复制失败时仍须解除映射。
                context.Unmap(&self.nv12_staging, 0);
                copy_result
            }
        }
    }

    /// 创建支持 BGRA 与（优先）VideoProcessor 的 D3D11 设备，若驱动不支持 `VIDEO_SUPPORT` 则回退仅 `BGRA_SUPPORT`。
    pub(super) fn create_d3d11_device(
        adapter: Option<&IDXGIAdapter1>,
        driver_type: D3D_DRIVER_TYPE,
    ) -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
        let feature_levels = [D3D_FEATURE_LEVEL_11_0];
        let try_create = |flags| -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
            let mut device: Option<ID3D11Device> = None;
            let mut context: Option<ID3D11DeviceContext> = None;
            let res = unsafe {
                match adapter {
                    Some(adapter) => D3D11CreateDevice(
                        adapter,
                        driver_type,
                        None,
                        flags,
                        Some(&feature_levels),
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        None,
                        Some(&mut context),
                    ),
                    None => D3D11CreateDevice(
                        None::<&IDXGIAdapter>,
                        driver_type,
                        None,
                        flags,
                        Some(&feature_levels),
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        None,
                        Some(&mut context),
                    ),
                }
            };
            res.map_err(|e| format!("D3D11CreateDevice 失败: {e}"))?;
            let device = device.ok_or_else(|| "D3D11Device 为空".to_string())?;
            let context = context.ok_or_else(|| "D3D11DeviceContext 为空".to_string())?;
            Ok((device, context))
        };

        try_create(D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT)
            .or_else(|_| try_create(D3D11_CREATE_DEVICE_BGRA_SUPPORT))
    }

    /// 从紧密排列的 BGRA 内存创建 GPU 纹理，供静态首帧 NV12 转换及单元测试使用。
    pub(super) fn create_bgra_texture_from_slice(
        device: &ID3D11Device,
        width: u32,
        height: u32,
        bgra: &[u8],
    ) -> Result<ID3D11Texture2D, String> {
        let expected = dxgi_frame_len(width, height)?;
        if bgra.len() < expected {
            return Err("BGRA 源数据长度不足".to_string());
        }
        let pitch = width
            .checked_mul(4)
            .ok_or_else(|| "BGRA 行跨度溢出".to_string())?;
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
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: bgra.as_ptr().cast(),
            SysMemPitch: pitch,
            SysMemSlicePitch: 0,
        };
        let mut tex: Option<ID3D11Texture2D> = None;
        unsafe {
            device
                .CreateTexture2D(&desc, Some(&init), Some(&mut tex))
                .map_err(|e| format!("创建 BGRA 输入纹理失败: {e}"))?;
        }
        tex.ok_or_else(|| "BGRA 输入纹理为空".to_string())
    }

    /// 基于 D3D11 + DXGI Desktop Duplication 的高速桌面捕获器。
    pub struct DxgiCapturer {
        monitor: MonitorInfo,
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        duplication: Option<IDXGIOutputDuplication>,
        staging: Option<ID3D11Texture2D>,
        nv12_converter: Option<GpuNv12Converter>,
        preferred_output: Option<(u32, u32, bool)>,
        /// HDR 桌面（DXGI 桌面复制模式为 scRGB FP16）下交付的 BGRA8 为线性光，需编码回 sRGB。
        linear_hdr: bool,
        width: u32,
        height: u32,
        last_frame: Vec<u8>,
        cursor_frame: Vec<u8>,
        has_frame: bool,
        last_dxgi_retry: Option<Instant>,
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
            let (device, context) = create_d3d11_device(Some(adapter), D3D_DRIVER_TYPE_UNKNOWN)?;
            unsafe {
                let output1: IDXGIOutput1 = output
                    .cast()
                    .map_err(|e| format!("转换 IDXGIOutput1 失败: {e}"))?;
                let duplication = output1
                    .DuplicateOutput(&device)
                    .map_err(|e| format!("DuplicateOutput 失败: {e}"))?;

                let dup_desc = duplication.GetDesc();
                let width = dup_desc.ModeDesc.Width.max(monitor.width);
                let height = dup_desc.ModeDesc.Height.max(monitor.height);
                // Windows HDR 桌面由 DWM 以 scRGB FP16 合成；此时桌面复制仍返回 BGRA8，
                // 但像素值是线性光数值。按模式格式识别并在后续管线中编码回 sRGB。
                let linear_hdr = dup_desc.ModeDesc.Format == DXGI_FORMAT_R16G16B16A16_FLOAT;
                if linear_hdr {
                    info!(
                        monitor = monitor.index,
                        "检测到 HDR 桌面（scRGB 线性桌面复制），启用 linear->sRGB 颜色校正"
                    );
                }

                let frame_len = dxgi_frame_len(width, height)?;
                let staging = create_staging_texture(&device, width, height)?;

                Ok(Self {
                    monitor: monitor.clone(),
                    device,
                    context,
                    duplication: Some(duplication),
                    staging: Some(staging),
                    nv12_converter: None,
                    preferred_output: None,
                    linear_hdr,
                    width,
                    height,
                    last_frame: vec![0u8; frame_len],
                    cursor_frame: Vec::new(),
                    has_frame: false,
                    last_dxgi_retry: None,
                    fallback_gdi: None,
                })
            }
        }

        /// 当前 DXGI 有效输出尺寸：启用 GPU NV12 时为转换器输出尺寸，否则为桌面原生尺寸。
        fn active_output_dimensions(&self) -> (u32, u32) {
            if let Some(conv) = &self.nv12_converter {
                (conv.out_width, conv.out_height)
            } else {
                (self.width, self.height)
            }
        }

        /// 放弃当前桌面复制接口，按需创建并复用 GDI 采集器，返回首帧或 GDI 错误。
        fn activate_gdi_fallback(
            &mut self,
            embed_cursor: bool,
            wait_timeout_ms: u32,
        ) -> Result<CapturedFrameRef<'_>, String> {
            self.duplication = None;
            self.nv12_converter = None;
            self.has_frame = false;
            let gdi = match &mut self.fallback_gdi {
                Some(gdi) => gdi,
                slot @ None => {
                    self.last_dxgi_retry = Some(Instant::now());
                    slot.insert(GdiCapturer::new(&self.monitor)?)
                }
            };
            gdi.capture_frame_ref(embed_cursor, wait_timeout_ms)
        }

        /// 仅在嵌入光标时写入复用的临时缓冲，保持缓存桌面干净。
        fn pixels(&mut self, embed_cursor: bool) -> &[u8] {
            if !embed_cursor {
                return &self.last_frame;
            }
            self.cursor_frame.resize(self.last_frame.len(), 0);
            self.cursor_frame.copy_from_slice(&self.last_frame);
            if let Some(conv) = &self.nv12_converter {
                overlay_windows_cursor_nv12(
                    &mut self.cursor_frame,
                    self.width,
                    self.height,
                    conv.out_width,
                    conv.out_height,
                    self.monitor.left,
                    self.monitor.top,
                );
            } else {
                overlay_windows_cursor(
                    &mut self.cursor_frame,
                    self.width,
                    self.height,
                    self.monitor.left,
                    self.monitor.top,
                );
            }
            &self.cursor_frame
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
        /// 启用 GPU NV12 时直接通过 D3D11 VideoProcessor 完成颜色转换与缩放；失败时安全回退至 BGRA。
        /// 等待超时返回 Unchanged，其他错误触发 GDI 回退并定时重试 DXGI。
        fn capture_frame_ref(
            &mut self,
            embed_cursor: bool,
            wait_timeout_ms: u32,
        ) -> Result<CapturedFrameRef<'_>, String> {
            if self.fallback_gdi.is_some()
                && self
                    .last_dxgi_retry
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(10))
            {
                self.last_dxgi_retry = Some(Instant::now());
                if let Ok(mut recovered) = Self::new(&self.monitor) {
                    if let Some((target_w, target_h, prefer_nv12)) = self.preferred_output {
                        let _ = recovered.configure_output(target_w, target_h, prefer_nv12);
                    }
                    *self = recovered;
                    info!(
                        monitor = self.monitor.index,
                        backend = self.backend_name(),
                        "DXGI Desktop Duplication 已恢复，退出 GDI 回退模式"
                    );
                }
            }
            let Some(duplication) = &self.duplication else {
                return self.activate_gdi_fallback(embed_cursor, wait_timeout_ms);
            };

            unsafe {
                let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
                let mut resource: Option<IDXGIResource> = None;
                match duplication.AcquireNextFrame(
                    wait_timeout_ms.clamp(1, 100),
                    &mut frame_info,
                    &mut resource,
                ) {
                    Ok(()) => {
                        if self.has_frame && frame_info.LastPresentTime == 0 && !embed_cursor {
                            let _ = duplication.ReleaseFrame();
                            return Ok(CapturedFrameRef::Unchanged);
                        }
                        let copy_result = (|| -> Result<(), String> {
                            if self.has_frame && frame_info.LastPresentTime == 0 {
                                return Ok(());
                            }
                            let res = resource.ok_or_else(|| "DXGI 帧资源为空".to_string())?;
                            let tex: ID3D11Texture2D =
                                res.cast().map_err(|e| format!("转换桌面纹理失败: {e}"))?;

                            let mut tex_desc = D3D11_TEXTURE2D_DESC::default();
                            tex.GetDesc(&mut tex_desc);
                            if tex_desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
                                // 非 BGRA8 桌面复制纹理（如直接 FP16）目前不支持转换，退回 GDI 避免黑屏。
                                return Err(format!(
                                    "不支持的 DXGI 桌面复制纹理格式: {:?}",
                                    tex_desc.Format
                                ));
                            }
                            let (new_w, new_h) = (tex_desc.Width, tex_desc.Height);
                            if (new_w, new_h) != (self.width, self.height) {
                                let checked_bgra_len = dxgi_frame_len(new_w, new_h)?;
                                let new_staging =
                                    create_staging_texture(&self.device, new_w, new_h)?;
                                let active_nv12_dims = self.nv12_converter.as_ref().map(|c| {
                                    (c.src_width, c.src_height, c.out_width, c.out_height)
                                });
                                // 纹理和缓冲均准备成功后再提交尺寸，分配失败时下一帧仍会重试。
                                if let Some((old_src_w, old_src_h, old_out_w, old_out_h)) =
                                    active_nv12_dims
                                {
                                    let unscaled =
                                        old_out_w == old_src_w && old_out_h == old_src_h;
                                    let target_w = if unscaled { new_w & !1 } else { old_out_w };
                                    let target_h = if unscaled { new_h & !1 } else { old_out_h };
                                    match nv12_len(target_w, target_h)
                                        .filter(|&len| len <= isize::MAX as usize)
                                        .ok_or_else(|| {
                                            "新桌面分辨率无法构造有效偶数 NV12 输出".to_string()
                                        })
                                        .and_then(|nv12_bytes| {
                                            GpuNv12Converter::new_with_options(
                                                &self.device,
                                                &self.context,
                                                new_w,
                                                new_h,
                                                target_w,
                                                target_h,
                                                self.linear_hdr,
                                            )
                                            .map(|conv| (conv, nv12_bytes))
                                        }) {
                                        Ok((new_conv, nv12_bytes)) => {
                                            self.nv12_converter = Some(new_conv);
                                            self.last_frame = vec![0u8; nv12_bytes];
                                        }
                                        Err(err) => {
                                            warn!(
                                                error = %err,
                                                new_w,
                                                new_h,
                                                "桌面分辨率变更后重建 GPU NV12 转换器失败，回退至 BGRA 采集"
                                            );
                                            self.nv12_converter = None;
                                            self.last_frame = vec![0u8; checked_bgra_len];
                                        }
                                    }
                                } else {
                                    self.last_frame = vec![0u8; checked_bgra_len];
                                }
                                self.staging = Some(new_staging);
                                self.cursor_frame.clear();
                                self.width = new_w;
                                self.height = new_h;
                            }

                            if let Some(err) = self.nv12_converter.as_ref().and_then(|conv| {
                                conv.convert_to_nv12_with_input(
                                    &self.context,
                                    &tex,
                                    self.linear_hdr,
                                    &mut self.last_frame,
                                )
                                .err()
                            }) {
                                warn!(
                                    error = %err,
                                    "D3D11 VideoProcessor NV12 转换失败，回退至 BGRA 采集"
                                );
                                self.nv12_converter = None;
                                let bgra_bytes = dxgi_frame_len(self.width, self.height)?;
                                self.last_frame = vec![0u8; bgra_bytes];
                                self.cursor_frame.clear();
                            }

                            if self.nv12_converter.is_none() {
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
                                result?;
                                if self.linear_hdr {
                                    apply_linear_to_srgb_bgra(&mut self.last_frame);
                                }
                            }
                            Ok(())
                        })();

                        let _ = duplication.ReleaseFrame();
                        if let Err(err) = copy_result {
                            warn!(error=%err,"DXGI 复制失败，切换至 GDI");
                            return self.activate_gdi_fallback(embed_cursor, wait_timeout_ms);
                        }
                    }
                    Err(err) if err.code() == DXGI_ERROR_WAIT_TIMEOUT => {
                        if self.has_frame {
                            return Ok(CapturedFrameRef::Unchanged);
                        }
                        // 静止桌面首次连接时先抓取一张无光标底图，不进入长期回退。
                        let mut initial = GdiCapturer::new(&self.monitor)?;
                        let CapturedFrameRef::Frame {
                            width,
                            height,
                            bgra,
                        } = initial.capture_frame_ref(false, 0)?
                        else {
                            return Ok(CapturedFrameRef::Unchanged);
                        };
                        if (width, height) != (self.width, self.height) {
                            return self.activate_gdi_fallback(embed_cursor, wait_timeout_ms);
                        }
                        if let Some(err) = self.nv12_converter.as_ref().and_then(|conv| {
                            create_bgra_texture_from_slice(&self.device, width, height, bgra)
                                .and_then(|tex| {
                                    conv.convert_to_nv12_with_input(
                                        &self.context,
                                        &tex,
                                        false,
                                        &mut self.last_frame,
                                    )
                                })
                                .err()
                        }) {
                            warn!(
                                error = %err,
                                "静止桌面首帧 GPU NV12 转换失败，回退至 BGRA 采集"
                            );
                            self.nv12_converter = None;
                            self.last_frame.resize(bgra.len(), 0);
                            self.last_frame.copy_from_slice(bgra);
                            self.cursor_frame.clear();
                        } else if self.nv12_converter.is_none() {
                            self.last_frame.copy_from_slice(bgra);
                        }
                    }
                    Err(err) if err.code() == DXGI_ERROR_ACCESS_LOST => {
                        warn!("DXGI 捕获会话失效（桌面切换/锁屏），切换至 GDI BitBlt 兜底");
                        return self.activate_gdi_fallback(embed_cursor, wait_timeout_ms);
                    }
                    Err(err) => {
                        warn!(error = %err, "DXGI AcquireNextFrame 异常，切换至 GDI 兜底");
                        return self.activate_gdi_fallback(embed_cursor, wait_timeout_ms);
                    }
                }
            }
            let (out_w, out_h) = self.active_output_dimensions();
            self.has_frame = true;
            Ok(CapturedFrameRef::Frame {
                width: out_w,
                height: out_h,
                bgra: self.pixels(embed_cursor),
            })
        }
        fn repeat_last_frame_ref(
            &mut self,
            embed_cursor: bool,
        ) -> Result<Option<FramePixels<'_>>, String> {
            if self.duplication.is_none() {
                return match &mut self.fallback_gdi {
                    Some(gdi) => gdi.repeat_last_frame_ref(embed_cursor),
                    None => Ok(None),
                };
            }
            if !self.has_frame {
                return Ok(None);
            }
            let (out_w, out_h) = self.active_output_dimensions();
            Ok(Some((out_w, out_h, self.pixels(embed_cursor))))
        }

        fn dimensions(&self) -> (u32, u32) {
            if let Some(gdi) = &self.fallback_gdi {
                gdi.dimensions()
            } else {
                self.active_output_dimensions()
            }
        }

        fn backend_name(&self) -> &'static str {
            if self.fallback_gdi.is_some() {
                "gdi-fallback"
            } else if self.nv12_converter.is_some() {
                "dxgi-nv12"
            } else {
                "dxgi-dd"
            }
        }

        fn pixel_format(&self) -> FramePixelFormat {
            if self.fallback_gdi.is_some() {
                FramePixelFormat::Bgra
            } else if self.nv12_converter.is_some() {
                FramePixelFormat::Nv12
            } else {
                FramePixelFormat::Bgra
            }
        }

        fn configure_output(
            &mut self,
            target_width: u32,
            target_height: u32,
            prefer_nv12: bool,
        ) -> (u32, u32, FramePixelFormat) {
            self.preferred_output = Some((target_width, target_height, prefer_nv12));
            if self.fallback_gdi.is_some() || self.duplication.is_none() {
                let (w, h) = self.dimensions();
                return (w, h, FramePixelFormat::Bgra);
            }
            if !prefer_nv12 {
                if self.nv12_converter.take().is_some() {
                    if let Ok(bgra_bytes) = dxgi_frame_len(self.width, self.height) {
                        self.last_frame = vec![0u8; bgra_bytes];
                    }
                    self.cursor_frame.clear();
                    self.has_frame = false;
                }
                return (self.width, self.height, FramePixelFormat::Bgra);
            }

            let req_w = if target_width == 0 {
                self.width & !1
            } else {
                target_width & !1
            };
            let req_h = if target_height == 0 {
                self.height & !1
            } else {
                target_height & !1
            };
            let Some(nv12_bytes) = nv12_len(req_w, req_h).filter(|&len| len <= isize::MAX as usize)
            else {
                warn!(
                    target_width,
                    target_height,
                    "请求的目标输出尺寸无法满足 NV12 偶数约束，保持 BGRA 输出"
                );
                if self.nv12_converter.take().is_some() {
                    if let Ok(bgra_bytes) = dxgi_frame_len(self.width, self.height) {
                        self.last_frame = vec![0u8; bgra_bytes];
                    }
                    self.cursor_frame.clear();
                    self.has_frame = false;
                }
                return (self.width, self.height, FramePixelFormat::Bgra);
            };

            if let Some(existing) = &self.nv12_converter
                && (
                    existing.src_width,
                    existing.src_height,
                    existing.out_width,
                    existing.out_height,
                ) == (self.width, self.height, req_w, req_h)
            {
                return (req_w, req_h, FramePixelFormat::Nv12);
            }

            match GpuNv12Converter::new_with_options(
                &self.device,
                &self.context,
                self.width,
                self.height,
                req_w,
                req_h,
                self.linear_hdr,
            ) {
                Ok(conv) => {
                    self.nv12_converter = Some(conv);
                    self.last_frame = vec![0u8; nv12_bytes];
                    self.cursor_frame.clear();
                    self.has_frame = false;
                    info!(
                        src_w = self.width,
                        src_h = self.height,
                        out_w = req_w,
                        out_h = req_h,
                        "DXGI GPU NV12 转换与缩放管线已启用"
                    );
                    (req_w, req_h, FramePixelFormat::Nv12)
                }
                Err(err) => {
                    warn!(
                        error = %err,
                        src_w = self.width,
                        src_h = self.height,
                        out_w = req_w,
                        out_h = req_h,
                        "初始化 D3D11 VideoProcessor GPU NV12 管线失败，保持 BGRA 输出"
                    );
                    if self.nv12_converter.take().is_some() {
                        if let Ok(bgra_bytes) = dxgi_frame_len(self.width, self.height) {
                            self.last_frame = vec![0u8; bgra_bytes];
                        }
                        self.cursor_frame.clear();
                        self.has_frame = false;
                    }
                    (self.width, self.height, FramePixelFormat::Bgra)
                }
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
        /// 在复用的 DIB 中捕获桌面并按需绘制光标。GDI 复制失败时返回错误。
        fn capture_frame_ref(
            &mut self,
            embed_cursor: bool,
            _wait_timeout_ms: u32,
        ) -> Result<CapturedFrameRef<'_>, String> {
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
                if embed_cursor {
                    draw_cursor_on_dc(self.dib.dc, self.left, self.top);
                }
                if !GdiFlush().as_bool() {
                    return Err("GDI 刷新采集位图失败".to_string());
                }
            }
            Ok(CapturedFrameRef::Frame {
                width: self.width,
                height: self.height,
                bgra: self.dib.pixels(),
            })
        }
        fn repeat_last_frame_ref(
            &mut self,
            _embed_cursor: bool,
        ) -> Result<Option<FramePixels<'_>>, String> {
            Ok(Some((self.width, self.height, self.dib.pixels())))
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
    fn cursor_normalizes_negative_offsets_and_clamps() {
        let mut m = enumerate_monitors(true).remove(0);
        m.left = -1920;
        m.top = -100;
        m.width = 101;
        m.height = 51;
        assert_eq!(normalize_cursor_position(-1870, -75, &m), (0.5, 0.5));
        assert_eq!(normalize_cursor_position(-1820, -50, &m), (1.0, 1.0));
        assert_eq!(
            normalize_cursor_position(i32::MIN, i32::MAX, &m),
            (0.0, 1.0)
        );
        m.width = 1;
        m.height = 1;
        assert_eq!(normalize_cursor_position(m.left, m.top, &m), (0.0, 0.0));
    }

    #[test]
    fn synthetic_repeats_borrowed_buffer_without_advancing() {
        let mut source: Box<dyn FrameSource> = Box::new(SyntheticCapturer::new(320, 240));
        let CapturedFrameRef::Frame {
            width,
            height,
            bgra,
        } = source.capture_frame_ref(false, 8).unwrap()
        else {
            panic!()
        };
        assert_eq!((width, height, bgra.len()), (320, 240, 320 * 240 * 4));
        let ptr = bgra.as_ptr();
        let original = bgra.to_vec();
        let (w, h, again) = source.repeat_last_frame_ref(false).unwrap().unwrap();
        assert_eq!((w, h, again.as_ptr()), (320, 240, ptr));
        assert_eq!(again, original);
        assert_ne!(source.capture_frame().unwrap().bgra, original);
    }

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

    #[test]
    fn nv12_len_validates_even_positive_dimensions_and_overflow() {
        assert_eq!(nv12_len(0, 0), None);
        assert_eq!(nv12_len(0, 2), None);
        assert_eq!(nv12_len(2, 0), None);
        assert_eq!(nv12_len(1, 2), None);
        assert_eq!(nv12_len(2, 1), None);
        assert_eq!(nv12_len(3, 2), None);
        assert_eq!(nv12_len(2, 3), None);
        assert_eq!(nv12_len(2, 2), Some(6));
        assert_eq!(nv12_len(4, 4), Some(24));
        assert_eq!(nv12_len(1920, 1080), Some(1920 * 1080 * 3 / 2));
        assert_eq!(nv12_len(u32::MAX & !1, u32::MAX & !1), None);
    }

    #[test]
    fn validate_nv12_copy_bounds_checks_even_dims_pitch_and_capacity() {
        assert_eq!(validate_nv12_copy_bounds(4, 4, 2, 12), Ok(4));
        assert_eq!(validate_nv12_copy_bounds(16, 4, 2, 12), Ok(4));
        assert_eq!(validate_nv12_copy_bounds(16, 4, 2, 20), Ok(4));
        assert!(validate_nv12_copy_bounds(3, 4, 2, 12).is_err());
        assert!(validate_nv12_copy_bounds(4, 4, 2, 11).is_err());
        assert!(validate_nv12_copy_bounds(4, 3, 2, 12).is_err());
        assert!(validate_nv12_copy_bounds(4, 4, 3, 24).is_err());
        assert!(validate_nv12_copy_bounds(4, 0, 2, 12).is_err());
        assert!(validate_nv12_copy_bounds(usize::MAX, 4, 2, 12).is_err());
    }

    #[test]
    fn copy_nv12_planes_packs_padded_and_tight_surfaces_and_rejects_null() {
        // 4x4 NV12 with row_pitch = 6 (4 Y rows + 2 UV rows = 6 rows * 6 bytes)
        let width = 4u32;
        let height = 4u32;
        let pitch = 6usize;
        let mut src = vec![0xAAu8; pitch * 6];
        for y in 0..4usize {
            for x in 0..4usize {
                src[y * pitch + x] = (y * 10 + x) as u8;
            }
        }
        for uv_y in 0..2usize {
            for x in 0..4usize {
                src[(4 + uv_y) * pitch + x] = (100 + uv_y * 10 + x) as u8;
            }
        }

        let mut dst = vec![0u8; nv12_len(width, height).unwrap()];
        unsafe {
            copy_nv12_planes(src.as_ptr(), pitch, width, height, &mut dst).unwrap();
        }
        assert_eq!(
            &dst[..16],
            &[0, 1, 2, 3, 10, 11, 12, 13, 20, 21, 22, 23, 30, 31, 32, 33]
        );
        assert_eq!(&dst[16..], &[100, 101, 102, 103, 110, 111, 112, 113]);

        // Tightly packed fast path (pitch == width)
        let mut dst_tight = vec![0u8; dst.len()];
        unsafe {
            copy_nv12_planes(dst.as_ptr(), width as usize, width, height, &mut dst_tight).unwrap();
        }
        assert_eq!(dst_tight, dst);

        // Null pointer rejected cleanly
        let err = unsafe { copy_nv12_planes(std::ptr::null(), pitch, width, height, &mut dst) };
        assert!(err.is_err());
    }

    #[test]
    fn blend_cursor_nv12_composites_bt709_y_and_uv_and_clips_bounds() {
        // 4x4 BT.709 black background: Y=16, U=128, V=128
        let mut frame = vec![16u8; 16];
        frame.extend_from_slice(&[128u8; 8]);

        // 2x2 opaque pure green cursor (B=0, G=255, R=0, A=255) at (0, 0)
        let green = [0u8, 255, 0, 255];
        let cursor = [green, green, green, green].concat();
        blend_cursor_nv12(&mut frame, 4, 4, &cursor, 2, 2, 0, 0);

        let (exp_y, exp_u, exp_v) = bgra_to_bt709_yuv(0, 255, 0);
        assert_eq!((exp_y, exp_u, exp_v), (172, 41, 26));
        // Top-left 2x2 Y updated, remaining Y untouched
        assert_eq!(frame[0], exp_y);
        assert_eq!(frame[1], exp_y);
        assert_eq!(frame[4], exp_y);
        assert_eq!(frame[5], exp_y);
        assert_eq!(frame[2], 16);
        assert_eq!(frame[15], 16);
        // Top-left UV cell updated, other 3 UV cells untouched
        assert_eq!((frame[16], frame[17]), (exp_u, exp_v));
        assert_eq!((frame[18], frame[19]), (128, 128));
        assert_eq!((frame[20], frame[21]), (128, 128));
        assert_eq!((frame[22], frame[23]), (128, 128));

        // Clipped partial semi-transparent pure white pixel at bottom-right (3, 3)
        let white_half = [255u8, 255, 255, 128];
        let clipped_cursor = [white_half, [0, 0, 0, 0], [0, 0, 0, 0], [0, 0, 0, 0]].concat();
        blend_cursor_nv12(&mut frame, 4, 4, &clipped_cursor, 2, 2, 3, 3);
        let (white_y, _, _) = bgra_to_bt709_yuv(255, 255, 255);
        assert_eq!(white_y, 235);
        let expected_blend_y = ((u16::from(white_y) * 128 + 16 * 127 + 127) / 255) as u8;
        assert_eq!(frame[15], expected_blend_y);

        // Off-screen and invalid buffer lengths are safely ignored
        let snapshot = frame.clone();
        blend_cursor_nv12(&mut frame, 4, 4, &cursor, 2, 2, i32::MIN, i32::MAX);
        blend_cursor_nv12(&mut frame, 4, 4, &cursor, 2, 2, 10, 10);
        blend_cursor_nv12(&mut frame, 4, 4, &cursor[..4], 2, 2, 0, 0);
        blend_cursor_nv12(&mut frame, 3, 4, &cursor, 2, 2, 0, 0);
        assert_eq!(frame, snapshot);
    }

    #[test]
    fn apply_cursor_xor_nv12_inverts_luma_and_chroma_without_double_flip() {
        // 2x2 BT.709 pure white frame (Y=235, U=128, V=128)
        let mut frame = vec![235, 235, 235, 235, 128, 128];
        // Pure monochrome XOR invert on all 4 pixels: black-bg draws white, white-bg draws black
        let black = [[255u8, 255, 255, 255]; 4].concat();
        let white = [[0u8, 0, 0, 255]; 4].concat();
        apply_cursor_xor_nv12(&mut frame, 2, 2, &black, &white, 2, 2, 0, 0);
        assert_eq!(&frame[..4], &[16, 16, 16, 16]);
        assert!((frame[4] as i32 - 128).abs() <= 1);
        assert!((frame[5] as i32 - 128).abs() <= 1);

        // Apply again -> recovers white (proves round-trip invert without double-flip inside one call)
        apply_cursor_xor_nv12(&mut frame, 2, 2, &black, &white, 2, 2, 0, 0);
        assert_eq!(&frame[..4], &[235, 235, 235, 235]);
    }

    #[test]
    fn scale_cursor_dimensions_matches_nv12_downscale_ratio() {
        // 1:1 保持原生尺寸
        assert_eq!(scale_cursor_dimensions(48, 48, 2560, 1440, 2560, 1440), (48, 48));
        // 2.5K 150% DPI 光标降采样到 720p -> 等比缩小 2 倍
        assert_eq!(scale_cursor_dimensions(48, 48, 2560, 1440, 1280, 720), (24, 24));
        // 4K 200% DPI 光标降采样到 720p -> 等比缩小 3 倍
        assert_eq!(scale_cursor_dimensions(64, 64, 3840, 2160, 1280, 720), (21, 21));
        // 极端缩小时仍保证至少 1x1 且不超出输出画幅
        assert_eq!(scale_cursor_dimensions(32, 32, 3840, 2160, 16, 16), (1, 1));
    }

    #[test]
    fn cursor_sprite_cache_key_invalidates_on_handle_or_size_change() {
        let mut cache = CursorSpriteCache::default();
        let arrow_32 = CursorSpriteCacheKey {
            icon_handle: 0x1001,
            width: 32,
            height: 32,
        };
        assert_eq!(cache.get(arrow_32), None);

        cache.store(arrow_32, false);
        assert_eq!(cache.get(arrow_32), Some(false));

        // 句柄变化触发失效（例如箭头切到文本 I-Beam XOR 光标）
        let ibeam_32 = CursorSpriteCacheKey {
            icon_handle: 0x2002,
            width: 32,
            height: 32,
        };
        assert_eq!(cache.get(ibeam_32), None);
        cache.store(ibeam_32, true);
        assert_eq!(cache.get(ibeam_32), Some(true));
        assert_eq!(cache.get(arrow_32), None);

        // 宽度或高度变化触发失效（例如缩屏目标分辨率切换）
        let ibeam_24w = CursorSpriteCacheKey {
            icon_handle: 0x2002,
            width: 24,
            height: 32,
        };
        let ibeam_24h = CursorSpriteCacheKey {
            icon_handle: 0x2002,
            width: 32,
            height: 24,
        };
        assert_eq!(cache.get(ibeam_24w), None);
        assert_eq!(cache.get(ibeam_24h), None);

        // 主动失效（模拟 DIB 重建或绘制中途失败）清空缓存
        cache.invalidate();
        assert_eq!(cache.get(ibeam_32), None);
    }

    #[test]
    fn frame_source_defaults_remain_bgra_on_synthetic_capturer() {
        let mut cap = SyntheticCapturer::new(640, 360);
        assert_eq!(cap.pixel_format(), FramePixelFormat::Bgra);
        assert_eq!(
            cap.configure_output(320, 180, true),
            (640, 360, FramePixelFormat::Bgra)
        );
    }

    #[cfg(windows)]
    #[test]
    fn gpu_nv12_converter_converts_solid_bgra_texture_on_d3d11() {
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;

        let Ok((device, context)) =
            win_capture::create_d3d11_device(None, D3D_DRIVER_TYPE_HARDWARE)
        else {
            return;
        };
        let Ok(converter) =
            win_capture::GpuNv12Converter::new(&device, &context, 64, 64, 32, 32)
        else {
            return;
        };

        let cases = [
            // (name, BGRA pixel, expected BT.709 limited-range Y, U, V)
            ("green", [0u8, 255, 0, 255], 173u8, 42u8, 26u8),
            ("blue", [255u8, 0, 0, 255], 32u8, 240u8, 118u8),
            ("white", [255u8, 255, 255, 255], 235u8, 128u8, 128u8),
        ];

        for (name, pixel, exp_y, exp_u, exp_v) in cases {
            let mut src_bgra = Vec::with_capacity(64 * 64 * 4);
            for _ in 0..(64 * 64) {
                src_bgra.extend_from_slice(&pixel);
            }
            let src_tex =
                win_capture::create_bgra_texture_from_slice(&device, 64, 64, &src_bgra)
                    .expect("create solid BGRA D3D11 texture");
            let mut nv12 = vec![0u8; nv12_len(32, 32).unwrap()];
            converter
                .convert_to_nv12(&context, &src_tex, &mut nv12)
                .expect("GPU VideoProcessor BGRA -> NV12");

            let y_plane = &nv12[..32 * 32];
            let uv_plane = &nv12[32 * 32..];
            let sample_y = y_plane[16 * 32 + 16];
            let sample_u = uv_plane[8 * 32 + 16];
            let sample_v = uv_plane[8 * 32 + 17];
            assert!(
                sample_y.abs_diff(exp_y) <= 4,
                "{name}: Y={sample_y}, expected {exp_y}±4"
            );
            assert!(
                sample_u.abs_diff(exp_u) <= 4,
                "{name}: U={sample_u}, expected {exp_u}±4"
            );
            assert!(
                sample_v.abs_diff(exp_v) <= 4,
                "{name}: V={sample_v}, expected {exp_v}±4"
            );
        }
    }

    #[test]
    fn linear_to_srgb_lut_matches_srgb_transfer_function() {
        assert_eq!(super::linear_to_srgb_byte(0), 0);
        assert_eq!(super::linear_to_srgb_byte(255), 255);
        let mid = super::linear_to_srgb_byte(55);
        assert!((127..=129).contains(&mid), "55 linear -> {mid}");
        let mut px = vec![55, 55, 55, 77, 0, 0, 0, 1, 255, 255, 255, 200];
        super::apply_linear_to_srgb_bgra(&mut px);
        assert_eq!(&px[0..3], &[mid, mid, mid]);
        assert_eq!(px[3], 77);
        assert_eq!(&px[4..8], &[0, 0, 0, 1]);
        assert_eq!(&px[8..12], &[255, 255, 255, 200]);
    }

    #[cfg(windows)]
    #[test]
    fn gpu_srgb_encode_pass_converts_linear_bgra_to_srgb_nv12() {
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;

        let Ok((device, context)) =
            win_capture::create_d3d11_device(None, D3D_DRIVER_TYPE_HARDWARE)
        else {
            return;
        };
        let Ok(converter) = win_capture::GpuNv12Converter::new_with_options(
            &device, &context, 64, 64, 32, 32, true,
        ) else {
            return;
        };
        let mut src_bgra = Vec::with_capacity(64 * 64 * 4);
        for _ in 0..(64 * 64) {
            src_bgra.extend_from_slice(&[55, 55, 55, 255]);
        }
        let src_tex =
            win_capture::create_bgra_texture_from_slice(&device, 64, 64, &src_bgra).unwrap();
        let mut nv12 = vec![0u8; nv12_len(32, 32).unwrap()];
        converter
            .convert_to_nv12_with_input(&context, &src_tex, true, &mut nv12)
            .expect("HDR linear -> sRGB -> NV12");
        let sample_y = nv12[16 * 32 + 16];
        assert!(sample_y.abs_diff(126) <= 4, "Y={sample_y}, expected 126±4");

        let mut black = Vec::with_capacity(64 * 64 * 4);
        for _ in 0..(64 * 64) {
            black.extend_from_slice(&[0, 0, 0, 255]);
        }
        let black_tex =
            win_capture::create_bgra_texture_from_slice(&device, 64, 64, &black).unwrap();
        converter
            .convert_to_nv12_with_input(&context, &black_tex, true, &mut nv12)
            .unwrap();
        let black_y = nv12[16 * 32 + 16];
        assert!(black_y.abs_diff(16) <= 4, "black Y={black_y}, expected 16±4");
    }
}
