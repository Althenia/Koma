//! Masks in source page coordinates, detected regions and the edits a person makes to them.

use crate::Rect;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// A binary mask over a `width` × `height` page. Only `window` is stored; every pixel outside it is clear.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Stored", into = "Stored")]
pub struct Mask {
    pub width: u32,
    pub height: u32,
    window: Rect,
    bits: Vec<u8>,
}

/// Run-length form on disk: alternating clear and set runs over the window, starting clear.
#[derive(Serialize, Deserialize)]
struct Stored {
    width: u32,
    height: u32,
    window: Rect,
    runs: Vec<u32>,
}

impl From<Mask> for Stored {
    fn from(m: Mask) -> Self {
        let mut runs = Vec::new();
        let mut current = 0u8;
        let mut length = 0u32;
        for &b in &m.bits {
            if b == current {
                length += 1;
            } else {
                runs.push(length);
                current = b;
                length = 1;
            }
        }
        runs.push(length);
        Stored {
            width: m.width,
            height: m.height,
            window: m.window,
            runs,
        }
    }
}

impl From<Stored> for Mask {
    fn from(s: Stored) -> Self {
        let window = s.window.clamp(s.width, s.height);
        let len = window.area() as usize;
        let mut bits = Vec::with_capacity(len);
        let mut value = 0u8;
        for run in s.runs {
            let take = (run as usize).min(len - bits.len());
            bits.extend(std::iter::repeat_n(value, take));
            value ^= 1;
        }
        bits.resize(len, 0);
        Mask {
            width: s.width,
            height: s.height,
            window,
            bits,
        }
    }
}

/// Something a person paints or draws on a page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shape {
    Rect(Rect),
    /// A stroke through `points` with a round brush of `radius` pixels.
    Brush {
        points: Vec<(u32, u32)>,
        radius: u32,
    },
}

impl Shape {
    fn bounds(&self, width: u32, height: u32) -> Rect {
        match self {
            Shape::Rect(r) => r.clamp(width, height),
            Shape::Brush { points, radius } => {
                let Some(&(x, y)) = points.first() else {
                    return Rect::default();
                };
                let mut b = Rect::new(x, y, 1, 1);
                for &(x, y) in points {
                    b = b.union(&Rect::new(x, y, 1, 1));
                }
                b.pad(*radius, width, height)
            }
        }
    }

    fn covers(&self, x: u32, y: u32) -> bool {
        match self {
            Shape::Rect(r) => r.contains(x, y),
            Shape::Brush { points, radius } => {
                let r2 = (*radius as f32 + 0.5).powi(2);
                let p = (x as f32, y as f32);
                if points.len() == 1 {
                    let a = (points[0].0 as f32, points[0].1 as f32);
                    return (p.0 - a.0).powi(2) + (p.1 - a.1).powi(2) <= r2;
                }
                points.windows(2).any(|s| {
                    let a = (s[0].0 as f32, s[0].1 as f32);
                    let b = (s[1].0 as f32, s[1].1 as f32);
                    segment_distance2(p, a, b) <= r2
                })
            }
        }
    }
}

fn segment_distance2(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx * dx + dy * dy;
    let t = if len == 0.0 {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len).clamp(0.0, 1.0)
    };
    let (cx, cy) = (a.0 + t * dx, a.1 + t * dy);
    (p.0 - cx).powi(2) + (p.1 - cy).powi(2)
}

