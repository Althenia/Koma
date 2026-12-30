//! Unpacking verified downloads into a runtime set without pip, Git or a shell.

use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Component, Path, PathBuf},
};

#[derive(Debug)]
pub struct Unsafe(pub String);

impl std::fmt::Display for Unsafe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} would land outside the runtime folder", self.0)
    }
}

impl std::error::Error for Unsafe {}

/// `inner` as a path below `root`, refusing absolute paths, drive prefixes and `..`.
pub fn below(root: &Path, inner: &str) -> io::Result<PathBuf> {
    if inner.starts_with(['/', '\\']) || inner.contains(':') {
        return Err(io::Error::other(Unsafe(inner.to_owned())));
    }
    let mut path = root.to_path_buf();
    let mut any = false;
    for part in inner.split(['/', '\\']) {
        match Path::new(part).components().next() {
            None => continue,
            Some(Component::Normal(name)) if Path::new(part).components().count() == 1 => {
                path.push(name);
                any = true;
            }
            Some(Component::CurDir) => continue,
            _ => return Err(io::Error::other(Unsafe(inner.to_owned()))),
        }
    }
    if !any {
        return Err(io::Error::other(Unsafe(inner.to_owned())));
    }
    Ok(path)
}

fn strip<'a>(name: &'a str, prefix: &str) -> Option<&'a str> {
    if prefix.is_empty() {
        return Some(name);
    }
    let rest = name.strip_prefix(prefix)?;
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    (!rest.is_empty()).then_some(rest)
}

/// Extracts a `.tar.gz` below `dest`, dropping the leading `prefix` folder.
pub fn untar_gz(archive: &Path, dest: &Path, prefix: &str) -> io::Result<()> {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(File::open(archive)?));
    for entry in tar.entries()? {
        let mut entry = entry?;
        let name = entry.path()?.to_string_lossy().replace('\\', "/");
        let Some(inner) = strip(&name, prefix) else {
            continue;
        };
        let target = below(dest, inner)?;
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            fs::create_dir_all(&target)?;
        } else if kind.is_file() {
            if let Some(folder) = target.parent() {
                fs::create_dir_all(folder)?;
            }
            let mode = entry.header().mode().unwrap_or(0o644);
            let mut out = File::create(&target)?;
            io::copy(&mut entry, &mut out)?;
            executable(&target, mode)?;
        } else if kind.is_symlink() {
            let link = entry
                .link_name()?
                .ok_or_else(|| io::Error::other(format!("{name} has no link target")))?
                .to_string_lossy()
                .replace('\\', "/");
            // A link may only point within the folder it sits in or below it.
            let base = Path::new(inner)
                .parent()
                .map(|p| p.to_string_lossy().replace('\\', "/"));
            let joined = match base.as_deref() {
                Some(base) if !base.is_empty() => format!("{base}/{link}"),
                _ => link.clone(),
            };
            if link.starts_with('/') || normalized(&joined).is_none() {
                return Err(io::Error::other(Unsafe(name)));
            }
            if let Some(folder) = target.parent() {
                fs::create_dir_all(folder)?;
            }
            symlink(&link, &target, dest, &joined)?;
        }
    }
    Ok(())
}

fn normalized(path: &str) -> Option<Vec<&str>> {
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    Some(parts)
}

#[cfg(unix)]
fn symlink(link: &str, target: &Path, _root: &Path, _joined: &str) -> io::Result<()> {
    let _ = fs::remove_file(target);
    std::os::unix::fs::symlink(link, target)
}

#[cfg(not(unix))]
fn symlink(_link: &str, target: &Path, root: &Path, joined: &str) -> io::Result<()> {
    // Windows archives don't need links; copy the file the link points to if present.
    let parts = normalized(joined).unwrap_or_default();
    let source = parts.iter().fold(root.to_path_buf(), |p, s| p.join(s));
    if source.is_file() {
        fs::copy(source, target)?;
    }
    Ok(())
}

