use regex::Regex;
use std::{
    io::{self, Write},
    path::Path,
    process::{Command, Stdio},
    sync::LazyLock,
};

pub struct Destination(String);

impl Destination {
    pub fn new(address: &str) -> Option<Self> {
        static APPROVED: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"\Ahttps://(?:e-hentai\.org/(?:uconfig|home)\.php|exhentai\.org/uconfig\.php|nhentai\.net/g/[1-9][0-9]{0,19}/|(?:(?:alt|www)\.)?hentaiverse\.org/(?:\?s=Battle&(?:ss=ba&)?encounter=[a-zA-Z0-9_-]{1,256})?)\z").expect("fixed provider destinations")
        });
        APPROVED.is_match(address).then(|| Self(address.into()))
    }
    pub fn command(&self, helper: impl AsRef<Path>, dark: bool) -> Command {
        let mut command = Command::new(helper.as_ref());
        command
            .args(["view", "isolated", if dark { "dark" } else { "light" }])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        command
    }
    pub fn write(&self, pipe: &mut impl Write) -> io::Result<()> {
        writeln!(pipe, "{}", self.0)
    }
}

pub fn outcome(code: Option<i32>) -> Result<(), &'static str> {
    match code {
        Some(0 | 1) => Ok(()),
        #[cfg(target_os = "macos")]
        Some(2) => Err("Private WebKit provider view is unavailable. Reopen Koma and try again."),
        #[cfg(not(target_os = "macos"))]
        Some(2) => Err("Install or update Microsoft Edge WebView2 Runtime to open provider pages."),
        _ => Err("Cannot open the private provider window. Repair Koma and try again."),
    }
}