impl Mask {
    pub fn empty(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            window: Rect::default(),
            bits: Vec::new(),
        }
    }

    pub fn from_rect(width: u32, height: u32, rect: Rect) -> Self {
        let mut m = Self::empty(width, height);
        m.paint(&Shape::Rect(rect), true);
        m
    }

    /// Builds a mask from a full-page coverage buffer where any nonzero byte is set.
    pub fn from_page(width: u32, height: u32, coverage: &[u8]) -> Self {
        assert_eq!(coverage.len(), width as usize * height as usize);
        let mut m = Self {
            width,
            height,
            window: Rect::new(0, 0, width, height),
            bits: coverage.iter().map(|&v| (v != 0) as u8).collect(),
        };
        m.compact();
        m
    }

    pub fn window(&self) -> Rect {
        self.window
    }

    pub fn get(&self, x: u32, y: u32) -> bool {
        self.window.contains(x, y)
            && self.bits[((y - self.window.y) * self.window.width + (x - self.window.x)) as usize]
                != 0
    }

    /// Enlarges the stored window so it covers `rect`.
    fn grow(&mut self, rect: Rect) {
        let rect = rect.clamp(self.width, self.height);
        if rect.is_empty() {
            return;
        }
        let target = self.window.union(&rect);
        if target == self.window {
            return;
        }
        let mut bits = vec![0u8; target.area() as usize];
        for y in self.window.y..self.window.bottom() {
            let src = ((y - self.window.y) * self.window.width) as usize;
            let dst = ((y - target.y) * target.width + (self.window.x - target.x)) as usize;
            bits[dst..dst + self.window.width as usize]
                .copy_from_slice(&self.bits[src..src + self.window.width as usize]);
        }
        self.window = target;
        self.bits = bits;
    }

    fn index(&self, x: u32, y: u32) -> usize {
        ((y - self.window.y) * self.window.width + (x - self.window.x)) as usize
    }

    /// Sets (`value = true`) or clears the pixels a shape covers.
    pub fn paint(&mut self, shape: &Shape, value: bool) {
        let b = shape.bounds(self.width, self.height);
        if b.is_empty() {
            return;
        }
        if value {
            self.grow(b);
        }
        let Some(area) = b.intersect(&self.window) else {
            return;
        };
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                if shape.covers(x, y) {
                    let i = self.index(x, y);
                    self.bits[i] = value as u8;
                }
            }
        }
    }

    pub fn union_with(&mut self, other: &Mask) {
        let Some(b) = other.bounds() else { return };
        self.grow(b);
        for y in b.y..b.bottom() {
            for x in b.x..b.right() {
                if other.get(x, y) {
                    let i = self.index(x, y);
                    self.bits[i] = 1;
                }
            }
        }
    }

    pub fn subtract(&mut self, other: &Mask) {
        let Some(area) = self.window.intersect(&other.window) else {
            return;
        };
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                if other.get(x, y) {
                    let i = self.index(x, y);
                    self.bits[i] = 0;
                }
            }
        }
    }

    pub fn intersect_with(&mut self, other: &Mask) {
        for y in self.window.y..self.window.bottom() {
            for x in self.window.x..self.window.right() {
                if !other.get(x, y) {
                    let i = self.index(x, y);
                    self.bits[i] = 0;
                }
            }
        }
    }

    /// The tight box around every set pixel, or `None` for an empty mask.
    pub fn bounds(&self) -> Option<Rect> {
        let w = self.window;
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for y in 0..w.height {
            let row = &self.bits[(y * w.width) as usize..((y + 1) * w.width) as usize];
            if let Some(first) = row.iter().position(|&b| b != 0) {
                let last = row.iter().rposition(|&b| b != 0).unwrap_or(first);
                x0 = x0.min(first as u32);
                x1 = x1.max(last as u32 + 1);
                y0 = y0.min(y);
                y1 = y + 1;
            }
        }
        (x1 > 0).then(|| Rect::new(w.x + x0, w.y + y0, x1 - x0, y1 - y0))
    }

    /// Shrinks the stored window to the set pixels.
    pub fn compact(&mut self) {
        match self.bounds() {
            None => *self = Self::empty(self.width, self.height),
            Some(b) if b != self.window => {
                let mut m = Self::empty(self.width, self.height);
                m.union_with(self);
                *self = m;
            }
            Some(_) => {}
        }
    }

    pub fn is_empty(&self) -> bool {
        self.bits.iter().all(|&b| b == 0)
    }

    /// Number of set pixels.
    pub fn area(&self) -> u64 {
        self.bits.iter().map(|&b| b as u64).sum()
    }

    pub fn intersection_area(&self, other: &Mask) -> u64 {
        let Some(area) = self.window.intersect(&other.window) else {
            return 0;
        };
        let mut n = 0;
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                n += (self.get(x, y) && other.get(x, y)) as u64;
            }
        }
        n
    }

    /// Intersection over union; two empty masks agree completely.
    pub fn iou(&self, other: &Mask) -> f64 {
        let inter = self.intersection_area(other);
        let union = self.area() + other.area() - inter;
        if union == 0 {
            1.0
        } else {
            inter as f64 / union as f64
        }
    }

    /// Grows the mask by a Euclidean distance of `px` pixels.
    pub fn dilate(&mut self, px: u32) {
        if px == 0 {
            return;
        }
        let Some(b) = self.bounds() else { return };
        let area = b.pad(px, self.width, self.height);
        let outside = self.distance_field(area, false);
        let limit = (px as f32 + 0.5).powi(2);
        self.grow(area);
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                let d = outside[((y - area.y) * area.width + (x - area.x)) as usize];
                if d <= limit {
                    let i = self.index(x, y);
                    self.bits[i] = 1;
                }
            }
        }
    }

    /// Squared Euclidean distance, for each pixel of `area`, to the nearest set pixel
    /// (`to_clear = false`) or to the nearest clear pixel (`to_clear = true`). Pixels one step
    /// outside `area` but on the page count; the page edge does not, so a mask touching the
    /// border keeps full strength there.
    pub fn distance_field(&self, area: Rect, to_clear: bool) -> Vec<f32> {
        let ring = area.pad(1, self.width, self.height);
        let (w, h) = (ring.width as usize, ring.height as usize);
        let mut f: Vec<f32> = (0..w * h)
            .map(|i| {
                let set = self.get(ring.x + (i % w) as u32, ring.y + (i / w) as u32);
                if set != to_clear { 0.0 } else { 1e12 }
            })
            .collect();
        edt(&mut f, w, h);
        let (ox, oy) = ((area.x - ring.x) as usize, (area.y - ring.y) as usize);
        let mut out = Vec::with_capacity(area.area() as usize);
        for y in 0..area.height as usize {
            let row = (y + oy) * w + ox;
            out.extend_from_slice(&f[row..row + area.width as usize]);
        }
        out
    }

    /// Full-page coverage, 255 where set.
    pub fn to_page(&self) -> Vec<u8> {
        let mut out = vec![0u8; self.width as usize * self.height as usize];
        let w = self.window;
        for y in w.y..w.bottom() {
            for x in w.x..w.right() {
                if self.get(x, y) {
                    out[(y * self.width + x) as usize] = 255;
                }
            }
        }
        out
    }

    /// Content address of the set pixels; equal masks give equal digests whatever their window.
    pub fn digest(&self) -> String {
        let mut h = Sha256::new();
        h.update(self.width.to_le_bytes());
        h.update(self.height.to_le_bytes());
        if let Some(b) = self.bounds() {
            for v in [b.x, b.y, b.width, b.height] {
                h.update(v.to_le_bytes());
            }
            for y in b.y..b.bottom() {
                let row: Vec<u8> = (b.x..b.right()).map(|x| self.get(x, y) as u8).collect();
                h.update(&row);
            }
        }
        hex(&h.finalize())
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Exact squared Euclidean distance transform in place (Felzenszwalb–Huttenlocher).
pub(crate) fn edt(f: &mut [f32], w: usize, h: usize) {
    let n = w.max(h);
    let mut d = vec![0f64; n];
    let mut v = vec![0usize; n];
    let mut z = vec![0f64; n + 1];
    let mut line = vec![0f64; n];
    for x in 0..w {
        for y in 0..h {
            line[y] = f[y * w + x] as f64;
        }
        edt1(&line[..h], &mut d[..h], &mut v, &mut z);
        for y in 0..h {
            f[y * w + x] = d[y] as f32;
        }
    }
    for y in 0..h {
        for x in 0..w {
            line[x] = f[y * w + x] as f64;
        }
        edt1(&line[..w], &mut d[..w], &mut v, &mut z);
        for x in 0..w {
            f[y * w + x] = d[x] as f32;
        }
    }
}

fn edt1(f: &[f64], d: &mut [f64], v: &mut [usize], z: &mut [f64]) {
    let n = f.len();
    if n == 0 {
        return;
    }
    let meet = |q: usize, p: usize| {
        ((f[q] + (q * q) as f64) - (f[p] + (p * p) as f64)) / (2.0 * (q as f64 - p as f64))
    };
    let mut k = 0usize;
    v[0] = 0;
    z[0] = f64::NEG_INFINITY;
    z[1] = f64::INFINITY;
    for q in 1..n {
        let mut s = meet(q, v[k]);
        while s <= z[k] {
            k -= 1;
            s = meet(q, v[k]);
        }
        k += 1;
        v[k] = q;
        z[k] = s;
        z[k + 1] = f64::INFINITY;
    }
    k = 0;
    for (q, out) in d.iter_mut().enumerate() {
        while z[k + 1] < q as f64 {
            k += 1;
        }
        let p = v[k];
        *out = (q as f64 - p as f64).powi(2) + f[p];
    }
}

/// How a detected region is treated before reconstruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Review {
    /// High confidence: processed by Auto without asking.
    Auto,
    /// Uncertain: waits for a person to include or exclude it.
    Pending,
    /// A person included it.
    Accepted,
    /// A person excluded it.
    Rejected,
}

