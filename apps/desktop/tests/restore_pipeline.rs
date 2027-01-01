//! The per-page pipeline against real core steps and a stand-in model at the runtime boundary.
//! The stand-in fills rebuilt crops with one grey and enlarges by nearest neighbour; it records
//! every call so tests can count model work.
#![cfg(any(windows, target_os = "macos"))]

use koma_desktop::restore::pipeline::{
    BatchState, Failure, Model, Pipeline, Snapshot, Source, Work,
};
use koma_restore::{
    DeblurSettings, ExportTarget, Mask, Op, PageMasks, Recipe, Rect, Region, Review, Revisions,
    Scale, Scope, UpscaleSettings,
};
use std::{
    collections::{HashMap, HashSet},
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
    /// Steps whose models are not installed yet.
    missing: Mutex<HashSet<Op>>,
    /// Regions `Work::Detect` returns: `(class, score, bounds)`.
    detected: Mutex<Vec<(String, f32, Rect)>>,
    /// Detector output for the generated candidate, not the source.
    remaining: Mutex<Vec<(String, f32, Rect)>>,
    clear_after_first_check: AtomicBool,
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
        if let Work::Detect = work {
            let dir = output.parent().unwrap();
            let stem = output.file_stem().unwrap().to_string_lossy();
            let mut regions = Vec::new();
            let verifying =
                input.ends_with("verify-in.png") || input.ends_with("verify-alt-in.png");
            let clear = Mutex::new(Vec::new());
            let detections = if verifying
                && self.clear_after_first_check.load(Ordering::SeqCst)
                && !dir.ends_with("pass-1")
            {
                &clear
            } else if verifying {
                &self.remaining
            } else {
                &self.detected
            };
            for (k, (class, score, bounds)) in detections.lock().unwrap().iter().enumerate() {
                let mask_name = format!("{stem}-{k}.png");
                let mask_img =
                    image::GrayImage::from_pixel(bounds.width, bounds.height, image::Luma([255]));
                mask_img
                    .save(dir.join(&mask_name))
                    .map_err(|_| Failure::ModelOutput)?;
                regions.push(serde_json::json!({
                    "class": class,
                    "score": score,
                    "bounds": {
                        "x": bounds.x,
                        "y": bounds.y,
                        "width": bounds.width,
                        "height": bounds.height,
                    },
                    "mask": mask_name,
                }));
            }
            let doc = serde_json::json!({
                "model": "stand-in",
                "revision": "stand-in/1",
                "width": picture.width(),
                "height": picture.height(),
                "regions": regions,
            });
            std::fs::write(output, serde_json::to_vec(&doc).unwrap())
                .map_err(|_| Failure::ModelOutput)?;
            return Ok(());
        }
        let out = match work {
            Work::Detect => unreachable!(),
            Work::Reconstruct { .. } | Work::DiffusionCream { .. } => {
                if matches!(work, Work::DiffusionCream { .. }) {
                    assert!(picture.pixels().any(|px| px[3] == 0));
                    assert!(picture.pixels().any(|px| px[3] == 255));
                }
                let mut p = picture.clone();
                p.pixels_mut()
                    .for_each(|px| *px = image::Rgba([128, 128, 128, 255]));
                p
            }
            Work::Deblur => {
                let mut p = picture.clone();
                p.pixels_mut().for_each(|px| {
                    px.0[0] = px.0[0].saturating_add(20);
                    px.0[1] = px.0[1].saturating_add(20);
                    px.0[2] = px.0[2].saturating_add(20);
                });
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
    fn ready(&self, op: koma_restore::Op) -> bool {
        !self.missing.lock().unwrap().contains(&op)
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
            class: "mosaic".into(),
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
fn finding_mosaics_alone_runs_detect_only_and_changes_no_pixels() {
    let w = world(&[("book", 2)]);
    w.pipeline
        .enqueue(&[("book".into(), vec![1, 2])], &Recipe::detect_only(), None);
    let s = settle(&w.pipeline, all_final);
    assert_eq!((s.batches[0].skipped, s.batches[0].done), (2, 0));
    assert_eq!(s.batches[0].review_page, None);
    let recorded = w.model.calls.lock().unwrap();
    assert_eq!(recorded.len(), 2);
    assert!(recorded.iter().all(|(work, _, _)| *work == Work::Detect));
    drop(recorded);
    assert!(w.pipeline.variants("book", 1).is_empty());
    assert!(
        w.pipeline.masks("book", 1).is_some(),
        "masks are kept for review"
    );
}

#[test]
fn decensor_uses_the_reviewed_detection_even_if_the_editor_changes_while_waiting() {
    let w = world(&[("book", 2)]);
    *w.model.detected.lock().unwrap() = vec![
        ("bar".into(), 0.99, Rect::new(8, 8, 25, 12)),
        ("mosaic".into(), 0.89, Rect::new(40, 60, 20, 20)),
    ];
    w.pipeline
        .enqueue(&[("book".into(), vec![2])], &Recipe::detect_only(), None);
    settle(&w.pipeline, all_final);
    assert_eq!(w.pipeline.snapshot().batches[0].review_page, Some(2));
    let mut masks = w.pipeline.masks("book", 2).unwrap();
    let mosaic = masks.pending()[0].id;
    assert!(masks.edit(koma_restore::MaskEdit::Include(mosaic)));
    let recipe = koma_desktop::restore_plan::set_seed(&Recipe::none(), 17);
    let run = || {
        w.pipeline
            .rerun_region("book", 2, &masks, &recipe, 17)
            .unwrap()
    };
    w.model
        .missing
        .lock()
        .unwrap()
        .extend([Op::Detect, Op::Reconstruct]);
    let id = run();
    assert_eq!(run(), id, "repeated submission should join the job");
    let mut later = masks.clone();
    assert!(later.undo());
    w.pipeline.save_masks("book", 2, &later).unwrap();
    w.model.missing.lock().unwrap().remove(&Op::Reconstruct);
    w.pipeline.resume(2);
    settle(&w.pipeline, all_final);
    let v = &w.pipeline.variants("book", 2)[0];
    let result = image::open(&v.path).unwrap().to_rgb8();
    assert_eq!(result.get_pixel(15, 12).0, [128; 3]);
    assert_eq!(result.get_pixel(50, 70).0, [128; 3]);
    assert_eq!(v.ops, [Op::Reconstruct]);
    assert!(!v.accepted);
    assert_eq!(w.pipeline.masks("book", 2).unwrap(), later);
    assert_eq!(run(), id);
    assert_eq!(calls(&w), 2, "one detection, one reconstruction");
    w.pipeline.discard(&v.id).unwrap();
    assert_ne!(run(), id, "a discarded preview must be rebuildable");
    settle(&w.pipeline, all_final);
    assert_eq!(w.pipeline.variants("book", 2)[0].id, v.id);
    assert_eq!(calls(&w), 3);
}

#[test]
fn decensor_refuses_detections_from_a_replaced_page_of_the_same_size() {
    let w = world(&[("book", 1)]);
    w.model
        .detected
        .lock()
        .unwrap()
        .push(("bar".into(), 0.99, Rect::new(8, 8, 30, 8)));
    w.pipeline
        .enqueue(&[("book".into(), vec![1])], &Recipe::detect_only(), None);
    settle(&w.pipeline, all_final);
    let masks = w.pipeline.masks("book", 1).unwrap();
    w.pages
        .lock()
        .unwrap()
        .insert(("book".into(), 1), page_png(3));
    assert!(
        w.pipeline
            .rerun_region("book", 1, &masks, &rebuild_only(), 7)
            .is_err()
    );
    w.model.detected.lock().unwrap().clear();
    w.pipeline
        .enqueue(&[("book".into(), vec![1])], &Recipe::auto(), None);
    settle(&w.pipeline, all_final);
    assert!(w.pipeline.variants("book", 1).is_empty());
    assert!(w.pipeline.masks("book", 1).unwrap().nothing_accepted());
    assert_eq!(calls(&w), 2);
}

#[test]
fn direct_decen_rechecks_every_class_with_new_seeds_and_keeps_clear_pages_after_restart() {
    let mut w = world(&[("book", 2)]);
    let original = w.pages.lock().unwrap().clone();
    let rect = Rect::new(12, 20, 32, 10);
    *w.model.detected.lock().unwrap() = vec![("bar".into(), 0.88, rect)];
    *w.model.remaining.lock().unwrap() = vec![("mosaic".into(), 0.91, Rect::new(18, 36, 26, 10))];
    w.model
        .clear_after_first_check
        .store(true, Ordering::SeqCst);
    w.model.missing.lock().unwrap().insert(Op::Reconstruct);
    let pages = [("book".into(), vec![1, 2])];
    w.pipeline.decen_books(&pages, None);
    w.pipeline.decen_books(&pages, None);
    assert_eq!(w.pipeline.snapshot().batches.len(), 1);
    w.pipeline.shutdown();
    w.model.missing.lock().unwrap().clear();
    w.pipeline = Pipeline::open(&w.root, w.model.clone(), source(&w.pages)).unwrap();
    let s = settle(&w.pipeline, all_final);
    assert_eq!((s.batches[0].done, s.batches[0].unused), (2, 0));
    let calls = w.model.calls.lock().unwrap();
    let passes = calls
        .iter()
        .filter_map(|(work, _, _)| match work {
            Work::DiffusionCream { kind, seed } => Some((*kind, *seed)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(passes.len(), 4);
    assert_eq!(passes.iter().map(|p| p.1).collect::<HashSet<_>>().len(), 4);
    for page in 1..=2 {
        let first = passes[(page - 1) * 2];
        assert_eq!(first.0, koma_restore::Censor::Bar);
        assert_eq!(passes[page * 2 - 1].0, koma_restore::Censor::Mosaic);
        assert_eq!(w.pipeline.accepted("book", page).unwrap().seed, first.1);
        assert_eq!(
            w.pipeline.masks("book", page).unwrap().detected[0].class,
            "bar"
        );
    }
    assert_eq!(*w.pages.lock().unwrap(), original);
}

#[test]
fn direct_decen_stops_on_persistent_detections_and_never_applies_unverified_pixels() {
    let w = world(&[("book", 1)]);
    let bar = vec![("bar".into(), 0.99, Rect::new(12, 20, 32, 10))];
    *w.model.detected.lock().unwrap() = bar.clone();
    *w.model.remaining.lock().unwrap() = bar;
    w.pipeline.decen_books(&[("book".into(), vec![1])], None);
    let s = settle(&w.pipeline, all_final);
    assert_eq!(s.batches[0].review_page, Some(1));
    assert!(w.pipeline.variants("book", 1).is_empty());
    assert_eq!(
        w.model
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| matches!(c.0, Work::DiffusionCream { .. }))
            .count(),
        4
    );
}

#[test]
fn direct_decen_preserves_exclusions_and_existing_choices_and_retries_only_failures() {
    let w = world(&[("book", 3)]);
    let rect = Rect::new(12, 20, 32, 10);
    let mask = square_masks(rect, Review::Accepted);
    w.pipeline.save_masks("book", 1, &mask).unwrap();
    w.pipeline
        .enqueue(&[("book".into(), vec![1])], &Recipe::decensor(321), None);
    settle(&w.pipeline, all_final);
    let existing = w.pipeline.variants("book", 1)[0].id.clone();
    w.pipeline.accept(&existing).unwrap();
    let mut rejected = mask;
    assert!(rejected.edit(koma_restore::MaskEdit::Exclude(1)));
    w.pipeline.save_masks("book", 2, &rejected).unwrap();
    let missing = w.pages.lock().unwrap().remove(&("book".into(), 3)).unwrap();
    let batch = w
        .pipeline
        .decen_books(&[("book".into(), vec![1, 2, 3])], None)[0];
    let first = settle(&w.pipeline, all_final);
    assert_eq!(
        (
            first.batches[0].done,
            first.batches[0].failed,
            first.batches[0].skipped
        ),
        (1, 1, 1)
    );
    assert!(w.pipeline.variants("book", 2).is_empty());
    assert_eq!(w.pipeline.accepted("book", 1).unwrap().id, existing);
    let count = calls(&w);
    w.pages.lock().unwrap().insert(("book".into(), 3), missing);
    w.model
        .detected
        .lock()
        .unwrap()
        .push(("bar".into(), 0.99, rect));
    w.pipeline.retry_failed(batch);
    let second = settle(&w.pipeline, all_final);
    assert_eq!(second.batches[0].failed, 0);
    assert!(w.pipeline.accepted("book", 3).is_some());
    assert_eq!(w.pipeline.accepted("book", 1).unwrap().id, existing);
    assert!(w.pipeline.variants("book", 2).is_empty());
    assert_eq!(
        w.model.calls.lock().unwrap()[count..]
            .iter()
            .filter(|c| matches!(c.0, Work::Detect))
            .count(),
        4
    );
    w.pipeline.revert_book("book").unwrap();
    assert!(!w.pipeline.has_results("book"));
    assert_eq!(w.pages.lock().unwrap()[&("book".into(), 3)], page_png(3));
}

#[test]
fn whole_book_uses_saved_masks_and_finds_the_rest_in_one_batch() {
    let w = world(&[("book", 5)]);
    let rect = Rect::new(12, 20, 32, 10);
    let saved = square_masks(rect, Review::Auto);
    let pending = square_masks(rect, Review::Pending);
    w.pipeline.save_masks("book", 1, &saved).unwrap();
    w.pipeline.save_masks("book", 2, &pending).unwrap();
    w.pipeline
        .save_masks("book", 3, &PageMasks::new(W, H, vec![]))
        .unwrap();
    w.pages.lock().unwrap().remove(&("book".into(), 5));
    w.model.missing.lock().unwrap().insert(Op::Reconstruct);
    w.model
        .detected
        .lock()
        .unwrap()
        .push(("bar".into(), 0.99, rect));
    let request = [("book".into(), vec![1, 2, 3, 4, 5])];
    let recipe = Recipe::decensor_book();
    assert_eq!(
        koma_desktop::restore_plan::features(&recipe),
        [
            koma_desktop::restore::Feature::Detect,
            koma_desktop::restore::Feature::DiffusionCream,
        ]
    );
    w.pipeline.enqueue(&request, &recipe, None);
    w.pipeline.enqueue(&request, &recipe, None);
    let queued = w.pipeline.snapshot();
    assert_eq!(queued.batches.len(), 1);
    assert_eq!(queued.batches[0].total, 5);
    w.pipeline.save_masks("book", 1, &pending).unwrap();
    w.model.missing.lock().unwrap().clear();
    let s = settle(&w.pipeline, all_final);
    let b = &s.batches[0];
    assert_eq!((b.done, b.skipped, b.failed), (2, 2, 1));
    assert_eq!((b.compare_page, b.review_page), (Some(1), Some(2)));
    assert_eq!(
        w.model
            .calls
            .lock()
            .unwrap()
            .iter()
            .map(|c| c.0)
            .collect::<Vec<_>>(),
        [
            Work::DiffusionCream {
                seed: 20,
                kind: koma_restore::Censor::Mosaic
            },
            Work::Detect, // Check the generated page, not the saved source mask.
            Work::Detect,
            Work::DiffusionCream {
                seed: 20,
                kind: koma_restore::Censor::Bar
            },
            Work::Detect,
        ]
    );
    assert!(w.pipeline.variants("book", 2).is_empty());
    assert!(w.pipeline.variants("book", 3).is_empty());
    assert!(w.pipeline.accepted("book", 1).is_none());
}

#[test]
fn whole_book_withholds_a_remaining_bar_without_losing_the_original_masks() {
    let w = world(&[("book", 2)]);
    let bar = Rect::new(12, 20, 32, 10);
    *w.model.detected.lock().unwrap() = vec![("bar".into(), 0.99, bar)];
    *w.model.remaining.lock().unwrap() = vec![("bar".into(), 0.87, Rect::new(14, 20, 16, 8))];
    let recipe = Recipe::decensor_book();
    let pages = [("book".into(), vec![1, 2])];
    let mut rejected = square_masks(bar, Review::Auto);
    rejected.detected[0].class = "bar".into();
    assert!(rejected.edit(koma_restore::MaskEdit::Exclude(1)));
    w.pipeline.save_masks("book", 2, &rejected).unwrap();
    let id = w.pipeline.enqueue(&pages, &recipe, None)[0];
    let s = settle(&w.pipeline, all_final);
    let b = &s.batches[0];
    assert_eq!((b.done, b.skipped, b.unused), (0, 2, 0));
    assert_eq!((b.review_page, b.compare_page), (Some(1), None));
    assert!(w.pipeline.use_previews(id, 1).is_err());
    assert!(w.pipeline.variants("book", 1).is_empty());
    assert_eq!(w.pipeline.masks("book", 1).unwrap().detected[0].bounds, bar);
    assert_eq!(calls(&w), 3);
    assert!(w.pipeline.enqueue(&pages, &recipe, None).is_empty());
    assert_eq!(calls(&w), 3);
}

#[test]
fn using_book_previews_is_explicit_atomic_and_preserves_existing_choices() {
    let w = world(&[("book", 3)]);
    let pages = [("book".into(), vec![1, 2, 3])];
    let rect = Rect::new(12, 20, 32, 10);
    w.model
        .detected
        .lock()
        .unwrap()
        .push(("bar".into(), 0.99, rect));
    w.pipeline
        .enqueue(&[("book".into(), vec![1])], &Recipe::auto(), None);
    settle(&w.pipeline, all_final);
    let existing = w.pipeline.variants("book", 1)[0].id.clone();
    w.pipeline.accept(&existing).unwrap();
    let recipe = Recipe::decensor_book();
    let batch = w.pipeline.enqueue(&pages, &recipe, None)[0];
    let s = settle(&w.pipeline, all_final);
    assert_eq!((s.batches[0].done, s.batches[0].unused), (3, 2));
    assert!(w.pipeline.accepted("book", 2).is_none());
    w.pages
        .lock()
        .unwrap()
        .insert(("book".into(), 3), page_png(99));
    assert_eq!(
        w.pipeline.use_previews(batch, 2),
        Err(Failure::SourceChanged)
    );
    assert!(w.pipeline.accepted("book", 2).is_none());
    w.pages
        .lock()
        .unwrap()
        .insert(("book".into(), 3), page_png(3));
    assert!(w.pipeline.use_previews(batch, 3).is_err());
    w.pipeline.use_previews(batch, 2).unwrap();
    assert_eq!(w.pipeline.accepted("book", 1).unwrap().id, existing);
    assert!(w.pipeline.accepted("book", 2).is_some());
    assert!(w.pipeline.accepted("book", 3).is_some());
    assert_eq!(w.pipeline.snapshot().batches[0].unused, 0);
    let before = calls(&w);
    w.pipeline.enqueue(&pages, &recipe, None);
    settle(&w.pipeline, all_final);
    assert_eq!(calls(&w), before);
}

#[test]
fn diffusion_cream_routes_reviewed_bars_and_mosaics_without_redetecting() {
    use koma_restore::{Censor, JobState, MaskEdit};
    let mut w = world(&[("book", 1)]);
    let bar = Rect::new(8, 16, 32, 8);
    let mosaic = Rect::new(40, 52, 32, 24);
    *w.model.detected.lock().unwrap() = vec![
        ("bar".into(), 0.99, bar),
        ("mosaic".into(), 0.89, mosaic),
        ("bar".into(), 0.86, Rect::new(6, 100, 20, 10)),
    ];
    w.pipeline
        .enqueue(&[("book".into(), vec![1])], &Recipe::detect_only(), None);
    settle(&w.pipeline, all_final);
    let mut masks = w.pipeline.masks("book", 1).unwrap();
    let id = masks
        .pending()
        .iter()
        .find(|r| r.censor() == Some(Censor::Mosaic))
        .unwrap()
        .id;
    assert!(masks.edit(MaskEdit::Include(id)));
    let recipe = Recipe::decensor(79);
    assert_eq!(
        koma_desktop::restore_plan::features(&recipe),
        [koma_desktop::restore::Feature::DiffusionCream]
    );
    w.model
        .missing
        .lock()
        .unwrap()
        .extend([Op::Detect, Op::Reconstruct]);
    let job = w
        .pipeline
        .rerun_region("book", 1, &masks, &recipe, 79)
        .unwrap();
    assert_eq!(w.pipeline.job_state(job), Some(JobState::Queued));
    w.pipeline.shutdown();
    w.model.missing.lock().unwrap().remove(&Op::Reconstruct);
    let p = Pipeline::open(&w.root, w.model.clone(), source(&w.pages)).unwrap();
    settle(&p, all_final);
    let variants = p.variants("book", 1);
    assert_eq!(variants.len(), 1);
    assert_eq!(p.snapshot().batches[0].compare_page, Some(1));
    assert_eq!(
        p.job_state(job),
        Some(JobState::Done {
            variant: variants[0].id.clone()
        })
    );
    assert_eq!(
        w.model
            .calls
            .lock()
            .unwrap()
            .iter()
            .map(|c| c.0)
            .collect::<Vec<_>>(),
        [
            Work::Detect,
            Work::DiffusionCream {
                seed: 79,
                kind: Censor::Bar
            },
            Work::DiffusionCream {
                seed: 79,
                kind: Censor::Mosaic
            },
        ]
    );
    let page = image::open(&variants[0].path).unwrap().to_rgb8();
    let original = image::load_from_memory(&page_png(1)).unwrap().to_rgb8();
    let footprint = koma_restore::composite::grown(&masks.accepted(), 4);
    for (x, y, pixel) in page.enumerate_pixels() {
        if bar.contains(x, y) || mosaic.contains(x, y) {
            assert_eq!(pixel.0, [128; 3]);
        } else if !footprint.get(x, y) {
            assert_eq!(pixel, original.get_pixel(x, y));
        }
    }
    assert_eq!(p.rerun_region("book", 1, &masks, &recipe, 79).unwrap(), job);
    assert_eq!(calls(&w), 3);
    for region in &mut masks.detected {
        region.class = "bar".into();
    }
    assert_ne!(p.rerun_region("book", 1, &masks, &recipe, 79).unwrap(), job);
    settle(&p, all_final);
    assert_eq!(p.variants("book", 1).len(), 2);
    assert_eq!(calls(&w), 4);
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
fn work_that_needs_a_missing_model_waits_while_ready_steps_run() {
    let w = world(&[("book", 2)]);
    w.model.missing.lock().unwrap().insert(Op::Upscale);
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
    assert_eq!(calls(&w), 1, "only detect ran while upscale waited");
    assert_eq!(w.model.calls.lock().unwrap()[0].0, Work::Detect);
    w.model.missing.lock().unwrap().remove(&Op::Upscale);
    settle(&w.pipeline, |s| s.batches.iter().any(|b| b.done == 1));
    assert_eq!(calls(&w), 2, "it runs once the model is there");
}

#[test]
fn detect_then_reconstruct_rebuilds_only_auto_regions_of_every_class() {
    let w = world(&[("book", 1)]);
    let auto_rect = Rect::new(24, 32, 20, 20);
    let pending_rect = Rect::new(60, 12, 16, 16);
    let bar_rect = Rect::new(8, 8, 12, 12);
    *w.model.detected.lock().unwrap() = vec![
        ("mosaic".into(), 0.98, auto_rect),
        ("mosaic".into(), 0.88, pending_rect),
        ("bar".into(), 0.99, bar_rect),
    ];
    w.pipeline
        .enqueue(&[("book".into(), vec![1])], &Recipe::auto(), None);
    let s = settle(&w.pipeline, all_final);
    assert_eq!((s.batches[0].done, s.batches[0].failed), (1, 0));
    let recorded = w.model.calls.lock().unwrap();
    assert_eq!(recorded.len(), 2);
    assert_eq!(recorded[0].0, Work::Detect);
    assert!(matches!(recorded[1].0, Work::Reconstruct { .. }));
    drop(recorded);
    let masks = w.pipeline.masks("book", 1).expect("saved masks");
    assert_eq!(masks.regions().len(), 3, "a bar is kept like a mosaic");
    assert_eq!(masks.pending().len(), 1);
    let regions = masks.regions();
    let kept: Vec<(&str, Review)> = regions
        .iter()
        .map(|r| (r.class.as_str(), r.review))
        .collect();
    assert!(
        kept.contains(&("bar", Review::Auto)),
        "a confident bar is rebuilt without asking: {kept:?}"
    );
    let v = w.pipeline.variants("book", 1);
    assert_eq!(v.len(), 1);
    let original = image::load_from_memory(&page_png(1)).unwrap().to_rgb8();
    let result = image::open(&v[0].path).unwrap().to_rgb8();
    let feather = Recipe::auto().reconstruct.unwrap().feather;
    let mut grown = koma_restore::composite::grown(&Mask::from_rect(W, H, auto_rect), feather);
    grown.union_with(&koma_restore::composite::grown(
        &Mask::from_rect(W, H, bar_rect),
        feather,
    ));
    for (x, y, px) in result.enumerate_pixels() {
        if !grown.get(x, y) {
            assert_eq!(px, original.get_pixel(x, y), "outside auto mask at {x},{y}");
        } else if auto_rect.contains(x, y) || bar_rect.contains(x, y) {
            assert_eq!(px.0, [128, 128, 128], "inside auto mask at {x},{y}");
        }
    }
}

#[test]
fn deblur_area_blends_inside_and_keeps_outside_byte_identical() {
    let w = world(&[("book", 1)]);
    let area = Rect::new(20, 24, 30, 28);
    let mut r = Recipe::none();
    r.deblur = Some(DeblurSettings {
        strength: 0.5,
        scope: Scope::Area(area),
        auto: false,
    });
    w.pipeline.enqueue(&[("book".into(), vec![1])], &r, None);
    let s = settle(&w.pipeline, all_final);
    assert_eq!((s.batches[0].done, s.batches[0].failed), (1, 0));
    let recorded = w.model.calls.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].0, Work::Deblur);
    drop(recorded);
    let v = w.pipeline.variants("book", 1);
    assert_eq!(v.len(), 1);
    let original = image::load_from_memory(&page_png(1)).unwrap().to_rgb8();
    let result = image::open(&v[0].path).unwrap().to_rgb8();
    for (x, y, px) in result.enumerate_pixels() {
        let orig = original.get_pixel(x, y);
        if !area.contains(x, y) {
            assert_eq!(px, orig, "outside area at {x},{y}");
        } else {
            for c in 0..3 {
                let model = orig.0[c].saturating_add(20);
                let want =
                    (orig.0[c] as f32 + 0.5 * (model as f32 - orig.0[c] as f32)).round() as u8;
                assert_eq!(px.0[c], want, "channel {c} inside area at {x},{y}");
            }
        }
    }
}
