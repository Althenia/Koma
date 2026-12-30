//! The per-page pipeline against real core steps and a stand-in model at the runtime boundary.
//! The stand-in fills rebuilt crops with one grey and enlarges by nearest neighbour; it records
//! every call so tests can count model work.
#![cfg(any(windows, target_os = "macos"))]

use koma_desktop::restore::pipeline::{
    BatchState, Failure, Model, Pipeline, Snapshot, Source, Work,
};
use koma_restore::{
    ExportTarget, Mask, PageMasks, Recipe, Rect, Region, Review, Revisions, Scale, UpscaleSettings,
};
use std::{
    collections::HashMap,
    io,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Default)]
struct Stand {
    calls: Mutex<Vec<(Work, u32, u32)>>,
    /// Fail every call with this.
    fail: Mutex<Option<Failure>>,
    /// Hold every call until the pipeline says stop.
    hold: AtomicBool,
    held: AtomicUsize,
    /// The model steps are not installed yet.
    missing: AtomicBool,
}

impl Model for Stand {
    fn run(
        &self,
        work: Work,
        input: &Path,
        output: &Path,
        _visible: bool,
        progress: &dyn Fn(f32),
        stop: &dyn Fn() -> bool,
    ) -> Result<(), Failure> {
        let picture = image::open(input)
            .expect("the pipeline writes a PNG")
            .to_rgba8();
        self.calls
            .lock()
            .unwrap()
            .push((work, picture.width(), picture.height()));
        if self.hold.load(Ordering::SeqCst) {
            self.held.fetch_add(1, Ordering::SeqCst);
            while !stop() {
                std::thread::sleep(Duration::from_millis(5));
            }
            return Err(Failure::WorkerStopped);
        }
        if let Some(f) = *self.fail.lock().unwrap() {
            return Err(f);
        }
        progress(0.5);
        let out = match work {
            Work::Reconstruct { .. } => {
                let mut p = picture.clone();
                p.pixels_mut()
                    .for_each(|px| *px = image::Rgba([128, 128, 128, 255]));
                p
            }
            Work::Upscale { scale } => image::imageops::resize(
                &picture,
                picture.width() * scale,
                picture.height() * scale,
                image::imageops::FilterType::Nearest,
            ),
        };
        out.save(output).map_err(|_| Failure::ModelOutput)
    }
    fn ready(&self, _op: koma_restore::Op) -> bool {
        !self.missing.load(Ordering::SeqCst)
    }
    fn revisions(&self) -> Revisions {
        Revisions {
            runtime: "stand-in/1".into(),
            ..Revisions::default()
        }
    }
}

type Pages = Arc<Mutex<HashMap<(String, usize), Vec<u8>>>>;

const W: u32 = 96;
const H: u32 = 128;

