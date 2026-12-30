use koma_restore::export::{export, page_name};
use koma_restore::*;
use std::fs;
use std::io::Read;

fn items() -> Vec<ExportItem> {
    (0..12)
        .map(|i| ExportItem {
            bytes: format!("page {i} bytes").into_bytes(),
            extension: if i % 3 == 0 {
                "png".into()
            } else {
                "JPG".into()
            },
            restored: i % 3 == 0,
        })
        .collect()
}

#[test]
fn names_sort_in_reading_order() {
    assert_eq!(page_name(0, 12, "png"), "001.png");
    assert_eq!(page_name(11, 12, ".JPG"), "012.jpg");
    assert_eq!(page_name(999, 1500, "png"), "1000.png");
    let mut names: Vec<String> = (0..1500).map(|i| page_name(i, 1500, "png")).collect();
    let sorted = {
        let mut s = names.clone();
        s.sort();
        s
    };
    assert_eq!(names, sorted);
    names.dedup();
    assert_eq!(names.len(), 1500);
}

#[test]
fn a_folder_export_keeps_order_and_exact_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let pages = items();
    let target = ExportTarget::Folder(dir.path().join("Book (restored)"));
    let report = export(&target, pages.len(), |i| Ok(pages[i].clone())).unwrap();
    assert_eq!((report.pages, report.restored), (12, 4));
    let mut found: Vec<_> = fs::read_dir(target.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    found.sort();
    assert_eq!(found, report.names);
    for (i, name) in report.names.iter().enumerate() {
        assert_eq!(fs::read(target.path().join(name)).unwrap(), pages[i].bytes);
    }
    // Only the result exists beside it: no temporary folders left.
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn a_cbz_export_reimports_in_the_same_order() {
    let dir = tempfile::tempdir().unwrap();
    let pages = items();
    let target = ExportTarget::Cbz(dir.path().join("Book.cbz"));
    let report = export(&target, pages.len(), |i| Ok(pages[i].clone())).unwrap();
    let bytes = fs::read(target.path()).unwrap();
    assert_eq!(report.sha256.as_deref(), Some(digest(&bytes).as_str()));
    let mut zip = zip::ZipArchive::new(fs::File::open(target.path()).unwrap()).unwrap();
    assert_eq!(zip.len(), 12);
    let mut names: Vec<String> = zip.file_names().map(String::from).collect();
    names.sort();
    assert_eq!(names, report.names);
    for (i, name) in names.iter().enumerate() {
        let mut data = Vec::new();
        zip.by_name(name).unwrap().read_to_end(&mut data).unwrap();
        assert_eq!(data, pages[i].bytes);
    }
}

#[test]
fn export_never_overwrites() {
    let dir = tempfile::tempdir().unwrap();
    let cbz = dir.path().join("Book.cbz");
    fs::write(&cbz, b"keep me").unwrap();
    let pages = items();
    assert!(matches!(
        export(
            &ExportTarget::Cbz(cbz.clone()),
            12,
            |i| Ok(pages[i].clone())
        ),
        Err(Error::Exists(_))
    ));
    assert_eq!(fs::read(&cbz).unwrap(), b"keep me");
    let folder = dir.path().join("Book");
    fs::create_dir(&folder).unwrap();
    assert!(matches!(
        export(&ExportTarget::Folder(folder.clone()), 12, |i| Ok(
            pages[i].clone()
        )),
        Err(Error::Exists(_))
    ));
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
}

#[test]
fn an_interrupted_export_leaves_nothing_behind() {
    let dir = tempfile::tempdir().unwrap();
    let pages = items();
    for target in [
        ExportTarget::Folder(dir.path().join("Book")),
        ExportTarget::Cbz(dir.path().join("Book.cbz")),
    ] {
        let r = export(&target, 12, |i| {
            if i == 7 {
                Err(Error::NotFound("page 8".into()))
            } else {
                Ok(pages[i].clone())
            }
        });
        assert!(r.is_err());
        assert!(!target.path().exists());
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn empty_exports_and_odd_extensions_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let target = ExportTarget::Cbz(dir.path().join("Book.cbz"));
    assert!(export(&target, 0, |_| unreachable!()).is_err());
    let r = export(&target, 1, |_| {
        Ok(ExportItem {
            bytes: vec![1],
            extension: "../x".into(),
            restored: false,
        })
    });
    assert!(r.is_err());
    assert!(!target.path().exists());
}
