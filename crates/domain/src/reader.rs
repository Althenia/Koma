mod input;
pub use input::*;

use super::{Gallery, Library, ReaderFit, Site, align_page, spread_pages, step_page};
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReadingMode {
    Vertical,
    Horizontal,
    HorizontalRtl,
    Single,
    SingleRtl,
    Width,
    WidthRtl,
    Spread,
    SpreadRtl,
}

impl ReadingMode {
    pub const ALL: [Self; 9] = [
        Self::Single,
        Self::SingleRtl,
        Self::Width,
        Self::WidthRtl,
        Self::Spread,
        Self::SpreadRtl,
        Self::Vertical,
        Self::Horizontal,
        Self::HorizontalRtl,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Vertical => "Scroll down",
            Self::Horizontal => "Scroll LTR",
            Self::HorizontalRtl => "Scroll RTL",
            Self::Single => "Single LTR",
            Self::SingleRtl => "Single RTL",
            Self::Width => "Width LTR",
            Self::WidthRtl => "Width RTL",
            Self::Spread => "Spread LTR",
            Self::SpreadRtl => "Spread RTL",
        }
    }

    pub fn continuous(self) -> bool {
        matches!(
            self,
            Self::Vertical | Self::Horizontal | Self::HorizontalRtl
        )
    }
    pub fn rtl(self) -> bool {
        matches!(
            self,
            Self::HorizontalRtl | Self::SingleRtl | Self::WidthRtl | Self::SpreadRtl
        )
    }
    pub fn spread(self) -> bool {
        matches!(self, Self::Spread | Self::SpreadRtl)
    }
    pub fn fit(self, spread_fit: ReaderFit) -> ReaderFit {
        match self {
            Self::Vertical | Self::Width | Self::WidthRtl => ReaderFit::Width,
            Self::Spread | Self::SpreadRtl => spread_fit,
            _ => ReaderFit::Contain,
        }
    }
    pub fn paged(spread: bool, rtl: bool, fit: ReaderFit) -> Self {
        match (spread, rtl, fit) {
            (true, true, _) => Self::SpreadRtl,
            (true, false, _) => Self::Spread,
            (false, true, ReaderFit::Width) => Self::WidthRtl,
            (false, false, ReaderFit::Width) => Self::Width,
            (false, true, _) => Self::SingleRtl,
            (false, false, _) => Self::Single,
        }
    }
    pub fn flow(self) -> PageFlow {
        if self.continuous() {
            PageFlow::Scroll
        } else if self.spread() {
            PageFlow::Two
        } else {
            PageFlow::One
        }
    }
    pub fn direction(self) -> Direction {
        if self == Self::Vertical {
            Direction::Down
        } else if self.rtl() {
            Direction::RightToLeft
        } else {
            Direction::LeftToRight
        }
    }
    pub fn with_flow(self, flow: PageFlow, saved_rtl: bool, fit: ReaderFit) -> Self {
        let rtl = if self == Self::Vertical {
            saved_rtl
        } else {
            self.rtl()
        };
        match flow {
            PageFlow::Scroll if self.continuous() => self,
            PageFlow::Scroll => Self::Vertical,
            _ => Self::paged(flow == PageFlow::Two, rtl, fit),
        }
    }
    pub fn with_direction(self, direction: Direction, fit: ReaderFit) -> Self {
        let rtl = direction == Direction::RightToLeft;
        match direction {
            Direction::Down => Self::Vertical,
            _ if self.continuous() && rtl => Self::HorizontalRtl,
            _ if self.continuous() => Self::Horizontal,
            _ => Self::paged(self.spread(), rtl, fit),
        }
    }
    pub fn reverse(self) -> Self {
        match self {
            Self::Vertical | Self::Horizontal => Self::HorizontalRtl,
            Self::HorizontalRtl => Self::Horizontal,
            m => Self::paged(m.spread(), !m.rtl(), m.fit(ReaderFit::Contain)),
        }
    }
    /// The pages on the screen that starts at `p`, left to right. `wide` says whether a page is
    /// already two pages wide, so it stands alone across the whole spread.
    pub fn pages(
        self,
        p: usize,
        total: usize,
        solo: bool,
        wide: impl Fn(usize) -> bool,
    ) -> Vec<usize> {
        let mut pages = spread_pages(p, total, self.spread(), solo, wide);
        if self.rtl() {
            pages.reverse()
        }
        pages
    }
    /// The first page after turning `delta` screens to the right (positive) or left.
    pub fn turn(
        self,
        p: usize,
        total: usize,
        delta: isize,
        solo: bool,
        wide: impl Fn(usize) -> bool,
    ) -> usize {
        let forward = if self.rtl() {
            delta.saturating_neg()
        } else {
            delta
        };
        step_page(p, total, forward, self.spread(), solo, wide)
    }
    /// The first page of the screen that holds `p` when the book is paged from its start.
    pub fn align(self, p: usize, total: usize, solo: bool, wide: impl Fn(usize) -> bool) -> usize {
        align_page(p, total, self.spread(), solo, wide)
    }
}

