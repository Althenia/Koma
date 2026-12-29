use anyhow::Result;
use image::{DynamicImage, ImageFormat};
use koma_domain::{Gallery, Library, Site, Tag, TransferQueue, TransferState};
use koma_provider::{archive_path, read_page, run_transfer};
use std::{
    fs,
    io::{Cursor, Read},
    path::Path,
};

fn book() -> Gallery {
    Gallery {
        site: Site::Nh,
        url: "https://nhentai.net/g/7/".into(),
        title: "Rain & Sky".into(),
        cover: String::new(),
        pages: 2,
        tags: vec![
            Tag::new("artist", "Mio Arai"),
            Tag::new("language", "english"),
            Tag::new("tag", "full color"),
            Tag::new("private", "shelf 3"),
        ],
    }
}

fn page(n: usize) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    DynamicImage::new_rgb8(n as u32, 4).write_to(&mut out, ImageFormat::Png)?;
    Ok(out.into_inner())
}

fn download(folder: &Path, tags_in_zip: bool) -> Result<zip::ZipArchive<fs::File>> {
    let mut lib = Library::default();
    lib.transfer_options.tags_in_zip = tags_in_zip;
    assert!(lib.queue_transfer(&book(), folder));
    let (job, control) = TransferQueue::default().next(&mut lib).unwrap();
    assert_eq!(
        run_transfer(&job, &control, page, |_| {}),
        TransferState::Completed
    );
    Ok(zip::ZipArchive::new(fs::File::open(archive_path(
        &book(),
        folder,
    )?)?)?)
}

#[test]
fn a_finished_zip_carries_its_tags_and_still_opens() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut zip = download(dir.path(), true)?;
    let mut info = String::new();
    zip.by_name("ComicInfo.xml")?.read_to_string(&mut info)?;
    for line in [
        "<Title>Rain &amp; Sky</Title>",
        "<Writer>mio arai</Writer>",
        "<Tags>full color</Tags>",
        "<Web>https://nhentai.net/g/7/</Web>",
        "<PageCount>2</PageCount>",
        "<LanguageISO>en</LanguageISO>",
    ] {
        assert!(info.contains(line), "{line} is missing in {info}");
    }
    assert!(!info.contains("shelf 3"));
    for n in 1..=2 {
        assert_eq!(read_page(&book(), n, dir.path())?, page(n)?);
    }
    Ok(())
}

#[test]
fn without_the_option_a_zip_holds_only_pages() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let zip = download(dir.path(), false)?;
    assert_eq!(
        zip.file_names().collect::<Vec<_>>(),
        ["0001.png", "0002.png"]
    );
    assert_eq!(read_page(&book(), 2, dir.path())?, page(2)?);
    Ok(())
}
