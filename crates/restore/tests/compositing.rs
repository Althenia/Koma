use koma_restore::composite::{
    changed_outside, composite, crops, feather, grown, plan, prepare, prepare_mask, reconstruct,
    restore,
};
use koma_restore::*;
use std::cell::Cell;

fn page(layout: Layout) -> Raster {
    synth::page(11, 640, 900, layout.colors() == 3)
        .canvas
        .to_raster(layout)
}

/// A stand-in model that scrambles everything it is given, so any leak outside the mask shows.
fn scrambler(input: &Raster, _mask: &Raster) -> Result<Raster> {
    let mut out = input.clone();
    for (i, v) in out.data.iter_mut().enumerate() {
        *v = v.wrapping_mul(31).wrapping_add(i as u8);
    }
    Ok(out)
}

#[test]
fn plans_keep_aspect_and_alignment_and_stay_on_the_page() {
    let size = ModelSize {
        long_side: 1024,
        align: 16,
        max_upscale: 4,
    };
    let p = plan(
        640,
        900,
        Rect::new(600, 860, 30, 30),
        Context::Crop { pad: 96 },
        size,
    )
    .unwrap();
    assert_eq!(
        p.crop,
        Rect::new(504, 764, 136, 136),
        "context clamps at the page edge"
    );
    assert_eq!(p.canvas.0 % 16, 0);
    assert_eq!(p.canvas.1 % 16, 0);
    assert!(
        (p.scale - 4.0).abs() < 1e-9,
        "small crops are enlarged at most 4×"
    );
    let wide = plan(
        640,
        900,
        Rect::new(10, 400, 600, 50),
        Context::Crop { pad: 10 },
        size,
    )
    .unwrap();
    let aspect_src = wide.crop.width as f64 / wide.crop.height as f64;
    let aspect_model = wide.content.0 as f64 / wide.content.1 as f64;
    assert!(
        (aspect_src - aspect_model).abs() / aspect_src < 0.02,
        "uniform scale on both axes"
    );
    assert_eq!(wide.content.0.max(wide.content.1), 1024);
    let full = plan(640, 900, Rect::new(10, 10, 5, 5), Context::FullPage, size).unwrap();
    assert_eq!(full.crop, Rect::new(0, 0, 640, 900));
    assert!(plan(640, 900, Rect::new(630, 0, 20, 5), Context::FullPage, size).is_err());
}

#[test]
fn the_inverse_transform_returns_model_pixels_to_their_source_place() {
    let src = page(Layout::Rgb);
    let size = ModelSize {
        long_side: 768,
        align: 64,
        max_upscale: 4,
    };
    let p = plan(
        src.width,
        src.height,
        Rect::new(200, 300, 150, 90),
        Context::Crop { pad: 50 },
        size,
    )
    .unwrap();
    let input = prepare(&src, &p).unwrap();
    assert_eq!((input.width, input.height), p.canvas);
    // Mark one source pixel's place in model space, then map back.
    let (sx, sy) = (260u32, 330u32);
    let mx = p.offset.0 + ((sx - p.crop.x) as f64 * p.scale) as u32;
    let my = p.offset.1 + ((sy - p.crop.y) as f64 * p.scale) as u32;
    let mut marked = Raster::filled(p.canvas.0, p.canvas.1, Layout::Rgb, &[0, 0, 0]);
    let r = p.scale.ceil() as u32;
    for y in my..my + r {
        for x in mx..mx + r {
            marked.pixel_mut(x, y).copy_from_slice(&[255, 255, 255]);
        }
    }
    let back = restore(&marked, &p, Layout::Rgb).unwrap();
    assert_eq!((back.width, back.height), (p.crop.width, p.crop.height));
    let (mut bx, mut by, mut best) = (0, 0, 0u8);
    for y in 0..back.height {
        for x in 0..back.width {
            if back.pixel(x, y)[0] > best {
                (bx, by, best) = (x, y, back.pixel(x, y)[0]);
            }
        }
    }
    assert!(
        (bx as i64 + p.crop.x as i64 - sx as i64).abs() <= 1
            && (by as i64 + p.crop.y as i64 - sy as i64).abs() <= 1
    );
    let same = restore(&input, &p, Layout::Rgb).unwrap();
    // An identity model reproduces the crop, and better than the crop one pixel off.
    let db = metrics::psnr(&same, &src.crop(p.crop).unwrap());
    let shifted = Rect::new(p.crop.x + 1, p.crop.y, p.crop.width, p.crop.height);
    let off = metrics::psnr(&same, &src.crop(shifted).unwrap());
    assert!(
        db > 24.0 && db > off + 3.0,
        "identity round trip {db:.2} dB, one pixel off {off:.2} dB"
    );
    // Outputs at twice the input size map back too; other sizes are refused.
    let doubled = input.resize(input.width * 2, input.height * 2);
    assert!(restore(&doubled, &p, Layout::Rgb).is_ok());
    assert!(
        restore(
            &input.resize(input.width + 8, input.height),
            &p,
            Layout::Rgb
        )
        .is_err()
    );
}

