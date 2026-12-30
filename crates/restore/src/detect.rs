//! Mosaic detection on the original page, without manual boxes.
//!
//! A mosaic is a square grid of flat cells with abrupt steps between them. Detection looks for
//! exactly that at three scales (full, half and quarter resolution, so soft, resized and large
//! cells all appear as crisp steps somewhere):
//!
//! 1. **Steps.** Along every row and column, a step is a jump of at most two pixels between
//!    flat runs. Thin lines (two steps in opposite directions close together), soft gradients
//!    and textures do not qualify.
//! 2. **Periodicity.** In overlapping windows, columns and rows where steps line up are fitted
//!    to an evenly spaced grid; fractional spacing from resizing is allowed. The grid must be
//!    square, regular, and hold most of the window's edge energy.
//! 3. **Cells.** Cells of that grid must be flat inside, differ abruptly from their
//!    neighbours, and not repeat like a tiled pattern.
//! 4. **Regions.** Cells are grown from the window over the whole page and grouped into
//!    connected regions, whose masks are exact unions of cells in source pixels.
//!
//! Screentone, halftone and line tone fail the step or flatness tests; tiled backgrounds fail
//! the repetition test; panel borders and lettering fail regularity; JPEG blocking is
//! recognised as an 8-pixel grid aligned to the page origin with low contrast.

use crate::{
    DetectSettings, Error, Mask, PageMasks, Plane, Raster, Rect, Region, Result, Review, Shape,
};
use serde::Deserialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;

/// Default score at or above which Auto processes a region.
pub const AUTO_SCORE: f32 = 0.70;
/// Default score at or above which a region is offered for review.
pub const REVIEW_SCORE: f32 = 0.45;

/// Smallest jump that counts as a step (in 0–1 luminance).
const STEP: f32 = 0.014;
/// Smallest abrupt difference between neighbouring cells.
const CONTRAST: f32 = 0.016;
/// Analysis window sides at every level.
const WINDOWS: [usize; 2] = [64, 128];
const WINDOW: usize = 64;
/// Smallest cell considered at each level, in that level's pixels; the largest is a quarter window.
const MIN_CELL: f32 = 4.5;
/// Smallest region worth reporting, in page pixels (about 40 × 40).
const MIN_AREA: usize = 1600;
/// Coverage of a column by steps for it to count as a grid line.
const LINE_COVERAGE: f32 = 0.15;
/// Readings whose cell sizes differ by at most this share belong to one mosaic when they
/// touch.
/// A checkerboard's neighbour steps flip sign at nearly every cell, even under JPEG noise or
/// a gradient; averaged content flips far less often.
const CHECKER_FLIPS: f32 = 0.93;
/// ...and its cells repeat, once a smooth trend is taken out, along two directions to within
/// this share of the step between neighbours.
const CHECKER_REPEAT: f32 = 0.1;
/// A region whose cells fit a plane plus a checkerboard term this closely (residual relative
/// to that term) is a checkerboard.
const CHECKER_FIT: f32 = 0.5;
/// Smallest step between flat cells that extends a confirmed region (one grey level).
const FAINT: f32 = 0.006;
/// A confirmed region extends by at most this many times its own cells.
const ANNEX_SHARE: usize = 2;
const MERGE_CELL: f32 = 0.08;

/// Candidate mosaics found on one page.
#[derive(Clone, Debug, PartialEq)]
pub struct Detection {
    pub width: u32,
    pub height: u32,
    /// Regions at or above the review threshold, highest score first.
    pub regions: Vec<Region>,
    /// How strongly the page shows an 8×8 JPEG block grid; about 1.0 for none.
    pub jpeg_blocking: f32,
}

impl Detection {
    /// The mask Auto would reconstruct: high-confidence regions only.
    pub fn accepted(&self) -> Mask {
        let mut m = Mask::empty(self.width, self.height);
        for r in self.regions.iter().filter(|r| r.review == Review::Auto) {
            m.union_with(&r.mask);
        }
        m
    }

    pub fn pending(&self) -> impl Iterator<Item = &Region> {
        self.regions.iter().filter(|r| r.review == Review::Pending)
    }

    /// No region at all, so reconstruction is skipped for this page.
    pub fn is_clean(&self) -> bool {
        self.regions.is_empty()
    }

    pub fn into_masks(self) -> PageMasks {
        PageMasks::new(self.width, self.height, self.regions)
    }
}

/// One region from the runtime's `detect` job, in page pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelRegion {
    /// The model's class name, such as `mosaic` or `bar`.
    pub class: String,
    /// The model's confidence in `0.0..=1.0`.
    pub score: f32,
    pub bounds: Rect,
    pub mask: Mask,
}

/// The result of one `detect` job: every region the model found, of every class.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelOutput {
    /// Stable model id, such as `hentai-mrcnn-268`.
    pub model: String,
    /// SHA-256 of the weights; joins the variant key.
    pub revision: String,
    pub width: u32,
    pub height: u32,
    pub regions: Vec<ModelRegion>,
}

/// The class reconstruction acts on. Bars and blurs are not mosaics.
pub const MOSAIC_CLASS: &str = "mosaic";

#[derive(Deserialize)]
struct RawOutput {
    model: String,
    revision: String,
    width: u32,
    height: u32,
    regions: Vec<RawRegion>,
}

#[derive(Deserialize)]
struct RawRegion {
    class: String,
    score: f32,
    bounds: Rect,
    mask: String,
}

