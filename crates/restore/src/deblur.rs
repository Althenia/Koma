//! Blending the runtime deblur model's output back into a page.
//!
//! Deblur inference runs a pinned restoration model (`restormer-motion`) in the desktop runtime.
//! This module blends the model's output into the page by `strength`, keeps alpha byte for byte,
//! keeps grey pages grey, and supports area-scoped blending with exact outside-area equality.

use crate::{Error, Layout, Raster, Rect, Result};

fn match_layout(page_layout: Layout, model: &Raster) -> Raster {
    let colors = page_layout.colors();
    if model.layout.colors() == colors {
        model.clone()
    } else if colors == 1 {
        let luma = model.luma();
        let mut grey = Raster::new(model.width, model.height, Layout::Gray);
        for (o, v) in grey.data.iter_mut().zip(&luma.data) {
            *o = (v * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        grey
    } else {
        Raster::from_image(model.to_image().to_rgb8().into())
    }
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
    let model = match_layout(page.layout, model);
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

/// Blends a context-cropped deblur model output into `page` only inside `area`.
/// Every pixel outside `area`, and alpha everywhere, stays byte-identical to `page`.
pub fn apply_area(
    page: &Raster,
    area: Rect,
    model: &Raster,
    context: Rect,
    strength: f32,
) -> Result<Raster> {
    if (model.width, model.height) != (context.width, context.height) {
        return Err(Error::Invalid(format!(
            "deblur crop output is {}×{}, context is {}×{}",
            model.width, model.height, context.width, context.height
        )));
    }
    let area = area.clamp(page.width, page.height);
    if area.width == 0 || area.height == 0 {
        return Ok(page.clone());
    }
    if area.x < context.x
        || area.y < context.y
        || area.right() > context.right()
        || area.bottom() > context.bottom()
    {
        return Err(Error::Invalid(format!(
            "deblur area {area:?} lies outside context {context:?}"
        )));
    }
    let s = strength.clamp(0.0, 1.0);
    if s == 0.0 {
        return Ok(page.clone());
    }
    let colors = page.layout.colors();
    let model = match_layout(page.layout, model);
    let mut out = page.clone();
    for y in area.y..area.bottom() {
        for x in area.x..area.right() {
            let mp = model.pixel(x - context.x, y - context.y);
            let op = out.pixel_mut(x, y);
            for c in 0..colors {
                let a = op[c] as f32;
                op[c] = (a + s * (mp[c] as f32 - a)).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Ok(out)
}
