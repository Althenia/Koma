//! Procedurally drawn test pages and synthetic degradations.
//!
//! Pages contain panels, line art, solid and graded tone, screentone, halftone, line tone,
//! tiled backgrounds and lettering in speech bubbles, so detection has the usual look-alikes to
//! reject. Every function is deterministic in its seed. Nothing here is a real person's work.

use crate::{Layout, Mask, Raster, Rect};

/// SplitMix64: small, fast and reproducible.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed ^ 0x9E37_79B9_7F4A_7C15)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `[0, 1)`.
    pub fn unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }

    /// Uniform integer in `lo..hi`.
    pub fn int(&mut self, lo: u32, hi: u32) -> u32 {
        if hi <= lo {
            lo
        } else {
            lo + (self.next_u64() % (hi - lo) as u64) as u32
        }
    }

    pub fn chance(&mut self, p: f32) -> bool {
        self.unit() < p
    }
}

/// An RGB drawing surface in `0.0..=1.0`.
#[derive(Clone, Debug)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    px: Vec<[f32; 3]>,
}

type Color = [f32; 3];
const BLACK: Color = [0.0; 3];
const WHITE: Color = [1.0; 3];

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            px: vec![WHITE; width as usize * height as usize],
        }
    }

    fn blend(&mut self, x: i64, y: i64, c: Color, a: f32) {
        if x < 0 || y < 0 || x >= self.width as i64 || y >= self.height as i64 || a <= 0.0 {
            return;
        }
        let p = &mut self.px[y as usize * self.width as usize + x as usize];
        let a = a.min(1.0);
        for k in 0..3 {
            p[k] = p[k] * (1.0 - a) + c[k] * a;
        }
    }

    fn get(&self, x: u32, y: u32) -> Color {
        self.px[y as usize * self.width as usize + x as usize]
    }

    pub fn fill_rect(&mut self, r: Rect, c: Color) {
        let r = r.clamp(self.width, self.height);
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                self.blend(x as i64, y as i64, c, 1.0);
            }
        }
    }

    /// Anti-aliased stroke along a polyline; joints are covered once.
    pub fn stroke(&mut self, pts: &[(f32, f32)], width: f32, c: Color) {
        if pts.len() < 2 {
            return;
        }
        let h = width / 2.0;
        let x0 = (pts.iter().map(|p| p.0).fold(f32::MAX, f32::min) - h - 1.0)
            .floor()
            .max(0.0) as i64;
        let y0 = (pts.iter().map(|p| p.1).fold(f32::MAX, f32::min) - h - 1.0)
            .floor()
            .max(0.0) as i64;
        let x1 = ((pts.iter().map(|p| p.0).fold(f32::MIN, f32::max) + h + 1.0).ceil() as i64)
            .min(self.width as i64 - 1);
        let y1 = ((pts.iter().map(|p| p.1).fold(f32::MIN, f32::max) + h + 1.0).ceil() as i64)
            .min(self.height as i64 - 1);
        if x1 < x0 || y1 < y0 {
            return;
        }
        let bw = (x1 - x0 + 1) as usize;
        let mut cov = vec![0f32; bw * (y1 - y0 + 1) as usize];
        for s in pts.windows(2) {
            let (a, b) = (s[0], s[1]);
            let sx0 = ((a.0.min(b.0) - h - 1.0).floor() as i64).max(x0);
            let sx1 = ((a.0.max(b.0) + h + 1.0).ceil() as i64).min(x1);
            let sy0 = ((a.1.min(b.1) - h - 1.0).floor() as i64).max(y0);
            let sy1 = ((a.1.max(b.1) + h + 1.0).ceil() as i64).min(y1);
            for y in sy0..=sy1 {
                for x in sx0..=sx1 {
                    let d = seg_dist((x as f32 + 0.5, y as f32 + 0.5), a, b);
                    let v = (h + 0.5 - d).clamp(0.0, 1.0);
                    let i = (y - y0) as usize * bw + (x - x0) as usize;
                    if v > cov[i] {
                        cov[i] = v;
                    }
                }
            }
        }
        for (i, v) in cov.into_iter().enumerate() {
            self.blend(x0 + (i % bw) as i64, y0 + (i / bw) as i64, c, v);
        }
    }

    /// Anti-aliased filled ellipse, rotated by `angle` radians.
    pub fn ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, angle: f32, c: Color) {
        let r = rx.max(ry) + 2.0;
        let (sa, ca) = angle.sin_cos();
        for y in (cy - r).floor() as i64..=(cy + r).ceil() as i64 {
            for x in (cx - r).floor() as i64..=(cx + r).ceil() as i64 {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                let (u, v) = (dx * ca + dy * sa, -dx * sa + dy * ca);
                let e = ((u / rx).powi(2) + (v / ry).powi(2)).sqrt();
                let d = (e - 1.0) * rx.min(ry);
                self.blend(x, y, c, (0.5 - d).clamp(0.0, 1.0));
            }
        }
    }

    pub fn ellipse_outline(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, width: f32, c: Color) {
        let n = ((rx + ry) * 0.8) as usize + 16;
        let pts: Vec<(f32, f32)> = (0..=n)
            .map(|i| {
                let t = i as f32 / n as f32 * std::f32::consts::TAU;
                (cx + rx * t.cos(), cy + ry * t.sin())
            })
            .collect();
        self.stroke(&pts, width, c);
    }

    pub fn to_raster(&self, layout: Layout) -> Raster {
        let mut r = Raster::new(self.width, self.height, layout);
        for y in 0..self.height {
            for x in 0..self.width {
                let p = self.get(x, y);
                let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                let g = q(0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]);
                let out = r.pixel_mut(x, y);
                match layout {
                    Layout::Gray => out[0] = g,
                    Layout::GrayAlpha => {
                        out[0] = g;
                        out[1] = 255;
                    }
                    Layout::Rgb => out.copy_from_slice(&[q(p[0]), q(p[1]), q(p[2])]),
                    Layout::Rgba => out.copy_from_slice(&[q(p[0]), q(p[1]), q(p[2]), 255]),
                }
            }
        }
        r
    }
}

