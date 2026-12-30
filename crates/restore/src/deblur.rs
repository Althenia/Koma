//! Deblur by regularised deconvolution with an estimated blur kernel.
//!
//! The kernel is estimated blind from step edges. Across every clean step between two flat
//! areas (thin lines and textures are skipped), the 10–90 % rise distance gives the spread of
//! the blur in the direction across that edge. Defocus spreads every direction alike; straight
//! motion of length `L` at angle `φ` spreads direction `θ` by `L·|cos(θ − φ)|`. Fitting
//! `spread²(θ) = A + B·cos²(θ − φ)` to the sharpest edges in each direction separates the two.
//! Because the sharpest edges bound the blur, softly painted areas do not count as blur.
//!
//! The chosen kernel deconvolves every colour channel: defocus by Wiener filtering with a
//! gradient penalty, motion by Richardson–Lucy with total-variation damping, which rings far
//! less around box-shaped kernels. Alpha is never touched. Each result is then held within a little of the local range
//! of the blurred input, which removes halos and double contours from ringing without
//! flattening restored strokes.

use crate::fft::{C, Grid};
use crate::{DeblurSettings, Error, Layout, Plane, Raster, Rect, Result, Scope};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

/// A blur estimate.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Blur {
    /// Measures as sharp; nothing to undo.
    Sharp,
    /// Out-of-focus blur, Gaussian with this standard deviation in pixels.
    Defocus { sigma: f32 },
    /// Straight-line motion of `length` pixels at `angle` degrees from horizontal.
    Motion { length: f32, angle: f32 },
}

