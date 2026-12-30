//! Plain baselines that restoration must beat: bicubic enlargement and sharpen-only.

use crate::Raster;
use crate::metrics::gaussian;

/// Bicubic (Catmull–Rom) enlargement by a whole factor.
pub fn bicubic(page: &Raster, factor: u32) -> Raster {
    let image = page.to_image().resize_exact(
        page.width * factor,
        page.height * factor,
        image::imageops::FilterType::CatmullRom,
    );
    let mut out = Raster::from_image(image);
    out.layout = page.layout;
    out
}

/// Reduction by a whole factor, averaging each `factor` × `factor` block (area averaging).
/// Edges that do not fill a block are cropped.
pub fn reduce(page: &Raster, factor: u32) -> Raster {
    let (w, h) = (page.width / factor, page.height / factor);
    let c = page.channels();
    let mut out = Raster::new(w, h, page.layout);
    let n = factor * factor;
    for y in 0..h {
        for x in 0..w {
            let mut sum = vec![0u32; c];
            for dy in 0..factor {
                for dx in 0..factor {
                    for (k, s) in sum.iter_mut().enumerate() {
                        *s += page.pixel(x * factor + dx, y * factor + dy)[k] as u32;
                    }
                }
            }
            let px = out.pixel_mut(x, y);
            for k in 0..c {
                px[k] = ((sum[k] + n / 2) / n) as u8;
            }
        }
    }
    out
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