impl ModelOutput {
    /// Reads a `detect` result: the JSON file and the bounds-sized mask PNGs beside it, where a
    /// pixel of 128 or more is inside.
    pub fn read(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path)?;
        let raw: RawOutput = serde_json::from_slice(&bytes)
            .map_err(|e| Error::Corrupt(format!("detect result: {e}")))?;
        let dir = path.parent().unwrap_or(Path::new("."));
        let mut regions = Vec::with_capacity(raw.regions.len());
        for r in raw.regions {
            let b = r.bounds;
            if !(0.0..=1.0).contains(&r.score) {
                return Err(Error::Corrupt(format!("score {} outside 0..1", r.score)));
            }
            if b.width == 0
                || b.height == 0
                || b.x.checked_add(b.width).is_none_or(|e| e > raw.width)
                || b.y.checked_add(b.height).is_none_or(|e| e > raw.height)
            {
                return Err(Error::Corrupt(format!("bounds {b:?} leave the page")));
            }
            let name = Path::new(&r.mask);
            if name.components().count() != 1 {
                return Err(Error::Corrupt(format!(
                    "mask {} is not beside the result",
                    r.mask
                )));
            }
            let img = image::open(dir.join(name))
                .map_err(|e| Error::Image(e.to_string()))?
                .to_luma8();
            if img.dimensions() != (b.width, b.height) {
                return Err(Error::Corrupt(format!(
                    "mask {} is {:?}, bounds are {}×{}",
                    r.mask,
                    img.dimensions(),
                    b.width,
                    b.height
                )));
            }
            let mut coverage = vec![0u8; raw.width as usize * raw.height as usize];
            for (x, y, v) in img.enumerate_pixels() {
                if v.0[0] >= 128 {
                    coverage[(b.y + y) as usize * raw.width as usize + (b.x + x) as usize] = 255;
                }
            }
            regions.push(ModelRegion {
                class: r.class,
                score: r.score,
                bounds: b,
                mask: Mask::from_page(raw.width, raw.height, &coverage),
            });
        }
        Ok(Self {
            model: raw.model,
            revision: raw.revision,
            width: raw.width,
            height: raw.height,
            regions,
        })
    }

    /// Refuses a result that was made for a page of another size.
    pub fn check(&self, page: &Raster) -> Result<()> {
        if (self.width, self.height) == (page.width, page.height) {
            Ok(())
        } else {
            Err(Error::Invalid(format!(
                "detect result is {}×{}, page is {}×{}",
                self.width, self.height, page.width, page.height
            )))
        }
    }
}

