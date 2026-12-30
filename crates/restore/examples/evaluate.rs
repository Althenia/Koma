//! Held-out evaluation of detection, deblur and upscaling baselines.
//!
//! ```sh
//! cargo run --release -p koma-restore --example evaluate -- <pepper-carrot-dir> <out-dir> [detect|deblur] [first-seed]
//! ```
//!
//! `<pepper-carrot-dir>` holds the pages listed in `crates/restore/eval/peppercarrot.sha256`
//! (fetch them with `curl` from the listed URLs and check with `shasum -a 256 -c`). Results are
//! printed as Markdown; native-resolution crops for inspection go to `<out-dir>`. `detect` or
//! `deblur` runs one half only; `first-seed` (1000 for run 1, 3000 for run 2) picks the
//! synthetic pages, with look-alikes 1000 seeds above it. Pass an empty string to run both
//! halves with a seed: `evaluate -- pages out "" 3000`.

use koma_restore::deblur::{self, Blur};
use koma_restore::metrics::{psnr, ssim};
use koma_restore::synth::{self, Fill, Rng, Truth};
use koma_restore::*;
use std::path::{Path, PathBuf};
use std::time::Instant;

const W: u32 = 720;
const H: u32 = 1000;

fn gray(page: &Raster) -> Raster {
    let l = page.luma();
    let mut g = Raster::new(page.width, page.height, Layout::Gray);
    for (d, v) in g.data.iter_mut().zip(&l.data) {
        *d = (v * 255.0).round() as u8;
    }
    g
}

/// Picks a blob centre with the most detail, away from page edges.
fn site(page: &Raster, rng: &mut Rng, radius: f32, avoid: &[Mask]) -> Option<(f32, f32)> {
    let l = page.luma();
    let mut best: Option<(f32, f32, f32)> = None;
    for _ in 0..40 {
        let cx = rng.range(radius + 20.0, page.width as f32 - radius - 20.0);
        let cy = rng.range(radius + 20.0, page.height as f32 - radius - 20.0);
        let probe = Mask::from_rect(
            page.width,
            page.height,
            Rect::new(
                (cx - radius * 1.5) as u32,
                (cy - radius * 1.5) as u32,
                (radius * 3.0) as u32,
                (radius * 3.0) as u32,
            ),
        );
        if avoid.iter().any(|m| m.intersection_area(&probe) > 0) {
            continue;
        }
        let mut detail = 0.0;
        let (x0, y0) = ((cx - radius) as usize, (cy - radius) as usize);
        for y in (y0..y0 + (2.0 * radius) as usize).step_by(2) {
            for x in (x0..x0 + (2.0 * radius) as usize).step_by(2) {
                detail += (l.at(x + 1, y) - l.at(x, y)).abs() + (l.at(x, y + 1) - l.at(x, y)).abs();
            }
        }
        if best.is_none_or(|b| detail > b.0) {
            best = Some((detail, cx, cy));
        }
    }
    best.map(|b| (b.1, b.2))
}

/// Mosaics on a page at the most detailed places.
fn add_mosaics(
    page: &Raster,
    seed: u64,
    cells: &[u32],
    radius: (f32, f32),
) -> (Raster, Vec<Truth>) {
    let mut rng = Rng::new(seed);
    let mut out = page.clone();
    let mut truths: Vec<Truth> = Vec::new();
    for &cell in cells {
        let r = rng.range(radius.0, radius.1);
        let avoid: Vec<Mask> = truths.iter().map(|t| t.cells.clone()).collect();
        let Some((cx, cy)) = site(&out, &mut rng, r, &avoid) else {
            continue;
        };
        let blob = synth::blob(&mut rng, cx, cy, r, page.width, page.height);
        let phase = (rng.int(0, cell), rng.int(0, cell));
        let (p, t) = synth::mosaic(&out, &blob, cell, phase);
        if t.changed.is_empty() {
            continue;
        }
        out = p;
        truths.push(t);
    }
    (out, truths)
}

#[derive(Default, Clone, Copy)]
struct Tally {
    /// Unmatched predictions that overlap a true mosaic (split or partial) and that do not.
    fp_touching: usize,
    fp_away: usize,
    fp_auto: usize,
    pages: usize,
    truth: usize,
    predicted: usize,
    tp: usize,
    auto_tp: usize,
    iou_sum: f64,
    ms: f64,
    any: usize,
    any_auto: usize,
}

