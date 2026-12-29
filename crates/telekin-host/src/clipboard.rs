//! Windows 双向富剪贴板同步模块。
//!
//! 职责：
//! - 通过 Win32 `CF_UNICODETEXT`、注册格式 `"HTML Format"`（CF_HTML）、`"PNG"` 与标准 `CF_DIB` 读写系统剪贴板；
//! - 提供纯 Rust CF_HTML 编解码以及 `CF_DIB` / `CF_DIBV5` 与标准 PNG 的双向无损转换；
//! - 借助 `GetClipboardSequenceNumber()` 轻量轮询变化，仅在序号变化时读取内容；
//! - 使用 `sha2` 计算带长度前缀的内容摘要，结合系统剪贴板序号抑制远程写入回环。
//!
//! 仅桥接剪贴板载荷和本地变更序号，WebRTC 会话与桌面控制器负责传输与轮询节拍。

use std::fmt::Write as _;
use std::io::Cursor;
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};
use telekin_protocol::{MAX_CLIPBOARD_HTML_BYTES, MAX_CLIPBOARD_IMAGE_BASE64_BYTES};

/// 单次剪贴板文本同步最大字节数（限制 256 KiB，防止误复制巨型文本阻塞 DataChannel）。
pub const MAX_CLIPBOARD_BYTES: usize = 256 * 1024;

/// 剪贴板图片宽高上限（像素），防御恶意畸形 DIB / PNG 引发超大内存分配。
const MAX_CLIPBOARD_IMAGE_DIM: u32 = 4096;

/// Win32 DIB 未压缩 RGB 常量 (`BI_RGB`)。
const BI_RGB: u32 = 0;

/// Win32 DIB 位掩码常量 (`BI_BITFIELDS`)。
const BI_BITFIELDS: u32 = 3;

const CF_HTML_PREFIX: &str = "<html><body><!--StartFragment-->";
const CF_HTML_SUFFIX: &str = "<!--EndFragment--></body></html>";
const CF_HTML_START_MARKER: &[u8] = b"<!--StartFragment-->";
const CF_HTML_END_MARKER: &[u8] = b"<!--EndFragment-->";
const CF_HTML_HEADER_LEN: usize =
    "Version:0.9\r\nStartHTML:0000000000\r\nEndHTML:0000000000\r\nStartFragment:0000000000\r\nEndFragment:0000000000\r\n"
        .len();

/// 富剪贴板同步载荷（支持纯文本、HTML 片段与 PNG 图片 Base64）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClipboardPayload {
    pub text: String,
    pub html: Option<String>,
    pub image_png_base64: Option<String>,
}

impl ClipboardPayload {
    /// 当纯文本、HTML 富文本和 PNG 图片均为空时返回 `true`。
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
            && self.html.as_deref().is_none_or(str::is_empty)
            && self.image_png_base64.as_deref().is_none_or(str::is_empty)
    }

    /// 规范化可选字段：将 `Some("")` 折叠为 `None`，避免写入空格式或产生无意义哈希差异。
    fn normalized(&self) -> Self {
        Self {
            text: self.text.clone(),
            html: self.html.as_ref().filter(|s| !s.is_empty()).cloned(),
            image_png_base64: self
                .image_png_base64
                .as_ref()
                .filter(|s| !s.is_empty())
                .cloned(),
        }
    }
}

/// 计算剪贴板文本内容摘要，用于防回环去重。
pub fn hash_clipboard_text(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    hex::encode(hasher.finalize())
}

/// 计算富剪贴板载荷的确定性 SHA-256 摘要，采用字段标签与长度前缀分帧杜绝跨字段碰撞。
pub fn hash_clipboard_payload(payload: &ClipboardPayload) -> String {
    let mut hasher = Sha256::new();
    let mut feed_field = |tag: u8, bytes: Option<&[u8]>| {
        hasher.update([tag]);
        match bytes {
            Some(data) => {
                hasher.update([1u8]);
                hasher.update((data.len() as u64).to_le_bytes());
                hasher.update(data);
            }
            None => {
                hasher.update([0u8]);
            }
        }
    };
    feed_field(b'T', Some(payload.text.as_bytes()));
    feed_field(b'H', payload.html.as_deref().map(str::as_bytes));
    feed_field(b'I', payload.image_png_base64.as_deref().map(str::as_bytes));
    hex::encode(hasher.finalize())
}

/// 将 HTML 片段封装为符合 Windows `HTML Format` (CF_HTML 0.9) 规范的 UTF-8 字节流。
///
/// 头部四个偏移均采用 10 位十进制补零的精确 UTF-8 字节偏移。
pub fn encode_cf_html(html_fragment: &str) -> Vec<u8> {
    let start_html = CF_HTML_HEADER_LEN;
    let start_fragment = start_html + CF_HTML_PREFIX.len();
    let end_fragment = start_fragment + html_fragment.len();
    let end_html = end_fragment + CF_HTML_SUFFIX.len();

    let mut out = String::with_capacity(end_html);
    let _ = write!(
        out,
        "Version:0.9\r\nStartHTML:{start_html:010}\r\nEndHTML:{end_html:010}\r\nStartFragment:{start_fragment:010}\r\nEndFragment:{end_fragment:010}\r\n{CF_HTML_PREFIX}{html_fragment}{CF_HTML_SUFFIX}"
    );
    debug_assert_eq!(out.len(), end_html);
    out.into_bytes()
}

