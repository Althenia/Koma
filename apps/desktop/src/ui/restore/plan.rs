//! What the enhance sheet asks for before anything runs: which pages, which steps, how many
//! pages that is and about how much room the results take.

use crate::restore::Feature;
use koma_restore::{
    DeblurSettings, DetectSettings, Op, Preset, Recipe, Scale, Scope, UpscaleSettings,
};

/// Which pages a run covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// One page, counted from 1.
    Page(usize),
    /// Pages `first..=last`, counted from 1.
    Range(usize, usize),
    /// Every page of the book.
    Book,
    /// Every page of several books, by library URL.
    Books(Vec<String>),
}

impl Target {
    /// The pages of one book this covers, counted from 1, in reading order.
    pub fn pages(&self, total: usize) -> Vec<usize> {
        match *self {
            Target::Page(p) if (1..=total).contains(&p) => vec![p],
            Target::Page(_) => vec![],
            Target::Range(a, b) => {
                let (a, b) = (a.min(b).max(1), a.max(b).min(total));
                (a..=b).collect()
            }
            Target::Book | Target::Books(_) => (1..=total).collect(),
        }
    }

    /// The same range with its ends inside the book and in order.
    pub fn settled(self, total: usize) -> Self {
        match self {
            Target::Range(a, b) => {
                let (a, b) = (
                    a.min(b).clamp(1, total.max(1)),
                    a.max(b).clamp(1, total.max(1)),
                );
                if a == b {
                    Target::Page(a)
                } else {
                    Target::Range(a, b)
                }
            }
            other => other,
        }
    }
}

/// A step a person can switch on or off in the sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Detect,
    Reconstruct,
    Deblur,
    Upscale,
}

impl Step {
    pub const ALL: [Step; 4] = [Step::Detect, Step::Reconstruct, Step::Deblur, Step::Upscale];

    pub fn op(self) -> Op {
        match self {
            Step::Detect => Op::Detect,
            Step::Reconstruct => Op::Reconstruct,
            Step::Deblur => Op::Deblur,
            Step::Upscale => Op::Upscale,
        }
    }

    /// The name shown on the switch.
    pub fn label(self) -> &'static str {
        match self {
            Step::Detect => "Find censored areas",
            Step::Reconstruct => "Rebuild censored areas",
            Step::Deblur => "Remove blur",
            Step::Upscale => "Enlarge",
        }
    }

    /// One line under the switch.
    pub fn hint(self) -> &'static str {
        match self {
            Step::Detect => "Marks mosaic and bar areas without changing the page",
            Step::Reconstruct => "Generated detail is an approximation, not the original",
            Step::Deblur => "Sharpens motion and focus blur",
            Step::Upscale => "Redraws the page at a larger size",
        }
    }
}

/// Turns one step on or off and keeps the recipe consistent: rebuilding needs censored areas
/// to be found first, so switching it on finds them too and switching finding off stops rebuilding.
pub fn toggle(recipe: &Recipe, step: Step, on: bool) -> Recipe {
    let mut r = recipe.clone();
    match step {
        Step::Detect => {
            r.detect = on.then(|| recipe.detect.unwrap_or_default());
            if !on {
                r.reconstruct = None;
            }
        }
        Step::Reconstruct => {
            r.reconstruct = on.then(|| recipe.reconstruct.unwrap_or_default());
            if on && r.detect.is_none() {
                r.detect = Some(DetectSettings::default());
            }
        }
        Step::Deblur => {
            r.deblur = on.then(|| {
                let mut d = recipe.deblur.unwrap_or_default();
                if d.strength <= 0. {
                    d.strength = DeblurSettings::default().strength;
                }
                d
            });
        }
        Step::Upscale => r.upscale = on.then(|| recipe.upscale.unwrap_or_default()),
    }
    settle(r)
}

/// A changed recipe is Custom, unless it came back to exactly what Auto runs.
fn settle(mut r: Recipe) -> Recipe {
    r.preset = Preset::Auto;
    if r != Recipe::auto() {
        r.preset = Preset::Custom;
    }
    r
}

/// Detection alone: masks and scores, no pixels change.
pub fn detect_only(recipe: &Recipe) -> bool {
    recipe.enabled(Op::Detect) && !recipe.makes_pixels()
}

pub fn set_scale(recipe: &Recipe, scale: Scale) -> Recipe {
    let mut r = recipe.clone();
    r.upscale = Some(UpscaleSettings { scale });
    settle(r)
}

