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
    stage: "stage", 0xf7f4ee, 0x110f0d;
    surface: "surface", 0xefeae0, 0x1a1714;
    surface_1: "surface-1", 0xfbf9f5, 0x221e1a;
    surface_2: "surface-2", 0xe6e0d4, 0x2b2621;
    ink: "ink", 0x1c1815, 0xf5f0e6;
    muted: "muted", 0x564e44, 0xb5aa9b;
    rule: "rule", 0x7d7265, 0x6b6054;
    selection: "selection", 0xf0ddd7, 0x352520;
    focus: "focus", 0xb23624, 0xf08572;
    info: "info", 0x1f558a, 0x8ec5f0;
    primary: "primary", 0xb23624, 0xe86b56;
    primary_hover: "primary-hover", 0x932a1b, 0xf48c7a;
    on_primary: "on-primary", 0xffffff, 0x110f0d;
    attention: "attention", 0x7a510c, 0xe8ba66;
    attention_subtle: "attention-subtle", 0xfdf3e1, 0x241908;
    danger: "danger", 0xa3262e, 0xf28585;
    danger_subtle: "danger-subtle", 0xfdeced, 0x2b1111;
    field: "field", 0xffffff, 0x151311;
    reader: "reader", 0x0c0b0a, 0x0c0b0a;
}

#[cfg(not(target_os = "macos"))]
pub const PIXEL: &str = "Geist Pixel Square";
#[cfg(target_os = "macos")]
pub const PIXEL: &str = "Geist Pixel";
pub const BODY: &str = "Geist";
pub const RAIL: f32 = 208.;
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
    pub fn is_dark(self) -> bool {
        self.stage < 0x808080
    }

    pub fn tag_colors(self, kind: &str) -> (u32, u32, u32) {
        if self.is_dark() {
            match kind {
                "artist" => (0xf29680, 0x2d1d19, 0x5c372d),
                "group" => (0xebb273, 0x2c2116, 0x59422a),
                "parody" => (0xd0a3f0, 0x261d2e, 0x4d385e),
                "character" => (0x7bd1b5, 0x182923, 0x2e5246),
                "female" => (0xf092a0, 0x2e1b1f, 0x5c343d),
                "male" => (0x8cb3f0, 0x192230, 0x324561),
                "mixed" => (0xc5a8eb, 0x241d2e, 0x48385c),
                "language" => (0x8cc4f0, 0x182530, 0x304a61),
                "category" => (0xe8bd6b, 0x2b2314, 0x574626),
                "cosplayer" => (0xf0a3c2, 0x2e1c24, 0x5c3647),
                "location" => (0x98d188, 0x1c2919, 0x385231),
                "reclass" => (0xe3c36e, 0x2b2515, 0x544828),
                "uploader" => (0x78d1cd, 0x172928, 0x2c5250),
                "temp" => (0xbdb4a8, 0x24211d, 0x47413a),
                _ => (0xb5bcc7, 0x212326, 0x42464d),
            }
        } else {
            match kind {
                "artist" => (0x9e321e, 0xfbeae6, 0xe3b8ae),
                "group" => (0x874e0e, 0xfaf0e1, 0xdec49e),
                "parody" => (0x6b2f94, 0xf4ebfa, 0xd0b4e3),
                "character" => (0x176951, 0xe6f5ef, 0xa8d6c5),
                "female" => (0x9e2840, 0xfcebf0, 0xe3b2be),
                "male" => (0x1f4f96, 0xe8f0fc, 0xb0c8eb),
                "mixed" => (0x5c338f, 0xf1ebfa, 0xcab8e3),
                "language" => (0x195585, 0xe6f2fa, 0xa8cbe3),
                "category" => (0x7d510c, 0xfaf2e1, 0xdec89c),
                "cosplayer" => (0x992957, 0xfcebf3, 0xe3b2c8),
                "location" => (0x2d6921, 0xebf5e9, 0xb6d6ae),
                "reclass" => (0x75550a, 0xfaf3df, 0xdcca99),
                "uploader" => (0x146662, 0xe6f5f4, 0xa6d4d1),
                "temp" => (0x574f45, 0xf2eee9, 0xcfc7bd),
                _ => (0x454c57, 0xedeff2, 0xc4c9d1),
            }
        }
    }

    pub fn category_color(self, bit: u16) -> u32 {
        if self.is_dark() {
            match bit {
                2 => 0xe86b56,
                4 => 0xe8a856,
                8 => 0xe3c36e,
                16 => 0x6bc5a8,
                512 => 0x98d188,
                256 => 0x8cc4f0,
                32 => 0x8cb3f0,
                64 => 0xd0a3f0,
                128 => 0xf092a0,
                _ => 0xb5aa9b,
            }
        } else {
            match bit {
                2 => 0xb23624,
                4 => 0x9c5a12,
                8 => 0x8c6811,
                16 => 0x1c7559,
                512 => 0x2f7024,
                256 => 0x1f5c8f,
                32 => 0x275091,
                64 => 0x6b2f94,
                128 => 0x9e2840,
                _ => 0x564e44,
            }
        }
    }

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
            if dark { y >= 0.34 } else { y <= 0.11 }
        };
        let step = (0..=32).find(|n| distinct(tint(*n))).unwrap_or(32);
        theme.primary = tint(step);
        theme.primary_hover = tint((step + 5).min(32));
        if theme.primary_hover == theme.primary {
            theme.primary_hover = if dark { 0xf5f0e6 } else { 0x1c1815 };
        }
        theme
    }
}