impl Detection {
    /// Mosaic regions from a `detect` result: at or above `settings.auto` they go to Auto, at
    /// or above `settings.review` they wait for review, lower ones and other classes are
    /// dropped. Highest score first.
    pub fn from_model(output: &ModelOutput, settings: &DetectSettings) -> Result<Self> {
        let mut found: Vec<&ModelRegion> = output
            .regions
            .iter()
            .filter(|r| r.class == MOSAIC_CLASS && r.score >= settings.review)
            .filter(|r| !r.mask.is_empty())
            .collect();
        found.sort_by(|a, b| b.score.total_cmp(&a.score));
        let regions = found
            .into_iter()
            .enumerate()
            .map(|(id, r)| Region {
                id: id as u32,
                bounds: r.mask.bounds().unwrap_or(r.bounds),
                score: r.score,
                cell: 0.0,
                mask: r.mask.clone(),
                review: if r.score >= settings.auto {
                    Review::Auto
                } else {
                    Review::Pending
                },
            })
            .collect();
        Ok(Self {
            width: output.width,
            height: output.height,
            regions,
            jpeg_blocking: 1.0,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Detector {
    pub settings: DetectSettings,
}

/// One pyramid level with its step maps.
struct Level {
    /// Page pixels per level pixel.
    scale: u32,
    p: Plane,
    /// Step magnitude between `(x, y)` and `(x + 1, y)`.
    sx: Vec<f32>,
    /// Step magnitude between `(x, y)` and `(x, y + 1)`.
    sy: Vec<f32>,
}

/// An evenly spaced set of grid lines: line `k` lies between pixel `round(a + k·b)` and the next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Lines {
    pub(crate) a: f32,
    pub(crate) b: f32,
    pub(crate) residual: f32,
}

impl Lines {
    /// First pixel of each cell along an axis of `len` pixels, with the axis ends.
    fn edges(&self, len: usize) -> Vec<usize> {
        let mut v = vec![0];
        let k0 = (-(self.a + 1.0) / self.b).floor() as i64;
        let mut k = k0;
        loop {
            let e = (self.a + k as f32 * self.b).round() as i64 + 1;
            if e >= len as i64 {
                break;
            }
            if e > 0 && e as usize > *v.last().expect("edge") {
                v.push(e as usize);
            }
            k += 1;
        }
        v.push(len);
        v
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Cell {
    mean: f32,
    mad: f32,
    flat: bool,
}

/// Shared measurements of one candidate grid at one level.
struct Grid<'a> {
    level: &'a Level,
    xs: Vec<usize>,
    ys: Vec<usize>,
    cells: HashMap<(usize, usize), Cell>,
}

impl Detector {
    pub fn new(settings: DetectSettings) -> Self {
        Self { settings }
    }

    pub fn detect(&self, page: &Raster) -> Detection {
        let (width, height) = (page.width, page.height);
        let mut detection = Detection {
            width,
            height,
            regions: Vec::new(),
            jpeg_blocking: 1.0,
        };
        if width < 48 || height < 48 {
            return detection;
        }
        let luma = page.luma();
        let blocking = jpeg_blocking(&luma);
        detection.jpeg_blocking = blocking;
        let mut levels = vec![Level::new(luma, 1)];
        while levels.len() < 3 {
            let last = levels.last().expect("level");
            if last.p.width < WINDOW * 2 || last.p.height < WINDOW * 2 {
                break;
            }
            let down = Level::new(halve(&last.p), last.scale * 2);
            levels.push(down);
        }
        let mut found: Vec<(Mask, f32, f32)> = Vec::new();
        for level in &levels {
            for (mask, score, cell) in level.regions(blocking, width, height, &levels[0].p) {
                found.push((mask, score, cell));
            }
        }
        found.extend(crate::patch::patches(&levels[0].p, width, height, blocking));
        // One region per place: keep the best-scoring reading, finer level on ties.
        found.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut kept: Vec<(Mask, f32, f32)> = Vec::new();
        for (mask, score, cell) in found {
            // A second reading of the same mosaic (same cell size) extends the first one;
            // a reading with another cell size over the same place is dropped.
            let mut absorbed = false;
            for k in kept.iter_mut() {
                let inter = k.0.intersection_area(&mask) as f64;
                if inter == 0.0 {
                    continue;
                }
                if (k.2 - cell).abs() <= MERGE_CELL * k.2.max(cell) {
                    k.0.union_with(&mask);
                    absorbed = true;
                    break;
                }
                if inter > 0.3 * mask.area().min(k.0.area()) as f64 {
                    absorbed = true;
                    break;
                }
            }
            if !absorbed {
                kept.push((mask, score, cell));
            }
        }
        // Parts of one mosaic split by a row without evidence share a cell size and lie within
        // a cell or two of each other: join them.
        loop {
            let mut joined = false;
            'pairs: for i in 0..kept.len() {
                for j in i + 1..kept.len() {
                    let (ci, cj) = (kept[i].2, kept[j].2);
                    if (ci - cj).abs() > MERGE_CELL * ci.max(cj) {
                        continue;
                    }
                    let reach = (1.6 * ci.max(cj)).ceil() as u32;
                    let (bi, bj) = (
                        kept[i].0.bounds().unwrap_or_default(),
                        kept[j].0.bounds().unwrap_or_default(),
                    );
                    if bi.pad(reach, width, height).intersect(&bj).is_none() {
                        continue;
                    }
                    let mut near = kept[i].0.clone();
                    near.dilate(reach);
                    if near.intersection_area(&kept[j].0) == 0 {
                        continue;
                    }
                    let (b, other) = (kept.remove(j), &mut kept[i]);
                    let (ai, aj) = (other.0.area() as f32, b.0.area() as f32);
                    other.1 = (other.1 * ai + b.1 * aj) / (ai + aj);
                    other.2 = (other.2 * ai + b.2 * aj) / (ai + aj);
                    other.0.union_with(&b.0);
                    joined = true;
                    break 'pairs;
                }
            }
            if !joined {
                break;
            }
        }
        kept.sort_by(|a, b| {
            b.1.total_cmp(&a.1).then_with(|| {
                let (ba, bb) = (
                    a.0.bounds().unwrap_or_default(),
                    b.0.bounds().unwrap_or_default(),
                );
                (ba.y, ba.x).cmp(&(bb.y, bb.x))
            })
        });
        for (i, (mask, score, cell)) in kept.into_iter().enumerate() {
            if score < self.settings.review {
                continue;
            }
            let review = if score >= self.settings.auto {
                Review::Auto
            } else {
                Review::Pending
            };
            let bounds = mask.bounds().unwrap_or_default();
            detection.regions.push(Region {
                id: i as u32 + 1,
                bounds,
                score,
                cell,
                mask,
                review,
            });
        }
        detection
    }
}

/// Halves a plane with a 2×2 box filter.
fn halve(p: &Plane) -> Plane {
    let (w, h) = (p.width / 2, p.height / 2);
    let mut out = Plane::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let s = p.at(2 * x, 2 * y)
                + p.at(2 * x + 1, 2 * y)
                + p.at(2 * x, 2 * y + 1)
                + p.at(2 * x + 1, 2 * y + 1);
            out.data[y * w + x] = s / 4.0;
        }
    }
    out
}

/// Ratio of small luminance jumps across 8-pixel block borders to jumps elsewhere.
fn jpeg_blocking(p: &Plane) -> f32 {
    let (w, h) = (p.width, p.height);
    let (mut on, mut off, mut n_on, mut n_off) = (0f64, 0f64, 0f64, 0f64);
    for y in 0..h {
        for x in 0..w - 1 {
            let d = (p.at(x + 1, y) - p.at(x, y)).abs().min(0.04) as f64;
            if x % 8 == 7 {
                on += d;
                n_on += 1.0;
            } else {
                off += d;
                n_off += 1.0;
            }
        }
    }
    for y in 0..h - 1 {
        for x in 0..w {
            let d = (p.at(x, y + 1) - p.at(x, y)).abs().min(0.04) as f64;
            if y % 8 == 7 {
                on += d;
                n_on += 1.0;
            } else {
                off += d;
                n_off += 1.0;
            }
        }
    }
    if off == 0.0 {
        return 1.0;
    }
    ((on / n_on) / (off / n_off)) as f32
}

/// Steps along one line of samples; `out[i]` is the step between `v[i]` and `v[i + 1]`.
fn line_steps(v: &[f32], out: &mut [f32]) {
    let n = v.len();
    out.iter_mut().for_each(|o| *o = 0.0);
    if n < 3 {
        return;
    }
    let diff = |i: isize| -> f32 {
        if i < 0 || i as usize + 1 >= n {
            0.0
        } else {
            v[i as usize + 1] - v[i as usize]
        }
    };
    let mut i = 0isize;
    while (i as usize) < n - 1 {
        let d = diff(i);
        let d2 = diff(i + 1);
        // A two-pixel ramp between flat runs.
        if d.abs() > 0.005 && d2.abs() > 0.005 && d.signum() == d2.signum() {
            let total = d + d2;
            let tol = (0.25 * total.abs()).max(0.006);
            if total.abs() >= STEP && diff(i - 1).abs() <= tol && diff(i + 2).abs() <= tol {
                let at = if d.abs() >= d2.abs() { i } else { i + 1 };
                out[at as usize] = total.abs();
                i += 2;
                continue;
            }
        }
        if d.abs() >= STEP {
            let tol = (0.25 * d.abs()).max(0.006);
            if diff(i - 1).abs() <= tol && diff(i + 1).abs() <= tol {
                out[i as usize] = d.abs();
            }
        }
        i += 1;
    }
}

impl Level {
    fn new(p: Plane, scale: u32) -> Self {
        let (w, h) = (p.width, p.height);
        let mut sx = vec![0f32; w * h];
        let mut sy = vec![0f32; w * h];
        let mut out = vec![0f32; w.max(h)];
        for y in 0..h {
            let row = &p.data[y * w..(y + 1) * w];
            line_steps(row, &mut out[..w]);
            sx[y * w..(y + 1) * w].copy_from_slice(&out[..w]);
        }
        let mut col = vec![0f32; h];
        for x in 0..w {
            for y in 0..h {
                col[y] = p.data[y * w + x];
            }
            line_steps(&col, &mut out[..h]);
            for y in 0..h {
                sy[y * w + x] = out[y];
            }
        }
        Self { scale, p, sx, sy }
    }

    /// Grid lines along one axis of a window, from step coverage.
    fn lines(&self, win: (usize, usize, usize, usize), vertical: bool) -> Option<Lines> {
        let (x0, y0, ww, wh) = win;
        let w = self.p.width;
        let (len, across) = if vertical { (ww, wh) } else { (wh, ww) };
        let mut coverage = vec![0f32; len];
        for (j, c) in coverage.iter_mut().enumerate() {
            let mut n = 0;
            for t in 0..across {
                let (x, y) = if vertical {
                    (x0 + j, y0 + t)
                } else {
                    (x0 + t, y0 + j)
                };
                let s = if vertical {
                    self.sx[y * w + x]
                } else {
                    self.sy[y * w + x]
                };
                n += (s > 0.0) as usize;
            }
            *c = n as f32 / across as f32;
        }
        // Peaks: runs of covered positions, at most two wide.
        let mut peaks = Vec::new();
        let mut j = 0;
        while j < len {
            if coverage[j] < LINE_COVERAGE {
                j += 1;
                continue;
            }
            let start = j;
            while j < len && coverage[j] >= LINE_COVERAGE {
                j += 1;
            }
            if j - start > 2 {
                // Thick strokes, not a grid line.
                continue;
            }
            let (mut s, mut wsum) = (0f32, 0f32);
            for (k, c) in coverage.iter().enumerate().take(j).skip(start) {
                s += k as f32 * c;
                wsum += c;
            }
            peaks.push(s / wsum + if vertical { x0 } else { y0 } as f32);
        }
        fit(&peaks, (ww.min(wh) / 4) as f32, 0.7)
    }