fn seg_dist(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l = dx * dx + dy * dy;
    let t = if l == 0.0 {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l).clamp(0.0, 1.0)
    };
    ((p.0 - a.0 - t * dx).powi(2) + (p.1 - a.1 - t * dy).powi(2)).sqrt()
}

/// What fills a panel. Several kinds are deliberate look-alikes of a mosaic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    LineArt,
    Screentone,
    AlignedHalftone,
    LineTone,
    Checker,
    Bricks,
    Lettering,
    Gradient,
    /// An empty panel: only the panel grid itself.
    Blank,
}

impl Fill {
    pub const ALL: [Fill; 9] = [
        Fill::LineArt,
        Fill::Screentone,
        Fill::AlignedHalftone,
        Fill::LineTone,
        Fill::Checker,
        Fill::Bricks,
        Fill::Lettering,
        Fill::Gradient,
        Fill::Blank,
    ];
}

/// A drawn page with the panel rectangles and what each holds.
#[derive(Clone, Debug)]
pub struct Page {
    pub canvas: Canvas,
    pub panels: Vec<(Rect, Fill)>,
}

fn palette(rng: &mut Rng, color: bool) -> Color {
    if color {
        [
            rng.range(0.25, 0.95),
            rng.range(0.2, 0.9),
            rng.range(0.2, 0.95),
        ]
    } else {
        let g = rng.range(0.25, 0.85);
        [g; 3]
    }
}

fn split(rng: &mut Rng, r: Rect, depth: u32, out: &mut Vec<Rect>) {
    let gutter = 14;
    if depth == 0 || (r.width < 260 && r.height < 260) || (depth < 2 && rng.chance(0.25)) {
        out.push(r);
        return;
    }
    let vertical = if r.width > r.height * 3 / 2 {
        true
    } else if r.height > r.width * 3 / 2 {
        false
    } else {
        rng.chance(0.5)
    };
    if vertical && r.width >= 260 {
        let cut = rng.int(r.width * 35 / 100, r.width * 65 / 100);
        split(
            rng,
            Rect::new(r.x, r.y, cut - gutter / 2, r.height),
            depth - 1,
            out,
        );
        split(
            rng,
            Rect::new(
                r.x + cut + gutter / 2,
                r.y,
                r.width - cut - gutter / 2,
                r.height,
            ),
            depth - 1,
            out,
        );
    } else if r.height >= 260 {
        let cut = rng.int(r.height * 35 / 100, r.height * 65 / 100);
        split(
            rng,
            Rect::new(r.x, r.y, r.width, cut - gutter / 2),
            depth - 1,
            out,
        );
        split(
            rng,
            Rect::new(
                r.x,
                r.y + cut + gutter / 2,
                r.width,
                r.height - cut - gutter / 2,
            ),
            depth - 1,
            out,
        );
    } else {
        out.push(r);
    }
}

