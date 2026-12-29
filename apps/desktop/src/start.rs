use koma_domain::{Gallery, Library, Site, TransferOptions};
use koma_provider::adopt_downloads;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

fn exhentai_path(book: &Gallery) -> Option<String> {
    if book.site != Site::Local {
        return None;
    }
    let path = Path::new(&book.url);
    let rest = path.file_name()?.to_str()?.strip_prefix("e-hentai.org-")?;
    path.with_file_name(format!("exhentai.org-{rest}"))
        .to_str()
        .map(str::to_owned)
}

fn books(lib: &Library) -> impl Iterator<Item = &Gallery> {
    let archives = lib.transfer_options.archives.iter();
    lib.entries
        .iter()
        .chain(archives.map(|archive| &archive.book))
}

pub fn downloaded(lib: &Library) -> Library {
    let mut folders = HashSet::new();
    Library {
        entries: lib
            .entries
            .iter()
            .filter(|book| exhentai_path(book).is_some())
            .cloned()
            .collect(),
        transfers: lib
            .transfers
            .iter()
            .filter(|job| folders.insert(&job.folder))
            .cloned()
            .collect(),
        transfer_options: TransferOptions {
            archives: lib.transfer_options.archives.clone(),
            ..Default::default()
        },
        ..Default::default()
    }
}

pub fn adopt(mut downloaded: Library, folder: &Path) -> HashMap<String, String> {
    let names: Vec<_> = books(&downloaded)
        .filter_map(|book| Some((book.url.clone(), exhentai_path(book)?)))
        .collect();
    adopt_downloads(&mut downloaded, folder);
    let kept: HashSet<_> = books(&downloaded).map(|book| book.url.as_str()).collect();
    names
        .into_iter()
        .filter(|(old, new)| !kept.contains(old.as_str()) && kept.contains(new.as_str()))
        .collect()
}
