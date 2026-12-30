//! Plain baselines that restoration must beat: bicubic enlargement and sharpen-only.

use crate::Raster;
use crate::metrics::gaussian;

/// Bicubic (Catmull–Rom) enlargement by a whole factor.
pub fn bicubic(page: &Raster, factor: u32) -> Raster {
    page.resize(page.width * factor, page.height * factor)
}

/// Unsharp mask: `page + amount × (page − blur(page, sigma))`, alpha untouched.
pub fn sharpen(page: &Raster, sigma: f32, amount: f32) -> Raster {
    let mut out = page.clone();
    let planes: Vec<_> = page
        .color_planes()
        .into_iter()
        .map(|p| {
            let b = gaussian(&p, sigma);
            let mut q = p.clone();
            for (v, bv) in q.data.iter_mut().zip(&b.data) {
                *v += amount * (*v - bv);
            }
            q
        })
        .collect();
    out.set_color_planes(&planes);
    out
}
