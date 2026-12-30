use super::{Deserialize, PageAnimation, ReaderOptions, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReaderShape {
    Window,
    Portrait,
    Landscape,
}

impl ReaderShape {
    pub fn portrait(self, (width, height): (f32, f32)) -> bool {
        match self {
            Self::Window => height > width,
            Self::Portrait => true,
            Self::Landscape => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BarRule {
    Keep,
    Show,
    Hide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TapPreset {
    Classic,
    Vertical,
    Custom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TapAction {
    None,
    Previous,
    Next,
    Menu,
    Left,
    Right,
}

impl TapAction {
    pub const ALL: [Self; 6] = [
        Self::None,
        Self::Previous,
        Self::Next,
        Self::Menu,
        Self::Left,
        Self::Right,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Previous => "Previous",
            Self::Next => "Next",
            Self::Menu => "Menu",
            Self::Left => "Left",
            Self::Right => "Right",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct TapGrid {
    columns: [u8; 3],
    rows: [u8; 3],
    pub cells: [TapAction; 9],
}

impl Default for TapGrid {
    fn default() -> Self {
        Self {
            columns: [33, 34, 33],
            rows: [33, 34, 33],
            cells: std::array::from_fn(|i| {
                [TapAction::Left, TapAction::Menu, TapAction::Right][i % 3]
            }),
        }
    }
}

impl TapGrid {
    fn valid(parts: [u8; 3]) -> bool {
        !parts.contains(&0) && parts.into_iter().map(u16::from).sum::<u16>() == 100
    }
    pub fn resize(&mut self, columns: [u8; 3], rows: [u8; 3]) -> bool {
        if !Self::valid(columns) || !Self::valid(rows) {
            return false;
        }
        self.columns = columns;
        self.rows = rows;
        true
    }
    pub fn ratios(&self) -> ([u8; 3], [u8; 3]) {
        if Self::valid(self.columns) && Self::valid(self.rows) {
            (self.columns, self.rows)
        } else {
            ([33, 34, 33], [33, 34, 33])
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ReaderCommand {
    Previous,
    Next,
    Left,
    Right,
    PreviousBook,
    NextBook,
    Reverse,
    Spread,
    Fit,
    Jump,
    Strip,
    Options,
    Tools,
    Controls,
    Play,
    Retry,
    ZoomIn,
    ZoomOut,
    ResetZoom,
    Sharpen,
}

impl ReaderCommand {
    pub const ALL: [(Self, &'static str, &'static str); 20] = [
        (Self::Previous, "Previous page", ""),
        (Self::Next, "Next page", ""),
        (Self::Left, "Turn left", ""),
        (Self::Right, "Turn right", ""),
        (Self::PreviousBook, "Previous book", "["),
        (Self::NextBook, "Next book", "]"),
        (Self::Reverse, "Change direction", "r"),
        (Self::Spread, "Two pages", "s"),
        (Self::Fit, "Change fit", "f"),
        (Self::Jump, "Go to page", "g"),
        (Self::Strip, "All pages", "t"),
        (Self::Options, "Reading options", "m"),
        (Self::Tools, "This page", "o"),
        (Self::Controls, "Hide controls", "i"),
        (Self::Play, "Turn by itself", "p"),
        (Self::Retry, "Load this page again", "u"),
        (Self::ZoomIn, "Zoom in", "="),
        (Self::ZoomOut, "Zoom out", "-"),
        (Self::ResetZoom, "Reset zoom", "0"),
        (Self::Sharpen, "Make this picture sharper", "e"),
    ];
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(from = "SavedLimit")]
pub struct ImageLimit {
    pub max_kib: u32,
}

#[derive(Deserialize)]
struct SavedLimit {
    max_kib: Option<u32>,
    max_mib: Option<u8>,
}

impl From<SavedLimit> for ImageLimit {
    fn from(limit: SavedLimit) -> Self {
        Self {
            max_kib: limit
                .max_kib
                .unwrap_or_else(|| u32::from(limit.max_mib.unwrap_or_default()) * 1024),
        }
    }
}
impl ImageLimit {
    pub fn exceeded(self, bytes: usize) -> bool {
        self.max_kib != 0 && bytes > (self.max_kib as usize).saturating_mul(1024)
    }
}

impl ReaderOptions {
    pub fn zones(&self) -> ([u8; 3], [u8; 3], [TapAction; 9]) {
        let edge = self.tap_zone.min(45);
        let parts = [edge, 100 - edge * 2, edge];
        match self.preset {
            TapPreset::Classic => (parts, [33, 34, 33], TapGrid::default().cells),
            TapPreset::Vertical => (
                [33, 34, 33],
                parts,
                std::array::from_fn(|i| {
                    [TapAction::Previous, TapAction::Menu, TapAction::Next][i / 3]
                }),
            ),
            TapPreset::Custom => {
                let (cols, rows) = self.grid.ratios();
                (cols, rows, self.grid.cells)
            }
        }
    }
    pub fn tap(&self, x: f32, y: f32) -> TapAction {
        if !(0.0..=1.).contains(&x) || !(0.0..=1.).contains(&y) {
            return TapAction::None;
        }
        let (columns, rows, cells) = self.zones();
        let index = |v: f32, axis: [u8; 3]| {
            if v < f32::from(axis[0]) / 100. {
                0
            } else if axis[2] == 0 || v < f32::from(axis[0] + axis[1]) / 100. {
                1
            } else {
                2
            }
        };
        cells[index(y, rows) * 3 + index(x, columns)]
    }
    pub fn binding(&self, action: ReaderCommand) -> &str {
        self.bindings.get(&action).map_or_else(
            || {
                ReaderCommand::ALL
                    .iter()
                    .find(|(cmd, _, _)| *cmd == action)
                    .map_or("", |(_, _, key)| *key)
            },
            String::as_str,
        )
    }
    pub fn command(&self, key: &str) -> Option<ReaderCommand> {
        if key.is_empty() {
            return None;
        }
        if self.letter_turns {
            match key {
                "a" => return Some(ReaderCommand::Left),
                "d" => return Some(ReaderCommand::Right),
                _ => (),
            }
        }
        let key = if key == "+" { "=" } else { key };
        ReaderCommand::ALL
            .into_iter()
            .find_map(|(action, _, _)| (self.binding(action) == key).then_some(action))
    }
    pub fn bind(&mut self, action: ReaderCommand, key: &str) -> Result<(), &'static str> {
        let key = if key == "+" { "=" } else { key };
        if !(key.len() == 1
            && key.as_bytes()[0].is_ascii_graphic()
            && !key.as_bytes()[0].is_ascii_uppercase())
            && !matches!(
                key,
                "f1" | "f2" | "f3" | "f4" | "f5" | "f6" | "f7" | "f8" | "f9" | "f10" | "f12"
            )
        {
            return Err(
                "Fixed or unsupported key. Use a letter, digit, symbol or function key except F11.",
            );
        }
        if (self.letter_turns && matches!(key, "a" | "d"))
            || self.command(key).is_some_and(|other| other != action)
        {
            return Err("That key is already assigned. Clear it first.");
        }
        self.bindings.insert(action, key.to_owned());
        Ok(())
    }
    pub fn bind_side(&mut self, index: usize, action: ReaderCommand) -> Result<(), &'static str> {
        if index >= self.side_actions.len() {
            return Err("Use mouse button 4 or 5.");
        }
        if self.side_actions[1 - index] == Some(action) {
            return Err("This action uses the other mouse button. Clear it first.");
        }
        if self.side_actions[index].is_some_and(|old| old != action) {
            return Err("This mouse button is assigned. Clear its shortcut first.");
        }
        self.side_actions[index] = Some(action);
        self.side_buttons = true;
        Ok(())
    }
    pub fn clear_binding(&mut self, action: ReaderCommand) {
        self.bindings.insert(action, String::new());
    }
    pub fn reset_bindings(&mut self) {
        self.bindings.clear();
        self.side_actions = Self::default().side_actions;
        self.side_buttons = true;
        self.letter_turns = false;
    }
    pub fn wheel_scale(&self) -> f32 {
        f32::from(self.wheel.clamp(25, 200)) / 100.
    }
    pub fn bar_visibility(&self, delta: f32) -> Option<bool> {
        let rule = if delta > 0. {
            self.scroll_down
        } else if delta < 0. {
            self.scroll_up
        } else {
            BarRule::Keep
        };
        match rule {
            BarRule::Keep => None,
            BarRule::Show => Some(true),
            BarRule::Hide => Some(false),
        }
    }
    /// The turn to show. Reduced motion turns every page at once.
    pub fn turn_animation(&self, motion: bool) -> PageAnimation {
        if motion {
            self.page_animation
        } else {
            PageAnimation::Off
        }
    }
    pub fn scaled_size(&self, source: (u32, u32), fitted: (f32, f32)) -> (f32, f32) {
        if !self.auto_enlarge && fitted.0 > source.0 as f32 {
            (source.0 as f32, source.1 as f32)
        } else {
            fitted
        }
    }
    pub fn can_preload(&self, offline: bool, queued: usize, distance: f32, height: f32) -> bool {
        let screens = if offline {
            self.local_screens
        } else {
            self.online_screens
        };
        queued < self.preload(offline) && distance < f32::from(screens.min(16)) * height
    }
}

pub fn page_stops(page: usize, total: usize) -> Vec<usize> {
    let start = page.saturating_sub(4).min(total.saturating_sub(8)).max(1);
    (start..=start.saturating_add(8).min(total)).collect()
}

pub fn strip_pages(page: usize, total: usize, count: usize) -> std::ops::RangeInclusive<usize> {
    let count = count.clamp(1, total.max(1));
    let start = page
        .saturating_sub((count / 2).saturating_sub(1))
        .clamp(1, total.max(1) + 1 - count);
    start..=(start + count - 1).min(total)
}

pub fn read_number(text: &str, total: usize) -> Option<usize> {
    let digits = text.trim();
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|p| (1..=total).contains(p))
}