impl Blur {
    /// A rough size for comparing estimates: the kernel's standard deviation in pixels.
    pub fn spread(self) -> f32 {
        match self {
            Blur::Sharp => 0.0,
            Blur::Defocus { sigma } => sigma,
            Blur::Motion { length, .. } => length / 12f32.sqrt(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeblurReport {
    /// Whether any pixel changed.
    pub applied: bool,
    /// The page-wide (or strongest local) estimate.
    pub estimate: Blur,
    /// Confidence of the estimate in `0.0..=1.0`.
    pub confidence: f32,
    pub tiles: usize,
    pub tiles_applied: usize,
}

/// Weight of the gradient penalty in Wiener deconvolution.
const LAMBDA: f32 = 0.002;
/// Richardson–Lucy iterations and total-variation weight for motion kernels.
const RL_ITERATIONS: usize = 80;
const RL_TV: f32 = 0.01;
/// How far a result may leave the blurred neighbourhood's range, as a share of that range.
const OVERSHOOT: f32 = 0.04;
/// Tile side and overlap for local scope.
const TILE: u32 = 256;
const TILE_OVERLAP: u32 = 48;
/// Automatic gating: the smallest estimate confidence that is acted on.
const GLOBAL_CONFIDENCE: f32 = 0.25;

fn crop_plane(p: &Plane, r: Rect) -> Plane {
    let mut out = Plane::new(r.width as usize, r.height as usize);
    for y in 0..r.height as usize {
        for x in 0..r.width as usize {
            out.data[y * r.width as usize + x] = p.at(r.x as usize + x, r.y as usize + y);
        }
    }
    out
}

fn reflect(i: isize, n: usize) -> usize {
    let n = n as isize;
    let period = 2 * n;
    let mut i = i.rem_euclid(period);
    if i >= n {
        i = period - 1 - i;
    }
    i as usize
}

/// Wiener deconvolution with a gradient penalty; edges are mirrored so nothing wraps around.
fn wiener(p: &Plane, k: &Kernel, lambda: f32) -> Plane {
    let r = k.radius().max(1) as usize;
    let m = 3 * r + 8;
    let (w, h) = (p.width, p.height);
    let (gw, gh) = (
        (w + 2 * m).next_power_of_two(),
        (h + 2 * m).next_power_of_two(),
    );
    let mut g = Grid::new(gw, gh);
    for y in 0..gh {
        let sy = reflect(y as isize - m as isize, h);
        for x in 0..gw {
            let sx = reflect(x as isize - m as isize, w);
            g.data[y * gw + x] = C::new(p.data[sy * w + sx], 0.0);
        }
    }
    g.fft(false);
    let mut kg = Grid::new(gw, gh);
    for &(dx, dy, kw) in &k.taps {
        let x = dx.rem_euclid(gw as i32) as usize;
        let y = dy.rem_euclid(gh as i32) as usize;
        kg.data[y * gw + x].re += kw;
    }
    kg.fft(false);
    let (fw, fh) = (gw as f32, gh as f32);
    g.data.par_chunks_mut(gw).enumerate().for_each(|(v, row)| {
        let cy = (2.0 * std::f32::consts::PI * v as f32 / fh).cos();
        for (u, val) in row.iter_mut().enumerate() {
            let cx = (2.0 * std::f32::consts::PI * u as f32 / fw).cos();
            // |FT of the discrete Laplacian|²
            let lap = 4.0 - 2.0 * cx - 2.0 * cy;
            let kf = kg.data[v * gw + u];
            let denom = kf.norm2() + lambda * lap * lap;
            *val = val.mul(kf.conj()).scale(1.0 / denom.max(1e-12));
        }
    });
    g.fft(true);
    let mut out = Plane::new(w, h);
    for y in 0..h {
        for x in 0..w {
            out.data[y * w + x] = g.data[(y + m) * gw + x + m].re;
        }
    }
    out
}

/// Sliding minimum and maximum over a square of radius `r`.
fn min_max(p: &Plane, r: usize) -> (Plane, Plane) {
    let (w, h) = (p.width, p.height);
    let pass = |src: &Plane, horizontal: bool, f: fn(f32, f32) -> f32, init: f32| {
        let mut out = Plane::new(w, h);
        out.data.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            for (x, o) in row.iter_mut().enumerate() {
                let mut v = init;
                if horizontal {
                    for xx in x.saturating_sub(r)..(x + r + 1).min(w) {
                        v = f(v, src.data[y * w + xx]);
                    }
                } else {
                    for yy in y.saturating_sub(r)..(y + r + 1).min(h) {
                        v = f(v, src.data[yy * w + x]);
                    }
                }
                *o = v;
            }
        });
        out
    };
    let lo = pass(
        &pass(p, true, f32::min, f32::MAX),
        false,
        f32::min,
        f32::MAX,
    );
    let hi = pass(
        &pass(p, true, f32::max, f32::MIN),
        false,
        f32::max,
        f32::MIN,
    );
    (lo, hi)
}

/// Richardson–Lucy with total-variation damping (Dey et al.): multiplicative updates keep
/// values positive and ring far less than linear filters around box-shaped motion kernels.
fn richardson_lucy(p: &Plane, k: &Kernel, iterations: usize, tv: f32) -> Plane {
    const EPS: f32 = 0.01;
    let flipped = k.flipped();
    let obs: Vec<f32> = p.data.iter().map(|v| v + EPS).collect();
    let mut x = Plane {
        width: p.width,
        height: p.height,
        data: obs.clone(),
    };
    let (w, h) = (p.width, p.height);
    for _ in 0..iterations {
        let est = convolve(&x, k);
        let ratio = Plane {
            width: w,
            height: h,
            data: obs
                .iter()
                .zip(&est.data)
                .map(|(o, e)| o / e.max(1e-4))
                .collect(),
        };
        let corr = convolve(&ratio, &flipped);
        let prev = x.clone();
        x.data.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            for (xx, v) in row.iter_mut().enumerate() {
                let c = |dx: isize, dy: isize| prev.clamped(xx as isize + dx, y as isize + dy);
                let unit = |gx: f32, gy: f32| {
                    let n = (gx * gx + gy * gy).sqrt().max(1e-3);
                    (gx / n, gy / n)
                };
                let here = c(0, 0);
                let (ax, _) = unit(c(1, 0) - here, (c(0, 1) - c(0, -1)) / 2.0);
                let (bx, _) = unit(here - c(-1, 0), (c(-1, 1) - c(-1, -1)) / 2.0);
                let (_, ay) = unit((c(1, 0) - c(-1, 0)) / 2.0, c(0, 1) - here);
                let (_, by) = unit((c(1, -1) - c(-1, -1)) / 2.0, here - c(0, -1));
                let div = (ax - bx) + (ay - by);
                let denom = (1.0 - tv * div).max(0.2);
                *v = (here * corr.data[y * w + xx] / denom).clamp(1e-4, 1.0 + EPS);
            }
        });
    }
    x.data.iter_mut().for_each(|v| *v -= EPS);
    x
}

