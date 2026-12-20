//! Bộ rasterize ảnh chụp màn hình 100% Pure Rust đa nền tảng (Slice S7).
//!
//! Toàn bộ data model annotation nằm ở đây (không phụ thuộc GPUI) để UI editor
//! (`src/ui/screenshot_editor/`) và bộ rasterize dùng chung. Chữ tiếng Việt,
//! bong bóng chú thích và tem đánh số được vẽ bằng `ab_glyph` trên đúng byte
//! font Be Vietnam Pro đã nhúng trong `crate::ui::theme`, nên sắc nét giống
//! hệt trên Linux · Windows · macOS và không phụ thuộc font hệ điều hành.
//!
//! Mọi hàm công khai đều thuần tính toán trên `image::RgbaImage`; caller phải
//! chạy trên nền (`tokio::task::spawn_blocking`) để không chặn luồng UI GPUI.

use std::sync::OnceLock;

use ab_glyph::{Font, FontRef, Glyph, PxScale, ScaleFont};

/// Hình chữ nhật chọn vùng theo pixel ảnh gốc (`f32` để kéo thả mượt).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CropRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl CropRect {
    /// Đảo lại cực khi `w < 0` hoặc `h < 0` (kéo ngược từ phải/trái, dưới/lên).
    pub fn normalized(self) -> Self {
        let (x, w) = if self.w < 0.0 {
            (self.x + self.w, -self.w)
        } else {
            (self.x, self.w)
        };
        let (y, h) = if self.h < 0.0 {
            (self.y + self.h, -self.h)
        } else {
            (self.y, self.h)
        };
        Self { x, y, w, h }
    }

    /// Chuẩn hoá rồi kẹp toàn bộ vào biên ảnh `[0, img_w] × [0, img_h]`.
    pub fn clamped(self, img_w: f32, img_h: f32) -> Self {
        let r = self.normalized();
        let img_w = img_w.max(0.0);
        let img_h = img_h.max(0.0);
        let x1 = r.x.clamp(0.0, img_w);
        let y1 = r.y.clamp(0.0, img_h);
        let x2 = (r.x + r.w).clamp(0.0, img_w);
        let y2 = (r.y + r.h).clamp(0.0, img_h);
        Self {
            x: x1,
            y: y1,
            w: (x2 - x1).max(0.0),
            h: (y2 - y1).max(0.0),
        }
    }

    /// Biên nguyên đã kẹp: `(x, y, w, h)` pixel.
    pub fn to_u32_bounds(self, img_w: u32, img_h: u32) -> (u32, u32, u32, u32) {
        let r = self.clamped(img_w as f32, img_h as f32);
        (
            r.x.round().max(0.0) as u32,
            r.y.round().max(0.0) as u32,
            r.w.round().max(0.0) as u32,
            r.h.round().max(0.0) as u32,
        )
    }
}

/// Công cụ vẽ trong editor overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawTool {
    Select,
    Rect,
    Ellipse,
    Arrow,
    Line,
    Pen,
    Highlighter,
    Text,
    SpeechBubble,
    StepNumber,
    Blur,
}

impl DrawTool {
    /// Phím tắt đơn ký tự chuẩn ShareX của từng công cụ (chữ thường, không `Ctrl/Cmd`).
    pub fn shortcut(self) -> char {
        match self {
            DrawTool::Select => 'v',
            DrawTool::Rect => 'r',
            DrawTool::Ellipse => 'o',
            DrawTool::Arrow => 'a',
            DrawTool::Line => 'l',
            DrawTool::Pen => 'p',
            DrawTool::Highlighter => 'h',
            DrawTool::Text => 't',
            DrawTool::SpeechBubble => 's',
            DrawTool::StepNumber => 'n',
            DrawTool::Blur => 'b',
        }
    }

    /// Nhận diện từ phím đơn ký tự (`None` nếu không khớp công cụ nào).
    pub fn from_shortcut(key: char) -> Option<Self> {
        Some(match key.to_ascii_lowercase() {
            'v' => DrawTool::Select,
            'r' => DrawTool::Rect,
            'o' => DrawTool::Ellipse,
            'a' => DrawTool::Arrow,
            'l' => DrawTool::Line,
            'p' => DrawTool::Pen,
            'h' => DrawTool::Highlighter,
            't' => DrawTool::Text,
            's' => DrawTool::SpeechBubble,
            'n' => DrawTool::StepNumber,
            'b' => DrawTool::Blur,
            _ => return None,
        })
    }
}

/// Chế độ che nhạy cảm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlurMode {
    /// Ô vuông pixelate lấy trung bình màu trong mỗi block.
    Mosaic,
    /// Làm mờ hộp (2 lượt separable).
    BoxBlur,
}

/// Kiểu nền của bong bóng chú thích thoại.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BubbleStyle {
    /// Nền trắng, viền màu chọn, chữ đậm.
    Light,
    /// Nền màu chọn, chữ trắng/đen tự tương phản.
    Accent,
    /// Nền tối `#18181b`, viền màu chọn, chữ trắng.
    Dark,
}

impl BubbleStyle {
    /// Bộ ba `(nền, viền, chữ)` RGB 24-bit theo kiểu và màu chọn.
    pub fn palette(self, color_rgb: u32) -> (u32, u32, u32) {
        match self {
            BubbleStyle::Light => (0xffffff, color_rgb, 0x111827),
            BubbleStyle::Accent => (color_rgb, color_rgb, contrast_ink_rgb(color_rgb)),
            BubbleStyle::Dark => (0x18181b, color_rgb, 0xffffff),
        }
    }
}

