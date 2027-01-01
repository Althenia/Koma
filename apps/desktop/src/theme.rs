macro_rules! palette {
    ($($field:ident: $key:literal, $light:literal, $dark:literal;)*) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub struct Theme { $(pub $field:u32,)* }
        impl Theme {
            pub const fn for_mode(dark:bool)->Self {
                if dark { Self { $($field:$dark,)* } } else { Self { $($field:$light,)* } }
            }
            pub fn colors(self)->Vec<(&'static str,u32)> {
                vec![$(($key,self.$field)),*]
            }
        }
    };
}

palette! {
    ground: "ground", 0xf9f5eb, 0x101717;
    raised: "raised", 0xfffcf4, 0x1b2525;
    hover: "hover", 0xeeeadf, 0x243232;
    selected: "selected", 0xdfece2, 0x2e4240;
    recess: "recess", 0xf2ede2, 0x0a1010;
    rule: "rule", 0xd4cebf, 0x384745;
    edge: "edge", 0x65746e, 0x93a59f;
    ink: "ink", 0x202b28, 0xfff9ee;
    second: "second", 0x455652, 0xc5ceca;
    third: "third", 0x586862, 0xa2b3ae;
    accent: "accent", 0x095b49, 0x8ae6c6;
    on_accent: "on-accent", 0xffffff, 0x0c251d;
    violet: "violet", 0x5d4384, 0xcdb5f4;
    teal: "teal", 0x1f6059, 0x8adad0;
    blue: "blue", 0x2b5a84, 0x9cc5e8;
    amber: "amber", 0x88551c, 0xffd397;
    coral: "coral", 0x943700, 0xffaf9d;
    reader: "reader", 0x090e0e, 0x090e0e;
}

#[cfg(not(target_os = "macos"))]
pub const PIXEL: &str = "Geist Pixel Square";
#[cfg(target_os = "macos")]
pub const PIXEL: &str = "Geist Pixel";
pub const BODY: &str = "Geist";
// DirectWrite includes the optical size in the bundled face's family name.
#[cfg(windows)]
pub const DISPLAY: &str = "Fraunces 9pt";
#[cfg(not(windows))]
pub const DISPLAY: &str = "Fraunces";
pub const GUTTER: f32 = 8.;
pub const MIN_WIDTH: f32 = 640.;
pub const MIN_HEIGHT: f32 = 360.;
pub const ENTER_MS: u64 = 140;
pub const EXIT_MS: u64 = 100;
pub const COVER_MS: u64 = 220;

#[cfg(any(windows, target_os = "macos"))]
pub fn bundled_fonts() -> Vec<std::borrow::Cow<'static, [u8]>> {
    use std::borrow::Cow;
    vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/Fraunces.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/GeistPixelSquare.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/NotoSansCJKsc-Regular.otf")),
    ]
}

#[cfg(any(windows, target_os = "macos"))]
pub fn reading_font(family: &'static str) -> gpui::Font {
    let mut font = gpui::font(family);
    #[cfg(windows)]
    let fallbacks = [
        "Yu Gothic UI",
        "Microsoft YaHei UI",
        "Malgun Gothic",
        "Noto Sans CJK SC",
        "Segoe UI Emoji",
        "Segoe UI",
    ];
    #[cfg(target_os = "macos")]
    let fallbacks = [
        "Hiragino Sans",
        "PingFang SC",
        "Apple SD Gothic Neo",
        "Noto Sans CJK SC",
        "Apple Color Emoji",
        ".AppleSystemUIFont",
    ];
    font.fallbacks = Some(gpui::FontFallbacks::from_fonts(
        fallbacks.map(str::to_owned).to_vec(),
    ));
    font
}

/// The pixel face has no Cyrillic, and the system would draw it in a full-width
/// Japanese face. A fallback cannot name Geist: only installed fonts are looked up.
#[cfg(any(windows, target_os = "macos"))]
pub fn heading_font(text: &str) -> gpui::Font {
    let cyrillic = text.chars().any(|c| matches!(c, '\u{400}'..='\u{52f}'));
    reading_font(if cyrillic { BODY } else { PIXEL })
}

