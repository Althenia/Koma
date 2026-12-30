use std::fmt;
use std::path::PathBuf;

/// Everything that can go wrong in this crate, typed so callers can choose a remedy.
#[derive(Debug)]
pub enum Error {
    /// Reading or writing a file failed.
    Io(std::io::Error),
    /// Bytes did not decode to a usable picture.
    Image(String),
    /// A caller passed a value outside its allowed range.
    Invalid(String),
    /// A job was asked to move to a state it cannot reach from where it is.
    Transition {
        job: u64,
        from: &'static str,
        to: &'static str,
    },
    /// A result arrived for a run that is no longer current.
    Stale { job: u64 },
    /// Stored data failed its own checks.
    Corrupt(String),
    /// The named item does not exist.
    NotFound(String),
    /// The destination already exists and is never overwritten.
    Exists(PathBuf),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{e}"),
            Self::Image(e) => write!(f, "picture could not be read: {e}"),
            Self::Invalid(e) => write!(f, "{e}"),
            Self::Transition { job, from, to } => {
                write!(f, "job {job} cannot go from {from} to {to}")
            }
            Self::Stale { job } => write!(f, "job {job} has a newer run"),
            Self::Corrupt(e) => write!(f, "stored data is damaged: {e}"),
            Self::NotFound(e) => write!(f, "{e} was not found"),
            Self::Exists(p) => write!(f, "{} already exists", p.display()),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<image::ImageError> for Error {
    fn from(e: image::ImageError) -> Self {
        Self::Image(e.to_string())
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Self::Corrupt(e.to_string())
    }
}

impl From<zip::result::ZipError> for Error {
    fn from(e: zip::result::ZipError) -> Self {
        Self::Corrupt(e.to_string())
    }
}

impl From<tempfile::PersistError> for Error {
    fn from(e: tempfile::PersistError) -> Self {
        Self::Io(e.error)
    }
}
