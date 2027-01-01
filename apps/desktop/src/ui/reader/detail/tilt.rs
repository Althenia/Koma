//! Physical 3D-tilted book jacket renderer for the Book hero.
//!
//! GPUI 0.3.0 paints images strictly axis-aligned (`Bounds<Pixels>`), so we project
//! the cover once per `(image_id, size, fit, dark)` through the preview's
//! `perspective(1200px) rotateY(10deg) rotateZ(-3deg)` homography, add the parchment
//! and leather page-edge stack, spine crease shading, and soft angled drop shadow,
//! and cache the resulting PNG in a small bounded LRU ring rendered off the UI thread.

use gpui::{Image, ImageFormat};
use image::{
    ImageEncoder, ImageFormat as ImgFmt, ImageReader, Limits, RgbaImage,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};
use std::{
    collections::HashSet,
    io::Cursor,
    sync::{Arc, Mutex, OnceLock},
};

const CACHE_LIMIT: usize = 12;
const FAILED_LIMIT: usize = 32;
const MAX_PENDING: usize = 4;
const ROTATE_Y_DEG: f64 = 10.0;
const ROTATE_Z_DEG: f64 = -3.0;
const PERSPECTIVE_FACTOR: f64 = 5.0;
const MAX_BUFFER_PX: f32 = 640.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Pt {
    x: f64,
    y: f64,
}

#[derive(Clone, Copy, Debug)]
struct Homography {
    /// Row-major 3x3 inverse mapping destination `(x, y, 1)` to unit cover `(u, v, w)`.
    inv: [[f64; 3]; 3],
}

impl Homography {
    /// Computes the inverse of the homography mapping unit square `[0,1]^2`
    /// onto `[tl, tr, br, bl]`.
    fn from_quad(tl: Pt, tr: Pt, br: Pt, bl: Pt) -> Option<Self> {
        let sx = tl.x - tr.x + br.x - bl.x;
        let sy = tl.y - tr.y + br.y - bl.y;
        let dx1 = tr.x - br.x;
        let dx2 = bl.x - br.x;
        let dy1 = tr.y - br.y;
        let dy2 = bl.y - br.y;
        let denom = dx1 * dy2 - dx2 * dy1;
        if denom.abs() < 1e-9 {
            return None;
        }
        let g = (sx * dy2 - dx2 * sy) / denom;
        let h = (dx1 * sy - sx * dy1) / denom;
        let a = tr.x - tl.x + g * tr.x;
        let b = bl.x - tl.x + h * bl.x;
        let c = tl.x;
        let d = tr.y - tl.y + g * tr.y;
        let e = bl.y - tl.y + h * bl.y;
        let f = tl.y;

        let fwd = [[a, b, c], [d, e, f], [g, h, 1.0]];
        let inv = invert_3x3(fwd)?;
        Some(Self { inv })
    }

    fn apply(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let m = &self.inv;
        let w = m[2][0] * x + m[2][1] * y + m[2][2];
        if w.abs() < 1e-9 {
            return None;
        }
        let u = (m[0][0] * x + m[0][1] * y + m[0][2]) / w;
        let v = (m[1][0] * x + m[1][1] * y + m[1][2]) / w;
        Some((u, v))
    }
}

