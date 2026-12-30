//! Picture quality and detection measures used by tests and the evaluation.

use crate::{Mask, Plane, Raster, Rect};

/// Peak signal-to-noise ratio in dB over colour channels; infinite for identical pages.
pub fn psnr(a: &Raster, b: &Raster) -> f64 {
    psnr_in(a, b, a.rect())
}

/// PSNR inside `area` only.
pub fn psnr_in(a: &Raster, b: &Raster, area: Rect) -> f64 {
    assert_eq!(
        (a.width, a.height, a.layout),
        (b.width, b.height, b.layout),
        "pages differ in size or layout"
    );
    let colors = a.layout.colors();
    let mut sum = 0f64;
    let mut n = 0u64;
    for y in area.y..area.bottom() {
        for x in area.x..area.right() {
            let (p, q) = (a.pixel(x, y), b.pixel(x, y));
            for c in 0..colors {
                let d = p[c] as f64 - q[c] as f64;
                sum += d * d;
                n += 1;
            }
        }
    }
    if sum == 0.0 || n == 0 {
        return f64::INFINITY;
    }
    10.0 * (255.0f64 * 255.0 / (sum / n as f64)).log10()
}

fn gauss_kernel(sigma: f32) -> Vec<f32> {
    let r = (sigma * 3.0).ceil() as i32;
    let mut k: Vec<f32> = (-r..=r)
        .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let s: f32 = k.iter().sum();
    k.iter_mut().for_each(|v| *v /= s);
    k
}

/// Separable convolution with clamped edges.
pub(crate) fn separable(p: &Plane, k: &[f32]) -> Plane {
    let r = (k.len() / 2) as isize;
    let (w, h) = (p.width, p.height);
    let mut tmp = Plane::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let mut s = 0.0;
            for (i, kv) in k.iter().enumerate() {
                s += kv * p.clamped(x as isize + i as isize - r, y as isize);
            }
            tmp.data[y * w + x] = s;
        }
    }
    let mut out = Plane::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let mut s = 0.0;
            for (i, kv) in k.iter().enumerate() {
                s += kv * tmp.clamped(x as isize, y as isize + i as isize - r);
            }
            out.data[y * w + x] = s;
        }
    }
    out
}

pub(crate) fn gaussian(p: &Plane, sigma: f32) -> Plane {
    if sigma <= 0.0 {
        return p.clone();
    }
    separable(p, &gauss_kernel(sigma))
}

/// Structural similarity of luminance (Gaussian window, σ = 1.5).
pub fn ssim(a: &Raster, b: &Raster) -> f64 {
    assert_eq!(
        (a.width, a.height),
        (b.width, b.height),
        "pages differ in size"
    );
    let (x, y) = (a.luma(), b.luma());
    let mul = |p: &Plane, q: &Plane| Plane {
        width: p.width,
        height: p.height,
        data: p.data.iter().zip(&q.data).map(|(a, b)| a * b).collect(),
    };
    let mx = gaussian(&x, 1.5);
    let my = gaussian(&y, 1.5);
    let sxx = gaussian(&mul(&x, &x), 1.5);
    let syy = gaussian(&mul(&y, &y), 1.5);
    let sxy = gaussian(&mul(&x, &y), 1.5);
    let (c1, c2) = (0.01f64.powi(2), 0.03f64.powi(2));
    let mut total = 0f64;
    for i in 0..x.data.len() {
        let (mx, my) = (mx.data[i] as f64, my.data[i] as f64);
        let vx = sxx.data[i] as f64 - mx * mx;
        let vy = syy.data[i] as f64 - my * my;
        let cxy = sxy.data[i] as f64 - mx * my;
        total +=
            ((2.0 * mx * my + c1) * (2.0 * cxy + c2)) / ((mx * mx + my * my + c1) * (vx + vy + c2));
    }
    total / x.data.len() as f64
}

/// IoU with a "don't care" zone: predictions inside `may` are not false positives, and only
/// `must` (a subset of `may`) has to be covered. `|p ∩ may| / |p ∪ must|`.
pub fn iou_ignoring(predicted: &Mask, must: &Mask, may: &Mask) -> f64 {
    let hit = predicted.intersection_area(may) as f64;
    let union = (predicted.area() + must.area() - predicted.intersection_area(must)) as f64;
    if union == 0.0 {
        1.0
    } else {
        hit.min(union) / union
    }
}

/// Region-level detection counts against ground truth: a prediction matches a truth region
/// when their masks overlap with IoU of at least `min_iou`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Matches {
    pub true_positives: usize,
    pub false_positives: usize,
    pub false_negatives: usize,
}

impl Matches {
    pub fn add(&mut self, o: Matches) {
        self.true_positives += o.true_positives;
        self.false_positives += o.false_positives;
        self.false_negatives += o.false_negatives;
    }

    pub fn precision(&self) -> f64 {
        let d = self.true_positives + self.false_positives;
        if d == 0 {
            1.0
        } else {
            self.true_positives as f64 / d as f64
        }
    }

    pub fn recall(&self) -> f64 {
        let d = self.true_positives + self.false_negatives;
        if d == 0 {
            1.0
        } else {
            self.true_positives as f64 / d as f64
        }
    }
}

pub fn match_regions(predicted: &[Mask], truth: &[Mask], min_iou: f64) -> Matches {
    let mut used = vec![false; predicted.len()];
    let mut m = Matches::default();
    for t in truth {
        let best = predicted
            .iter()
            .enumerate()
            .filter(|(i, _)| !used[*i])
            .map(|(i, p)| (i, p.iou(t)))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        match best {
            Some((i, iou)) if iou >= min_iou => {
                used[i] = true;
                m.true_positives += 1;
            }
            _ => m.false_negatives += 1,
        }
    }
    m.false_positives = used.iter().filter(|u| !**u).count();
    m
}
