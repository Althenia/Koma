//! The second detection cue: a flat patch whose outline is a staircase on a square lattice.
//!
//! A mosaic over screentone, line tone or a soft gradient averages the texture into cells that
//! barely differ, so its grid is almost invisible. What remains is a patch that is flat (or
//! nearly so) where the page around it is textured, and whose outline runs along the cell
//! lattice: straight horizontal and vertical runs at evenly spaced positions. Flat fills, paper
//! and speech bubbles have curved or irregular outlines; panels and gutters have too few
//! distinct positions; checkerboards and tiles break into separate small squares.

use crate::detect::{Lines, fit};
use crate::{Mask, Plane};

/// Largest range of a flat pixel's neighbourhood; steps between near-equal cells stay below it.
const FLAT_RANGE: f32 = 0.06;
/// Smallest step between neighbouring cells counted inside a patch.
const INNER_STEP: f32 = 0.006;
/// Radius of that neighbourhood: wide enough that gaps between sparse halftone dots are not
/// flat.
const FLAT_RADIUS: usize = 3;
/// Smallest 3×3 range of a textured pixel around a patch.
const BUSY_RANGE: f32 = 0.06;
/// Smallest patch, in pixels.
const MIN_AREA: usize = 1600;
/// Largest patch, as a share of the page.
const MAX_SHARE: f32 = 0.15;
/// Smallest cell this cue reports: below it, chance lattices fit irregular outlines.
const MIN_CELL: f32 = 6.0;
/// Largest cell this cue reports.
const MAX_CELL: f32 = 64.0;
/// Shortest straight outline run that marks a lattice position.
const PEAK_RUN: u32 = 4;
/// Share of lattice positions across the patch that must show an outline run or a step: an
/// outline alone skips the positions where the staircase does not turn.
const MIN_FILL: f32 = 0.5;
/// Share of the outline that must lie on the lattice along each axis.
const MIN_SHARE: f32 = 0.6;
/// On a page whose JPEG blocking exceeds this, a lattice of about 8 pixels is taken for the
/// JPEG block grid: at low quality, flat areas break into 8×8 blocks whose outline wanders
/// enough that the fitted period and phase drift off the exact grid.
const JPEG_BLOCKING: f32 = 1.1;
/// How far from 8 pixels such a lattice may drift.
const JPEG_CELL_TOL: f32 = 1.5;
/// Cell means that repeat at a short lag this closely (relative to neighbouring cells) are a
/// tiled fill, not averaged content.
const MAX_REPEAT: f32 = 0.1;

/// Flat patches on a lattice: mask, score and cell size. Flatness is read on the page and on
/// a lightly smoothed copy, which keeps compression noise from breaking a patch apart.
pub(crate) fn patches(
    luma: &Plane,
    width: u32,
    height: u32,
    blocking: f32,
) -> Vec<(Mask, f32, f32)> {
    let busy_range = range_within(luma, 1);
    let mut out = flat_patches(
        luma,
        &range_within(luma, FLAT_RADIUS),
        &busy_range,
        (width, height),
        blocking,
    );
    out.extend(flat_patches(
        luma,
        &range_within(&box3(luma), FLAT_RADIUS),
        &busy_range,
        (width, height),
        blocking,
    ));
    out
}

fn flat_patches(
    luma: &Plane,
    range: &[f32],
    busy_range: &[f32],
    (width, height): (u32, u32),
    blocking: f32,
) -> Vec<(Mask, f32, f32)> {
    let (w, h) = (luma.width, luma.height);
    let mut label = vec![u32::MAX; w * h];
    let mut comps: Vec<(usize, usize, usize, usize, usize)> = Vec::new();
    let mut stack = Vec::new();
    for start in 0..w * h {
        if label[start] != u32::MAX || range[start] > FLAT_RANGE {
            continue;
        }
        let id = comps.len() as u32;
        let (mut area, mut x0, mut y0, mut x1, mut y1) = (0usize, usize::MAX, usize::MAX, 0, 0);
        label[start] = id;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            area += 1;
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            let mut visit = |j: usize| {
                if label[j] == u32::MAX && range[j] <= FLAT_RANGE {
                    label[j] = id;
                    stack.push(j);
                }
            };
            if x > 0 {
                visit(i - 1);
            }
            if x + 1 < w {
                visit(i + 1);
            }
            if y > 0 {
                visit(i - w);
            }
            if y + 1 < h {
                visit(i + w);
            }
        }
        comps.push((area, x0, y0, x1, y1));
    }
    let max_area = (MAX_SHARE * (w * h) as f32) as usize;
    let mut out = Vec::new();
    for (id, &(area, x0, y0, x1, y1)) in comps.iter().enumerate() {
        if area < MIN_AREA || area > max_area || x1 - x0 < 18 || y1 - y0 < 18 {
            continue;
        }
        if let Some(found) = patch(
            luma,
            &label,
            busy_range,
            id as u32,
            (x0, y0, x1, y1),
            (width, height),
            blocking,
        ) {
            out.push(found);
        }
    }
    out
}

