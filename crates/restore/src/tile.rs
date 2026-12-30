//! Overlapping tiles for super-resolution with seamless blending in bounded memory.
//!
//! The runtime runs the model on each tile of a [`TilePlan`] in order and hands each output to a
//! [`Blender`]. Overlaps are blended with weights that sum to exactly one, and only one band of
//! tile rows is held in floating point at a time.

use crate::{Error, Layout, Raster, Rect, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TilePlan {
    pub width: u32,
    pub height: u32,
    pub tile: u32,
    pub overlap: u32,
    /// Tile rectangles in source pixels, row by row.
    pub tiles: Vec<Rect>,
    columns: Vec<(u32, u32)>,
    rows: Vec<(u32, u32)>,
}

fn spans(len: u32, tile: u32, overlap: u32) -> Vec<(u32, u32)> {
    if len <= tile {
        return vec![(0, len)];
    }
    let step = tile - overlap;
    let mut out = Vec::new();
    let mut start = 0;
    loop {
        if start + tile >= len {
            out.push((len - tile, len));
            break;
        }
        out.push((start, start + tile));
        start += step;
    }
    out.dedup();
    out
}

impl TilePlan {
    /// Tiles of at most `tile` pixels overlapping by `overlap` (less than half a tile).
    pub fn new(width: u32, height: u32, tile: u32, overlap: u32) -> Result<Self> {
        if width == 0 || height == 0 || tile < 16 || overlap * 2 > tile {
            return Err(Error::Invalid(
                "tiles need a page, at least 16 pixels and an overlap under half a tile".into(),
            ));
        }
        let columns = spans(width, tile, overlap);
        let rows = spans(height, tile, overlap);
        let mut tiles = Vec::with_capacity(columns.len() * rows.len());
        for &(y0, y1) in &rows {
            for &(x0, x1) in &columns {
                tiles.push(Rect::new(x0, y0, x1 - x0, y1 - y0));
            }
        }
        Ok(Self {
            width,
            height,
            tile,
            overlap,
            tiles,
            columns,
            rows,
        })
    }

    /// Largest number of output samples held in the blending band, for memory checks.
    pub fn band_samples(&self, scale: u32, channels: usize) -> usize {
        (self.tile.min(self.height) * scale) as usize * (self.width * scale) as usize * channels
    }
}

/// Weight of each span at position `p`, normalized so all spans covering `p` sum to one.
fn axis_weights(spans: &[(u32, u32)], len: u32, scale: u32) -> Vec<Vec<(usize, f32)>> {
    let n = len * scale;
    let mut out = vec![Vec::new(); n as usize];
    for (i, &(a, b)) in spans.iter().enumerate() {
        let (a, b) = (a * scale, b * scale);
        for p in a..b {
            let left = if a == 0 {
                f32::INFINITY
            } else {
                (p - a) as f32 + 0.5
            };
            let right = if b == n {
                f32::INFINITY
            } else {
                (b - p) as f32 - 0.5
            };
            out[p as usize].push((i, left.min(right).max(1e-3)));
        }
    }
    for ws in out.iter_mut() {
        let finite: Vec<f32> = ws.iter().map(|w| w.1.min(1e6)).collect();
        let sum: f32 = finite.iter().sum();
        for (w, f) in ws.iter_mut().zip(finite) {
            w.1 = f / sum;
        }
    }
    out
}

pub struct Blender {
    plan: TilePlan,
    scale: u32,
    layout: Layout,
    out: Raster,
    wx: Vec<Vec<(usize, f32)>>,
    wy: Vec<Vec<(usize, f32)>>,
    band: Vec<f32>,
    band_y: u32,
    next: usize,
}

impl Blender {
    pub fn new(plan: &TilePlan, scale: u32, layout: Layout) -> Result<Self> {
        if !(1..=8).contains(&scale) {
            return Err(Error::Invalid("scale must be between 1 and 8".into()));
        }
        Ok(Self {
            plan: plan.clone(),
            scale,
            layout,
            out: Raster::new(plan.width * scale, plan.height * scale, layout),
            wx: axis_weights(&plan.columns, plan.width, scale),
            wy: axis_weights(&plan.rows, plan.height, scale),
            band: Vec::new(),
            band_y: 0,
            next: 0,
        })
    }

    /// Adds the model output for tile `index`; tiles must come in plan order.
    pub fn add(&mut self, index: usize, tile: &Raster) -> Result<()> {
        if index != self.next {
            return Err(Error::Invalid(format!(
                "tile {index} arrived before tile {}",
                self.next
            )));
        }
        let rect = self.plan.tiles[index];
        let s = self.scale;
        if tile.width != rect.width * s
            || tile.height != rect.height * s
            || tile.layout != self.layout
        {
            return Err(Error::Invalid(format!(
                "tile {index} is {}×{} {:?}, expected {}×{} {:?}",
                tile.width,
                tile.height,
                tile.layout,
                rect.width * s,
                rect.height * s,
                self.layout
            )));
        }
        let columns = self.plan.columns.len();
        let (col, row) = (index % columns, index / columns);
        let ow = self.out.width as usize;
        let c = self.layout.channels();
        if col == 0 {
            // A new row of tiles: rows above its top are final.
            let top = rect.y * s;
            self.flush(top);
            let bottom = rect.bottom() * s;
            let need = (bottom - self.band_y) as usize * ow * c;
            self.band.resize(need, 0.0);
        }
        for ty in 0..tile.height {
            let oy = rect.y * s + ty;
            let Some(&(_, wy)) = self.wy[oy as usize].iter().find(|w| w.0 == row) else {
                continue;
            };
            let band_row = (oy - self.band_y) as usize * ow * c;
            for tx in 0..tile.width {
                let ox = rect.x * s + tx;
                let Some(&(_, wx)) = self.wx[ox as usize].iter().find(|w| w.0 == col) else {
                    continue;
                };
                let w = wx * wy;
                let p = tile.pixel(tx, ty);
                let o = band_row + ox as usize * c;
                for k in 0..c {
                    self.band[o + k] += w * p[k] as f32;
                }
            }
        }
        self.next += 1;
        Ok(())
    }

    /// Writes rows of the band above `until` into the output and drops them.
    fn flush(&mut self, until: u32) {
        let ow = self.out.width as usize;
        let c = self.layout.channels();
        let rows = until.saturating_sub(self.band_y) as usize;
        let rows = rows.min(self.band.len() / (ow * c).max(1));
        if rows == 0 {
            return;
        }
        let start = self.band_y as usize * ow * c;
        for (i, v) in self.band[..rows * ow * c].iter().enumerate() {
            self.out.data[start + i] = v.round().clamp(0.0, 255.0) as u8;
        }
        self.band.drain(..rows * ow * c);
        self.band_y += rows as u32;
    }

    /// Finishes once every tile is in.
    pub fn finish(mut self) -> Result<Raster> {
        if self.next != self.plan.tiles.len() {
            return Err(Error::Invalid(format!(
                "{} of {} tiles blended",
                self.next,
                self.plan.tiles.len()
            )));
        }
        let h = self.out.height;
        self.flush(h);
        Ok(self.out)
    }
}

/// Runs `model` over every tile and blends the outputs.
pub fn upscale(
    page: &Raster,
    scale: u32,
    tile: u32,
    overlap: u32,
    mut model: impl FnMut(&Raster) -> Result<Raster>,
) -> Result<Raster> {
    let plan = TilePlan::new(page.width, page.height, tile, overlap)?;
    let mut blender = Blender::new(&plan, scale, page.layout)?;
    for (i, rect) in plan.tiles.iter().enumerate() {
        let out = model(&page.crop(*rect)?)?;
        blender.add(i, &out)?;
    }
    blender.finish()
}