impl Tally {
    fn add(&mut self, d: &Detection, truths: &[Truth], ms: f64) {
        self.pages += 1;
        self.truth += truths.len();
        self.predicted += d.regions.len();
        self.ms += ms;
        self.any += !d.regions.is_empty() as usize;
        self.any_auto += d.regions.iter().any(|r| r.review == Review::Auto) as usize;
        let mut used = vec![false; d.regions.len()];
        for t in truths {
            let best = d
                .regions
                .iter()
                .enumerate()
                .filter(|(i, _)| !used[*i])
                .map(|(i, r)| (i, t.iou(&r.mask)))
                .max_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((i, iou)) = best
                && iou >= 0.5
            {
                used[i] = true;
                self.tp += 1;
                self.iou_sum += iou;
                self.auto_tp += (d.regions[i].review == Review::Auto) as usize;
            }
        }
        for (i, r) in d.regions.iter().enumerate() {
            if used[i] {
                continue;
            }
            if truths
                .iter()
                .any(|t| t.cells.intersection_area(&r.mask) > 0)
            {
                self.fp_touching += 1;
            } else {
                self.fp_away += 1;
            }
            self.fp_auto += (r.review == Review::Auto) as usize;
        }
    }

    fn row(&self, name: &str) -> String {
        let fp = self.predicted - self.tp;
        let fn_ = self.truth - self.tp;
        let precision = if self.predicted == 0 {
            1.0
        } else {
            self.tp as f64 / self.predicted as f64
        };
        let recall = if self.truth == 0 {
            1.0
        } else {
            self.tp as f64 / self.truth as f64
        };
        let iou = if self.tp == 0 {
            0.0
        } else {
            self.iou_sum / self.tp as f64
        };
        let auto = if self.tp == 0 {
            0.0
        } else {
            self.auto_tp as f64 / self.tp as f64
        };
        format!(
            "| {name} | {} | {} | {} | {} | {fp} | {fn_} | {precision:.3} ({}/{}) | {recall:.3} ({}/{}) | {iou:.3} | {:.0} % ({}/{}) | {:.0} |",
            self.pages,
            self.truth,
            self.predicted,
            self.tp,
            self.tp,
            self.predicted,
            self.tp,
            self.truth,
            auto * 100.0,
            self.auto_tp,
            self.tp,
            self.ms / self.pages.max(1) as f64
        )
    }

    fn clean_row(&self, name: &str) -> String {
        format!(
            "| {name} | {} | {} | {} | {:.0} |",
            self.pages,
            self.any,
            self.any_auto,
            self.ms / self.pages.max(1) as f64
        )
    }
}

fn detect(page: &Raster) -> (Detection, f64) {
    let t = Instant::now();
    let d = Detector::default().detect(page);
    (d, t.elapsed().as_secs_f64() * 1000.0)
}

fn overlay(page: &Raster, d: &Detection, truths: &[Truth], path: &Path) {
    let mut img = page.to_image().to_rgb8();
    for y in 0..page.height {
        for x in 0..page.width {
            let t = truths.iter().any(|m| m.changed.get(x, y));
            let tc = truths.iter().any(|m| m.cells.get(x, y));
            let dd = d.regions.iter().any(|r| r.mask.get(x, y));
            let p = img.get_pixel_mut(x, y);
            if t && !dd {
                p.0 = [255, p.0[1] / 2, p.0[2] / 2];
            } else if dd && !tc {
                p.0 = [p.0[0] / 2, 255, p.0[2] / 2];
            }
        }
    }
    let boxes: Vec<Rect> = truths
        .iter()
        .filter_map(|t| t.cells.bounds())
        .chain(d.regions.iter().map(|r| r.bounds))
        .collect();
    let Some(first) = boxes.first() else { return };
    let b = boxes
        .iter()
        .fold(*first, |a, r| a.union(r))
        .pad(24, page.width, page.height);
    image::imageops::crop_imm(&img, b.x, b.y, b.width, b.height)
        .to_image()
        .save(path)
        .expect("crop saves");
}

