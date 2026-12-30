//! Held-out evaluation of the runtime's detection and deblur models, and the upscaling baselines.
//!
//! Three steps, so the models run through Koma's own runtime path:
//!
//! ```sh
//! # 1. Pages and truth for one run (run 1: seed 1000, run 2: 3000, run 3: 6000).
//! cargo run --release -p koma-restore --example evaluate -- generate <pepper-carrot-dir> <run-dir> <first-seed> [mosaic-seed]
//! # 2. The runtime's detect and deblur jobs over <run-dir>/detect/pages and <run-dir>/deblur/pages,
//! #    one result per page with the page's stem (scripts/restore/check, owned by the runtime).
//! # 3. Scores.
//! cargo run --release -p koma-restore --example evaluate -- detect <run-dir> <results> [auto] [review]
//! cargo run --release -p koma-restore --example evaluate -- sweep <results-of-run-dir>...
//! cargo run --release -p koma-restore --example evaluate -- deblur <run-dir> <results>
//! ```
//!
//! `<pepper-carrot-dir>` holds the pages listed in `crates/restore/eval/peppercarrot*.sha256`
//! (fetch them with `curl` from the listed URLs and check with `shasum -a 256 -c`). Synthetic
//! pages use seeds from `first-seed`, look-alikes 1000 above it; mosaics on Pepper&Carrot pages
//! use seeds `mosaic-seed` + page (5000 unless given; runs 1 and 2 used 5000). `sweep` takes `<run-dir>=<results>` pairs and prints the totals over a
//! grid of Auto and review thresholds; it is for choosing them on tuning runs only. Scores
//! print as Markdown; overlays and native-resolution crops go to `<results>/inspect`.

use koma_restore::detect::ModelOutput;
use koma_restore::metrics::{psnr, ssim};
use koma_restore::synth::{self, Fill, Rng, Truth};
use koma_restore::*;
use std::path::{Path, PathBuf};

const W: u32 = 720;
const H: u32 = 1000;

/// Detection families with mosaics, in report order.
const FAMILIES: [&str; 7] = [
    "Synthetic mosaic",
    "Synthetic mosaic + JPEG",
    "Synthetic mosaic + resize + JPEG",
    "P&C colour mosaic",
    "P&C grey mosaic",
    "P&C mosaic + JPEG 75",
    "P&C mosaic + resize 0.75 + JPEG 85",
];
/// Detection families without mosaics, in report order.
const CLEAN: [&str; 5] = [
    "Synthetic clean",
    "Synthetic clean + JPEG 10/20/35",
    "Look-alike pages",
    "P&C clean colour",
    "P&C clean grey",
];
/// The compositing margin: the default feather width.
const MARGIN: u32 = 4;
/// The mixed-defect family: a mosaic, then defocus σ 1.2. Reported apart from the totals.
const MIXED: &str = "Mosaic then defocus σ 1.2";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize, what: &str| -> String {
        args.get(i)
            .cloned()
            .unwrap_or_else(|| panic!("missing {what}"))
    };
    match arg(0, "step").as_str() {
        "generate" => {
            let first: u64 = arg(3, "first seed").parse().expect("seed");
            generate(
                Path::new(&arg(1, "pages")),
                Path::new(&arg(2, "run dir")),
                first,
                args.get(4)
                    .map_or(5000, |v| v.parse().expect("mosaic seed")),
            );
        }
        "detect" => {
            let auto = args
                .get(3)
                .map_or(DetectSettings::default().auto, |v| v.parse().expect("auto"));
            let review = args.get(4).map_or(DetectSettings::default().review, |v| {
                v.parse().expect("review")
            });
            let cases = load_detect(Path::new(&arg(1, "run dir")), Path::new(&arg(2, "results")));
            report_detect(&cases, &DetectSettings { auto, review });
            inspect_detect(
                &cases,
                &DetectSettings { auto, review },
                Path::new(&arg(2, "results")),
            );
        }
        "sweep" => {
            let mut cases = Vec::new();
            for pair in &args[1..] {
                let (run, res) = pair.split_once('=').expect("<run-dir>=<results>");
                cases.extend(load_detect(Path::new(run), Path::new(res)));
            }
            sweep(&cases);
        }
        // Simulated detector for checking this harness: the truth itself, as a runtime result.
        "oracle" => oracle(Path::new(&arg(1, "run dir")), Path::new(&arg(2, "results"))),
        "deblur" => deblur_scores(Path::new(&arg(1, "run dir")), Path::new(&arg(2, "results"))),
        other => panic!("unknown step {other}"),
    }
}

