//! Mosaic detection on the original page, without manual boxes.

use crate::{DetectSettings, Mask, PageMasks, Raster, Region, Review};

/// Default score at or above which Auto processes a region.
pub const AUTO_SCORE: f32 = 0.75;
/// Default score at or above which a region is offered for review.
pub const REVIEW_SCORE: f32 = 0.45;

/// Candidate mosaics found on one page.
#[derive(Clone, Debug, PartialEq)]
pub struct Detection {
    pub width: u32,
    pub height: u32,
    /// Regions at or above the review threshold, highest score first.
    pub regions: Vec<Region>,
    /// How strongly the page shows an 8×8 JPEG block grid, `0.0` for none.
    pub jpeg_blocking: f32,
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
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Detector {
    pub settings: DetectSettings,
}

impl Detector {
    pub fn new(settings: DetectSettings) -> Self {
        Self { settings }
    }

    pub fn detect(&self, page: &Raster) -> Detection {
        Detection {
            width: page.width,
            height: page.height,
            regions: Vec::new(),
            jpeg_blocking: 0.0,
        }
    }
}
