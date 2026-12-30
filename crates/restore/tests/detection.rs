use koma_restore::detect::{AUTO_SCORE, REVIEW_SCORE};
use koma_restore::synth::{self, Fill, Rng};
use koma_restore::*;

const W: u32 = 720;
const H: u32 = 1000;

/// A page with mosaics at `cells`, each over drawn line art, plus the exact changed cells.
fn mosaicked(seed: u64, color: bool, cells: &[u32]) -> (Raster, Vec<synth::Truth>) {
    let p = synth::page(seed, W, H, color);
    let mut page = p
        .canvas
        .to_raster(if color { Layout::Rgb } else { Layout::Gray });
    let mut rng = Rng::new(seed * 7 + 1);
    let mut truths: Vec<synth::Truth> = Vec::new();
    for &cell in cells {
        // Keep regions apart so each truth stays one region.
        let area = loop {
            let (cx, cy, r) = synth::mosaic_site(&mut rng, &p);
            let b = synth::blob(&mut rng, cx, cy, r.min(110.0), W, H);
            let mut grown = b.clone();
            grown.dilate(cell * 3);
            if truths
                .iter()
                .all(|t| t.cells.intersection_area(&grown) == 0)
            {
                break b;
            }
        };
        let phase = (rng.int(0, cell), rng.int(0, cell));
        let (out, truth) = synth::mosaic(&page, &area, cell, phase);
        page = out;
        truths.push(truth);
    }
    (page, truths)
}

fn best_iou(d: &Detection, truth: &synth::Truth) -> (f64, Option<Region>) {
    d.regions
        .iter()
        .map(|r| (truth.iou(&r.mask), Some(r.clone())))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap_or((0.0, None))
}

#[test]
fn a_mosaic_is_found_without_boxes_in_source_coordinates() {
    let (page, truth) = mosaicked(1, false, &[14]);
    let d = Detector::default().detect(&page);
    assert_eq!((d.width, d.height), (W, H));
    let (iou, region) = best_iou(&d, &truth[0]);
    let region = region.expect("a region");
    assert!(iou >= 0.85, "mask IoU {iou:.3}");
    assert_eq!(region.review, Review::Auto, "score {}", region.score);
    assert!(region.score >= AUTO_SCORE);
    assert_eq!(Some(region.bounds), region.mask.bounds());
    assert!((region.cell - 14.0).abs() <= 1.0, "cell {}", region.cell);
    assert_eq!(
        d.regions.len(),
        1,
        "no other regions: {:?}",
        d.regions
            .iter()
            .map(|r| (r.bounds, r.score))
            .collect::<Vec<_>>()
    );
}

#[test]
fn colour_pages_and_large_and_small_cells_are_found() {
    for (seed, color, cell) in [(2, true, 28), (3, false, 8), (4, true, 20), (5, false, 40)] {
        let (page, truth) = mosaicked(seed, color, &[cell]);
        let d = Detector::default().detect(&page);
        let (iou, region) = best_iou(&d, &truth[0]);
        assert!(iou >= 0.8, "seed {seed} cell {cell}: IoU {iou:.3}");
        assert_eq!(
            region.unwrap().review,
            Review::Auto,
            "seed {seed} cell {cell}"
        );
    }
}

#[test]
fn several_regions_on_one_page_are_separate() {
    let (page, truths) = mosaicked(6, false, &[12, 18, 24]);
    let d = Detector::default().detect(&page);
    assert_eq!(
        d.regions.len(),
        3,
        "{:?}",
        d.regions
            .iter()
            .map(|r| (r.bounds, r.score))
            .collect::<Vec<_>>()
    );
    for (i, t) in truths.iter().enumerate() {
        let (iou, _) = best_iou(&d, t);
        assert!(iou >= 0.8, "region {i}: IoU {iou:.3}");
    }
    let ids: std::collections::HashSet<u32> = d.regions.iter().map(|r| r.id).collect();
    assert_eq!(ids.len(), 3, "region ids are unique");
}

#[test]
fn compressed_mosaics_are_found() {
    let (page, truth) = mosaicked(7, true, &[16]);
    for q in [90, 75, 60] {
        let d = Detector::default().detect(&synth::jpeg(&page, q));
        let (iou, region) = best_iou(&d, &truth[0]);
        assert!(iou >= 0.75, "quality {q}: IoU {iou:.3}");
        assert!(region.unwrap().score >= REVIEW_SCORE);
    }
}

#[test]
fn resized_mosaics_with_fractional_cells_are_found() {
    let (page, truth) = mosaicked(8, false, &[18]);
    for factor in [0.83f32, 0.7, 0.6] {
        let (small, t) = synth::resize(&page, &truth[0], factor);
        let small = synth::jpeg(&small, 85);
        let d = Detector::default().detect(&small);
        let (iou, region) = best_iou(&d, &t);
        assert!(iou >= 0.7, "factor {factor}: IoU {iou:.3}");
        let cell = region.unwrap().cell;
        assert!(
            (cell - 18.0 * factor).abs() <= 1.5,
            "factor {factor}: cell {cell}"
        );
    }
}

