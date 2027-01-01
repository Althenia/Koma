//! The list of everything Koma's restoration runtime installs, per platform.
//!
//! One manifest is compiled into Koma. Newer ones are published beside the releases and
//! accepted only with a valid Ed25519 signature from the key whose public half is built
//! in, a higher serial than the installed set, the same schema and an app version Koma
//! meets.

use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};

/// The manifest Koma ships with, and its detached signature (base64).
pub const EMBEDDED: &str = include_str!("../../assets/restore/manifest.json");
pub const EMBEDDED_SIGNATURE: &str = include_str!("../../assets/restore/manifest.json.sig");
/// Public half of the release key that signs runtime manifests (raw 32 bytes, base64).
pub const PUBLIC_KEY: &str = include_str!("../../assets/restore/manifest-key.pub");
/// Where updated manifests are published.
pub const REMOTE: &str = "https://github.com/Althenia/Koma/releases/download/runtime-manifest/koma-runtime-manifest.json";
pub const SCHEMA: u32 = 1;
/// Folder below the set's `models` that detector files are linked into.
pub const DETECT_FOLDER: &str = "koma_detect";
/// Folder below the set's `models` that deblur weights are linked into.
pub const DEBLUR_FOLDER: &str = "koma_deblur";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    /// Grows with every published manifest; an update needs a higher serial.
    pub serial: u64,
    /// Name of the runtime set, shown in Settings and used for folder names.
    pub set: String,
    /// Oldest Koma version that can run this set.
    pub min_app: String,
    pub profiles: Vec<Profile>,
    #[serde(default)]
    pub notices: Vec<Notice>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Os {
    Macos,
    Windows,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Accel {
    Mps,
    Cuda,
    Cpu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Feature {
    Upscale,
    Decensor,
    /// DiffusionCreamPy SDXL + ControlNet Union ProMax, separate from MOSS.
    DiffusionCream,
    /// Finding censored regions on a page with a published detector.
    Detect,
    /// Removing motion or defocus blur with published deblur weights.
    Deblur,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub name: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub artifact: Artifact,
    /// Folder inside the set, with `/` separators.
    pub dest: String,
    /// Leading folder inside the archive that is dropped while extracting.
    pub strip: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelFile {
    pub feature: Feature,
    pub artifact: Artifact,
    /// Path below the set's `models` folder, with `/` separators.
    pub dest: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decensor {
    pub dit: String,
    pub vae: String,
    pub weight_dtype: String,
    pub adapter: String,
    pub adapter_sha256: String,
    pub positive: String,
    pub positive_sha256: String,
    pub negative: String,
    pub negative_sha256: String,
    pub resolution: u32,
    pub steps: u32,
    pub cfg: f32,
    pub sampler: String,
    pub scheduler: String,
    pub shift: f32,
    pub uncond_skip: String,
    pub spectrum: bool,
    pub compile: bool,
    /// Memory the device needs (VRAM for CUDA, unified memory for MPS), in bytes.
    pub min_memory: u64,
}

impl Eq for Decensor {}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Upscale {
    /// Upscaler weights shipped inside Koma, by file name and SHA-256.
    pub x2: String,
    pub x2_sha256: String,
    pub x4: String,
    pub x4_sha256: String,
    pub tile: u32,
    pub overlap: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: String,
    pub os: Os,
    pub arch: String,
    pub accel: Accel,
    /// Oldest OS version (macOS) this profile's wheels load on.
    #[serde(default)]
    pub min_os: Option<String>,
    /// Oldest NVIDIA driver (Windows CUDA).
    #[serde(default)]
    pub min_driver: Option<String>,
    pub python: Artifact,
    pub wheels: Vec<Artifact>,
    pub sources: Vec<Source>,
    pub models: Vec<ModelFile>,
    #[serde(default)]
    pub decensor: Option<Decensor>,
    pub upscale: Upscale,
    /// Detectors this profile installs with [`Feature::Detect`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub detect: Vec<Detector>,
    /// Deblur models this profile installs with [`Feature::Deblur`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deblur: Vec<Deblurrer>,
}

/// A pinned censor detector: its stable id, the model file below `models/koma_detect`
/// (also listed in `models` under [`Feature::Detect`]) and that file's SHA-256, which is
/// also the revision results carry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Detector {
    pub id: String,
    pub file: String,
    pub sha256: String,
}

/// A pinned deblur model: one of [`super::DeblurModel`]'s ids, its safetensors file
/// below `models/koma_deblur` (also listed in `models` under [`Feature::Deblur`]) and
/// that file's SHA-256, the revision results carry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Deblurrer {
    pub id: String,
    pub file: String,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notice {
    pub component: String,
    pub license: String,
    pub origin: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    Signature,
    Malformed(String),
    Schema(u32),
    NotNewer { offered: u64, installed: u64 },
    NeedsApp(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Signature => f.write_str("signature: invalid"),
            Self::Malformed(why) => write!(f, "malformed manifest: {why}"),
            Self::Schema(found) => write!(f, "unknown manifest schema {found}"),
            Self::NotNewer { offered, installed } => {
                write!(f, "serial {offered} is not newer than {installed}")
            }
            Self::NeedsApp(version) => write!(f, "needs Koma {version}"),
        }
    }
}

fn key(public: &str) -> Result<VerifyingKey, Refusal> {
    let raw = decode64(public.trim()).ok_or(Refusal::Signature)?;
    let bytes: [u8; 32] = raw.try_into().map_err(|_| Refusal::Signature)?;
    VerifyingKey::from_bytes(&bytes).map_err(|_| Refusal::Signature)
}

/// Checks `signature` (base64) over the exact `bytes` with `public` (base64).
pub fn verify(bytes: &[u8], signature: &str, public: &str) -> Result<(), Refusal> {
    let raw = decode64(signature.trim()).ok_or(Refusal::Signature)?;
    let raw: [u8; 64] = raw.try_into().map_err(|_| Refusal::Signature)?;
    key(public)?
        .verify(bytes, &Signature::from_bytes(&raw))
        .map_err(|_| Refusal::Signature)
}

/// A manifest from signed bytes. `installed` is the serial of the active set, if any;
/// `app` is this Koma's version.
pub fn accept(
    bytes: &[u8],
    signature: &str,
    public: &str,
    installed: Option<u64>,
    app: &str,
) -> Result<Manifest, Refusal> {
    verify(bytes, signature, public)?;
    let manifest: Manifest =
        serde_json::from_slice(bytes).map_err(|e| Refusal::Malformed(e.to_string()))?;
    if manifest.schema != SCHEMA {
        return Err(Refusal::Schema(manifest.schema));
    }
    if let Some(installed) = installed
        && manifest.serial <= installed
    {
        return Err(Refusal::NotNewer {
            offered: manifest.serial,
            installed,
        });
    }
    // Numeric driver comparison loses the channel name and sorts beta.1 below alpha.4.
    let app = semver::Version::parse(app)
        .map_err(|_| Refusal::Malformed("invalid Koma version".into()))?;
    let minimum = semver::Version::parse(&manifest.min_app)
        .map_err(|_| Refusal::Malformed("invalid minimum Koma version".into()))?;
    if app.cmp_precedence(&minimum).is_lt() {
        return Err(Refusal::NeedsApp(manifest.min_app.clone()));
    }
    manifest.check().map_err(Refusal::Malformed)?;
    Ok(manifest)
}

/// The compiled-in manifest.
pub fn embedded() -> Manifest {
    accept(
        EMBEDDED.as_bytes(),
        EMBEDDED_SIGNATURE,
        PUBLIC_KEY,
        None,
        env!("CARGO_PKG_VERSION"),
    )
    .expect("the embedded runtime manifest is signed and valid")
}

impl Manifest {
    /// Structural rules every accepted manifest meets: safe relative paths, hex SHA-256,
    /// nonzero sizes, unique profile IDs and file names.
    pub fn check(&self) -> Result<(), String> {
        let mut ids = std::collections::HashSet::new();
        for profile in &self.profiles {
            if !ids.insert(&profile.id) || !plain(&profile.id) {
                return Err(format!("profile {} is repeated or badly named", profile.id));
            }
            let mut names = std::collections::HashSet::new();
            let artifacts = std::iter::once(&profile.python)
                .chain(&profile.wheels)
                .chain(profile.sources.iter().map(|s| &s.artifact))
                .chain(profile.model_files().map(|m| &m.artifact));
            for artifact in artifacts {
                if artifact.size == 0
                    || artifact.sha256.len() != 64
                    || !artifact
                        .sha256
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                    || !(artifact.url.starts_with("https://")
                        || artifact.url.starts_with("http://127.0.0.1:"))
                    || !plain(&artifact.name)
                {
                    return Err(format!("{} is incomplete", artifact.name));
                }
                if !names.insert((&artifact.name, &artifact.sha256)) {
                    return Err(format!("{} is listed twice", artifact.name));
                }
            }
            for dest in profile
                .sources
                .iter()
                .map(|s| &s.dest)
                .chain(profile.model_files().map(|m| &m.dest))
            {
                if !relative(dest) {
                    return Err(format!("{dest} leaves the runtime folder"));
                }
            }
            for detector in &profile.detect {
                if super::DetectModel::from_id(&detector.id).is_none() {
                    return Err(format!("detector {} is unknown", detector.id));
                }
                let dest = format!("{DETECT_FOLDER}/{}", detector.file);
                let listed = profile.models.iter().any(|m| {
                    m.feature == Feature::Detect
                        && m.dest == dest
                        && m.artifact.sha256 == detector.sha256
                });
                if !plain(&detector.id) || !plain(&detector.file) || !listed {
                    return Err(format!(
                        "detector {} has no matching model file",
                        detector.id
                    ));
                }
            }
            for deblurrer in &profile.deblur {
                if super::DeblurModel::from_id(&deblurrer.id).is_none() {
                    return Err(format!("deblur model {} is unknown", deblurrer.id));
                }
                let dest = format!("{DEBLUR_FOLDER}/{}", deblurrer.file);
                let listed = profile.models.iter().any(|m| {
                    m.feature == Feature::Deblur
                        && m.dest == dest
                        && m.artifact.sha256 == deblurrer.sha256
                });
                if !plain(&deblurrer.file) || !listed {
                    return Err(format!(
                        "deblur model {} has no matching model file",
                        deblurrer.id
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn profile(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }
}

// Application-pinned additions for existing signed runtime sets. No external workflows,
// Python plugins or unverified model paths are loaded from the user's filesystem.
pub(super) static CREAM_MODELS: std::sync::LazyLock<[ModelFile; 2]> = std::sync::LazyLock::new(
    || {
        [
    ModelFile {
        feature: Feature::DiffusionCream,
        dest: "checkpoints/animagine-xl-4.0-opt.safetensors".into(),
        artifact: Artifact {
            name: "animagine-xl-4.0-opt.safetensors".into(),
            url: "https://huggingface.co/cagliostrolab/animagine-xl-4.0/resolve/2b7c1b397761bf5bd3cc42e5b39ec99314a75a96/animagine-xl-4.0-opt.safetensors".into(),
            size: 6_938_350_040,
            sha256: "6327eca98bfb6538dd7a4edce22484a1bbc57a8cff6b11d075d40da1afb847ac".into(),
        },
    },
    ModelFile {
        feature: Feature::DiffusionCream,
        dest: "controlnet/controlnet-union-sdxl-1.0.safetensors".into(),
        artifact: Artifact {
            name: "controlnet-union-sdxl-1.0.safetensors".into(),
            url: "https://huggingface.co/xinsir/controlnet-union-sdxl-1.0/resolve/801a4a3fa3d4c936f4feea95b98607bc6726f80c/diffusion_pytorch_model_promax.safetensors".into(),
            size: 2_513_342_408,
            sha256: "9fae2e50cb431bfcbe05822b59ec2228df545ef27f711dea8949e9f4ed9f7cdc".into(),
        },
    },
]
    },
);

impl Profile {
    pub fn features(&self) -> Vec<Feature> {
        let mut features = vec![Feature::Upscale];
        if self.decensor.is_some() {
            features.push(Feature::Decensor);
            features.push(Feature::DiffusionCream);
        }
        if !self.detect.is_empty() {
            features.push(Feature::Detect);
        }
        if !self.deblur.is_empty() {
            features.push(Feature::Deblur);
        }
        features
    }

    pub(super) fn model_files(&self) -> impl Iterator<Item = &ModelFile> {
        self.models
            .iter()
            .chain(CREAM_MODELS.iter().filter(|_| self.decensor.is_some()))
    }

    /// Model files a feature set needs.
    pub fn models_for<'a>(
        &'a self,
        features: &'a [Feature],
    ) -> impl Iterator<Item = &'a ModelFile> {
        self.model_files().filter(|m| features.contains(&m.feature))
    }

    /// Everything a fresh install of the base runtime downloads.
    pub fn base(&self) -> impl Iterator<Item = &Artifact> {
        std::iter::once(&self.python)
            .chain(&self.wheels)
            .chain(self.sources.iter().map(|s| &s.artifact))
    }
}

fn plain(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+' | b'%'))
}

/// A relative path of plain components, `/`-separated.
pub fn relative(path: &str) -> bool {
    !path.is_empty() && path.split('/').all(plain)
}

/// Orders versions like `0.4.0-alpha.5`: numbers first, a release after its prereleases.
pub fn version_key(version: &str) -> (Vec<u64>, bool, Vec<u64>) {
    let (main, pre) = match version.split_once('-') {
        Some((main, pre)) => (main, Some(pre)),
        None => (version, None),
    };
    let numbers = |s: &str| {
        s.split('.')
            .map(|part| {
                part.trim_start_matches(|c: char| !c.is_ascii_digit())
                    .parse()
                    .unwrap_or(0)
            })
            .collect::<Vec<u64>>()
    };
    (
        numbers(main),
        pre.is_none(),
        pre.map(numbers).unwrap_or_default(),
    )
}

pub fn decode64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut buffer = 0u32;
    let mut bits = 0;
    for byte in text.bytes().filter(|b| !b.is_ascii_whitespace()) {
        if byte == b'=' {
            break;
        }
        let value = u32::from(match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        });
        buffer = (buffer << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Some(out)
}
