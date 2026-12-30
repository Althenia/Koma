//! The name of a restoration result: everything that changes its pixels and nothing else.

use crate::mask::hex;
use crate::{Mask, Op, Recipe};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// SHA-256 of bytes as lowercase hex.
pub fn digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// Which page of which book, independent of how it is stored.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PageId {
    /// The library entry's URL.
    pub book: String,
    /// Zero-based position in reading order.
    pub index: u32,
    /// File or archive entry name the page came from.
    pub entry: String,
}

impl PageId {
    pub fn new(book: impl Into<String>, index: u32, entry: impl Into<String>) -> Self {
        Self {
            book: book.into(),
            index,
            entry: entry.into(),
        }
    }
}

/// Model and runtime revisions that produced a result. Only revisions of enabled steps enter a key.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revisions {
    /// Pinned model set per step, such as the adapter and base hashes for reconstruction.
    pub models: BTreeMap<Op, String>,
    /// Runtime build or manifest version.
    pub runtime: String,
}

impl Revisions {
    /// This crate's own algorithm revision, used for steps that run in plain Rust.
    pub const CORE: &'static str = concat!("koma-restore/", env!("CARGO_PKG_VERSION"), "/1");
}

/// Everything that determines a result. Two equal keys always mean the same pixels.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct VariantKey {
    /// SHA-256 of the original page bytes.
    pub source: String,
    pub page: PageId,
    /// Digest of the accepted mask when reconstruction runs, otherwise empty.
    pub mask: String,
    /// Settings of each enabled step in run order.
    pub settings: Vec<(Op, String)>,
    pub seed: u64,
    /// Revisions of the enabled steps in run order.
    pub models: Vec<(Op, String)>,
    pub runtime: String,
}

impl VariantKey {
    pub fn new(
        source: &str,
        page: &PageId,
        recipe: &Recipe,
        mask: Option<&Mask>,
        revisions: &Revisions,
    ) -> Self {
        let ops = recipe.ops();
        let reconstructs = ops.contains(&Op::Reconstruct);
        let models = ops
            .iter()
            .map(|op| {
                let rev = revisions
                    .models
                    .get(op)
                    .cloned()
                    .unwrap_or_else(|| Revisions::CORE.to_string());
                (*op, rev)
            })
            .collect();
        let needs_runtime = ops.iter().any(|op| op.needs_model());
        Self {
            source: source.to_string(),
            page: page.clone(),
            mask: match (reconstructs, mask) {
                (true, Some(m)) => m.digest(),
                (true, None) => "detected".into(),
                _ => String::new(),
            },
            settings: recipe.ordered_settings(),
            seed: if reconstructs { recipe.seed() } else { 0 },
            models,
            runtime: if needs_runtime {
                revisions.runtime.clone()
            } else {
                String::new()
            },
        }
    }

    /// Stable 64-character identifier, also the result's file name.
    pub fn id(&self) -> String {
        digest(&serde_json::to_vec(self).expect("keys serialize"))
    }
}
