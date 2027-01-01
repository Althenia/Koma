use koma_desktop::theme::{Theme, accents, columns, mix, screentone, tag_color};

fn luminance(v: u32) -> f64 {
    let c = |shift: u32| {
        let value = ((v >> shift) & 255) as f64 / 255.;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * c(16) + 0.7152 * c(8) + 0.0722 * c(0)
}

fn contrast(a: u32, b: u32) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

#[test]
fn both_themes_carry_the_approved_colors() {
    let dark = [
        0x101717, 0x1b2525, 0x243232, 0x2e4240, 0x0a1010, 0x384745, 0x93a59f, 0xfff9ee, 0xc5ceca,
        0xa2b3ae, 0x8ae6c6, 0x0c251d, 0xcdb5f4, 0x8adad0, 0x9cc5e8, 0xffd397, 0xffaf9d, 0x090e0e,
    ];
    let light = [
        0xf9f5eb, 0xfffcf4, 0xeeeadf, 0xdfece2, 0xf2ede2, 0xd4cebf, 0x65746e, 0x202b28, 0x455652,
        0x586862, 0x095b49, 0xffffff, 0x5d4384, 0x1f6059, 0x2b5a84, 0x88551c, 0x943700, 0x090e0e,
    ];
    for (mode, expected) in [(true, dark), (false, light)] {
        let shown: Vec<_> = Theme::for_mode(mode)
            .colors()
            .into_iter()
            .map(|(_, color)| color)
            .collect();
        assert_eq!(shown, expected);
        assert_eq!(Theme::for_mode(mode).is_dark(), mode);
    }
}

#[test]
fn text_tags_and_focus_are_legible_on_every_surface() {
    for dark in [false, true] {
        let t = Theme::for_mode(dark);
        for surface in [t.ground, t.raised, t.hover, t.selected, t.recess] {
            for text in [
                t.ink, t.second, t.third, t.accent, t.violet, t.teal, t.blue, t.amber, t.coral,
            ] {
                assert!(contrast(text, surface) >= 4.5, "{text:06x} {surface:06x}");
            }
            assert!(contrast(t.edge, surface) >= 3.);
        }
        assert!(contrast(t.on_accent, t.accent) >= 4.5);
        assert!(contrast(t.ink, t.control()) >= 4.5);
        assert!(contrast(t.second, t.control()) >= 4.5);
    }
}

#[test]
fn only_add_a_column_when_its_cover_and_gutter_fit() {
    assert_eq!(columns(0., 152.), 1);
    for n in 2..=10 {
        let boundary = n as f32 * 160. - 8.;
        assert_eq!(columns(boundary - 1., 152.), n - 1);
        assert_eq!(columns(boundary, 152.), n);
        assert_eq!(columns(boundary + 1., 152.), n);
    }
}

#[test]
fn five_accents_stay_as_chosen_and_any_saved_color_stays_readable() {
    for dark in [false, true] {
        let base = Theme::for_mode(dark);
        assert_eq!(
            accents(dark).map(|(name, _)| name),
            ["Mint", "Sky", "Iris", "Rose", "Amber"]
        );
        for (_, choice) in accents(dark) {
            let shown = Theme::accent(dark, choice);
            assert_eq!(shown.accent, choice.unwrap_or(base.accent));
        }
        assert_eq!(Theme::accent(dark, Some(u32::MAX)), base);
        for color in [
            0x000000, 0x23455a, 0x006948, 0x6bdba8, 0xff15cc, 0x2288ff, 0xffffff,
        ] {
            let t = Theme::accent(dark, Some(color));
            for surface in [t.on_accent, t.ground, t.raised, t.selected] {
                assert!(contrast(t.accent, surface) >= 4.5, "{color:06x}");
            }
            assert_eq!(
                Theme {
                    accent: base.accent,
                    ..t
                },
                base
            );
        }
    }
}

#[test]
fn tags_are_colored_by_what_they_name() {
    let t = Theme::for_mode(true);
    for (kind, color) in [
        ("artist", t.teal),
        ("group", t.teal),
        ("parody", t.violet),
        ("character", t.violet),
        ("female", t.coral),
        ("male", t.blue),
        ("other", t.blue),
        ("language", t.blue),
        ("anything else", t.blue),
    ] {
        assert_eq!(tag_color(kind, t), color, "{kind}");
    }
}

#[test]
fn the_screentone_fades_out_along_its_angle() {
    let down = screentone(160., 100., (180., 0.5));
    assert!(
        down.iter()
            .any(|(x, y, faded)| (*x, *y) == (0., 0.) && *faded < 0.001)
    );
    assert!(down.iter().all(|(_, y, _)| *y < 50.));
    let right = screentone(160., 100., (90., 0.5));
    assert!(right.iter().all(|(x, ..)| *x < 80.));
    assert!(right.iter().any(|(_, y, _)| *y > 90.));
    assert!(screentone(0., 0., (180., 0.64)).len() <= 1);
    assert_eq!(mix(0x2d2e3b, 0x181922, 0.), 0x2d2e3b);
    assert_eq!(mix(0x2d2e3b, 0x181922, 1.), 0x181922);
}

#[cfg(any(windows, target_os = "macos"))]
fn text_system() -> anyhow::Result<std::sync::Arc<dyn gpui::PlatformTextSystem>> {
    #[cfg(windows)]
    let text = {
        use gpui::Platform;
        gpui_platform_windows::WindowsPlatform::new(false)?.text_system()
    };
    #[cfg(target_os = "macos")]
    let text: std::sync::Arc<dyn gpui::PlatformTextSystem> =
        std::sync::Arc::new(gpui_platform_apple::AppleTextSystem::new());
    text.add_fonts(koma_desktop::theme::bundled_fonts())?;
    Ok(text)
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn the_russian_menu_is_as_wide_as_its_letters_in_geist() -> anyhow::Result<()> {
    use gpui::{Font, FontRun, font, px};
    use koma_desktop::{
        locale::Locale,
        theme::{BODY, PIXEL, heading_font},
    };
    let text = text_system()?;
    let width = |word: &str, face: &Font| -> anyhow::Result<f32> {
        let run = FontRun {
            len: word.len(),
            font_id: text.font_id(face)?,
        };
        Ok(f32::from(text.layout_line(word, px(18.), &[run]).width))
    };
    for name in ["Home", "Library", "Downloads", "AI", "Settings"] {
        let word = Locale::from_code("ru").text(name).unwrap();
        let (menu, letters) = (width(word, &heading_font(word))?, width(word, &font(BODY))?);
        assert!(
            menu <= letters + 0.5,
            "{word} takes {menu} px, its letters {letters} px"
        );
        for code in ["en", "zh-CN", "zh-TW", "ko", "pt-BR"] {
            let word = Locale::from_code(code).text(name).unwrap();
            assert_eq!(heading_font(word).family, PIXEL, "{word}");
        }
    }
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn embedded_reading_faces_shape_headings_digits_and_body_without_system_installs()
-> anyhow::Result<()> {
    use gpui::{FontRun, FontWeight, font, px};
    use koma_desktop::theme::{BODY, PIXEL, reading_font};
    let text = text_system()?;
    let names = text.all_font_names();
    for family in [BODY, PIXEL, koma_desktop::theme::DISPLAY] {
        assert!(
            names.iter().any(|x| x == family),
            "{family} missing from collection"
        );
        let id = text.font_id(&font(family))?;
        let label = "Koma 17 / 39";
        for ch in label.chars() {
            assert!(
                text.glyph_for_char(id, ch)
                    .is_some_and(|glyph| glyph.0 != 0),
                "Missing {ch} in {family}"
            );
        }
        let layout = text.layout_line(
            label,
            px(18.),
            &[FontRun {
                len: label.len(),
                font_id: id,
            }],
        );
        assert!(layout.width > px(0.) && !layout.runs.is_empty());
        let face = reading_font(family);
        let multilingual = "Koma 图书館 海辺の日記 바닷가의 일기 Весна Diário";
        let line = text.layout_line(
            multilingual,
            px(18.),
            &[FontRun {
                len: multilingual.len(),
                font_id: text.font_id(&face)?,
            }],
        );
        assert!(line.runs.len() > 1, "{family} did not switch faces");
        for run in &line.runs {
            for glyph in run.glyphs.iter() {
                assert_ne!(
                    glyph.id.0, 0,
                    "Missing character at {} in {family}",
                    glyph.index
                );
            }
        }
    }
    let mut book = font(BODY);
    book.weight = FontWeight::SEMIBOLD;
    let mut display = reading_font(koma_desktop::theme::DISPLAY);
    display.weight = FontWeight::SEMIBOLD;
    assert_ne!(text.font_id(&display)?, text.font_id(&book)?);
    assert_ne!(text.font_id(&book)?, text.font_id(&font(BODY))?);
    assert_ne!(text.font_id(&font(BODY))?, text.font_id(&font(PIXEL))?);
    Ok(())
}
