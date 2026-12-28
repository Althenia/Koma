use koma_desktop::theme::{Theme, columns};
use std::collections::BTreeMap;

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

#[test]
fn light_and_dark_match_every_named_role() {
    let contract = include_str!("../../../DESIGN.md");
    let mut expected = [BTreeMap::new(), BTreeMap::new()];
    let mut dark = false;
    for line in contract.lines().take_while(|s| *s != "typography:") {
        if line.trim() == "dark:" {
            dark = true;
        }
        if let Some((key, value)) = line.trim().split_once(": \"#") {
            assert!(
                expected[dark as usize]
                    .insert(
                        key,
                        u32::from_str_radix(value.trim_end_matches('"'), 16).unwrap()
                    )
                    .is_none()
            );
        }
    }
    for (i, theme) in [Theme::for_mode(false), Theme::for_mode(true)]
        .iter()
        .enumerate()
    {
        assert_eq!(
            theme.colors().into_iter().collect::<BTreeMap<_, _>>(),
            expected[i]
        );
    }
}

#[test]
fn input_selection_caret_primary_hover_status_and_focus_are_legible() {
    for dark in [false, true] {
        let t = Theme::for_mode(dark);
        let check = |a: u32, b: u32, min: f64| {
            let (x, y) = (luminance(a), luminance(b));
            let contrast = (x.max(y) + 0.05) / (x.min(y) + 0.05);
            assert!(
                contrast >= min,
                "{a:06x} over {b:06x}: {contrast:.2}, need {min}"
            );
        };
        for surface in [
            t.stage,
            t.surface,
            t.surface_1,
            t.surface_2,
            t.field,
            t.selection,
        ] {
            for text in [t.ink, t.muted, t.info] {
                check(text, surface, 4.5);
            }
            check(t.focus, surface, 3.0);
        }
        check(t.rule, t.field, 3.0);
        check(t.danger, t.danger_subtle, 4.5);
        check(t.attention, t.attention_subtle, 4.5);
        check(t.on_primary, t.primary, 4.5);
        check(t.on_primary, t.primary_hover, 4.5);
    }
}

#[test]
fn only_add_a_column_when_its_cover_and_gutter_fit() {
    assert_eq!(columns(0., 152.), 1);
    for n in 2..=10 {
        let boundary = n as f32 * 172. - 20.;
        assert_eq!(columns(boundary - 1., 152.), n - 1);
        assert_eq!(columns(boundary, 152.), n);
        assert_eq!(columns(boundary + 1., 152.), n);
    }
}

#[test]
fn accent_choice_keeps_controls_and_status_readable_in_each_theme() {
    for dark in [false, true] {
        let base = Theme::for_mode(dark);
        assert_eq!(Theme::accent(dark, None), base);
        for color in [
            0x000000,
            0x23455a,
            0x006948,
            0x6bdba8,
            0xff15cc,
            0x2288ff,
            0x333333,
            0xffffff,
            u32::MAX,
        ] {
            let t = Theme::accent(dark, Some(color));
            for bg in [t.on_primary, t.stage, t.surface, t.surface_2, t.selection] {
                for ink in [t.primary, t.primary_hover] {
                    let (x, y) = (luminance(ink), luminance(bg));
                    assert!(
                        (x.max(y) + 0.05) / (x.min(y) + 0.05) >= 4.5,
                        "{color:x} {ink:x} {bg:x}"
                    );
                }
            }
            assert_ne!(t.primary, t.primary_hover);
            assert_eq!(t.focus, base.focus);
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn embedded_reading_faces_shape_headings_digits_and_body_without_system_installs()
-> anyhow::Result<()> {
    use gpui::{FontRun, FontWeight, PlatformTextSystem, font, px};
    use koma_desktop::theme::{BODY, PIXEL, bundled_fonts, reading_font};
    #[cfg(windows)]
    let text = {
        use gpui::Platform;
        gpui_platform_windows::WindowsPlatform::new(false)?.text_system()
    };
    #[cfg(target_os = "macos")]
    let text: std::sync::Arc<dyn PlatformTextSystem> =
        std::sync::Arc::new(gpui_platform_apple::AppleTextSystem::new());
    text.add_fonts(bundled_fonts())?;
    let names = text.all_font_names();
    for family in [BODY, PIXEL] {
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
    assert_ne!(text.font_id(&book)?, text.font_id(&font(BODY))?);
    assert_ne!(text.font_id(&font(BODY))?, text.font_id(&font(PIXEL))?);
    Ok(())
}