/// Deconvolves one plane and keeps the result near the blurred neighbourhood's range.
fn restore_plane(p: &Plane, k: &Kernel, strength: f32) -> Plane {
    // Gaussian kernels have no spectral zeros and Wiener filtering restores them cleanly; box
    // kernels from motion do, and Richardson–Lucy rings far less there.
    let d = if k.motion {
        richardson_lucy(p, k, RL_ITERATIONS, RL_TV)
    } else {
        wiener(p, k, LAMBDA)
    };
    let (lo, hi) = min_max(p, (k.spread().ceil() as usize).max(1));
    let mut out = p.clone();
    for i in 0..p.data.len() {
        let span = hi.data[i] - lo.data[i];
        let v = d.data[i].clamp(lo.data[i] - OVERSHOOT * span, hi.data[i] + OVERSHOOT * span);
        out.data[i] = p.data[i] + strength * (v - p.data[i]);
    }
    out
}

/// Spread of the blur across one clean step edge: its normal angle (degrees, 0–180) and the
/// variance of the edge's rise in pixels².
fn edge_spreads(p: &Plane, area: Rect) -> Vec<(f32, f32)> {
    const R: f32 = 14.0;
    const STEP: f32 = 0.25;
    let (w, h) = (p.width, p.height);
    let sample = |x: f32, y: f32| -> f32 {
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (xi, yi) = (x0 as isize, y0 as isize);
        let v = |dx: isize, dy: isize| p.clamped(xi + dx, yi + dy);
        v(0, 0) * (1.0 - fx) * (1.0 - fy)
            + v(1, 0) * fx * (1.0 - fy)
            + v(0, 1) * (1.0 - fx) * fy
            + v(1, 1) * fx * fy
    };
    let x0 = (area.x as usize).max(R as usize + 2);
    let y0 = (area.y as usize).max(R as usize + 2);
    let x1 = (area.right() as usize).min(w.saturating_sub(R as usize + 2));
    let y1 = (area.bottom() as usize).min(h.saturating_sub(R as usize + 2));
    let rows: Vec<Vec<(f32, f32)>> = (y0..y1)
        .into_par_iter()
        .map(|y| {
            let mut out = Vec::new();
            for x in x0..x1 {
                // Sobel gradient.
                let g = |dx: isize, dy: isize| {
                    p.at((x as isize + dx) as usize, (y as isize + dy) as usize)
                };
                let gx =
                    (g(1, -1) + 2.0 * g(1, 0) + g(1, 1)) - (g(-1, -1) + 2.0 * g(-1, 0) + g(-1, 1));
                let gy =
                    (g(-1, 1) + 2.0 * g(0, 1) + g(1, 1)) - (g(-1, -1) + 2.0 * g(0, -1) + g(1, -1));
                let m = (gx * gx + gy * gy).sqrt();
                if m < 0.25 {
                    continue;
                }
                let (nx, ny) = (gx / m, gy / m);
                // Keep only the strongest point across the edge.
                let mag = |px: f32, py: f32| {
                    let d =
                        sample(px + nx * 0.5, py + ny * 0.5) - sample(px - nx * 0.5, py - ny * 0.5);
                    d.abs()
                };
                let (fx, fy) = (x as f32, y as f32);
                let here = mag(fx, fy);
                if here < mag(fx + nx, fy + ny) || here < mag(fx - nx, fy - ny) {
                    continue;
                }
                // Profile across the edge, from dark side to bright side.
                let n = (2.0 * R / STEP) as usize + 1;
                let prof: Vec<f32> = (0..n)
                    .map(|i| {
                        let t = -R + i as f32 * STEP;
                        sample(fx + nx * t, fy + ny * t)
                    })
                    .collect();
                let k = (2.0 / STEP) as usize;
                let (lo, hi) = (&prof[..k], &prof[n - k..]);
                let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
                let (a, b) = (mean(lo), mean(hi));
                let c = b - a;
                if c < 0.15 {
                    continue;
                }
                let flat = |v: &[f32], m: f32| v.iter().all(|x| (x - m).abs() <= 0.04);
                if !flat(lo, a) || !flat(hi, b) {
                    continue;
                }
                // A step, not a line: the profile barely goes back on itself.
                let tv: f32 = prof.windows(2).map(|d| (d[1] - d[0]).abs()).sum();
                if tv > 1.15 * c {
                    continue;
                }
                let at = |level: f32| -> Option<f32> {
                    let target = a + level * c;
                    prof.windows(2)
                        .position(|d| d[0] < target && d[1] >= target)
                        .map(|i| {
                            let f = (target - prof[i]) / (prof[i + 1] - prof[i]).max(1e-6);
                            -R + (i as f32 + f) * STEP
                        })
                };
                let (Some(t10), Some(t90)) = (at(0.1), at(0.9)) else {
                    continue;
                };
                let spread = (t90 - t10) / 2.6;
                let angle = ny.atan2(nx).to_degrees().rem_euclid(180.0);
                out.push((angle, spread * spread));
            }
            out
        })
        .collect();
    rows.into_iter().flatten().collect()
}

