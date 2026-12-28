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
    stage: "stage", 0xf8f9ff, 0x141a23;
    surface: "surface", 0xeff4ff, 0x0b0e13;
    surface_1: "surface-1", 0xeff4ff, 0x18202b;
    surface_2: "surface-2", 0xe5eeff, 0x1f2833;
    ink: "ink", 0x0b1c30, 0xdce6f8;
    muted: "muted", 0x48586e, 0xa8b4c8;
    rule: "rule", 0x647387, 0x728198;
    selection: "selection", 0xd6e5fb, 0x1b2a3d;
    focus: "focus", 0x2a67b3, 0x62a2e7;
    info: "info", 0x235797, 0x62a2e7;
    primary: "primary", 0x006948, 0x6bdba8;
    primary_hover: "primary-hover", 0x00583c, 0x8cebc1;
    on_primary: "on-primary", 0xffffff, 0x0b0e13;
    attention: "attention", 0x6e5225, 0xf0be62;
    attention_subtle: "attention-subtle", 0xfef3e7, 0x1c0e00;
    danger: "danger", 0x9c3039, 0xef7d84;
    danger_subtle: "danger-subtle", 0xfff2f0, 0x280207;
    field: "field", 0xffffff, 0x0b0e13;
    reader: "reader", 0x0b0e13, 0x0b0e13;
}

#[cfg(not(target_os = "macos"))]
pub const PIXEL: &str = "Geist Pixel Square";
#[cfg(target_os = "macos")]
pub const PIXEL: &str = "Geist Pixel";
pub const BODY: &str = "Geist";
pub const RAIL: f32 = 192.;
pub const SPINE: f32 = 56.;
pub const GUTTER: f32 = 20.;
pub const BREAKPOINT: f32 = 960.;
pub const WIDE: f32 = 1280.;
pub const MIN_WIDTH: f32 = 640.;
pub const MIN_HEIGHT: f32 = 360.;
pub const ENTER_MS: u64 = 140;
pub const EXIT_MS: u64 = 100;
pub const COVER_MS: u64 = 220;

#[cfg(any(windows, target_os = "macos"))]
pub fn bundled_fonts() -> Vec<std::borrow::Cow<'static, [u8]>> {
    use std::borrow::Cow;
    vec![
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

impl Theme {
    pub fn accent(dark: bool, choice: Option<u32>) -> Self {
        let mut theme = Self::for_mode(dark);
        let Some(color) = choice.filter(|c| *c <= 0xffffff) else {
            return theme;
        };
        let toward = if dark { 255 } else { 0 };
        let tint = |step: u32| {
            let channel =
                |shift: u32| (((color >> shift) & 255) * (32 - step) + toward * step) / 32;
            channel(16) << 16 | channel(8) << 8 | channel(0)
        };
        let distinct = |rgb: u32| {
            let linear = |shift: u32| {
                let value = f64::from((rgb >> shift) & 255) / 255.;
                if value <= 0.04045 {
                    value / 12.92
                } else {
                    ((value + 0.055) / 1.055).powf(2.4)
                }
            };
            let y = 0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0);
            if dark { y >= 0.30 } else { y <= 0.13 }
        };
        let step = (0..=32).find(|n| distinct(tint(*n))).unwrap_or(32);
        theme.primary = tint(step);
        theme.primary_hover = tint((step + 5).min(32));
        if theme.primary_hover == theme.primary {
            theme.primary_hover = if dark { 0xd6e5fb } else { 0x233446 };
        }
        theme
    }
}
