//! Local page restoration for Koma.
//!
//! This crate holds everything about restoration that is plain Rust: the
//! [`Recipe`] a person chooses, mosaic [`detect`]ion, [`Mask`]s and their
//! edits, the [`composite`] contract around a generative model, real
//! [`deblur`] by deconvolution, tiled blending for [`tile`]d upscaling, the
//! [`VariantKey`] that names a result, the persisted per-page [`Queue`] of
//! jobs, the on-disk [`Store`] of variants and [`export`] of chosen pages.
//!
//! Model inference (MOSS-I2I reconstruction and super-resolution) runs in the
//! desktop runtime; it hands this crate pixels and gets pixels back.

pub mod baseline;
pub mod composite;
pub mod deblur;
pub mod detect;
mod error;
pub mod export;
mod fft;
mod geometry;
pub mod job;
pub mod key;
pub mod mask;
pub mod metrics;
mod patch;
mod raster;
pub mod recipe;
pub mod store;
pub mod synth;
pub mod tile;

pub use composite::{ContextPlan, ModelSize};
pub use deblur::{Blur, DeblurReport};
pub use detect::{Detection, Detector};
pub use error::{Error, Result};
pub use export::{ExportItem, ExportReport, ExportTarget};
pub use geometry::Rect;
pub use job::{Job, JobId, JobState, Priority, Queue};
pub use key::{PageId, Revisions, VariantKey, digest};
pub use mask::{Mask, MaskEdit, PageMasks, Region, Review, Shape};
pub use raster::{Layout, Plane, Raster};
pub use recipe::{
    Context, DeblurSettings, Defaults, DetectSettings, Op, Preset, Recipe, ReconstructSettings,
    Scale, Scope, UpscaleSettings,
};
pub use store::{Entry, Kind, Reclaim, Store, Usage};