pub fn columns(width: f32, cover: f32) -> usize {
    ((width + GUTTER) / (cover + GUTTER)).floor().max(1.) as usize
}

pub fn placement(
    position: Option<(i32, i32)>,
    requested: (u32, u32),
    area: (i32, i32, u32, u32),
) -> (i32, i32, u32, u32) {
    let (left, top, width, height) = area;
    let w = requested.0.max(MIN_WIDTH as u32).min(width);
    let h = requested.1.max(MIN_HEIGHT as u32).min(height);
    let right = left.saturating_add_unsigned(width - w);
    let bottom = top.saturating_add_unsigned(height - h);
    let (x, y) = position.unwrap_or((left.midpoint(right), top.midpoint(bottom)));
    (x.clamp(left, right), y.clamp(top, bottom), w, h)
}

pub const fn accents(dark: bool) -> [(&'static str, Option<u32>); 5] {
    if dark {
        [
            ("Mint", None),
            ("Sky", Some(0x7bdaf2)),
            ("Iris", Some(0xbca7ff)),
            ("Rose", Some(0xff93b1)),
            ("Amber", Some(0xffbd74)),
        ]
    } else {
        [
            ("Mint", None),
            ("Sky", Some(0x0a5872)),
            ("Iris", Some(0x5a3fae)),
            ("Rose", Some(0x9c1f48)),
            ("Amber", Some(0x7d4700)),
        ]
    }
}

pub fn tag_color(kind: &str, t: Theme) -> u32 {
    match kind {
        "artist" | "group" | "cosplayer" | "uploader" | "local" => t.teal,
        "parody" | "character" => t.violet,
        "female" => t.coral,
        _ => t.blue,
    }
}

pub fn screentone(width: f32, height: f32, (angle, stop): (f32, f32)) -> Vec<(f32, f32, f32)> {
    let (sin, cos) = angle.to_radians().sin_cos();
    let length = ((width * sin).abs() + (height * cos).abs()).max(1.);
    let mut dots = vec![];
    let mut line = 0;
    while line as f32 * 8. < height + 4. {
        let y = line as f32 * 8.;
        let mut x = (line % 2) as f32 * 8.;
        while x < width + 4. {
            let along = ((x - width / 2.) * sin - (y - height / 2.) * cos) / length + 0.5;
            let faded = (along / stop).max(0.);
            if faded < 1. {
                dots.push((x, y, faded));
            }
            x += 16.;
        }
        line += 1;
    }
    dots
}

fn luminance(rgb: u32) -> f64 {
    let linear = |shift: u32| {
        let value = f64::from((rgb >> shift) & 255) / 255.;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0)
}

fn contrast(a: u32, b: u32) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

pub fn mix(from: u32, to: u32, amount: f32) -> u32 {
    let channel = |shift: u32| {
        let (a, b) = ((from >> shift) & 255, (to >> shift) & 255);
        let value = a as f32 + (b as f32 - a as f32) * amount.clamp(0., 1.);
        (value.round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

impl Theme {
    pub fn is_dark(self) -> bool {
        self.ground < 0x808080
    }

    pub fn control(self) -> u32 {
        if self.is_dark() { self.hover } else { 0xdce5dd }
    }

    pub fn control_on(self) -> u32 {
        if self.is_dark() {
            self.selected
        } else {
            self.raised
        }
    }

    pub fn switch_off(self) -> u32 {
        if self.is_dark() {
            self.selected
        } else {
            0x84958c
        }
    }

    pub fn knob_off(self) -> u32 {
        if self.is_dark() {
            self.second
        } else {
            self.raised
        }
    }

    pub fn accent(dark: bool, choice: Option<u32>) -> Self {
        let mut theme = Self::for_mode(dark);
        let Some(color) = choice.filter(|c| *c <= 0xffffff) else {
            return theme;
        };
        let end = if dark { 0xffffff } else { 0 };
        let readable = |rgb: u32| {
            [theme.ground, theme.raised, theme.selected, theme.on_accent]
                .iter()
                .all(|surface| contrast(rgb, *surface) >= 4.5)
        };
        theme.accent = (0..=32)
            .map(|step| mix(color, end, step as f32 / 32.))
            .find(|rgb| readable(*rgb))
            .unwrap_or(end);
        theme
    }
}
