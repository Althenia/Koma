//! Why something in the image runtime didn't happen, as data.
//!
//! The interface turns a [`Fault`] into text in the reader's language; nothing here is
//! shown to people. [`Issue`] pairs the fault with an English diagnostic for logs.

/// A reason the person can act on or be told about. Byte counts are bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// A download server couldn't be reached, or the connection broke off. Downloaded
    /// parts are kept and continue on the next try.
    Offline,
    /// The runtime folder's volume lacks space.
    NoRoom { needed: u64, free: u64 },
    /// A file never matched its published checksum, so it wasn't used. `component` is
    /// the file's name in the manifest.
    Damaged { component: String },
    /// Koma couldn't write its runtime folder or the result file.
    Disk,
    /// No runtime is built for this operating system and processor.
    Unsupported,
    /// The operating system is older than the runtime needs (macOS).
    OsTooOld { needed: String },
    /// No NVIDIA graphics card was found; only upscaling runs, on the processor.
    NoGpu,
    /// The NVIDIA driver is older than the runtime needs; only upscaling runs until it
    /// is updated.
    Driver { found: String, needed: String },
    /// The graphics card is too old for the runtime (compute capability below 7.5).
    GpuTooOld { name: String },
    /// The graphics device didn't compute correctly in Koma's test.
    DeviceTest,
    /// Reconstruction would run on the processor, which takes hours, so it's off.
    ProcessorOnly,
    /// The device has less memory than reconstruction needs.
    GraphicsMemory { available: u64, needed: u64 },
    /// The runtime isn't installed (it was removed while a job waited).
    NotInstalled,
    /// Setup or the job was stopped.
    Stopped,
    /// The runtime process couldn't be started.
    StartFailed,
    /// The runtime keeps stopping, or stopped twice during one job.
    WorkerStopped,
    /// The device ran out of memory even after releasing models.
    OutOfMemory,
    /// A new runtime set failed Koma's test before use; the installed one stays.
    SmokeFailed,
    /// The page to process couldn't be read.
    UnreadableInput,
    /// The page to process isn't a PNG.
    NotPng,
    /// The runtime finished without writing an image.
    NoOutput,
    /// The graph failed inside the runtime for another reason.
    Runtime,
    /// A published runtime update wasn't signed by Koma's key or can't be read.
    UpdateRefused,
    /// A published runtime update needs a newer Koma.
    NeedsApp { version: String },
    /// The runtime list has nothing for this computer.
    NoProfile,
    /// Unpacking the runtime failed locally.
    Install,
}

/// A fault plus what happened, for logs and bug reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    pub fault: Fault,
    pub detail: String,
}

impl Issue {
    pub fn new(fault: Fault, detail: impl Into<String>) -> Self {
        Self {
            fault,
            detail: detail.into(),
        }
    }
}

impl From<Fault> for Issue {
    fn from(fault: Fault) -> Self {
        Self {
            fault,
            detail: String::new(),
        }
    }
}

impl std::fmt::Display for Issue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.detail.is_empty() {
            write!(f, "{:?}", self.fault)
        } else {
            write!(f, "{:?}: {}", self.fault, self.detail)
        }
    }
}

/// The outcome of the last update check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Update {
    Installed {
        set: String,
    },
    UpToDate,
    /// Koma went back to the set used before the last update.
    RolledBack,
    Failed(Issue),
}