fn line_art(c: &mut Canvas, rng: &mut Rng, r: Rect, color: bool) {
    // Figures: filled blobs with outlines, inner detail lines and hatching.
    let n = rng.int(2, 5);
    for _ in 0..n {
        let cx = rng.range(r.x as f32 + 30.0, r.right() as f32 - 30.0);
        let cy = rng.range(r.y as f32 + 30.0, r.bottom() as f32 - 30.0);
        let rx = rng.range(25.0, (r.width as f32 / 3.0).max(30.0));
        let ry = rng.range(25.0, (r.height as f32 / 3.0).max(30.0));
        let fill = if rng.chance(0.25) {
            [0.08; 3]
        } else {
            palette(rng, color)
        };
        c.ellipse(cx, cy, rx, ry, rng.range(0.0, 3.1), fill);
        c.ellipse_outline(cx, cy, rx, ry, rng.range(1.5, 3.5), BLACK);
        // Inner detail strokes.
        for _ in 0..rng.int(3, 9) {
            let mut pts = Vec::new();
            let (mut x, mut y) = (cx + rng.range(-rx, rx) * 0.6, cy + rng.range(-ry, ry) * 0.6);
            let mut a = rng.range(0.0, std::f32::consts::TAU);
            for _ in 0..rng.int(4, 12) {
                pts.push((x, y));
                a += rng.range(-0.5, 0.5);
                let step = rng.range(4.0, 12.0);
                x += a.cos() * step;
                y += a.sin() * step;
            }
            c.stroke(&pts, rng.range(1.0, 2.6), BLACK);
        }
        if rng.chance(0.5) {
            let a = rng.range(0.3, 1.2);
            for k in 0..rng.int(6, 16) {
                let ox = cx - rx * 0.5 + k as f32 * rng.range(3.0, 5.0);
                c.stroke(
                    &[(ox, cy), (ox + 18.0 * a.cos(), cy + 18.0 * a.sin())],
                    1.0,
                    BLACK,
                );
            }
        }
    }
}

fn screentone(c: &mut Canvas, rng: &mut Rng, r: Rect, aligned: bool) {
    let period = rng.range(4.0, 9.0);
    let angle: f32 = if aligned { 0.0 } else { 45f32.to_radians() };
    let (sa, ca) = angle.sin_cos();
    let base = rng.range(0.15, 0.45);
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let (u, v) = (fx * ca + fy * sa, -fx * sa + fy * ca);
            let (du, dv) = ((u / period).fract() - 0.5, (v / period).fract() - 0.5);
            // Dot size follows a soft gradient across the panel.
            let t = (x - r.x) as f32 / r.width as f32;
            let radius = period * (base + 0.2 * t);
            let d = (du * du + dv * dv).sqrt() * period;
            c.blend(
                x as i64,
                y as i64,
                BLACK,
                (radius - d + 0.5).clamp(0.0, 1.0),
            );
        }
    }
}

fn line_tone(c: &mut Canvas, rng: &mut Rng, r: Rect) {
    let period = rng.range(3.0, 7.0);
    let horizontal = rng.chance(0.5);
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            let p = if horizontal { y } else { x } as f32;
            let d = ((p / period).fract() - 0.5).abs() * period;
            c.blend(x as i64, y as i64, BLACK, (0.8 - d).clamp(0.0, 1.0));
        }
    }
}

fn checker(c: &mut Canvas, rng: &mut Rng, r: Rect, color: bool) {
    let cell = rng.int(8, 26);
    let (a, b) = (palette(rng, color), palette(rng, color));
    let shade = rng.chance(0.5);
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            let odd = ((x - r.x) / cell + (y - r.y) / cell) % 2 == 1;
            let mut col = if odd { a } else { b };
            if shade {
                let t = 0.85 + 0.15 * (y - r.y) as f32 / r.height as f32;
                col = [col[0] * t, col[1] * t, col[2] * t];
            }
            c.blend(x as i64, y as i64, col, 1.0);
        }
    }
}

