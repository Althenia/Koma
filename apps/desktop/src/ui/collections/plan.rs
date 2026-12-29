use crate::theme::{GUTTER, columns};
use koma_domain::{CardTags, Density, Layout};

pub const LINE: f32 = 76.;
pub const DETAIL_COVER: (f32, f32) = (88., 132.);
pub const LEAD: f32 = 12.;
pub const HOME_HEAD: f32 = 44.;
const ROW_GAP: f32 = 22.;
const DAY: f32 = 54.;
const DETAIL: f32 = 148.;
const DETAIL_TEXT: f32 = 92.;
const STEP: f32 = 32.;
const FOOT: f32 = 32.;
const HOME_COVER: f32 = 142.;
const HOME_GAP: f32 = 32.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spec {
    pub layout: Layout,
    pub left: f32,
    pub width: f32,
    pub cover: f32,
    pub columns: usize,
    pub titles: bool,
    pub tags: CardTags,
    pub days: bool,
    pub lead: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measure {
    pub ratio: f32,
    pub tag_lines: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tile {
    pub index: usize,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub cover: f32,
    pub height: f32,
}

impl Tile {
    pub fn bottom(&self) -> f32 {
        self.top + self.height
    }

    fn middle(&self) -> f32 {
        self.left + self.width / 2.
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Head {
    pub index: usize,
    pub left: f32,
    pub top: f32,
    pub width: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    pub row: f32,
    pub top: f32,
    pub height: f32,
    pub pointer: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub lanes: Vec<Vec<Tile>>,
    pub heads: Vec<Head>,
    pub band: Option<Band>,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Section {
    pub books: usize,
    pub paired: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strip {
    pub cover: f32,
    pub titles: bool,
    pub first: usize,
    pub count: usize,
}

fn strip_cover(view: f32) -> (f32, bool) {
    if view < 550. {
        (40., false)
    } else {
        (72., true)
    }
}

pub fn strip_height(view: f32) -> f32 {
    let (cover, titles) = strip_cover(view);
    cover * 1.5 + 28. + if titles { 23. } else { 0. }
}

pub fn strip(width: f32, view: f32, at: usize, total: usize) -> Strip {
    let (cover, titles) = strip_cover(view);
    let count = columns(width - 2. * (STEP + GUTTER), cover + 4.).min(total);
    Strip {
        cover,
        titles,
        first: at.saturating_sub(count / 2).min(total - count),
        count,
    }
}

pub fn turn(at: usize, total: usize, forward: bool) -> usize {
    (at + if forward { 1 } else { total - 1 }) % total
}

pub fn offers_top(on: bool, open: bool, y: f32, view: f32) -> bool {
    on && !open && y > view
}

pub fn cover_width(site: bool, density: Density, layout: Layout) -> f32 {
    let medium = if site { 180. } else { 160. };
    let size = match density {
        Density::Small => 0.72,
        Density::Medium => 1.,
        Density::Large => 1.36,
    };
    let share = if layout == Layout::Covers { 0.7 } else { 1. };
    medium * size * share
}

pub fn text_lines(widths: impl IntoIterator<Item = f32>, available: f32) -> usize {
    let mut lines = 0;
    let mut used = f32::INFINITY;
    for width in widths {
        if used + width > available {
            lines += 1;
            used = 0.;
        }
        used += width;
    }
    lines
}

fn caption(spec: &Spec, lines: usize) -> f32 {
    28. + if spec.titles { 20. } else { 0. } + lines as f32 * 19.
}

fn detail_width(spec: &Spec) -> f32 {
    (spec.width - DETAIL_COVER.0 - 20.).max(120.)
}

pub fn wall(
    spec: &Spec,
    groups: &[usize],
    open: Option<(usize, f32)>,
    measure: impl Fn(usize, f32) -> Measure,
) -> Plan {
    let fitting = columns(spec.width, spec.cover);
    let count = match spec.layout {
        Layout::Gallery | Layout::Covers => fitting,
        Layout::Waterfall if spec.columns > 0 => spec.columns.min(fitting),
        Layout::Waterfall => fitting,
        Layout::List | Layout::Detailed => 1,
    };
    let cell = (spec.width + GUTTER) / count as f32 - GUTTER;
    let left = |lane: usize| spec.left + lane as f32 * (cell + GUTTER);
    let (row_gap, band_gap) = match spec.layout {
        Layout::Gallery | Layout::Waterfall => (ROW_GAP, LEAD),
        Layout::Covers => (GUTTER, LEAD),
        Layout::List | Layout::Detailed => (0., 0.),
    };
    let tile = |index: usize, lane: usize, top: f32| {
        let (cover, height) = match spec.layout {
            Layout::Covers => (cell * 1.5, cell * 1.5),
            Layout::List => (LINE, LINE),
            Layout::Detailed => {
                let lines = measure(index, detail_width(spec)).tag_lines;
                let text = DETAIL_TEXT + lines as f32 * 22.;
                (DETAIL_COVER.1, text.max(DETAIL))
            }
            Layout::Gallery | Layout::Waterfall => {
                let measured = measure(index, cell);
                let ratio = if spec.layout == Layout::Waterfall {
                    measured.ratio
                } else {
                    1.5
                };
                let lines = match spec.tags {
                    CardTags::None => 0,
                    CardTags::OneLine if spec.layout == Layout::Gallery => 1,
                    CardTags::OneLine => measured.tag_lines.min(1),
                    CardTags::All => measured.tag_lines,
                };
                let cover = cell * ratio;
                (cover, cover + caption(spec, lines))
            }
        };
        Tile {
            index,
            left: left(lane),
            top,
            width: cell,
            cover,
            height,
        }
    };
    let mut plan = Plan {
        lanes: vec![vec![]; count],
        ..Plan::default()
    };
    let mut top = spec.lead;
    let mut first = 0;
    for (group, books) in groups.iter().copied().enumerate() {
        if books == 0 {
            continue;
        }
        if spec.days {
            plan.heads.push(Head {
                index: group,
                left: spec.left,
                top,
                width: spec.width,
            });
            top += DAY;
        }
        let end = first + books;
        let opened = open.filter(|(index, _)| (first..end).contains(index));
        let band = |plan: &mut Plan, shown: Tile, bottom: f32, height: f32| {
            plan.band = Some(Band {
                row: shown.top,
                top: bottom + band_gap,
                height,
                pointer: shown.middle(),
            });
            bottom + band_gap + height + row_gap
        };
        if spec.layout == Layout::Waterfall {
            let mut ends = vec![top; count];
            let mut waiting = opened;
            let mut stop: Option<(Tile, f32)> = None;
            for index in first..end {
                let shortest = |ends: &[f32]| {
                    let mut lane = 0;
                    for (at, bottom) in ends.iter().enumerate() {
                        if *bottom < ends[lane] {
                            lane = at;
                        }
                    }
                    lane
                };
                let mut lane = shortest(&ends);
                if let Some((shown, height)) = stop
                    && ends[lane] >= shown.bottom()
                {
                    let bottom = ends.iter().copied().fold(0., f32::max) - row_gap;
                    let next = band(&mut plan, shown, bottom, height);
                    ends.fill(next);
                    stop = None;
                    lane = shortest(&ends);
                }
                let placed = tile(index, lane, ends[lane]);
                ends[lane] = placed.bottom() + row_gap;
                plan.lanes[lane].push(placed);
                if let Some((_, height)) = waiting.take_if(|(open, _)| *open == index) {
                    stop = Some((placed, height));
                }
            }
            top = ends.iter().copied().fold(0., f32::max);
            if let Some((shown, height)) = stop {
                top = band(&mut plan, shown, top - row_gap, height);
            }
        } else {
            for start in (first..end).step_by(count) {
                let row: Vec<_> = (start..(start + count).min(end))
                    .enumerate()
                    .map(|(lane, index)| tile(index, lane, top))
                    .collect();
                let height = row.iter().map(|tile| tile.height).fold(0., f32::max);
                for (lane, tile) in row.iter().enumerate() {
                    plan.lanes[lane].push(Tile { height, ..*tile });
                }
                let shown = opened.and_then(|(index, height)| {
                    row.iter()
                        .find(|tile| tile.index == index)
                        .map(|tile| (*tile, height))
                });
                top = match shown {
                    Some((shown, band_height)) => band(&mut plan, shown, top + height, band_height),
                    None => top + height + row_gap,
                };
            }
        }
        top -= row_gap;
        first = end;
    }
    plan.height = top + FOOT;
    plan
}

pub fn panel_count(books: usize, narrow: bool) -> usize {
    books.min(if narrow { 3 } else { 5 })
}

fn panels(count: usize, width: f32, narrow: bool) -> Vec<[f32; 4]> {
    if count == 0 {
        return vec![];
    }
    if narrow {
        let half = (width - GUTTER) / 2.;
        let below = 330. + GUTTER;
        let mut rects = vec![[0., 0., width, 330.]];
        match count {
            1 => (),
            2 => rects.push([0., below, width, 210.]),
            _ => rects.extend([[0., below, half, 210.], [half + GUTTER, below, half, 210.]]),
        }
        return rects;
    }
    let (half, full) = (296., 2. * 296. + GUTTER);
    if count == 1 {
        return vec![[0., 0., width, full]];
    }
    let unit = (width - 2. * GUTTER) / 3.62;
    let lead = 1.62 * unit;
    let side = lead + GUTTER;
    let far = side + unit + GUTTER;
    let both = 2. * unit + GUTTER;
    let below = half + GUTTER;
    let mut rects = vec![[0., 0., lead, full]];
    match count {
        2 => rects.push([side, 0., both, full]),
        3 => rects.extend([[side, 0., both, half], [side, below, both, half]]),
        4 => rects.extend([
            [side, 0., unit, half],
            [far, 0., unit, half],
            [side, below, both, half],
        ]),
        _ => rects.extend([
            [side, 0., unit, half],
            [far, 0., unit, half],
            [side, below, unit, half],
            [far, below, unit, half],
        ]),
    }
    rects
}

pub fn home(
    left: f32,
    width: f32,
    narrow: bool,
    reading: usize,
    sections: &[Section],
    open: Option<(usize, f32)>,
) -> Plan {
    let mut plan = Plan::default();
    let mut top = 0.;
    let close = |plan: &mut Plan, from: usize, row: f32, bottom: f32| {
        let shown = open.and_then(|(index, height)| {
            plan.lanes[from..]
                .iter()
                .flatten()
                .find(|tile| tile.index == index)
                .map(|tile| (tile.middle(), height))
        });
        let Some((pointer, height)) = shown else {
            return bottom;
        };
        let band = Band {
            row,
            top: bottom + LEAD,
            height,
            pointer,
        };
        plan.band = Some(band);
        band.top + height + LEAD
    };
    for (index, [x, y, wide, high]) in panels(panel_count(reading, narrow), width, narrow)
        .into_iter()
        .enumerate()
    {
        plan.lanes.push(vec![Tile {
            index,
            left: left + x,
            top: y,
            width: wide,
            cover: high,
            height: high,
        }]);
        top = f32::max(top, y + high);
    }
    if top > 0. {
        top = close(&mut plan, 0, 0., top) + 6.;
    }
    let mut index = panel_count(reading, narrow);
    let mut at = 0;
    while at < sections.len() {
        let pair =
            !narrow && sections[at].paired && sections.get(at + 1).is_some_and(|next| next.paired);
        let widths = if pair {
            let share = (width - HOME_GAP) / 3.;
            vec![(0., 2. * share), (2. * share + HOME_GAP, share)]
        } else {
            vec![(0., width)]
        };
        let from = plan.lanes.len();
        let row = top;
        let mut bottom = top;
        for (x, wide) in widths {
            plan.heads.push(Head {
                index: at,
                left: left + x,
                top: row,
                width: wide,
            });
            let count = columns(wide, HOME_COVER);
            let cell = (wide + GUTTER) / count as f32 - GUTTER;
            for place in 0..count.min(sections[at].books) {
                plan.lanes.push(vec![Tile {
                    index: index + place,
                    left: left + x + place as f32 * (cell + GUTTER),
                    top: row + HOME_HEAD,
                    width: cell,
                    cover: cell * 1.5,
                    height: cell * 1.5,
                }]);
            }
            bottom = f32::max(bottom, row + HOME_HEAD + cell * 1.5);
            index += sections[at].books;
            at += 1;
        }
        top = close(&mut plan, from, row, bottom) + GUTTER;
    }
    plan.height = top + FOOT - GUTTER;
    plan
}

impl Plan {
    pub fn tile(&self, index: usize) -> Option<&Tile> {
        self.lanes.iter().find_map(|lane| {
            let at = lane.partition_point(|tile| tile.index < index);
            lane.get(at).filter(|tile| tile.index == index)
        })
    }

    pub fn visible(&self, from: f32, to: f32) -> impl Iterator<Item = &Tile> {
        self.lanes.iter().flat_map(move |lane| {
            let start = lane.partition_point(|tile| tile.bottom() <= from);
            lane[start..].iter().take_while(move |tile| tile.top < to)
        })
    }

    pub fn first_at(&self, y: f32) -> Option<&Tile> {
        self.lanes
            .iter()
            .filter_map(|lane| lane.get(lane.partition_point(|tile| tile.bottom() <= y)))
            .min_by_key(|tile| tile.index)
    }

    pub fn step(&self, index: usize, key: &str) -> Option<usize> {
        let indices = || self.lanes.iter().flatten().map(|tile| tile.index);
        let vertical = |down: bool, from: usize| {
            let here = self.tile(from)?;
            self.lanes
                .iter()
                .filter_map(|lane| {
                    let (tile, gap) = if down {
                        let at = lane.partition_point(|tile| tile.top < here.bottom());
                        let tile = lane.get(at)?;
                        (tile, tile.top - here.bottom())
                    } else {
                        let at = lane.partition_point(|tile| tile.bottom() <= here.top);
                        let tile = lane.get(at.checked_sub(1)?)?;
                        (tile, here.top - tile.bottom())
                    };
                    let aside = ((tile.middle() - here.middle()).abs() * 0.2).min(300.);
                    Some((gap + aside, tile.index))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, index)| index)
        };
        match key {
            "left" => indices().filter(|at| *at < index).max(),
            "right" => indices().filter(|at| *at > index).min(),
            "home" => indices().min(),
            "end" => indices().max(),
            "up" | "down" => vertical(key == "down", index),
            "pageup" | "pagedown" => {
                let mut at = None;
                for _ in 0..3 {
                    at = vertical(key == "pagedown", at.unwrap_or(index)).or(at);
                }
                at
            }
            _ => None,
        }
    }

    pub fn nearby(&self, from: f32, to: f32, screen: f32) -> impl Iterator<Item = &Tile> {
        self.visible(to, to + screen)
            .chain(self.visible(from - screen, from))
            .filter(move |tile| tile.bottom() <= from || tile.top >= to)
    }

    pub fn order(&self) -> Vec<usize> {
        let mut order: Vec<_> = self.lanes.iter().flatten().map(|tile| tile.index).collect();
        order.sort_unstable();
        order
    }

    pub fn show_book(&self, view: f32, strip: f32) -> Option<f32> {
        let fits = self.band?.height + LEAD <= view;
        self.opening(view, if fits { 0. } else { strip })
    }

    pub fn opening(&self, view: f32, strip: f32) -> Option<f32> {
        let band = self.band?;
        let row = band.row - LEAD;
        let end = band.top + band.height - strip;
        let y = if end - row <= view {
            row
        } else {
            (end - view).min(band.top - LEAD)
        };
        Some(y.max(0.))
    }

    pub fn reveal(&self, index: usize, y: f32, view: f32) -> f32 {
        let Some(tile) = self.tile(index) else {
            return y;
        };
        if tile.top - LEAD < y {
            (tile.top - LEAD).max(0.)
        } else if tile.bottom() + LEAD > y + view {
            (tile.bottom() + LEAD - view).min(tile.top - LEAD).max(0.)
        } else {
            y
        }
    }
}