/// Một nét vẽ chú thích hoàn chỉnh trên ảnh chụp (toạ độ pixel ảnh gốc).
#[derive(Clone, Debug, PartialEq)]
pub struct Annotation {
    pub id: u64,
    /// Màu nét vẽ `0xRRGGBB`.
    pub color_rgb: u32,
    /// Cỡ nét/chữ/tem: `0 = S`, `1 = M`, `2 = L`, `3 = XL`.
    pub size_level: u8,
    pub kind: AnnotationKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AnnotationKind {
    Rect { x1: f32, y1: f32, x2: f32, y2: f32 },
    Ellipse { x1: f32, y1: f32, x2: f32, y2: f32 },
    Arrow { x1: f32, y1: f32, x2: f32, y2: f32 },
    Line { x1: f32, y1: f32, x2: f32, y2: f32 },
    Pen { points: Vec<(f32, f32)> },
    Highlighter { points: Vec<(f32, f32)> },
    Text { x: f32, y: f32, text: String },
    SpeechBubble {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        tail_x: f32,
        tail_y: f32,
        text: String,
        style: BubbleStyle,
    },
    StepNumber {
        cx: f32,
        cy: f32,
        number: u32,
        tail: Option<(f32, f32)>,
    },
    Blur {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        mode: BlurMode,
        /// `0 = Nhẹ`, `1 = Vừa`, `2 = Mạnh`.
        strength: u8,
    },
}

/// Độ dày nét vẽ cơ bản theo cỡ (chưa nhân `scale_factor`).
pub fn stroke_width(size_level: u8) -> f32 {
    [2.5, 4.0, 7.0, 11.0][(size_level.min(3)) as usize]
}

/// Độ dày nét dạ quang theo cỡ (chưa nhân `scale_factor`).
pub fn highlighter_width(size_level: u8) -> f32 {
    [14.0, 22.0, 32.0, 44.0][(size_level.min(3)) as usize]
}

/// Cỡ chữ theo cỡ (chưa nhân `scale_factor`).
pub fn font_size(size_level: u8) -> f32 {
    [16.0, 21.0, 28.0, 36.0][(size_level.min(3)) as usize]
}

/// Bán kính tem đánh số theo cỡ (chưa nhân `scale_factor`).
pub fn step_radius(size_level: u8) -> f32 {
    [13.0, 16.0, 21.0, 26.0][(size_level.min(3)) as usize]
}

/// Màu chữ tương phản trên nền `bg_rgb` (sáng -> mực tối, đậm -> trắng).
#[inline]
pub fn contrast_ink_rgb(bg_rgb: u32) -> u32 {
    let r = ((bg_rgb >> 16) & 0xff) as f32;
    let g = ((bg_rgb >> 8) & 0xff) as f32;
    let b = (bg_rgb & 0xff) as f32;
    let lum = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0;
    if lum > 0.55 { 0x111827 } else { 0xffffff }
}

fn rgb_parts(rgb: u32) -> (u8, u8, u8) {
    (
        ((rgb >> 16) & 0xff) as u8,
        ((rgb >> 8) & 0xff) as u8,
        (rgb & 0xff) as u8,
    )
}

/// Hoà trộn alpha một pixel (kẹp biên an toàn, no-op ngoài ảnh).
#[inline]
fn blend_pixel(img: &mut image::RgbaImage, x: i32, y: i32, rgb: u32, alpha: f32) {
    if x < 0 || y < 0 || x >= img.width() as i32 || y >= img.height() as i32 {
        return;
    }
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let (r, g, b) = rgb_parts(rgb);
    let px = img.get_pixel_mut(x as u32, y as u32);
    let inv = 1.0 - a;
    px[0] = (px[0] as f32 * inv + r as f32 * a).round().clamp(0.0, 255.0) as u8;
    px[1] = (px[1] as f32 * inv + g as f32 * a).round().clamp(0.0, 255.0) as u8;
    px[2] = (px[2] as f32 * inv + b as f32 * a).round().clamp(0.0, 255.0) as u8;
    px[3] = (px[3] as f32 * inv + 255.0 * a).round().clamp(0.0, 255.0) as u8;
}

fn dist_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let dx = bx - ax;
    let dy = by - ay;
    let len2 = dx * dx + dy * dy;
    let t = if len2 <= f32::EPSILON {
        0.0
    } else {
        (((px - ax) * dx + (py - ay) * dy) / len2).clamp(0.0, 1.0)
    };
    let cx = ax + dx * t;
    let cy = ay + dy * t;
    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt()
}

/// Vẽ một đoạn thẳng capsule anti-aliased (mép mềm 1px).
fn draw_segment(
    img: &mut image::RgbaImage,
    a: (f32, f32),
    b: (f32, f32),
    width: f32,
    rgb: u32,
    alpha: f32,
) {
    let half = (width * 0.5).max(0.5);
    let pad = half + 1.0;
    let x0 = (a.0.min(b.0) - pad).floor() as i32;
    let x1 = (a.0.max(b.0) + pad).ceil() as i32;
    let y0 = (a.1.min(b.1) - pad).floor() as i32;
    let y1 = (a.1.max(b.1) + pad).ceil() as i32;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let d = dist_to_segment(x as f32 + 0.5, y as f32 + 0.5, a.0, a.1, b.0, b.1);
            let cov = (half + 0.5 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_pixel(img, x, y, rgb, alpha * cov);
            }
        }
    }
}

/// Vẽ polyline vào mặt nạ cục bộ rồi hoà trộn một lần — nét dạ quang giao nhau
/// không bị đậm gấp đôi tại cùng một stroke.
#[allow(clippy::too_many_arguments)]
fn draw_polyline_masked(
    img: &mut image::RgbaImage,
    points: &[(f32, f32)],
    width: f32,
    rgb: u32,
    alpha: f32,
) {
    if points.is_empty() {
        return;
    }
    let half = (width * 0.5).max(0.5);
    let pad = half + 2.0;
    let min_x = points.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
    let max_x = points.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
    let min_y = points.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
    let max_y = points.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
    let x0 = ((min_x - pad).floor() as i32).max(0);
    let y0 = ((min_y - pad).floor() as i32).max(0);
    let x1 = ((max_x + pad).ceil() as i32).min(img.width() as i32 - 1);
    let y1 = ((max_y + pad).ceil() as i32).min(img.height() as i32 - 1);
    if x1 < x0 || y1 < y0 {
        return;
    }
    let w = (x1 - x0 + 1) as usize;
    let h = (y1 - y0 + 1) as usize;
    let mut mask = vec![0.0f32; w * h];
    let segments: Vec<((f32, f32), (f32, f32))> = if points.len() == 1 {
        vec![(points[0], points[0])]
    } else {
        points.windows(2).map(|pair| (pair[0], pair[1])).collect()
    };
    for y in y0..=y1 {
        for x in x0..=x1 {
            let mut best = f32::INFINITY;
            for &(a, b) in &segments {
                let d = dist_to_segment(x as f32 + 0.5, y as f32 + 0.5, a.0, a.1, b.0, b.1);
                if d < best {
                    best = d;
                }
            }
            let cov = (half + 0.5 - best).clamp(0.0, 1.0);
            if cov > 0.0 {
                mask[(y - y0) as usize * w + (x - x0) as usize] = cov;
            }
        }
    }
    for y in y0..=y1 {
        for x in x0..=x1 {
            let cov = mask[(y - y0) as usize * w + (x - x0) as usize];
            if cov > 0.0 {
                blend_pixel(img, x, y, rgb, alpha * cov);
            }
        }
    }
}