fn invert_3x3(m: [[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let c00 = m[1][1] * m[2][2] - m[1][2] * m[2][1];
    let c01 = -(m[1][0] * m[2][2] - m[1][2] * m[2][0]);
    let c02 = m[1][0] * m[2][1] - m[1][1] * m[2][0];
    let c10 = -(m[0][1] * m[2][2] - m[0][2] * m[2][1]);
    let c11 = m[0][0] * m[2][2] - m[0][2] * m[2][0];
    let c12 = -(m[0][0] * m[2][1] - m[0][1] * m[2][0]);
    let c20 = m[0][1] * m[1][2] - m[0][2] * m[1][1];
    let c21 = -(m[0][0] * m[1][2] - m[0][2] * m[1][0]);
    let c22 = m[0][0] * m[1][1] - m[0][1] * m[1][0];
    let det = m[0][0] * c00 + m[0][1] * c01 + m[0][2] * c02;
    if det.abs() < 1e-12 {
        return None;
    }
    let inv_det = 1.0 / det;
    Some([
        [c00 * inv_det, c10 * inv_det, c20 * inv_det],
        [c01 * inv_det, c11 * inv_det, c21 * inv_det],
        [c02 * inv_det, c12 * inv_det, c22 * inv_det],
    ])
}

/// Projects the 4 corners of a book cover of size `(cw, ch)` centered at `(cx, cy)`
/// through `perspective(d) rotateY(+10deg) rotateZ(-3deg)`.
fn project_corners(cw: f64, ch: f64, cx: f64, cy: f64) -> [Pt; 4] {
    let ry = ROTATE_Y_DEG.to_radians();
    let rz = ROTATE_Z_DEG.to_radians();
    let (sy, cy_rot) = ry.sin_cos();
    let (sz, cz_rot) = rz.sin_cos();
    let dist = (cw * PERSPECTIVE_FACTOR).max(900.0);
    let raw = [
        (-cw * 0.5, -ch * 0.5),
        (cw * 0.5, -ch * 0.5),
        (cw * 0.5, ch * 0.5),
        (-cw * 0.5, ch * 0.5),
    ];
    raw.map(|(x, y)| {
        // Right-handed Y rotation: +x (page edge) recedes (-z), -x (spine) comes forward (+z).
        let x1 = x * cy_rot;
        let z1 = -x * sy;
        // Screen Y-down Z rotation.
        let x2 = x1 * cz_rot - y * sz;
        let y2 = x1 * sz + y * cz_rot;
        let s = dist / (dist - z1).max(1.0);
        Pt {
            x: cx + x2 * s,
            y: cy + y2 * s,
        }
    })
}

/// Logical padding around the cover inside the tilted canvas so the angled
/// page block and soft drop shadow never clip.
#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub(super) canvas_w: f32,
    pub(super) canvas_h: f32,
    pub(super) pad_left: f32,
    pub(super) pad_top: f32,
}

pub(super) fn layout_for(width: f32, height: f32) -> Layout {
    let pad_left = (width * 0.08).max(10.0);
    let pad_top = (width * 0.09).max(12.0);
    let pad_right = (width * 0.16).max(20.0);
    let pad_bottom = (width * 0.16).max(22.0);
    Layout {
        canvas_w: width + pad_left + pad_right,
        canvas_h: height + pad_top + pad_bottom,
        pad_left,
        pad_top,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct CacheKey {
    image_id: u64,
    width_q: u32,
    height_q: u32,
    whole_covers: bool,
    dark: bool,
    scale_q: u32,
}

#[derive(Default)]
struct TiltCache {
    ready: Vec<(CacheKey, Arc<Image>)>,
    pending: HashSet<CacheKey>,
    failed: Vec<CacheKey>,
}

pub(super) enum Lookup {
    Ready(Arc<Image>, Layout),
    Spawn(CacheKey),
    Pending,
    Failed,
}

static CACHE: OnceLock<Mutex<TiltCache>> = OnceLock::new();

fn cache() -> &'static Mutex<TiltCache> {
    CACHE.get_or_init(|| Mutex::new(TiltCache::default()))
}

fn make_key(
    image_id: u64,
    width: f32,
    height: f32,
    scale: f32,
    whole_covers: bool,
    dark: bool,
) -> (CacheKey, Layout, f32) {
    let layout = layout_for(width, height);
    let dpr = scale.clamp(1.0, 2.0);
    let width_q = ((width / 8.0).round() * 8.0).max(32.0) as u32;
    let height_q = ((height / 8.0).round() * 8.0).max(48.0) as u32;
    let scale_q = (dpr * 4.0).round() as u32;
    (
        CacheKey {
            image_id,
            width_q,
            height_q,
            whole_covers,
            dark,
            scale_q,
        },
        layout,
        dpr,
    )
}

fn lookup_in(state: &mut TiltCache, key: CacheKey, layout: Layout) -> Lookup {
    if let Some(pos) = state.ready.iter().position(|(k, _)| *k == key) {
        let entry = state.ready.remove(pos);
        let img = entry.1.clone();
        state.ready.push(entry);
        return Lookup::Ready(img, layout);
    }
    if state.failed.contains(&key) {
        return Lookup::Failed;
    }
    if state.pending.contains(&key) || state.pending.len() >= MAX_PENDING {
        return Lookup::Pending;
    }
    state.pending.insert(key);
    Lookup::Spawn(key)
}

fn finish_in(state: &mut TiltCache, key: CacheKey, image: Option<Arc<Image>>) {
    state.pending.remove(&key);
    match image {
        Some(img) => {
            if let Some(pos) = state.ready.iter().position(|(k, _)| *k == key) {
                state.ready.remove(pos);
            } else if state.ready.len() >= CACHE_LIMIT {
                state.ready.remove(0);
            }
            state.ready.push((key, img));
        }
        None => {
            if !state.failed.contains(&key) {
                if state.failed.len() >= FAILED_LIMIT {
                    state.failed.remove(0);
                }
                state.failed.push(key);
            }
        }
    }
}

struct PendingGuard {
    key: CacheKey,
    disarmed: bool,
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        if !self.disarmed
            && let Ok(mut state) = cache().lock()
        {
            finish_in(&mut state, self.key, None);
        }
    }
}

/// Looks up a cached tilted cover without performing image decoding or warping
/// on the UI thread. Returns `Lookup::Spawn` at most once per uncached key so
/// the caller can render it on a background thread.
pub(super) fn lookup(
    src: &Image,
    width: f32,
    height: f32,
    scale: f32,
    whole_covers: bool,
    dark: bool,
) -> Lookup {
    let (key, layout, _) = make_key(src.id, width, height, scale, whole_covers, dark);
    let Ok(mut state) = cache().lock() else {
        return Lookup::Failed;
    };
    lookup_in(&mut state, key, layout)
}

fn compute_cover(
    src: &Image,
    width: f32,
    height: f32,
    scale: f32,
    whole_covers: bool,
    dark: bool,
) -> Option<Arc<Image>> {
    let (_, layout, dpr) = make_key(src.id, width, height, scale, whole_covers, dark);
    let img_fmt = match src.format {
        ImageFormat::Jpeg => ImgFmt::Jpeg,
        ImageFormat::Png => ImgFmt::Png,
        ImageFormat::Webp => ImgFmt::WebP,
        ImageFormat::Gif => ImgFmt::Gif,
        _ => return None,
    };
    let mut reader = ImageReader::with_format(Cursor::new(&src.bytes), img_fmt);
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    reader.limits(limits);
    let decoded = reader.decode().ok()?.into_rgba8();

    let fit_scale =
        ((MAX_BUFFER_PX / layout.canvas_w).min(MAX_BUFFER_PX / layout.canvas_h)).min(dpr);
    let out_w = (layout.canvas_w * fit_scale)
        .round()
        .clamp(64.0, MAX_BUFFER_PX) as u32;
    let out_h = (layout.canvas_h * fit_scale)
        .round()
        .clamp(64.0, MAX_BUFFER_PX) as u32;
    let cw = f64::from(width * fit_scale);
    let ch = f64::from(height * fit_scale);
    let cx = f64::from((layout.pad_left + width * 0.5) * fit_scale);
    let cy = f64::from((layout.pad_top + height * 0.5) * fit_scale);

    let png = warp_book(
        &decoded,
        out_w,
        out_h,
        cw,
        ch,
        cx,
        cy,
        f64::from(fit_scale),
        whole_covers,
        dark,
    )?;
    Some(Arc::new(Image::from_bytes(ImageFormat::Png, png)))
}

/// Decodes, projects, encodes, and caches a tilted cover on a background thread.
/// Returns `true` when a new image was stored and the view should redraw.
pub(super) fn render_and_store(
    key: CacheKey,
    src: &Image,
    width: f32,
    height: f32,
    scale: f32,
    whole_covers: bool,
    dark: bool,
) -> bool {
    let mut guard = PendingGuard {
        key,
        disarmed: false,
    };
    let image = compute_cover(src, width, height, scale, whole_covers, dark);
    let stored = image.is_some();
    if let Ok(mut state) = cache().lock() {
        finish_in(&mut state, key, image);
        guard.disarmed = true;
    }
    stored
}

#[inline]
fn quad_bounds(quad: [Pt; 4], ox: f64, oy: f64, pad: f64, w: u32, h: u32) -> (u32, u32, u32, u32) {
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for p in quad {
        min_x = min_x.min(p.x + ox);
        max_x = max_x.max(p.x + ox);
        min_y = min_y.min(p.y + oy);
        max_y = max_y.max(p.y + oy);
    }
    let x0 = (min_x - pad).floor().max(0.0) as u32;
    let y0 = (min_y - pad).floor().max(0.0) as u32;
    let x1 = (max_x + pad).ceil().min(f64::from(w)) as u32;
    let y1 = (max_y + pad).ceil().min(f64::from(h)) as u32;
    (x0, y0, x1, y1)
}

#[inline]
fn rounded_box_sdf(u: f64, v: f64, cw: f64, ch: f64, r_left: f64, r_right: f64) -> f64 {
    let x = (u - 0.5) * cw;
    let y = (v - 0.5) * ch;
    let r = if x < 0.0 { r_left } else { r_right };
    let hx = (cw * 0.5 - r).max(0.0);
    let hy = (ch * 0.5 - r).max(0.0);
    let dx = x.abs() - hx;
    let dy = y.abs() - hy;
    let outside = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
    let inside = dx.max(dy).min(0.0);
    outside + inside - r
}

#[inline]
fn blend_over(dst: &mut [u8; 4], src_r: f64, src_g: f64, src_b: f64, src_a: f64) {
    if src_a <= 0.0 {
        return;
    }
    let sa = src_a.clamp(0.0, 1.0);
    let da = f64::from(dst[3]) / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 1e-6 {
        *dst = [0, 0, 0, 0];
        return;
    }
    let inv = 1.0 / out_a;
    dst[0] = ((src_r * sa + f64::from(dst[0]) * da * (1.0 - sa)) * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    dst[1] = ((src_g * sa + f64::from(dst[1]) * da * (1.0 - sa)) * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    dst[2] = ((src_b * sa + f64::from(dst[2]) * da * (1.0 - sa)) * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    dst[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

#[inline]
fn rgb_bytes(hex: u32) -> (f64, f64, f64) {
    (
        f64::from((hex >> 16) & 0xff),
        f64::from((hex >> 8) & 0xff),
        f64::from(hex & 0xff),
    )
}

#[inline]
fn sample_bilinear(src: &RgbaImage, sx: f64, sy: f64) -> (f64, f64, f64, f64) {
    let (w, h) = (src.width() as i32, src.height() as i32);
    if w == 0 || h == 0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let x = sx.clamp(0.0, f64::from(w - 1));
    let y = sy.clamp(0.0, f64::from(h - 1));
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min(src.width() - 1);
    let y1 = (y0 + 1).min(src.height() - 1);
    let fx = x - f64::from(x0);
    let fy = y - f64::from(y0);
    let p00 = src.get_pixel(x0, y0).0;
    let p10 = src.get_pixel(x1, y0).0;
    let p01 = src.get_pixel(x0, y1).0;
    let p11 = src.get_pixel(x1, y1).0;
    let bilerp = |i: usize| {
        let top = f64::from(p00[i]) * (1.0 - fx) + f64::from(p10[i]) * fx;
        let bot = f64::from(p01[i]) * (1.0 - fx) + f64::from(p11[i]) * fx;
        top * (1.0 - fy) + bot * fy
    };
    (bilerp(0), bilerp(1), bilerp(2), bilerp(3) / 255.0)
}

/// Computes source `(sx, sy)` inside `src` for cover UV `(u, v)`. Returns `None`
/// for letterboxed margins when `whole_covers` is true.
fn map_uv(
    u: f64,
    v: f64,
    cw: f64,
    ch: f64,
    sw: f64,
    sh: f64,
    whole_covers: bool,
) -> Option<(f64, f64)> {
    let target_aspect = cw / ch.max(1.0);
    let src_aspect = sw / sh.max(1.0);
    if whole_covers {
        let (rx, ry) = if src_aspect > target_aspect {
            (1.0, target_aspect / src_aspect)
        } else {
            (src_aspect / target_aspect, 1.0)
        };
        let ox = (1.0 - rx) * 0.5;
        let oy = (1.0 - ry) * 0.5;
        if u < ox || u > ox + rx || v < oy || v > oy + ry {
            return None;
        }
        Some((((u - ox) / rx) * (sw - 1.0), ((v - oy) / ry) * (sh - 1.0)))
    } else {
        let (rx, ry) = if src_aspect > target_aspect {
            (target_aspect / src_aspect, 1.0)
        } else {
            (1.0, src_aspect / target_aspect)
        };
        let ox = (1.0 - rx) * 0.5;
        let oy = (1.0 - ry) * 0.5;
        Some(((ox + u * rx) * (sw - 1.0), (oy + v * ry) * (sh - 1.0)))
    }
}

#[allow(clippy::too_many_arguments)]
fn warp_book(
    src: &RgbaImage,
    out_w: u32,
    out_h: u32,
    cw: f64,
    ch: f64,
    cx: f64,
    cy: f64,
    unit_scale: f64,
    whole_covers: bool,
    dark: bool,
) -> Option<Vec<u8>> {
    let quad = project_corners(cw, ch, cx, cy);
    let [tl, tr, br, bl] = quad;
    let front_h = Homography::from_quad(tl, tr, br, bl)?;
    let r_left = (3.0 * unit_scale).max(1.5);
    let r_right = (6.0 * unit_scale).max(3.0);

    // Physical page-edge stack matching Koma-Refined-Preview.html `.shelf .binding`.
    let edge_unit = (cw / 200.0).max(0.5);
    let edges: [(f64, f64, u32); 4] = [
        (9.0 * edge_unit, 2.0 * edge_unit, 0x352419),
        (7.0 * edge_unit, 1.0 * edge_unit, 0x62482a),
        (5.0 * edge_unit, 1.0 * edge_unit, 0xd5c8af),
        (2.0 * edge_unit, 1.0 * edge_unit, 0x20180f),
    ];
    let shadow_dx = 11.0 * edge_unit;
    let shadow_dy = 20.0 * edge_unit;
    let shadow_blur = (24.0 * edge_unit).max(8.0);
    let shadow_alpha = if dark { 0.56 } else { 0.34 };
    let shadow_rgb = if dark {
        rgb_bytes(0x040706)
    } else {
        rgb_bytes(0x181c17)
    };
    let letterbox_rgb = if dark {
        rgb_bytes(0x1b2525)
    } else {
        rgb_bytes(0xf2ede2)
    };
    let (sw, sh) = (f64::from(src.width()), f64::from(src.height()));

    let mut pixels = vec![0u8; (out_w as usize) * (out_h as usize) * 4];

    // 1. Soft angled drop shadow beneath the tilted book.
    let (sx0, sy0, sx1, sy1) = quad_bounds(
        quad,
        shadow_dx,
        shadow_dy,
        shadow_blur * 1.25 + 4.0,
        out_w,
        out_h,
    );
    for py in sy0..sy1 {
        let fy = f64::from(py) + 0.5;
        let row_base = (py as usize) * (out_w as usize);
        for px in sx0..sx1 {
            let fx = f64::from(px) + 0.5;
            if let Some((u, v)) = front_h.apply(fx - shadow_dx, fy - shadow_dy) {
                let d = rounded_box_sdf(u, v, cw, ch, r_left, r_right);
                if d < shadow_blur {
                    let t = if d <= 0.0 {
                        1.0
                    } else {
                        (1.0 - d / shadow_blur).powi(2)
                    };
                    let idx = (row_base + (px as usize)) * 4;
                    let dst: &mut [u8; 4] = (&mut pixels[idx..idx + 4]).try_into().ok()?;
                    blend_over(
                        dst,
                        shadow_rgb.0,
                        shadow_rgb.1,
                        shadow_rgb.2,
                        t * shadow_alpha,
                    );
                }
            }
        }
    }

    // 2. Crisp offset page block & back cover board.
    for (ox, oy, hex) in edges {
        let (r, g, b) = rgb_bytes(hex);
        let (ex0, ey0, ex1, ey1) = quad_bounds(quad, ox, oy, 4.0, out_w, out_h);
        for py in ey0..ey1 {
            let fy = f64::from(py) + 0.5;
            let row_base = (py as usize) * (out_w as usize);
            for px in ex0..ex1 {
                let fx = f64::from(px) + 0.5;
                if let Some((u, v)) = front_h.apply(fx - ox, fy - oy) {
                    let d = rounded_box_sdf(u, v, cw, ch, r_left, r_right);
                    let a = (0.5 - d).clamp(0.0, 1.0);
                    if a > 0.0 {
                        let idx = (row_base + (px as usize)) * 4;
                        let dst: &mut [u8; 4] = (&mut pixels[idx..idx + 4]).try_into().ok()?;
                        blend_over(dst, r, g, b, a);
                    }
                }
            }
        }
    }

    // 3. Front cover with spine crease sheen and inner rim light.
    let (fx0, fy0, fx1, fy1) = quad_bounds(quad, 0.0, 0.0, 4.0, out_w, out_h);
    for py in fy0..fy1 {
        let fy = f64::from(py) + 0.5;
        let row_base = (py as usize) * (out_w as usize);
        for px in fx0..fx1 {
            let fx = f64::from(px) + 0.5;
            if let Some((u, v)) = front_h.apply(fx, fy) {
                let d = rounded_box_sdf(u, v, cw, ch, r_left, r_right);
                let a = (0.5 - d).clamp(0.0, 1.0);
                if a > 0.0 {
                    let (mut r, mut g, mut b) = match map_uv(u, v, cw, ch, sw, sh, whole_covers) {
                        Some((sx, sy)) => {
                            let (sr, sg, sb, sa) = sample_bilinear(src, sx, sy);
                            if sa < 1.0 {
                                (
                                    sr * sa + letterbox_rgb.0 * (1.0 - sa),
                                    sg * sa + letterbox_rgb.1 * (1.0 - sa),
                                    sb * sa + letterbox_rgb.2 * (1.0 - sa),
                                )
                            } else {
                                (sr, sg, sb)
                            }
                        }
                        None => letterbox_rgb,
                    };

                    // Left-edge book spine crease shading matching `.binding:after`.
                    if u < 0.09 {
                        let shade = if u < 0.02 {
                            (2.0, 4.0, 4.0, 0.56 * (1.0 - u / 0.02) + 0.08)
                        } else if u < 0.04 {
                            (250.0, 241.0, 207.0, 0.16)
                        } else if u < 0.06 {
                            (0.0, 0.0, 0.0, 0.34)
                        } else if u < 0.075 {
                            (255.0, 255.0, 255.0, 0.22)
                        } else {
                            (255.0, 255.0, 255.0, 0.08 * (1.0 - (u - 0.075) / 0.015))
                        };
                        r = r * (1.0 - shade.3) + shade.0 * shade.3;
                        g = g * (1.0 - shade.3) + shade.1 * shade.3;
                        b = b * (1.0 - shade.3) + shade.2 * shade.3;
                    } else if u > 0.96 {
                        let highlight = 0.20 * ((u - 0.96) / 0.04);
                        r = r * (1.0 - highlight) + 255.0 * highlight;
                        g = g * (1.0 - highlight) + 255.0 * highlight;
                        b = b * (1.0 - highlight) + 255.0 * highlight;
                    }

                    // Crisp 1px inner light rim along the bevel.
                    if d > -(1.25 * unit_scale) {
                        let rim = 0.32 * (1.0 - (-d / (1.25 * unit_scale)).clamp(0.0, 1.0));
                        r = r * (1.0 - rim) + 255.0 * rim;
                        g = g * (1.0 - rim) + 255.0 * rim;
                        b = b * (1.0 - rim) + 255.0 * rim;
                    }

                    let idx = (row_base + (px as usize)) * 4;
                    let dst: &mut [u8; 4] = (&mut pixels[idx..idx + 4]).try_into().ok()?;
                    blend_over(dst, r, g, b, a);
                }
            }
        }
    }

    let mut out = Vec::new();
    PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::NoFilter)
        .write_image(&pixels, out_w, out_h, ::image::ExtendedColorType::Rgba8)
        .ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn homography_round_trips_every_projected_corner() {
        let [tl, tr, br, bl] = project_corners(200.0, 284.0, 140.0, 180.0);
        let h = Homography::from_quad(tl, tr, br, bl).expect("valid quad");
        for (pt, expected) in [
            (tl, (0.0, 0.0)),
            (tr, (1.0, 0.0)),
            (br, (1.0, 1.0)),
            (bl, (0.0, 1.0)),
        ] {
            let (u, v) = h.apply(pt.x, pt.y).expect("mapped");
            assert!((u - expected.0).abs() < 1e-5, "{u} vs {}", expected.0);
            assert!((v - expected.1).abs() < 1e-5, "{v} vs {}", expected.1);
        }
        // Perspective puts left spine closer (taller) than right page edge.
        let left_height = ((bl.x - tl.x).powi(2) + (bl.y - tl.y).powi(2)).sqrt();
        let right_height = ((br.x - tr.x).powi(2) + (br.y - tr.y).powi(2)).sqrt();
        assert!(left_height > right_height);
    }

    #[test]
    fn whole_covers_letterboxes_instead_of_cropping() {
        assert!(map_uv(0.02, 0.5, 200.0, 300.0, 600.0, 300.0, false).is_some());
        assert!(map_uv(0.5, 0.02, 200.0, 300.0, 600.0, 300.0, true).is_none());
        assert!(map_uv(0.5, 0.5, 200.0, 300.0, 600.0, 300.0, true).is_some());
    }

    #[test]
    fn warped_book_produces_transparent_margins_and_opaque_cover() {
        let src = RgbaImage::from_pixel(40, 60, ::image::Rgba([0x12, 0x80, 0x62, 0xff]));
        let png = warp_book(&src, 180, 240, 120.0, 170.0, 82.0, 112.0, 1.0, false, false)
            .expect("png bytes");
        let out = ImageReader::with_format(Cursor::new(&png), ImgFmt::Png)
            .decode()
            .expect("decode")
            .into_rgba8();
        assert_eq!(out.dimensions(), (180, 240));
        assert_eq!(out.get_pixel(0, 0).0[3], 0);
        assert_eq!(out.get_pixel(82, 112).0[3], 255);
    }

    #[test]
    fn cache_tracks_spawn_pending_ready_failed_and_lru_eviction() {
        let mut state = TiltCache::default();
        let layout = layout_for(160.0, 224.0);
        let key = |id| make_key(id, 160.0, 224.0, 1.0, false, false).0;
        let k1 = key(1);
        assert!(matches!(
            lookup_in(&mut state, k1, layout),
            Lookup::Spawn(..)
        ));
        assert!(matches!(lookup_in(&mut state, k1, layout), Lookup::Pending));
        let img = Arc::new(Image::from_bytes(ImageFormat::Png, vec![1, 2, 3]));
        finish_in(&mut state, k1, Some(img.clone()));
        assert!(
            matches!(lookup_in(&mut state, k1, layout), Lookup::Ready(hit, _) if hit.id == img.id)
        );

        let bad = key(99);
        assert!(matches!(
            lookup_in(&mut state, bad, layout),
            Lookup::Spawn(..)
        ));
        finish_in(&mut state, bad, None);
        assert!(matches!(lookup_in(&mut state, bad, layout), Lookup::Failed));

        // Fill to CACHE_LIMIT after inserting k1, then touch k1 so k2 is evicted before k1.
        for id in 2..=(CACHE_LIMIT as u64) {
            let k = key(id);
            assert!(matches!(
                lookup_in(&mut state, k, layout),
                Lookup::Spawn(..)
            ));
            finish_in(
                &mut state,
                k,
                Some(Arc::new(Image::from_bytes(
                    ImageFormat::Png,
                    vec![id as u8],
                ))),
            );
        }
        let _ = lookup_in(&mut state, k1, layout);
        let newest = key(CACHE_LIMIT as u64 + 1);
        assert!(matches!(
            lookup_in(&mut state, newest, layout),
            Lookup::Spawn(..)
        ));
        finish_in(
            &mut state,
            newest,
            Some(Arc::new(Image::from_bytes(ImageFormat::Png, vec![42]))),
        );
        assert!(matches!(
            lookup_in(&mut state, k1, layout),
            Lookup::Ready(..)
        ));
        assert!(matches!(
            lookup_in(&mut state, key(2), layout),
            Lookup::Spawn(..)
        ));
    }
}