/// Spread² of a sharp, anti-aliased edge as this measurement sees it.
const INTRINSIC: f32 = 0.45;
/// An edge within this much spread² of a sharp one counts as sharp.
const SHARP_EDGE: f32 = 0.35;
/// Sharp edges, against the fitted blur, that mark a page as not uniformly blurred: at least
/// this many, and at least 0.4 % of the measured edges.
const CONTRADICTING_MIN: usize = 12;
/// Spread² above sharp that the fitted blur must predict in an edge's direction before that
/// edge, measured sharp, contradicts it.
const PREDICTED_BLUR: f32 = 1.0;

/// Fits `spread²(θ) = A + B·cos²(θ − φ)` to the sharpest edges in each direction.
fn estimate_plane(p: &Plane, areas: &[Rect]) -> (Blur, f32) {
    let mut edges: Vec<(f32, f32)> = areas.iter().flat_map(|a| edge_spreads(p, *a)).collect();
    if edges.len() < 40 {
        return (Blur::Sharp, 0.0);
    }
    edges.sort_by(|a, b| a.1.total_cmp(&b.1));
    let bins = 12;
    let mut per: Vec<Vec<f32>> = vec![Vec::new(); bins];
    for (angle, v) in &edges {
        per[((angle / 180.0 * bins as f32) as usize).min(bins - 1)].push(*v);
    }
    // Low quantile per direction: the sharpest edges bound the blur.
    let mut pts: Vec<(f32, f32, f32)> = Vec::new();
    for (i, v) in per.iter().enumerate() {
        if v.len() < 6 {
            continue;
        }
        let q = v[v.len() / 5];
        let theta = ((i as f32 + 0.5) * 180.0 / bins as f32).to_radians();
        pts.push((theta, q, (v.len() as f32).sqrt()));
    }
    if pts.len() < 4 {
        // Too few directions to separate motion from defocus: treat as isotropic.
        let all: Vec<f32> = edges.iter().map(|e| e.1).collect();
        let q = all[all.len() / 5];
        let sigma = (q - INTRINSIC).max(0.0).sqrt();
        return if sigma < 0.9 {
            (Blur::Sharp, 0.5)
        } else {
            (Blur::Defocus { sigma }, 0.4)
        };
    }
    // Weighted least squares on c0 + c1·cos 2θ + c2·sin 2θ.
    let mut ata = [[0f64; 3]; 3];
    let mut atb = [0f64; 3];
    for &(t, v, wgt) in &pts {
        let row = [1.0, (2.0 * t).cos() as f64, (2.0 * t).sin() as f64];
        for i in 0..3 {
            for j in 0..3 {
                ata[i][j] += wgt as f64 * row[i] * row[j];
            }
            atb[i] += wgt as f64 * row[i] * v as f64;
        }
    }
    let Some([c0, c1, c2]) = solve3(ata, atb) else {
        return (Blur::Sharp, 0.0);
    };
    let amp = (c1 * c1 + c2 * c2).sqrt() as f32;
    let phi = (0.5 * c2.atan2(c1)).to_degrees().rem_euclid(180.0) as f32;
    let a_iso = (c0 as f32 - amp - INTRINSIC).max(0.0);
    let b = 2.0 * amp;
    let length = (12.0 * b).sqrt();
    let sigma = (c0 as f32 - INTRINSIC).max(0.0).sqrt();
    let fit: f32 = pts
        .iter()
        .map(|&(t, v, _)| {
            let m = c0 + c1 * (2.0 * t as f64).cos() + c2 * (2.0 * t as f64).sin();
            (v as f64 - m).abs() as f32
        })
        .sum::<f32>()
        / pts.len() as f32;
    // A blur over the whole page leaves no edge sharper than the blur predicts in its
    // direction. Painted depth of field, glows and speed lines next to crisp lettering do.
    let model = |t: f32| {
        let t = 2.0 * t.to_radians() as f64;
        (c0 + c1 * t.cos() + c2 * t.sin()) as f32
    };
    let contradicting = edges
        .iter()
        .filter(|&&(angle, v)| {
            v <= INTRINSIC + SHARP_EDGE && model(angle) >= INTRINSIC + PREDICTED_BLUR
        })
        .count();
    let uniform = contradicting < CONTRADICTING_MIN.max(edges.len() / 250);
    let confidence = ((edges.len() as f32 / 400.0).min(1.0)
        * (1.0 - fit / (c0 as f32).max(0.5)).clamp(0.0, 1.0))
    .clamp(0.0, 1.0)
        * uniform as u8 as f32;
    if length >= 4.0 && b > 2.0 * a_iso {
        // The motion direction is where edges are spread most; the cepstrum pins its length.
        let area = areas
            .iter()
            .copied()
            .max_by_key(|a| a.area())
            .unwrap_or_default();
        let length = cepstral_length(p, area, phi, length).unwrap_or(length);
        (Blur::Motion { length, angle: phi }, confidence)
    } else if sigma >= 0.9 {
        (Blur::Defocus { sigma }, confidence)
    } else {
        (Blur::Sharp, confidence)
    }
}