/// How many pages share the screen. `Auto` shows two side by side while the window is wider
/// than tall. Settings saved before this choice existed held `true` for two pages and `false`
/// for the untouched default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum SpreadChoice {
    #[default]
    Auto,
    One,
    Two,
}

impl SpreadChoice {
    pub fn two(self, portrait: bool) -> bool {
        match self {
            Self::Auto => !portrait,
            Self::One => false,
            Self::Two => true,
        }
    }
}

impl<'de> Deserialize<'de> for SpreadChoice {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        enum Named {
            Auto,
            One,
            Two,
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Saved {
            Before(bool),
            Named(Named),
        }
        Ok(match Saved::deserialize(d)? {
            Saved::Before(true) | Saved::Named(Named::Two) => Self::Two,
            Saved::Before(false) | Saved::Named(Named::Auto) => Self::Auto,
            Saved::Named(Named::One) => Self::One,
        })
    }
}

/// How a page turn moves. Settings saved as a switch held `true` for animated turns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum PageAnimation {
    #[default]
    Flip,
    Fade,
    Off,
}

impl PageAnimation {
    pub const ALL: [Self; 3] = [Self::Flip, Self::Fade, Self::Off];
    pub fn label(self) -> &'static str {
        match self {
            Self::Flip => "Page flip",
            Self::Fade => "Fade",
            Self::Off => "Off",
        }
    }
}

