use anyhow::Result;
use image::{DynamicImage, ImageFormat};
use koma_domain::*;
use koma_provider::local::{describe, read_page};
use std::fs;

#[test]
fn a_book_joined_from_chapters_opens_with_its_cover_after_a_restore() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = fs::canonicalize(dir.path())?.join("Harbor");
    for (chapter, width) in [("Chapter 1", 10), ("Chapter 2", 20)] {
        fs::create_dir_all(root.join(chapter))?;
        DynamicImage::new_rgb8(width, 5)
            .save_with_format(root.join(chapter).join("1.png"), ImageFormat::Png)?;
    }
    let url = root.to_str().unwrap().to_owned();
    let mut lib = Library::default();
    lib.entries.push(Gallery {
        site: Site::Local,
        url: url.clone(),
        title: "Harbor".into(),
        cover: url.clone(),
        pages: 2,
        tags: vec![],
    });
    lib.covers.insert(url.clone(), CoverChoice::page(2));
    lib.local_books.insert(
        url.clone(),
        LocalBook {
            folders: vec!["Chapter 1".into(), "Chapter 2".into()],
            left_out: vec![],
        },
    );
    let backups = tempfile::tempdir()?;
    let folder = SnapshotFolder::open(backups.path()).map_err(anyhow::Error::msg)?;
    let code = folder.back_up(&lib).map_err(anyhow::Error::msg)?;
    let backup = folder.read(&code).map_err(anyhow::Error::msg)?;

    let mut restored = Library::default();
    let review = backup
        .review(&restored, &RecordType::ALL)
        .map_err(anyhow::Error::msg)?;
    backup
        .merge(
            &mut restored,
            &RecordType::ALL,
            &review,
            Resolution::KeepLocal,
        )
        .map_err(anyhow::Error::msg)?;
    describe(
        restored
            .local_books
            .iter()
            .map(|(url, local)| (url.as_str(), local)),
    );
    let book = &restored.entries[0];
    let cover = restored.covers[&url].page;
    for (page, width) in [(1, 10), (cover, 20)] {
        assert_eq!(
            image::load_from_memory(&read_page(book, page)?)?.width(),
            width
        );
    }
    Ok(())
}