/// Khoảng cách dấu tới mỗi cạnh tam giác (dương khi nằm trong).
fn tri_edge_dist(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let ex = b.0 - a.0;
    let ey = b.1 - a.1;
    let len = (ex * ex + ey * ey).sqrt().max(1e-4);
    // Cross(deg) có dấu theo chiều tam giác đã cho; caller đảo dấu theo hướng.
    (ex * (py - a.1) - ey * (px - a.0)) / len
}

/// Tô tam giác với mép mềm ~1px.
fn fill_triangle(img: &mut image::RgbaImage, a: (f32, f32), b: (f32, f32), c: (f32, f32), rgb: u32, alpha: f32) {
    let min_x = (a.0.min(b.0).min(c.0) - 1.5).floor() as i32;
    let max_x = (a.0.max(b.0).max(c.0) + 1.5).ceil() as i32;
    let min_y = (a.1.min(b.1).min(c.1) - 1.5).floor() as i32;
    let max_y = (a.1.max(b.1).max(c.1) + 1.5).ceil() as i32;
    // Hướng dấu trong: mẫu tại trọng tâm.
    let (gx, gy) = ((a.0 + b.0 + c.0) / 3.0, (a.1 + b.1 + c.1) / 3.0);
    let s1 = tri_edge_dist(gx, gy, a, b).signum();
    let s2 = tri_edge_dist(gx, gy, b, c).signum();
    let s3 = tri_edge_dist(gx, gy, c, a).signum();
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = (s1 * tri_edge_dist(px, py, a, b))
                .min(s2 * tri_edge_dist(px, py, b, c))
                .min(s3 * tri_edge_dist(px, py, c, a));
            let cov = (d + 0.5).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_pixel(img, x, y, rgb, alpha * cov);
            }
        }
    }
}

/// Khoảng cách dấu tới hình chữ nhật bo góc (âm khi nằm trong).
fn rounded_rect_sdf(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hw - r);
    let qy = (py - cy).abs() - (hh - r);
    let ax = qx.max(0.0);
    let ay = qy.max(0.0);
    (ax * ax + ay * ay).sqrt() + qx.max(qy).min(0.0) - r
}

// ---------------------------------------------------------------------------
// Font nhúng (OnceLock) + vẽ chữ bằng ab_glyph
// ---------------------------------------------------------------------------

fn bold_font() -> Option<&'static FontRef<'static>> {
    static FONT: OnceLock<Option<FontRef<'static>>> = OnceLock::new();
    FONT.get_or_init(|| FontRef::try_from_slice(crate::ui::theme::BE_VIETNAM_PRO_BOLD).ok())
        .as_ref()
}

fn regular_font() -> Option<&'static FontRef<'static>> {
    static FONT: OnceLock<Option<FontRef<'static>>> = OnceLock::new();
    FONT.get_or_init(|| FontRef::try_from_slice(crate::ui::theme::BE_VIETNAM_PRO_REGULAR).ok())
        .as_ref()
}

/// Đo bề ngang một dòng chữ tại cỡ `px_size` (pixel đã nhân scale).
fn measure_line_width(font: &FontRef<'_>, text: &str, px_size: f32) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let scale = PxScale::from(px_size);
    let scaled = font.as_scaled(scale);
    let mut width = 0.0f32;
    let mut prev: Option<ab_glyph::GlyphId> = None;
    for ch in text.chars() {
        let id = scaled.glyph_id(ch);
        if let Some(p) = prev {
            width += scaled.kern(p, id);
        }
        width += scaled.h_advance(id);
        prev = Some(id);
    }
    width
}

