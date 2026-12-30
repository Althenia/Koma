use koma_desktop::{
    profile::Profile,
    saving::{LONGEST, QUIET, REST, Saver},
};
use koma_domain::{CoverChoice, Gallery, ImportBook, ImportJob, Library, LocalBook, Site, Tag};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, channel},
    time::{Duration, Instant},
};

fn book(n: usize) -> Gallery {
    Gallery {
        site: Site::Ex,
        url: format!("https://exhentai.org/g/{n}/abc123def0/"),
        title: format!("森の本 {n}"),
        cover: format!("https://exhentai.org/t/{n}.jpg"),
        pages: 200,
        tags: (0..30)
            .map(|tag| Tag::new("female", &format!("tag {tag} of {n}")))
            .collect(),
    }
}

fn library(books: usize) -> Library {
    let mut lib = Library::default();
    for n in 1..=books {
        let g = book(n);
        lib.favorites.push(g.url.clone());
        lib.history.push(g.url.clone());
        lib.progress.insert(g.url.clone(), 1);
        lib.entries.push(g);
    }
    lib
}

struct Home {
    folder: tempfile::TempDir,
    file: PathBuf,
}

fn home() -> Home {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("library.json");
    Home { folder, file }
}

fn saver(file: &Path) -> (Saver, Receiver<bool>) {
    let (tell, reports) = channel();
    let saver = Saver::new(file.to_owned(), move |saved| {
        let _ = tell.send(saved);
    });
    (saver, reports)
}

fn copy_out(saver: &mut Saver, lib: &mut Library, now: Instant) {
    while saver.step(lib, now).is_some_and(|wait| wait < QUIET / 2) {}
}

fn urls(lib: &Library) -> Vec<&str> {
    lib.entries.iter().map(|book| book.url.as_str()).collect()
}

#[test]
fn pages_turned_close_together_become_one_save_with_the_last_page() {
    let home = home();
    let mut lib = library(3);
    let (mut saver, _reports) = saver(&home.file);
    let start = Instant::now();
    assert_eq!(saver.step(&mut lib, start), None);
    let mut now = start;
    for page in 1..=9 {
        now = start + Duration::from_secs(page);
        lib.read(&book(1), page as usize);
        saver.changed(now);
        assert!(saver.step(&mut lib, now).is_some());
    }
    assert_eq!(
        saver.step(&mut lib, now + QUIET - Duration::from_millis(1)),
        Some(Duration::from_millis(1))
    );
    copy_out(&mut saver, &mut lib, now + QUIET);
    assert_eq!(saver.step(&mut lib, now + LONGEST), None);
    drop(saver);
    assert_eq!(Profile::load(&home.file).unwrap().progress[&book(1).url], 9);
}

#[test]
fn nothing_is_written_before_the_quiet_time_or_without_a_change() {
    let home = home();
    let mut lib = library(3);
    let (mut saver, _reports) = saver(&home.file);
    let now = Instant::now();
    assert!(saver.finish(&lib));
    assert!(!home.file.exists());
    saver.changed(now);
    assert_eq!(saver.step(&mut lib, now), Some(QUIET));
    drop(saver);
    assert!(!home.file.exists());
}

#[test]
fn changes_that_never_stop_still_reach_the_disk() {
    let home = home();
    let mut lib = library(3);
    let (mut saver, _reports) = saver(&home.file);
    let start = Instant::now();
    let mut now = start;
    while now < start + LONGEST {
        saver.changed(now);
        assert!(saver.step(&mut lib, now).unwrap() > Duration::ZERO);
        now += Duration::from_millis(250);
    }
    copy_out(&mut saver, &mut lib, now);
    drop(saver);
    assert_eq!(Profile::load(&home.file).unwrap().entries.len(), 3);
}

#[test]
fn closing_right_after_a_change_keeps_it() {
    let home = home();
    let mut lib = library(3);
    let (mut saver, _reports) = saver(&home.file);
    lib.later.push(book(2).url);
    saver.changed(Instant::now());
    assert!(saver.finish(&lib));
    assert_eq!(Profile::load(&home.file).unwrap().later, [book(2).url]);
}