/// One censored area on a page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Region {
    pub id: u32,
    /// The detector's own class name, such as `mosaic` or `bar`. Results saved before this
    /// field existed hold mosaics only, so a missing name reads as [`Censor::Mosaic`].
    #[serde(default = "default_class")]
    pub class: String,
    /// Tight box in source pixels.
    pub bounds: Rect,
    /// Confidence in `0.0..=1.0`.
    pub score: f32,
    /// Estimated mosaic cell size in source pixels; `0.0` for a censor that has no cells.
    pub cell: f32,
    pub mask: Mask,
    pub review: Review,
}

fn default_class() -> String {
    Censor::Mosaic.class().to_owned()
}

impl Region {
    pub fn accepted(&self) -> bool {
        matches!(self.review, Review::Auto | Review::Accepted)
    }

    /// What kind of censor hid this area, when Koma knows the name.
    pub fn censor(&self) -> Option<Censor> {
        Censor::from_class(&self.class)
    }
}

/// The kinds of censor the pinned detectors name. A detector that reports another name
/// leaves [`Region::censor`] as `None`; Koma neither guesses nor invents a kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Censor {
    /// Pixelation: the area is replaced by a grid of averaged blocks.
    Mosaic,
    /// A solid or translucent bar laid over the area.
    Bar,
}

