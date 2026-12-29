use std::{ffi::OsString, io, io::ErrorKind};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
pub use macos::{Primary, launch};
#[cfg(windows)]
pub use windows::{Primary, launch};

pub(crate) const LIMIT: usize = 2048;
pub(crate) const TIMEOUT: u32 = 5000;
pub(crate) const ACTIVATE: u8 = 1;
pub(crate) const OPEN: u8 = 2;
pub(crate) const ACCEPTED: u8 = 3;

const SCHEME: &str = "koma-gallery://";

pub(crate) fn invalid() -> io::Error {
    ErrorKind::InvalidInput.into()
}

pub(crate) fn gallery(raw: &str) -> io::Result<String> {
    if raw.is_empty() || raw.len() > LIMIT || raw.chars().any(char::is_control) {
        return Err(invalid());
    }
    koma_provider::gallery_link(raw).map_err(|_| invalid())
}

fn shared(raw: &str) -> io::Result<String> {
    let address = raw.strip_prefix(SCHEME).ok_or_else(invalid)?;
    if address.len() > LIMIT
        || address
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '?' | '#' | '"' | '\\' | '@' | '%'))
    {
        return Err(invalid());
    }
    let url = format!("https://{address}");
    let opened = gallery(&url)?;
    let asked = url.replacen("https://e-hentai.org/", "https://exhentai.org/", 1);
    if opened != asked {
        return Err(invalid());
    }
    Ok(opened)
}

pub fn open_address(raw: &str) -> io::Result<String> {
    let raw = raw.trim();
    if raw.starts_with(SCHEME) {
        shared(raw)
    } else {
        gallery(raw)
    }
}

pub fn share_address(url: &str) -> io::Result<String> {
    let url = gallery(url)?;
    let address = url.strip_prefix("https://").ok_or_else(invalid)?;
    let encoded = format!("{SCHEME}{address}");
    shared(&encoded)?;
    Ok(encoded)
}

pub fn filter_platform_args(
    args: impl IntoIterator<Item = OsString>,
) -> impl Iterator<Item = OsString> {
    args.into_iter().filter(|arg| {
        !(cfg!(target_os = "macos") && arg.to_str().is_some_and(|s| s.starts_with("-psn_")))
    })
}

pub(crate) fn parse(args: impl IntoIterator<Item = OsString>) -> io::Result<Option<String>> {
    let mut args = args.into_iter();
    let Some(arg) = args.next() else {
        return Ok(None);
    };
    let arg = arg.to_str().ok_or_else(invalid)?;
    let link = if arg == "--open-shared" {
        let value = args.next().ok_or_else(invalid)?;
        shared(value.to_str().ok_or_else(invalid)?)?
    } else if matches!(arg, "-g" | "--gallery") {
        let value = args.next().ok_or_else(invalid)?;
        gallery(value.to_str().ok_or_else(invalid)?)?
    } else {
        gallery(arg.strip_prefix("--gallery=").ok_or_else(invalid)?)?
    };
    if args.next().is_some() {
        return Err(invalid());
    }
    Ok(Some(link))
}