/// Length of straight motion along `angle` from the cepstrum: the box kernel's periodic
/// spectral zeros leave a negative peak at a distance equal to its length.
fn cepstral_length(p: &Plane, area: Rect, angle: f32, guess: f32) -> Option<f32> {
    let side = (area.width.min(area.height) as usize).min(512);
    if side < 64 {
        return None;
    }
    let n = if side.is_power_of_two() {
        side
    } else {
        side.next_power_of_two() / 2
    };
    let (cx, cy) = (
        area.x as usize + (area.width as usize - n) / 2,
        area.y as usize + (area.height as usize - n) / 2,
    );
    let mut g = Grid::new(n, n);
    let hann =
        |i: usize| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (n - 1) as f32).cos();
    let mut mean = 0f32;
    for y in 0..n {
        for x in 0..n {
            mean += p.at(cx + x, cy + y);
        }
    }
    mean /= (n * n) as f32;
    for y in 0..n {
        for x in 0..n {
            g.data[y * n + x] = C::new((p.at(cx + x, cy + y) - mean) * hann(x) * hann(y), 0.0);
        }
    }
    g.fft(false);
    for v in g.data.iter_mut() {
        *v = C::new((v.norm2().sqrt() + 1e-4).ln(), 0.0);
    }
    g.fft(true);
    let at = |x: f32, y: f32| -> f32 {
        let (xi, yi) = (x.floor() as isize, y.floor() as isize);
        let (fx, fy) = (x - x.floor(), y - y.floor());
        let v = |dx: isize, dy: isize| {
            let xx = (xi + dx).rem_euclid(n as isize) as usize;
            let yy = (yi + dy).rem_euclid(n as isize) as usize;
            g.data[yy * n + xx].re
        };
        v(0, 0) * (1.0 - fx) * (1.0 - fy)
            + v(1, 0) * fx * (1.0 - fy)
            + v(0, 1) * (1.0 - fx) * fy
            + v(1, 1) * fx * fy
    };
    let (sa, ca) = angle.to_radians().sin_cos();
    let lo = (0.7 * guess - 1.0).max(2.0);
    let hi = (1.6 * guess).min(n as f32 / 4.0);
    let mut best: Option<(f32, f32)> = None;
    let mut d = lo;
    while d <= hi {
        let v = at(d * ca, d * sa) + at(-d * ca, -d * sa);
        if best.is_none_or(|b| v < b.1) {
            best = Some((d, v));
        }
        d += 0.25;
    }
    // The kernel's taps span `length − 1` pixels between their centres; so does the peak.
    best.map(|b| b.0 + 1.0)
}

