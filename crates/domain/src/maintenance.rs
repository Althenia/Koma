use semver::{BuildMetadata, Version};
use serde::{Deserialize, Serialize};
use serde_json::Value;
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseFile {
    pub id: u64,
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    Heading(String),
    Point(String),
    Text(String),
}

const NOTES: usize = 60;
const NOTE_LENGTH: usize = 400;

impl Note {
    fn read(line: &str) -> Option<Self> {
        let line = line.trim();
        let heading = line.trim_start_matches('#');
        let level = line.len() - heading.len();
        if level == 1 || line.is_empty() {
            return None;
        }
        if level > 1 {
            return Some(Self::Heading(plain(heading)));
        }
        let point = line.strip_prefix("- ").or_else(|| line.strip_prefix("* "));
        Some(point.map_or_else(
            || Self::Text(plain(line)),
            |point| Self::Point(plain(point)),
        ))
    }
}

fn plain(line: &str) -> String {
    let mut text = line.trim().replace("**", "").replace('`', "");
    while let Some(middle) = text.find("](") {
        let Some(start) = text[..middle].rfind('[') else {
            break;
        };
        let Some(end) = text[middle..].find(')') else {
            break;
        };
        let label = text[start + 1..middle].to_owned();
        text.replace_range(start..=middle + end, &label);
    }
    text.chars().take(NOTE_LENGTH).collect()
}

#[derive(Deserialize)]
struct Asset {
    id: u64,
    name: String,
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

impl Asset {
    fn checked(self) -> Option<ReleaseFile> {
        let sha256 = self.digest?.strip_prefix("sha256:")?.to_ascii_lowercase();
        let whole = sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit());
        (whole && self.size > 0).then_some(ReleaseFile {
            id: self.id,
            name: self.name,
            size: self.size,
            sha256,
        })
    }
}

#[derive(Deserialize)]
struct Listed {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<Asset>,
}

impl Listed {
    fn offered(&self, installed: &Version) -> Option<Version> {
        let tag = &self.tag_name;
        if self.draft || tag.len() > 64 {
            return None;
        }
        let mut version = Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()?;
        version.build = BuildMetadata::EMPTY;
        let early = self.prerelease || !version.pre.is_empty();
        let wanted = !early || !installed.pre.is_empty();
        (wanted && version.cmp_precedence(installed).is_gt()).then_some(version)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub notes: Vec<Note>,
    pub file: ReleaseFile,
}

impl Release {
    pub fn newest(
        installed: &str,
        list: &[u8],
        file_name: impl Fn(&str) -> String,
    ) -> Result<Option<Self>, &'static str> {
        const UNKNOWN: &str = "GitHub returned an unrecognized release list.";
        let installed = Version::parse(installed).map_err(|_| UNKNOWN)?;
        let list: Vec<Value> = serde_json::from_slice(list).map_err(|_| UNKNOWN)?;
        let newest = list
            .into_iter()
            .filter_map(|item| {
                let mut listed: Listed = serde_json::from_value(item).ok()?;
                let version = listed.offered(&installed)?;
                let name = file_name(&version.to_string());
                let at = listed.assets.iter().position(|a| a.name == name)?;
                let file = listed.assets.swap_remove(at).checked()?;
                Some((version, listed.body.unwrap_or_default(), file))
            })
            .max_by(|(a, ..), (b, ..)| a.cmp_precedence(b));
        Ok(newest.map(|(version, body, file)| Self {
            version: version.to_string(),
            notes: body.lines().filter_map(Note::read).take(NOTES).collect(),
            file,
        }))
    }

    pub fn newer_than(&self, installed: &str) -> bool {
        let (Ok(new), Ok(old)) = (Version::parse(&self.version), Version::parse(installed)) else {
            return false;
        };
        new.cmp_precedence(&old).is_gt()
    }
}