impl Censor {
    /// The class name the detectors use.
    pub fn class(self) -> &'static str {
        match self {
            Censor::Mosaic => "mosaic",
            Censor::Bar => "bar",
        }
    }

    /// Reads a detector class name.
    pub fn from_class(name: &str) -> Option<Self> {
        match name {
            "mosaic" => Some(Censor::Mosaic),
            "bar" => Some(Censor::Bar),
            _ => None,
        }
    }
}

/// A change a person makes to the masks of a page. Edits apply in order and can be undone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum MaskEdit {
    /// Paint more of the page into the mask.
    Add(Shape),
    /// Paint part of the mask away.
    Erase(Shape),
    /// Leave a detected region out.
    Exclude(u32),
    /// Take an uncertain or excluded region in.
    Include(u32),
    /// Grow the whole accepted mask by this many pixels.
    Expand(u32),
}

/// Detected regions of one page plus the edits made on top of them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PageMasks {
    /// Digest of the original page, absent on masks saved before source tracking.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub width: u32,
    pub height: u32,
    pub detected: Vec<Region>,
    pub edits: Vec<MaskEdit>,
    #[serde(default)]
    redo: Vec<MaskEdit>,
}

impl PageMasks {
    pub fn new(width: u32, height: u32, detected: Vec<Region>) -> Self {
        Self {
            source: None,
            width,
            height,
            detected,
            edits: Vec::new(),
            redo: Vec::new(),
        }
    }