fn bricks(c: &mut Canvas, rng: &mut Rng, r: Rect, color: bool) {
    let (bw, bh) = (rng.int(18, 40), rng.int(9, 18));
    let fill = palette(rng, color);
    c.fill_rect(r, fill);
    for y in r.y..r.bottom() {
        let row = (y - r.y) / bh;
        let shift = if row % 2 == 1 { bw / 2 } else { 0 };
        for x in r.x..r.right() {
            let mortar = (y - r.y) % bh < 2 || (x - r.x + shift) % bw < 2;
            if mortar {
                c.blend(x as i64, y as i64, [0.15; 3], 1.0);
            }
        }
    }
}

fn gradient(c: &mut Canvas, rng: &mut Rng, r: Rect, color: bool) {
    let (a, b) = (palette(rng, color), palette(rng, color));
    for y in r.y..r.bottom() {
        let t = (y - r.y) as f32 / r.height as f32;
        let col = [
            a[0] * (1.0 - t) + b[0] * t,
            a[1] * (1.0 - t) + b[1] * t,
            a[2] * (1.0 - t) + b[2] * t,
        ];
        for x in r.x..r.right() {
            c.blend(x as i64, y as i64, col, 1.0);
        }
    }
}

/// Text-like lettering: bubbles of glyphs made of short strokes, in columns or rows.
fn lettering(c: &mut Canvas, rng: &mut Rng, r: Rect) {
    for _ in 0..rng.int(1, 3) {
        let rx = rng.range(45.0, (r.width as f32 * 0.4).max(50.0));
        let ry = rng.range(40.0, (r.height as f32 * 0.4).max(45.0));
        let cx = rng.range(
            r.x as f32 + rx,
            (r.right() as f32 - rx).max(r.x as f32 + rx + 1.0),
        );
        let cy = rng.range(
            r.y as f32 + ry,
            (r.bottom() as f32 - ry).max(r.y as f32 + ry + 1.0),
        );
        c.ellipse(cx, cy, rx, ry, 0.0, WHITE);
        c.ellipse_outline(cx, cy, rx, ry, 2.0, BLACK);
        let g = rng.range(12.0, 20.0);
        let vertical = rng.chance(0.5);
        let (cols, rows) = (((rx * 1.2) / g) as i32, ((ry * 1.2) / g) as i32);
        for i in 0..cols.max(1) {
            for j in 0..rows.max(1) {
                if rng.chance(0.15) {
                    continue;
                }
                let (gx, gy) = if vertical {
                    (
                        cx + rx * 0.6 - i as f32 * g * 1.15,
                        cy - ry * 0.6 + j as f32 * g,
                    )
                } else {
                    (
                        cx - rx * 0.6 + i as f32 * g,
                        cy - ry * 0.6 + j as f32 * g * 1.3,
                    )
                };
                for _ in 0..rng.int(2, 5) {
                    let a = (rng.range(0.0, g * 0.8), rng.range(0.0, g * 0.8));
                    let b = if rng.chance(0.5) {
                        (a.0 + rng.range(-g, g) * 0.6, a.1)
                    } else {
                        (a.0, a.1 + rng.range(-g, g) * 0.6)
                    };
                    c.stroke(
                        &[
                            (gx + a.0, gy + a.1),
                            (gx + b.0.clamp(0.0, g), gy + b.1.clamp(0.0, g)),
                        ],
                        rng.range(1.6, 2.4),
                        BLACK,
                    );
                }
            }
        }
    }
}

/// Draws a page of panels. `color` adds hue; grey pages stay neutral.
pub fn page(seed: u64, width: u32, height: u32, color: bool) -> Page {
    let mut rng = Rng::new(seed);
    let mut c = Canvas::new(width, height);
    let mut rects = Vec::new();
    split(
        &mut rng,
        Rect::new(30, 30, width - 60, height - 60),
        3,
        &mut rects,
    );
    let mut panels = Vec::new();
    for (i, r) in rects.into_iter().enumerate() {
        // Every page holds line art; the rest of the panels cycle through the look-alikes.
        let fill = if i == 0 {
            Fill::LineArt
        } else {
            Fill::ALL[rng.int(0, Fill::ALL.len() as u32) as usize]
        };
        draw_fill(&mut c, &mut rng, r, fill, color);
        panels.push((r, fill));
    }
    // Lettering outside panels too, as captions over gutters.
    if rng.chance(0.5) {
        let r = Rect::new(width / 4, height - 140, width / 2, 110);
        lettering(&mut c, &mut rng, r);
    }
    Page { canvas: c, panels }
}