#[test]
fn clean_pages_have_no_regions() {
    for seed in 20..28 {
        let color = seed % 2 == 0;
        let page = synth::page(seed, W, H, color).canvas.to_raster(if color {
            Layout::Rgb
        } else {
            Layout::Gray
        });
        let d = Detector::default().detect(&page);
        assert!(
            d.is_clean(),
            "seed {seed}: {:?}",
            d.regions
                .iter()
                .map(|r| (r.bounds, r.score))
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn look_alikes_are_not_mosaics() {
    for fill in [
        Fill::Screentone,
        Fill::AlignedHalftone,
        Fill::LineTone,
        Fill::Checker,
        Fill::Bricks,
        Fill::Lettering,
        Fill::Gradient,
        Fill::Blank,
    ] {
        for seed in 0..3 {
            let color = seed == 1;
            let page = synth::page_of(40 + seed, W, H, color, fill)
                .canvas
                .to_raster(if color { Layout::Rgb } else { Layout::Gray });
            let d = Detector::default().detect(&page);
            assert!(
                d.is_clean(),
                "{fill:?} seed {seed}: {:?}",
                d.regions
                    .iter()
                    .map(|r| (r.bounds, r.score))
                    .collect::<Vec<_>>()
            );
        }
    }
}

#[test]
fn jpeg_blocking_is_not_a_mosaic() {
    for seed in 50..54 {
        let page = synth::page_of(seed, W, H, seed % 2 == 0, Fill::Gradient)
            .canvas
            .to_raster(Layout::Rgb);
        for q in [10, 20, 35] {
            let d = Detector::default().detect(&synth::jpeg(&page, q));
            assert!(
                d.accepted().is_empty(),
                "seed {seed} quality {q}: {:?}",
                d.regions
                    .iter()
                    .map(|r| (r.bounds, r.score))
                    .collect::<Vec<_>>()
            );
        }
    }
}

#[test]
fn uncertain_regions_wait_for_review_and_are_not_reconstructed() {
    let (page, _) = mosaicked(9, false, &[14]);
    let strict = Detector::new(DetectSettings {
        auto: 1.0,
        review: REVIEW_SCORE,
    });
    let d = strict.detect(&page);
    assert_eq!(d.regions.len(), 1);
    assert_eq!(d.regions[0].review, Review::Pending);
    assert!(d.accepted().is_empty());
    let masks = d.into_masks();
    assert!(masks.nothing_accepted());
    assert_eq!(masks.pending().len(), 1);
}

#[test]
fn a_clean_page_never_reaches_the_model() {
    let page = synth::page(30, W, H, false).canvas.to_raster(Layout::Gray);
    let d = Detector::default().detect(&page);
    let mut calls = 0;
    let out = composite::reconstruct(
        &page,
        &d.accepted(),
        Context::default(),
        ModelSize::default(),
        4,
        |i, _| {
            calls += 1;
            Ok(i.clone())
        },
    )
    .unwrap();
    assert!(out.is_none());
    assert_eq!(calls, 0);
}

#[test]
fn detection_is_deterministic() {
    let (page, _) = mosaicked(10, true, &[12]);
    let a = Detector::default().detect(&page);
    let b = Detector::default().detect(&page);
    assert_eq!(a, b);
}

#[test]
fn tiny_and_blank_pages_are_handled() {
    for (w, h) in [(1, 1), (7, 300), (300, 7), (64, 64)] {
        let d = Detector::default().detect(&Raster::filled(w, h, Layout::Gray, &[255]));
        assert!(d.is_clean());
    }
}

/// A mosaic over even tone averages it into cells that barely differ: the grid is almost
/// invisible, and only the flat patch with its stepped outline remains.
fn mosaic_over_tone(seed: u64, fill: Fill, cell: u32) -> (Raster, synth::Truth) {
    let p = synth::page_of(seed, W, H, false, fill);
    let page = p.canvas.to_raster(Layout::Gray);
    let (panel, _) = p
        .panels
        .iter()
        .max_by_key(|(r, _)| r.width.min(r.height))
        .expect("a panel");
    let (cx, cy) = (
        panel.x as f32 + panel.width as f32 / 2.0,
        panel.y as f32 + panel.height as f32 / 2.0,
    );
    let r = (panel.width.min(panel.height) as f32 / 2.0 - 3.0 * cell as f32).min(90.0);
    let mut rng = Rng::new(seed);
    let area = synth::blob(&mut rng, cx, cy, r, W, H);
    let (out, truth) = synth::mosaic(&page, &area, cell, (seed as u32 % cell, 3));
    (out, truth)
}

#[test]
fn mosaics_that_flatten_tone_are_found() {
    for (seed, fill, cell) in [
        (60u64, Fill::AlignedHalftone, 12u32),
        (61, Fill::AlignedHalftone, 20),
        (62, Fill::LineTone, 12),
        (63, Fill::LineTone, 20),
    ] {
        let (page, truth) = mosaic_over_tone(seed, fill, cell);
        assert!(truth.changed.area() > 4000, "seed {seed}: nothing changed");
        let d = Detector::default().detect(&page);
        let (iou, region) = best_iou(&d, &truth);
        let region = region.unwrap_or_else(|| panic!("{fill:?} seed {seed}: no region"));
        assert!(
            iou >= 0.7,
            "{fill:?} seed {seed}: mask IoU {iou:.3}, truth {:?}, regions {:?}",
            truth.cells.bounds(),
            d.regions
                .iter()
                .map(|r| (r.bounds, r.score, r.cell))
                .collect::<Vec<_>>()
        );
        assert!(
            (region.cell - cell as f32).abs() <= 1.0,
            "{fill:?} seed {seed}: cell {}",
            region.cell
        );
    }
}

#[test]
fn compressed_clean_pages_are_never_processed() {
    for seed in 20..26 {
        let color = seed % 2 == 0;
        let page = synth::page(seed, W, H, color).canvas.to_raster(if color {
            Layout::Rgb
        } else {
            Layout::Gray
        });
        for q in [10, 20, 35] {
            let d = Detector::default().detect(&synth::jpeg(&page, q));
            assert!(
                d.accepted().is_empty(),
                "seed {seed} quality {q}: {:?}",
                d.regions
                    .iter()
                    .map(|r| (r.bounds, r.score))
                    .collect::<Vec<_>>()
            );
        }
    }
}

/// Clean pages whose checkerboard panels or flat fills, once compressed, used to look like a
/// mosaic to Auto. Found by sweeping JPEG quality over the tuning and earlier held-out pages.
#[test]
fn compressed_checkerboards_and_blocks_never_reach_auto() {
    let cases = [
        (4u64, 10u8),
        (31, 20),
        (1028, 50),
        (1046, 50),
        (3000, 10),
        (3016, 35),
        (3022, 20),
        (3034, 35),
    ];
    let mut failures = Vec::new();
    for (seed, q) in cases {
        let color = seed % 2 == 0;
        let page = synth::page(seed, W, H, color).canvas.to_raster(if color {
            Layout::Rgb
        } else {
            Layout::Gray
        });
        let d = Detector::default().detect(&synth::jpeg(&page, q));
        let auto: Vec<_> = d
            .regions
            .iter()
            .filter(|r| r.review == Review::Auto)
            .map(|r| (r.bounds, r.score, r.cell))
            .collect();
        if !auto.is_empty() {
            failures.push(format!("seed {seed} quality {q}: {auto:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A mosaic whose cells happen to alternate light and dark is still a mosaic: only regular
/// two-tone tiles are refused.
#[test]
fn mosaics_with_alternating_cells_are_still_found() {
    for (seed, fill, cell) in [
        (70u64, Fill::Screentone, 8u32),
        (71, Fill::AlignedHalftone, 8),
        (72, Fill::Screentone, 12),
    ] {
        let (page, truth) = mosaic_over_tone(seed, fill, cell);
        let d = Detector::default().detect(&page);
        let (iou, _) = best_iou(&d, &truth);
        assert!(iou >= 0.5, "{fill:?} seed {seed} cell {cell}: IoU {iou:.3}");
    }
}

/// A mosaic over soft shading or tone has cells that barely differ in places. The whole
/// mosaic must come out as one region covering those faint cells, not cut back to its
/// high-contrast part.
#[test]
fn faint_parts_of_a_mosaic_join_its_region() {
    for (fill, seed, cell) in [
        (Fill::Gradient, 88u64, 8u32),
        (Fill::Gradient, 82, 16),
        (Fill::Screentone, 82, 16),
        (Fill::Screentone, 88, 8),
    ] {
        let p = synth::page_of(seed, W, H, false, fill);
        let page = p.canvas.to_raster(Layout::Gray);
        let (panel, _) = p
            .panels
            .iter()
            .max_by_key(|(r, _)| r.width.min(r.height))
            .expect("a panel");
        let (cx, cy) = (
            panel.x as f32 + panel.width as f32 / 2.0,
            panel.y as f32 + panel.height as f32 / 2.0,
        );
        let r = (panel.width.min(panel.height) as f32 / 2.0 - 3.0 * cell as f32).min(90.0);
        let mut rng = Rng::new(seed);
        let area = synth::blob(&mut rng, cx, cy, r, W, H);
        let (out, truth) = synth::mosaic(&page, &area, cell, (seed as u32 % cell, 3));
        let d = Detector::default().detect(&out);
        let (iou, _) = best_iou(&d, &truth);
        let touching = d
            .regions
            .iter()
            .filter(|r| truth.cells.intersection_area(&r.mask) > 0)
            .count();
        assert!(
            iou >= 0.7 && touching == 1,
            "{fill:?} seed {seed} cell {cell}: IoU {iou:.3}, {touching} regions on the mosaic"
        );
    }
}
