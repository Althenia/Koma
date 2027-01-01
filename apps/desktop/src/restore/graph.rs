//! The graphs Koma ships, filled for one job. Nobody edits a graph by hand: every `$name`
//! value in a template must receive exactly one value, and nothing else may be given.

use super::DeblurModel;
use super::manifest::{Deblurrer, Decensor, Detector, Upscale};
use serde_json::{Map, Value, json};

pub const DECENSOR: &str = include_str!("../../assets/restore/graphs/decensor.json");
const BAR: &str = include_str!("../../assets/restore/graphs/cream_bar.json");
const MOSAIC: &str = include_str!("../../assets/restore/graphs/cream_mosaic.json");
pub const UPSCALE: &str = include_str!("../../assets/restore/graphs/upscale.json");
pub const DETECT: &str = include_str!("../../assets/restore/graphs/detect.json");
pub const DEBLUR: &str = include_str!("../../assets/restore/graphs/deblur.json");

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unfilled {
    Missing(String),
    Unused(String),
    Template(String),
}

impl std::fmt::Display for Unfilled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing(name) => write!(f, "the graph needs ${name}"),
            Self::Unused(name) => write!(f, "the graph has no ${name}"),
            Self::Template(why) => write!(f, "the shipped graph can't be read: {why}"),
        }
    }
}

/// Replaces each `"$name"` string in `template` with `values[name]`.
/// Every node class the shipped graphs use; the smoke test requires them all.
pub fn required_nodes() -> Vec<String> {
    let mut nodes: Vec<String> = [DECENSOR, BAR, MOSAIC, UPSCALE, DETECT, DEBLUR]
        .iter()
        .filter_map(|text| serde_json::from_str::<Map<String, Value>>(text).ok())
        .flat_map(|graph| graph.into_values())
        .filter_map(|node| {
            node.get("class_type")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .collect();
    nodes.sort();
    nodes.dedup();
    nodes
}

pub fn fill(template: &str, values: &Map<String, Value>) -> Result<Value, Unfilled> {
    let template: Value =
        serde_json::from_str(template).map_err(|e| Unfilled::Template(e.to_string()))?;
    let mut used = std::collections::BTreeSet::new();
    let filled = walk(template, values, &mut used)?;
    if let Some(unused) = values.keys().find(|k| !used.contains(*k)) {
        return Err(Unfilled::Unused(unused.clone()));
    }
    Ok(filled)
}

fn walk(
    node: Value,
    values: &Map<String, Value>,
    used: &mut std::collections::BTreeSet<String>,
) -> Result<Value, Unfilled> {
    Ok(match node {
        Value::String(text) if text.starts_with('$') => {
            let name = &text[1..];
            let value = values
                .get(name)
                .ok_or_else(|| Unfilled::Missing(name.to_owned()))?;
            used.insert(name.to_owned());
            value.clone()
        }
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|v| walk(v, values, used))
                .collect::<Result<_, _>>()?,
        ),
        Value::Object(object) => Value::Object(
            object
                .into_iter()
                .map(|(k, v)| walk(v, values, used).map(|v| (k, v)))
                .collect::<Result<_, _>>()?,
        ),
        other => other,
    })
}

fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// DiffusionCreamPy Bar/Mosaic-CNet++ with Koma's crop and inverse-alpha mask.
pub fn diffusion_cream(
    kind: koma_restore::Censor,
    image: &str,
    output: &str,
    seed: u64,
) -> Result<Value, Unfilled> {
    let [checkpoint, union] = &*super::manifest::CREAM_MODELS;
    let template = match kind {
        koma_restore::Censor::Bar => BAR,
        koma_restore::Censor::Mosaic => MOSAIC,
    };
    fill(
        template,
        &object(json!({
            "checkpoint": checkpoint.artifact.name,
            "union": union.artifact.name,
            "image": image,
            "output": output,
            "seed": seed,
        })),
    )
}

/// The decensor graph for one input and seed, with the profile's pinned settings.
pub fn decensor(
    settings: &Decensor,
    image: &str,
    output: &str,
    seed: u64,
) -> Result<Value, Unfilled> {
    fill(
        DECENSOR,
        &object(json!({
            "dit": settings.dit,
            "vae": settings.vae,
            "weight_dtype": settings.weight_dtype,
            "image": image,
            "adapter": settings.adapter,
            "adapter_sha256": settings.adapter_sha256,
            "resolution": settings.resolution,
            "positive": settings.positive,
            "positive_sha256": settings.positive_sha256,
            "negative": settings.negative,
            "negative_sha256": settings.negative_sha256,
            "seed": seed,
            "steps": settings.steps,
            "cfg": settings.cfg,
            "sampler": settings.sampler,
            "scheduler": settings.scheduler,
            "shift": settings.shift,
            "uncond_skip": settings.uncond_skip,
            "spectrum": settings.spectrum,
            "compile": settings.compile,
            "output": output,
        })),
    )
}

/// The upscale graph for one input at 2× or 4×, starting at `tile` pixels.
pub fn upscale(
    settings: &Upscale,
    scale: u32,
    image: &str,
    output: &str,
    tile: u32,
) -> Result<Value, Unfilled> {
    let model = if scale == 4 {
        &settings.x4
    } else {
        &settings.x2
    };
    fill(
        UPSCALE,
        &object(json!({
            "image": image,
            "model": model,
            "tile": tile,
            "overlap": settings.overlap,
            "output": output,
        })),
    )
}

/// The detect graph for one page: every region at or above `floor`, written as `output`
/// (JSON) with the masks beside it.
pub fn detect(
    detector: &Detector,
    image: &str,
    output: &str,
    floor: f64,
) -> Result<Value, Unfilled> {
    fill(
        DETECT,
        &object(json!({
            "image": image,
            "model": detector.file,
            "model_id": detector.id,
            "sha256": detector.sha256,
            "floor": floor,
            "output": output,
        })),
    )
}

/// The deblur graph for one page: the model's full output at the page's size, saved in
/// the page's own mode (grey pages as the luma of the result, alpha kept).
pub fn deblur(
    deblurrer: &Deblurrer,
    model: DeblurModel,
    image: &str,
    output: &str,
) -> Result<Value, Unfilled> {
    fill(
        DEBLUR,
        &object(json!({
            "image": image,
            "model": deblurrer.file,
            "model_id": deblurrer.id,
            "arch": model.arch(),
            "sha256": deblurrer.sha256,
            "output": output,
        })),
    )
}