#[test]
fn closing_in_the_middle_of_a_save_writes_the_newest_state_last() {
    let home = home();
    let mut lib = library(3000);
    let (mut saver, _reports) = saver(&home.file);
    let now = Instant::now();
    saver.changed(now);
    saver.hurry(now);
    copy_out(&mut saver, &mut lib, now);
    lib.read(&book(7), 70);
    saver.changed(now);
    saver.hurry(now);
    saver.step(&mut lib, now);
    saver.step(&mut lib, now);
    lib.read(&book(7), 71);
    assert!(saver.finish(&lib));
    drop(saver);
    let saved = Profile::load(&home.file).unwrap();
    assert_eq!(saved.progress[&book(7).url], 71);
    assert_eq!(saved.entries.len(), 3000);
}

#[test]
fn locking_does_not_wait_for_the_quiet_time() {
    let home = home();
    let mut lib = library(3);
    let (mut saver, _reports) = saver(&home.file);
    let now = Instant::now();
    saver.changed(now);
    saver.hurry(now);
    copy_out(&mut saver, &mut lib, now);
    drop(saver);
    assert_eq!(Profile::load(&home.file).unwrap().entries.len(), 3);
}

#[test]
fn books_removed_and_added_during_a_save_are_neither_doubled_nor_lost() {
    let home = home();
    let mut lib = library(5000);
    let (mut saver, _reports) = saver(&home.file);
    let now = Instant::now();
    saver.changed(now);
    saver.hurry(now);
    saver.step(&mut lib, now);
    saver.step(&mut lib, now);
    lib.remove(&book(1).url);
    lib.entries.swap(10, 4000);
    lib.keep(&book(6000));
    copy_out(&mut saver, &mut lib, now);
    drop(saver);
    let saved = Profile::load(&home.file).unwrap();
    assert_eq!(urls(&saved), urls(&lib));
    assert_eq!(saved.favorites, lib.favorites);
}

/// Time to copy the whole library at once, as the median of three copies made now.
fn whole_copy(lib: &Library) -> Duration {
    let mut times: Vec<Duration> = (0..3)
        .map(|_| {
            let start = Instant::now();
            let copy = lib.clone();
            let time = start.elapsed();
            drop(copy);
            time
        })
        .collect();
    times.sort();
    times[1]
}

/// The longest step of one copy in pieces.
fn longest_step(saver: &mut Saver, lib: &mut Library) -> Duration {
    let now = Instant::now();
    let mut longest = Duration::ZERO;
    saver.changed(now);
    saver.hurry(now);
    loop {
        let step = Instant::now();
        let wait = saver.step(lib, now);
        longest = longest.max(step.elapsed());
        if wait.is_none() {
            return longest;
        }
    }
}

/// Copies `lib` in pieces up to 20 times and returns the first round whose longest step is
/// under half of a whole copy measured in the same round, or the last round. Other programs can
/// pause the test thread in the middle of any step, which makes that step look long; a step
/// that really copies too much is long in every round.
fn longest_step_and_whole_copy(mut lib: Library) -> (Duration, Duration) {
    let home = home();
    let (mut saver, _reports) = saver(&home.file);
    let mut round = (Duration::MAX, Duration::ZERO);
    for _ in 0..20 {
        let whole = whole_copy(&lib);
        round = (longest_step(&mut saver, &mut lib), whole);
        if round.0 < whole / 2 {
            break;
        }
    }
    round
}

#[test]
fn a_large_library_is_copied_in_pieces_much_shorter_than_the_whole() {
    let (longest, whole) = longest_step_and_whole_copy(library(5000));
    assert!(longest < whole / 2, "{longest:?} of {whole:?}");
}

#[test]
fn long_histories_and_places_are_copied_in_pieces_too() {
    let mut lib = Library::default();
    for n in 0..60_000 {
        let url = format!("https://exhentai.org/g/{n}/abc123def0/");
        lib.favorites.push(url.clone());
        lib.later.push(url.clone());
        lib.history.push(url.clone());
        lib.progress.insert(url.clone(), 3);
        lib.entries.push(Gallery {
            site: Site::Ex,
            title: format!("Book {n}"),
            cover: String::new(),
            pages: 20,
            tags: Vec::new(),
            url,
        });
    }
    let (longest, whole) = longest_step_and_whole_copy(lib);
    assert!(longest < whole / 2, "{longest:?} of {whole:?}");
}

fn begin(saver: &mut Saver, lib: &mut Library, now: Instant) {
    saver.changed(now);
    saver.hurry(now);
    saver.step(lib, now);
    saver.step(lib, now);
}

