use anyhow::{Context, Result, ensure};
use koma_domain::*;
use scraper::{Html, Selector};
use serde_json::Value;
use std::{io::Cursor, path::Path, time::Duration};
use ureq::{
    Agent,
    tls::{RootCerts, TlsConfig, TlsProvider},
};
use url::Url;

pub mod account;
pub mod sources;
pub mod usage;

const MAX_IMAGE_BYTES: u64 = 40_000_000;
const MAX_IMAGE_DIMENSION: u32 = 16_384;
const MAX_IMAGE_PIXELS: u64 = 100_000_000;

pub mod connection;
use connection::agent;

fn validate_image(bytes: &[u8]) -> Result<image::ImageFormat> {
    let reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let format = reader.format().context("Unsupported image format")?;
    let (w, h) = reader.into_dimensions()?;
    ensure!(
        w > 0
            && h > 0
            && w <= MAX_IMAGE_DIMENSION
            && h <= MAX_IMAGE_DIMENSION
            && u64::from(w) * u64::from(h) <= MAX_IMAGE_PIXELS,
        "Image dimensions out of bounds"
    );
    Ok(format)
}

fn css(s: &str) -> Selector {
    Selector::parse(s).expect("static selector")
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default().trim()
}

mod discovery;
pub mod gallery;
mod nhentai;
mod transport;
pub use discovery::*;
pub use gallery::{gallery_link, metadata, open_link, original_page, page, page_link};
use transport::{media, request};
pub mod advanced;
pub mod community;
#[cfg(test)]
mod network_contract;

mod archive;
pub use archive::*;
pub mod local;

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn listing() {
        let r = discovery::eh(
            Site::Eh,
            &Html::parse_document(r#"<table><tr><td><img data-src="https://ehgt.org/example"><a href="https://e-hentai.org/g/42/test/"><div class="glink">Coast</div></a><div title="other:full color">color</div><div>12 pages</div></td></tr></table>"#),
        )
        .unwrap();
        assert_eq!(r[0].pages, 12);
        assert_eq!(r[0].tags[0].name, "full color");
        assert!(discovery::eh(Site::Ex, &Html::parse_document("Login")).is_err())
    }

    #[test]
    fn offline_pages_use_only_complete_archives() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let mut g = Gallery {
            site: Site::Nh,
            url: "https://nhentai.net/g/123/".into(),
            pages: 1,
            cover: String::new(),
            title: String::new(),
            tags: vec![],
        };
        let mut zip = zip::ZipWriter::new(std::fs::File::create(archive_path(&g, folder.path())?)?);
        zip.start_file("0001.png", zip::write::SimpleFileOptions::default())?;
        let mut b = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(3, 2).write_to(&mut b, image::ImageFormat::Png)?;
        zip.write_all(b.get_ref())?;
        zip.finish()?;
        assert_eq!(read_page(&g, 1, folder.path())?, *b.get_ref());
        assert!(read_page(&g, 2, folder.path()).is_err());
        g.pages = 2;
        assert!(read_page(&g, 1, folder.path()).is_err());
        Ok(())
    }

    #[test]
    fn rejects_unrelated_origin() {
        assert!(media("https://nhentai.net.example.org/x").is_err());
        assert!(media("http://nhentai.net/x").is_err());
    }

    #[test]
    fn archive_webp_conversion_dedup_cancel_and_offline_cover() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let mut webp = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(4, 4).write_to(&mut webp, image::ImageFormat::WebP)?;
        let webp_bytes = webp.into_inner();

        let g1 = Gallery {
            site: Site::Eh,
            url: "https://e-hentai.org/g/101/abc/".into(),
            title: "Same Title".into(),
            cover: String::new(),
            pages: 2,
            tags: vec![],
        };
        let g2 = Gallery {
            site: Site::Nh,
            url: "https://nhentai.net/g/202/".into(),
            title: "Same Title".into(),
            cover: String::new(),
            pages: 2,
            tags: vec![],
        };

        assert_ne!(
            archive_path(&g1, folder.path())?,
            archive_path(&g2, folder.path())?
        );

        archive_from_pages(
            &g1,
            folder.path(),
            false,
            |_| Ok(webp_bytes.clone()),
            |_| Ok(()),
        )?;
        let raw_p1 = read_page(&g1, 1, folder.path())?;
        assert_eq!(image::guess_format(&raw_p1)?, image::ImageFormat::WebP);
        let offline_cover = read_page(&g1, 0, folder.path())?;
        assert_eq!(offline_cover, raw_p1);
        assert!(
            archive_from_pages(
                &g1,
                folder.path(),
                false,
                |_| Ok(webp_bytes.clone()),
                |_| Ok(())
            )
            .is_err()
        );

        archive_from_pages(
            &g2,
            folder.path(),
            true,
            |_| Ok(webp_bytes.clone()),
            |_| Ok(()),
        )?;
        let png_p1 = read_page(&g2, 1, folder.path())?;
        assert_eq!(image::guess_format(&png_p1)?, image::ImageFormat::Png);

        let g3 = Gallery {
            site: Site::Nh,
            url: "https://nhentai.net/g/303/".into(),
            title: "Cancel Last".into(),
            cover: String::new(),
            pages: 2,
            tags: vec![],
        };
        let canceled = archive_from_pages(
            &g3,
            folder.path(),
            false,
            |_| Ok(webp_bytes.clone()),
            |done| {
                ensure!(done < 2, "Canceled");
                Ok(())
            },
        );
        assert!(canceled.is_err());
        assert!(!archive_path(&g3, folder.path())?.exists());
        cleanup_part(&g3, folder.path());
        assert!(
            !archive_path(&g3, folder.path())?
                .with_extension("part")
                .exists()
        );
        Ok(())
    }

    #[test]
    fn credential_headers_share_only_the_forum_cookie() {
        let nh_tok = serde_json::json!({"access_token": "tok123", "cookie": "bad=1"});
        let ex_tok = serde_json::json!({"cookie": "ipb_member_id=1; ipb_pass_hash=x", "access_token": "bad"});
        assert_eq!(
            account::header(Site::Nh, &nh_tok),
            Some(("Authorization", "User tok123".into()))
        );
        assert_eq!(
            account::header(Site::Ex, &ex_tok),
            Some(("Cookie", "ipb_member_id=1; ipb_pass_hash=x".into()))
        );
        assert_eq!(account::header(Site::Eh, &nh_tok), None);
        assert_eq!(account::header(Site::Ex, &nh_tok), None);
        assert_eq!(
            account::header(Site::Eh, &ex_tok),
            Some(("Cookie", "ipb_member_id=1; ipb_pass_hash=x".into()))
        );
        let forum_only = serde_json::json!({"cookie":"ipb_member_id=1; ipb_pass_hash=x"});
        assert_eq!(account::header(Site::Nh, &forum_only), None);
        assert_eq!(account::header(Site::Local, &forum_only), None);
        assert_eq!(account::header(Site::Local, &nh_tok), None);
    }
}
