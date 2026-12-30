use koma_restore::deblur::{deblur, estimate};
use koma_restore::metrics::{psnr, psnr_in, ssim};
use koma_restore::*;

fn clean(seed: u64, layout: Layout) -> Raster {
    synth::page(seed, 640, 880, layout.colors() == 3)
        .canvas
        .to_raster(layout)
}

fn global(strength: f32) -> DeblurSettings {
    DeblurSettings {
        strength,
        scope: Scope::Global,
        auto: true,
    }
}

#[test]
fn sharp_pages_are_left_exactly_as_they_are() {
    for seed in [1, 2, 3] {
        let page = clean(seed, Layout::Gray);
        for scope in [Scope::Global, Scope::Local] {
            let (out, report) = deblur(
                &page,
                &DeblurSettings {
                    strength: 1.0,
                    scope,
                    auto: true,
                },
            );
            assert!(
                !report.applied,
                "seed {seed} {scope:?}: {:?}",
                report.estimate
            );
            assert_eq!(out, page);
        }
    }
}

#[test]
fn defocus_is_estimated_and_undone_better_than_sharpening() {
    for (seed, sigma) in [(4u64, 1.3f32), (5, 1.8), (6, 2.4)] {
        let truth = clean(seed, Layout::Gray);
        let blurred = synth::defocus(&truth, sigma);
        let (blur, confidence) = estimate(&blurred);
        let Blur::Defocus { sigma: est } = blur else {
            panic!("seed {seed}: estimated {blur:?}")
        };
        assert!(
            (est - sigma).abs() <= 0.35 * sigma,
            "sigma {sigma}: estimated {est}"
        );
        assert!(confidence > 0.5);
        let (out, report) = deblur(&blurred, &global(1.0));
        assert!(report.applied);
        let (before, after) = (psnr(&truth, &blurred), psnr(&truth, &out));
        let sharpened = psnr(&truth, &baseline::sharpen(&blurred, sigma, 1.0));
        assert!(
            after >= before + 1.5,
            "sigma {sigma}: {before:.2} → {after:.2} dB"
        );
        assert!(
            after > sharpened,
            "sigma {sigma}: deconvolution {after:.2} vs sharpen {sharpened:.2} dB"
        );
        assert!(ssim(&truth, &out) > ssim(&truth, &blurred));
    }
}

#[test]
fn motion_blur_is_estimated_and_undone() {
    for (seed, length, angle) in [(7u64, 9.0f32, 0.0f32), (8, 11.0, 45.0), (9, 7.0, 90.0)] {
        let truth = clean(seed, Layout::Gray);
        let blurred = synth::motion(&truth, length, angle);
        let (blur, _) = estimate(&blurred);
        let Blur::Motion {
            length: l,
            angle: a,
        } = blur
        else {
            panic!("{length}@{angle}: estimated {blur:?}")
        };
        let da = ((a - angle).rem_euclid(180.0)).min((angle - a).rem_euclid(180.0));
        assert!(
            (l - length).abs() <= 2.5 && da <= 15.0,
            "{length}@{angle}: estimated {l}@{a}"
        );
        let (out, _) = deblur(&blurred, &global(1.0));
        let (before, after) = (psnr(&truth, &blurred), psnr(&truth, &out));
        assert!(
            after >= before + 1.5,
            "{length}@{angle}: {before:.2} → {after:.2} dB"
        );
    }
}