/// Bọc chữ theo bề ngang tối đa (`None` = không bọc), giữ nguyên xuống dòng `\n`.
fn wrap_text(font: &FontRef<'_>, text: &str, px_size: f32, max_width: Option<f32>) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for paragraph in text.split('\n') {
        if max_width.is_none() {
            lines.push(paragraph.to_string());
            continue;
        }
        let max_w = max_width.unwrap_or(f32::INFINITY);
        let mut current = String::new();
        for word in paragraph.split_whitespace() {
            let candidate = if current.is_empty() {
                word.to_string()
            } else {
                format!("{current} {word}")
            };
            if current.is_empty() || measure_line_width(font, &candidate, px_size) <= max_w {
                current = candidate;
            } else {
                lines.push(std::mem::take(&mut current));
                current = word.to_string();
            }
        }
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// Vẽ một dòng chữ đã biết bề ngang, căn theo `align_left` (top-left đích).
/// Trả về chiều cao đã dùng (để xếp dòng tiếp theo / tự mở rộng bong bóng).
#[allow(clippy::too_many_arguments)]
fn draw_text_line(
    img: &mut image::RgbaImage,
    font: &FontRef<'_>,
    text: &str,
    x: f32,
    y_top: f32,
    px_size: f32,
    rgb: u32,
    shadow: bool,
) -> f32 {
    let scale = PxScale::from(px_size);
    let scaled = font.as_scaled(scale);
    let line_height = scaled.height().max(px_size * 0.5);
    if text.trim().is_empty() {
        return line_height;
    }
    // Bố cục thủ công theo ab_glyph: glyph đặt tại baseline (`y_top + ascent`),
    // tiến bút theo `h_advance` + kerning cặp ký tự.
    let baseline_y = y_top + scaled.ascent();
    let mut glyphs: Vec<Glyph> = Vec::with_capacity(text.chars().count());
    let mut pen_x = x;
    let mut prev_id: Option<ab_glyph::GlyphId> = None;
    for ch in text.chars() {
        let id = scaled.glyph_id(ch);
        if let Some(prev) = prev_id {
            pen_x += scaled.kern(prev, id);
        }
        glyphs.push(Glyph {
            id,
            scale,
            position: ab_glyph::point(pen_x, baseline_y),
        });
        pen_x += scaled.h_advance(id);
        prev_id = Some(id);
    }
    let passes: [(f32, f32, u32, f32); 2] = if shadow {
        [(1.5, 1.5, 0x000000, 0.55), (0.0, 0.0, rgb, 1.0)]
    } else {
        [(0.0, 0.0, rgb, 1.0), (0.0, 0.0, rgb, 0.0)]
    };
    for &(ox, oy, col, base_alpha) in &passes {
        if base_alpha <= 0.0 {
            continue;
        }
        for g in &glyphs {
            let shifted = Glyph {
                id: g.id,
                scale: g.scale,
                position: ab_glyph::point(g.position.x + ox, g.position.y + oy),
            };
            if let Some(outlined) = font.outline_glyph(shifted) {
                // Callback của ab_glyph cho toạ độ cục bộ trong `px_bounds`
                // (0..w, 0..h) — phải cộng góc trái-trên tuyệt đối của glyph.
                let b = outlined.px_bounds();
                let (ox0, oy0) = (b.min.x.round() as i32, b.min.y.round() as i32);
                outlined.draw(|gx: u32, gy: u32, v: f32| {
                    blend_pixel(
                        img,
                        gx as i32 + ox0,
                        gy as i32 + oy0,
                        col,
                        base_alpha * v.clamp(0.0, 1.0),
                    );
                });
            }
        }
    }
    line_height
}

/// Vẽ chữ đa dòng từ góc trái-trên `(x, y)`; tự bọc nếu có `max_width`.
/// Trả về tổng chiều cao đã vẽ.
#[allow(clippy::too_many_arguments)]
fn draw_text_block(
    img: &mut image::RgbaImage,
    font: &FontRef<'_>,
    text: &str,
    x: f32,
    y: f32,
    px_size: f32,
    rgb: u32,
    max_width: Option<f32>,
    shadow: bool,
) -> f32 {
    let scaled = font.as_scaled(PxScale::from(px_size));
    let line_height = scaled.height().max(px_size * 0.5);
    let lines = wrap_text(font, text, px_size, max_width);
    let mut cy = y;
    for line in &lines {
        draw_text_line(img, font, line, x, cy, px_size, rgb, shadow);
        cy += line_height;
    }
    cy - y
}

// ---------------------------------------------------------------------------
// Blur / Mosaic
// ---------------------------------------------------------------------------

fn mosaic_block_px(strength: u8, scale: f32) -> i32 {
    let base = [8.0f32, 14.0, 22.0][(strength.min(2)) as usize];
    ((base * scale).round() as i32).max(1)
}

fn box_blur_radius_px(strength: u8, scale: f32) -> i32 {
    let base = [5.0f32, 10.0, 18.0][(strength.min(2)) as usize];
    ((base * scale).round() as i32).max(1)
}

/// Áp Mosaic lên hình chữ nhật `(x0, y0, x1, y1)` đã kẹp trong ảnh.
fn apply_mosaic(img: &mut image::RgbaImage, x0: i32, y0: i32, x1: i32, y1: i32, block: i32) {
    let block = block.max(1);
    let mut by = y0;
    while by < y1 {
        let ey = (by + block).min(y1);
        let mut bx = x0;
        while bx < x1 {
            let ex = (bx + block).min(x1);
            let (mut sr, mut sg, mut sb, mut sa, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
            for y in by..ey {
                for x in bx..ex {
                    let p = img.get_pixel(x as u32, y as u32);
                    sr += p[0] as u64;
                    sg += p[1] as u64;
                    sb += p[2] as u64;
                    sa += p[3] as u64;
                    n += 1;
                }
            }
            // Block luôn ≥1×1 pixel theo vòng lặp ngoài nên `n ≥ 1`.
            debug_assert!(n >= 1);
            let avg = image::Rgba([
                (sr / n) as u8,
                (sg / n) as u8,
                (sb / n) as u8,
                (sa / n) as u8,
            ]);
            for y in by..ey {
                for x in bx..ex {
                    img.put_pixel(x as u32, y as u32, avg);
                }
            }
            bx = ex;
        }
        by = ey;
    }
}

/// Box blur separable (ngang rồi dọc) chỉ trong hình chữ nhật đã kẹp.
fn apply_box_blur(img: &mut image::RgbaImage, x0: i32, y0: i32, x1: i32, y1: i32, radius: i32) {
    let w = (x1 - x0).max(0) as usize;
    let h = (y1 - y0).max(0) as usize;
    if w == 0 || h == 0 || radius <= 0 {
        return;
    }
    let mut src: Vec<[f32; 4]> = Vec::with_capacity(w * h);
    for y in y0..y1 {
        for x in x0..x1 {
            let p = img.get_pixel(x as u32, y as u32);
            src.push([p[0] as f32, p[1] as f32, p[2] as f32, p[3] as f32]);
        }
    }
    let idx = |x: usize, y: usize| y * w + x;
    let mut tmp = vec![[0.0f32; 4]; w * h];
    let win = (2 * radius + 1) as f32;
    // Lượt ngang.
    for y in 0..h {
        for ch in 0..4 {
            let mut acc = 0.0f32;
            for k in -radius..=radius {
                let sx = k.clamp(0, w as i32 - 1) as usize;
                acc += src[idx(sx, y)][ch];
            }
            tmp[idx(0, y)][ch] = acc / win;
            for x in 1..w {
                let xa = (x as i32 - radius - 1).clamp(0, w as i32 - 1) as usize;
                let xb = (x as i32 + radius).clamp(0, w as i32 - 1) as usize;
                acc += src[idx(xb, y)][ch] - src[idx(xa, y)][ch];
                tmp[idx(x, y)][ch] = acc / win;
            }
        }
    }
    // Lượt dọc, ghi thẳng về ảnh.
    let mut out = vec![[0.0f32; 4]; w * h];
    for x in 0..w {
        for ch in 0..4 {
            let mut acc = 0.0f32;
            for k in -radius..=radius {
                let sy = k.clamp(0, h as i32 - 1) as usize;
                acc += tmp[idx(x, sy)][ch];
            }
            out[idx(x, 0)][ch] = acc / win;
            for y in 1..h {
                let ya = (y as i32 - radius - 1).clamp(0, h as i32 - 1) as usize;
                let yb = (y as i32 + radius).clamp(0, h as i32 - 1) as usize;
                acc += tmp[idx(x, yb)][ch] - tmp[idx(x, ya)][ch];
                out[idx(x, y)][ch] = acc / win;
            }
        }
    }
    for y in 0..h {
        for x in 0..w {
            let v = out[idx(x, y)];
            img.put_pixel(
                (x0 as usize + x) as u32,
                (y0 as usize + y) as u32,
                image::Rgba([
                    v[0].round().clamp(0.0, 255.0) as u8,
                    v[1].round().clamp(0.0, 255.0) as u8,
                    v[2].round().clamp(0.0, 255.0) as u8,
                    v[3].round().clamp(0.0, 255.0) as u8,
                ]),
            );
        }
    }
}

/// Áp một pass blur lên vùng đã cho trên ảnh đích (toạ độ ảnh đích).
fn apply_blur_pass(
    img: &mut image::RgbaImage,
    rect_out: (i32, i32, i32, i32),
    mode: BlurMode,
    strength: u8,
    scale: f32,
) {
    let (x0, y0, x1, y1) = (
        rect_out.0.max(0),
        rect_out.1.max(0),
        rect_out.2.min(img.width() as i32),
        rect_out.3.min(img.height() as i32),
    );
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    match mode {
        BlurMode::Mosaic => apply_mosaic(img, x0, y0, x1, y1, mosaic_block_px(strength, scale)),
        BlurMode::BoxBlur => {
            let r = box_blur_radius_px(strength, scale);
            // 2 lượt box blur xấp xỉ mượt Gaussian, bảo đảm che kín nội dung nhạy cảm.
            apply_box_blur(img, x0, y0, x1, y1, r);
            apply_box_blur(img, x0, y0, x1, y1, r);
        }
    }
}

/// Ảnh xem trước nhanh cho canvas: cắt vùng `rect` (pixel ảnh gốc) rồi áp
/// Mosaic/BoxBlur theo `mode`/`strength`. `None` khi vùng rỗng.
pub fn compute_blur_preview_rgba(
    screen: &image::RgbaImage,
    rect: CropRect,
    mode: BlurMode,
    strength: u8,
    scale_factor: f32,
) -> Option<image::RgbaImage> {
    let (cx, cy, cw, ch) = rect.to_u32_bounds(screen.width(), screen.height());
    if cw == 0 || ch == 0 {
        return None;
    }
    let mut sub = image::imageops::crop_imm(screen, cx, cy, cw, ch).to_image();
    let sf = scale_factor.max(1.0);
    apply_blur_pass(&mut sub, (0, 0, cw as i32, ch as i32), mode, strength, sf);
    Some(sub)
}

// ---------------------------------------------------------------------------
// Vẽ từng loại annotation (toạ độ đã trừ gốc cắt, đơn vị pixel ảnh đích)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn draw_rect_outline(
    img: &mut image::RgbaImage,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    width: f32,
    rgb: u32,
) {
    let (rx0, ry0) = (x1.min(x2), y1.min(y2));
    let (rx1, ry1) = (x1.max(x2), y1.max(y2));
    let half = (width * 0.5).max(0.5);
    let pad = half + 1.5;
    let ix0 = (rx0 - pad).floor() as i32;
    let ix1 = (rx1 + pad).ceil() as i32;
    let iy0 = (ry0 - pad).floor() as i32;
    let iy1 = (ry1 + pad).ceil() as i32;
    let corners = [(rx0, ry0), (rx1, ry0), (rx1, ry1), (rx0, ry1)];
    for y in iy0..=iy1 {
        for x in ix0..=ix1 {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut best = f32::INFINITY;
            for i in 0..4 {
                let a = corners[i];
                let b = corners[(i + 1) % 4];
                best = best.min(dist_to_segment(px, py, a.0, a.1, b.0, b.1));
            }
            let cov = (half + 0.5 - best).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_pixel(img, x, y, rgb, cov);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_ellipse_outline(
    img: &mut image::RgbaImage,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    width: f32,
    rgb: u32,
) {
    let cx = (x1 + x2) * 0.5;
    let cy = (y1 + y2) * 0.5;
    let rx = ((x2 - x1) * 0.5).abs().max(0.5);
    let ry = ((y2 - y1) * 0.5).abs().max(0.5);
    let half = (width * 0.5).max(0.5);
    let pad = half + 2.0;
    let ix0 = (cx - rx - pad).floor() as i32;
    let ix1 = (cx + rx + pad).ceil() as i32;
    let iy0 = (cy - ry - pad).floor() as i32;
    let iy1 = (cy + ry + pad).ceil() as i32;
    let min_r = rx.min(ry);
    for y in iy0..=iy1 {
        for x in ix0..=ix1 {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let q = (((px - cx) / rx).powi(2) + ((py - cy) / ry).powi(2)).sqrt();
            let approx_dist = (q - 1.0).abs() * min_r;
            let cov = (half + 0.6 - approx_dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_pixel(img, x, y, rgb, cov);
            }
        }
    }
}

fn draw_arrow(
    img: &mut image::RgbaImage,
    a: (f32, f32),
    b: (f32, f32),
    width: f32,
    rgb: u32,
) {
    draw_segment(img, a, b, width, rgb, 1.0);
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1.0 {
        return;
    }
    let (ux, uy) = (dx / len, dy / len);
    let head_len = (width * 4.0).clamp(14.0, 46.0).min(len.max(6.0));
    let head_half = head_len * 0.42;
    let base = (b.0 - ux * head_len, b.1 - uy * head_len);
    let p1 = (base.0 - uy * head_half, base.1 + ux * head_half);
    let p2 = (base.0 + uy * head_half, base.1 - ux * head_half);
    fill_triangle(img, b, p1, p2, rgb, 1.0);
}

/// Vẽ thân bong bóng bo góc + viền + đuôi tam giác; trả hộp đã mở rộng theo chữ.
#[allow(clippy::too_many_arguments)]
fn draw_speech_bubble(
    img: &mut image::RgbaImage,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    tail: (f32, f32),
    text: &str,
    style: BubbleStyle,
    color_rgb: u32,
    size_level: u8,
    sf: f32,
) {
    let Some(font) = bold_font() else { return };
    let px_size = font_size(size_level) * sf;
    let pad = 10.0 * sf;
    let inner_w = (w - pad * 2.0).max(24.0 * sf);
    let lines = wrap_text(font, text, px_size, Some(inner_w));
    let scaled = font.as_scaled(PxScale::from(px_size));
    let line_height = scaled.height().max(px_size * 0.5);
    let need_h = lines.len() as f32 * line_height + pad * 2.0;
    let h_eff = h.max(need_h);
    let (bg, border, ink) = style.palette(color_rgb);
    let border_w = (2.0 * sf).max(1.0);
    let radius = (10.0 * sf).min(w * 0.5).min(h_eff * 0.5);

    // Đuôi: tam giác từ điểm gần nhất trên chu vi thân tới đầu đuôi.
    let near = (
        tail.0.clamp(x, x + w),
        tail.1.clamp(y, y + h_eff),
    );
    let tail_outside = tail.0 < x || tail.0 > x + w || tail.1 < y || tail.1 > y + h_eff;
    let base_half = 14.0 * sf;
    let (b1, b2) = if tail_outside {
        // Cạnh gần nhất thắng theo khoảng cách tới 4 cạnh.
        let d_top = (tail.1 - y).abs();
        let d_bot = (tail.1 - (y + h_eff)).abs();
        let d_left = (tail.0 - x).abs();
        let d_right = (tail.0 - (x + w)).abs();
        let m = d_top.min(d_bot).min(d_left).min(d_right);
        if m == d_top {
            ((near.0 - base_half, y), (near.0 + base_half, y))
        } else if m == d_bot {
            ((near.0 - base_half, y + h_eff), (near.0 + base_half, y + h_eff))
        } else if m == d_left {
            ((x, near.1 - base_half), (x, near.1 + base_half))
        } else {
            ((x + w, near.1 - base_half), (x + w, near.1 + base_half))
        }
    } else {
        (near, near)
    };
    if tail_outside {
        fill_triangle(img, tail, b1, b2, bg, 1.0);
    }

    // Thân: nền + vành viền theo SDF bo góc.
    let (cx, cy, hw, hh) = (x + w * 0.5, y + h_eff * 0.5, w * 0.5, h_eff * 0.5);
    let pad_px = border_w + 2.0;
    let ix0 = (x - pad_px).floor() as i32;
    let ix1 = (x + w + pad_px).ceil() as i32;
    let iy0 = (y - pad_px).floor() as i32;
    let iy1 = (y + h_eff + pad_px).ceil() as i32;
    for yy in iy0..=iy1 {
        for xx in ix0..=ix1 {
            let d = rounded_rect_sdf(xx as f32 + 0.5, yy as f32 + 0.5, cx, cy, hw, hh, radius);
            if d <= 0.5 {
                let cov = (0.5 - d).clamp(0.0, 1.0);
                let col = if d > -border_w { border } else { bg };
                blend_pixel(img, xx, yy, col, cov);
            }
        }
    }
    if tail_outside {
        draw_segment(img, tail, b1, border_w, border, 1.0);
        draw_segment(img, tail, b2, border_w, border, 1.0);
    }

    // Chữ căn gọn trong thân.
    let _ = draw_text_block(
        img,
        font,
        text,
        x + pad,
        y + pad,
        px_size,
        ink,
        Some(inner_w),
        false,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_step_number(
    img: &mut image::RgbaImage,
    cx: f32,
    cy: f32,
    number: u32,
    tail: Option<(f32, f32)>,
    color_rgb: u32,
    size_level: u8,
    sf: f32,
) {
    let r = step_radius(size_level) * sf;
    let w = stroke_width(size_level) * sf;
    if let Some(t) = tail {
        draw_segment(img, (cx, cy), t, (w * 0.7).max(2.0 * sf), color_rgb, 1.0);
    }
    let ring = 2.5 * sf;
    let ext = r + ring + 1.5;
    let ix0 = (cx - ext).floor() as i32;
    let ix1 = (cx + ext).ceil() as i32;
    let iy0 = (cy - ext).floor() as i32;
    let iy1 = (cy + ext).ceil() as i32;
    for y in iy0..=iy1 {
        for x in ix0..=ix1 {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let d = (dx * dx + dy * dy).sqrt();
            if d <= r + ring + 0.5 {
                let cov = (r + ring + 0.5 - d).clamp(0.0, 1.0);
                blend_pixel(img, x, y, 0xffffff, cov);
            }
            if d <= r + 0.5 {
                let cov = (r + 0.5 - d).clamp(0.0, 1.0);
                blend_pixel(img, x, y, color_rgb, cov);
            }
        }
    }
    // Chữ số căn giữa tuyệt đối, co cỡ nếu số 2 chữ số tràn tem.
    let Some(font) = bold_font() else { return };
    let label = number.to_string();
    let mut px_size = (r * 1.05).max(8.0 * sf);
    let max_w = r * 1.45;
    let w_text = measure_line_width(font, &label, px_size);
    if w_text > max_w && w_text > 0.0 {
        px_size *= max_w / w_text;
    }
    let w_text = measure_line_width(font, &label, px_size);
    let scaled = font.as_scaled(PxScale::from(px_size));
    let text_h = scaled.height().max(px_size * 0.5);
    let ix = cx - w_text * 0.5;
    let iy = cy - text_h * 0.5;
    let ink = contrast_ink_rgb(color_rgb);
    let _ = draw_text_line(img, font, &label, ix, iy, px_size, ink, false);
}

/// Rasterize vùng chọn + toàn bộ annotation thành ảnh đích.
///
/// `crop` và mọi annotation dùng pixel ảnh gốc; `scale_factor` nhân thêm
/// độ dày nét/cỡ chữ trên màn hình HiDPI để khớp 1:1 với overlay.
pub fn rasterize_selection(
    screen: &image::RgbaImage,
    crop: CropRect,
    annotations: &[Annotation],
    scale_factor: f32,
) -> image::RgbaImage {
    if screen.width() == 0 || screen.height() == 0 {
        return image::RgbaImage::new(1, 1);
    }
    let sf = scale_factor.max(1.0);
    let (cx, cy, cw, ch) = if crop.w <= 0.0 || crop.h <= 0.0 {
        (0, 0, screen.width(), screen.height())
    } else {
        let b = crop.to_u32_bounds(screen.width(), screen.height());
        if b.2 == 0 || b.3 == 0 {
            (
                b.0.min(screen.width().saturating_sub(1)),
                b.1.min(screen.height().saturating_sub(1)),
                1,
                1,
            )
        } else {
            b
        }
    };
    let mut out = image::imageops::crop_imm(screen, cx, cy, cw, ch).to_image();
    let (ox, oy) = (cx as f32, cy as f32);
    let w = cw as i32;
    let h = ch as i32;

    // Bước 2: pass Blur trước — chỉ ảnh hưởng nền gốc.
    for ann in annotations {
        if let AnnotationKind::Blur {
            x1,
            y1,
            x2,
            y2,
            mode,
            strength,
        } = &ann.kind
        {
            let rx0 = (*x1 - ox).min(*x2 - ox);
            let ry0 = (*y1 - oy).min(*y2 - oy);
            let rx1 = (*x1 - ox).max(*x2 - ox);
            let ry1 = (*y1 - oy).max(*y2 - oy);
            apply_blur_pass(
                &mut out,
                (
                    rx0.floor() as i32,
                    ry0.floor() as i32,
                    rx1.ceil() as i32,
                    ry1.ceil() as i32,
                ),
                *mode,
                *strength,
                sf,
            );
            let _ = (w, h);
        }
    }

    // Bước 3: vector còn lại theo thứ tự z-order.
    for ann in annotations {
        let rgb = ann.color_rgb;
        let sw = stroke_width(ann.size_level) * sf;
        match &ann.kind {
            AnnotationKind::Blur { .. } => {}
            AnnotationKind::Rect { x1, y1, x2, y2 } => {
                draw_rect_outline(&mut out, x1 - ox, y1 - oy, x2 - ox, y2 - oy, sw, rgb);
            }
            AnnotationKind::Ellipse { x1, y1, x2, y2 } => {
                draw_ellipse_outline(&mut out, x1 - ox, y1 - oy, x2 - ox, y2 - oy, sw, rgb);
            }
            AnnotationKind::Line { x1, y1, x2, y2 } => {
                draw_segment(&mut out, (x1 - ox, y1 - oy), (x2 - ox, y2 - oy), sw, rgb, 1.0);
            }
            AnnotationKind::Arrow { x1, y1, x2, y2 } => {
                draw_arrow(&mut out, (x1 - ox, y1 - oy), (x2 - ox, y2 - oy), sw, rgb);
            }
            AnnotationKind::Pen { points } => {
                let pts: Vec<(f32, f32)> =
                    points.iter().map(|p| (p.0 - ox, p.1 - oy)).collect();
                if pts.len() == 1 {
                    draw_segment(&mut out, pts[0], pts[0], sw, rgb, 1.0);
                } else {
                    for seg in pts.windows(2) {
                        draw_segment(&mut out, seg[0], seg[1], sw, rgb, 1.0);
                    }
                }
            }
            AnnotationKind::Highlighter { points } => {
                let pts: Vec<(f32, f32)> =
                    points.iter().map(|p| (p.0 - ox, p.1 - oy)).collect();
                draw_polyline_masked(
                    &mut out,
                    &pts,
                    highlighter_width(ann.size_level) * sf,
                    rgb,
                    0.36,
                );
            }
            AnnotationKind::Text { x, y, text } => {
                if text.trim().is_empty() {
                    continue;
                }
                if let Some(font) = bold_font() {
                    let _ = draw_text_block(
                        &mut out,
                        font,
                        text,
                        x - ox,
                        y - oy,
                        font_size(ann.size_level) * sf,
                        rgb,
                        None,
                        true,
                    );
                }
            }
            AnnotationKind::SpeechBubble {
                x,
                y,
                w: bw,
                h: bh,
                tail_x,
                tail_y,
                text,
                style,
            } => {
                draw_speech_bubble(
                    &mut out,
                    x - ox,
                    y - oy,
                    (*bw).max(1.0),
                    (*bh).max(1.0),
                    (tail_x - ox, tail_y - oy),
                    text,
                    *style,
                    rgb,
                    ann.size_level,
                    sf,
                );
            }
            AnnotationKind::StepNumber {
                cx: scx,
                cy: scy,
                number,
                tail,
            } => {
                draw_step_number(
                    &mut out,
                    scx - ox,
                    scy - oy,
                    *number,
                    tail.map(|t| (t.0 - ox, t.1 - oy)),
                    rgb,
                    ann.size_level,
                    sf,
                );
            }
        }
    }
    out
}

/// Lượt font dự phòng tham chiếu để linker giữ nhánh Regular (Text mảnh tương lai).
#[allow(dead_code)]
fn _regular_font_ref() -> Option<&'static FontRef<'static>> {
    regular_font()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient_image(w: u32, h: u32) -> image::RgbaImage {
        let mut img = image::RgbaImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                img.put_pixel(
                    x,
                    y,
                    image::Rgba([
                        ((x * 255 / w.max(1)) as u8),
                        ((y * 255 / h.max(1)) as u8),
                        (((x + y) * 255 / (w + h).max(1)) as u8),
                        255,
                    ]),
                );
            }
        }
        img
    }

    fn white_image(w: u32, h: u32) -> image::RgbaImage {
        image::RgbaImage::from_pixel(w, h, image::Rgba([255, 255, 255, 255]))
    }

    fn count_not_white(img: &image::RgbaImage, x0: u32, y0: u32, x1: u32, y1: u32) -> u32 {
        let mut n = 0u32;
        for y in y0..y1.min(img.height()) {
            for x in x0..x1.min(img.width()) {
                let p = img.get_pixel(x, y);
                if p[0] != 255 || p[1] != 255 || p[2] != 255 {
                    n += 1;
                }
            }
        }
        n
    }

    #[test]
    fn crop_rect_normalizes_and_clamps_to_image_bounds() {
        let r = CropRect { x: 50.0, y: 40.0, w: -30.0, h: -15.0 }.normalized();
        assert_eq!(r, CropRect { x: 20.0, y: 25.0, w: 30.0, h: 15.0 });
        let c = CropRect { x: -10.0, y: 90.0, w: 500.0, h: 500.0 }.clamped(100.0, 120.0);
        assert_eq!(c.x, 0.0);
        assert_eq!(c.y, 90.0);
        assert_eq!(c.w, 100.0);
        assert_eq!(c.h, 30.0);
        assert_eq!(
            CropRect { x: 10.4, y: 5.6, w: 20.2, h: 9.8 }.to_u32_bounds(100, 100),
            (10, 6, 20, 10)
        );
        // Vùng nằm ngoài ảnh hoàn toàn -> bề ngang 0 sau kẹp.
        let outside = CropRect { x: 500.0, y: 0.0, w: 40.0, h: 10.0 }.clamped(100.0, 100.0);
        assert_eq!(outside.w, 0.0);
    }

    #[test]
    fn rasterize_mosaic_and_box_blur_modify_region_without_out_of_bounds() {
        let screen = gradient_image(64, 64);
        let mosaic = vec![Annotation {
            id: 1,
            color_rgb: 0xef4444,
            size_level: 1,
            kind: AnnotationKind::Blur {
                x1: 8.0,
                y1: 8.0,
                x2: 40.0,
                y2: 40.0,
                mode: BlurMode::Mosaic,
                strength: 2,
            },
        }];
        let out = rasterize_selection(&screen, CropRect { x: 0.0, y: 0.0, w: 64.0, h: 64.0 }, &mosaic, 1.0);
        assert_eq!(out.dimensions(), (64, 64));
        // Trong vùng: block đầu tiên đồng nhất hoàn toàn (pixel kề bằng nhau).
        assert_eq!(out.get_pixel(10, 10), out.get_pixel(11, 11));
        // Ngoài vùng: giữ nguyên pixel gốc.
        assert_eq!(out.get_pixel(50, 50), screen.get_pixel(50, 50));
        assert_eq!(out.get_pixel(2, 2), screen.get_pixel(2, 2));

        let blur = vec![Annotation {
            id: 2,
            color_rgb: 0xef4444,
            size_level: 1,
            kind: AnnotationKind::Blur {
                x1: 8.0,
                y1: 8.0,
                x2: 40.0,
                y2: 40.0,
                mode: BlurMode::BoxBlur,
                strength: 2,
            },
        }];
        let out2 = rasterize_selection(&screen, CropRect { x: 0.0, y: 0.0, w: 64.0, h: 64.0 }, &blur, 1.0);
        assert_ne!(out2.get_pixel(25, 25), screen.get_pixel(25, 25));
        assert_eq!(out2.get_pixel(60, 4), screen.get_pixel(60, 4));

        // Xem trước cho canvas: cùng vùng, không tràn biên khi vùng sát mép.
        let preview = compute_blur_preview_rgba(
            &screen,
            CropRect { x: 55.0, y: 55.0, w: 40.0, h: 40.0 },
            BlurMode::Mosaic,
            1,
            1.0,
        )
        .expect("preview không được None");
        assert_eq!(preview.dimensions(), (9, 9));
    }

    #[test]
    fn rasterize_shapes_rect_ellipse_arrow_line_pen_highlighter() {
        let screen = white_image(160, 140);
        let crop = CropRect { x: 0.0, y: 0.0, w: 160.0, h: 140.0 };
        let red = 0xef4444u32;
        let anns = vec![
            Annotation { id: 1, color_rgb: red, size_level: 1, kind: AnnotationKind::Rect { x1: 10.0, y1: 10.0, x2: 50.0, y2: 40.0 } },
            Annotation { id: 2, color_rgb: 0x0ea5e9, size_level: 1, kind: AnnotationKind::Ellipse { x1: 70.0, y1: 10.0, x2: 110.0, y2: 40.0 } },
            Annotation { id: 3, color_rgb: 0xaf4444, size_level: 1, kind: AnnotationKind::Line { x1: 10.0, y1: 70.0, x2: 50.0, y2: 70.0 } },
            Annotation { id: 4, color_rgb: 0x22c55e, size_level: 1, kind: AnnotationKind::Arrow { x1: 70.0, y1: 70.0, x2: 110.0, y2: 70.0 } },
            Annotation { id: 5, color_rgb: 0x111827, size_level: 1, kind: AnnotationKind::Pen { points: vec![(10.0, 100.0), (30.0, 115.0), (50.0, 100.0)] } },
            Annotation { id: 6, color_rgb: 0xeab308, size_level: 1, kind: AnnotationKind::Highlighter { points: vec![(70.0, 105.0), (110.0, 105.0)] } },
        ];
        let out = rasterize_selection(&screen, crop, &anns, 1.0);
        let is_color = |p: &image::Rgba<u8>, rgb: u32| -> bool {
            p[0] == ((rgb >> 16) & 0xff) as u8
                && p[1] == ((rgb >> 8) & 0xff) as u8
                && p[2] == (rgb & 0xff) as u8
        };
        // Viền Rect trên (y=10) và Ellipse đỉnh (90, 10).
        assert!(is_color(out.get_pixel(30, 10), red), "rect border");
        assert!(is_color(out.get_pixel(90, 10), 0x0ea5e9), "ellipse border");
        // Thân Line và thân Arrow.
        assert!(is_color(out.get_pixel(30, 70), 0xaf4444), "line body");
        assert!(is_color(out.get_pixel(90, 70), 0x22c55e), "arrow body");
        // Điểm đỉnh Pen.
        assert!(is_color(out.get_pixel(30, 115), 0x111827), "pen point");
        // Dạ quang: hoà trộn bán trong suốt — khác trắng và khác màu đặc.
        let hl = out.get_pixel(90, 105);
        assert!(hl[0] != 255 || hl[1] != 255, "highlighter phải khác nền");
        assert!(!is_color(hl, 0xeab308), "highlighter không được đậm đặc");
        // Cắt vùng con: toạ độ annotation dịch theo gốc cắt.
        let sub = rasterize_selection(
            &screen,
            CropRect { x: 60.0, y: 60.0, w: 60.0, h: 60.0 },
            &anns,
            1.0,
        );
        assert_eq!(sub.dimensions(), (60, 60));
        assert!(is_color(sub.get_pixel(30, 10), 0x22c55e), "arrow dịch gốc cắt");
    }

    #[test]
    fn rasterize_vietnamese_text_speech_bubble_and_step_number_render_glyphs() {
        let screen = white_image(280, 200);
        let crop = CropRect { x: 0.0, y: 0.0, w: 280.0, h: 200.0 };
        let anns = vec![
            Annotation {
                id: 1,
                color_rgb: 0x111827,
                size_level: 2,
                kind: AnnotationKind::Text {
                    x: 12.0,
                    y: 12.0,
                    text: "Tiếng Việt có dấu 123".to_string(),
                },
            },
            Annotation {
                id: 2,
                color_rgb: 0xef4444,
                size_level: 1,
                kind: AnnotationKind::SpeechBubble {
                    x: 12.0,
                    y: 70.0,
                    w: 150.0,
                    h: 60.0,
                    tail_x: 60.0,
                    tail_y: 160.0,
                    text: "Chú thích 12".to_string(),
                    style: BubbleStyle::Accent,
                },
            },
            Annotation {
                id: 3,
                color_rgb: 0x0ea5e9,
                size_level: 1,
                kind: AnnotationKind::StepNumber { cx: 220.0, cy: 40.0, number: 1, tail: None },
            },
            Annotation {
                id: 4,
                color_rgb: 0x0ea5e9,
                size_level: 1,
                kind: AnnotationKind::StepNumber { cx: 220.0, cy: 100.0, number: 12, tail: Some((200.0, 140.0)) },
            },
        ];
        let out = rasterize_selection(&screen, crop, &anns, 1.0);
        // Chữ tiếng Việt có dấu vẽ ra lượng lớn pixel mực.
        let text_px = count_not_white(&out, 8, 8, 270, 55);
        assert!(text_px > 80, "text glyph pixels = {text_px}");
        // Đuôi bong bóng: điểm gần đầu đuôi đã tô nền Accent (đỏ).
        let tail_px = out.get_pixel(60, 150);
        assert!(
            tail_px[0] > 180 && tail_px[1] < 120,
            "bubble tail pixel = {tail_px:?}"
        );
        // Thân bong bóng nền đỏ, chữ bên trong có pixel trắng khác nền.
        let body_px = out.get_pixel(20, 78);
        assert!(body_px[0] > 180, "bubble body = {body_px:?}");
        // Tem số 1: tâm tem màu chọn, vành trắng quanh tem.
        let c1 = out.get_pixel(228, 40);
        assert!(c1[2] > 180, "step1 fill = {c1:?}");
        // Tem số 12: trong hình tròn có pixel mực chữ (trắng trên nền xanh đậm).
        let mut ink = 0u32;
        for y in 88..112 {
            for x in 208..232 {
                let p = out.get_pixel(x, y);
                if p[0] > 200 && p[1] > 200 && p[2] > 200 {
                    ink += 1;
                }
            }
        }
        assert!(ink > 4, "step12 digit pixels = {ink}");
        // Đuôi tem 12 nối ra ngoài: pixel tại trung điểm đoạn đuôi có màu tem.
        let mid = out.get_pixel(210, 120);
        assert!(mid[2] > 120 && mid[0] < 150, "step tail = {mid:?}");
    }
}