fn agrees_with_itself(lib: &Library) {
    let known: HashSet<&str> = urls(lib).into_iter().collect();
    let named = lib
        .favorites
        .iter()
        .chain(&lib.later)
        .chain(&lib.history)
        .chain(lib.progress.keys())
        .chain(lib.opened.keys())
        .chain(lib.covers.keys())
        .chain(lib.local_books.keys());
    for url in named {
        assert!(known.contains(url.as_str()), "{url} has no book");
    }
    assert_eq!(known.len(), lib.entries.len());
}

#[test]
fn changes_between_two_pieces_never_leave_a_file_that_contradicts_itself() {
    let home = home();
    let mut lib = library(3000);
    lib.favorites.clear();
    for n in 1..=3000 {
        let url = book(n).url;
        lib.covers.insert(url.clone(), CoverChoice::page(2));
        lib.local_books.insert(
            url,
            LocalBook {
                folders: vec![format!("part {n}")],
                ..Default::default()
            },
        );
    }
    let (mut saver, _reports) = saver(&home.file);
    let now = Instant::now();
    begin(&mut saver, &mut lib, now);
    for n in 0..20 {
        lib.remove(&book(2900 - n).url);
        lib.read(&book(9000 + n), 4);
        saver.changed(now);
        saver.step(&mut lib, now);
    }
    copy_out(&mut saver, &mut lib, now);
    drop(saver);
    let saved = Profile::load(&home.file).unwrap();
    agrees_with_itself(&saved);
    for n in 1..=2880 {
        let url = book(n).url;
        assert_eq!(saved.progress[&url], 1);
        assert_eq!(saved.covers[&url].page, 2);
        assert_eq!(saved.local_books[&url].folders, [format!("part {n}")]);
    }
}

fn downloads(count: usize) -> (Library, HashMap<String, String>) {
    let mut lib = Library::default();
    let mut moved = HashMap::new();
    for n in 0..count {
        let mut g = book(n);
        g.site = Site::Local;
        g.url = format!("/books/e-hentai.org-{n}.zip");
        g.cover.clone_from(&g.url);
        moved.insert(g.url.clone(), format!("/books/exhentai.org-{n}.zip"));
        lib.favorites.push(g.url.clone());
        lib.progress.insert(g.url.clone(), 8);
        lib.entries.push(g);
    }
    (lib, moved)
}

#[derive(Clone, Copy, Debug)]
enum Before {
    Written,
    HandedOver,
    Halfway,
}

/// Starts a save of the old names and leaves it exactly where `before` says.
fn old_names_saved(
    file: &Path,
    before: Before,
    now: Instant,
) -> (Saver, Library, HashMap<String, String>) {
    let mut count = 3000;
    loop {
        let (mut lib, moved) = downloads(count);
        let (mut saver, _) = saver(file);
        saver.changed(now);
        saver.hurry(now);
        assert_eq!(saver.step(&mut lib, now), Some(Duration::ZERO));
        match before {
            Before::Written => {
                copy_out(&mut saver, &mut lib, now);
                assert!(saver.finish(&lib));
                assert_eq!(urls(&Profile::load(file).unwrap()), urls(&lib));
            }
            Before::HandedOver => copy_out(&mut saver, &mut lib, now),
            Before::Halfway => {
                if saver.step(&mut lib, now) != Some(REST) {
                    count *= 2;
                    continue;
                }
            }
        }
        return (saver, lib, moved);
    }
}

#[test]
fn books_renamed_around_a_save_are_saved_with_their_new_names() {
    for before in [Before::Written, Before::HandedOver, Before::Halfway] {
        for quits in [true, false] {
            let home = home();
            let now = Instant::now();
            let (mut saver, mut lib, moved) = old_names_saved(&home.file, before, now);
            lib.rename_files(&moved);
            saver.start_over();
            saver.changed(now);
            if quits {
                assert!(saver.finish(&lib));
            } else {
                copy_out(&mut saver, &mut lib, now + QUIET);
            }
            drop(saver);
            let saved = Profile::load(&home.file).unwrap();
            let same = urls(&saved) == urls(&lib)
                && saved.favorites == lib.favorites
                && saved.progress == lib.progress;
            assert!(same, "{before:?}, quits: {quits}");
            assert!(
                urls(&saved)
                    .iter()
                    .all(|url| url.contains("/exhentai.org-"))
            );
            assert_eq!(saved.progress.len(), moved.len());
        }
    }
}

