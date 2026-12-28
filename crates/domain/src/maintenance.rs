use semver::Version;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
    time::Duration,
};
use time::{
    OffsetDateTime, UtcDateTime, UtcOffset, format_description::well_known::Rfc3339,
    macros::format_description,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub automatic: bool,
    pub utc: bool,
    pub frames: FrameLimit,
    pub gallery_limit: Option<usize>,
    pub logging: Level,
}

impl Preferences {
    pub fn animate_gallery(self, motion: bool, count: usize) -> bool {
        motion && self.gallery_limit.is_none_or(|limit| count <= limit)
    }

    pub fn provider_time(self, value: &str) -> String {
        let format = |raw: &str| {
            let date = raw.strip_suffix(" UTC").unwrap_or(raw);
            let gallery =
                format_description!("[year]-[month]-[day] [hour]:[minute][optional [:[second]]]");
            let comment =
                format_description!("[day padding:none] [month repr:long] [year], [hour]:[minute]");
            let stamp = UtcDateTime::parse(date, gallery)
                .or_else(|_| UtcDateTime::parse(date, comment))
                .or_else(|_| UtcDateTime::parse(date, &Rfc3339))
                .map(|date| date.unix_timestamp())
                .ok()
                .or_else(|| {
                    httpdate::parse_http_date(raw)
                        .ok()?
                        .duration_since(std::time::UNIX_EPOCH)
                        .ok()
                        .map(|d| d.as_secs() as i64)
                });
            stamp.map_or_else(|| raw.to_string(), |at| self.timestamp(at))
        };
        let (posted, edited) = value
            .split_once(" · Edited ")
            .map_or((value, None), |(a, b)| (a, Some(b)));
        let mut text = if let Some(posted) = posted.strip_prefix("Posted on ") {
            format!("Posted on {}", format(posted))
        } else {
            format(posted)
        };
        if let Some(edited) = edited {
            text.push_str(" · Edited ");
            text.push_str(&format(edited));
        }
        text
    }

    pub fn timestamp(self, seconds: i64) -> String {
        let Ok(utc) = OffsetDateTime::from_unix_timestamp(seconds) else {
            return "Unknown time".into();
        };
        let local = (!self.utc)
            .then(|| UtcOffset::local_offset_at(utc).ok())
            .flatten()
            .and_then(|offset| utc.checked_to_offset(offset));
        let stamp = local.unwrap_or(utc);
        let zone = if local.is_some() { "local" } else { "UTC" };
        format!(
            "{} {:02}:{:02}:{:02} {zone}",
            stamp.date(),
            stamp.hour(),
            stamp.minute(),
            stamp.second()
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrameLimit {
    #[default]
    Display,
    Fps30,
    Fps60,
    Fps120,
}

impl FrameLimit {
    pub fn fps(self) -> Option<u32> {
        match self {
            Self::Display => None,
            Self::Fps30 => Some(30),
            Self::Fps60 => Some(60),
            Self::Fps120 => Some(120),
        }
    }
    pub fn supported(self, hz: Option<u32>) -> bool {
        self.fps().is_none_or(|fps| hz.is_some_and(|hz| hz >= fps))
    }
    pub fn interval(self) -> Option<Duration> {
        self.fps()
            .map(|fps| Duration::from_secs_f64(1. / f64::from(fps)))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Level {
    #[default]
    Off,
    Errors,
    Detailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Notice {
    Started,
    SaveFailed,
    Checked,
    CheckFailed,
    LoggingEnabled,
}

impl Notice {
    pub fn label(self) -> &'static str {
        match self {
            Self::Started => "Koma started",
            Self::SaveFailed => "Library save failed",
            Self::Checked => "Version check completed",
            Self::CheckFailed => "Version check failed",
            Self::LoggingEnabled => "Detailed logging enabled",
        }
    }
}

const LOG: &str = "diagnostics.json";
const ENTRIES: usize = 128;

#[derive(Default, Debug)]
pub struct Journal {
    pub entries: Vec<(i64, Notice)>,
    pub bytes: u64,
}

impl Journal {
    pub fn load(root: &Path) -> io::Result<Self> {
        let path = root.join(LOG);
        let metadata = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        if !metadata.is_file() || metadata.len() > 16384 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut data = Vec::new();
        fs::File::open(path)?.take(16385).read_to_end(&mut data)?;
        let entries: Vec<(i64, Notice)> =
            serde_json::from_slice(&data).map_err(|_| io::ErrorKind::InvalidData)?;
        if entries.len() > ENTRIES {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Self {
            entries,
            bytes: data.len() as u64,
        })
    }
    pub fn record(root: &Path, level: Level, event: Notice, seconds: i64) -> io::Result<Self> {
        let mut snapshot = Self::load(root)?;
        if level == Level::Off
            || (level == Level::Errors
                && !matches!(event, Notice::SaveFailed | Notice::CheckFailed))
        {
            return Ok(snapshot);
        }
        if snapshot.entries.len() == ENTRIES {
            snapshot.entries.remove(0);
        }
        snapshot.entries.push((seconds, event));
        let data = serde_json::to_vec(&snapshot.entries)?;
        fs::create_dir_all(root)?;
        let mut tmp = tempfile::NamedTempFile::new_in(root)?;
        tmp.write_all(&data)?;
        tmp.persist(root.join(LOG))?;
        snapshot.bytes = data.len() as u64;
        Ok(snapshot)
    }
    pub fn clear(root: &Path) -> io::Result<Self> {
        match fs::remove_file(root.join(LOG)) {
            Ok(()) => Ok(Self::default()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }
}

pub struct Release {
    pub version: String,
    pub newer: bool,
}

impl Release {
    pub fn compare(installed: &str, metadata: &[u8]) -> Option<Self> {
        #[derive(Deserialize)]
        struct Latest<'a> {
            tag_name: &'a str,
            draft: bool,
            prerelease: bool,
        }
        let latest: Latest<'_> = serde_json::from_slice(metadata).ok()?;
        if latest.draft || latest.prerelease || latest.tag_name.len() > 64 {
            return None;
        }
        let version =
            Version::parse(latest.tag_name.strip_prefix('v').unwrap_or(latest.tag_name)).ok()?;
        if !version.pre.is_empty() {
            return None;
        }
        let newer = version
            .cmp_precedence(&Version::parse(installed).ok()?)
            .is_gt();
        Some(Self {
            version: version.to_string(),
            newer,
        })
    }
}