/// Largest minus smallest value within `r` pixels (a square) of each pixel.
fn range_within(p: &Plane, r: usize) -> Vec<f32> {
    let (w, h) = (p.width, p.height);
    let mut lo = vec![0f32; w * h];
    let mut hi = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let (mut a, mut b) = (f32::MAX, f32::MIN);
            for xx in x.saturating_sub(r)..=(x + r).min(w - 1) {
                let v = p.data[y * w + xx];
                a = a.min(v);
                b = b.max(v);
            }
            lo[y * w + x] = a;
            hi[y * w + x] = b;
        }
    }
    let mut out = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let (mut a, mut b) = (f32::MAX, f32::MIN);
            for yy in y.saturating_sub(r)..=(y + r).min(h - 1) {
                a = a.min(lo[yy * w + x]);
                b = b.max(hi[yy * w + x]);
            }
            out[y * w + x] = b - a;
        }
    }
    out
}

fn patch(
    luma: &Plane,
    label: &[u32],
    range: &[f32],
    id: u32,
    bbox: (usize, usize, usize, usize),
    page: (u32, u32),
    blocking: f32,
) -> Option<(Mask, f32, f32)> {
    let (w, h) = (luma.width, luma.height);
    // The flat test misses the outermost pixels of cells next to texture: give them back.
    let pad = FLAT_RADIUS + 3;
    let (bx0, by0) = (bbox.0.saturating_sub(pad), bbox.1.saturating_sub(pad));
    let (bx1, by1) = ((bbox.2 + pad).min(w - 1), (bbox.3 + pad).min(h - 1));
    let (lw, lh) = (bx1 - bx0 + 1, by1 - by0 + 1);
    let core = |x: usize, y: usize| label[(by0 + y) * w + bx0 + x] == id;
    let mut comp = vec![false; lw * lh];
    for y in 0..lh {
        for x in 0..lw {
            let r = FLAT_RADIUS;
            comp[y * lw + x] = (y.saturating_sub(r)..=(y + r).min(lh - 1))
                .any(|yy| (x.saturating_sub(r)..=(x + r).min(lw - 1)).any(|xx| core(xx, yy)));
        }
    }
    let inside = |x: usize, y: usize| comp[y * lw + x];
    // Outline positions: column boundaries crossed along rows, row boundaries along columns.
    // Steps between flat runs inside the patch count too: cell edges that do not reach the
    // outline.
    let v = |x: usize, y: usize| luma.at(bx0 + x, by0 + y);
    let inner = |d0: f32, d: f32, d1: f32| {
        d.abs() >= INNER_STEP && d0.abs() <= 0.25 * d.abs() && d1.abs() <= 0.25 * d.abs()
    };
    let mut hx = vec![0u32; lw + 1];
    let mut hy = vec![0u32; lh + 1];
    let mut ox = vec![0u32; lw + 1];
    let mut oy = vec![0u32; lh + 1];
    for y in 0..lh {
        for x in 0..=lw {
            let a = x > 0 && inside(x - 1, y);
            let b = x < lw && inside(x, y);
            if a != b {
                hx[x] += 1;
                ox[x] += 1;
            } else if a && x >= 2 && x + 1 < lw && inside(x - 2, y) && inside(x + 1, y) {
                hx[x] += inner(
                    v(x - 1, y) - v(x - 2, y),
                    v(x, y) - v(x - 1, y),
                    v(x + 1, y) - v(x, y),
                ) as u32;
            }
        }
    }
    for x in 0..lw {
        for y in 0..=lh {
            let a = y > 0 && inside(x, y - 1);
            let b = y < lh && inside(x, y);
            if a != b {
                hy[y] += 1;
                oy[y] += 1;
            } else if a && y >= 2 && y + 1 < lh && inside(x, y - 2) && inside(x, y + 1) {
                hy[y] += inner(
                    v(x, y - 1) - v(x, y - 2),
                    v(x, y) - v(x, y - 1),
                    v(x, y + 1) - v(x, y),
                ) as u32;
            }
        }
    }
    let lx = lattice(&hx, bx0)?;
    let ly = lattice(&hy, by0)?;
    if (lx.0.b - ly.0.b).abs() > 0.1 * lx.0.b.max(ly.0.b) {
        return None;
    }
    // JPEG blocks in flat areas outline 8-pixel steps aligned to the page origin.
    // An 8-pixel lattice there is JPEG whatever the page's overall blocking; coarser
    // multiples only on a visibly blocky page.
    // The phase is taken at the patch's middle, where the fitted lattice is most accurate.
    let block = |l: &Lines, mid: f32, any: bool| {
        let k = (l.b / 8.0).round();
        let line = l.a + ((mid - l.a) / l.b).round() * l.b;
        let phase = line.rem_euclid(8.0);
        (k == 1.0 || (any && k >= 1.0))
            && (l.b - 8.0 * k).abs() <= 0.25 * k
            && phase.min(8.0 - phase) <= 1.0
    };
    let blocky = blocking > 1.12;
    let near8 = |l: &Lines| (l.b - 8.0).abs() <= JPEG_CELL_TOL;
    if blocking > JPEG_BLOCKING && near8(&lx.0) && near8(&ly.0) {
        return None;
    }
    let (mx, my) = ((bx0 + lw / 2) as f32, (by0 + lh / 2) as f32);
    if block(&lx.0, mx, blocky) && block(&ly.0, my, blocky) {
        return None;
    }
    let (share_x, share_y) = (lx.1, ly.1);
    // The outline itself must step along the lattice: a tiled fill inside a panel has a
    // lattice inside but a plain rectangle around it.
    let stairs = |o: &[u32], l: &Lines, offset: usize| {
        let mut ks: Vec<i64> = o
            .iter()
            .enumerate()
            .filter(|&(k, &c)| {
                let p = (k + offset) as f32;
                let n = ((p - l.a) / l.b).round();
                c >= PEAK_RUN && (p - (l.a + n * l.b)).abs() <= 1.01
            })
            .map(|(k, _)| (((k + offset) as f32 - l.a) / l.b).round() as i64)
            .collect();
        ks.dedup();
        ks.len()
    };
    if stairs(&ox, &lx.0, bx0) < 3 || stairs(&oy, &ly.0, by0) < 3 {
        return None;
    }
    // Snap to whole cells: a cell belongs when most of it is inside.
    let (gx, gy) = (lx.0, ly.0);
    let edges = |l: &Lines, lo: usize, hi: usize| -> Vec<usize> {
        let k0 = ((lo as f32 - l.a) / l.b).floor() as i64 - 1;
        let k1 = ((hi as f32 - l.a) / l.b).ceil() as i64 + 1;
        let mut v: Vec<usize> = (k0..=k1)
            .map(|k| (l.a + k as f32 * l.b).round())
            .filter(|&p| p >= lo as f32 && p <= (hi + 1) as f32)
            .map(|p| p as usize)
            .collect();
        v.dedup();
        v
    };
    let xs = edges(&gx, bx0, bx1);
    let ys = edges(&gy, by0, by1);
    let mut coverage = vec![0u8; page.0 as usize * page.1 as usize];
    let (mut cells, mut busy, mut ring) = (0usize, 0usize, 0usize);
    let mut values = Vec::new();
    let mut means: std::collections::HashMap<(usize, usize), f32> =
        std::collections::HashMap::new();
    for j in 0..ys.len().saturating_sub(1) {
        for i in 0..xs.len().saturating_sub(1) {
            let (cx0, cx1, cy0, cy1) = (xs[i], xs[i + 1], ys[j], ys[j + 1]);
            let n = (cx1 - cx0) * (cy1 - cy0);
            if n == 0 {
                continue;
            }
            let hit = (cy0..cy1)
                .flat_map(|y| (cx0..cx1).map(move |x| (x, y)))
                .filter(|&(x, y)| inside(x - bx0, y - by0))
                .count();
            if 2 * hit < n {
                continue;
            }
            cells += 1;
            let mut sum = 0f32;
            for y in cy0..cy1 {
                for x in cx0..cx1 {
                    coverage[y * page.0 as usize + x] = 255;
                    sum += luma.at(x, y);
                }
            }
            values.push(sum / n as f32);
            means.insert((i, j), sum / n as f32);
        }
    }
    if cells < 9 {
        return None;
    }
    // Texture around the patch.
    for y in 0..lh {
        for x in 0..lw {
            if inside(x, y) {
                continue;
            }
            let near = (y.saturating_sub(3)..=(y + 3).min(lh - 1))
                .any(|yy| (x.saturating_sub(3)..=(x + 3).min(lw - 1)).any(|xx| inside(xx, yy)));
            if near {
                ring += 1;
                busy += (range[(by0 + y) * w + bx0 + x] > BUSY_RANGE) as usize;
            }
        }
    }
    let busy = busy as f32 / ring.max(1) as f32;
    // Natural content averaged into cells does not repeat; tiled fills and checkerboards do.
    // A tile repeats along two independent lags. Content that is constant along one direction
    // (a mosaic over line tone, a straight or diagonal gradient) repeats along one only.
    let lag = |dx: i64, dy: i64| -> Option<f32> {
        let (mut s, mut n) = (0f32, 0f32);
        for (&(i, j), &m) in &means {
            let (oi, oj) = (i as i64 + dx, j as i64 + dy);
            if oi < 0 || oj < 0 {
                continue;
            }
            if let Some(&o) = means.get(&(oi as usize, oj as usize)) {
                s += (m - o).abs();
                n += 1.0;
            }
        }
        (n >= 4.0).then_some(s / n)
    };
    let (Some(nx), Some(ny)) = (lag(1, 0), lag(0, 1)) else {
        return None;
    };
    let scale = nx.max(ny);
    if scale <= 1e-6 {
        return None;
    }
    let repeating: Vec<(i64, i64)> = [
        (1, 0),
        (0, 1),
        (1, 1),
        (1, -1),
        (2, 0),
        (0, 2),
        (2, 2),
        (2, -2),
        (3, 0),
        (0, 3),
        (4, 0),
        (0, 4),
    ]
    .into_iter()
    .filter(|&(dx, dy)| lag(dx, dy).is_some_and(|v| v < MAX_REPEAT * scale))
    .collect();
    let tiled = repeating.iter().enumerate().any(|(k, a)| {
        repeating[k + 1..]
            .iter()
            .any(|b| a.0 * b.1 - a.1 * b.0 != 0)
    });
    if tiled {
        return None;
    }
    let levels = {
        let mut v: Vec<i32> = values
            .iter()
            .map(|m| (m * 255.0 / 3.0).round() as i32)
            .collect();
        v.sort_unstable();
        v.dedup();
        v.len()
    };
    if levels < 4 {
        return None;
    }
    let mask = Mask::from_page(page.0, page.1, &coverage);
    let share = share_x.min(share_y);
    let score = (0.45 * ((share - MIN_SHARE) / (1.0 - MIN_SHARE)).clamp(0.0, 1.0)
        + 0.35 * busy.clamp(0.0, 1.0)
        + 0.2 * ((cells as f32 - 9.0) / 16.0).clamp(0.0, 1.0))
    .clamp(0.0, 1.0);
    // A lattice the size of a JPEG block can always be compression, whatever the page's overall
    // blocking: such a patch waits for review.
    let score = if near8(&gx) && near8(&gy) {
        score.min(crate::detect::AUTO_SCORE - 0.05)
    } else {
        score
    };
    Some((mask, score, (gx.b + gy.b) / 2.0))
}

