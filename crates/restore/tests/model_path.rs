//! The model path: regions from the runtime's `detect` job become reviewed page masks, and the
//! runtime's `deblur` output is blended into the page by strength.

use koma_restore::detect::ModelOutput;
use koma_restore::*;
use std::path::Path;

const W: u32 = 120;
const H: u32 = 80;

/// Writes a `detect` result the way the runtime does: JSON plus one bounds-sized mask PNG each.
fn write_result(dir: &Path, regions: &[(&str, f32, Rect)]) -> std::path::PathBuf {
    let mut items = Vec::new();
    for (k, (class, score, b)) in regions.iter().enumerate() {
        let name = format!("page-{k}.png");
        // A plus-shaped mask: the corners of the box stay outside.
        let mut img = image::GrayImage::new(b.width, b.height);
        for y in 0..b.height {
            for x in 0..b.width {
                let inner_x = x >= b.width / 4 && x < b.width - b.width / 4;
                let inner_y = y >= b.height / 4 && y < b.height - b.height / 4;
                if inner_x || inner_y {
                    img.put_pixel(x, y, image::Luma([255]));
                }
            }
        }
        img.save(dir.join(&name)).unwrap();
        items.push(serde_json::json!({
            "class": class,
            "score": score,
            "bounds": {"x": b.x, "y": b.y, "width": b.width, "height": b.height},
            "mask": name,
        }));
    }
    let json = serde_json::json!({
        "model": "hentai-mrcnn-268",
        "revision": "78760b67b3ed4c19ba6608d8c08b5f091630b89b1d08f91a56ee839e2a6d4345",
        "width": W,
        "height": H,
        "regions": items,
    });
    let path = dir.join("page.json");
    std::fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
    path
}

fn settings() -> DetectSettings {
    DetectSettings {
        auto: 0.8,
        review: 0.3,
    }
}

#[test]
fn model_regions_become_auto_review_or_dropped_by_score() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_result(
        dir.path(),
        &[
            ("mosaic", 0.5, Rect::new(60, 10, 40, 40)),
            ("mosaic", 0.9, Rect::new(4, 8, 24, 32)),
            ("bar", 0.95, Rect::new(40, 50, 30, 10)),
            ("mosaic", 0.1, Rect::new(80, 60, 20, 12)),
        ],
    );
    let out = ModelOutput::read(&path).unwrap();
    assert_eq!(out.model, "hentai-mrcnn-268");
    assert_eq!(out.regions.len(), 4, "every class and score is read");
    let d = Detection::from_model(&out, &settings()).unwrap();
    assert_eq!((d.width, d.height), (W, H));
    // Every censor class counts, highest score first; the 0.1 one is dropped.
    let got: Vec<(f32, Review)> = d.regions.iter().map(|r| (r.score, r.review)).collect();
    assert_eq!(
        got,
        vec![
            (0.95, Review::Auto),
            (0.9, Review::Auto),
            (0.5, Review::Pending)
        ]
    );
    let ids: Vec<u32> = d.regions.iter().map(|r| r.id).collect();
    assert_eq!(ids, vec![0, 1, 2]);
    // The detector's own class name travels with each region.
    let kinds: Vec<(&str, Option<Censor>)> = d
        .regions
        .iter()
        .map(|r| (r.class.as_str(), r.censor()))
        .collect();
    assert_eq!(
        kinds,
        vec![
            ("bar", Some(Censor::Bar)),
            ("mosaic", Some(Censor::Mosaic)),
            ("mosaic", Some(Censor::Mosaic)),
        ]
    );
    // Masks sit at their bounds in page pixels and keep their shape.
    let auto = &d.regions[1];
    assert_eq!(auto.bounds, Rect::new(4, 8, 24, 32));
    assert_eq!(auto.mask.bounds(), Some(Rect::new(4, 8, 24, 32)));
    assert!(auto.mask.get(4 + 12, 8 + 16), "centre is inside");
    assert!(!auto.mask.get(4, 8), "corner of the box is outside");
    assert!(!auto.mask.get(3, 20), "nothing outside the box");
    // Auto reconstructs both Auto regions, the bar and the mosaic.
    let accepted = d.accepted();
    let mut want = Mask::empty(W, H);
    want.union_with(&d.regions[0].mask);
    want.union_with(&auto.mask);
    assert_eq!(accepted.area(), want.area());
    let masks = d.into_masks();
    assert_eq!(masks.pending().len(), 1);
}