/// 从 Windows `HTML Format` (CF_HTML) 原始字节中提取 UTF-8 HTML 片段，受 `MAX_CLIPBOARD_HTML_BYTES` 约束。
///
/// 优先使用 `StartFragment` / `EndFragment` 字节偏移，其次回退到
/// `<!--StartFragment-->...<!--EndFragment-->` 标记或 `StartHTML` / `EndHTML` 范围。
pub fn decode_cf_html(raw: &[u8]) -> Option<String> {
    let raw = raw
        .iter()
        .position(|&b| b == 0)
        .map_or(raw, |nul_pos| &raw[..nul_pos]);
    if raw.is_empty() {
        return None;
    }

    let mut start_html: Option<usize> = None;
    let mut end_html: Option<usize> = None;
    let mut start_fragment: Option<usize> = None;
    let mut end_fragment: Option<usize> = None;

    let header_scan_limit = raw.len().min(4096);
    for line_bytes in raw[..header_scan_limit].split(|&b| b == b'\n') {
        let line_bytes = line_bytes.strip_suffix(b"\r").unwrap_or(line_bytes);
        if line_bytes.first() == Some(&b'<') {
            break;
        }
        let Ok(line) = std::str::from_utf8(line_bytes) else {
            continue;
        };
        let Some((key, val)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let Ok(offset) = val.trim().parse::<usize>() else {
            continue;
        };
        if key.eq_ignore_ascii_case("StartHTML") {
            start_html = Some(offset);
        } else if key.eq_ignore_ascii_case("EndHTML") {
            end_html = Some(offset);
        } else if key.eq_ignore_ascii_case("StartFragment") {
            start_fragment = Some(offset);
        } else if key.eq_ignore_ascii_case("EndFragment") {
            end_fragment = Some(offset);
        }
    }

    let try_slice = |start: usize, end: usize| -> Option<String> {
        if start > end || end > raw.len() {
            return None;
        }
        let slice = &raw[start..end];
        if slice.len() > MAX_CLIPBOARD_HTML_BYTES {
            return None;
        }
        std::str::from_utf8(slice).ok().map(str::to_string)
    };

    if let (Some(s), Some(e)) = (start_fragment, end_fragment)
        && s < e
        && let Some(fragment) = try_slice(s, e)
    {
        return Some(fragment);
    }

    if let Some(marker_start) = find_subslice(raw, CF_HTML_START_MARKER) {
        let frag_start = marker_start + CF_HTML_START_MARKER.len();
        if let Some(rel_end) = find_subslice(&raw[frag_start..], CF_HTML_END_MARKER)
            && let Some(fragment) = try_slice(frag_start, frag_start + rel_end)
        {
            return Some(fragment);
        }
    }

    if let (Some(s), Some(e)) = (start_html, end_html)
        && s < e
        && let Some(html) = try_slice(s, e)
    {
        return Some(html);
    }

    None
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn read_u16_le(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn read_u32_le(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn read_i32_le(bytes: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn extract_masked_channel(word: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let max_val = mask >> shift;
    if max_val == 0 {
        return 0;
    }
    let raw = (word & mask) >> shift;
    if max_val == 255 {
        raw as u8
    } else {
        ((u64::from(raw) * 255 + u64::from(max_val) / 2) / u64::from(max_val)) as u8
    }
}

/// 将 Windows `CF_DIB` / `CF_DIBV5`（24-bit BGR 或 32-bit BGRA，支持自底向上/自顶向下及 `BI_RGB`/`BI_BITFIELDS`）
/// 解码并编码为标准 PNG 字节流。
pub fn dib_to_png(dib_bytes: &[u8]) -> Result<Vec<u8>, String> {
    if dib_bytes.len() < 40 {
        return Err("DIB 数据长度不足 40 字节".to_string());
    }

    let header_size = read_u32_le(dib_bytes, 0) as usize;
    if header_size < 40 || header_size > dib_bytes.len() {
        return Err(format!("无效的 DIB 头部大小: {header_size}"));
    }

    let raw_width = read_i32_le(dib_bytes, 4);
    let raw_height = read_i32_le(dib_bytes, 8);
    if raw_width <= 0 || raw_height == 0 || raw_height == i32::MIN {
        return Err(format!("无效的 DIB 尺寸: {raw_width}x{raw_height}"));
    }
    let width = raw_width as u32;
    let top_down = raw_height < 0;
    let height = raw_height.unsigned_abs();
    if width > MAX_CLIPBOARD_IMAGE_DIM || height > MAX_CLIPBOARD_IMAGE_DIM {
        return Err(format!(
            "DIB 尺寸 {width}x{height} 超过允许上限 {MAX_CLIPBOARD_IMAGE_DIM}x{MAX_CLIPBOARD_IMAGE_DIM}"
        ));
    }

    let planes = read_u16_le(dib_bytes, 12);
    if planes != 1 {
        return Err(format!("不支持的 DIB 色彩平面数: {planes}"));
    }

    let bit_count = read_u16_le(dib_bytes, 14);
    let compression = read_u32_le(dib_bytes, 16);
    let clr_used = read_u32_le(dib_bytes, 32) as usize;
    let palette_bytes = clr_used
        .checked_mul(4)
        .ok_or_else(|| "DIB 调色板字节数溢出".to_string())?;

    let (pixel_offset, bitfields) = match (compression, bit_count) {
        (BI_RGB, 24 | 32) => {
            let offset = header_size
                .checked_add(palette_bytes)
                .ok_or_else(|| "DIB 像素偏移溢出".to_string())?;
            (offset, None)
        }
        (BI_BITFIELDS, 32) => {
            let (masks_base, base_pixel_offset, has_alpha_mask) = if header_size == 40 {
                if dib_bytes.len() < 52 {
                    return Err("DIB BI_BITFIELDS 缺少 12 字节通道掩码".to_string());
                }
                (40usize, 52usize, false)
            } else if header_size >= 52 {
                (40usize, header_size, header_size >= 56)
            } else {
                return Err(format!("无效的 BI_BITFIELDS DIB 头部大小: {header_size}"));
            };
            let r_mask = read_u32_le(dib_bytes, masks_base);
            let g_mask = read_u32_le(dib_bytes, masks_base + 4);
            let b_mask = read_u32_le(dib_bytes, masks_base + 8);
            let a_mask = if has_alpha_mask {
                read_u32_le(dib_bytes, masks_base + 12)
            } else {
                0
            };
            if r_mask == 0 || g_mask == 0 || b_mask == 0 {
                return Err("DIB BI_BITFIELDS 通道掩码无效".to_string());
            }
            let offset = base_pixel_offset
                .checked_add(palette_bytes)
                .ok_or_else(|| "DIB 像素偏移溢出".to_string())?;
            (offset, Some((r_mask, g_mask, b_mask, a_mask)))
        }
        _ => {
            return Err(format!(
                "不支持的 DIB 像素格式: bit_count={bit_count}, compression={compression}"
            ));
        }
    };

    let bytes_per_pixel = (bit_count / 8) as usize;
    let row_stride = (width as usize)
        .checked_mul(bytes_per_pixel)
        .and_then(|n| n.checked_add(3))
        .map(|n| n & !3)
        .ok_or_else(|| "DIB 行步长计算溢出".to_string())?;
    let pixel_data_len = row_stride
        .checked_mul(height as usize)
        .ok_or_else(|| "DIB 像素区大小溢出".to_string())?;
    let total_required = pixel_offset
        .checked_add(pixel_data_len)
        .ok_or_else(|| "DIB 总长度溢出".to_string())?;
    if dib_bytes.len() < total_required {
        return Err(format!(
            "DIB 数据被截断：需要 {total_required} 字节，实际 {} 字节",
            dib_bytes.len()
        ));
    }

    let pixel_data = &dib_bytes[pixel_offset..total_required];
    let w_usize = width as usize;
    let h_usize = height as usize;

    let (color_type, encoded_pixels) = if bit_count == 24 {
        let mut rgb = Vec::with_capacity(w_usize * h_usize * 3);
        for y in 0..h_usize {
            let src_y = if top_down { y } else { h_usize - 1 - y };
            let row = &pixel_data[src_y * row_stride..][..w_usize * 3];
            for px in row.as_chunks::<3>().0 {
                rgb.extend_from_slice(&[px[2], px[1], px[0]]);
            }
        }
        (png::ColorType::Rgb, rgb)
    } else {
        let mut rgba = Vec::with_capacity(w_usize * h_usize * 4);
        let mut has_nonzero_alpha = false;
        let alpha_channel_present = bitfields.is_none_or(|(_, _, _, a_mask)| a_mask != 0);

        for y in 0..h_usize {
            let src_y = if top_down { y } else { h_usize - 1 - y };
            let row = &pixel_data[src_y * row_stride..][..w_usize * 4];
            if let Some((r_mask, g_mask, b_mask, a_mask)) = bitfields {
                for px in row.as_chunks::<4>().0 {
                    let word = u32::from_le_bytes([px[0], px[1], px[2], px[3]]);
                    let r = extract_masked_channel(word, r_mask);
                    let g = extract_masked_channel(word, g_mask);
                    let b = extract_masked_channel(word, b_mask);
                    let a = if a_mask != 0 {
                        let alpha = extract_masked_channel(word, a_mask);
                        if alpha != 0 {
                            has_nonzero_alpha = true;
                        }
                        alpha
                    } else {
                        255
                    };
                    rgba.extend_from_slice(&[r, g, b, a]);
                }
            } else {
                for px in row.as_chunks::<4>().0 {
                    if px[3] != 0 {
                        has_nonzero_alpha = true;
                    }
                    rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
                }
            }
        }

        // Win32 GDI 32 位 BGRX 截屏常将第 4 字节全部置 0；全零时恢复为不透明避免贴出全透明图。
        if alpha_channel_present && !has_nonzero_alpha {
            for px in rgba.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
        }
        (png::ColorType::Rgba, rgba)
    };

    let mut png_out = Vec::new();
    let mut encoder = png::Encoder::new(&mut png_out, width, height);
    encoder.set_color(color_type);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|e| format!("写入剪贴板 PNG 文件头失败: {e}"))?;
    writer
        .write_image_data(&encoded_pixels)
        .map_err(|e| format!("写入剪贴板 PNG 像素数据失败: {e}"))?;
    writer
        .finish()
        .map_err(|e| format!("完成剪贴板 PNG 编码失败: {e}"))?;
    Ok(png_out)
}

/// 将标准 PNG 字节流解码为兼容全系 Windows 应用的标准 32-bit 自底向上 `CF_DIB`（`BITMAPINFOHEADER` + BGRA 行）。
pub fn png_to_dib(png_bytes: &[u8]) -> Result<Vec<u8>, String> {
    if png_bytes.is_empty() {
        return Err("PNG 数据为空".to_string());
    }

    let limits = png::Limits {
        bytes: 64 * 1024 * 1024,
    };
    let mut decoder = png::Decoder::new_with_limits(Cursor::new(png_bytes), limits);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("解析 PNG 文件头失败: {e}"))?;

    let info = reader.info();
    if info.width == 0
        || info.height == 0
        || info.width > MAX_CLIPBOARD_IMAGE_DIM
        || info.height > MAX_CLIPBOARD_IMAGE_DIM
    {
        return Err(format!(
            "PNG 尺寸 {}x{} 超出允许范围（1..={MAX_CLIPBOARD_IMAGE_DIM}）",
            info.width, info.height
        ));
    }

    let mut decoded = vec![0u8; reader.output_buffer_size()];
    let out_info = reader
        .next_frame(&mut decoded)
        .map_err(|e| format!("解码 PNG 像素数据失败: {e}"))?;

    let width = out_info.width;
    let height = out_info.height;
    if width == 0
        || height == 0
        || width > MAX_CLIPBOARD_IMAGE_DIM
        || height > MAX_CLIPBOARD_IMAGE_DIM
    {
        return Err(format!("PNG 帧尺寸 {width}x{height} 无效"));
    }
    if out_info.bit_depth != png::BitDepth::Eight {
        return Err(format!("不支持的 PNG 解码位深: {:?}", out_info.bit_depth));
    }

    let src = &decoded[..out_info.buffer_size()];
    let w_usize = width as usize;
    let h_usize = height as usize;
    let line_size = out_info.line_size;
    let required_src = line_size
        .checked_mul(h_usize)
        .ok_or_else(|| "PNG 缓冲区大小溢出".to_string())?;
    if src.len() < required_src {
        return Err("PNG 解码输出长度不足".to_string());
    }

    let row_bytes = w_usize
        .checked_mul(4)
        .ok_or_else(|| "DIB 行字节数溢出".to_string())?;
    let image_size = row_bytes
        .checked_mul(h_usize)
        .ok_or_else(|| "DIB 像素区大小溢出".to_string())?;
    let image_size_u32 =
        u32::try_from(image_size).map_err(|_| "DIB 图像字节数超出 u32 范围".to_string())?;

    let mut dib = Vec::with_capacity(40 + image_size);
    dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
    dib.extend_from_slice(&(width as i32).to_le_bytes()); // biWidth
    dib.extend_from_slice(&(height as i32).to_le_bytes()); // biHeight (>0 自底向上)
    dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    dib.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    dib.extend_from_slice(&BI_RGB.to_le_bytes()); // biCompression
    dib.extend_from_slice(&image_size_u32.to_le_bytes()); // biSizeImage
    dib.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
    dib.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant

    for y in (0..h_usize).rev() {
        let row = &src[y * line_size..][..line_size];
        match out_info.color_type {
            png::ColorType::Rgba => {
                if row.len() < w_usize * 4 {
                    return Err("PNG RGBA 行长度不足".to_string());
                }
                for px in row[..w_usize * 4].as_chunks::<4>().0 {
                    dib.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
                }
            }
            png::ColorType::Rgb => {
                if row.len() < w_usize * 3 {
                    return Err("PNG RGB 行长度不足".to_string());
                }
                for px in row[..w_usize * 3].as_chunks::<3>().0 {
                    dib.extend_from_slice(&[px[2], px[1], px[0], 255]);
                }
            }
            png::ColorType::GrayscaleAlpha => {
                if row.len() < w_usize * 2 {
                    return Err("PNG 灰度透明行长度不足".to_string());
                }
                for px in row[..w_usize * 2].as_chunks::<2>().0 {
                    dib.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
                }
            }
            png::ColorType::Grayscale => {
                if row.len() < w_usize {
                    return Err("PNG 灰度行长度不足".to_string());
                }
                for &v in &row[..w_usize] {
                    dib.extend_from_slice(&[v, v, v, 255]);
                }
            }
            other => {
                return Err(format!("不支持的 PNG 色彩类型: {other:?}"));
            }
        }
    }

    Ok(dib)
}

/// 剪贴板双向状态协调器（线程安全，供接收远端写入与本地轮询任务共享）。
#[derive(Clone)]
pub struct ClipboardBridge {
    enabled: bool,
    io_lock: Arc<Mutex<()>>,
    state: Arc<Mutex<ClipboardSyncState>>,
}

/// 跟踪最近处理的内容摘要和系统序号，并维护独立的本地出站序号。
struct ClipboardSyncState {
    last_hash: Option<String>,
    last_text_hash: Option<String>,
    last_seq_num: u32,
    outbound_seq: u64,
}

impl ClipboardBridge {
    /// 创建剪贴板桥接器并记录当前系统剪贴板序号与内容摘要，避免建连瞬间误推送历史剪贴板。
    pub fn new(enabled: bool) -> Self {
        let initial_seq = if enabled {
            platform::sequence_number()
        } else {
            0
        };
        let initial_payload = if enabled {
            platform::read_payload().ok().flatten()
        } else {
            None
        };
        let initial_hash = initial_payload
            .as_ref()
            .filter(|p| !p.is_empty())
            .map(hash_clipboard_payload);
        let initial_text_hash = initial_payload
            .as_ref()
            .filter(|p| !p.text.is_empty())
            .map(|p| hash_clipboard_text(&p.text));
        Self {
            enabled,
            io_lock: Arc::new(Mutex::new(())),
            state: Arc::new(Mutex::new(ClipboardSyncState {
                last_hash: initial_hash,
                last_text_hash: initial_text_hash,
                last_seq_num: initial_seq,
                outbound_seq: 0,
            })),
        }
    }

    /// 写入远端纯文本并记录摘要和新系统序号，避免本地轮询反向回传。
    /// 禁用、超限或与最近摘要相同时返回 `Ok(false)`，写入成功返回 `Ok(true)`，系统或锁异常返回错误。
    pub fn apply_remote_text(&self, text: &str) -> Result<bool, String> {
        if !self.enabled || text.len() > MAX_CLIPBOARD_BYTES {
            return Ok(false);
        }
        let incoming_text_hash = hash_clipboard_text(text);
        let plain_payload = ClipboardPayload {
            text: text.to_string(),
            html: None,
            image_png_base64: None,
        };
        let incoming_payload_hash = hash_clipboard_payload(&plain_payload);
        let _io = self
            .io_lock
            .lock()
            .map_err(|_| "剪贴板 I/O 锁异常".to_string())?;
        {
            let guard = self.state.lock().map_err(|_| "剪贴板状态锁异常".to_string())?;
            if guard.last_text_hash.as_deref() == Some(incoming_text_hash.as_str())
                && guard.last_hash.as_deref() == Some(incoming_payload_hash.as_str())
            {
                return Ok(false);
            }
        }

        platform::write_text(text)?;

        let mut guard = self.state.lock().map_err(|_| "剪贴板状态锁异常".to_string())?;
        guard.last_hash = Some(incoming_payload_hash);
        guard.last_text_hash = Some(incoming_text_hash);
        guard.last_seq_num = platform::sequence_number();
        Ok(true)
    }

    /// 原子写入远端富剪贴板载荷（纯文本 / HTML / PNG + CF_DIB）并更新摘要与系统序号。
    /// 禁用、空载荷、任一字段超限或与最近摘要相同时返回 `Ok(false)`，写入成功返回 `Ok(true)`。
    pub fn apply_remote_payload(&self, payload: &ClipboardPayload) -> Result<bool, String> {
        self.apply_remote_payload_if(payload, || true)
    }

    /// 在持有剪贴板 I/O 串行锁时先原子校验 `allow()`，通过后再写入远端富剪贴板载荷并更新摘要与系统序号。
    /// 用于在写入系统剪贴板前即时校验人工控制权，消除检查与写入之间的竞态窗口。
    pub fn apply_remote_payload_if<F>(
        &self,
        payload: &ClipboardPayload,
        allow: F,
    ) -> Result<bool, String>
    where
        F: FnOnce() -> bool,
    {
        if !self.enabled {
            return Ok(false);
        }
        let normalized = payload.normalized();
        if normalized.is_empty()
            || normalized.text.len() > MAX_CLIPBOARD_BYTES
            || normalized
                .html
                .as_ref()
                .is_some_and(|h| h.len() > MAX_CLIPBOARD_HTML_BYTES)
            || normalized
                .image_png_base64
                .as_ref()
                .is_some_and(|img| img.len() > MAX_CLIPBOARD_IMAGE_BASE64_BYTES)
        {
            return Ok(false);
        }

        let incoming_hash = hash_clipboard_payload(&normalized);
        let _io = self
            .io_lock
            .lock()
            .map_err(|_| "剪贴板 I/O 锁异常".to_string())?;
        if !allow() {
            return Ok(false);
        }
        {
            let guard = self.state.lock().map_err(|_| "剪贴板状态锁异常".to_string())?;
            if guard.last_hash.as_deref() == Some(incoming_hash.as_str()) {
                return Ok(false);
            }
        }

        platform::write_payload(&normalized)?;

        let mut guard = self.state.lock().map_err(|_| "剪贴板状态锁异常".to_string())?;
        guard.last_hash = Some(incoming_hash);
        guard.last_text_hash =
            (!normalized.text.is_empty()).then(|| hash_clipboard_text(&normalized.text));
        guard.last_seq_num = platform::sequence_number();
        Ok(true)
    }

    /// 系统序号变化时读取纯文本，过滤空文本、超限内容和已知摘要。
    /// 仅对需要发送的新文本递增出站序号并返回 `(seq, text)`。
    pub fn poll_local_change(&self) -> Option<(u64, String)> {
        if !self.enabled {
            return None;
        }
        let _io = self.io_lock.lock().ok()?;
        let current_seq = platform::sequence_number();
        {
            let guard = self.state.lock().ok()?;
            if current_seq == guard.last_seq_num {
                return None;
            }
        }

        let text = match platform::read_text() {
            Ok(Some(t)) if !t.is_empty() && t.len() <= MAX_CLIPBOARD_BYTES => t,
            _ => {
                if let Ok(mut guard) = self.state.lock() {
                    guard.last_seq_num = current_seq;
                }
                return None;
            }
        };

        let text_digest = hash_clipboard_text(&text);
        let payload_digest = hash_clipboard_payload(&ClipboardPayload {
            text: text.clone(),
            html: None,
            image_png_base64: None,
        });
        let mut guard = self.state.lock().ok()?;
        guard.last_seq_num = current_seq;
        if guard.last_text_hash.as_deref() == Some(text_digest.as_str()) {
            return None;
        }
        guard.last_text_hash = Some(text_digest);
        guard.last_hash = Some(payload_digest);
        guard.outbound_seq += 1;
        Some((guard.outbound_seq, text))
    }

    /// 系统序号变化时读取富剪贴板载荷（纯文本 + HTML + PNG/DIB），按大小上限裁剪并去重。
    /// 仅对需要发送的新载荷递增出站序号并返回 `(seq, payload)`。
    pub fn poll_local_payload_change(&self) -> Option<(u64, ClipboardPayload)> {
        if !self.enabled {
            return None;
        }
        let _io = self.io_lock.lock().ok()?;
        let current_seq = platform::sequence_number();
        {
            let guard = self.state.lock().ok()?;
            if current_seq == guard.last_seq_num {
                return None;
            }
        }

        let mut payload = match platform::read_payload() {
            Ok(Some(p)) => p.normalized(),
            _ => {
                if let Ok(mut guard) = self.state.lock() {
                    guard.last_seq_num = current_seq;
                }
                return None;
            }
        };

        if payload.text.len() > MAX_CLIPBOARD_BYTES {
            payload.text.clear();
            payload.html = None;
        }
        if payload
            .html
            .as_ref()
            .is_some_and(|h| h.len() > MAX_CLIPBOARD_HTML_BYTES)
        {
            payload.html = None;
        }
        if payload
            .image_png_base64
            .as_ref()
            .is_some_and(|img| img.len() > MAX_CLIPBOARD_IMAGE_BASE64_BYTES)
        {
            payload.image_png_base64 = None;
        }

        if payload.is_empty() {
            if let Ok(mut guard) = self.state.lock() {
                guard.last_seq_num = current_seq;
            }
            return None;
        }

        let digest = hash_clipboard_payload(&payload);
        let text_digest = (!payload.text.is_empty()).then(|| hash_clipboard_text(&payload.text));
        let mut guard = self.state.lock().ok()?;
        guard.last_seq_num = current_seq;
        if guard.last_hash.as_deref() == Some(digest.as_str()) {
            return None;
        }
        guard.last_hash = Some(digest);
        guard.last_text_hash = text_digest;
        guard.outbound_seq += 1;
        Some((guard.outbound_seq, payload))
    }
}

/// 在已知有效的 UTF-16 范围内查找终止符，缺少终止符时解码整个范围。
#[cfg(any(windows, test))]
fn decode_bounded_utf16_z(units: &[u16]) -> String {
    let end = units
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

#[cfg(windows)]
mod platform {
    use std::ptr::copy_nonoverlapping;
    use std::sync::OnceLock;

    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use telekin_protocol::{MAX_CLIPBOARD_HTML_BYTES, MAX_CLIPBOARD_IMAGE_BASE64_BYTES};
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
        IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::Memory::{
        GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
    };
    use windows::Win32::System::Ole::{CF_DIB, CF_UNICODETEXT};
    use windows::core::PCWSTR;

    use super::{
        ClipboardPayload, MAX_CLIPBOARD_BYTES, decode_bounded_utf16_z, decode_cf_html, dib_to_png,
        encode_cf_html, png_to_dib,
    };

    /// Win32 `CF_UNICODETEXT` 标准剪贴板格式常量 (13)。
    const CF_UNICODETEXT_FMT: u32 = CF_UNICODETEXT.0 as u32;

    /// Win32 `CF_DIB` 标准剪贴板格式常量 (8)。
    const CF_DIB_FMT: u32 = CF_DIB.0 as u32;

    /// 允许读取的未压缩 `CF_DIB` 上限（覆盖 4096×4096×4 字节 + 头部冗余）。
    const MAX_DIB_READ_BYTES: usize = 64 * 1024 * 1024 + 4096;

    /// PNG 文件魔数，用于校验注册格式 `"PNG"` 的有效性。
    const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

    /// RAII 剪贴板关闭守卫：确保所有退出路径必定调用 `CloseClipboard`。
    struct ClipboardGuard;

    impl ClipboardGuard {
        fn open() -> Result<Self, String> {
            for _ in 0..5 {
                if unsafe { OpenClipboard(HWND::default()).is_ok() } {
                    return Ok(Self);
                }
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
            Err("无法打开 Windows 系统剪贴板（可能正被其他进程占用）".to_string())
        }
    }

    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }

    fn register_clipboard_format(name: &str) -> u32 {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe { RegisterClipboardFormatW(PCWSTR::from_raw(wide.as_ptr())) }
    }

    fn html_format_id() -> u32 {
        static FORMAT: OnceLock<u32> = OnceLock::new();
        *FORMAT.get_or_init(|| register_clipboard_format("HTML Format"))
    }

    fn png_format_id() -> u32 {
        static FORMAT: OnceLock<u32> = OnceLock::new();
        *FORMAT.get_or_init(|| register_clipboard_format("PNG"))
    }

    /// 返回 Win32 剪贴板序号，供轮询检测变化。
    pub fn sequence_number() -> u32 {
        unsafe { GetClipboardSequenceNumber() }
    }

    /// 在已打开剪贴板的前提下读取 `CF_UNICODETEXT`。
    fn read_text_open() -> Option<String> {
        unsafe {
            if IsClipboardFormatAvailable(CF_UNICODETEXT_FMT).is_err() {
                return None;
            }
            let Ok(handle) = GetClipboardData(CF_UNICODETEXT_FMT) else {
                return None;
            };
            if handle.is_invalid() {
                return None;
            }
            let hglobal = HGLOBAL(handle.0);
            let byte_len = GlobalSize(hglobal);
            // 保留读取上限，且只读取句柄内完整的 UTF-16 单元。
            let max_u16 = (byte_len / size_of::<u16>()).min(MAX_CLIPBOARD_BYTES);
            if max_u16 == 0 {
                return None;
            }
            let ptr = GlobalLock(hglobal) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let text = decode_bounded_utf16_z(std::slice::from_raw_parts(ptr, max_u16));
            let _ = GlobalUnlock(hglobal);
            Some(text)
        }
    }

    /// 在已打开剪贴板的前提下读取任意 `HGLOBAL` 格式字节，超出 `max_bytes` 时返回 `None`。
    fn read_format_bytes_open(format: u32, max_bytes: usize) -> Option<Vec<u8>> {
        if format == 0 {
            return None;
        }
        unsafe {
            if IsClipboardFormatAvailable(format).is_err() {
                return None;
            }
            let Ok(handle) = GetClipboardData(format) else {
                return None;
            };
            if handle.is_invalid() {
                return None;
            }
            let hglobal = HGLOBAL(handle.0);
            let byte_len = GlobalSize(hglobal);
            if byte_len == 0 || byte_len > max_bytes {
                return None;
            }
            let ptr = GlobalLock(hglobal) as *const u8;
            if ptr.is_null() {
                return None;
            }
            let copied = std::slice::from_raw_parts(ptr, byte_len).to_vec();
            let _ = GlobalUnlock(hglobal);
            Some(copied)
        }
    }

    /// 分配可移动全局内存并写入当前打开的剪贴板；成功后句柄所有权移交系统，失败时释放内存。
    fn set_clipboard_bytes_open(format: u32, bytes: &[u8]) -> Result<(), String> {
        unsafe {
            let hglobal = GlobalAlloc(GMEM_MOVEABLE, bytes.len())
                .map_err(|err| format!("分配剪贴板全局内存失败: {err}"))?;
            let dst = GlobalLock(hglobal) as *mut u8;
            if dst.is_null() {
                let _ = GlobalFree(hglobal);
                return Err("锁定剪贴板全局内存失败".to_string());
            }
            copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
            let _ = GlobalUnlock(hglobal);

            match SetClipboardData(format, HANDLE(hglobal.0)) {
                Ok(_) => Ok(()),
                Err(err) => {
                    let _ = GlobalFree(hglobal);
                    Err(format!("写入系统剪贴板格式 {format} 失败: {err}"))
                }
            }
        }
    }

    /// 锁定 `CF_UNICODETEXT` 内存并复制为 Rust 字符串。无可读文本时返回 `None`，打开失败时返回错误。
    pub fn read_text() -> Result<Option<String>, String> {
        let _guard = ClipboardGuard::open()?;
        Ok(read_text_open())
    }

    /// 读取系统剪贴板中的纯文本、HTML 富文本和图片（优先 `"PNG"`，回退 `CF_DIB` 转 PNG）。
    ///
    /// 先在持有剪贴板锁期间快速拷贝原始字节，随即释放剪贴板锁后再执行 CF_HTML/DIB/PNG 解码与 Base64 编码。
    pub fn read_payload() -> Result<Option<ClipboardPayload>, String> {
        let html_fmt = html_format_id();
        let png_fmt = png_format_id();
        let max_raw_png = (MAX_CLIPBOARD_IMAGE_BASE64_BYTES / 4) * 3;

        let (text, raw_html, raw_png, raw_dib) = {
            let _guard = ClipboardGuard::open()?;
            let text = read_text_open().unwrap_or_default();
            let raw_html = read_format_bytes_open(html_fmt, MAX_CLIPBOARD_HTML_BYTES + 4096);
            let raw_png = read_format_bytes_open(png_fmt, max_raw_png)
                .filter(|bytes| bytes.starts_with(PNG_SIGNATURE));
            let raw_dib = if raw_png.is_none() {
                read_format_bytes_open(CF_DIB_FMT, MAX_DIB_READ_BYTES)
            } else {
                None
            };
            (text, raw_html, raw_png, raw_dib)
        };

        let html = raw_html
            .as_deref()
            .and_then(decode_cf_html)
            .filter(|s| !s.is_empty());

        let image_png_base64 = raw_png
            .or_else(|| raw_dib.as_deref().and_then(|dib| dib_to_png(dib).ok()))
            .map(|png_bytes| STANDARD.encode(&png_bytes))
            .filter(|b64| !b64.is_empty() && b64.len() <= MAX_CLIPBOARD_IMAGE_BASE64_BYTES);

        let payload = ClipboardPayload {
            text,
            html,
            image_png_base64,
        };
        if payload.is_empty() {
            Ok(None)
        } else {
            Ok(Some(payload))
        }
    }

    /// 将零结尾的 UTF-16 写入可移动全局内存，成功后把句柄所有权交给系统。
    /// 写入失败时释放仍由调用方持有的内存并返回错误。
    pub fn write_text(text: &str) -> Result<(), String> {
        let wide_bytes = encode_utf16_z_bytes(text);
        let _guard = ClipboardGuard::open()?;
        unsafe {
            EmptyClipboard().map_err(|err| format!("清空系统剪贴板失败: {err}"))?;
        }
        set_clipboard_bytes_open(CF_UNICODETEXT_FMT, &wide_bytes)
    }

    /// 在单次 `OpenClipboard` / `EmptyClipboard` / `SetClipboardData` 事务中原子写入所有存在格式
    /// （`CF_UNICODETEXT`、`"HTML Format"`、`"PNG"` 与 `CF_DIB`）。
    pub fn write_payload(payload: &ClipboardPayload) -> Result<(), String> {
        // 先完成全部格式编解码，避免在持锁期间阻塞剪贴板或在输入非法时清空原有内容。
        let text_bytes = (!payload.text.is_empty()).then(|| encode_utf16_z_bytes(&payload.text));
        let html_bytes = payload
            .html
            .as_deref()
            .filter(|h| !h.is_empty())
            .map(|h| {
                let mut encoded = encode_cf_html(h);
                encoded.push(0);
                encoded
            });
        let image_pair = if let Some(b64) = payload
            .image_png_base64
            .as_deref()
            .filter(|s| !s.is_empty())
        {
            let png_bytes = STANDARD
                .decode(b64)
                .map_err(|err| format!("解码剪贴板 PNG Base64 失败: {err}"))?;
            let dib_bytes = png_to_dib(&png_bytes)?;
            Some((png_bytes, dib_bytes))
        } else {
            None
        };

        if text_bytes.is_none() && html_bytes.is_none() && image_pair.is_none() {
            return Ok(());
        }

        let html_fmt = html_format_id();
        let png_fmt = png_format_id();

        let _guard = ClipboardGuard::open()?;
        unsafe {
            EmptyClipboard().map_err(|err| format!("清空系统剪贴板失败: {err}"))?;
        }

        if let Some(bytes) = text_bytes {
            set_clipboard_bytes_open(CF_UNICODETEXT_FMT, &bytes)?;
        }
        if let Some(bytes) = html_bytes
            && html_fmt != 0
        {
            set_clipboard_bytes_open(html_fmt, &bytes)?;
        }
        if let Some((png_bytes, dib_bytes)) = image_pair {
            if png_fmt != 0 {
                set_clipboard_bytes_open(png_fmt, &png_bytes)?;
            }
            set_clipboard_bytes_open(CF_DIB_FMT, &dib_bytes)?;
        }

        Ok(())
    }

    fn encode_utf16_z_bytes(text: &str) -> Vec<u8> {
        let mut bytes = Vec::with_capacity((text.len() + 1) * 2);
        for unit in text.encode_utf16().chain(std::iter::once(0u16)) {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    }
}

#[cfg(not(windows))]
mod platform {
    use super::ClipboardPayload;

    /// 返回固定序号供非 Windows 平台使用。
    pub fn sequence_number() -> u32 {
        0
    }
    /// 在非 Windows 平台返回空剪贴板。
    pub fn read_text() -> Result<Option<String>, String> {
        Ok(None)
    }
    /// 在非 Windows 平台返回空富剪贴板。
    pub fn read_payload() -> Result<Option<ClipboardPayload>, String> {
        Ok(None)
    }
    /// 在非 Windows 平台接受文本写入请求并直接返回成功。
    pub fn write_text(_text: &str) -> Result<(), String> {
        Ok(())
    }
    /// 在非 Windows 平台接受富载荷写入请求并直接返回成功。
    pub fn write_payload(_payload: &ClipboardPayload) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_test_png(width: u32, height: u32, color_type: png::ColorType, pixels: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(color_type);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("write PNG header");
        writer.write_image_data(pixels).expect("write PNG data");
        writer.finish().expect("finish PNG");
        out
    }

    fn decode_test_png_rgba(png_bytes: &[u8]) -> (u32, u32, png::ColorType, Vec<u8>) {
        let mut decoder = png::Decoder::new(Cursor::new(png_bytes));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().expect("read PNG info");
        let mut buf = vec![0u8; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf).expect("decode PNG frame");
        buf.truncate(info.buffer_size());
        (info.width, info.height, info.color_type, buf)
    }

    #[test]
    fn decodes_bounded_utf16_with_or_without_terminator() {
        assert_eq!(decode_bounded_utf16_z(&[0x41, 0, 0x42]), "A");
        assert_eq!(decode_bounded_utf16_z(&[0x41, 0x597d]), "A好");
        assert_eq!(decode_bounded_utf16_z(&[0xd800]), "\u{fffd}");
        assert_eq!(decode_bounded_utf16_z(&[]), "");
    }

    #[test]
    fn clipboard_hash_is_deterministic_and_distinct() {
        assert_eq!(hash_clipboard_text("Telekin"), hash_clipboard_text("Telekin"));
        assert_ne!(hash_clipboard_text("Telekin"), hash_clipboard_text("telekin"));
    }

    #[test]
    fn clipboard_payload_hash_is_framed_and_collision_free() {
        let empty = ClipboardPayload::default();
        assert!(empty.is_empty());

        let a = ClipboardPayload {
            text: "ab".into(),
            html: Some("c".into()),
            image_png_base64: None,
        };
        let b = ClipboardPayload {
            text: "a".into(),
            html: Some("bc".into()),
            image_png_base64: None,
        };
        let c = ClipboardPayload {
            text: "ab".into(),
            html: None,
            image_png_base64: Some("c".into()),
        };
        let d = ClipboardPayload {
            text: "ab".into(),
            html: Some(String::new()),
            image_png_base64: None,
        };
        let e = ClipboardPayload {
            text: "ab".into(),
            html: None,
            image_png_base64: None,
        };

        assert!(!a.is_empty());
        assert_eq!(hash_clipboard_payload(&a), hash_clipboard_payload(&a.clone()));
        assert_ne!(hash_clipboard_payload(&a), hash_clipboard_payload(&b));
        assert_ne!(hash_clipboard_payload(&a), hash_clipboard_payload(&c));
        assert_ne!(hash_clipboard_payload(&d), hash_clipboard_payload(&e));
    }

    #[test]
    fn cf_html_round_trips_ascii_cjk_and_fallbacks() {
        let fragment = "<p><strong>你好 Telekin</strong> — 日本語 &amp; 🚀</p>";
        let encoded = encode_cf_html(fragment);
        let encoded_str = std::str::from_utf8(&encoded).expect("valid UTF-8 CF_HTML");
        assert!(encoded_str.starts_with("Version:0.9\r\nStartHTML:"));

        // 验证 10 位补零字节偏移精确落在片段起止位置（含多字节 UTF-8）。
        let start_frag: usize = encoded_str
            .lines()
            .find_map(|l| l.strip_prefix("StartFragment:"))
            .expect("StartFragment header")
            .parse()
            .expect("numeric StartFragment");
        let end_frag: usize = encoded_str
            .lines()
            .find_map(|l| l.strip_prefix("EndFragment:"))
            .expect("EndFragment header")
            .parse()
            .expect("numeric EndFragment");
        assert_eq!(&encoded[start_frag..end_frag], fragment.as_bytes());
        assert_eq!(decode_cf_html(&encoded).as_deref(), Some(fragment));

        // 含尾部 NUL 填充的 Win32 全局内存同样可精确解码。
        let mut with_nul = encoded.clone();
        with_nul.extend_from_slice(&[0, 0, 0xAA]);
        assert_eq!(decode_cf_html(&with_nul).as_deref(), Some(fragment));

        // 缺失数字偏移时回退至注释标记。
        let marker_only = b"Version:0.9\r\n<html><body><!--StartFragment--><em>fallback</em><!--EndFragment--></body></html>";
        assert_eq!(decode_cf_html(marker_only).as_deref(), Some("<em>fallback</em>"));

        // 仅提供 StartHTML / EndHTML 时回退读取整段 HTML。
        let body = "<html><body>only html</body></html>";
        let html_only = format!(
            "Version:0.9\r\nStartHTML:0000000055\r\nEndHTML:{:010}\r\n{body}",
            55 + body.len()
        );
        assert_eq!(decode_cf_html(html_only.as_bytes()).as_deref(), Some(body));

        // 超过大小上限的 HTML 片段必须被拒绝。
        let oversized = "x".repeat(MAX_CLIPBOARD_HTML_BYTES + 1);
        assert_eq!(decode_cf_html(&encode_cf_html(&oversized)), None);
        assert_eq!(decode_cf_html(b""), None);
        assert_eq!(decode_cf_html(b"plain text without cf_html"), None);
    }

    #[test]
    fn png_and_dib_round_trip_preserves_pixels_and_orientation() {
        // 2×2 RGBA 图：左上红、右上绿、左下蓝、右下半透明黄（便于验证通道顺序和上下翻转）。
        let original_rgba: Vec<u8> = vec![
            255, 0, 0, 255, // (0, 0) top-left red
            0, 255, 0, 255, // (1, 0) top-right green
            0, 0, 255, 255, // (0, 1) bottom-left blue
            255, 255, 0, 128, // (1, 1) bottom-right semi-transparent yellow
        ];
        let png_in = encode_test_png(2, 2, png::ColorType::Rgba, &original_rgba);

        // PNG -> 标准 32-bit 自底向上 CF_DIB
        let dib = png_to_dib(&png_in).expect("png_to_dib");
        assert_eq!(read_u32_le(&dib, 0), 40);
        assert_eq!(read_i32_le(&dib, 4), 2);
        assert_eq!(read_i32_le(&dib, 8), 2); // positive = bottom-up
        assert_eq!(read_u16_le(&dib, 14), 32);
        assert_eq!(read_u32_le(&dib, 16), BI_RGB);
        // DIB 第 0 行应为原图底行（蓝、半透明黄），按 BGRA 排列。
        assert_eq!(&dib[40..48], &[255, 0, 0, 255, 0, 255, 255, 128]);
        // DIB 第 1 行应为原图顶行（红、绿），按 BGRA 排列。
        assert_eq!(&dib[48..56], &[0, 0, 255, 255, 0, 255, 0, 255]);

        // CF_DIB -> PNG 回环并校验像素完全一致。
        let png_out = dib_to_png(&dib).expect("dib_to_png bottom-up 32bpp");
        let (w, h, color_type, decoded_rgba) = decode_test_png_rgba(&png_out);
        assert_eq!((w, h, color_type), (2, 2, png::ColorType::Rgba));
        assert_eq!(decoded_rgba, original_rgba);
    }

    #[test]
    fn dib_to_png_supports_top_down_24bit_padding_and_bitfields() {
        // 1. 3×2 自顶向下 24-bit BGR DIB（每行 9 字节 + 3 字节 4 字节对齐填充 = 12 字节步长）。
        let mut dib24 = Vec::new();
        dib24.extend_from_slice(&40u32.to_le_bytes());
        dib24.extend_from_slice(&3i32.to_le_bytes());
        dib24.extend_from_slice(&(-2i32).to_le_bytes()); // negative = top-down
        dib24.extend_from_slice(&1u16.to_le_bytes());
        dib24.extend_from_slice(&24u16.to_le_bytes());
        dib24.extend_from_slice(&BI_RGB.to_le_bytes());
        dib24.extend_from_slice(&24u32.to_le_bytes());
        dib24.extend_from_slice(&[0u8; 16]);
        // Row 0 (top): (10,20,30), (40,50,60), (70,80,90) in RGB -> BGR + 3 padding bytes
        dib24.extend_from_slice(&[30, 20, 10, 60, 50, 40, 90, 80, 70, 0, 0, 0]);
        // Row 1 (bottom): (100,110,120), (130,140,150), (160,170,180) in RGB -> BGR + 3 padding
        dib24.extend_from_slice(&[120, 110, 100, 150, 140, 130, 180, 170, 160, 0, 0, 0]);

        let png24 = dib_to_png(&dib24).expect("dib_to_png top-down 24bpp");
        let (w, h, ct, px) = decode_test_png_rgba(&png24);
        assert_eq!((w, h, ct), (3, 2, png::ColorType::Rgb));
        assert_eq!(
            px,
            vec![
                10, 20, 30, 40, 50, 60, 70, 80, 90, // row 0
                100, 110, 120, 130, 140, 150, 160, 170, 180, // row 1
            ]
        );

        // 2. 1×1 BI_BITFIELDS 32-bit DIB（40 字节头 + 12 字节 RGB 掩码）。
        let mut dib_bf = Vec::new();
        dib_bf.extend_from_slice(&40u32.to_le_bytes());
        dib_bf.extend_from_slice(&1i32.to_le_bytes());
        dib_bf.extend_from_slice(&1i32.to_le_bytes());
        dib_bf.extend_from_slice(&1u16.to_le_bytes());
        dib_bf.extend_from_slice(&32u16.to_le_bytes());
        dib_bf.extend_from_slice(&BI_BITFIELDS.to_le_bytes());
        dib_bf.extend_from_slice(&4u32.to_le_bytes());
        dib_bf.extend_from_slice(&[0u8; 16]);
        // RGBX masks: R=0x00FF0000, G=0x0000FF00, B=0x000000FF
        dib_bf.extend_from_slice(&0x00FF_0000u32.to_le_bytes());
        dib_bf.extend_from_slice(&0x0000_FF00u32.to_le_bytes());
        dib_bf.extend_from_slice(&0x0000_00FFu32.to_le_bytes());
        // Pixel: R=0x12, G=0x34, B=0x56
        dib_bf.extend_from_slice(&0x0012_3456u32.to_le_bytes());

        let png_bf = dib_to_png(&dib_bf).expect("dib_to_png BI_BITFIELDS");
        let (w, h, ct, px) = decode_test_png_rgba(&png_bf);
        assert_eq!((w, h, ct), (1, 1, png::ColorType::Rgba));
        assert_eq!(px, vec![0x12, 0x34, 0x56, 255]);

        // 3. 1×1 CF_DIBV5 (124 字节头) + BI_BITFIELDS 含 Alpha 掩码。
        let mut dib_v5 = vec![0u8; 124 + 4];
        dib_v5[0..4].copy_from_slice(&124u32.to_le_bytes());
        dib_v5[4..8].copy_from_slice(&1i32.to_le_bytes());
        dib_v5[8..12].copy_from_slice(&(-1i32).to_le_bytes());
        dib_v5[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib_v5[14..16].copy_from_slice(&32u16.to_le_bytes());
        dib_v5[16..20].copy_from_slice(&BI_BITFIELDS.to_le_bytes());
        dib_v5[40..44].copy_from_slice(&0x00FF_0000u32.to_le_bytes());
        dib_v5[44..48].copy_from_slice(&0x0000_FF00u32.to_le_bytes());
        dib_v5[48..52].copy_from_slice(&0x0000_00FFu32.to_le_bytes());
        dib_v5[52..56].copy_from_slice(&0xFF00_0000u32.to_le_bytes());
        // Pixel: A=0x80, R=0xAA, G=0xBB, B=0xCC
        dib_v5[124..128].copy_from_slice(&0x80AA_BBCCu32.to_le_bytes());
        let png_v5 = dib_to_png(&dib_v5).expect("dib_to_png CF_DIBV5");
        let (w, h, ct, px) = decode_test_png_rgba(&png_v5);
        assert_eq!((w, h, ct), (1, 1, png::ColorType::Rgba));
        assert_eq!(px, vec![0xAA, 0xBB, 0xCC, 0x80]);

        // 4. 32-bit BI_RGB 全零 Alpha (Win32 BGRX) 应恢复为不透明 Alpha=255。
        let mut dib_bgrx = vec![0u8; 40 + 4];
        dib_bgrx[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib_bgrx[4..8].copy_from_slice(&1i32.to_le_bytes());
        dib_bgrx[8..12].copy_from_slice(&1i32.to_le_bytes());
        dib_bgrx[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib_bgrx[14..16].copy_from_slice(&32u16.to_le_bytes());
        dib_bgrx[40..44].copy_from_slice(&[10, 20, 30, 0]);
        let png_bgrx = dib_to_png(&dib_bgrx).expect("dib_to_png BGRX");
        let (_, _, _, px) = decode_test_png_rgba(&png_bgrx);
        assert_eq!(px, vec![30, 20, 10, 255]);

        // 5. 超过 4096×4096 尺寸上限或截断数据必须返回错误。
        let mut oversized = vec![0u8; 40];
        oversized[0..4].copy_from_slice(&40u32.to_le_bytes());
        oversized[4..8].copy_from_slice(&5000i32.to_le_bytes());
        oversized[8..12].copy_from_slice(&1i32.to_le_bytes());
        oversized[12..14].copy_from_slice(&1u16.to_le_bytes());
        oversized[14..16].copy_from_slice(&32u16.to_le_bytes());
        assert!(dib_to_png(&oversized).is_err());
        assert!(dib_to_png(&dib24[..45]).is_err());
        assert!(png_to_dib(b"not a png").is_err());
    }

    #[test]
    fn disabled_bridge_rejects_rich_payload_and_skips_polling() {
        let bridge = ClipboardBridge::new(false);
        let payload = ClipboardPayload {
            text: "hello".into(),
            html: Some("<b>hello</b>".into()),
            image_png_base64: None,
        };
        assert!(!bridge.apply_remote_text("hello").unwrap());
        assert!(!bridge.apply_remote_payload(&payload).unwrap());
        assert!(
            !bridge
                .apply_remote_payload_if(&payload, || panic!("disabled bridge must not invoke gate"))
                .unwrap()
        );
        assert_eq!(bridge.poll_local_change(), None);
        assert_eq!(bridge.poll_local_payload_change(), None);
    }

    #[test]
    fn apply_remote_payload_if_respects_gate_and_deduplicates_without_touching_os() {
        let payload = ClipboardPayload {
            text: "gated-payload".into(),
            html: Some("<p>gated</p>".into()),
            image_png_base64: None,
        };
        let existing_hash = hash_clipboard_payload(&payload);
        let bridge = ClipboardBridge {
            enabled: true,
            io_lock: Arc::new(Mutex::new(())),
            state: Arc::new(Mutex::new(ClipboardSyncState {
                last_hash: Some("initial-hash".into()),
                last_text_hash: None,
                last_seq_num: 42,
                outbound_seq: 0,
            })),
        };

        // 门控返回 false 时不得修改状态，也不应写入系统剪贴板。
        let mut gate_called = false;
        let applied = bridge
            .apply_remote_payload_if(&payload, || {
                gate_called = true;
                false
            })
            .unwrap();
        assert!(gate_called);
        assert!(!applied);
        {
            let guard = bridge.state.lock().unwrap();
            assert_eq!(guard.last_hash.as_deref(), Some("initial-hash"));
            assert_eq!(guard.last_seq_num, 42);
        }

        // 命中既有摘要时在通过门控后短路返回 Ok(false)，避免重复写入系统剪贴板。
        bridge.state.lock().unwrap().last_hash = Some(existing_hash);
        let mut dedup_gate_called = false;
        let deduped = bridge
            .apply_remote_payload_if(&payload, || {
                dedup_gate_called = true;
                true
            })
            .unwrap();
        assert!(dedup_gate_called);
        assert!(!deduped);
    }

    #[test]
    fn clipboard_bridge_serializes_concurrent_io_under_io_lock() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::sync::mpsc;
        use std::time::Duration;

        let payload = ClipboardPayload {
            text: "serialized-check".into(),
            html: None,
            image_png_base64: None,
        };
        let bridge = ClipboardBridge {
            enabled: true,
            io_lock: Arc::new(Mutex::new(())),
            state: Arc::new(Mutex::new(ClipboardSyncState {
                last_hash: None,
                last_text_hash: None,
                last_seq_num: platform::sequence_number(),
                outbound_seq: 0,
            })),
        };

        let active_in_io = Arc::new(AtomicUsize::new(0));
        let max_concurrent = Arc::new(AtomicUsize::new(0));
        let second_entered = Arc::new(AtomicBool::new(false));
        let (first_entered_tx, first_entered_rx) = mpsc::channel();
        let (release_first_tx, release_first_rx) = mpsc::channel();
        let (second_done_tx, second_done_rx) = mpsc::channel();
        let (poll_done_tx, poll_done_rx) = mpsc::channel();

        let b1 = bridge.clone();
        let p1 = payload.clone();
        let active1 = Arc::clone(&active_in_io);
        let max1 = Arc::clone(&max_concurrent);
        let t1 = std::thread::spawn(move || {
            b1.apply_remote_payload_if(&p1, || {
                let current = active1.fetch_add(1, Ordering::SeqCst) + 1;
                max1.fetch_max(current, Ordering::SeqCst);
                first_entered_tx.send(()).unwrap();
                release_first_rx.recv().unwrap();
                active1.fetch_sub(1, Ordering::SeqCst);
                false
            })
        });

        first_entered_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("first writer should enter io_lock");
        // 门控回调执行期间 io_lock 必须处于被占用状态。
        assert!(bridge.io_lock.try_lock().is_err());

        let b2 = bridge.clone();
        let p2 = payload.clone();
        let active2 = Arc::clone(&active_in_io);
        let max2 = Arc::clone(&max_concurrent);
        let second_flag = Arc::clone(&second_entered);
        let t2 = std::thread::spawn(move || {
            let res = b2.apply_remote_payload_if(&p2, || {
                let current = active2.fetch_add(1, Ordering::SeqCst) + 1;
                max2.fetch_max(current, Ordering::SeqCst);
                second_flag.store(true, Ordering::SeqCst);
                active2.fetch_sub(1, Ordering::SeqCst);
                false
            });
            second_done_tx.send(()).unwrap();
            res
        });

        let b3 = bridge.clone();
        let t3 = std::thread::spawn(move || {
            let res = b3.poll_local_payload_change();
            poll_done_tx.send(()).unwrap();
            res
        });

        // 在第一个任务释放 io_lock 之前，后续写任务和本地轮询均必须阻塞等待。
        assert!(second_done_rx.recv_timeout(Duration::from_millis(50)).is_err());
        assert!(poll_done_rx.recv_timeout(Duration::from_millis(20)).is_err());
        assert!(!second_entered.load(Ordering::SeqCst));

        release_first_tx.send(()).unwrap();
        assert!(!t1.join().unwrap().unwrap());
        assert!(!t2.join().unwrap().unwrap());
        let _ = t3.join().unwrap();
        second_done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("second writer should finish after io_lock released");
        poll_done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("local poll should finish after io_lock released");

        assert!(second_entered.load(Ordering::SeqCst));
        assert_eq!(max_concurrent.load(Ordering::SeqCst), 1);
    }
}