fn crop_save(page: &Raster, r: Rect, path: &Path) {
    page.crop(r)
        .expect("crop")
        .to_image()
        .save(path)
        .expect("crop saves");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let pepper = PathBuf::from(args.get(1).expect("pepper-carrot dir"));
    let out = PathBuf::from(args.get(2).expect("out dir"));
    let only = args.get(3).cloned().unwrap_or_default();
    // Synthetic seeds start here: run 1 used 1000, run 2 uses 3000.
    let first: u64 = args
        .get(4)
        .map(|v| v.parse().expect("seed base"))
        .unwrap_or(1000);
    std::fs::create_dir_all(&out).expect("out dir");
    let mut names: Vec<PathBuf> = std::fs::read_dir(&pepper)
        .expect("pages")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "jpg"))
        .collect();
    names.sort();
    let real: Vec<Raster> = names
        .iter()
        .map(|p| Raster::decode(&std::fs::read(p).expect("read")).expect("decode"))
        .collect();
    println!("Pepper&Carrot pages: {}", real.len());

    if only != "deblur" {
        detection(&real, &out, first);
    }
    if only == "detect" {
        return;
    }
    deblur_and_baselines(&real, &out, first);
}

fn detection(real: &[Raster], out: &Path, first: u64) {
    // ---- Detection ----
    let cells_syn = [8u32, 12, 16, 24, 32, 40];
    let mut fam: Vec<(&str, Tally)> = vec![
        ("Synthetic mosaic", Tally::default()),
        ("Synthetic mosaic + JPEG", Tally::default()),
        ("Synthetic mosaic + resize + JPEG", Tally::default()),
        ("P&C colour mosaic", Tally::default()),
        ("P&C grey mosaic", Tally::default()),
        ("P&C mosaic + JPEG 75", Tally::default()),
        ("P&C mosaic + resize 0.75 + JPEG 85", Tally::default()),
    ];
    let mut clean: Vec<(&str, Tally)> = vec![
        ("Synthetic clean", Tally::default()),
        ("Synthetic clean + JPEG 10/20/35", Tally::default()),
        ("Look-alike pages", Tally::default()),
        ("P&C clean colour", Tally::default()),
        ("P&C clean grey", Tally::default()),
    ];
    let mut failures: Vec<String> = Vec::new();
    for seed in first..first + 48 {
        let color = seed % 2 == 0;
        let base = synth::page(seed, W, H, color).canvas.to_raster(if color {
            Layout::Rgb
        } else {
            Layout::Gray
        });
        let mut rng = Rng::new(seed);
        let n = 1 + (seed % 3) as usize;
        let cells: Vec<u32> = (0..n).map(|_| cells_syn[rng.int(0, 6) as usize]).collect();
        let (m, truths) = add_mosaics(&base, seed * 31, &cells, (45.0, 110.0));
        let (d, ms) = detect(&m);
        fam[0].1.add(&d, &truths, ms);
        if seed < first + 4 {
            overlay(&m, &d, &truths, &out.join(format!("detect-syn-{seed}.png")));
        }
        let before = fam[0].1.tp;
        let _ = before;
        let q = [60u8, 75, 90][(seed % 3) as usize];
        let mj = synth::jpeg(&m, q);
        let (d, ms) = detect(&mj);
        fam[1].1.add(&d, &truths, ms);
        let f = [0.6f32, 0.7, 0.83][(seed % 3) as usize];
        let mut rs = Vec::new();
        let mut small = m.clone();
        for (i, t) in truths.iter().enumerate() {
            let (p, tt) = synth::resize(&m, t, f);
            if i == 0 {
                small = p;
            }
            rs.push(tt);
        }
        let small = synth::jpeg(&small, 85);
        let (d, ms) = detect(&small);
        let missed = rs.len() - {
            let mut t = Tally::default();
            t.add(&d, &rs, 0.0);
            t.tp
        };
        if missed > 0 {
            failures.push(format!(
                "synthetic seed {seed} resize {f}: {missed} of {} missed",
                rs.len()
            ));
        }
        fam[2].1.add(&d, &rs, ms);
        let (d, ms) = detect(&base);
        clean[0].1.add(&d, &[], ms);
        if !d.regions.is_empty() {
            failures.push(format!(
                "synthetic clean seed {seed}: {} regions",
                d.regions.len()
            ));
            overlay(&base, &d, &[], &out.join(format!("fp-syn-{seed}.png")));
        }
        let qj = [10u8, 20, 35][(seed % 3) as usize];
        let (d, ms) = detect(&synth::jpeg(&base, qj));
        clean[1].1.add(&d, &[], ms);
        if !d.regions.is_empty() {
            failures.push(format!(
                "synthetic clean seed {seed} JPEG {qj}: {} regions ({} Auto)",
                d.regions.len(),
                d.regions
                    .iter()
                    .filter(|r| r.review == Review::Auto)
                    .count()
            ));
        }
    }
    let fills = [
        Fill::Screentone,
        Fill::AlignedHalftone,
        Fill::LineTone,
        Fill::Checker,
        Fill::Bricks,
        Fill::Lettering,
        Fill::Gradient,
        Fill::Blank,
    ];
    for i in 0..24u64 {
        let fill = fills[(i % 8) as usize];
        let color = i % 3 == 1;
        let page = synth::page_of(first + 1000 + i, W, H, color, fill)
            .canvas
            .to_raster(if color { Layout::Rgb } else { Layout::Gray });
        let (d, ms) = detect(&page);
        clean[2].1.add(&d, &[], ms);
        if !d.regions.is_empty() {
            failures.push(format!(
                "look-alike {fill:?} seed {}: {} regions",
                first + 1000 + i,
                d.regions.len()
            ));
            overlay(&page, &d, &[], &out.join(format!("fp-look-{i}.png")));
        }
    }
    let cells_real = [10u32, 14, 20, 28];
    for (i, page) in real.iter().enumerate() {
        let cells: Vec<u32> = (0..1 + i % 2).map(|k| cells_real[(i + k) % 4]).collect();
        let (m, truths) = add_mosaics(page, 5000 + i as u64, &cells, (70.0, 130.0));
        let (d, ms) = detect(&m);
        fam[3].1.add(&d, &truths, ms);
        if i < 4 {
            overlay(&m, &d, &truths, &out.join(format!("detect-pc-{i}.png")));
        }
        let mg = gray(&m);
        let (d, ms) = detect(&mg);
        fam[4].1.add(&d, &truths, ms);
        let (d, ms) = detect(&synth::jpeg(&m, 75));
        fam[5].1.add(&d, &truths, ms);
        let mut rs = Vec::new();
        let mut small = m.clone();
        for (k, t) in truths.iter().enumerate() {
            let (p, tt) = synth::resize(&m, t, 0.75);
            if k == 0 {
                small = p;
            }
            rs.push(tt);
        }
        let (d, ms) = detect(&synth::jpeg(&small, 85));
        fam[6].1.add(&d, &rs, ms);
        for (k, (pg, label)) in [(page.clone(), "colour"), (gray(page), "grey")]
            .into_iter()
            .enumerate()
        {
            let (d, ms) = detect(&pg);
            clean[3 + k].1.add(&d, &[], ms);
            if !d.regions.is_empty() {
                failures.push(format!(
                    "P&C clean {label} page {i}: {} regions ({} Auto)",
                    d.regions.len(),
                    d.regions
                        .iter()
                        .filter(|r| r.review == Review::Auto)
                        .count()
                ));
                overlay(&pg, &d, &[], &out.join(format!("fp-pc-{label}-{i}.png")));
            }
        }
    }
    println!("\n### Detection on mosaicked pages\n");
    println!(
        "| Family | Pages | True regions | Predicted | Matched | FP | FN | Precision | Recall | Mean IoU | Auto | ms/page |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |");
    let mut total = Tally::default();
    for (name, t) in &fam {
        println!("{}", t.row(name));
        total.pages += t.pages;
        total.truth += t.truth;
        total.predicted += t.predicted;
        total.tp += t.tp;
        total.auto_tp += t.auto_tp;
        total.iou_sum += t.iou_sum;
        total.ms += t.ms;
    }
    println!("{}", total.row("**All**"));
    let (touch, away, fauto): (usize, usize, usize) = fam.iter().fold((0, 0, 0), |a, (_, t)| {
        (a.0 + t.fp_touching, a.1 + t.fp_away, a.2 + t.fp_auto)
    });
    println!(
        "\nUnmatched predictions: {touch} overlap a true mosaic (split or partial), {away} lie elsewhere; {fauto} of them were Auto."
    );
    println!("\n### Detection on clean pages\n");
    println!("| Family | Pages | With any region | With an Auto region | ms/page |");
    println!("| --- | --- | --- | --- | --- |");
    let mut ct = Tally::default();
    for (name, t) in &clean {
        println!("{}", t.clean_row(name));
        ct.pages += t.pages;
        ct.any += t.any;
        ct.any_auto += t.any_auto;
        ct.ms += t.ms;
    }
    println!("{}", ct.clean_row("**All**"));
    println!("\nMisses and false positives:\n");
    for f in &failures {
        println!("- {f}");
    }
}