#[test]
fn a_page_with_no_regions_is_clean_and_reconstructs_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_result(dir.path(), &[]);
    let d = Detection::from_model(&ModelOutput::read(&path).unwrap(), &settings()).unwrap();
    assert!(d.is_clean());
    assert!(d.into_masks().nothing_accepted());
}

#[test]
fn a_page_censored_only_with_bars_is_no_longer_clean() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_result(
        dir.path(),
        &[
            ("bar", 0.99, Rect::new(10, 10, 30, 8)),
            ("mosaic", 0.29, Rect::new(50, 20, 20, 20)),
        ],
    );
    let d = Detection::from_model(&ModelOutput::read(&path).unwrap(), &settings()).unwrap();
    assert!(!d.is_clean(), "a bar hides the page like a mosaic does");
    assert_eq!(d.regions.len(), 1, "the 0.29 mosaic is below review");
    assert_eq!(d.regions[0].class, "bar");
    assert_eq!(d.regions[0].censor(), Some(Censor::Bar));
    assert_eq!(d.regions[0].review, Review::Auto);
    assert!(!d.accepted().is_empty(), "Auto rebuilds the bar");
}

#[test]
fn low_scores_and_the_null_class_leave_the_page_clean() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_result(
        dir.path(),
        &[
            ("mosaic", 0.29, Rect::new(10, 10, 30, 8)),
            ("bar", 0.29, Rect::new(50, 20, 20, 20)),
            ("background", 0.99, Rect::new(60, 40, 20, 20)),
        ],
    );
    let d = Detection::from_model(&ModelOutput::read(&path).unwrap(), &settings()).unwrap();
    assert!(d.is_clean());
    assert!(d.into_masks().nothing_accepted());
}

#[test]
fn damaged_results_are_refused() {
    // A mask whose size differs from its bounds.
    let dir = tempfile::tempdir().unwrap();
    let path = write_result(dir.path(), &[("mosaic", 0.9, Rect::new(4, 8, 24, 32))]);
    image::GrayImage::new(10, 10)
        .save(dir.path().join("page-0.png"))
        .unwrap();
    assert!(matches!(ModelOutput::read(&path), Err(Error::Corrupt(_))));

    // Bounds that leave the page.
    let dir = tempfile::tempdir().unwrap();
    let path = write_result(dir.path(), &[("mosaic", 0.9, Rect::new(100, 70, 40, 20))]);
    assert!(matches!(ModelOutput::read(&path), Err(Error::Corrupt(_))));

    // A score outside 0..1.
    let dir = tempfile::tempdir().unwrap();
    let path = write_result(dir.path(), &[("mosaic", 1.5, Rect::new(4, 8, 24, 32))]);
    assert!(matches!(ModelOutput::read(&path), Err(Error::Corrupt(_))));

    // A missing mask file.
    let dir = tempfile::tempdir().unwrap();
    let path = write_result(dir.path(), &[("mosaic", 0.9, Rect::new(4, 8, 24, 32))]);
    std::fs::remove_file(dir.path().join("page-0.png")).unwrap();
    assert!(ModelOutput::read(&path).is_err());

    // Not JSON.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("page.json");
    std::fs::write(&path, b"not json").unwrap();
    assert!(matches!(ModelOutput::read(&path), Err(Error::Corrupt(_))));
}

#[test]
fn a_result_for_another_page_size_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_result(dir.path(), &[("mosaic", 0.9, Rect::new(4, 8, 24, 32))]);
    let out = ModelOutput::read(&path).unwrap();
    let page = Raster::new(W + 1, H, Layout::Rgb);
    assert!(matches!(out.check(&page), Err(Error::Invalid(_))));
    assert!(out.check(&Raster::new(W, H, Layout::Rgb)).is_ok());
}

