//! 生成缩放后的桌面观测图，映射控件坐标，并按需叠加 Set-of-Mark 标注。

use base64::{Engine as _, engine::general_purpose::STANDARD};
use telekin_protocol::agent::{
    EncodedObservationImage, HybridObserveOptions, ObservationImageFormat, UiElementNode,
    UiElementRect,
};

use crate::capture::CapturedFrame;

/// 返回保持原始宽高比的缩放尺寸，短边四舍五入到最接近的整数像素。
///
/// 最长边未超过 `max_edge` 或 `max_edge` 为零时保留原尺寸。发生缩放时，
/// 最长边恰好为 `max_edge`，短边至少为一个像素。
#[must_use]
pub fn compute_scaled_dimensions(src_w: u32, src_h: u32, max_edge: u32) -> (u32, u32) {
    let longest = src_w.max(src_h);
    if max_edge == 0 || longest <= max_edge {
        return (src_w, src_h);
    }

    let longest = u64::from(longest);
    let scale = |side: u32| {
        let rounded = (u64::from(side) * u64::from(max_edge) + longest / 2) / longest;
        rounded.max(1) as u32
    };
    (scale(src_w), scale(src_h))
}

/// 将显示器原生像素矩形映射到缩放图的像素坐标。
///
/// 先裁剪至原图，再将左上边界向下取整、右下边界向上取整，保留与原图相交的细小控件。
/// 无交集时至少有一边长度为零，矩形原点仍落在有效的目标坐标范围内。
/// 原图或目标图有任一边为零时返回空矩形。
#[must_use]
pub fn scale_element_rect(
    rect: UiElementRect,
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
) -> UiElementRect {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return UiElementRect::default();
    }

    let (x, width) = scale_rect_axis(rect.x, rect.width, src_w, dst_w);
    let (y, height) = scale_rect_axis(rect.y, rect.height, src_h, dst_h);
    UiElementRect {
        x,
        y,
        width,
        height,
    }
}

/// 为每个控件写入缩放图中的像素矩形，供标注和后续坐标操作使用。
pub fn populate_element_image_rects(
    elements: &mut [UiElementNode],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
) {
    for node in elements {
        node.image_rect = Some(scale_element_rect(node.rect, src_w, src_h, dst_w, dst_h));
    }
}

/// 将紧密排列的 BGRA 桌面帧缩放为 RGB 图像，按需绘制控件编号，并压缩为 Base64。
///
/// 使用经协议限制的长边、格式与 JPEG 质量。标注在缩放后绘制，使边框和编号保持清晰。
/// 返回值同时记录原始帧和输出图像的尺寸，便于调用方映射坐标。
///
/// # Errors
///
/// 帧尺寸为零、所需字节数溢出、BGRA 缓冲区过短，或压缩编码失败时返回错误。
pub fn encode_observation_image(
    frame: &CapturedFrame,
    options: &HybridObserveOptions,
    elements: &[UiElementNode],
) -> Result<EncodedObservationImage, String> {
    if frame.width == 0 || frame.height == 0 {
        return Err("观测帧的宽度和高度必须大于零".to_string());
    }
    let required_len = (frame.width as usize)
        .checked_mul(frame.height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| "观测帧的 BGRA 字节数超出地址空间".to_string())?;
    let bgra = frame.bgra.get(..required_len).ok_or_else(|| {
        format!(
            "观测帧 BGRA 缓冲区过短，需要 {required_len} 字节，实际 {} 字节",
            frame.bgra.len()
        )
    })?;

    let options = options.sanitized();
    let (dst_w, dst_h) = compute_scaled_dimensions(frame.width, frame.height, options.max_edge);
    let src_size = [frame.width, frame.height];
    let dst_size = [dst_w, dst_h];
    let mut rgb = resize_bgra_to_rgb(bgra, src_size, dst_size);
    let annotated = options.annotate_elements && !elements.is_empty();
    if annotated {
        draw_element_marks(rgb.as_chunks_mut::<3>().0, src_size, dst_size, elements);
    }

    let mut encoded = Vec::new();
    let mime_type = match options.format {
        ObservationImageFormat::Jpeg => {
            // 协议将输出长边限制在 3840 像素，满足 JPEG 的 u16 尺寸要求。
            jpeg_encoder::Encoder::new(&mut encoded, options.quality)
                .encode(
                    &rgb,
                    dst_w as u16,
                    dst_h as u16,
                    jpeg_encoder::ColorType::Rgb,
                )
                .map_err(|error| format!("观测图 JPEG 编码失败：{error}"))?;
            "image/jpeg"
        }
        ObservationImageFormat::Png => {
            let mut encoder = png::Encoder::new(&mut encoded, dst_w, dst_h);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder
                .write_header()
                .map_err(|error| format!("写入观测图 PNG 文件头失败：{error}"))?;
            writer
                .write_image_data(&rgb)
                .map_err(|error| format!("写入观测图 PNG 像素失败：{error}"))?;
            writer
                .finish()
                .map_err(|error| format!("完成观测图 PNG 编码失败：{error}"))?;
            "image/png"
        }
    };

    Ok(EncodedObservationImage {
        format: options.format,
        mime_type: mime_type.to_string(),
        width: dst_w,
        height: dst_h,
        source_width: frame.width,
        source_height: frame.height,
        byte_len: encoded.len(),
        annotated,
        data_base64: STANDARD.encode(&encoded),
    })
}