    /// Every mosaic region this level finds, in page pixels: mask, score and cell size.
    fn regions(
        &self,
        blocking: f32,
        width: u32,
        height: u32,
        base: &Plane,
    ) -> Vec<(Mask, f32, f32)> {
        let (w, h) = (self.p.width, self.p.height);
        let mut out: Vec<(Mask, f32, f32)> = Vec::new();
        if w < WINDOW || h < WINDOW {
            return out;
        }
        let mut claimed: HashSet<(usize, usize)> = HashSet::new();
        // Window origins every half window, plus one flush with the far edge.
        let starts = |len: usize, size: usize| {
            if len < size {
                return Vec::new();
            }
            let mut v: Vec<usize> = (0..=len - size).step_by(size / 2).collect();
            if len >= size && v.last() != Some(&(len - size)) {
                v.push(len - size);
            }
            v
        };
        for size in WINDOWS {
            for wy in starts(h, size) {
                for wx in starts(w, size) {
                    let win = (wx, wy, size, size);
                    let centre = ((wx + size / 2) / 8, (wy + size / 2) / 8);
                    if !claimed.contains(&centre)
                        && let Some(found) = self.window(win, blocking)
                    {
                        let (mask_cells, score, cell, grid_edges) = found;
                        // Cells seen at a coarser level must be flat at full resolution too;
                        // halftone dots averaged into squares are not.
                        let score = if self.scale > 1 {
                            let flat = self.flat_at_full(&mask_cells, &grid_edges, base);
                            if flat < 0.6 {
                                continue;
                            }
                            score * (0.8 + 0.2 * flat)
                        } else {
                            score
                        };
                        let mask = self.to_page(&mask_cells, &grid_edges, width, height);
                        for &(i, j) in &mask_cells {
                            let (xs, ys) = (&grid_edges.0, &grid_edges.1);
                            for y in (ys[j] / 8)..=(ys[j + 1].saturating_sub(1) / 8) {
                                for x in (xs[i] / 8)..=(xs[i + 1].saturating_sub(1) / 8) {
                                    claimed.insert((x, y));
                                }
                            }
                        }
                        out.push((mask, score, cell));
                    }
                }
            }
        }
        out
    }

    /// Fraction of cells that are flat in the full-resolution page, away from their edges.
    fn flat_at_full(
        &self,
        cells: &[(usize, usize)],
        edges: &(Vec<usize>, Vec<usize>),
        base: &Plane,
    ) -> f32 {
        let s = self.scale as usize;
        let inset = s + 1;
        let mut flat = 0usize;
        for &(i, j) in cells {
            let (x0, x1) = (
                edges.0[i] * s + inset,
                (edges.0[i + 1] * s).min(base.width).saturating_sub(inset),
            );
            let (y0, y1) = (
                edges.1[j] * s + inset,
                (edges.1[j + 1] * s).min(base.height).saturating_sub(inset),
            );
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let mut sum = 0f32;
            for y in y0..y1 {
                for x in x0..x1 {
                    sum += base.at(x, y);
                }
            }
            let n = ((x1 - x0) * (y1 - y0)) as f32;
            let mean = sum / n;
            let mut mad = 0f32;
            for y in y0..y1 {
                for x in x0..x1 {
                    mad += (base.at(x, y) - mean).abs();
                }
            }
            flat += (mad / n <= 0.015) as usize;
        }
        flat as f32 / cells.len().max(1) as f32
    }

    fn to_page(
        &self,
        cells: &[(usize, usize)],
        edges: &(Vec<usize>, Vec<usize>),
        width: u32,
        height: u32,
    ) -> Mask {
        let s = self.scale;
        let mut m = Mask::empty(width, height);
        for &(i, j) in cells {
            let (x0, x1) = (edges.0[i] as u32 * s, edges.0[i + 1] as u32 * s);
            let (y0, y1) = (edges.1[j] as u32 * s, edges.1[j + 1] as u32 * s);
            // The last level pixel may stand for a few page pixels beyond it at odd sizes.
            let x1 = if edges.0[i + 1] == self.p.width {
                width
            } else {
                x1
            };
            let y1 = if edges.1[j + 1] == self.p.height {
                height
            } else {
                y1
            };
            m.paint(&Shape::Rect(Rect::new(x0, y0, x1 - x0, y1 - y0)), true);
        }
        m
    }

