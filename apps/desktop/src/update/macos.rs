use super::{DAMAGED, NO_ACCESS, NOT_SAVED, Outcome, STAGE, WRONG_VERSION};
use std::{
    ffi::{CString, OsStr, OsString},
    fs,
    io::{self, ErrorKind},
    os::unix::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

const IDENTIFIER: &str = "com.althenia.koma";
const PROGRAM: &str = "Contents/MacOS/Koma";
const BUNDLE: &str = "Koma.app";
const NOT_AN_APP: &str = "This copy of Koma isn't an installed app, so it can't replace itself.";
const DISK_IMAGE: &str =
    "Koma runs from its disk image. Copy it to Applications, open that copy and update there.";

pub(super) fn file_name(_program: &Path, _version: &str) -> String {
    "Koma-macos-arm64.zip".into()
}

fn c_path(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)
}

fn tool(program: &str) -> Command {
    let mut command = Command::new(program);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

fn succeeds(command: &mut Command) -> bool {
    command.status().is_ok_and(|status| status.success())
}

fn property(app: &Path, key: &str) -> Option<String> {
    let output = tool("/usr/bin/plutil")
        .args(["-extract", key, "raw", "-o", "-"])
        .arg(app.join("Contents/Info.plist"))
        .stdout(Stdio::piped())
        .output()
        .ok()?;
    let value = String::from_utf8(output.stdout).ok()?;
    output.status.success().then(|| value.trim_end().to_owned())
}

pub struct Installed {
    app: PathBuf,
}

impl Installed {
    pub fn at(program: &Path) -> Outcome<Self> {
        let program = fs::canonicalize(program).map_err(|_| NOT_AN_APP)?;
        program
            .ends_with(PROGRAM)
            .then(|| program.ancestors().nth(3))
            .flatten()
            .filter(|app| app.extension() == Some(OsStr::new("app")))
            .map(|app| Self {
                app: app.to_owned(),
            })
            .ok_or(NOT_AN_APP)
    }

    pub fn program(&self) -> PathBuf {
        self.app.join(PROGRAM)
    }

    fn folder(&self) -> &Path {
        self.app.parent().unwrap_or(&self.app)
    }

    pub(super) fn stage(&self) -> PathBuf {
        self.folder().join(STAGE)
    }

    pub(super) fn check_access(&self) -> Outcome<()> {
        match tempfile::tempdir_in(self.folder()) {
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::ReadOnlyFilesystem => return Err(DISK_IMAGE),
            Err(_) => return Err(NO_ACCESS),
        }
        let app = c_path(&self.app).map_err(|_| NO_ACCESS)?;
        if unsafe { libc::access(app.as_ptr(), libc::W_OK) } != 0 {
            return Err(NO_ACCESS);
        }
        Ok(())
    }

    pub(super) fn unpack(&self, file: &Path, version: &str) -> Outcome<()> {
        let stage = self.stage();
        if !succeeds(
            tool("/usr/bin/ditto")
                .args(["-x", "-k"])
                .arg(file)
                .arg(&stage),
        ) {
            return Err(NOT_SAVED);
        }
        let app = stage.join(BUNDLE);
        let intact = fs::symlink_metadata(&app).is_ok_and(|found| found.is_dir())
            && succeeds(
                tool("/usr/bin/codesign")
                    .args(["--verify", "--deep", "--strict", "-R"])
                    .arg(format!("=identifier \"{IDENTIFIER}\""))
                    .arg(&app),
            )
            && property(&app, "CFBundleIdentifier").as_deref() == Some(IDENTIFIER);
        if !intact {
            return Err(DAMAGED);
        }
        if property(&app, "KomaVersion").as_deref() != Some(version) {
            return Err(WRONG_VERSION);
        }
        Ok(())
    }

    fn swap(&self) -> io::Result<()> {
        let old = c_path(&self.app)?;
        let new = c_path(&self.stage().join(BUNDLE))?;
        if unsafe { libc::renamex_np(old.as_ptr(), new.as_ptr(), libc::RENAME_SWAP) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    pub(super) fn replace(&self) -> io::Result<()> {
        self.swap()
    }

    pub(super) fn restore(&self) -> io::Result<()> {
        self.swap()
    }

    pub(super) fn helper(&self, program: &Path) -> io::Result<PathBuf> {
        Ok(program.to_owned())
    }
}

pub(super) fn detach(command: &mut Command) {
    command.process_group(0);
}

pub(super) fn start(installed: &Installed, arguments: &[OsString]) -> io::Result<Child> {
    tool("/usr/bin/open")
        .args(["-W", "-n"])
        .arg(&installed.app)
        .arg("--args")
        .args(arguments)
        .spawn()
}

pub(super) fn leave(mut opener: Child) {
    let _ = opener.kill();
    let _ = opener.wait();
}