fn scale_rect_axis(origin: i32, length: u32, src: u32, dst: u32) -> (i32, u32) {
    let start = i64::from(origin).clamp(0, i64::from(src)) as u64;
    let end = (i64::from(origin) + i64::from(length)).clamp(0, i64::from(src)) as u64;
    let mapped_start = start * u64::from(dst) / u64::from(src);
    // 矩形坐标是 i32，极大目标图的原点还需限制在可表示的范围内。
    let mapped_origin = mapped_start.min(u64::from(dst - 1)).min(i32::MAX as u64) as i32;
    if start == end {
        return (mapped_origin, 0);
    }
    let mapped_end = (end * u64::from(dst)).div_ceil(u64::from(src));
    (mapped_origin, (mapped_end - mapped_origin as u64) as u32)
}

/// 找出与目标像素中心对应的两个原图采样点，以及第二个点的权重。
fn bilinear_axis(index: u32, src_len: u32, dst_len: u32) -> (usize, usize, f64) {
    let position = ((f64::from(index) + 0.5) * f64::from(src_len) / f64::from(dst_len) - 0.5)
        .clamp(0.0, f64::from(src_len - 1));
    let lower = position as usize;
    let upper = (lower + 1).min((src_len - 1) as usize);
    (lower, upper, position - lower as f64)
}

fn resize_bgra_to_rgb(bgra: &[u8], [src_w, src_h]: [u32; 2], [dst_w, dst_h]: [u32; 2]) -> Vec<u8> {
    if src_w == dst_w && src_h == dst_h {
        return bgra
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&[b, g, r, _]| [r, g, b])
            .collect();
    }

    let columns: Vec<_> = (0..dst_w).map(|x| bilinear_axis(x, src_w, dst_w)).collect();
    let src_stride = src_w as usize * 4;
    let mut rgb = Vec::with_capacity(dst_w as usize * dst_h as usize * 3);
    for y in 0..dst_h {
        let (top, bottom, weight_y) = bilinear_axis(y, src_h, dst_h);
        let top = &bgra[top * src_stride..][..src_stride];
        let bottom = &bgra[bottom * src_stride..][..src_stride];
        for &(left, right, weight_x) in &columns {
            for channel in [2, 1, 0] {
                let left = left * 4 + channel;
                let right = right * 4 + channel;
                let top =
                    f64::from(top[left]) * (1.0 - weight_x) + f64::from(top[right]) * weight_x;
                let bottom = f64::from(bottom[left]) * (1.0 - weight_x)
                    + f64::from(bottom[right]) * weight_x;
                rgb.push((top * (1.0 - weight_y) + bottom * weight_y).round() as u8);
            }
        }
    }
    rgb
}

const MARK_COLORS: [[u8; 3]; 6] = [
    [255, 201, 49],
    [64, 224, 255],
    [255, 111, 174],
    [135, 242, 84],
    [255, 138, 72],
    [185, 166, 255],
];
const LABEL_INK: [u8; 3] = [17, 20, 25];
const GLYPH_WIDTH: usize = 5;
const GLYPH_HEIGHT: usize = 7;
const GLYPH_STEP: usize = GLYPH_WIDTH + 1;
const LABEL_PADDING: usize = 2;

