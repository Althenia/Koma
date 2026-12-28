#[path = "../src/ui/reader/export.rs"]
mod export;

use export::save_page;
use std::fs;

#[test]
fn saving_one_image_reuses_identical_files_but_never_replaces_an_unrelated_file()
-> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let folder = dir.path().join("選択");
    let selected = b"only page two";
    let path = save_page(&folder, 2, 42, selected, "png")?;
    assert_eq!(fs::read(&path)?, selected);
    assert_eq!(path.extension().unwrap(), "png");
    assert_eq!(save_page(&folder, 2, 42, selected, "png")?, path);
    fs::write(&path, b"keep my changes")?;
    assert_eq!(
        save_page(&folder, 2, 42, selected, "png")
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read(&path)?, b"keep my changes");
    assert_eq!(fs::read_dir(&folder)?.count(), 1);
    assert!(save_page(&path, 2, 42, selected, "png").is_err());
    let other = dir.path().join("Other");
    assert_eq!(
        fs::read(save_page(&other, 2, 42, selected, "png")?)?,
        selected
    );
    Ok(())
}
