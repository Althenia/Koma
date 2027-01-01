//! What a person asks restoration to do, in the order it always runs.

use crate::{Error, Rect, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One restoration step. Steps always run in [`Op::ORDER`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Op {
    Detect,
    Reconstruct,
    Deblur,
    Upscale,
}

impl Op {
    pub const ORDER: [Op; 4] = [Op::Detect, Op::Reconstruct, Op::Deblur, Op::Upscale];

    /// Steps that run a pinned model in the runtime.
    pub fn needs_model(self) -> bool {
        matches!(
            self,
            Op::Detect | Op::Reconstruct | Op::Deblur | Op::Upscale
        )
    }
}

/// Mosaic detection thresholds on a region's score.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DetectSettings {
    /// At or above this score a region is processed by Auto.
    pub auto: f32,
    /// At or above this score (and below `auto`) a region waits for review; lower ones are dropped.
    pub review: f32,
}

impl Default for DetectSettings {
    fn default() -> Self {
        Self {
            auto: crate::detect::AUTO_SCORE,
            review: crate::detect::REVIEW_SCORE,
        }
    }
}

/// How much of the page the reconstruction model sees around a mask.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Context {
    /// The mask's box padded by this many source pixels on each side.
    Crop { pad: u32 },
    /// The whole page, for masks whose surroundings a crop would cut apart.
    FullPage,
}