/// A page whose panels all hold one kind of fill, for look-alike checks.
pub fn page_of(seed: u64, width: u32, height: u32, color: bool, fill: Fill) -> Page {
    let mut rng = Rng::new(seed);
    let mut c = Canvas::new(width, height);
    let mut rects = Vec::new();
    split(
        &mut rng,
        Rect::new(30, 30, width - 60, height - 60),
        2,
        &mut rects,
    );
    let mut panels = Vec::new();
    for r in rects {
        draw_fill(&mut c, &mut rng, r, fill, color);
        panels.push((r, fill));
    }
    Page { canvas: c, panels }
}

fn draw_fill(c: &mut Canvas, rng: &mut Rng, r: Rect, fill: Fill, color: bool) {
    match fill {
        Fill::LineArt => line_art(c, rng, r, color),
        Fill::Screentone => {
            screentone(c, rng, r, false);
            line_art(c, rng, r, color);
        }
        Fill::AlignedHalftone => screentone(c, rng, r, true),
        Fill::LineTone => line_tone(c, rng, r),
        Fill::Checker => checker(c, rng, r, color),
        Fill::Bricks => bricks(c, rng, r, color),
        Fill::Lettering => {
            line_art(c, rng, r, color);
            lettering(c, rng, r);
        }
        Fill::Gradient => {
            gradient(c, rng, r, color);
            line_art(c, rng, r, color);
        }
        Fill::Blank => {}
    }
    // Panel border.
    let (x0, y0, x1, y1) = (r.x as f32, r.y as f32, r.right() as f32, r.bottom() as f32);
    c.stroke(
        &[(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)],
        3.0,
        BLACK,
    );
}

/// An irregular blob: a star-shaped polygon with a noisy radius.
pub fn blob(rng: &mut Rng, cx: f32, cy: f32, radius: f32, width: u32, height: u32) -> Mask {
    let n = 24;
    let radii: Vec<f32> = (0..n).map(|_| radius * rng.range(0.6, 1.25)).collect();
    let mut m = Mask::empty(width, height);
    let r = Rect::new(
        (cx - radius * 1.3).max(0.0) as u32,
        (cy - radius * 1.3).max(0.0) as u32,
        (radius * 2.6) as u32 + 2,
        (radius * 2.6) as u32 + 2,
    )
    .clamp(width, height);
    let mut cov = vec![0u8; width as usize * height as usize];
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let a =
                dy.atan2(dx).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU * n as f32;
            let (i, t) = (a.floor() as usize % n, a.fract());
            let rr = radii[i] * (1.0 - t) + radii[(i + 1) % n] * t;
            if (dx * dx + dy * dy).sqrt() <= rr {
                cov[(y * width + x) as usize] = 1;
            }
        }
    }
    m.union_with(&Mask::from_page(width, height, &cov));
    m
}

/// Where a synthetic mosaic is. Cells over plain paper or solid fill change nothing, so a
/// detector must find `changed` and may include the rest of `cells`.
#[derive(Clone, Debug, PartialEq)]
pub struct Truth {
    /// Every pixelated cell.
    pub cells: Mask,
    /// Cells whose pixels the mosaic changed.
    pub changed: Mask,
}

impl Truth {
    pub fn empty(width: u32, height: u32) -> Self {
        Self {
            cells: Mask::empty(width, height),
            changed: Mask::empty(width, height),
        }
    }

    /// IoU that ignores unchanged mosaic cells: `|p ∩ cells| / |p ∪ changed|`.
    pub fn iou(&self, predicted: &Mask) -> f64 {
        crate::metrics::iou_ignoring(predicted, &self.changed, &self.cells)
    }
}