fn solve3(mut a: [[f64; 3]; 3], mut b: [f64; 3]) -> Option<[f64; 3]> {
    for i in 0..3 {
        let p = (i..3).max_by(|&x, &y| a[x][i].abs().total_cmp(&a[y][i].abs()))?;
        if a[p][i].abs() < 1e-12 {
            return None;
        }
        a.swap(i, p);
        b.swap(i, p);
        for r in 0..3 {
            if r != i {
                let f = a[r][i] / a[i][i];
                for c in 0..3 {
                    a[r][c] -= f * a[i][c];
                }
                b[r] -= f * b[i];
            }
        }
    }
    Some([b[0] / a[0][0], b[1] / a[1][1], b[2] / a[2][2]])
}

/// Estimates the blur of a page.
pub fn estimate(page: &Raster) -> (Blur, f32) {
    let luma = page.luma();
    estimate_plane(&luma, &[page.rect()])
}

/// Deconvolves a page with a known blur. `strength` blends from the input (0) to the full
/// result (1). Alpha is copied unchanged.
pub fn deconvolve(page: &Raster, blur: Blur, strength: f32) -> Raster {
    let Some(k) = Kernel::of(blur) else {
        return page.clone();
    };
    if strength <= 0.0 {
        return page.clone();
    }
    let planes: Vec<Plane> = page
        .color_planes()
        .iter()
        .map(|p| restore_plane(p, &k, strength.min(1.0)))
        .collect();
    let mut out = page.clone();
    out.set_color_planes(&planes);
    out
}

/// Deblurs a page as the settings ask, skipping it (or its sharp tiles) under automatic gating.
pub fn deblur(page: &Raster, settings: &DeblurSettings) -> (Raster, DeblurReport) {
    let unchanged = |estimate, confidence, tiles| {
        (
            page.clone(),
            DeblurReport {
                applied: false,
                estimate,
                confidence,
                tiles,
                tiles_applied: 0,
            },
        )
    };
    let strength = settings.strength.clamp(0.0, 1.0);
    if strength <= 0.0 || page.width < 16 || page.height < 16 {
        return unchanged(Blur::Sharp, 0.0, 0);
    }
    match settings.scope {
        Scope::Global => {
            let (blur, confidence) = estimate(page);
            if blur == Blur::Sharp || (settings.auto && confidence < GLOBAL_CONFIDENCE) {
                return unchanged(blur, confidence, 1);
            }
            let out = deconvolve(page, blur, strength);
            let applied = out != *page;
            (
                out,
                DeblurReport {
                    applied,
                    estimate: blur,
                    confidence,
                    tiles: 1,
                    tiles_applied: applied as usize,
                },
            )
        }
        Scope::Area(area) => {
            let area = area.clamp(page.width, page.height);
            if area.width < 16 || area.height < 16 {
                return unchanged(Blur::Sharp, 0.0, 0);
            }
            let luma = page.luma();
            let (blur, confidence) = estimate_plane(&luma, &[area]);
            let blur = if blur == Blur::Sharp && !settings.auto {
                // Asked explicitly: fall back to a mild defocus rather than doing nothing.
                Blur::Defocus { sigma: 1.0 }
            } else {
                blur
            };
            let Some(k) = Kernel::of(blur) else {
                return unchanged(blur, confidence, 1);
            };
            let context = area.pad(3 * k.radius().max(1) as u32 + 8, page.width, page.height);
            let sub = page.crop(context).expect("area inside page");
            let restored = deconvolve(&sub, blur, strength);
            let mut out = page.clone();
            let colors = page.layout.colors();
            for y in area.y..area.bottom() {
                for x in area.x..area.right() {
                    let src = restored.pixel(x - context.x, y - context.y).to_vec();
                    out.pixel_mut(x, y)[..colors].copy_from_slice(&src[..colors]);
                }
            }
            let applied = out != *page;
            (
                out,
                DeblurReport {
                    applied,
                    estimate: blur,
                    confidence,
                    tiles: 1,
                    tiles_applied: applied as usize,
                },
            )
        }
        Scope::Local => local(page, strength),
    }
}