fn draw_element_marks(
    pixels: &mut [[u8; 3]],
    [src_w, src_h]: [u32; 2],
    [dst_w, dst_h]: [u32; 2],
    elements: &[UiElementNode],
) {
    let image_size = [dst_w as usize, dst_h as usize];
    for (index, element) in elements.iter().enumerate() {
        let rect = scale_element_rect(element.rect, src_w, src_h, dst_w, dst_h);
        if rect.width == 0 || rect.height == 0 {
            continue;
        }
        let (left, top, width, height) = (
            rect.x as usize,
            rect.y as usize,
            rect.width as usize,
            rect.height as usize,
        );
        let color = MARK_COLORS[index % MARK_COLORS.len()];
        for (row_index, row) in pixels
            .chunks_exact_mut(image_size[0])
            .skip(top)
            .take(height)
            .enumerate()
        {
            let span = &mut row[left..left + width];
            if row_index < 2 || row_index >= height.saturating_sub(2) {
                span.fill(color);
            } else {
                span[..width.min(2)].fill(color);
                span[width.saturating_sub(2)..].fill(color);
            }
        }
        draw_label(pixels, image_size, [left, top], &element.element_id, color);
    }
}

/// 在矩形左上角绘制实色徽标，到达图像边缘时向图内平移以尽量保留完整文字。
fn draw_label(
    pixels: &mut [[u8; 3]],
    [image_w, image_h]: [usize; 2],
    [left, top]: [usize; 2],
    label: &str,
    color: [u8; 3],
) {
    let count = label.chars().take(image_w.div_ceil(GLYPH_STEP)).count();
    if count == 0 {
        return;
    }
    let width = (count * GLYPH_STEP - 1 + 2 * LABEL_PADDING).min(image_w);
    let height = (GLYPH_HEIGHT + 2 * LABEL_PADDING).min(image_h);
    let left = left.min(image_w - width);
    let top = top.min(image_h - height);
    for (y, row) in pixels
        .chunks_exact_mut(image_w)
        .skip(top)
        .take(height)
        .enumerate()
    {
        let inset = usize::from(width > 2 && height > 2 && (y == 0 || y == height - 1));
        row[left + inset..left + width - inset].fill(color);
    }

    for (index, character) in label.chars().take(count).enumerate() {
        let x = (LABEL_PADDING + index * GLYPH_STEP).min(width);
        let glyph_width = GLYPH_WIDTH.min(width - x);
        let glyph = glyph_rows(character);
        let rows = pixels
            .chunks_exact_mut(image_w)
            .skip(top + LABEL_PADDING)
            .take(height.saturating_sub(LABEL_PADDING));
        for (row, bits) in rows.zip(glyph) {
            for (column, pixel) in row[left + x..left + x + glyph_width].iter_mut().enumerate() {
                if bits & (0b10000 >> column) != 0 {
                    *pixel = LABEL_INK;
                }
            }
        }
    }
}

