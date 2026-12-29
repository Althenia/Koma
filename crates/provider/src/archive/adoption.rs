use super::*;
use std::collections::{BTreeSet, HashMap, HashSet};

const SIDECARS: [&str; 2] = [".koma.json", ".ComicInfo.xml"];

fn exhentai_name(name: &str) -> Option<String> {
    let rest = name.strip_prefix("e-hentai.org-")?;
    let digits = rest.find(|c: char| !c.is_ascii_digit())?;
    (digits > 0 && rest[digits..].starts_with(['.', '-'])).then(|| format!("exhentai.org-{rest}"))
}

pub(super) fn exhentai_file(path: &str) -> Option<String> {
    let path = Path::new(path);
    let name = exhentai_name(path.file_name()?.to_str()?)?;
    path.with_file_name(name).to_str().map(str::to_owned)
}

fn archive_name(name: &str) -> &str {
    SIDECARS
        .iter()
        .find_map(|suffix| name.strip_suffix(suffix))
        .unwrap_or(name)
}

pub(super) fn rename_downloads(folder: &Path) -> usize {
    let Ok(listing) = fs::read_dir(folder) else {
        return 0;
    };
    let mut files: Vec<_> = listing
        .flatten()
        .filter_map(|entry| {
            let old = entry.file_name().into_string().ok()?;
            let new = exhentai_name(&old)?;
            Some((old, new))
        })
        .collect();
    files.sort_by_key(|(old, _)| archive_name(old) == old);
    let taken: HashSet<_> = files
        .iter()
        .map(|(_, new)| archive_name(new))
        .filter(|name| folder.join(name).exists())
        .collect();
    files
        .iter()
        .filter(|(old, new)| {
            let target = folder.join(new);
            !taken.contains(archive_name(new))
                && !target.exists()
                && fs::rename(folder.join(old), target).is_ok()
        })
        .count()
}

pub fn adopt_downloads(lib: &mut Library, default: &Path) -> usize {
    let archives = &lib.transfer_options.archives;
    let mut folders: BTreeSet<_> = lib
        .transfers
        .iter()
        .map(|job| job.folder.clone())
        .chain(
            archives
                .iter()
                .filter_map(|archive| Path::new(&archive.book.url).parent())
                .map(Path::to_owned),
        )
        .collect();
    folders.insert(if lib.directory.is_empty() {
        default.to_owned()
    } else {
        PathBuf::from(&lib.directory)
    });
    let count = folders.iter().map(|folder| rename_downloads(folder)).sum();
    let moved: HashMap<_, _> = lib
        .entries
        .iter()
        .chain(archives.iter().map(|archive| &archive.book))
        .filter(|book| book.site == Site::Local)
        .filter_map(|book| {
            let new = exhentai_file(&book.url)?;
            (!Path::new(&book.url).exists() && Path::new(&new).exists())
                .then(|| (book.url.clone(), new))
        })
        .collect();
    if !moved.is_empty() {
        lib.rename_files(&moved);
    }
    count
}
