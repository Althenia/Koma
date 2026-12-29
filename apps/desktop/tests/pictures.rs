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