/// Lattice along one axis from outline crossings, with the share of crossings on it.
fn lattice(hist: &[u32], offset: usize) -> Option<(Lines, f32)> {
    let total: u32 = hist.iter().sum();
    let mut peaks = Vec::new();
    let mut j = 0;
    while j < hist.len() {
        if hist[j] < PEAK_RUN {
            j += 1;
            continue;
        }
        let start = j;
        while j < hist.len() && hist[j] >= PEAK_RUN {
            j += 1;
        }
        if j - start > 2 {
            continue;
        }
        let (mut s, mut wsum) = (0f32, 0f32);
        for (k, &c) in hist.iter().enumerate().take(j).skip(start) {
            s += k as f32 * c as f32;
            wsum += c as f32;
        }
        peaks.push(s / wsum + offset as f32);
    }
    let l = fit(&peaks, MAX_CELL, MIN_FILL)?;
    if l.b < MIN_CELL {
        return None;
    }
    let on: u32 = hist
        .iter()
        .enumerate()
        .filter(|&(k, _)| {
            let p = (k + offset) as f32;
            let n = ((p - l.a) / l.b).round();
            (p - (l.a + n * l.b)).abs() <= 1.01
        })
        .map(|(_, &c)| c)
        .sum();
    let share = on as f32 / total.max(1) as f32;
    (share >= MIN_SHARE).then_some((l, share))
}

/// Mean of each pixel's 3×3 neighbourhood.
fn box3(p: &Plane) -> Plane {
    let (w, h) = (p.width, p.height);
    let mut out = p.clone();
    for y in 0..h {
        for x in 0..w {
            let mut s = 0f32;
            let mut n = 0f32;
            for yy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for xx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    s += p.data[yy * w + xx];
                    n += 1.0;
                }
            }
            out.data[y * w + x] = s / n;
        }
    }
    out
}
