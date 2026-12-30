//! Results of a `detect` job: one JSON file and one mask PNG per region.
//!
//! The runtime writes `<name>.json` and `<name>-<k>.png` in its output folder. Koma checks
//! them and publishes them next to the job's output as `<output>` and
//! `<output stem>-<k>.png`, the JSON last, so a reader that finds the JSON finds every
//! mask it names.

use super::provision::png_size;
use super::store::{publish, write_atomic};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// Lowest score a `detect` job reports. Koma's thresholds are applied by the caller.
pub const FLOOR: f64 = 0.05;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Detection {
    /// Stable detector id, such as `hentai-mrcnn-268`.
    pub model: String,
    /// SHA-256 of the detector file.
    pub revision: String,
    pub width: u32,
    pub height: u32,
    pub regions: Vec<Region>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Region {
    /// The detector's class name, such as `mosaic` or `bar`.
    pub class: String,
    /// The detector's score for that class, `0..=1`.
    pub score: f64,
    /// Where the mask lies on the page, in page pixels.
    pub bounds: Bounds,
    /// File name of an 8-bit grey PNG of `bounds` size beside the JSON; inside at ≥ 128.
    pub mask: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bounds {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

fn invalid(why: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

fn mask_path(output: &Path, k: usize) -> PathBuf {
    let stem = output.file_stem().unwrap_or_default().to_string_lossy();
    output.with_file_name(format!("{stem}-{k}.png"))
}

/// Reads the runtime's `produced` JSON, checks it against the page size and its masks,
/// and publishes it at `output` with the masks beside it. Masks an earlier result left
/// at higher numbers are removed. The produced files are left for the caller.
pub fn publish_detection(
    produced: &Path,
    output: &Path,
    page: (u32, u32),
    model: &str,
    revision: &str,
) -> io::Result<Detection> {
    let text = fs::read_to_string(produced)?;
    let mut detection: Detection =
        serde_json::from_str(&text).map_err(|e| invalid(format!("detection result: {e}")))?;
    if (detection.width, detection.height) != page {
        return Err(invalid(format!(
            "the result is for a {}×{} page, not {}×{}",
            detection.width, detection.height, page.0, page.1
        )));
    }
    if detection.model != model || detection.revision != revision {
        return Err(invalid(format!(
            "the result names {} {}, not {model} {revision}",
            detection.model, detection.revision
        )));
    }
    let folder = produced.parent().unwrap_or(Path::new("."));
    let mut sources = Vec::with_capacity(detection.regions.len());
    for region in &detection.regions {
        let b = region.bounds;
        let inside = b.width > 0
            && b.height > 0
            && u64::from(b.x) + u64::from(b.width) <= u64::from(page.0)
            && u64::from(b.y) + u64::from(b.height) <= u64::from(page.1);
        let plain = !region.mask.is_empty()
            && Path::new(&region.mask)
                .file_name()
                .map(|n| n.to_string_lossy())
                == Some(region.mask.as_str().into())
            && region.mask.ends_with(".png");
        if !inside || !plain || !(0.0..=1.0).contains(&region.score) || region.class.is_empty() {
            return Err(invalid(format!("region {:?} is malformed", region.mask)));
        }
        let source = folder.join(&region.mask);
        match png_size(&source) {
            Some(size) if size == (b.width, b.height) => sources.push(source),
            other => {
                return Err(invalid(format!(
                    "mask {} is {other:?}, not {}×{}",
                    region.mask, b.width, b.height
                )));
            }
        }
    }
    if let Some(folder) = output.parent() {
        fs::create_dir_all(folder)?;
    }
    for (k, (region, source)) in detection.regions.iter_mut().zip(&sources).enumerate() {
        let target = mask_path(output, k);
        publish(source, &target)?;
        region.mask = target
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
    }
    let mut k = detection.regions.len();
    while mask_path(output, k).exists() {
        fs::remove_file(mask_path(output, k))?;
        k += 1;
    }
    let bytes = serde_json::to_vec(&detection).map_err(|e| invalid(e.to_string()))?;
    write_atomic(output, &bytes)?;
    Ok(detection)
}
