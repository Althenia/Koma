use koma_desktop::pictures::{Pictures, size_text};
use std::fs;

#[test]
fn saved_pictures_stay_under_the_limit_and_the_oldest_go_first() {
    let home = tempfile::tempdir().unwrap();
    let folder = home.path().join("Pictures");
    let pictures = Pictures::new(folder.clone());
    pictures.set_limit(100);
    pictures.store("a", &[1; 40]).unwrap();
    pictures.store("b", &[2; 40]).unwrap();
    assert_eq!(pictures.load("a"), Some(vec![1; 40]));
    pictures.store("c", &[3; 40]).unwrap();
    assert_eq!(pictures.load("b"), None);
    assert_eq!(pictures.size(), 80);

    pictures.store("large", &[4; 101]).unwrap();
    assert_eq!(pictures.load("large"), None);

    let reopened = Pictures::new(folder.clone());
    reopened.set_limit(100);
    assert_eq!(reopened.size(), 80);
    assert_eq!(reopened.load("a"), Some(vec![1; 40]));
    assert_eq!(reopened.load("c"), Some(vec![3; 40]));
    reopened.store("a", &[5; 50]).unwrap();
    assert_eq!(reopened.load("a"), Some(vec![5; 50]));
    assert_eq!(reopened.size(), 90);

    fs::write(folder.join("mine.txt"), b"keep").unwrap();
    reopened.forget("a");
    assert_eq!(reopened.size(), 40);
    reopened.empty();
    assert_eq!(reopened.size(), 0);
    assert_eq!(reopened.load("c"), None);
    assert_eq!(fs::read(folder.join("mine.txt")).unwrap(), b"keep");
}

#[test]
fn keeping_none_saves_nothing_and_clears_what_was_there() {
    let home = tempfile::tempdir().unwrap();
    let pictures = Pictures::new(home.path().join("Pictures"));
    assert_eq!(pictures.size(), 0);
    pictures.set_limit(100);
    pictures.store("a", &[1; 10]).unwrap();
    pictures.set_limit(0);
    assert_eq!(pictures.load("a"), None);
    pictures.store("b", &[1; 10]).unwrap();
    assert_eq!(pictures.load("b"), None);
    assert_eq!(pictures.size(), 0);
}

#[test]
fn sizes_read_like_the_disk_shows_them() {
    for (bytes, text) in [
        (0, "0 KB"),
        (640_000, "640 KB"),
        (500_000_000, "500 MB"),
        (2_000_000_000, "2 GB"),
        (1_940_000_000, "1.9 GB"),
        (212_400_000_000, "212 GB"),
        (1_500_000_000_000, "1.5 TB"),
    ] {
        assert_eq!(size_text(bytes), text);
    }
}

fn tie_times(folder: &std::path::Path) {
    let time = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    let mut tied = 0;
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(time).unwrap();
        drop(file);
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), time);
        tied += 1;
    }
    assert_eq!(tied, 4);
}

#[test]
fn the_latest_loads_and_writes_stay_when_all_file_times_are_the_same() {
    for names in [["a", "b", "c", "d"], ["d", "c", "b", "a"]] {
        let [loaded, rewritten, oldest, older] = names;
        let oldest_first = [
            (oldest, vec![3; 40]),
            (older, vec![4; 40]),
            (loaded, vec![1; 40]),
            (rewritten, vec![5; 40]),
        ];
        for (limit, added, gone) in [
            (120, false, 1),
            (80, false, 2),
            (40, false, 3),
            (160, true, 2),
        ] {
            let case = format!("{names:?}, limit {limit}, added {added}");
            let home = tempfile::tempdir().unwrap();
            let folder = home.path().join("Pictures");
            let pictures = Pictures::new(folder.clone());
            pictures.set_limit(160);
            for (name, byte) in names.into_iter().zip(1..) {
                pictures.store(name, &[byte; 40]).unwrap();
            }
            assert_eq!(pictures.load(loaded), Some(vec![1; 40]), "{case}");
            pictures.store(rewritten, &[5; 40]).unwrap();
            assert_eq!(pictures.size(), 160, "{case}");
            tie_times(&folder);

            if added {
                pictures.store("new", &[6; 40]).unwrap();
            } else {
                pictures.set_limit(limit);
            }

            let left = 4 - gone + usize::from(added);
            assert_eq!(pictures.size(), 40 * left as u64, "{case}");
            assert!(pictures.size() <= limit, "{case}");
            assert_eq!(fs::read_dir(&folder).unwrap().count(), left, "{case}");
            for (at, (name, bytes)) in oldest_first.iter().enumerate() {
                let expected = (at >= gone).then(|| bytes.clone());
                assert_eq!(pictures.load(name), expected, "{case}, picture {name}");
            }
            assert_eq!(
                pictures.load("new"),
                added.then(|| vec![6; 40]),
                "{case}, new picture"
            );
        }
    }
}