    /// Tests one window; on success grows the region over the page.
    #[allow(clippy::type_complexity)]
    fn window(
        &self,
        win: (usize, usize, usize, usize),
        blocking: f32,
    ) -> Option<(Vec<(usize, usize)>, f32, f32, (Vec<usize>, Vec<usize>))> {
        let lx = self.lines(win, true)?;
        let ly = self.lines(win, false)?;
        if (lx.b - ly.b).abs() > 0.12 * lx.b.max(ly.b) || lx.residual > 0.6 || ly.residual > 0.6 {
            return None;
        }
        let mut grid = Grid {
            level: self,
            xs: lx.edges(self.p.width),
            ys: ly.edges(self.p.height),
            cells: HashMap::new(),
        };
        let (wx, wy, ww, wh) = win;
        let ix: Vec<usize> = (0..grid.xs.len() - 1)
            .filter(|&i| grid.xs[i] >= wx && grid.xs[i + 1] <= wx + ww)
            .collect();
        let iy: Vec<usize> = (0..grid.ys.len() - 1)
            .filter(|&j| grid.ys[j] >= wy && grid.ys[j + 1] <= wy + wh)
            .collect();
        let window_cells: Vec<(usize, usize)> = iy
            .iter()
            .flat_map(|&j| ix.iter().map(move |&i| (i, j)))
            .collect();
        let seeds: Vec<(usize, usize)> = window_cells
            .into_iter()
            .filter(|&c| grid.evidence(c))
            .collect();
        if seeds.len() < 6 {
            return None;
        }
        let conc = grid.concentration(&seeds, &lx, &ly);
        if conc < 0.7 {
            return None;
        }
        let region = grid.grow(&seeds);
        let span = |k: fn(&(usize, usize)) -> usize| {
            let (lo, hi) = region
                .iter()
                .map(k)
                .fold((usize::MAX, 0), |(l, h), v| (l.min(v), h.max(v)));
            hi + 1 - lo.min(hi + 1)
        };
        let area: usize = region
            .iter()
            .map(|&(i, j)| (grid.xs[i + 1] - grid.xs[i]) * (grid.ys[j + 1] - grid.ys[j]))
            .sum::<usize>()
            * (self.scale * self.scale) as usize;
        if region.len() < 9 || span(|c| c.0) < 3 || span(|c| c.1) < 3 || area < MIN_AREA {
            return None;
        }
        let set: HashSet<(usize, usize)> = region.iter().copied().collect();
        // Region-level measures.
        let (mut pairs, mut abrupt) = (0usize, 0usize);
        for &(i, j) in &region {
            for n in [(i + 1, j), (i, j + 1)] {
                if set.contains(&n) {
                    pairs += 1;
                    abrupt += grid.abrupt((i, j), n) as usize;
                }
            }
        }
        let abrupt_frac = abrupt as f32 / pairs.max(1) as f32;
        if abrupt_frac < 0.65 {
            return None;
        }
        let mads: f32 = region.iter().map(|&c| grid.cell(c).mad).sum::<f32>() / region.len() as f32;
        let flatness = (1.0 - mads / 0.02).clamp(0.0, 1.0);
        let levels: HashSet<i32> = region
            .iter()
            .map(|&c| (grid.cell(c).mean * 255.0 / 3.0).round() as i32)
            .collect();
        if levels.len() < 4 {
            return None;
        }
        let tiled = grid.tiled(&set);
        if tiled < 0.25 {
            return None;
        }
        // Checkerboards survive the mean test once JPEG noise, a gradient or a few border cells
        // disturb them; these tests look past that.
        if grid.tiled_median(&set) < CHECKER_REPEAT || grid.checker_fit(&set) < CHECKER_FIT {
            return None;
        }
        let (flips, steps) = grid.alternation(&set);
        if flips >= CHECKER_FLIPS
            && steps >= 3
            && grid
                .tiled_detrended(&set)
                .is_none_or(|d| d < CHECKER_REPEAT)
        {
            return None;
        }
        // An 8-pixel grid at the page origin on a blocky page is JPEG, unless contrast is strong.
        let period = (lx.b + ly.b) / 2.0 * self.scale as f32;
        let aligned = |l: &Lines| {
            let p = l.b * self.scale as f32;
            let phase = ((l.a * self.scale as f32 + 1.0).rem_euclid(8.0))
                .min(8.0 - (l.a * self.scale as f32 + 1.0).rem_euclid(8.0));
            ((p - 8.0).abs() < 0.2 || (p - 16.0).abs() < 0.3) && phase < 0.6
        };
        let mut jpeg = 1.0;
        if blocking > 1.12 && aligned(&lx) && aligned(&ly) {
            let mean_step: f32 = region
                .iter()
                .flat_map(|&(i, j)| [((i, j), (i + 1, j)), ((i, j), (i, j + 1))])
                .filter(|(_, n)| set.contains(n))
                .map(|(a, b)| (grid.cell(a).mean - grid.cell(b).mean).abs())
                .sum::<f32>()
                / pairs.max(1) as f32;
            if mean_step < 0.08 {
                return None;
            }
            jpeg = 0.8;
        }
        let regularity = (1.0 - (lx.residual + ly.residual) / 2.0 / 0.6).clamp(0.0, 1.0);
        let size = ((region.len() as f32 - 9.0) / 7.0).clamp(0.0, 1.0);
        let base = 0.3 * ((conc - 0.7) / 0.25).clamp(0.0, 1.0)
            + 0.3 * ((abrupt_frac - 0.65) / 0.3).clamp(0.0, 1.0)
            + 0.2 * flatness
            + 0.2 * regularity;
        let score = (base * (0.85 + 0.15 * size) * jpeg).clamp(0.0, 1.0);
        let region = grid.annex(region);
        Some((region, score, period, (grid.xs.clone(), grid.ys.clone())))
    }
}

/// Fits evenly spaced positions. Peaks from other content are left out as long as at least
/// `min_fill` of the lattice positions across the fitted span hold a peak.
pub(crate) fn fit(peaks: &[f32], max_cell: f32, min_fill: f32) -> Option<Lines> {
    if peaks.len() < 3 {
        return None;
    }
    let near = |p: f32, a: f32, b: f32| {
        let k = ((p - a) / b).round();
        (p - (a + k * b)).abs() <= 1.0
    };
    // Every pair of peaks proposes a spacing (or a whole fraction of it); keep the best lattice.
    let mut best: Option<(usize, f32, f32)> = None;
    for i in 0..peaks.len() {
        for j in i + 1..peaks.len() {
            let g = peaks[j] - peaks[i];
            for div in 1..=3 {
                let b = g / div as f32;
                if !(MIN_CELL..=max_cell).contains(&b) {
                    continue;
                }
                let inliers = peaks.iter().filter(|&&p| near(p, peaks[i], b)).count();
                let better = match best {
                    None => true,
                    Some((n, _, bb)) => inliers > n || (inliers == n && b > bb),
                };
                if better {
                    best = Some((inliers, peaks[i], b));
                }
            }
        }
    }
    let (_, a0, b0) = best?;
    let inl: Vec<f32> = peaks.iter().copied().filter(|&p| near(p, a0, b0)).collect();
    if inl.len() < 3 {
        return None;
    }
    let (mut a, mut b) = (a0, b0);
    let mut residual = f32::MAX;
    for _ in 0..2 {
        let ks: Vec<f32> = inl.iter().map(|p| ((p - a) / b).round()).collect();
        if ks.windows(2).any(|k| k[1] <= k[0]) {
            return None;
        }
        let n = ks.len() as f32;
        let (mk, mp) = (ks.iter().sum::<f32>() / n, inl.iter().sum::<f32>() / n);
        let (mut sxy, mut sxx) = (0f32, 0f32);
        for (k, p) in ks.iter().zip(&inl) {
            sxy += (k - mk) * (p - mp);
            sxx += (k - mk) * (k - mk);
        }
        if sxx == 0.0 {
            return None;
        }
        b = sxy / sxx;
        a = mp - b * mk;
        residual = (ks
            .iter()
            .zip(&inl)
            .map(|(k, p)| (a + b * k - p).powi(2))
            .sum::<f32>()
            / n)
            .sqrt();
        let span = ks.last().expect("k") - ks[0] + 1.0;
        if n / span < min_fill {
            return None;
        }
    }
    (residual <= 0.9 && (MIN_CELL..=max_cell).contains(&b)).then_some(Lines { a, b, residual })
}

impl Grid<'_> {
    /// Fraction of edge energy around `cells` lying on (or next to) the grid lines.
    fn concentration(&self, cells: &[(usize, usize)], lx: &Lines, ly: &Lines) -> f32 {
        let p = &self.level.p;
        let on_line = |pos: usize, l: &Lines| {
            let k = ((pos as f32 - l.a) / l.b).round();
            (pos as f32 - (l.a + k * l.b)).abs() <= 1.01
        };
        let (mut on, mut all) = (0f32, 0f32);
        for &(i, j) in cells {
            let (x0, x1, y0, y1) = (self.xs[i], self.xs[i + 1], self.ys[j], self.ys[j + 1]);
            for y in y0..y1 {
                for x in x0.saturating_sub(1)..x1.min(p.width - 1) {
                    let d = (p.at(x + 1, y) - p.at(x, y)).abs();
                    all += d;
                    if on_line(x, lx) {
                        on += d;
                    }
                }
            }
            for y in y0.saturating_sub(1)..y1.min(p.height - 1) {
                for x in x0..x1 {
                    let d = (p.at(x, y + 1) - p.at(x, y)).abs();
                    all += d;
                    if on_line(y, ly) {
                        on += d;
                    }
                }
            }
        }
        if all <= 0.0 { 0.0 } else { on / all }
    }