    /// Applies an edit. Edits naming an unknown region are refused.
    pub fn edit(&mut self, edit: MaskEdit) -> bool {
        if let MaskEdit::Exclude(id) | MaskEdit::Include(id) = edit
            && !self.detected.iter().any(|r| r.id == id)
        {
            return false;
        }
        self.edits.push(edit);
        self.redo.clear();
        true
    }

    /// Takes back the last edit; returns whether there was one.
    pub fn undo(&mut self) -> bool {
        match self.edits.pop() {
            Some(e) => {
                self.redo.push(e);
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self) -> bool {
        match self.redo.pop() {
            Some(e) => {
                self.edits.push(e);
                true
            }
            None => false,
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.edits.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Regions with their review state after every edit.
    pub fn regions(&self) -> Vec<Region> {
        let mut regions = self.detected.clone();
        for e in &self.edits {
            match *e {
                MaskEdit::Exclude(id) => regions
                    .iter_mut()
                    .filter(|r| r.id == id)
                    .for_each(|r| r.review = Review::Rejected),
                MaskEdit::Include(id) => regions
                    .iter_mut()
                    .filter(|r| r.id == id)
                    .for_each(|r| r.review = Review::Accepted),
                _ => {}
            }
        }
        regions
    }

    /// Regions still waiting for a decision.
    pub fn pending(&self) -> Vec<Region> {
        self.regions()
            .into_iter()
            .filter(|r| r.review == Review::Pending)
            .collect()
    }

    /// The mask reconstruction may change: accepted regions and painted additions, minus
    /// erasures and excluded regions, in edit order.
    pub fn accepted(&self) -> Mask {
        let mut m = Mask::empty(self.width, self.height);
        for r in self.detected.iter().filter(|r| r.accepted()) {
            m.union_with(&r.mask);
        }
        for e in &self.edits {
            match e {
                MaskEdit::Add(s) => m.paint(s, true),
                MaskEdit::Erase(s) => m.paint(s, false),
                MaskEdit::Exclude(id) => {
                    for r in self.detected.iter().filter(|r| r.id == *id) {
                        m.subtract(&r.mask);
                    }
                }
                MaskEdit::Include(id) => {
                    for r in self.detected.iter().filter(|r| r.id == *id) {
                        m.union_with(&r.mask);
                    }
                }
                MaskEdit::Expand(px) => m.dilate(*px),
            }
        }
        m.compact();
        m
    }

    /// Split only selected pixels. Bars take precedence on overlap. Hand-painted areas
    /// with no detector class use ordinary inpainting (the bar workflow).
    pub fn cream_masks(&self, accepted: &Mask) -> [(Censor, Mask); 2] {
        let mut mosaic = Mask::empty(self.width, self.height);
        let mut bars = Mask::empty(self.width, self.height);
        for region in self.regions().iter().filter(|r| r.accepted()) {
            match region.censor() {
                Some(Censor::Mosaic) => mosaic.union_with(&region.mask),
                _ => bars.union_with(&region.mask),
            }
        }
        mosaic.intersect_with(accepted);
        mosaic.subtract(&bars);
        bars = accepted.clone();
        bars.subtract(&mosaic);
        [(Censor::Bar, bars), (Censor::Mosaic, mosaic)]
    }

    /// True when nothing would be reconstructed, so the generative model is not called at all.
    pub fn nothing_accepted(&self) -> bool {
        self.accepted().is_empty()
    }
}