/// Only tiles that measure as blurred change, blended smoothly where they meet sharp ones.
fn local(page: &Raster, strength: f32) -> (Raster, DeblurReport) {
    let luma = page.luma();
    let plan = match crate::tile::TilePlan::new(
        page.width,
        page.height,
        TILE.min(page.width.max(page.height)).max(16),
        TILE_OVERLAP.min(TILE.min(page.width.max(page.height)).max(16) / 2 - 1),
    ) {
        Ok(p) => p,
        Err(_) => {
            return (
                page.clone(),
                DeblurReport {
                    applied: false,
                    estimate: Blur::Sharp,
                    confidence: 0.0,
                    tiles: 0,
                    tiles_applied: 0,
                },
            );
        }
    };
    // Gate each tile by its sharpest edges, then estimate one kernel from all blurred tiles.
    let blurred_tile: Vec<bool> = plan
        .tiles
        .par_iter()
        .map(|t| {
            let mut e: Vec<f32> = edge_spreads(&luma, *t).into_iter().map(|e| e.1).collect();
            if e.len() < 12 {
                return false;
            }
            e.sort_by(f32::total_cmp);
            (e[e.len() / 5] - INTRINSIC).max(0.0).sqrt() >= 0.9
        })
        .collect();
    let blurred: Vec<Rect> = (0..plan.tiles.len())
        .filter(|&i| blurred_tile[i])
        .map(|i| plan.tiles[i])
        .collect();
    let none = |estimate, confidence| DeblurReport {
        applied: false,
        estimate,
        confidence,
        tiles: plan.tiles.len(),
        tiles_applied: 0,
    };
    if blurred.is_empty() {
        return (page.clone(), none(Blur::Sharp, 0.0));
    }
    let (blur, confidence) = estimate_plane(&luma, &blurred);
    if blur == Blur::Sharp || confidence < GLOBAL_CONFIDENCE {
        return (page.clone(), none(blur, confidence));
    }
    let applied: Vec<usize> = (0..plan.tiles.len()).filter(|&i| blurred_tile[i]).collect();
    let report = |n: usize| DeblurReport {
        applied: n > 0,
        estimate: blur,
        confidence,
        tiles: plan.tiles.len(),
        tiles_applied: n,
    };
    // Partition-of-unity weights over all tiles; tiles left alone contribute nothing.
    let weight = |t: &Rect, x: u32, y: u32| -> f32 {
        let ramp = |p: u32, a: u32, b: u32, edge_a: bool, edge_b: bool| -> f32 {
            let l = if edge_a {
                f32::INFINITY
            } else {
                (p - a) as f32 + 0.5
            };
            let r = if edge_b {
                f32::INFINITY
            } else {
                (b - p) as f32 - 0.5
            };
            l.min(r).clamp(1e-3, 1e6)
        };
        ramp(x, t.x, t.right(), t.x == 0, t.right() == page.width)
            * ramp(y, t.y, t.bottom(), t.y == 0, t.bottom() == page.height)
    };
    let colors = page.layout.colors();
    let c = page.channels();
    let (w, h) = (page.width as usize, page.height as usize);
    let mut acc = vec![0f32; w * h * colors];
    let mut covered = vec![false; w * h];
    let planes = page.color_planes();
    for &i in &applied {
        let t = plan.tiles[i];
        let k = Kernel::of(blur).expect("blurred");
        let context = t.pad(3 * k.radius().max(1) as u32 + 8, page.width, page.height);
        for (ch, p) in planes.iter().enumerate() {
            let sub = crop_plane(p, context);
            let r = restore_plane(&sub, &k, strength);
            for y in t.y..t.bottom() {
                for x in t.x..t.right() {
                    let total: f32 = plan
                        .tiles
                        .iter()
                        .filter(|o| o.contains(x, y))
                        .map(|o| weight(o, x, y))
                        .sum();
                    let wt = weight(&t, x, y) / total;
                    let idx = y as usize * w + x as usize;
                    let orig = p.data[idx];
                    let v = r.data[(y - context.y) as usize * context.width as usize
                        + (x - context.x) as usize];
                    acc[idx * colors + ch] += wt * (v - orig);
                    covered[idx] = true;
                }
            }
        }
    }
    let mut out = page.clone();
    for idx in 0..w * h {
        if !covered[idx] {
            continue;
        }
        for ch in 0..colors {
            let v = planes[ch].data[idx] + acc[idx * colors + ch];
            out.data[idx * c + ch] = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    let n = applied.len();
    (out, report(n))
}

/// A blur kernel as sparse taps `(dx, dy, weight)` summing to one.
#[derive(Clone, Debug, PartialEq)]
pub struct Kernel {
    pub taps: Vec<(i32, i32, f32)>,
    /// A straight-motion (box-shaped) kernel.
    pub motion: bool,
}

impl Kernel {
    pub fn gaussian(sigma: f32) -> Self {
        let r = (sigma * 3.0).ceil().max(1.0) as i32;
        let mut taps = Vec::new();
        for dy in -r..=r {
            for dx in -r..=r {
                let w = (-((dx * dx + dy * dy) as f32) / (2.0 * sigma * sigma)).exp();
                if w > 1e-4 {
                    taps.push((dx, dy, w));
                }
            }
        }
        Self::normalized(taps, false)
    }

    /// A line of `length` pixels through the centre at `angle` degrees, anti-aliased.
    pub fn motion(length: f32, angle: f32) -> Self {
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
        Self::normalized(acc.into_iter().map(|((x, y), w)| (x, y, w)).collect(), true)
    }

    pub fn of(blur: Blur) -> Option<Self> {
        match blur {
            Blur::Sharp => None,
            Blur::Defocus { sigma } => Some(Self::gaussian(sigma)),
            Blur::Motion { length, angle } => Some(Self::motion(length, angle)),
        }
    }

    fn normalized(mut taps: Vec<(i32, i32, f32)>, motion: bool) -> Self {
        let s: f32 = taps.iter().map(|t| t.2).sum();
        taps.iter_mut().for_each(|t| t.2 /= s);
        Self { taps, motion }
    }

    /// The kernel turned by 180°, used for the adjoint in Richardson–Lucy.
    pub fn flipped(&self) -> Self {
        Self {
            taps: self.taps.iter().map(|&(x, y, w)| (-x, -y, w)).collect(),
            motion: self.motion,
        }
    }

    /// Root mean square distance of the taps from the centre, in pixels.
    pub fn spread(&self) -> f32 {
        self.taps
            .iter()
            .map(|&(x, y, w)| w * (x * x + y * y) as f32)
            .sum::<f32>()
            .sqrt()
    }

    pub fn radius(&self) -> i32 {
        self.taps
            .iter()
            .map(|t| t.0.abs().max(t.1.abs()))
            .max()
            .unwrap_or(0)
    }
}

/// Convolution with clamped edges.
pub fn convolve(p: &Plane, k: &Kernel) -> Plane {
    let (w, h) = (p.width, p.height);
    let mut out = Plane::new(w, h);
    out.data.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, o) in row.iter_mut().enumerate() {
            let mut s = 0.0;
            for &(dx, dy, kw) in &k.taps {
                s += kw * p.clamped(x as isize - dx as isize, y as isize - dy as isize);
            }
            *o = s;
        }
    });
    out
}