    fn cell(&mut self, c: (usize, usize)) -> Cell {
        if let Some(v) = self.cells.get(&c) {
            return *v;
        }
        let (x0, x1, y0, y1) = (
            self.xs[c.0],
            self.xs[c.0 + 1],
            self.ys[c.1],
            self.ys[c.1 + 1],
        );
        let p = &self.level.p;
        let span = (x1 - x0).min(y1 - y0);
        let inset = if span >= 9 { 2 } else { 1 };
        let mut stats = Cell::default();
        if x1 - x0 > 2 * inset && y1 - y0 > 2 * inset {
            let mut vals = Vec::with_capacity((x1 - x0) * (y1 - y0));
            for y in y0 + inset..y1 - inset {
                for x in x0 + inset..x1 - inset {
                    vals.push(p.at(x, y));
                }
            }
            let n = vals.len() as f32;
            let mean = vals.iter().sum::<f32>() / n;
            let mad = vals.iter().map(|v| (v - mean).abs()).sum::<f32>() / n;
            let (lo, hi) = vals
                .iter()
                .fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
            // Whole cell mean (with borders) for neighbour comparison.
            let mut all = 0f32;
            for y in y0..y1 {
                for x in x0..x1 {
                    all += p.at(x, y);
                }
            }
            let full = all / ((x1 - x0) * (y1 - y0)) as f32;
            stats = Cell {
                mean: full,
                mad,
                flat: mad <= 0.012 && hi - lo <= 0.09,
            };
        }
        self.cells.insert(c, stats);
        stats
    }

    /// Whether two neighbouring flat cells differ by an abrupt step at their shared edge.
    fn abrupt(&mut self, a: (usize, usize), b: (usize, usize)) -> bool {
        self.abrupt_at(a, b, CONTRAST)
    }

    fn abrupt_at(&mut self, a: (usize, usize), b: (usize, usize), contrast: f32) -> bool {
        let (ca, cb) = (self.cell(a), self.cell(b));
        if !ca.flat || !cb.flat {
            return false;
        }
        let diff = (ca.mean - cb.mean).abs();
        if diff < contrast {
            return false;
        }
        // Compare the two pixels on each side of the edge: a ramp across cells shows little.
        let p = &self.level.p;
        let horizontal = b.0 == a.0 + 1;
        let (mut near, mut n) = (0f32, 0f32);
        if horizontal {
            let e = self.xs[b.0];
            let (y0, y1) = (self.ys[a.1], self.ys[a.1 + 1]);
            if e < 2 || e + 2 > p.width {
                return false;
            }
            for y in y0..y1 {
                near += (p.at(e + 1, y) + p.at(e, y) - p.at(e - 1, y) - p.at(e - 2, y)).abs() / 2.0;
                n += 1.0;
            }
        } else {
            let e = self.ys[b.1];
            let (x0, x1) = (self.xs[a.0], self.xs[a.0 + 1]);
            if e < 2 || e + 2 > p.height {
                return false;
            }
            for x in x0..x1 {
                near += (p.at(x, e + 1) + p.at(x, e) - p.at(x, e - 1) - p.at(x, e - 2)).abs() / 2.0;
                n += 1.0;
            }
        }
        near / n >= 0.6 * diff
    }

