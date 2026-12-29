use anyhow::Result;
use koma_domain::{Gallery, Library, Site, TransferState};
use koma_provider::local::{copy_downloads, switch_downloads};
use std::{fs, path::Path, sync::atomic::AtomicBool};

static RUN: AtomicBool = AtomicBool::new(false);

fn online() -> Gallery {
    Gallery {
        site: Site::Nh,
        url: "https://nhentai.net/g/12/".into(),
        title: "Rain".into(),
        pages: 3,
        cover: String::new(),
        tags: vec![],
    }
}

fn text(path: &Path) -> String {
    path.to_str().unwrap().to_owned()
}

#[test]
fn h18_copy_then_switch_rebases_offline_records_and_is_restart_safe() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let old = tmp.path().join("Downloads");
    let new = tmp.path().join("書棚");
    fs::create_dir(&old)?;
    fs::create_dir(&new)?;
    let root = fs::canonicalize(&old)?;
    let target = fs::canonicalize(&new)?;
    let saved = "nhentai.net-12-site.zip";
    let managed = "Koma-1234567890abcdef.cbz";
    let zip = "nhentai.net-12.zip";
    let files = [
        zip,
        saved,
        managed,
        "nhentai.net-12.zip.koma.json",
        "nhentai.net-12-site.zip.ComicInfo.xml",
        "nhentai.net-12.previous-124.zip",
    ];
    for file in files {
        fs::write(old.join(file), file)?;
    }
    fs::write(old.join("personal.txt"), b"unrelated")?;
    fs::write(new.join(zip), zip)?;
    let staged = "nhentai.net-12.0000000000000123.koma.part";
    fs::create_dir(old.join(staged))?;
    fs::write(old.join(staged).join("2.page"), b"checkpoint")?;
    fs::create_dir(old.join("Extracted-123"))?;
    fs::write(old.join("Extracted-123/00001.png"), b"page")?;
    let mut lib = Library::default();
    let g = online();
    assert!(lib.queue_transfer(&g, &old));
    lib.transfers[0].state = TransferState::Completed;
    let archive = Gallery {
        site: Site::Local,
        url: text(&root.join(saved)),
        cover: text(&root.join(saved)),
        ..g.clone()
    };
    lib.record_archive(&g, &archive);
    lib.read(&archive, 2);
    lib.opened.insert(archive.url.clone(), 1_700_000_000);
    lib.favorites.push(archive.url.clone());
    lib.transfer_options.local_order.push(archive.url.clone());
    lib.transfer_options
        .hidden_local
        .insert(archive.url.clone());
    let source = Gallery {
        site: Site::Local,
        url: text(&tmp.path().join("source")),
        cover: text(&root.join(managed)),
        ..g
    };
    lib.read(&source, 1);
    let _interrupted = copy_downloads(&lib, &old, &new, &RUN)?;
    assert!(lib.directory.is_empty());
    let copy = copy_downloads(&lib, &old, &new, &RUN)?;
    copy.apply(&mut lib)?;
    let mut reopened: Library = serde_json::from_slice(&serde_json::to_vec(&lib)?)?;
    assert_eq!(reopened.directory, text(&target));
    assert_eq!(reopened.transfers[0].folder, target);
    let moved = text(&target.join(saved));
    assert_eq!(reopened.transfer_options.archives[0].book.url, moved);
    assert_eq!(reopened.transfer_options.archives[0].book.cover, moved);
    assert_eq!(reopened.progress[&moved], 2);
    assert_eq!(reopened.opened[&moved], 1_700_000_000);
    assert!(!reopened.opened.contains_key(&archive.url));
    assert_eq!(reopened.favorites, std::slice::from_ref(&moved));
    assert_eq!(reopened.history, [source.url.clone(), moved.clone()]);
    assert_eq!(
        reopened.transfer_options.local_order,
        std::slice::from_ref(&moved)
    );
    assert!(reopened.transfer_options.hidden_local.contains(&moved));
    assert_eq!(
        reopened
            .entries
            .iter()
            .find(|g| g.url == source.url)
            .unwrap()
            .cover,
        text(&target.join(managed))
    );
    assert_eq!(fs::read(new.join("Extracted-123/00001.png"))?, b"page");
    for file in files {
        assert_eq!(fs::read(old.join(file))?, fs::read(new.join(file))?);
    }
    assert_eq!(fs::read(new.join(staged).join("2.page"))?, b"checkpoint");
    assert!(!new.join("personal.txt").exists());
    switch_downloads(&mut reopened, String::new())?;
    assert!(reopened.directory.is_empty());
    assert_eq!(fs::read(new.join(zip))?, zip.as_bytes());
    assert_eq!(fs::read(old.join(zip))?, zip.as_bytes());
    Ok(())
}

#[test]
fn h18_missing_drive_overlap_cancel_collision_and_busy_leave_paths_untouched() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let old = tmp.path().join("old");
    let new = tmp.path().join("new");
    fs::create_dir(&new)?;
    let mut lib = Library {
        directory: text(&old),
        ..Default::default()
    };
    assert!(copy_downloads(&lib, &old, &new, &RUN).is_err());
    fs::create_dir(&old)?;
    fs::create_dir(old.join("nested"))?;
    let zip = "nhentai.net-12.zip";
    fs::write(old.join(zip), b"book")?;
    assert!(copy_downloads(&lib, &old, &old.join("nested"), &RUN).is_err());
    assert!(copy_downloads(&lib, &old, &new, &AtomicBool::new(true)).is_err());
    assert_eq!(fs::read_dir(&new)?.count(), 0);
    let copy = copy_downloads(&lib, &old, &new, &RUN)?;
    assert!(lib.queue_transfer(&online(), &old));
    lib.transfers[0].state = TransferState::Paused;
    assert!(copy.apply(&mut lib).is_err());
    assert!(switch_downloads(&mut lib, String::new()).is_err());
    lib.transfers[0].state = TransferState::Failed("offline".into());
    fs::write(new.join(zip), b"else")?;
    assert!(copy_downloads(&lib, &old, &new, &RUN).is_err());
    assert_eq!(lib.directory, text(&old));
    assert_eq!(lib.transfers[0].folder, old);
    assert_eq!(fs::read(new.join(zip))?, b"else");
    assert_eq!(fs::read(old.join(zip))?, b"book");
    Ok(())
}

#[cfg(unix)]
#[test]
fn h18_copy_rejects_redirected_managed_paths() -> Result<()> {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir()?;
    let old = tmp.path().join("old");
    let new = tmp.path().join("new");
    fs::create_dir(&new)?;
    fs::create_dir(&old)?;
    let external = tmp.path().join("external");
    fs::write(&external, b"unrelated")?;
    symlink(&external, old.join("nhentai.net-12.zip"))?;
    assert!(copy_downloads(&Library::default(), &old, &new, &RUN).is_err());
    assert_eq!(fs::read_dir(&new)?.count(), 0);
    Ok(())
}
