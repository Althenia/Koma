#![cfg(any(windows, target_os = "macos"))]

use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use koma_desktop::{
    cache::Cache,
    copies::{Copies, Watch},
    display::Side,
    loading::{Key, Load},
    pictures::Pictures,
    queue::{Job, Queue},
};
use koma_domain::{CoverChoice, Gallery, Site};
use koma_provider::{
    connection::ReadControl,
    local::{copy_to_downloads, import, is_book},
};
use std::{
    cell::RefCell,
    fs::{self, File},
    io::Cursor,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, SystemTime},
};

#[derive(Default)]
struct Asked(AtomicBool);

impl Job for Asked {
    fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl Asked {
    fn stopped(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

fn draw(queue: &Queue<u32, Asked>, rows: impl IntoIterator<Item = u32>) {
    queue.next_frame();
    for row in rows {
        queue.ask(&row, Asked::default);
    }
}

fn book(url: &str) -> Gallery {
    Gallery {
        site: Site::Ex,
        url: url.into(),
        title: String::new(),
        cover: String::new(),
        pages: 9,
        tags: vec![],
    }
}

#[test]
fn what_is_on_screen_loads_first_and_in_reading_order() {
    let queue = Queue::default();
    draw(&queue, 1..=4);
    draw(&queue, 3..=6);
    let order: Vec<u32> = (0..6).map(|_| queue.take().unwrap().0).collect();
    assert_eq!(order, [3, 4, 5, 6, 1, 2]);
}

#[test]
fn a_picture_that_scrolled_away_is_dropped_before_and_during_its_load() {
    let queue = Queue::default();
    draw(&queue, 1..=3);
    let (first, running) = queue.take().unwrap();
    assert_eq!(first, 1);
    draw(&queue, 10..=11);
    assert!(!running.stopped());
    draw(&queue, 10..=11);
    assert!(running.stopped());
    assert!(!queue.wants(&1, &running));

    draw(&queue, [1, 10, 11]);
    assert!(!queue.finish(&1, &running));
    let mut left: Vec<_> = (0..3).map(|_| queue.take().unwrap()).collect();
    left.sort_by_key(|(row, _)| *row);
    assert_eq!(
        left.iter().map(|(row, _)| *row).collect::<Vec<_>>(),
        [1, 10, 11]
    );
    let (row, again) = &left[0];
    assert!(!again.stopped());
    assert!(queue.finish(row, again));
    assert!(!queue.finish(row, again));
}

#[test]
fn a_picture_asked_for_in_every_frame_loads_once() {
    let queue = Queue::default();
    draw(&queue, [1]);
    let (_, running) = queue.take().unwrap();
    for _ in 0..5 {
        draw(&queue, [1, 2]);
    }
    assert!(!running.stopped());
    assert_eq!(queue.take().unwrap().0, 2);
    assert!(queue.finish(&1, &running));
}

#[test]
fn a_hidden_window_loads_nothing_and_goes_on_when_it_is_back() {
    let queue = Queue::default();
    draw(&queue, [1, 2]);
    let (_, running) = queue.take().unwrap();
    queue.pause(true);
    assert!(running.stopped());
    draw(&queue, [3]);
    queue.pause(false);
    draw(&queue, [4]);
    assert_eq!(queue.take().unwrap().0, 4);
}

#[test]
fn closing_the_queue_ends_its_waiting_readers() {
    let queue = Arc::new(Queue::<u32, Asked>::default());
    let reader = thread::spawn({
        let queue = queue.clone();
        move || queue.take().is_none()
    });
    queue.close();
    assert!(reader.join().unwrap());
}

#[test]
fn memory_stays_under_its_limit_and_the_longest_unseen_go_first() {
    let mut cache = Cache::new(100);
    for row in 0..50 {
        cache.next_frame();
        cache.insert(row, Some(row), 30);
        cache.get(&0);
        assert!(cache.bytes() <= 100);
    }
    assert_eq!(cache.get(&0), Some(Some(&0)));
    assert_eq!(cache.get(&49), Some(Some(&49)));
    assert_eq!(cache.get(&10), None);
}

#[test]
fn pictures_on_screen_stay_even_when_they_are_larger_than_the_limit() {
    let mut cache = Cache::new(100);
    for page in [1, 2] {
        assert!(cache.insert(page, Some(page), 90).is_empty());
    }
    for _ in 0..3 {
        cache.next_frame();
        assert!(cache.get(&1).is_some() && cache.get(&2).is_some());
    }
    cache.next_frame();
    cache.next_frame();
    let mut freed = cache.insert(3, Some(3), 90);
    freed.sort_unstable();
    assert_eq!(freed, [1, 2]);
    assert_eq!(cache.bytes(), 90);
}

#[test]
fn a_failed_picture_is_remembered_until_it_is_tried_again() {
    let mut cache: Cache<u32, u32> = Cache::new(100);
    cache.insert(1, None, 0);
    cache.insert(2, Some(2), 10);
    assert_eq!(cache.peek(&1), Some(None));
    assert!(cache.remove(|_, held| held.failed).is_empty());
    assert_eq!(cache.peek(&1), None);
    assert_eq!(cache.peek(&2), Some(Some(&2)));
}

#[test]
fn turning_and_leaving_a_book_frees_its_full_pages_and_stops_their_loads() {
    let (read, other) = (book("read"), book("other"));
    let keys = [
        Key::new(&read, 1, Side::Page),
        Key::new(&read, 2, Side::Page),
        Key::new(&read, 3, Side::Page),
        Key::new(&read, 1, Side::Strip),
        Key::new(&read, 0, Side::Cover),
        Key::new(&other, 2, Side::Page),
    ];
    for (url, pages, kept) in [
        ("read", &[2, 3][..], &[1, 2, 3, 4][..]),
        ("", &[][..], &[3, 4][..]),
    ] {
        let mut cache = Cache::new(1_000);
        let queue = Queue::default();
        for (at, key) in keys.iter().enumerate() {
            cache.insert(key.clone(), Some(at), 10);
            queue.ask(key, Asked::default);
        }
        let loads: Vec<_> = keys.iter().map(|_| queue.take().unwrap()).collect();
        let freed = cache.remove(|key, _| key.full_page_outside(url, pages));
        queue.cancel(|key| key.full_page_outside(url, pages));
        assert_eq!(freed.len(), keys.len() - kept.len());
        assert_eq!(cache.bytes(), 10 * kept.len() as u64);
        for (at, key) in keys.iter().enumerate() {
            assert_eq!(cache.peek(key).is_some(), kept.contains(&at), "{key:?}");
            let (_, load) = loads.iter().find(|(asked, _)| asked == key).unwrap();
            assert_eq!(load.stopped(), !kept.contains(&at), "{key:?}");
        }
    }
}

fn scan(color: [u8; 3]) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(RgbImage::from_pixel(1200, 1800, Rgb(color)))
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn load(book: &Gallery, page: usize, side: Side, cover: usize) -> Load {
    Load {
        book: book.clone(),
        page,
        side,
        cover: CoverChoice::page(cover),
        folder: PathBuf::new(),
        control: ReadControl::default(),
    }
}

#[test]
fn a_cover_seen_once_comes_back_without_opening_the_book() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("Tidal");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("1.png"), scan([200, 40, 40])).unwrap();
    fs::write(source.join("2.png"), scan([40, 60, 160])).unwrap();
    let found = import(&source).unwrap();
    let g = copy_to_downloads(&found, &tmp.path().join("Koma"), &AtomicBool::new(false)).unwrap();
    let pictures = Pictures::new(tmp.path().join("Pictures"));
    pictures.set_limit(1_000_000);

    let first = load(&g, 0, Side::Cover, 1).read(&pictures).unwrap();
    assert_eq!(first.picture.size, (480, 720));
    assert!(pictures.size() < 100_000);

    let file = Path::new(&g.cover);
    let meta = fs::metadata(file).unwrap();
    let modified = meta.modified().unwrap();
    fs::write(file, vec![0; meta.len() as usize]).unwrap();
    File::options()
        .write(true)
        .open(file)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let again = load(&g, 0, Side::Cover, 1).read(&pictures).unwrap();
    assert!(again.picture.bytes == first.picture.bytes);
    assert!(load(&g, 0, Side::Cover, 2).read(&pictures).is_err());
    assert!(load(&g, 1, Side::Page, 1).read(&pictures).is_err());

    File::options()
        .write(true)
        .open(file)
        .unwrap()
        .set_modified(modified + Duration::from_secs(5))
        .unwrap();
    assert!(load(&g, 0, Side::Cover, 1).read(&pictures).is_err());
}

#[test]
fn a_dropped_online_picture_is_not_requested() {
    let tmp = tempfile::tempdir().unwrap();
    let pictures = Pictures::new(tmp.path().join("Pictures"));
    let g = book("https://exhentai.org/g/1/0123456789/");
    let dropped = load(&g, 1, Side::Page, 1);
    dropped.stop();
    let error = dropped.read(&pictures).err().unwrap();
    assert_eq!(error.to_string(), "Read canceled.");
}

fn check(
    copies: &mut Copies,
    watch: &mut Watch,
    books: &[Gallery],
    now: SystemTime,
) -> (Vec<(String, bool)>, usize) {
    let changed = copies.changed(Path::new("Downloads"), books.iter(), |g| {
        vec![PathBuf::from(&g.cover)]
    });
    let read = RefCell::new(0);
    let mut found = watch.check(changed, now, |path| {
        *read.borrow_mut() += 1;
        is_book(path)
    });
    found.sort();
    (found, read.into_inner())
}

#[test]
fn only_books_in_changed_folders_are_checked_again() {
    let tmp = tempfile::tempdir().unwrap();
    let (first, second) = (tmp.path().join("first"), tmp.path().join("second"));
    let mut books = Vec::new();
    for folder in [&first, &second] {
        for name in ["Aster", "Birch"] {
            let path = folder.join(name);
            fs::create_dir_all(&path).unwrap();
            let mut g = book(path.to_str().unwrap());
            g.site = Site::Local;
            g.cover.clone_from(&g.url);
            books.push(g);
        }
    }
    let mut copies = Copies::default();
    let mut watch = Watch::default();
    let start = SystemTime::now();
    let at = |seconds| start + Duration::from_secs(seconds);
    let (found, read) = check(&mut copies, &mut watch, &books, at(10));
    assert_eq!(read, 4);
    assert!(found.iter().all(|(_, here)| *here));
    assert_eq!(check(&mut copies, &mut watch, &books, at(20)), (vec![], 0));

    fs::remove_dir(first.join("Birch")).unwrap();
    let (found, read) = check(&mut copies, &mut watch, &books, at(30));
    assert_eq!(read, 2);
    assert_eq!(
        found,
        [(books[0].url.clone(), true), (books[1].url.clone(), false)]
    );

    let away = tmp.path().join("away");
    fs::rename(&second, &away).unwrap();
    let (found, _) = check(&mut copies, &mut watch, &books, at(40));
    assert_eq!(
        found,
        [(books[2].url.clone(), false), (books[3].url.clone(), false)]
    );
    fs::rename(&away, &second).unwrap();
    let (found, _) = check(&mut copies, &mut watch, &books, at(50));
    assert_eq!(
        found,
        [(books[2].url.clone(), true), (books[3].url.clone(), true)]
    );

    let moved = tmp.path().join("away.cbz");
    fs::write(&moved, b"").unwrap();
    books[1].cover = moved.to_str().unwrap().into();
    let (found, _) = check(&mut copies, &mut watch, &books, at(60));
    assert_eq!(found, [(books[1].url.clone(), true)]);
}

#[cfg(windows)]
fn stamp(folder: &Path, time: SystemTime) {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    File::options()
        .access_mode(FILE_WRITE_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(folder)
        .unwrap()
        .set_modified(time)
        .unwrap();
    assert_eq!(fs::metadata(folder).unwrap().modified().unwrap(), time);
}

#[cfg(windows)]
#[test]
fn a_book_that_leaves_and_returns_is_noticed_when_the_folder_time_stays_the_same() {
    let tmp = tempfile::tempdir().unwrap();
    let (first, second) = (tmp.path().join("first"), tmp.path().join("second"));
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let mut places = Vec::new();
    for folder in [&first, &second] {
        for name in ["Aster", "Birch"] {
            let path = folder.join(name);
            fs::create_dir_all(&path).unwrap();
            places.push((path.to_str().unwrap().to_owned(), vec![path]));
        }
        stamp(folder, time);
    }
    let paths: Vec<PathBuf> = places.iter().map(|(_, paths)| paths[0].clone()).collect();
    let urls: Vec<String> = places.iter().map(|(url, _)| url.clone()).collect();
    let mut watch = Watch::default();
    let mut look = |changed, seconds| {
        let probed = RefCell::new(Vec::new());
        let mut found = watch.check(changed, time + Duration::from_secs(seconds), |path| {
            probed.borrow_mut().push(path.to_owned());
            is_book(path)
        });
        found.sort();
        let mut probed = probed.into_inner();
        probed.sort();
        (found, probed)
    };

    let (found, probed) = look(places, 10);
    assert!(found.iter().all(|(_, here)| *here));
    assert_eq!(probed, paths);
    assert_eq!(look(vec![], 20), (vec![], vec![]), "unchanged");

    let birch = &paths[1];
    for (here, seconds) in [(false, 30), (true, 50)] {
        if here {
            fs::create_dir(birch).unwrap();
        } else {
            fs::remove_dir(birch).unwrap();
        }
        stamp(&first, time);
        let (found, probed) = look(vec![], seconds);
        assert_eq!(
            found,
            [(urls[0].clone(), true), (urls[1].clone(), here)],
            "Birch present: {here}"
        );
        assert_eq!(probed, paths[..2], "Birch present: {here}");
        assert_eq!(
            look(vec![], seconds + 10),
            (vec![], vec![]),
            "Birch present: {here}, checked again"
        );
    }
}