// ---------------------------------------------------------------- generation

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

fn save(page: &Raster, path: &Path) {
    std::fs::write(path, page.encode_png().expect("encode")).expect("write");
}

fn save_mask(m: &Mask, path: &Path) {
    image::GrayImage::from_raw(m.width, m.height, m.to_page())
        .expect("mask image")
        .save(path)
        .expect("write mask");
}

/// Writes the page for the runtime and its truth for scoring.
struct Writer {
    dir: PathBuf,
    cases: Vec<String>,
}

impl Writer {
    fn new(dir: PathBuf) -> Self {
        std::fs::create_dir_all(dir.join("pages")).expect("pages dir");
        std::fs::create_dir_all(dir.join("truth")).expect("truth dir");
        Self {
            dir,
            cases: Vec::new(),
        }
    }

    fn detect(&mut self, case: &str, family: &str, page: &Raster, truths: &[Truth]) {
        save(page, &self.dir.join("pages").join(format!("{case}.png")));
        for (k, t) in truths.iter().enumerate() {
            let truth = self.dir.join("truth");
            save_mask(&t.cells, &truth.join(format!("{case}.{k}.cells.png")));
            save_mask(&t.changed, &truth.join(format!("{case}.{k}.changed.png")));
        }
        self.cases
            .push(format!("{case}\t{family}\t{}", truths.len()));
    }

    fn deblur(&mut self, case: &str, set: &str, blur: &str, input: &Raster, sharp: &Raster) {
        save(input, &self.dir.join("pages").join(format!("{case}.png")));
        save(sharp, &self.dir.join("truth").join(format!("{case}.png")));
        self.cases.push(format!("{case}\t{set}\t{blur}"));
    }

    fn finish(self) {
        let mut text = self.cases.join("\n");
        text.push('\n');
        std::fs::write(self.dir.join("cases.tsv"), text).expect("cases");
    }
}