#[test]
fn an_import_that_goes_on_during_a_save_loses_no_book() {
    let home = home();
    let mut lib = Library::default();
    let books: Vec<Gallery> = (0..2000).map(book).collect();
    let waiting = books
        .iter()
        .map(|g| ImportBook {
            gallery: g.clone(),
            local: LocalBook::default(),
            cover: CoverChoice::page(1),
        })
        .collect();
    lib.imports
        .push(ImportJob::new("Old scans".into(), waiting, 0, false));
    let (mut saver, _reports) = saver(&home.file);
    let now = Instant::now();
    begin(&mut saver, &mut lib, now);
    for (n, g) in books.iter().take(20).enumerate() {
        lib.finish_import(&g.url, (n % 5 != 0).then(|| g.clone()));
        saver.changed(now);
        saver.step(&mut lib, now);
    }
    copy_out(&mut saver, &mut lib, now);
    drop(saver);
    let saved = Profile::load(&home.file).unwrap();
    let job = &saved.imports[0];
    let waiting: Vec<&str> = job
        .waiting
        .iter()
        .map(|book| book.gallery.url.as_str())
        .collect();
    assert_eq!(
        waiting[waiting.len() - 1980..],
        books[20..]
            .iter()
            .map(|g| g.url.as_str())
            .collect::<Vec<_>>()
    );
    let held: HashSet<&str> = job
        .failed
        .iter()
        .map(|book| book.gallery.url.as_str())
        .chain(waiting.iter().copied())
        .chain(urls(&saved))
        .collect();
    assert_eq!(held.len(), 2000);
    assert_eq!(job.done(), saved.entries.len());
}

#[test]
fn a_backup_gets_the_newest_library_without_writing_the_file() {
    let home = home();
    let mut lib = library(3000);
    let (mut saver, _reports) = saver(&home.file);
    let now = Instant::now();
    let (tell, copies) = channel();
    lib.later.push(book(9).url);
    saver.copy(move |copy| tell.send(copy).unwrap());
    copy_out(&mut saver, &mut lib, now);
    let copy = copies.recv_timeout(Duration::from_secs(20)).unwrap();
    assert_eq!(
        serde_json::to_value(&copy).unwrap(),
        serde_json::to_value(&lib).unwrap()
    );
    drop(saver);
    assert!(!home.file.exists());
}

#[test]
fn a_backup_asked_for_during_a_save_holds_the_change_and_the_save_still_lands() {
    let home = home();
    let mut lib = library(3000);
    let (mut saver, _reports) = saver(&home.file);
    let now = Instant::now();
    begin(&mut saver, &mut lib, now);
    lib.read(&book(2), 77);
    let (tell, copies) = channel();
    saver.copy(move |copy| tell.send(copy).unwrap());
    copy_out(&mut saver, &mut lib, now);
    let copy = copies.recv_timeout(Duration::from_secs(20)).unwrap();
    assert_eq!(copy.progress[&book(2).url], 77);
    drop(saver);
    assert_eq!(
        Profile::load(&home.file).unwrap().progress[&book(2).url],
        77
    );
}

#[test]
fn a_failed_save_is_reported_kept_and_written_once_the_folder_works() {
    let home = home();
    let folder = home.folder.path().join("Koma");
    let file = folder.join("library.json");
    fs::write(&folder, "in the way").unwrap();
    let mut lib = library(3);
    let (mut saver, reports) = saver(&file);
    let now = Instant::now();
    saver.changed(now);
    saver.hurry(now);
    copy_out(&mut saver, &mut lib, now);
    assert_eq!(reports.recv_timeout(Duration::from_secs(20)), Ok(false));
    assert!(!saver.finish(&lib));
    assert!(!saver.finish(&lib));

    fs::remove_file(&folder).unwrap();
    lib.later.push(book(3).url);
    saver.changed(now);
    saver.hurry(now);
    copy_out(&mut saver, &mut lib, now);
    assert_eq!(reports.recv_timeout(Duration::from_secs(20)), Ok(true));
    assert!(saver.finish(&lib));
    drop(saver);
    assert_eq!(Profile::load(&file).unwrap().later, [book(3).url]);
    assert!(reports.try_recv().is_err());
}

#[test]
fn a_file_replaced_by_a_newer_koma_is_never_overwritten() {
    let home = home();
    let mut lib = library(3);
    let (mut saver, _reports) = saver(&home.file);
    saver.changed(Instant::now());
    assert!(saver.finish(&lib));
    let newer = r#"{"schema":9000,"entries":[]}"#;
    fs::write(&home.file, newer).unwrap();
    lib.read(&book(1), 5);
    saver.changed(Instant::now());
    assert!(!saver.finish(&lib));
    drop(saver);
    assert_eq!(fs::read_to_string(&home.file).unwrap(), newer);
}
