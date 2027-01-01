use koma_domain::Site;
use std::borrow::Cow;

pub const BAR: f32 = 68.;
pub const NARROW: f32 = 1000.;
pub const SNUG: f32 = 1180.;
pub const TIGHT: f32 = 760.;
pub const TABS: usize = 12;
/// Tabs in keyboard order, 1 through 9 followed by 0.
pub const KEYS: [usize; 10] = [0, 1, 8, 2, 3, 4, 6, 5, 7, 11];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Place {
    Home,
    ExHentai,
    Nhentai,
    Library,
    Downloads,
    Ai,
    Settings,
}

impl Place {
    pub const ALL: [Self; 7] = [
        Self::Home,
        Self::ExHentai,
        Self::Nhentai,
        Self::Library,
        Self::Downloads,
        Self::Ai,
        Self::Settings,
    ];

    pub fn of(tab: usize) -> Self {
        match tab {
            1 => Self::ExHentai,
            2 | 4 | 5 | 6 | 9 | 10 => Self::Library,
            3 => Self::Downloads,
            7 => Self::Settings,
            8 => Self::Nhentai,
            11 => Self::Ai,
            _ => Self::Home,
        }
    }

    pub fn tab(self) -> usize {
        match self {
            Self::Home => 0,
            Self::ExHentai => 1,
            Self::Nhentai => 8,
            Self::Library => 2,
            Self::Downloads => 3,
            Self::Ai => 11,
            Self::Settings => 7,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::ExHentai => "ExHentai",
            Self::Nhentai => "nhentai",
            Self::Library => "Library",
            Self::Downloads => "Downloads",
            Self::Ai => "AI",
            Self::Settings => "Settings",
        }
    }

    pub fn site(self) -> Option<Site> {
        match self {
            Self::ExHentai => Some(Site::Ex),
            Self::Nhentai => Some(Site::Nh),
            _ => None,
        }
    }

    pub fn search_hint(self) -> &'static str {
        match self {
            Self::Home | Self::Ai | Self::ExHentai | Self::Nhentai => "Title, artist or tag",
            Self::Library => "Search your library",
            Self::Downloads => "Search downloads",
            Self::Settings => "Search settings",
        }
    }
}

pub fn menu_order(saved: &[usize]) -> Vec<Place> {
    // Keyboard slots and previously customized orders are independent of the default bar.
    if saved.is_empty() {
        use Place::*;
        return vec![Home, ExHentai, Nhentai, Library, Ai, Downloads];
    }
    let mut places: Vec<Place> = vec![];
    for place in saved
        .iter()
        .filter(|tab| **tab < TABS)
        .map(|t| Place::of(*t))
    {
        if place != Place::Settings && !places.contains(&place) {
            places.push(place);
        }
    }
    for (index, place) in Place::ALL.iter().enumerate() {
        if *place == Place::Settings || places.contains(place) {
            continue;
        }
        let after = Place::ALL[..index]
            .iter()
            .rev()
            .find_map(|before| places.iter().position(|p| p == before));
        places.insert(after.map_or(0, |at| at + 1), *place);
    }
    places
}

pub fn key_of(tab: usize) -> Option<usize> {
    KEYS.iter().position(|t| *t == tab).map(|i| (i + 1) % 10)
}

pub fn start_tab(saved: usize) -> usize {
    if saved < TABS { saved } else { 0 }
}

pub fn shortcuts(text: &str, apple: bool) -> Cow<'_, str> {
    const APPLE: [(&str, &str); 8] = [
        ("Ctrl+Shift+L", "⌃⌘L"),
        ("Ctrl+Shift+", "⇧⌘"),
        ("Ctrl+", "⌘"),
        ("Alt+Left", "⌥←"),
        ("Alt+Right", "⌥→"),
        ("Alt+", "⌥"),
        ("Shift+", "⇧"),
        ("F11", "⌃⌘F"),
    ];
    if !apple || !APPLE.iter().any(|(key, _)| text.contains(key)) {
        return Cow::Borrowed(text);
    }
    let shown = APPLE.iter().fold(text.to_owned(), |label, (key, sign)| {
        label.replace(key, sign)
    });
    Cow::Owned(shown)
}

pub fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut shown = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            shown.push(',');
        }
        shown.push(digit);
    }
    shown
}

pub fn page_numbers(page: u32, last: u32) -> Vec<Option<u32>> {
    let last = last.max(1);
    let page = page.clamp(1, last);
    if last <= 7 {
        return (1..=last).map(Some).collect();
    }
    let mut numbers = vec![];
    if page < 5 {
        numbers.extend((1..=5).map(Some));
        numbers.extend([None, Some(last)]);
    } else if page > last - 4 {
        numbers.extend([Some(1), None]);
        numbers.extend((last - 4..=last).map(Some));
    } else {
        numbers.extend([Some(1), None]);
        numbers.extend((page - 1..=page + 1).map(Some));
        numbers.extend([None, Some(last)]);
    }
    numbers
}

pub fn range_end(text: &str) -> usize {
    let mut runs = 0;
    let mut inside = false;
    let mut end = 0;
    let mut letters = text.char_indices().peekable();
    while let Some((at, letter)) = letters.next() {
        let joins = inside
            && matches!(letter, ',' | '.')
            && letters.peek().is_some_and(|(_, c)| c.is_ascii_digit());
        if letter.is_ascii_digit() || joins {
            if !inside {
                runs += 1;
                inside = true;
            }
            if runs == 2 {
                end = at + letter.len_utf8();
            }
        } else {
            inside = false;
        }
    }
    if runs > 2 { end } else { 0 }
}

pub fn cells(done: usize, total: usize) -> (usize, usize) {
    const MOST: usize = 120;
    let shown = total.min(MOST);
    if done >= total {
        return (shown, shown);
    }
    let filled = done * shown / total;
    (filled.max(usize::from(done > 0)), shown)
}

pub fn progress(jobs: impl IntoIterator<Item = (usize, usize)>) -> Option<(usize, usize)> {
    let (mut count, mut done, mut total) = (0, 0, 0);
    for (part, whole) in jobs {
        count += 1;
        done += part.min(whole);
        total += whole;
    }
    let percent = (done * 100 + total / 2)
        .checked_div(total)
        .map_or(0, |value| if done < total { value.min(99) } else { 100 });
    (count > 0).then_some((count, percent))
}

pub fn dropped(folders: usize, files: usize) -> &'static str {
    match (folders, files) {
        (1, 0) => "Drop to import 1 folder",
        (_, 0) => "Drop to import {n} folders",
        (0, 1) => "Drop to import 1 file",
        (0, _) => "Drop to import {n} files",
        _ => "Drop to import {n} folders and files",
    }
}

pub fn choose(current: Option<usize>, count: usize, key: &str) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match (key, current) {
        ("down", Some(index)) if index < last => index + 1,
        ("up", Some(index)) if index > 0 => index - 1,
        ("down" | "home", _) => 0,
        ("up" | "end", _) => last,
        _ => return current,
    })
}
