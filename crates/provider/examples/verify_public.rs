//! Explicit opt-in network verification. Temporary media is deleted on drop.
use anyhow::{Result, ensure};
use folio_domain::*;
use folio_provider::*;
use std::io::Read;
fn main() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let mut q = Query::default();
    q.add(Tag::new("tag", "full color"), false);
    for site in [Site::Nh, Site::Eh] {
        let rows = search(site, &q)?;
        ensure!(
            !rows.is_empty() && rows.iter().all(|g| g.pages > 0 && !g.tags.is_empty()),
            "Missing metadata"
        );
        let g = rows.iter().min_by_key(|g| g.pages).unwrap();
        ensure!(g.pages <= 20, "No small gallery for verification");
        image::load_from_memory(&page(g, 0)?)?;
        let dir = temp.path().join(site.host());
        let convert = site == Site::Nh;
        archive(g, &dir, convert, |_| Ok(()))?;
        let path = std::fs::read_dir(&dir)?.next().unwrap()?.path();
        let mut z = zip::ZipArchive::new(std::fs::File::open(path)?)?;
        ensure!(z.len() == g.pages);
        for i in 0..z.len() {
            let mut bytes = vec![];
            z.by_index(i)?.read_to_end(&mut bytes)?;
            let f = image::guess_format(&bytes)?;
            ensure!(!convert || f != image::ImageFormat::WebP);
            image::load_from_memory(&bytes)?;
            println!("{site:?} page {} {f:?}", i + 1);
        }
        ensure!(archive(g, &dir, convert, |_| Ok(())).is_err());
        println!(
            "{site:?} {} listings and {} verified pages",
            rows.len(),
            g.pages
        );
    }
    Ok(())
}
