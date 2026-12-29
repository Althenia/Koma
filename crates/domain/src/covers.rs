use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CoverPart {
    #[default]
    Whole,
    Left,
    Right,
}

impl CoverPart {
    pub const ALL: [Self; 3] = [Self::Whole, Self::Left, Self::Right];

    pub fn label(self) -> &'static str {
        match self {
            Self::Whole => "Whole picture",
            Self::Left => "Left half",
            Self::Right => "Right half",
        }
    }

    pub fn columns(self, width: u32) -> (u32, u32) {
        match self {
            Self::Whole => (0, width),
            Self::Left => (0, width.div_ceil(2)),
            Self::Right => (width / 2, width - width / 2),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CoverChoice {
    pub page: usize,
    pub part: CoverPart,
}

impl CoverChoice {
    pub fn page(page: usize) -> Self {
        Self {
            page,
            part: CoverPart::Whole,
        }
    }
}

impl Default for CoverChoice {
    fn default() -> Self {
        Self::page(1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageLook {
    Blank,
    Text,
    Picture { color: bool },
}

const CONTRAST: i32 = 28;
const TINT: i32 = 40;

fn luma([r, g, b]: [u8; 3]) -> i32 {
    (i32::from(r) * 299 + i32::from(g) * 587 + i32::from(b) * 114) / 1000
}

fn paper(pixels: &[[u8; 3]]) -> [i32; 3] {
    let mut shades = [0usize; 32];
    for pixel in pixels {
        shades[(luma(*pixel) / 8) as usize] += 1;
    }
    let near = |at: usize| {
        shades[at.saturating_sub(1)..(at + 2).min(32)]
            .iter()
            .sum::<usize>()
    };
    let shade = (0..32).max_by_key(|at| near(*at)).unwrap_or_default() as i32;
    let mut sum = [0i64; 3];
    let mut count = 0;
    for pixel in pixels {
        if (luma(*pixel) / 8 - shade).abs() <= 1 {
            count += 1;
            for (total, value) in sum.iter_mut().zip(pixel) {
                *total += i64::from(*value);
            }
        }
    }
    sum.map(|total| (total / count.max(1)) as i32)
}

struct Bands {
    count: usize,
    span: usize,
    gaps: usize,
}

fn bands(inked: impl Iterator<Item = bool>) -> Bands {
    let lines: Vec<bool> = inked.collect();
    let first = lines.iter().position(|on| *on).unwrap_or(0);
    let last = lines.iter().rposition(|on| *on).unwrap_or(0);
    let inside = lines.get(first..=last).unwrap_or_default();
    Bands {
        count: 1 + inside.windows(2).filter(|pair| !pair[0] && pair[1]).count(),
        span: inside.len(),
        gaps: inside.iter().filter(|on| !**on).count(),
    }
}

impl Bands {
    fn text(&self, length: usize) -> bool {
        self.span * 8 <= length || self.count >= 2 && self.gaps * 100 >= self.span * 15
    }
}

impl PageLook {
    pub fn of(pixels: &[[u8; 3]], width: usize) -> Self {
        if width == 0 || pixels.len() < width {
            return Self::Blank;
        }
        let height = pixels.len() / width;
        let (side, edge) = (width / 25, height / 25);
        let (w, h) = (width - 2 * side, height - 2 * edge);
        let inner: Vec<[u8; 3]> = (edge..edge + h)
            .flat_map(|y| &pixels[y * width + side..y * width + side + w])
            .copied()
            .collect();
        let sheet = paper(&inner);
        let shade = luma(sheet.map(|value| value as u8));
        let tinted = |[r, g, b]: [u8; 3]| {
            let (r, g, b) = (i32::from(r), i32::from(g), i32::from(b));
            ((r - g) - (sheet[0] - sheet[1])).abs() + ((g - b) - (sheet[1] - sheet[2])).abs() > TINT
        };
        let tint: Vec<bool> = inner.iter().map(|pixel| tinted(*pixel)).collect();
        let ink: Vec<bool> = inner
            .iter()
            .zip(&tint)
            .map(|(pixel, tinted)| *tinted || (luma(*pixel) - shade).abs() > CONTRAST)
            .collect();
        let area = w * h;
        let inked = ink.iter().filter(|on| **on).count();
        if inked * 500 < area {
            return Self::Blank;
        }
        let color = tint.iter().filter(|on| **on).count() * 100 >= area * 6;
        let picture = Self::Picture { color };
        if inked * 100 >= area * 30 {
            return picture;
        }
        let solid = (2..h.saturating_sub(2))
            .flat_map(|y| (2..w.saturating_sub(2)).map(move |x| (x, y)))
            .filter(|(x, y)| {
                (y - 2..=y + 2)
                    .all(|row| ink[row * w + x - 2..=row * w + x + 2].iter().all(|on| *on))
            })
            .count();
        if solid * 50 >= area {
            return picture;
        }
        let rows = bands((0..h).map(|y| ink[y * w..(y + 1) * w].iter().any(|on| *on)));
        let columns = bands((0..w).map(|x| (0..h).any(|y| ink[y * w + x])));
        if rows.text(h) || columns.text(w) {
            Self::Text
        } else {
            picture
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoverPick {
    pub page: usize,
    pub picture: bool,
    pub color: bool,
    pub blank: Vec<usize>,
    pub text: Vec<usize>,
}

impl CoverPick {
    pub fn from_looks(looks: &[PageLook]) -> Self {
        let picture = looks
            .iter()
            .position(|look| matches!(look, PageLook::Picture { .. }));
        let at = picture
            .or_else(|| looks.iter().position(|look| *look == PageLook::Text))
            .unwrap_or(0);
        let before = |wanted: PageLook| {
            looks
                .iter()
                .take(at)
                .enumerate()
                .filter(|(_, look)| **look == wanted)
                .map(|(i, _)| i + 1)
                .collect()
        };
        Self {
            page: at + 1,
            picture: picture.is_some(),
            color: looks.get(at) == Some(&PageLook::Picture { color: true }),
            blank: before(PageLook::Blank),
            text: before(PageLook::Text),
        }
    }

    pub fn after(mut self, pages: usize) -> Self {
        self.page += pages;
        for page in self.blank.iter_mut().chain(&mut self.text) {
            *page += pages;
        }
        self
    }
}