/// 可见 ASCII 的 5×7 字模，按 `0x20..=0x7E` 排列，每行高位在左。
const ASCII_GLYPHS: [[u8; 7]; 95] = [
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00], // 空格
    [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04], // !
    [0x0A, 0x0A, 0x0A, 0x00, 0x00, 0x00, 0x00], // "
    [0x0A, 0x0A, 0x1F, 0x0A, 0x1F, 0x0A, 0x0A], // #
    [0x04, 0x0F, 0x14, 0x0E, 0x05, 0x1E, 0x04], // $
    [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03], // %
    [0x0C, 0x12, 0x14, 0x08, 0x15, 0x12, 0x0D], // &
    [0x04, 0x04, 0x08, 0x00, 0x00, 0x00, 0x00], // '
    [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02], // (
    [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08], // )
    [0x00, 0x04, 0x15, 0x0E, 0x15, 0x04, 0x00], // *
    [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00], // +
    [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08], // ,
    [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00], // -
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C], // .
    [0x00, 0x01, 0x02, 0x04, 0x08, 0x10, 0x00], // /
    [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E], // 0
    [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E], // 1
    [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F], // 2
    [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E], // 3
    [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02], // 4
    [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E], // 5
    [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E], // 6
    [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08], // 7
    [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E], // 8
    [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C], // 9
    [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00], // :
    [0x00, 0x0C, 0x0C, 0x00, 0x04, 0x04, 0x08], // ;
    [0x02, 0x04, 0x08, 0x10, 0x08, 0x04, 0x02], // <
    [0x00, 0x00, 0x1F, 0x00, 0x1F, 0x00, 0x00], // =
    [0x08, 0x04, 0x02, 0x01, 0x02, 0x04, 0x08], // >
    [0x0E, 0x11, 0x01, 0x02, 0x04, 0x00, 0x04], // ?
    [0x0E, 0x11, 0x17, 0x15, 0x17, 0x10, 0x0E], // @
    [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11], // A
    [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E], // B
    [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E], // C
    [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E], // D
    [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F], // E
    [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10], // F
    [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F], // G
    [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11], // H
    [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E], // I
    [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C], // J
    [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11], // K
    [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F], // L
    [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11], // M
    [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11], // N
    [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E], // O
    [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10], // P
    [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D], // Q
    [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11], // R
    [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E], // S
    [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04], // T
    [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E], // U
    [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04], // V
    [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11], // W
    [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11], // X
    [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04], // Y
    [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F], // Z
    [0x0E, 0x08, 0x08, 0x08, 0x08, 0x08, 0x0E], // [
    [0x00, 0x10, 0x08, 0x04, 0x02, 0x01, 0x00], // \
    [0x0E, 0x02, 0x02, 0x02, 0x02, 0x02, 0x0E], // ]
    [0x04, 0x0A, 0x11, 0x00, 0x00, 0x00, 0x00], // ^
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F], // _
    [0x08, 0x04, 0x02, 0x00, 0x00, 0x00, 0x00], // `
    [0x00, 0x00, 0x0E, 0x01, 0x0F, 0x11, 0x0F], // a
    [0x10, 0x10, 0x16, 0x19, 0x11, 0x11, 0x1E], // b
    [0x00, 0x00, 0x0E, 0x11, 0x10, 0x11, 0x0E], // c
    [0x01, 0x01, 0x0D, 0x13, 0x11, 0x11, 0x0F], // d
    [0x00, 0x00, 0x0E, 0x11, 0x1F, 0x10, 0x0E], // e
    [0x06, 0x09, 0x08, 0x1C, 0x08, 0x08, 0x08], // f
    [0x00, 0x0F, 0x11, 0x11, 0x0F, 0x01, 0x0E], // g
    [0x10, 0x10, 0x16, 0x19, 0x11, 0x11, 0x11], // h
    [0x04, 0x00, 0x0C, 0x04, 0x04, 0x04, 0x0E], // i
    [0x02, 0x00, 0x06, 0x02, 0x02, 0x12, 0x0C], // j
    [0x10, 0x10, 0x12, 0x14, 0x18, 0x14, 0x12], // k
    [0x0C, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E], // l
    [0x00, 0x00, 0x1A, 0x15, 0x15, 0x15, 0x15], // m
    [0x00, 0x00, 0x16, 0x19, 0x11, 0x11, 0x11], // n
    [0x00, 0x00, 0x0E, 0x11, 0x11, 0x11, 0x0E], // o
    [0x00, 0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10], // p
    [0x00, 0x0F, 0x11, 0x11, 0x0F, 0x01, 0x01], // q
    [0x00, 0x00, 0x16, 0x19, 0x10, 0x10, 0x10], // r
    [0x00, 0x00, 0x0F, 0x10, 0x0E, 0x01, 0x1E], // s
    [0x08, 0x08, 0x1C, 0x08, 0x08, 0x09, 0x06], // t
    [0x00, 0x00, 0x11, 0x11, 0x11, 0x13, 0x0D], // u
    [0x00, 0x00, 0x11, 0x11, 0x11, 0x0A, 0x04], // v
    [0x00, 0x00, 0x11, 0x11, 0x15, 0x15, 0x0A], // w
    [0x00, 0x00, 0x11, 0x0A, 0x04, 0x0A, 0x11], // x
    [0x00, 0x11, 0x11, 0x11, 0x0F, 0x01, 0x0E], // y
    [0x00, 0x00, 0x1F, 0x02, 0x04, 0x08, 0x1F], // z
    [0x02, 0x04, 0x04, 0x08, 0x04, 0x04, 0x02], // {
    [0x04, 0x04, 0x04, 0x00, 0x04, 0x04, 0x04], // |
    [0x08, 0x04, 0x04, 0x02, 0x04, 0x04, 0x08], // }
    [0x00, 0x00, 0x08, 0x15, 0x02, 0x00, 0x00], // ~
];

