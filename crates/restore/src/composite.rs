//! The contract around a generative model: what it is shown and where its output may land.
//!
//! A mask's box is padded with context, scaled uniformly to the model's size and padded to its
//! alignment; the model's output is mapped back by the exact inverse; and only pixels inside the
//! accepted mask change, blended over an internal feather. Every pixel outside the mask is the
//! decoded original, bit for bit.

use crate::{Error, Layout, Mask, Raster, Rect, Result};
use serde::{Deserialize, Serialize};

pub use crate::recipe::Context;

/// Input size rules of a model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSize {
    /// The longer side of the scaled context, in model pixels.
    pub long_side: u32,
    /// Both sides of the model input are multiples of this.
    pub align: u32,
    /// The largest enlargement applied to small crops.
    pub max_upscale: u32,
}

impl Default for ModelSize {
    fn default() -> Self {
        Self {
            long_side: 1024,
            align: 16,
            max_upscale: 4,
        }
    }
}

/// How one crop of the page maps into a model input and back.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContextPlan {
    /// Source pixels shown to the model, including context.
    pub crop: Rect,
    /// Model pixels per source pixel, the same on both axes.
    pub scale: f64,
    /// Size of the scaled crop inside the model input.
    pub content: (u32, u32),
    /// Size of the model input, a multiple of the alignment.
    pub canvas: (u32, u32),
    /// Top-left of the scaled crop inside the model input.
    pub offset: (u32, u32),
}

fn align_up(v: u32, a: u32) -> u32 {
    v.div_ceil(a.max(1)) * a.max(1)
}

/// Plans the model input for a mask box on a `width` × `height` page.
pub fn plan(
    width: u32,
    height: u32,
    bounds: Rect,
    context: Context,
    size: ModelSize,
) -> Result<ContextPlan> {
    if bounds.is_empty() || bounds.right() > width || bounds.bottom() > height {
        return Err(Error::Invalid(
            "mask box is empty or outside the page".into(),
        ));
    }
    if size.long_side == 0 || size.align == 0 {
        return Err(Error::Invalid("model size must be positive".into()));
    }
    let crop = match context {
        Context::FullPage => Rect::new(0, 0, width, height),
        Context::Crop { pad } => bounds.pad(pad, width, height),
    };
    let long = crop.width.max(crop.height) as f64;
    let scale = (size.long_side as f64 / long).min(size.max_upscale.max(1) as f64);
    let content = (
        ((crop.width as f64 * scale).round() as u32).max(1),
        ((crop.height as f64 * scale).round() as u32).max(1),
    );
    let canvas = (
        align_up(content.0, size.align),
        align_up(content.1, size.align),
    );
    let offset = ((canvas.0 - content.0) / 2, (canvas.1 - content.1) / 2);
    Ok(ContextPlan {
        crop,
        scale,
        content,
        canvas,
        offset,
    })
}

/// Places `content` inside a `canvas` repeating its edge pixels into the padding.
fn pad_edges(content: &Raster, canvas: (u32, u32), offset: (u32, u32)) -> Raster {
    let mut out = Raster::new(canvas.0, canvas.1, content.layout);
    for y in 0..canvas.1 {
        let sy = (y as i64 - offset.1 as i64).clamp(0, content.height as i64 - 1) as u32;
        for x in 0..canvas.0 {
            let sx = (x as i64 - offset.0 as i64).clamp(0, content.width as i64 - 1) as u32;
            out.pixel_mut(x, y).copy_from_slice(content.pixel(sx, sy));
        }
    }
    out
}

/// The model input for a plan: the crop scaled uniformly and edge-padded to the aligned size.
pub fn prepare(page: &Raster, plan: &ContextPlan) -> Result<Raster> {
    let crop = page.crop(plan.crop)?;
    let scaled = crop.resize(plan.content.0, plan.content.1);
    Ok(pad_edges(&scaled, plan.canvas, plan.offset))
}

/// The mask in model input coordinates, 255 inside, for models that take one.
pub fn prepare_mask(mask: &Mask, plan: &ContextPlan) -> Raster {
    let mut out = Raster::new(plan.canvas.0, plan.canvas.1, Layout::Gray);
    for y in 0..plan.content.1 {
        let sy = plan.crop.y
            + ((y as f64 + 0.5) / plan.scale)
                .floor()
                .min(plan.crop.height as f64 - 1.0) as u32;
        for x in 0..plan.content.0 {
            let sx = plan.crop.x
                + ((x as f64 + 0.5) / plan.scale)
                    .floor()
                    .min(plan.crop.width as f64 - 1.0) as u32;
            if mask.get(sx, sy) {
                out.pixel_mut(x + plan.offset.0, y + plan.offset.1)[0] = 255;
            }
        }
    }
    out
}

