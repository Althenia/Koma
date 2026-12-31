//! Mosaic detection results from Koma's runtime detector, in source coordinates.
//!
//! Detection runs a pinned segmentation model in the desktop runtime. This module reads the
//! runtime's JSON and per-region mask PNGs, keeps every class the detector names as a censor,
//! and classifies each region as Auto (processed without asking), Pending (queued for review)
//! or dropped by score.

use crate::{DetectSettings, Error, Mask, PageMasks, Raster, Rect, Region, Result, Review};
use serde::Deserialize;
use std::path::Path;

/// Default score at or above which Auto processes a region.
/// Selected on run-1 and run-2 Pepper&Carrot real-art pages with `hentai-mrcnn-268`.
pub const AUTO_SCORE: f32 = 0.95;
/// Default score at or above which a region is offered for review.
pub const REVIEW_SCORE: f32 = 0.85;

/// The class of a pixelated censor.
pub const MOSAIC_CLASS: &str = "mosaic";
/// The detector's null class: plain paper or a solid fill, not a censor of anything.
/// A solid or translucent bar is named `bar`, which [`crate::Censor::from_class`] reads.
pub const BACKGROUND_CLASS: &str = "background";

/// Candidate mosaics found on one page.
#[derive(Clone, Debug, PartialEq)]
pub struct Detection {
    pub width: u32,
    pub height: u32,
    /// Regions at or above the review threshold, highest score first.
    pub regions: Vec<Region>,
}

impl Detection {
    /// The mask Auto would reconstruct: high-confidence regions only.
    pub fn accepted(&self) -> Mask {
        let mut m = Mask::empty(self.width, self.height);
        for r in self.regions.iter().filter(|r| r.review == Review::Auto) {
            m.union_with(&r.mask);
        }
        m
    }

    pub fn pending(&self) -> impl Iterator<Item = &Region> {
        self.regions.iter().filter(|r| r.review == Review::Pending)
    }

    /// No region at all, so reconstruction is skipped for this page.
    pub fn is_clean(&self) -> bool {
        self.regions.is_empty()
    }

    pub fn into_masks(self) -> PageMasks {
        PageMasks::new(self.width, self.height, self.regions)
    }

    /// Censored regions from a `detect` result: at or above `settings.auto` they go to Auto,
    /// at or above `settings.review` they wait for review, lower ones are dropped. Every
    /// class the detector names as a censor is kept, so a bar is rebuilt like a mosaic; only
    /// the detector's null `background` class is dropped. Highest score first.
    pub fn from_model(output: &ModelOutput, settings: &DetectSettings) -> Result<Self> {
        let mut found: Vec<&ModelRegion> = output
            .regions
            .iter()
            .filter(|r| r.class != BACKGROUND_CLASS && r.score >= settings.review)
            .filter(|r| !r.mask.is_empty())
            .collect();
        found.sort_by(|a, b| b.score.total_cmp(&a.score));
        let regions = found
            .into_iter()
            .enumerate()
            .map(|(id, r)| Region {
                id: id as u32,
                class: r.class.clone(),
                bounds: r.mask.bounds().unwrap_or(r.bounds),
                score: r.score,
                cell: 0.0,
                mask: r.mask.clone(),
                review: if r.score >= settings.auto {
                    Review::Auto
                } else {
                    Review::Pending
                },
            })
            .collect();
        Ok(Self {
            width: output.width,
            height: output.height,
            regions,
        })
    }
}

/// One region from the runtime's `detect` job, in page pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelRegion {
    /// The model's class name, such as `mosaic` or `bar`.
    pub class: String,
    /// The model's confidence in `0.0..=1.0`.
    pub score: f32,
    pub bounds: Rect,
    pub mask: Mask,
}

/// The result of one `detect` job: every region the model found, of every class.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelOutput {
    /// Stable model id, such as `hentai-mrcnn-268`.
    pub model: String,
    /// SHA-256 of the weights; joins the variant key.
    pub revision: String,
    pub width: u32,
    pub height: u32,
    pub regions: Vec<ModelRegion>,
}

#[derive(Deserialize)]
struct RawOutput {
    model: String,
    revision: String,
    width: u32,
    height: u32,
    regions: Vec<RawRegion>,
}

#[derive(Deserialize)]
struct RawRegion {
    class: String,
    score: f32,
    bounds: Rect,
    mask: String,
}

impl ModelOutput {
    /// Reads a `detect` result: the JSON file and the bounds-sized mask PNGs beside it, where a
    /// pixel of 128 or more is inside.
    pub fn read(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path)?;
        let raw: RawOutput = serde_json::from_slice(&bytes)
            .map_err(|e| Error::Corrupt(format!("detect result: {e}")))?;
        let dir = path.parent().unwrap_or(Path::new("."));
        let mut regions = Vec::with_capacity(raw.regions.len());
        for r in raw.regions {
            let b = r.bounds;
            if !(0.0..=1.0).contains(&r.score) {
                return Err(Error::Corrupt(format!("score {} outside 0..1", r.score)));
            }
            if b.width == 0
                || b.height == 0
                || b.x.checked_add(b.width).is_none_or(|e| e > raw.width)
                || b.y.checked_add(b.height).is_none_or(|e| e > raw.height)
            {
                return Err(Error::Corrupt(format!("bounds {b:?} leave the page")));
            }
            let name = Path::new(&r.mask);
            if name.components().count() != 1 {
                return Err(Error::Corrupt(format!(
                    "mask {} is not beside the result",
                    r.mask
                )));
            }
            let img = image::open(dir.join(name))
                .map_err(|e| Error::Image(e.to_string()))?
                .to_luma8();
            if img.dimensions() != (b.width, b.height) {
                return Err(Error::Corrupt(format!(
                    "mask {} is {:?}, bounds are {}×{}",
                    r.mask,
                    img.dimensions(),
                    b.width,
                    b.height
                )));
            }
            let mut coverage = vec![0u8; raw.width as usize * raw.height as usize];
            for (x, y, v) in img.enumerate_pixels() {
                if v.0[0] >= 128 {
                    coverage[(b.y + y) as usize * raw.width as usize + (b.x + x) as usize] = 255;
                }
            }
            regions.push(ModelRegion {
                class: r.class,
                score: r.score,
                bounds: b,
                mask: Mask::from_page(raw.width, raw.height, &coverage),
            });
        }
        Ok(Self {
            model: raw.model,
            revision: raw.revision,
            width: raw.width,
            height: raw.height,
            regions,
        })
    }

    /// Refuses a result that was made for a page of another size.
    pub fn check(&self, page: &Raster) -> Result<()> {
        if (self.width, self.height) == (page.width, page.height) {
            Ok(())
        } else {
            Err(Error::Invalid(format!(
                "detect result is {}×{}, page is {}×{}",
                self.width, self.height, page.width, page.height
            )))
        }
    }
}