fn glyph_rows(character: char) -> [u8; 7] {
    let printable = match character {
        ' '..='~' => character as u8,
        _ => b'?',
    };
    ASCII_GLYPHS[usize::from(printable - b' ')]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(width: u32, height: u32) -> CapturedFrame {
        CapturedFrame {
            width,
            height,
            bgra: [19, 37, 61, 255].repeat(width as usize * height as usize),
        }
    }

    fn rect(x: i32, y: i32, width: u32, height: u32) -> UiElementRect {
        UiElementRect {
            x,
            y,
            width,
            height,
        }
    }

    fn element(id: &str, rect: UiElementRect) -> UiElementNode {
        UiElementNode {
            element_id: id.to_string(),
            control_type: "Button".to_string(),
            name: String::new(),
            automation_id: None,
            value: None,
            is_password: false,
            enabled: true,
            focused: false,
            interactive: true,
            rect,
            image_rect: None,
            patterns: Vec::new(),
        }
    }

    fn encoded_bytes(image: &EncodedObservationImage) -> Vec<u8> {
        let bytes = STANDARD.decode(&image.data_base64).expect("标准 Base64");
        assert_eq!(image.byte_len, bytes.len());
        bytes
    }

    fn decode_png(bytes: &[u8]) -> Vec<u8> {
        let mut reader = png::Decoder::new(bytes)
            .read_info()
            .expect("读取 PNG 文件头");
        let mut pixels = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut pixels).expect("解码 PNG 像素");
        pixels.truncate(info.buffer_size());
        pixels
    }

    #[test]
    fn scales_landscape_and_portrait_without_upscaling() {
        assert_eq!(compute_scaled_dimensions(1920, 1080, 1280), (1280, 720));
        assert_eq!(compute_scaled_dimensions(1080, 1920, 1280), (720, 1280));
        assert_eq!(compute_scaled_dimensions(9, 7, 5), (5, 4));
        assert_eq!(compute_scaled_dimensions(640, 480, 1280), (640, 480));
        assert_eq!(compute_scaled_dimensions(1280, 720, 1280), (1280, 720));
        assert_eq!(compute_scaled_dimensions(1920, 1080, 0), (1920, 1080));
        assert_eq!(compute_scaled_dimensions(1, u32::MAX, 320), (1, 320));
        assert_eq!(
            compute_scaled_dimensions(u32::MAX, u32::MAX, u32::MAX - 1),
            (u32::MAX - 1, u32::MAX - 1)
        );
    }

    #[test]
    fn scales_and_clips_element_rectangles() {
        let scale = |rect| scale_element_rect(rect, 100, 80, 50, 20);
        assert_eq!(scale(rect(10, 20, 20, 28)), rect(5, 5, 10, 7));
        assert_eq!(scale(rect(-3, -9, 10, 10)), rect(0, 0, 4, 1));
        assert_eq!(scale(rect(99, 79, 10, 10)), rect(49, 19, 1, 1));
        assert_eq!(scale(rect(100, 80, u32::MAX, u32::MAX)), rect(49, 19, 0, 0));
        assert_eq!(
            scale(rect(i32::MIN, i32::MIN, u32::MAX, u32::MAX)),
            rect(0, 0, 50, 20)
        );
        assert_eq!(scale(rect(1, 1, 0, 0)), rect(0, 0, 0, 0));
        assert_eq!(
            scale_element_rect(rect(2, 4, 6, 8), 0, 80, 50, 20),
            UiElementRect::default()
        );
    }

    #[test]
    fn populates_every_image_rect_from_the_native_rect() {
        let native = rect(10, 20, 20, 28);
        let mut elements = [element("e1", native), element("e2", rect(99, 79, 1, 1))];
        elements[0].image_rect = Some(UiElementRect::default());
        populate_element_image_rects(&mut elements, 100, 80, 50, 20);
        assert_eq!(elements[0].image_rect, Some(rect(5, 5, 10, 7)));
        assert_eq!(elements[0].rect, native);
        assert_eq!(elements[1].image_rect, Some(rect(49, 19, 1, 1)));
    }

    #[test]
    fn uses_center_aligned_bilinear_sampling_and_ignores_alpha() {
        let bgra = [0, 0, 0, 1, 0, 0, 100, 2, 0, 100, 0, 3, 100, 100, 100, 4];
        assert_eq!(resize_bgra_to_rgb(&bgra, [2, 2], [1, 1]), [50, 50, 25]);
    }

    #[test]
    fn encodes_a_scaled_jpeg() {
        let image =
            encode_observation_image(&frame(1920, 1080), &HybridObserveOptions::default(), &[])
                .expect("编码 JPEG");
        assert_eq!(image.format, ObservationImageFormat::Jpeg);
        assert_eq!(image.mime_type, "image/jpeg");
        assert_eq!((image.width, image.height), (1280, 720));
        assert_eq!((image.source_width, image.source_height), (1920, 1080));
        assert!(!image.annotated);
        let bytes = encoded_bytes(&image);
        assert!(bytes.starts_with(&[0xFF, 0xD8]));
        assert!(bytes.ends_with(&[0xFF, 0xD9]));
    }

    #[test]
    fn encodes_png_pixels_in_rgb_order() {
        let options = HybridObserveOptions {
            format: ObservationImageFormat::Png,
            ..HybridObserveOptions::default()
        };
        let mut capture = frame(3, 2);
        capture.bgra.extend_from_slice(&[42, 43]);
        let image = encode_observation_image(&capture, &options, &[]).expect("编码 PNG");
        assert_eq!(image.format, ObservationImageFormat::Png);
        assert_eq!(image.mime_type, "image/png");
        assert_eq!((image.width, image.height), (3, 2));
        let bytes = encoded_bytes(&image);
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(decode_png(&bytes), [61, 37, 19].repeat(6));
    }

    #[test]
    fn annotates_two_pixel_borders_and_element_ids_after_scaling() {
        let frame = frame(640, 400);
        let elements = [
            element("e12", rect(16, 16, 56, 44)),
            element("e2", rect(639, 399, u32::MAX, u32::MAX)),
        ];
        let mut options = HybridObserveOptions {
            format: ObservationImageFormat::Png,
            max_edge: 1,
            annotate_elements: false,
            ..HybridObserveOptions::default()
        };
        let plain = encode_observation_image(&frame, &options, &elements).expect("编码无标注 PNG");
        options.annotate_elements = true;
        let marked = encode_observation_image(&frame, &options, &elements).expect("编码标注 PNG");
        assert!(!plain.annotated);
        assert!(marked.annotated);
        assert_eq!((marked.width, marked.height), (320, 200));
        let plain = decode_png(&encoded_bytes(&plain));
        let marked = decode_png(&encoded_bytes(&marked));
        let pixel = |rgb: &[u8], x: usize, y: usize| rgb.as_chunks::<3>().0[y * 320 + x];
        assert_eq!(pixel(&plain, 8, 24), [61, 37, 19]);
        assert_eq!(pixel(&marked, 8, 24), MARK_COLORS[0]);
        assert_eq!(pixel(&marked, 9, 24), MARK_COLORS[0]);
        assert_eq!(pixel(&marked, 10, 24), pixel(&plain, 10, 24));
        assert_eq!(pixel(&marked, 11, 12), LABEL_INK); // e 的首个点亮像素
        assert_eq!(pixel(&marked, 18, 10), LABEL_INK); // 1 的首个点亮像素
        assert_eq!(pixel(&marked, 23, 10), LABEL_INK); // 2 的首个点亮像素
        assert_eq!(pixel(&marked, 319, 199), MARK_COLORS[1]);
    }

    #[test]
    fn clips_extreme_rectangles_on_a_single_pixel_frame() {
        let options = HybridObserveOptions {
            format: ObservationImageFormat::Png,
            ..HybridObserveOptions::default()
        };
        let elements = [
            element("e1", rect(i32::MIN, i32::MIN, u32::MAX, u32::MAX)),
            element("e2", rect(i32::MAX, i32::MAX, u32::MAX, u32::MAX)),
            element("e3", rect(-5, -5, 5, 5)),
        ];
        let image = encode_observation_image(&frame(1, 1), &options, &elements)
            .expect("编码单像素标注 PNG");
        assert_eq!(decode_png(&encoded_bytes(&image)), MARK_COLORS[0]);
    }

    #[test]
    fn rejects_empty_truncated_and_overflowing_frames() {
        let options = HybridObserveOptions::default();
        for (width, height) in [(0, 1), (1, 0), (2, 2), (u32::MAX, u32::MAX)] {
            let capture = CapturedFrame {
                width,
                height,
                bgra: vec![0; 15],
            };
            assert!(encode_observation_image(&capture, &options, &[]).is_err());
        }
    }
}