fn deblur_and_baselines(real: &[Raster], out: &Path, first: u64) {
    // ---- Deblur ----
    println!("\n### Deblur\n");
    println!(
        "| Set | Blur | Pages | Estimate (median) | Blurred PSNR / SSIM | Sharpen-only PSNR / SSIM | Deblurred PSNR / SSIM | Gain over blurred | Pages improved |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- | --- | --- |");
    let syn_sharp: Vec<Raster> = (first..first + 12)
        .map(|s| {
            synth::page(s, W, H, s % 2 == 0)
                .canvas
                .to_raster(if s % 2 == 0 {
                    Layout::Rgb
                } else {
                    Layout::Gray
                })
        })
        .collect();
    let sets: Vec<(&str, &[Raster])> = vec![("Synthetic", &syn_sharp), ("P&C", real)];
    let blurs = [
        Blur::Defocus { sigma: 1.5 },
        Blur::Defocus { sigma: 2.5 },
        Blur::Motion {
            length: 9.0,
            angle: 30.0,
        },
    ];
    let settings = DeblurSettings {
        strength: 1.0,
        scope: Scope::Global,
        auto: true,
    };
    let mut gating = (0usize, 0usize);
    let mut deblur_ms = Vec::new();
    for (set, pages) in &sets {
        for (i, page) in pages.iter().enumerate() {
            let (o, rep) = deblur::deblur(page, &settings);
            gating.0 += 1;
            gating.1 += (o == *page) as usize;
            if o != *page {
                println!(
                    "Gating changed sharp {set} page {i}: estimate {:?}, confidence {:.2}",
                    rep.estimate, rep.confidence
                );
            }
        }
        for blur in blurs {
            let (mut b_p, mut b_s, mut s_p, mut s_s, mut d_p, mut d_s, mut better) =
                (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0);
            let mut ests: Vec<String> = Vec::new();
            let mut spreads: Vec<f32> = Vec::new();
            for (i, truth) in pages.iter().enumerate() {
                let blurred = match blur {
                    Blur::Defocus { sigma } => synth::defocus(truth, sigma),
                    Blur::Motion { length, angle } => synth::motion(truth, length, angle),
                    Blur::Sharp => unreachable!(),
                };
                let t = Instant::now();
                let (o, rep) = deblur::deblur(&blurred, &settings);
                deblur_ms.push((
                    truth.width * truth.height,
                    t.elapsed().as_secs_f64() * 1000.0,
                ));
                let sharp = baseline::sharpen(&blurred, 1.5, 1.0);
                let (bp, sp, dp) = (psnr(truth, &blurred), psnr(truth, &sharp), psnr(truth, &o));
                b_p += bp;
                s_p += sp;
                d_p += dp;
                b_s += ssim(truth, &blurred);
                s_s += ssim(truth, &sharp);
                d_s += ssim(truth, &o);
                better += (dp > bp) as usize;
                spreads.push(rep.estimate.spread());
                ests.push(format!("{:?}", rep.estimate));
                if *set == "P&C" && i == 0 {
                    let r = Rect::new(truth.width / 3, truth.height / 3, 320, 320);
                    let tag = match blur {
                        Blur::Defocus { sigma } => format!("defocus{sigma}"),
                        Blur::Motion { length, .. } => format!("motion{length}"),
                        Blur::Sharp => String::new(),
                    };
                    crop_save(truth, r, &out.join(format!("deblur-pc-{tag}-0-sharp.png")));
                    crop_save(
                        &blurred,
                        r,
                        &out.join(format!("deblur-pc-{tag}-1-blurred.png")),
                    );
                    crop_save(
                        &sharp,
                        r,
                        &out.join(format!("deblur-pc-{tag}-2-sharpen.png")),
                    );
                    crop_save(&o, r, &out.join(format!("deblur-pc-{tag}-3-deblurred.png")));
                }
            }
            let n = pages.len() as f64;
            spreads.sort_by(f32::total_cmp);
            ests.sort();
            let median = &ests[ests.len() / 2];
            println!(
                "| {set} | {blur:?} | {} | {median} | {:.2} dB / {:.3} | {:.2} dB / {:.3} | {:.2} dB / {:.3} | {:+.2} dB / {:+.3} | {better}/{} |",
                pages.len(),
                b_p / n,
                b_s / n,
                s_p / n,
                s_s / n,
                d_p / n,
                d_s / n,
                (d_p - b_p) / n,
                (d_s - b_s) / n,
                pages.len()
            );
        }
    }
    println!(
        "\nSharp pages left byte-identical under automatic gating: {}/{}.",
        gating.1, gating.0
    );
    let mpx: f64 = deblur_ms
        .iter()
        .map(|(px, ms)| ms / (*px as f64 / 1e6))
        .sum::<f64>()
        / deblur_ms.len() as f64;
    println!("Mean deblur time: {mpx:.0} ms per megapixel (this machine, release build).");

    // ---- Upscaling baselines ----
    println!("\n### Upscaling baselines\n");
    println!("| Set | Scale | Pages | Bicubic PSNR / SSIM | Bicubic + sharpen PSNR / SSIM |");
    println!("| --- | --- | --- | --- | --- |");
    for (set, pages) in &sets {
        for f in [2u32, 4] {
            let (mut bp, mut bs, mut sp, mut ss) = (0.0, 0.0, 0.0, 0.0);
            for truth in pages.iter() {
                let small = baseline::reduce(truth, f);
                let target = truth
                    .crop(Rect::new(0, 0, small.width * f, small.height * f))
                    .expect("crop");
                let up = baseline::bicubic(&small, f);
                let sh = baseline::sharpen(&up, f as f32 * 0.5, 0.8);
                bp += psnr(&target, &up);
                bs += ssim(&target, &up);
                sp += psnr(&target, &sh);
                ss += ssim(&target, &sh);
            }
            let n = pages.len() as f64;
            println!(
                "| {set} | {f}× | {} | {:.2} dB / {:.3} | {:.2} dB / {:.3} |",
                pages.len(),
                bp / n,
                bs / n,
                sp / n,
                ss / n
            );
        }
    }

    // ---- Order on mixed defects ----
    println!("\n### Order on mixed defects\n");
    let mut detect_first = Tally::default();
    let mut after = Tally::default();
    for seed in first..first + 12 {
        let color = seed % 2 == 0;
        let base = synth::page(seed, W, H, color).canvas.to_raster(if color {
            Layout::Rgb
        } else {
            Layout::Gray
        });
        let (m, truths) = add_mosaics(&base, seed * 77, &[16], (60.0, 110.0));
        let mixed = synth::defocus(&m, 1.2);
        let (d, ms) = detect(&mixed);
        detect_first.add(&d, &truths, ms);
        let (db, _) = deblur::deblur(
            &mixed,
            &DeblurSettings {
                strength: 1.0,
                scope: Scope::Global,
                auto: false,
            },
        );
        let (d, ms) = detect(&db);
        after.add(&d, &truths, ms);
    }
    println!("| Order | Pages | True regions | Matched | Predicted | Mean IoU |");
    println!("| --- | --- | --- | --- | --- | --- |");
    for (name, t) in [
        ("Detect first (Koma's order)", detect_first),
        ("Deblur first", after),
    ] {
        println!(
            "| {name} | {} | {} | {} | {} | {:.3} |",
            t.pages,
            t.truth,
            t.tp,
            t.predicted,
            if t.tp == 0 {
                0.0
            } else {
                t.iou_sum / t.tp as f64
            }
        );
    }
}