#[cfg(unix)]
fn executable(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if mode & 0o111 != 0 {
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn executable(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

/// Extracts a `.zip` below `dest`, dropping the leading `prefix` folder.
pub fn unzip(archive: &Path, dest: &Path, prefix: &str) -> io::Result<()> {
    let mut zip = zip::ZipArchive::new(File::open(archive)?).map_err(io::Error::other)?;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(io::Error::other)?;
        let name = entry.name().replace('\\', "/");
        let Some(inner) = strip(&name, prefix) else {
            continue;
        };
        let target = below(dest, inner)?;
        if entry.is_dir() {
            fs::create_dir_all(&target)?;
            continue;
        }
        if let Some(folder) = target.parent() {
            fs::create_dir_all(folder)?;
        }
        let mut out = File::create(&target)?;
        io::copy(&mut entry, &mut out)?;
        executable(&target, entry.unix_mode().unwrap_or(0o644))?;
    }
    Ok(())
}

/// Installs a wheel the way an installer does for a private interpreter: library files
/// into `site_packages`, `.data/purelib` and `.data/platlib` there too, `.data/data`
/// below `prefix`. Console scripts and headers are skipped: nothing runs them.
pub fn wheel(archive: &Path, site_packages: &Path, prefix: &Path) -> io::Result<()> {
    let mut zip = zip::ZipArchive::new(File::open(archive)?).map_err(io::Error::other)?;
    let mut info = None;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(io::Error::other)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().replace('\\', "/");
        let (root, inner) = match name.split_once('/') {
            Some((top, rest)) if top.ends_with(".data") => match rest.split_once('/') {
                Some(("purelib" | "platlib", rest)) => (site_packages, rest.to_owned()),
                Some(("data", rest)) => (prefix, rest.to_owned()),
                _ => continue,
            },
            Some((top, _)) => {
                if top.ends_with(".dist-info") {
                    info = Some(top.to_owned());
                }
                (site_packages, name.clone())
            }
            None => (site_packages, name.clone()),
        };
        let target = below(root, &inner)?;
        if let Some(folder) = target.parent() {
            fs::create_dir_all(folder)?;
        }
        let mut out = File::create(&target)?;
        io::copy(&mut entry, &mut out)?;
        executable(&target, entry.unix_mode().unwrap_or(0o644))?;
    }
    let info = info.ok_or_else(|| io::Error::other("the wheel has no .dist-info folder"))?;
    fs::write(site_packages.join(info).join("INSTALLER"), "koma\n")?;
    Ok(())
}

/// Places a verified file at `target`: a hard link when the volume allows it, else a copy.
pub fn place(source: &Path, target: &Path) -> io::Result<()> {
    if let Some(folder) = target.parent() {
        fs::create_dir_all(folder)?;
    }
    let _ = fs::remove_file(target);
    if fs::hard_link(source, target).is_ok() {
        return Ok(());
    }
    fs::copy(source, target).map(|_| ())
}

/// Bytes of the files below `path`, counting each hard-linked file once per call.
pub fn size(path: &Path) -> u64 {
    let mut seen = std::collections::HashSet::new();
    size_inner(path, &mut seen)
}

fn size_inner(path: &Path, seen: &mut std::collections::HashSet<(u64, u64)>) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.is_dir() {
        return fs::read_dir(path)
            .map(|entries| entries.flatten().map(|e| size_inner(&e.path(), seen)).sum())
            .unwrap_or(0);
    }
    if !meta.is_file() {
        return 0;
    }
    if let Some(id) = file_id(&meta)
        && !seen.insert(id)
    {
        return 0;
    }
    meta.len()
}

#[cfg(unix)]
fn file_id(meta: &fs::Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    (meta.nlink() > 1).then(|| (meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn file_id(_meta: &fs::Metadata) -> Option<(u64, u64)> {
    None
}

/// Reads a small text file, or `None`.
pub fn read_small(path: &Path) -> Option<String> {
    let mut text = String::new();
    File::open(path)
        .ok()?
        .take(1 << 20)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

/// The first `limit` bytes of a file, or `None`.
pub fn read_head(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(limit)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}