fn generate(pepper: &Path, run: &Path, first: u64, mosaic_seed: u64) {
    let mut names: Vec<PathBuf> = std::fs::read_dir(pepper)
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
    let synthetic = |seed: u64| {
        let color = seed % 2 == 0;
        synth::page(seed, W, H, color).canvas.to_raster(if color {
            Layout::Rgb
        } else {
            Layout::Gray
        })
    };

    // ---- Detection ----
    let mut d = Writer::new(run.join("detect"));
    let cells_syn = [8u32, 12, 16, 24, 32, 40];
    for seed in first..first + 48 {
        let base = synthetic(seed);
        let mut rng = Rng::new(seed);
        let n = 1 + (seed % 3) as usize;
        let cells: Vec<u32> = (0..n).map(|_| cells_syn[rng.int(0, 6) as usize]).collect();
        let (m, truths) = add_mosaics(&base, seed * 31, &cells, (45.0, 110.0));
        d.detect(&format!("s{seed}-m"), FAMILIES[0], &m, &truths);
        let q = [60u8, 75, 90][(seed % 3) as usize];
        d.detect(
            &format!("s{seed}-mj"),
            FAMILIES[1],
            &synth::jpeg(&m, q),
            &truths,
        );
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
        d.detect(
            &format!("s{seed}-mr"),
            FAMILIES[2],
            &synth::jpeg(&small, 85),
            &rs,
        );
        d.detect(&format!("s{seed}-c"), CLEAN[0], &base, &[]);
        let qj = [10u8, 20, 35][(seed % 3) as usize];
        d.detect(
            &format!("s{seed}-cj"),
            CLEAN[1],
            &synth::jpeg(&base, qj),
            &[],
        );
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
        let seed = first + 1000 + i;
        let page = synth::page_of(seed, W, H, color, fill)
            .canvas
            .to_raster(if color { Layout::Rgb } else { Layout::Gray });
        d.detect(&format!("l{seed}"), CLEAN[2], &page, &[]);
    }
    let cells_real = [10u32, 14, 20, 28];
    for (i, page) in real.iter().enumerate() {
        let cells: Vec<u32> = (0..1 + i % 2).map(|k| cells_real[(i + k) % 4]).collect();
        let (m, truths) = add_mosaics(page, mosaic_seed + i as u64, &cells, (70.0, 130.0));
        d.detect(&format!("p{i:02}-m"), FAMILIES[3], &m, &truths);
        d.detect(&format!("p{i:02}-mg"), FAMILIES[4], &gray(&m), &truths);
        d.detect(
            &format!("p{i:02}-mj"),
            FAMILIES[5],
            &synth::jpeg(&m, 75),
            &truths,
        );
        let mut rs = Vec::new();
        let mut small = m.clone();
        for (k, t) in truths.iter().enumerate() {
            let (p, tt) = synth::resize(&m, t, 0.75);
            if k == 0 {
                small = p;
            }
            rs.push(tt);
        }
        d.detect(
            &format!("p{i:02}-mr"),
            FAMILIES[6],
            &synth::jpeg(&small, 85),
            &rs,
        );
        d.detect(&format!("p{i:02}-c"), CLEAN[3], page, &[]);
        d.detect(&format!("p{i:02}-cg"), CLEAN[4], &gray(page), &[]);
    }
    for seed in first..first + 12 {
        let (m, truths) = add_mosaics(&synthetic(seed), seed * 77, &[16], (60.0, 110.0));
        d.detect(
            &format!("x{seed}"),
            MIXED,
            &synth::defocus(&m, 1.2),
            &truths,
        );
    }
    println!("Detection pages: {}", d.cases.len());
    d.finish();

    // ---- Deblur ----
    let mut b = Writer::new(run.join("deblur"));
    let syn: Vec<Raster> = (first..first + 12).map(synthetic).collect();
    for (set, pages) in [("Synthetic", &syn[..]), ("P&C", &real[..])] {
        let tag = if set == "P&C" { "p" } else { "s" };
        for (i, sharp) in pages.iter().enumerate() {
            b.deblur(&format!("{tag}{i:02}-sharp"), set, "Sharp", sharp, sharp);
            for (name, blurred) in [
                ("Defocus σ 1.5", synth::defocus(sharp, 1.5)),
                ("Defocus σ 2.5", synth::defocus(sharp, 2.5)),
                ("Motion 9 px at 30°", synth::motion(sharp, 9.0, 30.0)),
            ] {
                let short = match name.as_bytes()[0] {
                    b'M' => "m9",
                    _ if name.ends_with("1.5") => "d15",
                    _ => "d25",
                };
                b.deblur(&format!("{tag}{i:02}-{short}"), set, name, &blurred, sharp);
            }
        }
    }
    println!("Deblur pages: {}", b.cases.len());
    b.finish();

    upscale_baselines(&[("Synthetic", &syn), ("P&C", &real)]);
}