/// Converts a model output to the page's layout. Grey pages get luminance; alpha comes from
/// `alpha_from` (the page crop) because models do not produce it.
fn to_layout(output: &Raster, layout: Layout, alpha_from: Option<&Raster>) -> Raster {
    if output.layout == layout {
        return output.clone();
    }
    let mut out = Raster::new(output.width, output.height, layout);
    let oc = output.layout.colors();
    for y in 0..output.height {
        for x in 0..output.width {
            let p = output.pixel(x, y);
            let rgb = if oc == 1 {
                [p[0]; 3]
            } else {
                [p[0], p[1], p[2]]
            };
            let gray = (0.299 * rgb[0] as f32 + 0.587 * rgb[1] as f32 + 0.114 * rgb[2] as f32)
                .round() as u8;
            let alpha = alpha_from.map_or(255, |a| *a.pixel(x, y).last().expect("pixel"));
            let q = out.pixel_mut(x, y);
            match layout {
                Layout::Gray => q[0] = gray,
                Layout::GrayAlpha => {
                    q[0] = gray;
                    q[1] = alpha;
                }
                Layout::Rgb => q.copy_from_slice(&rgb),
                Layout::Rgba => {
                    q[..3].copy_from_slice(&rgb);
                    q[3] = alpha;
                }
            }
        }
    }
    out
}

/// Maps a model output back onto the crop: removes the padding and inverts the scale.
/// Outputs at a whole multiple of the input size are accepted.
pub fn restore(output: &Raster, plan: &ContextPlan, layout: Layout) -> Result<Raster> {
    let (cw, ch) = plan.canvas;
    if !output.width.is_multiple_of(cw)
        || !output.height.is_multiple_of(ch)
        || output.width / cw != output.height / ch
        || output.width < cw
    {
        return Err(Error::Invalid(format!(
            "model returned {}×{} for a {cw}×{ch} input",
            output.width, output.height
        )));
    }
    let k = output.width / cw;
    let content = Rect::new(
        plan.offset.0 * k,
        plan.offset.1 * k,
        plan.content.0 * k,
        plan.content.1 * k,
    );
    let back = output
        .crop(content)?
        .resize(plan.crop.width, plan.crop.height);
    Ok(to_layout(&back, layout, None))
}

/// Blend weight per pixel of `area`: zero outside the mask, rising from the mask edge to one at
/// `feather` pixels inside.
pub fn feather(mask: &Mask, area: Rect, feather: u32) -> Vec<f32> {
    if feather == 0 {
        let mut w = Vec::with_capacity(area.area() as usize);
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                w.push(mask.get(x, y) as u8 as f32);
            }
        }
        return w;
    }
    let d = mask.distance_field(area, true);
    d.iter()
        .map(|&d2| (d2.sqrt() / feather as f32).min(1.0))
        .collect()
}

/// Composites a crop-sized result into the page inside `mask` only. Alpha stays the page's own.
pub fn composite(
    page: &Raster,
    result: &Raster,
    crop: Rect,
    mask: &Mask,
    feather_px: u32,
) -> Result<Raster> {
    if result.width != crop.width || result.height != crop.height {
        return Err(Error::Invalid("result size differs from its crop".into()));
    }
    let Some(bounds) = mask.bounds() else {
        return Ok(page.clone());
    };
    if bounds.intersect(&crop) != Some(bounds) {
        return Err(Error::Invalid(
            "mask reaches outside the crop the model saw".into(),
        ));
    }
    let result = to_layout(result, page.layout, None);
    let weights = feather(mask, bounds, feather_px);
    let colors = page.layout.colors();
    let mut out = page.clone();
    for y in bounds.y..bounds.bottom() {
        for x in bounds.x..bounds.right() {
            let a = weights[((y - bounds.y) * bounds.width + (x - bounds.x)) as usize];
            if a <= 0.0 {
                continue;
            }
            let g = result.pixel(x - crop.x, y - crop.y);
            let p = out.pixel_mut(x, y);
            for c in 0..colors {
                p[c] = if a >= 1.0 {
                    g[c]
                } else {
                    (a * g[c] as f32 + (1.0 - a) * p[c] as f32).round() as u8
                };
            }
        }
    }
    Ok(out)
}