/// Pixelates every grid cell that touches `area`. Grid lines fall at `phase + k × cell`, so
/// cells need not line up with the page origin.
pub fn mosaic(page: &Raster, area: &Mask, cell: u32, phase: (u32, u32)) -> (Raster, Truth) {
    let mut out = page.clone();
    let (w, h) = (page.width, page.height);
    let mut truth = Truth::empty(w, h);
    let Some(b) = area.bounds() else {
        return (out, truth);
    };
    let lines = |len: u32, phase: u32| {
        let mut v = vec![0];
        let mut p = phase % cell;
        if p == 0 {
            p = cell;
        }
        while p < len {
            v.push(p);
            p += cell;
        }
        v.push(len);
        v
    };
    let (xs, ys) = (lines(w, phase.0), lines(h, phase.1));
    let c = page.channels();
    for yw in ys.windows(2) {
        if yw[1] <= b.y || yw[0] >= b.bottom() {
            continue;
        }
        for xw in xs.windows(2) {
            if xw[1] <= b.x || xw[0] >= b.right() {
                continue;
            }
            let r = Rect::new(xw[0], yw[0], xw[1] - xw[0], yw[1] - yw[0]);
            let touches = (r.y..r.bottom()).any(|y| (r.x..r.right()).any(|x| area.get(x, y)));
            if !touches {
                continue;
            }
            let mut sum = vec![0u64; c];
            for y in r.y..r.bottom() {
                for x in r.x..r.right() {
                    for (k, s) in sum.iter_mut().enumerate() {
                        *s += page.pixel(x, y)[k] as u64;
                    }
                }
            }
            let n = r.area();
            let mean: Vec<u8> = sum.iter().map(|s| ((*s + n / 2) / n) as u8).collect();
            let mut change = 0u64;
            for y in r.y..r.bottom() {
                for x in r.x..r.right() {
                    let px = out.pixel_mut(x, y);
                    change += px
                        .iter()
                        .zip(&mean)
                        .map(|(a, b)| a.abs_diff(*b) as u64)
                        .max()
                        .unwrap_or(0);
                    px.copy_from_slice(&mean);
                }
            }
            // A visible change: on average more than 4 levels per pixel.
            let changed = change > 4 * n;
            truth.cells.paint(&crate::Shape::Rect(r), true);
            if changed {
                truth.changed.paint(&crate::Shape::Rect(r), true);
            }
        }
    }
    (out, truth)
}

/// Gaussian (defocus) blur of the colour channels.
pub fn defocus(page: &Raster, sigma: f32) -> Raster {
    let mut out = page.clone();
    let planes: Vec<_> = page
        .color_planes()
        .iter()
        .map(|p| crate::metrics::gaussian(p, sigma))
        .collect();
    out.set_color_planes(&planes);
    out
}

/// Linear motion blur of `length` pixels at `angle` degrees.
pub fn motion(page: &Raster, length: f32, angle: f32) -> Raster {
    let taps = motion_taps(length, angle);
    let mut out = page.clone();
    let planes: Vec<_> = page
        .color_planes()
        .iter()
        .map(|p| convolve_taps(p, &taps))
        .collect();
    out.set_color_planes(&planes);
    out
}

fn motion_taps(length: f32, angle: f32) -> Vec<(i32, i32, f32)> {
    let (s, c) = angle.to_radians().sin_cos();
    let half = (length - 1.0).max(0.0) / 2.0;
    let mut acc = std::collections::BTreeMap::<(i32, i32), f32>::new();
    let n = (length * 8.0).ceil().max(1.0) as i32;
    for i in 0..=n {
        let t = -half + (2.0 * half) * i as f32 / n as f32;
        let (x, y) = (t * c, t * s);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        for (dx, dy, w) in [
            (0, 0, (1.0 - fx) * (1.0 - fy)),
            (1, 0, fx * (1.0 - fy)),
            (0, 1, (1.0 - fx) * fy),
            (1, 1, fx * fy),
        ] {
            if w > 0.0 {
                *acc.entry((x0 as i32 + dx, y0 as i32 + dy)).or_default() += w;
            }
        }
    }
    let sum: f32 = acc.values().sum();
    acc.into_iter().map(|((x, y), w)| (x, y, w / sum)).collect()
}