    /// Extends a confirmed region over neighbouring flat cells that meet it, or each other, at
    /// a faint step on the lattice: the parts of a mosaic over tone or soft shading, where cells
    /// barely differ.
    fn annex(&mut self, region: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
        let (nx, ny) = (self.xs.len() - 1, self.ys.len() - 1);
        let core = region.len();
        let mut inside: HashSet<(usize, usize)> = region.iter().copied().collect();
        let mut queue: VecDeque<(usize, usize)> = region.into_iter().collect();
        let mut added = 0usize;
        while let Some(c) = queue.pop_front() {
            if added >= ANNEX_SHARE * core {
                break;
            }
            for d in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
                let (i, j) = (c.0 as i64 + d.0, c.1 as i64 + d.1);
                if i < 0 || j < 0 || i as usize >= nx || j as usize >= ny {
                    continue;
                }
                let o = (i as usize, j as usize);
                if inside.contains(&o) || !self.cell(o).flat {
                    continue;
                }
                let (a, b) = if d.0 + d.1 > 0 { (c, o) } else { (o, c) };
                // Strong steps were already followed by the growth: a cell it left out over a
                // strong step lacks a second one and is page content, not mosaic.
                let faint = self.abrupt_at(a, b, FAINT) && !self.abrupt_at(a, b, CONTRAST);
                if faint && self.faint_edges(o, &inside) >= 1 {
                    inside.insert(o);
                    queue.push_back(o);
                    added += 1;
                }
            }
        }
        let mut out: Vec<(usize, usize)> = inside.into_iter().collect();
        out.sort_unstable();
        out
    }

    /// How many edges from a cell to cells outside `inside` show a faint step on the lattice.
    /// A mosaic continues past such a cell; paper or texture beside a mosaic steps only towards
    /// it, even in a corner of its staircase outline.
    fn faint_edges(&mut self, c: (usize, usize), inside: &HashSet<(usize, usize)>) -> usize {
        let (nx, ny) = (self.xs.len() - 1, self.ys.len() - 1);
        let mut n = 0;
        for d in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
            let (i, j) = (c.0 as i64 + d.0, c.1 as i64 + d.1);
            if i < 0 || j < 0 || i as usize >= nx || j as usize >= ny {
                continue;
            }
            let o = (i as usize, j as usize);
            if inside.contains(&o) {
                continue;
            }
            let (a, b) = if d.0 + d.1 > 0 { (c, o) } else { (o, c) };
            n += self.abrupt_at(a, b, FAINT) as usize;
        }
        n
    }

    /// Cells with abrupt steps to at least two flat neighbours.
    fn evidence(&mut self, c: (usize, usize)) -> bool {
        if !self.cell(c).flat {
            return false;
        }
        let (nx, ny) = (self.xs.len() - 1, self.ys.len() - 1);
        let mut n = 0;
        for d in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
            let (i, j) = (c.0 as i64 + d.0, c.1 as i64 + d.1);
            if i < 0 || j < 0 || i as usize >= nx || j as usize >= ny {
                continue;
            }
            let o = (i as usize, j as usize);
            let (a, b) = if d.0 + d.1 > 0 { (c, o) } else { (o, c) };
            if self.abrupt(a, b) {
                n += 1;
            }
        }
        n >= 2
    }

    /// Grows a region over the page from seed cells.
    fn grow(&mut self, seeds: &[(usize, usize)]) -> Vec<(usize, usize)> {
        let (nx, ny) = (self.xs.len() - 1, self.ys.len() - 1);
        let mut inside: HashSet<(usize, usize)> = HashSet::new();
        let mut queue = VecDeque::new();
        for &s in seeds {
            if self.evidence(s) && inside.insert(s) {
                queue.push_back(s);
            }
        }
        // Keep the largest connected part of the window's evidence only.
        while let Some(c) = queue.pop_front() {
            if inside.len() > 60_000 {
                break;
            }
            for d in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
                let (i, j) = (c.0 as i64 + d.0, c.1 as i64 + d.1);
                if i < 0 || j < 0 || i as usize >= nx || j as usize >= ny {
                    continue;
                }
                let o = (i as usize, j as usize);
                if !inside.contains(&o) && self.evidence(o) {
                    inside.insert(o);
                    queue.push_back(o);
                }
            }
        }
        // Fill flat holes and bays enclosed on three sides.
        for _ in 0..2 {
            let candidates: HashSet<(usize, usize)> = inside
                .iter()
                .flat_map(|&(i, j)| {
                    [
                        (i.wrapping_sub(1), j),
                        (i + 1, j),
                        (i, j.wrapping_sub(1)),
                        (i, j + 1),
                    ]
                })
                .filter(|&(i, j)| i < nx && j < ny && !inside.contains(&(i, j)))
                .collect();
            let mut add: Vec<(usize, usize)> = Vec::new();
            for c in candidates {
                let around = [
                    (c.0.wrapping_sub(1), c.1),
                    (c.0 + 1, c.1),
                    (c.0, c.1.wrapping_sub(1)),
                    (c.0, c.1 + 1),
                ]
                .iter()
                .filter(|o| inside.contains(o))
                .count();
                if around >= 3 && self.cell(c).flat {
                    add.push(c);
                }
            }
            if add.is_empty() {
                break;
            }
            inside.extend(add);
        }
        largest_part(&inside)
    }

    /// How closely the cells repeat along two independent directions: the median difference
    /// between cells a lag apart, relative to that between neighbours, for the best pair of
    /// lags. Medians ignore the odd border or paper cell a region picks up; near zero the
    /// region is a tile.
    fn tiled_median(&mut self, set: &HashSet<(usize, usize)>) -> f32 {
        let lag = |g: &mut Self, dx: i64, dy: i64| -> Option<f32> {
            let mut v = Vec::new();
            for &(i, j) in set {
                let (oi, oj) = (i as i64 + dx, j as i64 + dy);
                if oi < 0 || oj < 0 {
                    continue;
                }
                let o = (oi as usize, oj as usize);
                if set.contains(&o) {
                    v.push((g.cell((i, j)).mean - g.cell(o).mean).abs());
                }
            }
            if v.len() < 4 {
                return None;
            }
            v.sort_by(f32::total_cmp);
            Some(v[v.len() / 2])
        };
        let near = match (lag(self, 1, 0), lag(self, 0, 1)) {
            (Some(a), Some(b)) => a.max(b),
            _ => return 1.0,
        };
        if near <= 0.01 {
            return 1.0;
        }
        let lags: Vec<((i64, i64), f32)> = [
            (2, 0),
            (0, 2),
            (1, 1),
            (1, -1),
            (2, 2),
            (2, -2),
            (3, 0),
            (0, 3),
            (4, 0),
            (0, 4),
        ]
        .into_iter()
        .filter_map(|(dx, dy)| lag(self, dx, dy).map(|v| ((dx, dy), v / near)))
        .collect();
        let mut best = f32::MAX;
        for (k, a) in lags.iter().enumerate() {
            for b in &lags[k + 1..] {
                if a.0.0 * b.0.1 - a.0.1 * b.0.0 != 0 {
                    best = best.min(a.1.max(b.1));
                }
            }
        }
        if best == f32::MAX { 1.0 } else { best }
    }

    /// Like `tiled_median`, but each cell is predicted from the two cells a lag away on either
    /// side, so a smooth trend across a tile does not hide its repetition.
    fn tiled_detrended(&mut self, set: &HashSet<(usize, usize)>) -> Option<f32> {
        let at = |c: (i64, i64)| -> Option<(usize, usize)> {
            (c.0 >= 0 && c.1 >= 0).then_some((c.0 as usize, c.1 as usize))
        };
        let first = |g: &mut Self, dx: i64, dy: i64| -> Option<f32> {
            let mut v = Vec::new();
            for &(i, j) in set {
                if let Some(o) = at((i as i64 + dx, j as i64 + dy)).filter(|o| set.contains(o)) {
                    v.push((g.cell((i, j)).mean - g.cell(o).mean).abs());
                }
            }
            if v.len() < 4 {
                return None;
            }
            v.sort_by(f32::total_cmp);
            Some(v[v.len() / 2])
        };
        let second = |g: &mut Self, dx: i64, dy: i64| -> Option<f32> {
            let mut v = Vec::new();
            for &(i, j) in set {
                let (i, j) = (i as i64, j as i64);
                let a = at((i - dx, j - dy)).filter(|o| set.contains(o));
                let b = at((i + dx, j + dy)).filter(|o| set.contains(o));
                if let (Some(a), Some(b)) = (a, b) {
                    let m = g.cell((i as usize, j as usize)).mean;
                    v.push((m - (g.cell(a).mean + g.cell(b).mean) / 2.0).abs());
                }
            }
            if v.len() < 4 {
                return None;
            }
            v.sort_by(f32::total_cmp);
            Some(v[v.len() / 2])
        };
        let near = match (first(self, 1, 0), first(self, 0, 1)) {
            (Some(a), Some(b)) => a.max(b),
            _ => return None,
        };
        if near <= 0.01 {
            return Some(1.0);
        }
        let lags: Vec<((i64, i64), f32)> = [(2, 0), (0, 2), (1, 1), (1, -1), (2, 2), (2, -2)]
            .into_iter()
            .filter_map(|(dx, dy)| second(self, dx, dy).map(|v| ((dx, dy), v / near)))
            .collect();
        let mut best = f32::MAX;
        for (k, a) in lags.iter().enumerate() {
            for b in &lags[k + 1..] {
                if a.0.0 * b.0.1 - a.0.1 * b.0.0 != 0 {
                    best = best.min(a.1.max(b.1));
                }
            }
        }
        (best < f32::MAX).then_some(best)
    }

    /// Fits cell means to a plane plus a checkerboard term and returns the residual relative to
    /// that term: near zero the region is a checkerboard, shaded or not.
    fn checker_fit(&mut self, set: &HashSet<(usize, usize)>) -> f32 {
        let rows: Vec<([f64; 4], f64)> = set
            .iter()
            .map(|&(i, j)| {
                let sign = if (i + j) % 2 == 0 { 1.0 } else { -1.0 };
                (
                    [1.0, i as f64, j as f64, sign],
                    self.cell((i, j)).mean as f64,
                )
            })
            .collect();
        let mut ata = [[0f64; 4]; 4];
        let mut atb = [0f64; 4];
        for (r, y) in &rows {
            for a in 0..4 {
                atb[a] += r[a] * y;
                for b in 0..4 {
                    ata[a][b] += r[a] * r[b];
                }
            }
        }
        // Gaussian elimination with partial pivoting.
        let mut m = ata;
        let mut v = atb;
        for c in 0..4 {
            let p = (c..4)
                .max_by(|&a, &b| m[a][c].abs().total_cmp(&m[b][c].abs()))
                .unwrap_or(c);
            m.swap(c, p);
            v.swap(c, p);
            if m[c][c].abs() < 1e-9 {
                return f32::MAX;
            }
            for r in 0..4 {
                if r != c {
                    let f = m[r][c] / m[c][c];
                    for k in 0..4 {
                        m[r][k] -= f * m[c][k];
                    }
                    v[r] -= f * v[c];
                }
            }
        }
        let x: Vec<f64> = (0..4).map(|k| v[k] / m[k][k]).collect();
        let rss: f64 = rows
            .iter()
            .map(|(r, y)| {
                let p: f64 = (0..4).map(|k| r[k] * x[k]).sum();
                (y - p).powi(2)
            })
            .sum();
        let rms = (rss / rows.len().max(1) as f64).sqrt();
        if x[3].abs() < 1e-6 {
            return f32::MAX;
        }
        (rms / x[3].abs()) as f32
    }

    /// Share of consecutive neighbour steps that flip sign, along the weaker axis. A
    /// checkerboard flips at every cell, even under a gradient; averaged content rarely does.
    fn alternation(&mut self, set: &HashSet<(usize, usize)>) -> (f32, usize) {
        let axis = |g: &mut Self, dx: usize, dy: usize| -> (f32, usize) {
            let (mut flips, mut n) = (0usize, 0usize);
            for &(i, j) in set {
                let b = (i + dx, j + dy);
                let c = (i + 2 * dx, j + 2 * dy);
                if set.contains(&b) && set.contains(&c) {
                    let d1 = g.cell(b).mean - g.cell((i, j)).mean;
                    let d2 = g.cell(c).mean - g.cell(b).mean;
                    n += 1;
                    flips += (d1 * d2 < 0.0) as usize;
                }
            }
            (flips as f32 / n.max(1) as f32, n)
        };
        let (ax, nx) = axis(self, 1, 0);
        let (ay, ny) = axis(self, 0, 1);
        (ax.min(ay), nx.min(ny))
    }

    /// How unlike a repeating tile the region is: near zero the cells repeat exactly.
    fn tiled(&mut self, set: &HashSet<(usize, usize)>) -> f32 {
        let lag = |g: &mut Self, dx: usize, dy: usize| -> Option<f32> {
            let (mut s, mut n) = (0f32, 0f32);
            for &(i, j) in set {
                let o = (i + dx, j + dy);
                if set.contains(&o) {
                    s += (g.cell((i, j)).mean - g.cell(o).mean).abs();
                    n += 1.0;
                }
            }
            (n >= 4.0).then_some(s / n)
        };
        let near = match (lag(self, 1, 0), lag(self, 0, 1)) {
            (Some(a), Some(b)) => (a + b) / 2.0,
            _ => return 1.0,
        };
        if near <= 1e-6 {
            return 0.0;
        }
        let mut worst = f32::MAX;
        for (dx, dy) in [
            (2, 0),
            (0, 2),
            (1, 1),
            (2, 2),
            (3, 0),
            (0, 3),
            (4, 0),
            (0, 4),
        ] {
            if let Some(v) = lag(self, dx, dy) {
                worst = worst.min(v / near);
            }
        }
        if worst == f32::MAX { 1.0 } else { worst }
    }
}

fn largest_part(cells: &HashSet<(usize, usize)>) -> Vec<(usize, usize)> {
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    let mut best: Vec<(usize, usize)> = Vec::new();
    let mut sorted: Vec<_> = cells.iter().copied().collect();
    sorted.sort_unstable();
    for &start in &sorted {
        if seen.contains(&start) {
            continue;
        }
        let mut part = vec![start];
        seen.insert(start);
        let mut k = 0;
        while k < part.len() {
            let (i, j) = part[k];
            for o in [
                (i.wrapping_sub(1), j),
                (i + 1, j),
                (i, j.wrapping_sub(1)),
                (i, j + 1),
            ] {
                if cells.contains(&o) && seen.insert(o) {
                    part.push(o);
                }
            }
            k += 1;
        }
        if part.len() > best.len() {
            best = part;
        }
    }
    best.sort_unstable();
    best
}