/// Pixels outside `mask` whose bytes differ between two pages of the same size.
pub fn changed_outside(original: &Raster, result: &Raster, mask: &Mask) -> u64 {
    assert_eq!(
        (original.width, original.height, original.layout),
        (result.width, result.height, result.layout)
    );
    let mut n = 0;
    for y in 0..original.height {
        for x in 0..original.width {
            if !mask.get(x, y) && original.pixel(x, y) != result.pixel(x, y) {
                n += 1;
            }
        }
    }
    n
}

/// Groups the mask into crops: parts whose padded boxes overlap share one model call.
pub fn crops(mask: &Mask, context: Context) -> Vec<Rect> {
    let (w, h) = (mask.width, mask.height);
    let Some(bounds) = mask.bounds() else {
        return Vec::new();
    };
    let pad = match context {
        Context::FullPage => return vec![bounds],
        Context::Crop { pad } => pad,
    };
    // Boxes of 4-connected parts, found on a coarse grid to stay fast on large pages.
    let cell = 8u32;
    let gw = bounds.width.div_ceil(cell) as usize;
    let gh = bounds.height.div_ceil(cell) as usize;
    let mut grid = vec![false; gw * gh];
    for y in bounds.y..bounds.bottom() {
        for x in bounds.x..bounds.right() {
            if mask.get(x, y) {
                grid[((y - bounds.y) / cell) as usize * gw + ((x - bounds.x) / cell) as usize] =
                    true;
            }
        }
    }
    let mut seen = vec![false; gw * gh];
    let mut boxes: Vec<Rect> = Vec::new();
    for start in 0..grid.len() {
        if !grid[start] || seen[start] {
            continue;
        }
        let mut stack = vec![start];
        seen[start] = true;
        let mut b = Rect::default();
        while let Some(i) = stack.pop() {
            let (gx, gy) = ((i % gw) as u32, (i / gw) as u32);
            b = b.union(
                &Rect::new(bounds.x + gx * cell, bounds.y + gy * cell, cell, cell).clamp(w, h),
            );
            for (dx, dy) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
                let (nx, ny) = (gx as i64 + dx, gy as i64 + dy);
                if nx >= 0 && ny >= 0 && (nx as usize) < gw && (ny as usize) < gh {
                    let j = ny as usize * gw + nx as usize;
                    if grid[j] && !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        boxes.push(b);
    }
    // Merge boxes whose context would overlap.
    loop {
        let mut merged = false;
        'outer: for i in 0..boxes.len() {
            for j in i + 1..boxes.len() {
                if boxes[i]
                    .pad(pad, w, h)
                    .intersect(&boxes[j].pad(pad, w, h))
                    .is_some()
                {
                    boxes[i] = boxes[i].union(&boxes[j]);
                    boxes.remove(j);
                    merged = true;
                    break 'outer;
                }
            }
        }
        if !merged {
            break;
        }
    }
    // Tighten each box to the mask pixels it holds.
    boxes
        .into_iter()
        .filter_map(|b| {
            let mut part = Mask::from_rect(w, h, b);
            part.intersect_with(mask);
            part.bounds()
        })
        .collect()
}

/// The mask as composited: grown by a fixed Euclidean margin of `feather_px`, so the feather
/// blends in that margin and every pixel of the mask itself is fully replaced.
pub fn grown(mask: &Mask, feather_px: u32) -> Mask {
    let mut m = mask.clone();
    m.dilate(feather_px);
    m
}

/// Runs a model over every masked part of a page and composites the results.
///
/// The mask is first grown by the feather width ([`grown`]); nothing outside the grown mask
/// changes. Returns `Ok(None)` without calling the model when the mask is empty. The model
/// receives the prepared input and the grown mask in input coordinates and returns an image of
/// the input size (or a whole multiple of it).
pub fn reconstruct(
    page: &Raster,
    mask: &Mask,
    context: Context,
    size: ModelSize,
    feather_px: u32,
    mut model: impl FnMut(&Raster, &Raster) -> Result<Raster>,
) -> Result<Option<Raster>> {
    if mask.width != page.width || mask.height != page.height {
        return Err(Error::Invalid("mask and page sizes differ".into()));
    }
    let mask = &grown(mask, feather_px);
    let parts = crops(mask, context);
    if parts.is_empty() {
        return Ok(None);
    }
    let mut out = page.clone();
    for bounds in parts {
        let plan = plan(page.width, page.height, bounds, context, size)?;
        let input = prepare(page, &plan)?;
        let mut part = Mask::from_rect(mask.width, mask.height, bounds);
        part.intersect_with(mask);
        let model_mask = prepare_mask(&part, &plan);
        let output = model(&input, &model_mask)?;
        let back = restore(&output, &plan, page.layout)?;
        out = composite(&out, &back, plan.crop, &part, feather_px)?;
    }
    Ok(Some(out))
}
