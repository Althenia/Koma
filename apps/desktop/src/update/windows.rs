use super::{DAMAGED, NO_ACCESS, NOT_SAVED, Outcome, STAGE, WRONG_VERSION, unsaved};
use std::{
    ffi::{OsStr, OsString},
    fs, io,
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr::null_mut,
    thread,
    time::Duration,
};
use windows_sys::Win32::{
    Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
    System::Threading::CREATE_NO_WINDOW,
};

const PROGRAM: &str = "Koma.exe";
const SETUP: &str = "setup.exe";
const NOT_INSTALLED: &str = "This copy of Koma isn't complete, so it can't replace itself.";

fn set_up(folder: &Path) -> bool {
    folder.join("unins000.exe").is_file()
}

pub(super) fn file_name(program: &Path, version: &str) -> String {
    if program.parent().is_some_and(set_up) {
        format!("Koma-Setup-{version}-x64.exe")
    } else {
        "Koma-x64.zip".into()
    }
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

fn version_value(data: &[u8], name: &str) -> Option<(*const u16, usize)> {
    let name = wide(OsStr::new(name));
    let mut value = null_mut();
    let mut length = 0;
    let found =
        unsafe { VerQueryValueW(data.as_ptr().cast(), name.as_ptr(), &mut value, &mut length) };
    (found != 0 && !value.is_null() && length > 0)
        .then_some((value.cast_const().cast(), length as usize))
}

fn product(program: &Path) -> Option<(String, String)> {
    let path = wide(program.as_os_str());
    let size = unsafe { GetFileVersionInfoSizeW(path.as_ptr(), null_mut()) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    if unsafe { GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr().cast()) } == 0 {
        return None;
    }
    let (languages, bytes) = version_value(&data, "\\VarFileInfo\\Translation")?;
    if bytes < 4 {
        return None;
    }
    let (language, codepage) = unsafe {
        (
            languages.read_unaligned(),
            languages.add(1).read_unaligned(),
        )
    };
    let text = |key: &str| {
        let name = format!("\\StringFileInfo\\{language:04x}{codepage:04x}\\{key}");
        let (start, length) = version_value(&data, &name)?;
        let letters: Vec<u16> = (0..length)
            .map(|at| unsafe { start.add(at).read_unaligned() })
            .take_while(|letter| *letter != 0)
            .collect();
        Some(String::from_utf16(&letters).ok()?.trim_end().to_owned())
    };
    Some((text("ProductName")?, text("ProductVersion")?))
}

fn check(program: &Path, version: &str) -> Outcome<()> {
    let (name, found) = product(program).ok_or(DAMAGED)?;
    if name != "Koma" {
        return Err(DAMAGED);
    }
    if found != version {
        return Err(WRONG_VERSION);
    }
    Ok(())
}

fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let mut tries = 50;
    loop {
        match fs::rename(from, to) {
            Err(_) if tries > 0 && from.exists() => {
                tries -= 1;
                thread::sleep(Duration::from_millis(200));
            }
            result => return result,
        }
    }
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

pub struct Installed {
    folder: PathBuf,
}

impl Installed {
    pub fn at(program: &Path) -> Outcome<Self> {
        let named = program
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case(PROGRAM));
        match program.parent() {
            Some(folder) if named && program.is_file() => Ok(Self {
                folder: folder.to_owned(),
            }),
            _ => Err(NOT_INSTALLED),
        }
    }

    pub fn program(&self) -> PathBuf {
        self.folder.join(PROGRAM)
    }

    pub(super) fn stage(&self) -> PathBuf {
        self.folder.join(STAGE)
    }

    pub(super) fn check_access(&self) -> Outcome<()> {
        tempfile::tempdir_in(&self.folder)
            .map(drop)
            .map_err(|_| NO_ACCESS)
    }

    pub(super) fn unpack(&self, file: &Path, version: &str) -> Outcome<()> {
        let stage = self.stage();
        if set_up(&self.folder) {
            let setup = stage.join(SETUP);
            fs::copy(file, &setup).map_err(unsaved)?;
            return check(&setup, version);
        }
        let new = stage.join("new");
        fs::create_dir(&new).map_err(unsaved)?;
        let root = std::env::var_os("SystemRoot").ok_or(NOT_SAVED)?;
        let unpacked = Command::new(Path::new(&root).join("System32").join("tar.exe"))
            .arg("-xf")
            .arg(file)
            .arg("-C")
            .arg(&new)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .is_ok_and(|status| status.success());
        if !unpacked {
            return Err(NOT_SAVED);
        }
        check(&new.join(PROGRAM), version)
    }

    fn run_setup(&self, old: &Path) -> io::Result<()> {
        for entry in fs::read_dir(&self.folder)? {
            let entry = entry?;
            if entry.file_name() == STAGE {
                continue;
            }
            let target = old.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                copy_tree(&entry.path(), &target)?;
            } else {
                fs::copy(entry.path(), target)?;
            }
        }
        let everyone = std::env::var_os("ProgramFiles")
            .is_some_and(|programs| self.folder.starts_with(programs));
        let mut place = OsString::from("/DIR=");
        place.push(&self.folder);
        let status = Command::new(self.stage().join(SETUP))
            .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
            .arg(if everyone {
                "/ALLUSERS"
            } else {
                "/CURRENTUSER"
            })
            .arg(place)
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other("setup"))
        }
    }

    fn move_in(&self, old: &Path) -> io::Result<()> {
        let stage = self.stage();
        let added = stage.join("added");
        fs::create_dir_all(&added)?;
        for entry in fs::read_dir(stage.join("new"))? {
            let entry = entry?;
            let place = self.folder.join(entry.file_name());
            if place.exists() {
                rename(&place, &old.join(entry.file_name()))?;
            } else {
                fs::write(added.join(entry.file_name()), [])?;
            }
            rename(&entry.path(), &place)?;
        }
        Ok(())
    }

    pub(super) fn replace(&self) -> io::Result<()> {
        let old = self.stage().join("old");
        fs::create_dir_all(&old)?;
        let result = if set_up(&self.folder) {
            self.run_setup(&old)
        } else {
            self.move_in(&old)
        };
        if result.is_err() {
            self.restore()?;
        }
        result
    }

    pub(super) fn restore(&self) -> io::Result<()> {
        let stage = self.stage();
        let refused = stage.join("refused");
        fs::create_dir_all(&refused)?;
        for (kept, back) in [("added", false), ("old", true)] {
            let kept = stage.join(kept);
            if !kept.is_dir() {
                continue;
            }
            for entry in fs::read_dir(kept)? {
                let entry = entry?;
                let place = self.folder.join(entry.file_name());
                if place.exists() {
                    rename(&place, &refused.join(entry.file_name()))?;
                }
                if back {
                    rename(&entry.path(), &place)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn helper(&self, program: &Path) -> io::Result<PathBuf> {
        let folder = self.stage().join("helper");
        fs::create_dir_all(&folder)?;
        let helper = folder.join(PROGRAM);
        fs::copy(program, &helper)?;
        Ok(helper)
    }
}

pub(super) fn detach(command: &mut Command) {
    command.creation_flags(CREATE_NO_WINDOW);
}

pub(super) fn start(installed: &Installed, arguments: &[OsString]) -> io::Result<Child> {
    Command::new(installed.program()).args(arguments).spawn()
}

pub(super) fn leave(running: Child) {
    drop(running);
}
