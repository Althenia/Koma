//! Deblur by deconvolution with an estimated blur kernel.

use crate::{DeblurSettings, Raster};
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

/// Estimates the blur of a page.
pub fn estimate(page: &Raster) -> (Blur, f32) {
    let _ = page;
    (Blur::Sharp, 0.0)
}

/// Deconvolves a page with a known blur.
pub fn deconvolve(page: &Raster, blur: Blur, strength: f32) -> Raster {
    let _ = (blur, strength);
    page.clone()
}

/// Deblurs a page as the settings ask, skipping it (or its sharp tiles) under automatic gating.
pub fn deblur(page: &Raster, settings: &DeblurSettings) -> (Raster, DeblurReport) {
    let _ = settings;
    (
        page.clone(),
        DeblurReport {
            applied: false,
            estimate: Blur::Sharp,
            confidence: 0.0,
            tiles: 0,
            tiles_applied: 0,
        },
    )
}

/// A blur kernel as sparse taps `(dx, dy, weight)` summing to one.
#[derive(Clone, Debug, PartialEq)]
pub struct Kernel {
    pub taps: Vec<(i32, i32, f32)>,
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
        Self::normalized(taps)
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
        Self::normalized(acc.into_iter().map(|((x, y), w)| (x, y, w)).collect())
    }

    pub fn of(blur: Blur) -> Option<Self> {
        match blur {
            Blur::Sharp => None,
            Blur::Defocus { sigma } => Some(Self::gaussian(sigma)),
            Blur::Motion { length, angle } => Some(Self::motion(length, angle)),
        }
    }

    fn normalized(mut taps: Vec<(i32, i32, f32)>) -> Self {
        let s: f32 = taps.iter().map(|t| t.2).sum();
        taps.iter_mut().for_each(|t| t.2 /= s);
        Self { taps }
    }

    /// The kernel turned by 180°, used for the adjoint in Richardson–Lucy.
    pub fn flipped(&self) -> Self {
        Self {
            taps: self.taps.iter().map(|&(x, y, w)| (-x, -y, w)).collect(),
        }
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
pub fn convolve(p: &crate::Plane, k: &Kernel) -> crate::Plane {
    use rayon::prelude::*;
    let (w, h) = (p.width, p.height);
    let mut out = crate::Plane::new(w, h);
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