fn gradient(layout: Layout, offset: u8) -> Raster {
    let mut r = Raster::new(W, H, layout);
    for y in 0..H {
        for x in 0..W {
            let p = r.pixel_mut(x, y);
            for (c, v) in p.iter_mut().enumerate() {
                *v = ((x + y + c as u32 * 40) as u8).wrapping_add(offset);
            }
        }
    }
    r
}

#[test]
fn deblur_strength_blends_the_model_output_into_the_page() {
    let page = gradient(Layout::Rgb, 0);
    let model = gradient(Layout::Rgb, 20);
    let none = deblur::apply(&page, &model, 0.0).unwrap();
    assert_eq!(
        none.data, page.data,
        "strength 0 leaves the page byte for byte"
    );
    let full = deblur::apply(&page, &model, 1.0).unwrap();
    assert_eq!(full.data, model.data, "strength 1 is the model output");
    let half = deblur::apply(&page, &model, 0.5).unwrap();
    for ((a, b), h) in page.data.iter().zip(&model.data).zip(&half.data) {
        let want = (*a as f32 + 0.5 * (*b as f32 - *a as f32)).round() as u8;
        assert_eq!(*h, want);
    }
}

#[test]
fn deblur_keeps_alpha_and_grey_pages() {
    let page = gradient(Layout::Rgba, 0);
    let model = gradient(Layout::Rgba, 30);
    let out = deblur::apply(&page, &model, 1.0).unwrap();
    assert_eq!(out.layout, Layout::Rgba);
    for (o, p) in out.data.chunks(4).zip(page.data.chunks(4)) {
        assert_eq!(o[3], p[3], "alpha is the page's, untouched");
    }

    // A grey page stays grey even when the model hands back three equal channels.
    let page = gradient(Layout::Gray, 0);
    let mut model = Raster::new(W, H, Layout::Rgb);
    for y in 0..H {
        for x in 0..W {
            let v = page.pixel(x, y)[0].wrapping_add(10);
            model.pixel_mut(x, y).copy_from_slice(&[v, v, v]);
        }
    }
    let out = deblur::apply(&page, &model, 1.0).unwrap();
    assert_eq!(out.layout, Layout::Gray);
    assert_eq!(out.pixel(5, 5)[0], page.pixel(5, 5)[0].wrapping_add(10));
}

#[test]
fn deblur_refuses_an_output_of_another_size() {
    let page = gradient(Layout::Rgb, 0);
    let model = Raster::new(W, H + 2, Layout::Rgb);
    assert!(matches!(
        deblur::apply(&page, &model, 1.0),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn deblur_area_blends_inside_and_keeps_outside_and_alpha_byte_identical() {
    let page = gradient(Layout::Rgba, 0);
    let area = Rect::new(20, 16, 40, 32);
    let context = area.pad(12, W, H);
    let mut crop = page.crop(context).unwrap();
    for px in crop.data.as_chunks_mut::<4>().0 {
        px[0] = px[0].wrapping_add(40);
        px[1] = px[1].wrapping_add(40);
        px[2] = px[2].wrapping_add(40);
        px[3] = 0; // model alpha must be ignored
    }
    let out = deblur::apply_area(&page, area, &crop, context, 0.5).unwrap();
    assert_eq!(out.layout, Layout::Rgba);
    for y in 0..H {
        for x in 0..W {
            let p = page.pixel(x, y);
            let o = out.pixel(x, y);
            assert_eq!(o[3], p[3], "alpha preserved at {x},{y}");
            if !area.contains(x, y) {
                assert_eq!(o, p, "outside area must stay byte-identical at {x},{y}");
            } else {
                let m = crop.pixel(x - context.x, y - context.y);
                for c in 0..3 {
                    let want = (p[c] as f32 + 0.5 * (m[c] as f32 - p[c] as f32)).round() as u8;
                    assert_eq!(o[c], want, "channel {c} inside area at {x},{y}");
                }
            }
        }
    }
}

#[test]
fn default_detect_thresholds_separate_auto_and_review() {
    let d = DetectSettings::default();
    assert_eq!(d.auto, koma_restore::detect::AUTO_SCORE);
    assert_eq!(d.review, koma_restore::detect::REVIEW_SCORE);
    assert!(d.review > 0.0 && d.review < d.auto && d.auto <= 1.0);
}