impl<'de> Deserialize<'de> for PageAnimation {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        enum Named {
            Flip,
            Fade,
            Off,
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Saved {
            Before(bool),
            Named(Named),
        }
        Ok(match Saved::deserialize(d)? {
            Saved::Before(true) | Saved::Named(Named::Flip) => Self::Flip,
            Saved::Named(Named::Fade) => Self::Fade,
            Saved::Before(false) | Saved::Named(Named::Off) => Self::Off,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageFlow {
    One,
    Two,
    Scroll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    RightToLeft,
    LeftToRight,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TurnBy {
    Image,
    Screen,
    Adaptive,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ReaderOptions {
    flow: Option<ReadingMode>,
    portrait: Option<ReadingMode>,
    landscape: Option<ReadingMode>,
    pub by_orientation: bool,
    pub portrait_width: u8,
    pub landscape_width: u8,
    pub first_alone: bool,
    pub auto_webtoon: bool,
    pub turn_by: TurnBy,
    pub auto_scroll: bool,
    pub turn_by_itself: bool,
    pub seconds: u8,
    pub space: u8,
    pub brightness: u8,
    pub tap_zone: u8,
    pub wheel: u8,
    pub preload_online: u8,
    pub preload_local: u8,
    pub immersive: bool,
    pub show_position: bool,
    pub keep_awake: bool,
    #[serde(flatten)]
    pub limit: ImageLimit,
    pub shape: ReaderShape,
    pub separate_widths: bool,
    pub global_width: u8,
    pub edge_width: u8,
    pub scroll_up: BarRule,
    pub scroll_down: BarRule,
    pub preset: TapPreset,
    pub grid: TapGrid,
    pub page_animation: PageAnimation,
    pub double_zoom: bool,
    pub drag_zoom: bool,
    pub auto_enlarge: bool,
    pub suppress_taps: bool,
    pub online_screens: u8,
    pub local_screens: u8,
    pub side_actions: [Option<ReaderCommand>; 2],
    bindings: std::collections::BTreeMap<ReaderCommand, String>,
    pub direct_x: bool,
    pub enhance_online: bool,
    pub enhance_offline: bool,
    pub model_variant: String,
    pub model_directory: String,
    pub model_scale: u8,
    pub bottom_menu: bool,
    pub invert_wheel: bool,
    pub side_buttons: bool,
    pub letter_turns: bool,
    pub auto_next: bool,
}

impl Default for ReaderOptions {
    fn default() -> Self {
        Self {
            flow: None,
            portrait: None,
            landscape: None,
            by_orientation: false,
            portrait_width: 100,
            landscape_width: 100,
            first_alone: false,
            auto_webtoon: false,
            turn_by: TurnBy::Image,
            auto_scroll: false,
            turn_by_itself: false,
            seconds: 5,
            space: 4,
            brightness: 100,
            tap_zone: 33,
            wheel: 100,
            preload_online: 1,
            preload_local: 3,
            immersive: true,
            show_position: false,
            keep_awake: false,
            limit: ImageLimit::default(),
            shape: ReaderShape::Window,
            separate_widths: true,
            global_width: 100,
            edge_width: 24,
            scroll_up: BarRule::Keep,
            scroll_down: BarRule::Keep,
            preset: TapPreset::Classic,
            grid: TapGrid::default(),
            page_animation: PageAnimation::Flip,
            double_zoom: true,
            drag_zoom: true,
            auto_enlarge: false,
            suppress_taps: true,
            online_screens: 2,
            local_screens: 4,
            side_actions: [Some(ReaderCommand::Previous), Some(ReaderCommand::Next)],
            bindings: Default::default(),
            direct_x: false,
            enhance_online: false,
            enhance_offline: false,
            model_variant: String::new(),
            model_directory: String::new(),
            model_scale: 0,
            bottom_menu: false,
            invert_wheel: false,
            side_buttons: true,
            letter_turns: false,
            auto_next: false,
        }
    }
}

impl ReaderOptions {
    pub fn preload(&self, offline: bool) -> usize {
        usize::from(if offline {
            self.preload_local.min(8)
        } else {
            self.preload_online.min(4)
        })
    }
    pub fn webtoon(&self, g: &Gallery) -> bool {
        self.auto_webtoon
            && g.tags.iter().any(|t| {
                matches!(t.kind.as_str(), "tag" | "other" | "misc")
                    && t.name.eq_ignore_ascii_case("webtoon")
            })
    }
    pub fn width(&self, portrait: bool) -> f32 {
        let percent = if !self.separate_widths {
            self.global_width
        } else if portrait {
            self.portrait_width
        } else {
            self.landscape_width
        };
        percent.clamp(40, 100) as f32 / 100.
    }
}

impl Library {
    pub fn reading_mode(&self, portrait: bool) -> ReadingMode {
        if self.reader.by_orientation
            && let Some(mode) = if portrait {
                self.reader.portrait
            } else {
                self.reader.landscape
            }
        {
            return mode;
        }
        self.reader
            .flow
            .unwrap_or_else(|| ReadingMode::paged(self.spread.two(portrait), self.rtl, self.fit))
    }
    pub fn select_mode(&mut self, mode: ReadingMode, portrait: bool) {
        if self.reader.by_orientation {
            if portrait {
                self.reader.portrait = Some(mode)
            } else {
                self.reader.landscape = Some(mode)
            }
        } else {
            self.reader.flow = mode.continuous().then_some(mode);
            self.rtl = mode.rtl();
            if !mode.continuous() {
                if mode.spread() != self.spread.two(portrait) {
                    self.spread = if mode.spread() {
                        SpreadChoice::Two
                    } else {
                        SpreadChoice::One
                    };
                }
                self.fit = mode.fit(self.fit)
            }
        }
    }
    pub fn adjacent_book(&self, g: &Gallery, delta: isize) -> Option<&Gallery> {
        let i = self.entries.iter().position(|item| item.url == g.url)?;
        let neighbor = |item: &&Gallery| {
            item.pages > 0 && (item.site == Site::Local) == (g.site == Site::Local)
        };
        match delta.cmp(&0) {
            std::cmp::Ordering::Less => self.entries[..i].iter().rev().find(neighbor),
            std::cmp::Ordering::Greater => self.entries[i + 1..].iter().find(neighbor),
            std::cmp::Ordering::Equal => None,
        }
    }
}

pub fn page_at(fraction: f32, total: usize, rtl: bool) -> usize {
    let x = fraction.clamp(0., 1.);
    let logical = if rtl { 1. - x } else { x };
    ((logical * total.saturating_sub(1) as f32).round() as usize)
        .saturating_add(1)
        .min(total)
}

pub fn page_size((w, h): (u32, u32), (width, height): (f32, f32), fit: ReaderFit) -> (f32, f32) {
    let (w, h) = (f64::from(w.max(1)), f64::from(h.max(1)));
    let (width, height) = (width.max(0.), height.max(0.));
    if fit == ReaderFit::Width || f64::from(width) * h <= f64::from(height) * w {
        (width, (f64::from(width) * h / w) as f32)
    } else {
        ((f64::from(height) * w / h) as f32, height)
    }
}

impl Gallery {
    pub fn restore_local_tags(&mut self, saved: &Self) {
        if self.site == saved.site && self.url == saved.url {
            self.tags.retain(|tag| tag.kind != "local");
            self.tags
                .extend(saved.tags.iter().filter(|tag| tag.kind == "local").cloned());
        }
    }
}