/// Blends the runtime's `deblur` output into the page: `page + strength · (model − page)`.
/// The page's layout is kept: its alpha byte for byte, and grey stays grey (the model's colour
/// output is reduced to luma).
pub fn apply(page: &Raster, model: &Raster, strength: f32) -> Result<Raster> {
    if (model.width, model.height) != (page.width, page.height) {
        return Err(Error::Invalid(format!(
            "deblur output is {}×{}, page is {}×{}",
            model.width, model.height, page.width, page.height
        )));
    }
    let s = strength.clamp(0.0, 1.0);
    if s == 0.0 {
        return Ok(page.clone());
    }
    let colors = page.layout.colors();
    let model = if model.layout.colors() == colors {
        model.clone()
    } else if colors == 1 {
        let luma = model.luma();
        let mut grey = Raster::new(page.width, page.height, Layout::Gray);
        for (o, v) in grey.data.iter_mut().zip(&luma.data) {
            *o = (v * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        grey
    } else {
        Raster::from_image(model.to_image().to_rgb8().into())
    };
    let mut out = page.clone();
    let (pc, mc) = (page.channels(), model.channels());
    for (o, m) in out.data.chunks_mut(pc).zip(model.data.chunks(mc)) {
        for c in 0..colors {
            let a = o[c] as f32;
            o[c] = (a + s * (m[c] as f32 - a)).round().clamp(0.0, 255.0) as u8;
        }
    }
    Ok(out)
}