/// A synthetic page: a diagonal ramp that differs per page, so every result is distinct.
fn page_png(n: usize) -> Vec<u8> {
    let img = image::RgbImage::from_fn(W, H, |x, y| {
        let v = ((x + y + n as u32 * 17) % 256) as u8;
        image::Rgb([v, v / 2, 255 - v])
    });
    let mut out = std::io::Cursor::new(vec![]);
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

struct World {
    _dir: tempfile::TempDir,
    root: std::path::PathBuf,
    model: Arc<Stand>,
    pages: Pages,
    pipeline: Pipeline,
}

fn source(pages: &Pages) -> Source {
    let pages = pages.clone();
    Arc::new(move |book: &str, page: usize| {
        pages
            .lock()
            .unwrap()
            .get(&(book.to_owned(), page))
            .cloned()
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    })
}

fn world(books: &[(&str, usize)]) -> World {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Restoration");
    let mut map = HashMap::new();
    for (book, count) in books {
        for n in 1..=*count {
            map.insert((book.to_string(), n), page_png(n));
        }
    }
    let pages = Arc::new(Mutex::new(map));
    let model = Arc::new(Stand::default());
    let pipeline = Pipeline::open(&root, model.clone(), source(&pages)).unwrap();
    World {
        _dir: dir,
        root,
        model,
        pages,
        pipeline,
    }
}

fn settle(p: &Pipeline, done: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let start = Instant::now();
    loop {
        let s = p.snapshot();
        if done(&s) {
            return s;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "pipeline never settled: {s:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn all_final(s: &Snapshot) -> bool {
    !s.batches.is_empty()
        && s.batches.iter().all(|b| {
            matches!(
                b.state,
                BatchState::Done | BatchState::Failed(_) | BatchState::Cancelled
            )
        })
}

fn square_masks(rect: Rect, review: Review) -> PageMasks {
    PageMasks::new(
        W,
        H,
        vec![Region {
            id: 1,
            bounds: rect,
            score: 0.9,
            cell: 8.,
            mask: Mask::from_rect(W, H, rect),
            review,
        }],
    )
}

fn rebuild_only() -> Recipe {
    let mut r = Recipe::detect_only();
    r.reconstruct = Some(Default::default());
    r
}

fn calls(w: &World) -> usize {
    w.model.calls.lock().unwrap().len()
}

#[test]
fn finding_mosaics_alone_changes_no_pixels_and_never_calls_a_model() {
    let w = world(&[("book", 2)]);
    w.pipeline
        .enqueue(&[("book".into(), vec![1, 2])], &Recipe::detect_only(), None);
    let s = settle(&w.pipeline, all_final);
    assert_eq!((s.batches[0].skipped, s.batches[0].done), (2, 0));
    assert_eq!(calls(&w), 0);
    assert!(w.pipeline.variants("book", 1).is_empty());
    assert!(
        w.pipeline.masks("book", 1).is_some(),
        "masks are kept for review"
    );
}

#[test]
fn rebuilding_without_an_accepted_mask_makes_zero_model_calls() {
    let w = world(&[("book", 1)]);
    w.pipeline
        .save_masks(
            "book",
            1,
            &square_masks(Rect::new(10, 10, 20, 20), Review::Pending),
        )
        .unwrap();
    w.pipeline
        .enqueue(&[("book".into(), vec![1])], &rebuild_only(), None);
    let s = settle(&w.pipeline, all_final);
    assert_eq!(
        s.batches[0].skipped, 1,
        "an uncertain region alone is not rebuilt"
    );
    assert_eq!(calls(&w), 0);
}

#[test]
fn a_rerun_rebuilds_only_inside_the_mask_and_keeps_every_other_pixel() {
    let w = world(&[("book", 1)]);
    let rect = Rect::new(30, 40, 24, 24);
    w.pipeline
        .rerun_region(
            "book",
            1,
            &square_masks(rect, Review::Auto),
            &rebuild_only(),
            7,
        )
        .unwrap();
    settle(&w.pipeline, all_final);
    assert_eq!(calls(&w), 1);
    assert!(matches!(
        w.model.calls.lock().unwrap()[0].0,
        Work::Reconstruct { seed: 7 }
    ));
    let v = w.pipeline.variants("book", 1);
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].seed, 7);
    assert!(!v[0].accepted, "results start as previews");
    let original = image::load_from_memory(&page_png(1)).unwrap().to_rgb8();
    let result = image::open(&v[0].path).unwrap().to_rgb8();
    assert_eq!(result.dimensions(), original.dimensions());
    let feather = rebuild_only().reconstruct.unwrap().feather;
    let grown = koma_restore::composite::grown(&Mask::from_rect(W, H, rect), feather);
    for (x, y, px) in result.enumerate_pixels() {
        if !grown.get(x, y) {
            assert_eq!(
                px,
                original.get_pixel(x, y),
                "pixel {x},{y} outside the grown mask changed"
            );
        } else if rect.contains(x, y) {
            assert_eq!(
                px.0,
                [128, 128, 128],
                "pixel {x},{y} inside the mask did not come from the model"
            );
        }
    }
}

#[test]
fn accepting_keeps_one_result_per_page_and_survives_a_restart() {
    let mut w = world(&[("book", 1)]);
    let masks = square_masks(Rect::new(8, 8, 16, 16), Review::Auto);
    for seed in [1, 2] {
        w.pipeline
            .rerun_region("book", 1, &masks, &rebuild_only(), seed)
            .unwrap();
        settle(&w.pipeline, all_final);
    }
    let v = w.pipeline.variants("book", 1);
    assert_eq!(v.len(), 2, "two seeds, two versions to compare");
    w.pipeline.accept(&v[0].id).unwrap();
    w.pipeline.accept(&v[1].id).unwrap();
    let accepted: Vec<_> = w
        .pipeline
        .variants("book", 1)
        .into_iter()
        .filter(|v| v.accepted)
        .collect();
    assert_eq!(accepted.len(), 1);
    assert_eq!(accepted[0].id, v[1].id);
    w.pipeline.shutdown();
    let again = Pipeline::open(&w.root, w.model.clone(), source(&w.pages)).unwrap();
    assert_eq!(
        again.accepted("book", 1).map(|v| v.id),
        Some(v[1].id.clone())
    );
    assert!(again.has_results("book"));
}

#[test]
fn enlarging_doubles_the_page_and_the_same_request_twice_runs_once() {
    let w = world(&[("book", 1)]);
    let mut r = Recipe::none();
    r.upscale = Some(UpscaleSettings { scale: Scale::X2 });
    w.pipeline.enqueue(&[("book".into(), vec![1])], &r, None);
    settle(&w.pipeline, all_final);
    w.pipeline.enqueue(&[("book".into(), vec![1])], &r, None);
    settle(&w.pipeline, all_final);
    assert_eq!(calls(&w), 1, "identical work is reused");
    let v = w.pipeline.variants("book", 1);
    assert_eq!((v[0].width, v[0].height), (W * 2, H * 2));
}

#[test]
fn the_page_on_screen_runs_first() {
    let w = world(&[]);
    for n in 1..=3u32 {
        let img = image::RgbImage::from_pixel(W + n, H, image::Rgb([n as u8 * 40, 0, 0]));
        let mut out = std::io::Cursor::new(vec![]);
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        w.pages
            .lock()
            .unwrap()
            .insert(("book".into(), n as usize), out.into_inner());
    }
    w.pages
        .lock()
        .unwrap()
        .insert(("blocker".into(), 1), page_png(9));
    let mut r = Recipe::none();
    r.upscale = Some(UpscaleSettings { scale: Scale::X2 });
    // Hold the worker on another job so the whole book is queued before anything runs.
    w.model.hold.store(true, Ordering::SeqCst);
    let blocker = w.pipeline.enqueue(&[("blocker".into(), vec![1])], &r, None);
    while w.model.held.load(Ordering::SeqCst) == 0 {
        std::thread::sleep(Duration::from_millis(5));
    }
    w.pipeline.enqueue(
        &[("book".into(), vec![1, 2, 3])],
        &r,
        Some(("book".into(), 3)),
    );
    w.model.hold.store(false, Ordering::SeqCst);
    w.pipeline.cancel(blocker[0]);
    settle(&w.pipeline, |s| {
        s.batches.iter().any(|b| b.book == "book" && b.done == 3)
    });
    let widths: Vec<u32> = w
        .model
        .calls
        .lock()
        .unwrap()
        .iter()
        .skip(1)
        .map(|c| c.1)
        .collect();
    assert_eq!(
        widths,
        vec![W + 3, W + 1, W + 2],
        "visible page first, then reading order"
    );
}

#[test]
fn a_cancelled_run_never_lands_a_result() {
    let w = world(&[("book", 1)]);
    w.model.hold.store(true, Ordering::SeqCst);
    let mut r = Recipe::none();
    r.upscale = Some(UpscaleSettings { scale: Scale::X4 });
    let batch = w.pipeline.enqueue(&[("book".into(), vec![1])], &r, None);
    while w.model.held.load(Ordering::SeqCst) == 0 {
        std::thread::sleep(Duration::from_millis(5));
    }
    w.pipeline.cancel(batch[0]);
    let s = settle(&w.pipeline, all_final);
    assert_eq!(s.batches[0].state, BatchState::Cancelled);
    std::thread::sleep(Duration::from_millis(50));
    assert!(w.pipeline.variants("book", 1).is_empty());
}

#[test]
fn graphics_memory_is_retried_then_waits_for_a_person() {
    let w = world(&[("book", 1)]);
    *w.model.fail.lock().unwrap() = Some(Failure::GraphicsMemory);
    let mut r = Recipe::none();
    r.upscale = Some(UpscaleSettings { scale: Scale::X2 });
    let batch = w.pipeline.enqueue(&[("book".into(), vec![1])], &r, None);
    let s = settle(&w.pipeline, all_final);
    assert_eq!(
        s.batches[0].state,
        BatchState::Failed(Failure::GraphicsMemory)
    );
    assert_eq!(calls(&w), 3, "three attempts, then it stops");
    *w.model.fail.lock().unwrap() = None;
    w.pipeline.retry_failed(batch[0]);
    let s = settle(&w.pipeline, |s| s.batches[0].done == 1);
    assert_eq!(s.batches[0].failed, 0);
}

#[test]
fn a_missing_or_changed_original_fails_without_retrying() {
    let w = world(&[("book", 2)]);
    w.model.hold.store(true, Ordering::SeqCst);
    let mut r = Recipe::none();
    r.upscale = Some(UpscaleSettings { scale: Scale::X2 });
    w.pages
        .lock()
        .unwrap()
        .insert(("blocker".into(), 1), page_png(5));
    let blocker = w.pipeline.enqueue(&[("blocker".into(), vec![1])], &r, None);
    while w.model.held.load(Ordering::SeqCst) == 0 {
        std::thread::sleep(Duration::from_millis(5));
    }
    w.pipeline.enqueue(&[("book".into(), vec![1, 2])], &r, None);
    {
        let mut pages = w.pages.lock().unwrap();
        pages.remove(&("book".into(), 1));
        pages.insert(("book".into(), 2), page_png(40));
    }
    w.model.hold.store(false, Ordering::SeqCst);
    w.pipeline.cancel(blocker[0]);
    let s = settle(&w.pipeline, |s| {
        s.batches
            .iter()
            .any(|b| b.book == "book" && b.finished == 2)
    });
    let b = s.batches.iter().find(|b| b.book == "book").unwrap();
    assert_eq!(b.failed, 2);
    assert_eq!(calls(&w), 1, "only the blocker reached the model");
    assert!(w.pipeline.variants("book", 2).is_empty());
}

#[test]
fn export_writes_accepted_results_and_untouched_originals_in_reading_order() {
    let w = world(&[("book", 3)]);
    let mut r = Recipe::none();
    r.upscale = Some(UpscaleSettings { scale: Scale::X2 });
    w.pipeline.enqueue(&[("book".into(), vec![2])], &r, None);
    settle(&w.pipeline, all_final);
    let v = w.pipeline.variants("book", 2);
    w.pipeline.accept(&v[0].id).unwrap();
    let out = w.root.parent().unwrap().join("Night Train (enhanced)");
    let report = w
        .pipeline
        .export("book", 3, &ExportTarget::Folder(out.clone()))
        .unwrap();
    assert_eq!((report.pages, report.restored), (3, 1));
    assert_eq!(report.names, vec!["001.png", "002.png", "003.png"]);
    assert_eq!(std::fs::read(out.join("001.png")).unwrap(), page_png(1));
    assert_eq!(
        std::fs::read(out.join("002.png")).unwrap(),
        std::fs::read(&v[0].path).unwrap()
    );
    assert!(
        w.pipeline
            .export("book", 3, &ExportTarget::Folder(out))
            .is_err(),
        "an existing export is never replaced"
    );
}

#[test]
fn reverting_a_book_removes_its_results_and_nothing_else() {
    let w = world(&[("a", 1), ("b", 1)]);
    let mut r = Recipe::none();
    r.upscale = Some(UpscaleSettings { scale: Scale::X2 });
    w.pipeline
        .enqueue(&[("a".into(), vec![1]), ("b".into(), vec![1])], &r, None);
    settle(&w.pipeline, |s| s.batches.len() == 2 && all_final(s));
    w.pipeline.revert_book("a").unwrap();
    assert!(!w.pipeline.has_results("a"));
    assert!(w.pipeline.has_results("b"));
    assert_eq!(w.pages.lock().unwrap()[&("a".to_string(), 1)], page_png(1));
}

#[test]
fn storage_counts_previews_and_clearing_them_keeps_accepted_pages() {
    let w = world(&[("book", 2)]);
    let mut r = Recipe::none();
    r.upscale = Some(UpscaleSettings { scale: Scale::X2 });
    w.pipeline.enqueue(&[("book".into(), vec![1, 2])], &r, None);
    settle(&w.pipeline, all_final);
    let keep = w.pipeline.variants("book", 1)[0].id.clone();
    w.pipeline.accept(&keep).unwrap();
    let before = w.pipeline.snapshot().usage;
    assert!(before.accepted > 0 && before.previews > 0);
    w.pipeline.clear_previews().unwrap();
    let after = w.pipeline.snapshot().usage;
    assert_eq!((after.accepted, after.previews), (before.accepted, 0));
    w.pipeline.set_limit(Some(1 << 30)).unwrap();
    assert_eq!(w.pipeline.snapshot().limit, Some(1 << 30));
}

#[test]
fn work_that_needs_a_missing_model_waits_while_plain_steps_run() {
    let w = world(&[("book", 2)]);
    w.model.missing.store(true, Ordering::SeqCst);
    let mut enlarge = Recipe::none();
    enlarge.upscale = Some(UpscaleSettings { scale: Scale::X2 });
    w.pipeline
        .enqueue(&[("book".into(), vec![1])], &enlarge, None);
    w.pipeline
        .enqueue(&[("book".into(), vec![2])], &Recipe::detect_only(), None);
    settle(&w.pipeline, |s| s.batches.iter().any(|b| b.skipped == 1));
    std::thread::sleep(Duration::from_millis(100));
    let s = w.pipeline.snapshot();
    let waiting = s.batches.iter().find(|b| b.recipe == enlarge).unwrap();
    assert_eq!(
        waiting.state,
        BatchState::Queued,
        "it waits instead of starting"
    );
    assert_eq!(calls(&w), 0);
    w.model.missing.store(false, Ordering::SeqCst);
    settle(&w.pipeline, |s| s.batches.iter().any(|b| b.done == 1));
    assert_eq!(calls(&w), 1, "it runs once the model is there");
}