fn convolve_taps(p: &crate::Plane, taps: &[(i32, i32, f32)]) -> crate::Plane {
    use rayon::prelude::*;
    let (w, h) = (p.width, p.height);
    let mut out = crate::Plane::new(w, h);
    out.data.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, o) in row.iter_mut().enumerate() {
            let mut s = 0.0;
            for &(dx, dy, kw) in taps {
                s += kw * p.clamped(x as isize - dx as isize, y as isize - dy as isize);
            }
            *o = s;
        }
    });
    out
}

/// A JPEG round trip at `quality`, as a scan or re-upload would leave it.
pub fn jpeg(page: &Raster, quality: u8) -> Raster {
    let bytes = page.encode_jpeg(quality).expect("JPEG encodes");
    let mut out = Raster::decode(&bytes).expect("JPEG decodes");
    if out.layout != page.layout {
        let mut fixed = Raster::new(page.width, page.height, page.layout);
        for y in 0..page.height {
            for x in 0..page.width {
                let s = out.pixel(x, y).to_vec();
                let d = fixed.pixel_mut(x, y);
                let colors = page.layout.colors();
                d[..colors].copy_from_slice(&s[..colors]);
                if page.layout.has_alpha() {
                    *d.last_mut().expect("alpha") = *page.pixel(x, y).last().expect("alpha");
                }
            }
        }
        out = fixed;
    }
    out
}

/// Resamples a page and its truth by `factor`.
pub fn resize(page: &Raster, truth: &Truth, factor: f32) -> (Raster, Truth) {
    let (w, h) = (
        ((page.width as f32) * factor).round() as u32,
        ((page.height as f32) * factor).round() as u32,
    );
    let out = Raster::from_image(page.to_image().resize_exact(
        w,
        h,
        image::imageops::FilterType::Triangle,
    ));
    let map = |m: &Mask| {
        let mut cov = vec![0u8; w as usize * h as usize];
        for y in 0..h {
            for x in 0..w {
                let sx = (((x as f32 + 0.5) / factor) as u32).min(page.width - 1);
                let sy = (((y as f32 + 0.5) / factor) as u32).min(page.height - 1);
                cov[(y * w + x) as usize] = m.get(sx, sy) as u8;
            }
        }
        Mask::from_page(w, h, &cov)
    };
    (
        out,
        Truth {
            cells: map(&truth.cells),
            changed: map(&truth.changed),
        },
    )
}

/// Picks a spot in a line-art panel for a mosaic blob, preferring spots with the most detail.
pub fn mosaic_site(rng: &mut Rng, page: &Page) -> (f32, f32, f32) {
    let candidates: Vec<&(Rect, Fill)> = page
        .panels
        .iter()
        .filter(|(_, f)| *f == Fill::LineArt)
        .collect();
    let (r, _) = candidates[rng.int(0, candidates.len() as u32) as usize];
    let radius = rng.range(40.0, (r.width.min(r.height) as f32 / 3.0).max(45.0));
    let mut best = (f32::MIN, 0.0, 0.0);
    for _ in 0..16 {
        let cx = rng.range(
            r.x as f32 + radius,
            (r.right() as f32 - radius).max(r.x as f32 + radius + 1.0),
        );
        let cy = rng.range(
            r.y as f32 + radius,
            (r.bottom() as f32 - radius).max(r.y as f32 + radius + 1.0),
        );
        // Detail: how much neighbouring samples differ, so the mosaic hides drawing.
        let mut ink = 0.0;
        let (x0, y0) = ((cx - radius).max(0.0) as u32, (cy - radius).max(0.0) as u32);
        let (x1, y1) = (
            ((cx + radius) as u32).min(page.canvas.width - 2),
            ((cy + radius) as u32).min(page.canvas.height - 2),
        );
        for y in (y0..y1).step_by(2) {
            for x in (x0..x1).step_by(2) {
                let (p, q, r) = (
                    page.canvas.get(x, y),
                    page.canvas.get(x + 1, y),
                    page.canvas.get(x, y + 1),
                );
                ink += (0..3)
                    .map(|k| (p[k] - q[k]).abs() + (p[k] - r[k]).abs())
                    .sum::<f32>();
            }
        }
        if ink > best.0 {
            best = (ink, cx, cy);
        }
    }
    (best.1, best.2, radius)
}
