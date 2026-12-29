#![cfg(any(windows, target_os = "macos"))]

use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use koma_desktop::display::{Side, displayed};
use koma_domain::CoverPart;
use std::io::Cursor;

const BLUE: Rgb<u8> = Rgb([40, 60, 160]);
const RED: Rgb<u8> = Rgb([200, 40, 40]);

fn scan(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
    let picture = RgbImage::from_fn(width, height, |x, _| if x < width / 2 { BLUE } else { RED });
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(picture)
        .write_to(&mut out, format)
        .unwrap();
    out.into_inner()
}

#[test]
fn bmp_and_tiff_pages_reach_the_screen_with_their_colors() {
    for format in [ImageFormat::Bmp, ImageFormat::Tiff] {
        let page = displayed(scan(600, 300, format), Side::Page, CoverPart::Whole).unwrap();
        assert_eq!((page.format, page.size), (ImageFormat::Png, (600, 300)));
        let shown = image::load_from_memory(&page.bytes).unwrap().to_rgb8();
        assert_eq!(
            (*shown.get_pixel(0, 0), *shown.get_pixel(599, 299)),
            (BLUE, RED)
        );

        let half = displayed(scan(600, 300, format), Side::Cover, CoverPart::Right).unwrap();
        assert_eq!(half.size, (300, 300));
        let shown = image::load_from_memory(&half.bytes).unwrap().to_rgb8();
        assert!(
            shown
                .pixels()
                .all(|pixel| (0..3).all(|at| pixel[at].abs_diff(RED[at]) < 8))
        );
    }
}

#[test]
fn a_fitting_jpeg_stays_as_it_is_and_broken_data_is_refused() {
    let jpeg = scan(60, 90, ImageFormat::Jpeg);
    let page = displayed(jpeg.clone(), Side::Cover, CoverPart::Whole).unwrap();
    assert_eq!((page.format, page.size), (ImageFormat::Jpeg, (60, 90)));
    assert_eq!(page.bytes, jpeg);
    assert!(displayed(b"BM broken".to_vec(), Side::Page, CoverPart::Whole).is_err());
}

#[test]
fn small_pictures_are_decoded_for_the_width_they_are_shown_at() {
    for (width, side) in [
        (54., Side::Strip),
        (240., Side::Strip),
        (241., Side::Cover),
        (480., Side::Cover),
        (672., Side::Large),
    ] {
        assert_eq!(Side::of_width(width), side, "{width}");
    }
    for (side, scanned, shown) in [
        (Side::Strip, (1200, 1800), (240, 360)),
        (Side::Cover, (1200, 1800), (480, 720)),
        (Side::Large, (1200, 1800), (960, 1440)),
        (Side::Page, (1200, 1800), (1200, 1800)),
        (Side::Strip, (1440, 720), (720, 360)),
        (Side::Strip, (300, 6000), (54, 1080)),
        (Side::Cover, (200, 300), (200, 300)),
    ] {
        let page = scan(scanned.0, scanned.1, ImageFormat::Jpeg);
        let first = displayed(page, side, CoverPart::Whole).unwrap();
        assert_eq!(first.size, shown, "{side:?} {scanned:?}");
        let again = displayed(first.bytes.clone(), side, CoverPart::Whole).unwrap();
        assert!(again.bytes == first.bytes, "{side:?} {scanned:?}");
    }
}