/// Worst excursion beyond the sharp page's range in a radius-3 neighbourhood, and how many
/// pixels leave it by more than 8 levels.
fn excursions(truth: &Raster, page: &Raster) -> (i32, usize) {
    let r = 3i64;
    let (mut worst, mut count) = (0i32, 0usize);
    for y in 0..truth.height as i64 {
        for x in 0..truth.width as i64 {
            let (mut lo, mut hi) = (255i32, 0i32);
            for dy in -r..=r {
                for dx in -r..=r {
                    let (sx, sy) = (
                        (x + dx).clamp(0, truth.width as i64 - 1) as u32,
                        (y + dy).clamp(0, truth.height as i64 - 1) as u32,
                    );
                    let v = truth.pixel(sx, sy)[0] as i32;
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
            }
            let v = page.pixel(x as u32, y as u32)[0] as i32;
            let e = (lo - v).max(v - hi).max(0);
            worst = worst.max(e);
            count += (e > 8) as usize;
        }
    }
    (worst, count)
}

#[test]
fn deblurred_pages_have_no_halos() {
    // A halo is a band the deblur adds beyond what the sharp page has nearby. Blur alone
    // already carries values past a sharp edge, so the measure is compared with the blurred
    // input; at most one pixel in a thousand may newly stray, and never by more than 24 levels.
    for (seed, blur) in [
        (10u64, Blur::Defocus { sigma: 2.0 }),
        (
            15,
            Blur::Motion {
                length: 9.0,
                angle: 30.0,
            },
        ),
    ] {
        let truth = clean(seed, Layout::Gray);
        let blurred = match blur {
            Blur::Defocus { sigma } => synth::defocus(&truth, sigma),
            Blur::Motion { length, angle } => synth::motion(&truth, length, angle),
            Blur::Sharp => unreachable!(),
        };
        let (out, report) = deblur(&blurred, &global(1.0));
        assert!(report.applied, "{blur:?}");
        let (bw, bc) = excursions(&truth, &blurred);
        let (ow, oc) = excursions(&truth, &out);
        let pixels = (truth.width * truth.height) as usize;
        // Isolated stray pixels are not a halo; a band along edges would be thousands.
        assert!(
            oc <= bc + pixels / 1000,
            "{blur:?}: {oc} pixels beyond 8 levels, blurred input {bc}, of {pixels}"
        );
        assert!(
            ow <= bw.max(24),
            "{blur:?}: worst excursion {ow} levels, blurred input {bw}"
        );
    }
}

#[test]
fn grey_alpha_and_colour_layouts_are_kept() {
    for layout in [Layout::Gray, Layout::GrayAlpha, Layout::Rgb, Layout::Rgba] {
        let mut truth = clean(11, layout);
        if layout.has_alpha() {
            let c = layout.channels();
            for (i, px) in truth.data.chunks_exact_mut(c).enumerate() {
                px[c - 1] = (i % 199) as u8;
            }
        }
        let blurred = synth::defocus(&truth, 1.8);
        let (out, report) = deblur(&blurred, &global(1.0));
        assert!(report.applied, "{layout:?}");
        assert_eq!(
            (out.width, out.height, out.layout),
            (truth.width, truth.height, layout)
        );
        if layout.has_alpha() {
            let c = layout.channels();
            assert!(
                blurred
                    .data
                    .chunks_exact(c)
                    .zip(out.data.chunks_exact(c))
                    .all(|(a, b)| a[c - 1] == b[c - 1])
            );
        }
        if layout.colors() == 3 {
            // Hue survives: a coloured page stays coloured.
            let chroma: u64 = out
                .data
                .chunks_exact(layout.channels())
                .map(|p| (p[0] as i32 - p[2] as i32).unsigned_abs() as u64)
                .sum();
            assert!(chroma > 0);
        }
        assert!(
            psnr(&truth, &out) > psnr(&truth, &blurred) + 1.0,
            "{layout:?}"
        );
    }
}

#[test]
fn strength_scales_the_effect() {
    let truth = clean(12, Layout::Gray);
    let blurred = synth::defocus(&truth, 1.8);
    let (zero, r0) = deblur(&blurred, &global(0.0));
    assert_eq!(zero, blurred);
    assert!(!r0.applied);
    let (half, _) = deblur(&blurred, &global(0.5));
    let (full, _) = deblur(&blurred, &global(1.0));
    let (b, h, f) = (
        psnr(&truth, &blurred),
        psnr(&truth, &half),
        psnr(&truth, &full),
    );
    assert!(b < h && h < f, "{b:.2} < {h:.2} < {f:.2}");
}

#[test]
fn local_scope_leaves_sharp_parts_alone() {
    let truth = clean(13, Layout::Gray);
    let blurred_all = synth::defocus(&truth, 2.0);
    // Left half blurred, right half sharp.
    let mut mixed = truth.clone();
    for y in 0..truth.height {
        for x in 0..truth.width / 2 {
            mixed
                .pixel_mut(x, y)
                .copy_from_slice(blurred_all.pixel(x, y));
        }
    }
    let (out, report) = deblur(
        &mixed,
        &DeblurSettings {
            strength: 1.0,
            scope: Scope::Local,
            auto: true,
        },
    );
    assert!(
        report.applied && report.tiles_applied < report.tiles,
        "{report:?}"
    );
    let right = Rect::new(truth.width * 3 / 4, 0, truth.width / 4, truth.height);
    let left = Rect::new(0, 0, truth.width / 3, truth.height);
    assert_eq!(
        psnr_in(&mixed, &out, right),
        f64::INFINITY,
        "the sharp quarter is untouched"
    );
    assert!(psnr_in(&truth, &out, left) > psnr_in(&truth, &mixed, left) + 1.0);
}

#[test]
fn an_area_scope_changes_nothing_outside_it() {
    let truth = clean(14, Layout::Rgb);
    let blurred = synth::defocus(&truth, 1.8);
    let area = Rect::new(100, 200, 300, 260);
    let (out, _) = deblur(
        &blurred,
        &DeblurSettings {
            strength: 1.0,
            scope: Scope::Area(area),
            auto: false,
        },
    );
    for y in 0..out.height {
        for x in 0..out.width {
            if !area.contains(x, y) {
                assert_eq!(out.pixel(x, y), blurred.pixel(x, y), "({x},{y})");
            }
        }
    }
    assert!(psnr_in(&truth, &out, area) > psnr_in(&truth, &blurred, area) + 1.0);
}

#[test]
fn painted_blur_next_to_crisp_detail_is_left_alone_under_auto() {
    // Art blurred on purpose (depth of field, glow, speed lines) with crisp lettering on top:
    // the page is not uniformly blurred, so automatic gating keeps it; an explicit request
    // still deblurs it.
    for (seed, blur) in [
        (7u64, Blur::Defocus { sigma: 2.5 }),
        (
            8,
            Blur::Motion {
                length: 15.0,
                angle: 0.0,
            },
        ),
    ] {
        let sharp = clean(seed, Layout::Rgb);
        let soft = match blur {
            Blur::Defocus { sigma } => synth::defocus(&sharp, sigma),
            Blur::Motion { length, angle } => synth::motion(&sharp, length, angle),
            Blur::Sharp => unreachable!(),
        };
        let mut page = soft.clone();
        for band in [60u32, 300, 560, 780] {
            for y in band..band + 60 {
                for x in 0..sharp.width {
                    let src = sharp.pixel(x, y).to_vec();
                    page.pixel_mut(x, y).copy_from_slice(&src);
                }
            }
        }
        let (out, report) = deblur(&page, &global(1.0));
        assert!(
            !report.applied,
            "seed {seed}: {:?} at {:.2}",
            report.estimate, report.confidence
        );
        assert_eq!(out, page);
        let (forced, report) = deblur(
            &page,
            &DeblurSettings {
                strength: 1.0,
                scope: Scope::Global,
                auto: false,
            },
        );
        assert!(
            report.applied && forced != page,
            "seed {seed}: explicit deblur skipped"
        );
    }
}