#[test]
fn only_masked_pixels_change_and_everything_else_is_bit_exact() {
    for layout in [Layout::Gray, Layout::GrayAlpha, Layout::Rgb, Layout::Rgba] {
        let mut src = page(layout);
        if layout.has_alpha() {
            for (i, px) in src.data.chunks_exact_mut(layout.channels()).enumerate() {
                *px.last_mut().unwrap() = (i % 251) as u8;
            }
        }
        let mut mask = Mask::empty(src.width, src.height);
        mask.paint(
            &Shape::Brush {
                points: vec![(120, 200), (220, 260), (260, 380)],
                radius: 30,
            },
            true,
        );
        mask.paint(&Shape::Rect(Rect::new(500, 700, 80, 60)), true);
        let out = reconstruct(
            &src,
            &mask,
            Context::Crop { pad: 64 },
            ModelSize::default(),
            4,
            scrambler,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            (out.width, out.height, out.layout),
            (src.width, src.height, src.layout)
        );
        // The accepted mask grows by the feather width before compositing.
        assert_eq!(
            changed_outside(&src, &out, &grown(&mask, 4)),
            0,
            "{layout:?}: pixels outside the grown mask changed"
        );
        let inside = (0..src.height)
            .flat_map(|y| (0..src.width).map(move |x| (x, y)))
            .filter(|&(x, y)| mask.get(x, y) && src.pixel(x, y) != out.pixel(x, y))
            .count();
        assert!(
            inside as u64 > mask.area() / 2,
            "{layout:?}: the model output did land inside"
        );
        if layout.has_alpha() {
            let a = layout.channels() - 1;
            assert!(
                src.data
                    .chunks_exact(layout.channels())
                    .zip(out.data.chunks_exact(layout.channels()))
                    .all(|(p, q)| p[a] == q[a]),
                "alpha is the page's own"
            );
        }
    }
}

#[test]
fn the_feather_stays_inside_the_mask() {
    let mask = Mask::from_rect(100, 100, Rect::new(20, 20, 40, 40));
    let area = Rect::new(10, 10, 60, 60);
    let w = feather(&mask, area, 5);
    let at = |x: u32, y: u32| w[((y - 10) * 60 + (x - 10)) as usize];
    assert_eq!(at(19, 30), 0.0, "just outside is untouched");
    assert!(at(20, 30) > 0.0 && at(20, 30) < 0.5, "the edge blends");
    assert_eq!(at(40, 40), 1.0, "deep inside is fully replaced");
    assert!(at(22, 40) < at(23, 40), "weight rises inward");
    // A mask at the page edge is not faded against the edge.
    let edge = Mask::from_rect(100, 100, Rect::new(0, 0, 30, 30));
    let we = feather(&edge, Rect::new(0, 0, 30, 30), 5);
    assert_eq!(we[0], 1.0);
}

#[test]
fn feathered_blends_only_mix_original_and_result() {
    let src = Raster::filled(64, 64, Layout::Gray, &[200]);
    let made = Raster::filled(64, 64, Layout::Gray, &[40]);
    let mask = Mask::from_rect(64, 64, Rect::new(16, 16, 32, 32));
    let out = composite(&src, &made, Rect::new(0, 0, 64, 64), &mask, 6).unwrap();
    assert_eq!(out.pixel(15, 30)[0], 200);
    assert_eq!(out.pixel(32, 32)[0], 40);
    let edge = out.pixel(16, 32)[0];
    assert!(edge > 40 && edge < 200);
    assert_eq!(changed_outside(&src, &out, &mask), 0);
}

#[test]
fn no_accepted_mask_means_the_model_is_never_called() {
    let src = page(Layout::Gray);
    let calls = Cell::new(0);
    let out = reconstruct(
        &src,
        &Mask::empty(src.width, src.height),
        Context::FullPage,
        ModelSize::default(),
        4,
        |i, m| {
            calls.set(calls.get() + 1);
            scrambler(i, m)
        },
    )
    .unwrap();
    assert!(out.is_none());
    assert_eq!(calls.get(), 0);
}