/// Deblur strength in tenths, from 1 to 10.
pub fn set_strength(recipe: &Recipe, tenths: i32) -> Recipe {
    let mut r = recipe.clone();
    let mut d = r.deblur.unwrap_or_default();
    d.strength = (tenths.clamp(1, 10) as f32) / 10.;
    r.deblur = Some(d);
    settle(r)
}

pub fn strength(recipe: &Recipe) -> i32 {
    recipe
        .deblur
        .map_or(8, |d| (d.strength * 10.).round() as i32)
        .clamp(1, 10)
}

pub fn set_local(recipe: &Recipe, local: bool) -> Recipe {
    let mut r = recipe.clone();
    let mut d = r.deblur.unwrap_or_default();
    d.scope = if local { Scope::Local } else { Scope::Global };
    r.deblur = Some(d);
    settle(r)
}

pub fn set_seed(recipe: &Recipe, seed: u64) -> Recipe {
    let mut r = recipe.clone();
    let mut s = r.reconstruct.unwrap_or_default();
    s.seed = seed;
    r.reconstruct = Some(s);
    settle(r)
}

/// A file name for an exported book: the title without characters file systems refuse,
/// short enough for every system, never empty and never hidden.
pub fn export_name(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let words = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let name: String = words.trim_matches('.').trim().chars().take(80).collect();
    let name = name.trim().to_owned();
    if name.is_empty() { "Book".into() } else { name }
}

/// Names of stored steps, for results whose exact settings are not shown.
pub fn op_names(ops: &[Op]) -> Vec<&'static str> {
    ops.iter()
        .map(|op| match op {
            Op::Detect => "Find",
            Op::Reconstruct => "Rebuild",
            Op::Deblur => "Deblur",
            Op::Upscale => "Enlarge",
        })
        .collect()
}

/// The steps that will run, in their fixed order, as the sheet names them.
pub fn effective(recipe: &Recipe) -> Vec<&'static str> {
    recipe
        .ops()
        .into_iter()
        .map(|op| match op {
            Op::Detect => "Find",
            Op::Reconstruct if recipe.uses_diffusion_cream() => "Decensor",
            Op::Reconstruct => "Rebuild",
            Op::Deblur => "Deblur",
            Op::Upscale => match recipe.upscale.map(|u| u.scale) {
                Some(Scale::X4) => "Enlarge 4×",
                _ => "Enlarge 2×",
            },
        })
        .collect()
}

/// About how many bytes the results take. A result is stored losslessly at its output size as
/// three bytes a pixel, and line art compresses to roughly a third of that, so about one byte a
/// pixel. Detection alone stores only masks.
pub fn estimate(recipe: &Recipe, sizes: impl IntoIterator<Item = (u32, u32)>) -> u64 {
    if !recipe.makes_pixels() {
        return 0;
    }
    let factor = recipe.upscale.map_or(1, |u| u64::from(u.scale.factor()));
    sizes
        .into_iter()
        .map(|(w, h)| u64::from(w) * u64::from(h) * factor * factor)
        .sum()
}

/// A page whose size is not known yet counts as a typical scanned page.
pub const TYPICAL: (u32, u32) = (1280, 1810);

/// Parses a typed seed. Empty or invalid text keeps the current one.
pub fn seed(text: &str) -> Option<u64> {
    text.trim().parse().ok()
}

/// The runtime parts a recipe needs.
pub fn features(recipe: &Recipe) -> Vec<Feature> {
    let mut f = vec![];
    if recipe.detect.is_some() {
        f.push(Feature::Detect);
    }
    if recipe.reconstruct.is_some() {
        f.push(if recipe.uses_diffusion_cream() {
            Feature::DiffusionCream
        } else {
            Feature::Decensor
        });
    }
    if recipe.enabled(Op::Deblur) {
        f.push(Feature::Deblur);
    }
    if recipe.upscale.is_some() {
        f.push(Feature::Upscale);
    }
    f
}

/// The recipe as it runs on a computer that can or can't rebuild censored areas. Without
/// rebuilding, they are still found, so the person can review them.
pub fn runnable(recipe: &Recipe, can_rebuild: bool) -> Recipe {
    if can_rebuild {
        recipe.clone()
    } else {
        toggle(recipe, Step::Reconstruct, false)
    }
}

/// The runtime parts worth installing on a computer that can or can't rebuild censored areas.
pub fn installable(features: &[Feature], can_rebuild: bool) -> Vec<Feature> {
    features
        .iter()
        .copied()
        .filter(|f| can_rebuild || !matches!(f, Feature::Decensor | Feature::DiffusionCream))
        .collect()
}