fn upscale_baselines(sets: &[(&str, &[Raster])]) {
    println!("\n### Upscaling baselines\n");
    println!("| Set | Scale | Pages | Bicubic PSNR / SSIM | Bicubic + sharpen PSNR / SSIM |");
    println!("| --- | --- | --- | --- | --- |");
    for (set, pages) in sets {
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
}

// ---------------------------------------------------------------- detection scores

struct Case {
    run: PathBuf,
    name: String,
    family: String,
    truths: Vec<Truth>,
    output: ModelOutput,
}

fn read_mask(path: &Path) -> Mask {
    let img = image::open(path).expect("truth mask").to_luma8();
    Mask::from_page(img.width(), img.height(), img.as_raw())
}

fn load_detect(run: &Path, results: &Path) -> Vec<Case> {
    let list = std::fs::read_to_string(run.join("detect/cases.tsv")).expect("cases.tsv");
    let mut cases = Vec::new();
    let mut missing = Vec::new();
    for line in list.lines() {
        let mut f = line.split('\t');
        let (name, family, n) = (
            f.next().expect("case").to_string(),
            f.next().expect("family").to_string(),
            f.next().expect("count").parse::<usize>().expect("count"),
        );
        let truths = (0..n)
            .map(|k| {
                let truth = run.join("detect/truth");
                Truth {
                    cells: read_mask(&truth.join(format!("{name}.{k}.cells.png"))),
                    changed: read_mask(&truth.join(format!("{name}.{k}.changed.png"))),
                }
            })
            .collect();
        match ModelOutput::read(&results.join(format!("{name}.json"))) {
            Ok(output) => cases.push(Case {
                run: run.to_path_buf(),
                name,
                family,
                truths,
                output,
            }),
            Err(e) => missing.push(format!("{name}: {e}")),
        }
    }
    assert!(
        missing.is_empty(),
        "{} pages have no usable result:\n{}",
        missing.len(),
        missing.join("\n")
    );
    cases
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
    /// IoU of the same matches after the mask grows by the compositing margin.
    grown_sum: f64,
    any: usize,
    any_auto: usize,
}

impl Tally {
    fn add(&mut self, d: &Detection, truths: &[Truth]) {
        self.pages += 1;
        self.truth += truths.len();
        self.predicted += d.regions.len();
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
                self.grown_sum += t.iou(&composite::grown(&d.regions[i].mask, MARGIN));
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

    fn merge(&mut self, o: &Tally) {
        self.fp_touching += o.fp_touching;
        self.fp_away += o.fp_away;
        self.fp_auto += o.fp_auto;
        self.pages += o.pages;
        self.truth += o.truth;
        self.predicted += o.predicted;
        self.tp += o.tp;
        self.auto_tp += o.auto_tp;
        self.iou_sum += o.iou_sum;
        self.grown_sum += o.grown_sum;
        self.any += o.any;
        self.any_auto += o.any_auto;
    }

    fn precision(&self) -> f64 {
        if self.predicted == 0 {
            1.0
        } else {
            self.tp as f64 / self.predicted as f64
        }
    }

    fn recall(&self) -> f64 {
        if self.truth == 0 {
            1.0
        } else {
            self.tp as f64 / self.truth as f64
        }
    }

    fn iou(&self) -> f64 {
        if self.tp == 0 {
            0.0
        } else {
            self.iou_sum / self.tp as f64
        }
    }

    fn grown(&self) -> f64 {
        if self.tp == 0 {
            0.0
        } else {
            self.grown_sum / self.tp as f64
        }
    }

    fn auto(&self) -> f64 {
        if self.tp == 0 {
            0.0
        } else {
            self.auto_tp as f64 / self.tp as f64
        }
    }

    fn row(&self, name: &str) -> String {
        format!(
            "| {name} | {} | {} | {} | {} | {} | {} | {:.3} ({}/{}) | {:.3} ({}/{}) | {:.3} | {:.3} | {:.0} % ({}/{}) |",
            self.pages,
            self.truth,
            self.predicted,
            self.tp,
            self.predicted - self.tp,
            self.truth - self.tp,
            self.precision(),
            self.tp,
            self.predicted,
            self.recall(),
            self.tp,
            self.truth,
            self.iou(),
            self.grown(),
            self.auto() * 100.0,
            self.auto_tp,
            self.tp,
        )
    }

    fn clean_row(&self, name: &str) -> String {
        format!(
            "| {name} | {} | {} | {} |",
            self.pages, self.any, self.any_auto
        )
    }
}

/// Family tallies for one pair of thresholds.
fn tally(cases: &[Case], s: &DetectSettings) -> Vec<(String, Tally)> {
    let mut out: Vec<(String, Tally)> = FAMILIES
        .iter()
        .chain(CLEAN.iter())
        .chain([MIXED].iter())
        .map(|f| (f.to_string(), Tally::default()))
        .collect();
    for c in cases {
        let d = Detection::from_model(&c.output, s).expect("detection");
        let slot = out
            .iter_mut()
            .find(|(f, _)| *f == c.family)
            .expect("known family");
        slot.1.add(&d, &c.truths);
    }
    out
}

fn totals(fams: &[(String, Tally)]) -> (Tally, Tally) {
    let (mut m, mut c) = (Tally::default(), Tally::default());
    for (f, t) in fams {
        if FAMILIES.contains(&f.as_str()) {
            m.merge(t);
        } else if CLEAN.contains(&f.as_str()) {
            c.merge(t);
        }
    }
    (m, c)
}

fn report_detect(cases: &[Case], s: &DetectSettings) {
    let model = cases.first().map_or(("none", "none"), |c| {
        (c.output.model.as_str(), c.output.revision.as_str())
    });
    println!(
        "Model `{}` revision `{}`; Auto at score ≥ {}, review at ≥ {}.",
        model.0, model.1, s.auto, s.review
    );
    let fams = tally(cases, s);
    println!("\n#### Detection on mosaicked pages\n");
    println!(
        "| Family | Pages | True regions | Predicted | Matched | FP | FN | Precision | Recall | Mean IoU | IoU grown 4 px | Auto |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |");
    for (f, t) in fams.iter().filter(|(f, _)| FAMILIES.contains(&f.as_str())) {
        println!("{}", t.row(f));
    }
    let (m, c) = totals(&fams);
    println!("{}", m.row("**All**"));
    println!(
        "\nUnmatched predictions: {} overlap a true mosaic (split or partial), {} lie elsewhere; {} of them were Auto.",
        m.fp_touching, m.fp_away, m.fp_auto
    );
    println!("\n#### Detection on clean pages\n");
    println!("| Family | Pages | With any region | With an Auto region |");
    println!("| --- | --- | --- | --- |");
    for (f, t) in fams.iter().filter(|(f, _)| CLEAN.contains(&f.as_str())) {
        println!("{}", t.clean_row(f));
    }
    println!("{}", c.clean_row("**All**"));
    println!("\n#### Mosaics under blur\n");
    println!(
        "| Family | Pages | True regions | Predicted | Matched | FP | FN | Precision | Recall | Mean IoU | IoU grown 4 px | Auto |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |");
    for (f, t) in fams.iter().filter(|(f, _)| f == MIXED) {
        println!("{}", t.row(f));
    }
    println!("\n#### Verdict against the thresholds\n");
    let checks = [
        (
            "Precision ≥ 0.95",
            m.precision() >= 0.95,
            format!("{:.3}", m.precision()),
        ),
        (
            "Recall ≥ 0.90",
            m.recall() >= 0.90,
            format!("{:.3}", m.recall()),
        ),
        (
            "Mean IoU ≥ 0.80",
            m.iou() >= 0.80,
            format!("{:.3}", m.iou()),
        ),
        (
            "Matched regions to Auto ≥ 85 %",
            m.auto() >= 0.85,
            format!("{:.1} %", m.auto() * 100.0),
        ),
        (
            "Clean pages with an Auto region ≤ 1 %",
            c.any_auto as f64 <= 0.01 * c.pages as f64,
            format!("{}/{}", c.any_auto, c.pages),
        ),
        (
            "Clean pages with any region ≤ 5 %",
            c.any as f64 <= 0.05 * c.pages as f64,
            format!("{}/{}", c.any, c.pages),
        ),
    ];
    println!("| Threshold | Result | Verdict |");
    println!("| --- | --- | --- |");
    for (name, ok, v) in checks {
        println!("| {name} | {v} | {} |", if ok { "Pass" } else { "Fail" });
    }
    println!("\nMisses and false positives:\n");
    for c in cases {
        let d = Detection::from_model(&c.output, s).expect("detection");
        let mut t = Tally::default();
        t.add(&d, &c.truths);
        if t.tp < t.truth || t.predicted > t.tp {
            println!(
                "- {} ({}): {} of {} missed, {} unmatched ({} Auto); scores {:?}",
                c.name,
                c.family,
                t.truth - t.tp,
                t.truth,
                t.predicted - t.tp,
                t.fp_auto,
                c.output
                    .regions
                    .iter()
                    .filter(|r| r.class == koma_restore::detect::MOSAIC_CLASS)
                    .map(|r| (r.score * 100.0).round() / 100.0)
                    .collect::<Vec<_>>()
            );
        }
    }
}

/// Overlays of misses (red) and unmatched predictions (green) for inspection.
fn inspect_detect(cases: &[Case], s: &DetectSettings, results: &Path) {
    let dir = results.join("inspect");
    std::fs::create_dir_all(&dir).expect("inspect dir");
    for c in cases {
        let d = Detection::from_model(&c.output, s).expect("detection");
        let mut t = Tally::default();
        t.add(&d, &c.truths);
        if t.tp == t.truth && t.predicted == t.tp {
            continue;
        }
        let page = Raster::decode(
            &std::fs::read(c.run.join("detect/pages").join(format!("{}.png", c.name)))
                .expect("page"),
        )
        .expect("decode");
        let mut img = page.to_image().to_rgb8();
        for y in 0..page.height {
            for x in 0..page.width {
                let truth = c.truths.iter().any(|m| m.changed.get(x, y));
                let cells = c.truths.iter().any(|m| m.cells.get(x, y));
                let found = d.regions.iter().any(|r| r.mask.get(x, y));
                let p = img.get_pixel_mut(x, y);
                if truth && !found {
                    p.0 = [255, p.0[1] / 2, p.0[2] / 2];
                } else if found && !cells {
                    p.0 = [p.0[0] / 2, 255, p.0[2] / 2];
                }
            }
        }
        img.save(dir.join(format!("{}.png", c.name)))
            .expect("overlay");
    }
}

/// Totals over a grid of thresholds, for choosing them on tuning runs.
fn sweep(cases: &[Case]) {
    println!(
        "| Review ≥ | Auto ≥ | Precision | Recall | Mean IoU | Auto share | Clean with Auto | Clean with any |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- | --- |");
    let grid: Vec<f32> = (1..20).map(|k| k as f32 * 0.05).collect();
    for &review in &grid {
        for &auto in grid.iter().filter(|a| **a >= review) {
            let (m, c) = totals(&tally(cases, &DetectSettings { auto, review }));
            println!(
                "| {review:.2} | {auto:.2} | {:.3} ({}/{}) | {:.3} ({}/{}) | {:.3} | {:.1} % ({}/{}) | {}/{} | {}/{} |",
                m.precision(),
                m.tp,
                m.predicted,
                m.recall(),
                m.tp,
                m.truth,
                m.iou(),
                m.auto() * 100.0,
                m.auto_tp,
                m.tp,
                c.any_auto,
                c.pages,
                c.any,
                c.pages
            );
        }
    }
}

fn oracle(run: &Path, results: &Path) {
    std::fs::create_dir_all(results).expect("results dir");
    let list = std::fs::read_to_string(run.join("detect/cases.tsv")).expect("cases.tsv");
    for line in list.lines() {
        let mut f = line.split('\t');
        let name = f.next().expect("case");
        let n: usize = f.nth(1).expect("count").parse().expect("count");
        let page = image::open(run.join("detect/pages").join(format!("{name}.png"))).expect("page");
        let mut regions = Vec::new();
        for k in 0..n {
            let m = read_mask(
                &run.join("detect/truth")
                    .join(format!("{name}.{k}.changed.png")),
            );
            let b = m.bounds().expect("truth");
            let file = format!("{name}-{k}.png");
            let full = m.to_page();
            let crop = image::GrayImage::from_fn(b.width, b.height, |x, y| {
                image::Luma([full[((b.y + y) * m.width + b.x + x) as usize]])
            });
            crop.save(results.join(&file)).expect("mask");
            regions.push(serde_json::json!({"class": "mosaic", "score": 0.99,
                "bounds": {"x": b.x, "y": b.y, "width": b.width, "height": b.height}, "mask": file}));
        }
        let json = serde_json::json!({"model": "oracle", "revision": "simulated",
            "width": page.width(), "height": page.height(), "regions": regions});
        std::fs::write(
            results.join(format!("{name}.json")),
            serde_json::to_vec(&json).expect("json"),
        )
        .expect("result");
    }
}

// ---------------------------------------------------------------- deblur scores

fn deblur_scores(run: &Path, results: &Path) {
    let list = std::fs::read_to_string(run.join("deblur/cases.tsv")).expect("cases.tsv");
    let read = |p: PathBuf| {
        Raster::decode(&std::fs::read(&p).unwrap_or_else(|e| panic!("{p:?}: {e}"))).expect("decode")
    };
    struct Row {
        pages: usize,
        b: (f64, f64),
        s: (f64, f64),
        d: (f64, f64),
        better: usize,
        beats_sharpen: usize,
    }
    let mut rows: Vec<((String, String), Row)> = Vec::new();
    let inspect = results.join("inspect");
    std::fs::create_dir_all(&inspect).expect("inspect dir");
    for line in list.lines() {
        let mut f = line.split('\t');
        let (name, set, blur) = (
            f.next().expect("case"),
            f.next().expect("set").to_string(),
            f.next().expect("blur").to_string(),
        );
        let input = read(run.join("deblur/pages").join(format!("{name}.png")));
        let truth = read(run.join("deblur/truth").join(format!("{name}.png")));
        let model = read(results.join(format!("{name}.png")));
        let out = deblur::apply(&input, &model, 1.0).expect("same size");
        let sharp = baseline::sharpen(&input, 1.5, 1.0);
        let (bp, sp, dp) = (
            psnr(&truth, &input),
            psnr(&truth, &sharp),
            psnr(&truth, &out),
        );
        let key = (set.clone(), blur.clone());
        let at = match rows.iter().position(|(k, _)| *k == key) {
            Some(i) => i,
            None => {
                rows.push((
                    key,
                    Row {
                        pages: 0,
                        b: (0.0, 0.0),
                        s: (0.0, 0.0),
                        d: (0.0, 0.0),
                        better: 0,
                        beats_sharpen: 0,
                    },
                ));
                rows.len() - 1
            }
        };
        let r = &mut rows[at].1;
        r.pages += 1;
        if blur == "Sharp" {
            // The input is the truth: PSNR against it measures what the model changed.
            // Identical pages count as 99 dB so the mean stays finite.
            r.d.0 += dp.min(99.0);
            r.d.1 += ssim(&truth, &out);
            r.better += (out.data == input.data) as usize;
        } else {
            r.b.0 += bp;
            r.b.1 += ssim(&truth, &input);
            r.s.0 += sp;
            r.s.1 += ssim(&truth, &sharp);
            r.d.0 += dp;
            r.d.1 += ssim(&truth, &out);
            r.better += (dp > bp) as usize;
            r.beats_sharpen += (dp > sp) as usize;
        }
        if name.ends_with("00-d25") || name.ends_with("00-m9") || name.ends_with("00-sharp") {
            let c = Rect::new(input.width / 3, input.height / 3, 320, 320);
            for (tag, img) in [
                ("0-sharp", &truth),
                ("1-input", &input),
                ("2-sharpen", &sharp),
                ("3-model", &out),
            ] {
                img.crop(c)
                    .expect("crop")
                    .to_image()
                    .save(inspect.join(format!("{name}-{tag}.png")))
                    .expect("crop saves");
            }
        }
    }
    let model = results
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    println!("Results folder `{model}`.\n");
    println!(
        "| Set | Blur | Pages | Blurred PSNR / SSIM | Sharpen-only PSNR / SSIM | Model PSNR / SSIM | Gain over blurred | Pages improved | Pages above sharpen-only |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- | --- | --- |");
    let (mut gain_p, mut gain_s, mut above, mut n) = (0.0, 0.0, 0.0, 0.0);
    for ((set, blur), r) in rows.iter().filter(|((_, b), _)| b != "Sharp") {
        let k = r.pages as f64;
        println!(
            "| {set} | {blur} | {} | {:.2} dB / {:.3} | {:.2} dB / {:.3} | {:.2} dB / {:.3} | {:+.2} dB / {:+.3} | {}/{} | {}/{} |",
            r.pages,
            r.b.0 / k,
            r.b.1 / k,
            r.s.0 / k,
            r.s.1 / k,
            r.d.0 / k,
            r.d.1 / k,
            (r.d.0 - r.b.0) / k,
            (r.d.1 - r.b.1) / k,
            r.better,
            r.pages,
            r.beats_sharpen,
            r.pages
        );
        gain_p += r.d.0 - r.b.0;
        gain_s += r.d.1 - r.b.1;
        above += r.d.0 - r.s.0;
        n += k;
    }
    println!(
        "\nMean over blurred pages: {:+.2} dB and {:+.3} SSIM over blurred, {:+.2} dB over sharpen-only.",
        gain_p / n,
        gain_s / n,
        above / n
    );
    println!(
        "\n| Set | Sharp pages | PSNR of model output against the page | SSIM | Left byte-identical |"
    );
    println!("| --- | --- | --- | --- | --- |");
    for ((set, _), r) in rows.iter().filter(|((_, b), _)| b == "Sharp") {
        let k = r.pages as f64;
        println!(
            "| {set} | {} | {:.2} dB | {:.3} | {}/{} |",
            r.pages,
            r.d.0 / k,
            r.d.1 / k,
            r.better,
            r.pages
        );
    }
}
