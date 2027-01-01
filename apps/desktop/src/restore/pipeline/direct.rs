//! Direct whole-book jobs. The manual editor and preview recipes never enter this path.
use super::*;
use koma_restore::{DetectSettings, MaskEdit, Review};

const MAX_PASSES: usize = 4;

fn seed() -> Result<u64, Failure> {
    getrandom::u64()
        .map(|s| s >> 11)
        .map_err(|_| Failure::WorkerStopped)
}

// The detector has no sampler seed. Give it both the exact page and a fresh,
// mirrored exposure, then map its masks back to original coordinates. Neither
// transformation reaches the repair input or the stored image.
fn scan(
    call: &Call,
    name: &str,
    page: &Raster,
    progress: &dyn Fn(f32),
) -> Result<PageMasks, Failure> {
    let review = koma_restore::detect::REVIEW_SCORE;
    let settings = DetectSettings {
        auto: review,
        review,
    };
    let mut found = detect_step(call, name, page, &settings, &|p| progress(p * 0.5))?;
    if (call.stop)() {
        return Err(Failure::WorkerStopped);
    }
    let shift = seed()?;
    let delta = (shift % 12 + 1) as i32 * if shift & 16 == 0 { 1 } else { -1 };
    let alternate = Raster::from_image(page.to_image().fliph().brighten(delta));
    let extra = detect_step(call, &format!("{name}-alt"), &alternate, &settings, &|p| {
        progress(0.5 + p * 0.5)
    })?;
    for mut region in extra.detected {
        let mut data = region.mask.to_page();
        for row in data.chunks_exact_mut(page.width as usize) {
            row.reverse();
        }
        region.mask = Mask::from_page(page.width, page.height, &data);
        region.bounds = region.mask.bounds().ok_or(Failure::ModelOutput)?;
        if !found
            .detected
            .iter()
            .any(|r| r.class == region.class && r.mask == region.mask)
        {
            region.id = found.detected.len() as u32;
            found.detected.push(region);
        }
    }
    Ok(found)
}

pub(super) fn run(
    call: &Call,
    job: &koma_restore::Job,
    mut image: Raster,
    saved: Option<PageMasks>,
    source: String,
    step: &dyn Fn(f32),
) -> Result<Outcome, Failure> {
    let mut regions = scan(call, "detect", &image, &|p| step(p * 0.1))?;
    // Retain the exact submitted selections, including brush edits, and do not
    // replace an editor's masks with detections from a generated candidate.
    let mut protected = Mask::empty(image.width, image.height);
    if let Some(original) = saved {
        for region in original.regions() {
            if region.review == Review::Rejected {
                protected.union_with(&region.mask);
            }
        }
        for edit in &original.edits {
            if let MaskEdit::Erase(shape) = edit {
                protected.paint(shape, true);
            }
        }
        let chosen = original.accepted();
        protected.subtract(&chosen);
        if !original.edits.is_empty() {
            let mut fresh = regions.detected;
            regions = original;
            let mut id = regions.detected.iter().map(|r| r.id).max().unwrap_or(0);
            for r in &mut fresh {
                id = id.checked_add(1).ok_or(Failure::ModelOutput)?;
                r.id = id;
            }
            regions.detected.extend(fresh);
        } else {
            for mut r in original.detected.into_iter().filter(|r| r.accepted()) {
                if !regions
                    .detected
                    .iter()
                    .any(|other| other.class == r.class && other.mask == r.mask)
                {
                    r.id = regions.detected.len() as u32;
                    regions.detected.push(r);
                }
            }
        }
    } else {
        regions.source = Some(source.clone());
        write_masks(&call.inner.root, &job.page, &regions).map_err(|_| Failure::Storage)?;
    }
    let mut selection = regions.accepted();
    selection.subtract(&protected);
    if selection.is_empty() {
        return Ok(Outcome::Skipped(Skip::Clean));
    }
    let first = seed()?;
    let recipe = job.recipe.with_seed(first);
    let mut key = result_key(
        &source,
        &job.page,
        &recipe,
        Some(&selection),
        Some(&regions),
        &call.inner.model.revisions(),
    );
    key.runtime.push_str(":direct-1");
    let mut settings = recipe.reconstruct.ok_or(Failure::Unsupported)?;
    for pass in 1..=MAX_PASSES {
        if (call.stop)() {
            return Err(Failure::WorkerStopped);
        }
        if pass > 1 {
            settings.seed = seed()?;
        }
        let folder = call.folder.join(format!("pass-{pass}"));
        let round = Call {
            folder: &folder,
            ..*call
        };
        let span = 0.9 / MAX_PASSES as f32;
        let start = 0.1 + (pass - 1) as f32 * span;
        rebuild(&round, &mut image, &regions, &selection, settings, &|p| {
            step(start + span * p * 0.8)
        })?;
        if (call.stop)() {
            return Err(Failure::WorkerStopped);
        }
        regions = scan(&round, "verify", &image, &|p| {
            step(start + span * (0.8 + p * 0.2))
        })?;
        selection = regions.accepted();
        selection.subtract(&protected);
        if selection.is_empty() {
            let current = (call.inner.source)(&job.page.book, job.page.index as usize + 1)
                .map_err(|_| Failure::SourceMissing)?;
            if digest(&current) != source {
                return Err(Failure::SourceChanged);
            }
            step(1.);
            return Ok(Outcome::Result(Box::new((key, image))));
        }
    }
    Ok(Outcome::Skipped(Skip::Review))
}