impl Default for Context {
    fn default() -> Self {
        Context::Crop { pad: 96 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReconstructSettings {
    /// Use the reviewed bar and mosaic workflows instead of Auto's MOSS adapter.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub diffusion_cream: bool,
    pub seed: u64,
    pub steps: u32,
    pub context: Context,
    /// Width in pixels of the blend just inside the mask edge.
    pub feather: u32,
}

impl Default for ReconstructSettings {
    fn default() -> Self {
        Self {
            diffusion_cream: false,
            seed: 0,
            steps: 20,
            context: Context::default(),
            feather: 4,
        }
    }
}

/// Where deblur applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Scope {
    /// One blur estimate for the whole page.
    Global,
    /// A blur estimate per tile, so sharp parts stay as they are.
    Local,
    /// Only inside this rectangle of the page.
    Area(Rect),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeblurSettings {
    /// `0.0` leaves the page alone, `1.0` applies the full deconvolution.
    pub strength: f32,
    pub scope: Scope,
    /// Skip pages (or tiles) that do not measure as blurred.
    pub auto: bool,
}

impl Default for DeblurSettings {
    fn default() -> Self {
        Self {
            strength: 0.8,
            scope: Scope::Local,
            auto: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Scale {
    X2,
    X4,
}

impl Scale {
    pub fn factor(self) -> u32 {
        match self {
            Scale::X2 => 2,
            Scale::X4 => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UpscaleSettings {
    pub scale: Scale,
}

impl Default for UpscaleSettings {
    fn default() -> Self {
        Self { scale: Scale::X2 }
    }
}

/// Which preset a recipe came from, so the interface can say "Auto" or "Custom".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Preset {
    #[default]
    Auto,
    Custom,
}

/// The steps to run on a page. A step that is `None` is skipped.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Recipe {
    #[serde(default)]
    pub preset: Preset,
    pub detect: Option<DetectSettings>,
    pub reconstruct: Option<ReconstructSettings>,
    pub deblur: Option<DeblurSettings>,
    pub upscale: Option<UpscaleSettings>,
}

impl Default for Recipe {
    fn default() -> Self {
        Self::auto()
    }
}

impl Recipe {
    /// One click: find mosaics and reconstruct confident ones; no deblur, no upscale.
    pub fn auto() -> Self {
        Self {
            preset: Preset::Auto,
            detect: Some(DetectSettings::default()),
            reconstruct: Some(ReconstructSettings::default()),
            // Off until a published no-reference quality model can gate it.
            deblur: None,
            upscale: None,
        }
    }

    /// DiffusionCreamPy acts on a submitted mask, without detecting the page again.
    pub fn decensor(seed: u64) -> Self {
        Self {
            reconstruct: Some(ReconstructSettings {
                diffusion_cream: true,
                seed,
                steps: 10,
                context: Context::Crop { pad: 128 },
                feather: 4,
            }),
            ..Self::none()
        }
    }

    /// Reuse saved decisions and detect any pages that have not been scanned yet.
    pub fn decensor_book() -> Self {
        Self {
            detect: Some(DetectSettings::default()),
            ..Self::decensor(20)
        }
    }

    pub fn uses_diffusion_cream(&self) -> bool {
        self.reconstruct.is_some_and(|s| s.diffusion_cream)
    }

    /// Detection alone: masks and scores, no pixels change.
    pub fn detect_only() -> Self {
        Self {
            preset: Preset::Custom,
            detect: Some(DetectSettings::default()),
            reconstruct: None,
            deblur: None,
            upscale: None,
        }
    }

    pub fn none() -> Self {
        Self {
            preset: Preset::Custom,
            detect: None,
            reconstruct: None,
            deblur: None,
            upscale: None,
        }
    }

    /// Enabled steps in the order they run.
    pub fn ops(&self) -> Vec<Op> {
        Op::ORDER
            .into_iter()
            .filter(|op| self.enabled(*op))
            .collect()
    }

    pub fn enabled(&self, op: Op) -> bool {
        match op {
            Op::Detect => self.detect.is_some(),
            Op::Reconstruct => self.reconstruct.is_some(),
            Op::Deblur => self.deblur.is_some_and(|d| d.strength > 0.0),
            Op::Upscale => self.upscale.is_some(),
        }
    }

    pub fn is_noop(&self) -> bool {
        self.ops().is_empty()
    }

    /// True when the recipe changes pixels (detection alone does not).
    pub fn makes_pixels(&self) -> bool {
        self.ops().iter().any(|op| *op != Op::Detect)
    }

    /// Checks ranges; the same recipe is refused before any work is queued.
    pub fn validate(&self) -> Result<()> {
        if let Some(d) = self.detect
            && !(0.0..=1.0).contains(&d.review)
                | !(0.0..=1.0).contains(&d.auto)
                | (d.review > d.auto)
        {
            return Err(Error::Invalid(
                "detection thresholds must satisfy 0 ≤ review ≤ auto ≤ 1".into(),
            ));
        }
        if let Some(d) = self.deblur
            && !(0.0..=1.0).contains(&d.strength)
        {
            return Err(Error::Invalid(
                "deblur strength must be between 0 and 1".into(),
            ));
        }
        if let Some(r) = self.reconstruct {
            if r.steps == 0 || r.steps > 200 {
                return Err(Error::Invalid(
                    "reconstruction steps must be between 1 and 200".into(),
                ));
            }
            if r.feather > 64 {
                return Err(Error::Invalid("feather must be at most 64 pixels".into()));
            }
        }
        Ok(())
    }

    /// The settings of each enabled step, in run order, as stable text for keys.
    pub fn ordered_settings(&self) -> Vec<(Op, String)> {
        let text = |v: serde_json::Value| v.to_string();
        self.ops()
            .into_iter()
            .map(|op| {
                let s = match op {
                    Op::Detect => text(serde_json::json!(self.detect)),
                    Op::Reconstruct => text(serde_json::json!(self.reconstruct)),
                    Op::Deblur => text(serde_json::json!(self.deblur)),
                    Op::Upscale => text(serde_json::json!(self.upscale)),
                };
                (op, s)
            })
            .collect()
    }

    pub fn seed(&self) -> u64 {
        self.reconstruct.map_or(0, |r| r.seed)
    }

    /// The same recipe with another reconstruction seed, for rerunning a region.
    pub fn with_seed(&self, seed: u64) -> Self {
        let mut r = self.clone();
        if let Some(rec) = r.reconstruct.as_mut() {
            rec.seed = seed;
            r.preset = Preset::Custom;
        }
        r
    }
}

/// Remembered recipes: one default and overrides per book.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Defaults {
    pub recipe: Recipe,
    #[serde(default)]
    pub books: BTreeMap<String, Recipe>,
}

impl Defaults {
    pub fn for_book(&self, book: &str) -> &Recipe {
        self.books.get(book).unwrap_or(&self.recipe)
    }

    pub fn set_book(&mut self, book: &str, recipe: Recipe) {
        if recipe == self.recipe {
            self.books.remove(book);
        } else {
            self.books.insert(book.to_string(), recipe);
        }
    }

    pub fn clear_book(&mut self, book: &str) {
        self.books.remove(book);
    }
}