#[test]
fn distant_regions_get_their_own_crops_and_near_ones_share_one() {
    let mut mask = Mask::empty(640, 900);
    mask.paint(&Shape::Rect(Rect::new(20, 20, 40, 40)), true);
    mask.paint(&Shape::Rect(Rect::new(80, 20, 30, 30)), true);
    mask.paint(&Shape::Rect(Rect::new(500, 800, 40, 40)), true);
    let parts = crops(&mask, Context::Crop { pad: 32 });
    assert_eq!(parts.len(), 2);
    assert!(parts.contains(&Rect::new(20, 20, 90, 40)));
    assert!(parts.contains(&Rect::new(500, 800, 40, 40)));
    assert_eq!(crops(&mask, Context::FullPage).len(), 1);
    let calls = Cell::new(0);
    reconstruct(
        &page(Layout::Gray),
        &mask,
        Context::Crop { pad: 32 },
        ModelSize::default(),
        2,
        |i, m| {
            calls.set(calls.get() + 1);
            scrambler(i, m)
        },
    )
    .unwrap();
    assert_eq!(calls.get(), 2);
}

#[test]
fn the_model_mask_lands_where_the_page_mask_is() {
    let mask = Mask::from_rect(640, 900, Rect::new(300, 400, 60, 30));
    let p = plan(
        640,
        900,
        mask.bounds().unwrap(),
        Context::Crop { pad: 40 },
        ModelSize::default(),
    )
    .unwrap();
    let m = prepare_mask(&mask, &p);
    assert_eq!((m.width, m.height), p.canvas);
    let set = m.data.iter().filter(|v| **v == 255).count() as f64;
    let expect = 60.0 * 30.0 * p.scale * p.scale;
    assert!((set - expect).abs() / expect < 0.05);
}

/// A stand-in model that paints everything one value.
fn flat(input: &Raster, _mask: &Raster) -> Result<Raster> {
    let mut out = input.clone();
    for px in out.data.chunks_exact_mut(input.channels()) {
        px[0] = 7;
    }
    Ok(out)
}

#[test]
fn the_mask_grows_by_the_feather_so_its_own_edge_is_fully_replaced() {
    let src = Raster::filled(200, 160, Layout::Gray, &[200]);
    let mask = Mask::from_rect(200, 160, Rect::new(60, 50, 48, 36));
    for feather_px in [0u32, 4, 9] {
        let out = reconstruct(
            &src,
            &mask,
            Context::Crop { pad: 32 },
            ModelSize::default(),
            feather_px,
            flat,
        )
        .unwrap()
        .unwrap();
        // Every pixel of the mask itself, its edge included, is the model's.
        for y in 50..86 {
            for x in 60..108 {
                assert_eq!(out.pixel(x, y)[0], 7, "feather {feather_px}: ({x}, {y})");
            }
        }
        // The blend lies in the margin outside it, and nothing beyond the margin changes.
        let g = grown(&mask, feather_px);
        assert_eq!(changed_outside(&src, &out, &g), 0, "feather {feather_px}");
        assert_eq!(out.pixel(60 - feather_px - 1, 60)[0], 200);
        if feather_px > 0 {
            let v = out.pixel(60 - feather_px / 2 - 1, 60)[0];
            assert!(
                v > 7 && v < 200,
                "feather {feather_px}: the margin blends, got {v}"
            );
        }
    }
}

#[test]
fn growing_a_mask_is_a_fixed_euclidean_margin_on_the_page() {
    let mask = Mask::from_rect(100, 80, Rect::new(10, 10, 20, 10));
    assert_eq!(grown(&mask, 0), mask);
    let g = grown(&mask, 4);
    assert_eq!(g.bounds(), Some(Rect::new(6, 6, 28, 18)));
    assert!(!g.get(6, 6), "corners are rounded, not squared");
    assert!(g.get(8, 8));
    // At the page edge the margin is cut off, not wrapped.
    let edge = grown(&Mask::from_rect(100, 80, Rect::new(0, 0, 10, 10)), 4);
    assert_eq!(edge.bounds(), Some(Rect::new(0, 0, 14, 14)));
    assert!(grown(&Mask::empty(100, 80), 4).is_empty());
}
