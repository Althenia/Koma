use anyhow::{Result, bail};
use image::{DynamicImage, ImageFormat};
use koma_domain::*;
use koma_provider as net;
use std::{fs, io::Cursor, time::Duration};

fn book(id: usize) -> Gallery {
    Gallery {
        site: Site::Ex,
        url: format!("https://exhentai.org/g/{id}/abc123def0/"),
        title: format!("Rain & Sky {id}"),
        pages: 3,
        tags: vec![Tag::new("artist", "Tester")],
        cover: String::new(),
    }
}
fn page(n: usize) -> Result<Vec<u8>> {
    let mut data = Cursor::new(Vec::new());
    DynamicImage::new_rgb8(n as u32, 2).write_to(&mut data, ImageFormat::Png)?;
    Ok(data.into_inner())
}

#[test]
fn source_quality_is_chosen_independently_of_group_and_never_substitutes_a_thumbnail() -> Result<()>
{
    let dir = tempfile::tempdir()?;
    let mut lib = Library::default();
    lib.transfer_options.ask_quality = true;
    assert!(!lib.transfer_options.choose_group);
    assert!(lib.transfer_options.needs_picker(Site::Ex));
    assert!(!lib.transfer_options.needs_picker(Site::Nh));
    let g = book(4);
    assert!(lib.queue_transfer(&g, dir.path()));
    assert!(lib.choose_quality(&g.url, true));
    let mut lib: Library = serde_json::from_slice(&serde_json::to_vec(&lib)?)?;
    assert!(lib.transfer_options.ask_quality);
    let mut queue = TransferQueue::default();
    let (job, control) = queue.next(&mut lib).unwrap();
    assert!(!lib.choose_quality(&g.url, false));
    let state = net::run_download_with(
        &job,
        &control,
        &[],
        |_, original| {
            assert!(original);
            bail!("No original available")
        },
        |_| {},
    );
    assert!(matches!(state, TransferState::Failed(_)));
    assert!(!net::archive_path(&g, dir.path())?.exists());
    queue.finish(&mut lib, &g.url, state);
    assert!(lib.choose_quality(&g.url, false));
    let mut nh = book(8);
    nh.site = Site::Nh;
    nh.url = "https://nhentai.net/g/8/".into();
    assert!(lib.queue_transfer(&nh, dir.path()));
    assert!(!lib.choose_quality(&nh.url, false));
    assert!(lib.transfers[1].plan.original);
    Ok(())
}

#[test]
fn source_refusals_stop_at_the_failed_image_and_name_the_reason() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let peak = "Downloading original files of this gallery during peak hours requires GP, and you do not have enough.";
    let old = "Downloading original files of this gallery requires GP, and you do not have enough.";
    let quota =
        "You have reached the image limit, and do not have sufficient GP to buy a download quota.";
    let cases = [
        ("", "empty image"),
        (peak, "peak hours"),
        (old, "old gallery"),
        (quota, "quota"),
    ];
    for (index, (body, reason)) in cases.into_iter().enumerate() {
        let mut lib = Library::default();
        lib.transfer_options.original = true;
        let g = book(index + 1);
        assert!(lib.queue_transfer(&g, dir.path()));
        let (job, control) = TransferQueue::default().next(&mut lib).unwrap();
        let state = net::run_download_with(
            &job,
            &control,
            &[],
            |n, _| match n {
                1 => page(n),
                2 => Ok(body.as_bytes().to_vec()),
                _ => panic!("download continued"),
            },
            |_| {},
        );
        let TransferState::Failed(detail) = state else {
            panic!()
        };
        assert!(
            detail.contains("page 2") && detail.to_lowercase().contains(reason),
            "{detail}"
        );
        assert!(!net::archive_path(&g, dir.path())?.exists());
    }
    Ok(())
}

#[test]
fn paged_rows_follow_group_order_and_reorder_only_group_peers() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut lib = Library::default();
    lib.transfer_options.newest_group_first = false;
    for group in ["A", "B"] {
        assert!(lib.add_transfer_group(group));
    }
    for n in 1..=105 {
        let g = book(n);
        assert!(lib.queue_transfer(&g, dir.path()));
        assert!(lib.move_transfer(&g.url, if n % 2 == 1 { "A" } else { "B" }));
    }
    assert!(lib.order_download(&book(3).url, -1));
    assert!(!lib.order_download(&book(3).url, -1));
    assert!(lib.reorder_transfer_group("B", -1));
    let lib: Library = serde_json::from_slice(&serde_json::to_vec(&lib)?)?;
    let seen: Vec<String> = lib
        .download_list(DownloadTab::Galleries, None, |_| true, |_| false)
        .iter()
        .map(|r| r.book.url.clone())
        .collect();
    assert_eq!(seen.len(), 105);
    assert_eq!(seen[0], book(2).url);
    assert_eq!(seen[52], book(3).url);
    assert_eq!(seen[53], book(1).url);
    let ids = lib.matching_downloads(DownloadTab::Galleries, Some("B"), |_| true, |_| false);
    assert_eq!(ids.len(), 52);
    let mut lib = lib;
    let queue = TransferQueue::default();
    assert_eq!(
        queue.act_many(
            &mut lib,
            ids.iter().map(String::as_str),
            TransferAction::Pause
        ),
        52
    );
    assert!(
        lib.transfers
            .iter()
            .all(|j| (j.group == "B") == (j.state == TransferState::Paused))
    );
    let rows = lib.download_list(
        DownloadTab::Galleries,
        Some("A"),
        |g| g.title.ends_with("Sky 105"),
        |_| false,
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].book.url, book(105).url);
    Ok(())
}

#[test]
fn deletion_rejects_a_replaced_file_and_dismissal_does_not_touch_unrelated_data() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let g = book(3);
    let mut lib = Library::default();
    let mut queue = TransferQueue::default();
    assert!(lib.queue_transfer(&g, dir.path()));
    let (job, control) = queue.next(&mut lib).unwrap();
    queue.finish(
        &mut lib,
        &g.url,
        net::run_transfer(&job, &control, page, |_| {}),
    );
    let target = net::archive_path(&g, dir.path())?;
    let record = DownloadMetadata::Gallery(lib.transfers[0].clone());
    net::save_download_metadata(&record, dir.path())?;
    let stale = net::preview_deletion(std::slice::from_ref(&record), dir.path())?;
    fs::write(
        target.with_extension("zip.ComicInfo.xml"),
        b"edited by the reader",
    )?;
    assert!(stale.delete()[0].1.is_err());
    assert_eq!(net::read_page(&g, 1, dir.path())?, page(1)?);
    let preview = net::preview_deletion(std::slice::from_ref(&record), dir.path())?;
    let other = book(8);
    assert!(lib.queue_transfer(&other, dir.path()));
    let (other_job, control) = queue.next(&mut lib).unwrap();
    assert_eq!(
        net::run_transfer(&other_job, &control, page, |_| {}),
        TransferState::Completed
    );
    fs::copy(net::archive_path(&other, dir.path())?, &target)?;
    assert!(net::preview_deletion(std::slice::from_ref(&record), dir.path()).is_err());
    assert!(lib.redownload(&g.url, None));
    let (redo, control) = queue.next(&mut lib).unwrap();
    let result = net::run_transfer(&redo, &control, |_| panic!("unrelated file"), |_| {});
    assert!(matches!(result, TransferState::Failed(_)));
    queue.finish(&mut lib, &g.url, result);
    fs::write(&target, b"private file now occupies this path")?;
    assert!(preview.delete()[0].1.is_err());
    assert!(net::delete_downloads(&[record], dir.path())[0].1.is_err());
    net::discard_download(&lib.transfers[0], dir.path())?;
    assert_eq!(fs::read(target)?, b"private file now occupies this path");
    Ok(())
}

#[test]
fn batch_replacement_skips_unselected_and_pending_tasks_and_does_not_double_queue() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut lib = Library::default();
    let mut queue = TransferQueue::default();
    for n in 1..=4 {
        let g = book(n);
        assert!(lib.queue_transfer(&g, dir.path()));
        if n < 4 {
            let (job, control) = queue.next(&mut lib).unwrap();
            queue.finish(
                &mut lib,
                &g.url,
                net::run_transfer(&job, &control, page, |_| {}),
            );
        }
    }
    let ids = [book(1).url, book(3).url, book(4).url, book(1).url];
    assert_eq!(lib.redownload_many(ids.iter().map(String::as_str), None), 2);
    assert_eq!(lib.redownload_many(ids.iter().map(String::as_str), None), 0);
    assert_eq!(lib.transfers[1].state, TransferState::Completed);
    assert!(!lib.transfers[3].plan.redo);
    for n in 1..=3 {
        assert_eq!(net::read_page(&book(n), 1, dir.path())?, page(1)?);
    }
    Ok(())
}

#[test]
fn independent_view_settings_group_choices_and_batch_moves_survive_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut lib = Library::default();
    for group in ["A", "B"] {
        assert!(lib.add_transfer_group(group));
    }
    lib.transfer_options.default_group = "A".into();
    lib.transfer_options.archive_group = "B".into();
    lib.transfer_options.prefer_recent = true;
    lib.transfer_options.group_columns = 4;
    lib.transfer_options.book_columns = 2;
    lib.transfer_options.initial = DownloadTab::Archives;
    lib.transfer_options.archive_grid = true;
    assert!(lib.queue_transfer(&book(1), dir.path()));
    assert_eq!(lib.transfers[0].group, "A");
    assert!(lib.move_transfer(&book(1).url, "B"));
    for n in 2..=3 {
        assert!(lib.queue_transfer(&book(n), dir.path()));
    }
    assert_eq!(lib.transfers[1].group, "B");
    let mut archive = book(1);
    archive.site = Site::Local;
    archive.url = dir
        .path()
        .join("exhentai.org-1-site.original.zip")
        .to_string_lossy()
        .into_owned();
    archive.cover.clone_from(&archive.url);
    lib.record_archive(&book(1), &archive);
    assert_eq!(lib.transfer_options.archives[0].group, "B");
    let chosen = [book(1).url, book(2).url];
    assert!(!lib.move_downloads(&[book(1).url, book(99).url], "A"));
    assert_eq!(lib.transfers[0].group, "B");
    assert!(lib.move_downloads(&chosen, "A"));
    assert!(lib.order_download(&book(2).url, -1));
    let mut lib: Library = serde_json::from_slice(&serde_json::to_vec(&lib)?)?;
    assert_eq!(lib.transfers[0].gallery.url, book(2).url);
    assert_eq!(
        lib.transfers
            .iter()
            .map(|t| t.group.as_str())
            .collect::<Vec<_>>(),
        ["A", "A", "B"]
    );
    assert_eq!(
        (
            lib.transfer_options.group_columns,
            lib.transfer_options.book_columns
        ),
        (4, 2)
    );
    assert!(lib.transfer_options.archive_grid && !lib.transfer_options.grid);
    assert_eq!(lib.transfer_options.initial, DownloadTab::Archives);
    assert!(lib.rename_transfer_group("B", "Printed"));
    assert_eq!(lib.transfer_options.archives[0].group, "Printed");
    assert!(lib.remove_transfer_group("Printed"));
    assert_eq!(lib.transfer_options.archives[0].group, "");
    assert_eq!(lib.transfer_options.archive_group, "");
    Ok(())
}

#[test]
fn equal_group_policy_rate_windows_and_quality_are_independent() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut lib = Library::default();
    let mut queue = TransferQueue::default();
    lib.transfer_options.original = true;
    lib.transfer_options.timeout = 15;
    lib.transfer_options.parallel_equal = false;
    lib.transfer_options.zip_workers = 1;
    for id in 1..=3 {
        assert!(lib.queue_transfer(&book(id), dir.path()));
    }
    lib.transfer_options.original = false;
    lib.transfer_options.timeout = 60;
    assert!(lib.add_transfer_group("other"));
    assert!(lib.move_transfer(&book(3).url, "other"));
    let (job, control) = queue.next(&mut lib).unwrap();
    assert_eq!(job.plan.timeout, 15);
    assert_eq!(queue.next(&mut lib).unwrap().0.gallery.url, book(3).url);
    assert!(queue.next(&mut lib).is_none());
    let state = net::run_download_with(
        &job,
        &control,
        &[],
        |n, original| {
            assert!(original);
            assert!(net::transfer_deadline(Duration::from_secs(25))? <= Duration::from_secs(15));
            page(n)
        },
        |_| {},
    );
    assert_eq!(state, TransferState::Completed);
    assert_eq!(
        net::transfer_deadline(Duration::from_secs(25))?,
        Duration::from_secs(25)
    );
    let mut window = ImageWindow::default();
    for (now, wait) in [(0, 0), (1, 0), (2, 8), (10, 0), (10, 1), (11, 0)] {
        assert_eq!(
            window.reserve(Duration::from_secs(now), 2, 10),
            Duration::from_secs(wait)
        );
    }
    Ok(())
}

#[test]
fn repair_redownload_cancel_and_retry_preserve_the_previous_copy() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let g = book(5);
    let mut lib = Library::default();
    let mut queue = TransferQueue::default();
    assert!(lib.queue_transfer(&g, dir.path()));
    let (job, control) = queue.next(&mut lib).unwrap();
    let state = net::run_download_with(
        &job,
        &control,
        &[],
        |n, _| {
            if n == 2 {
                bail!("network failure")
            } else {
                page(n)
            }
        },
        |done| queue.progress(&mut lib, &g.url, done),
    );
    assert!(matches!(state, TransferState::Failed(_)));
    queue.finish(&mut lib, &g.url, state);
    assert!(queue.act(&mut lib, &g.url, TransferAction::Retry));
    let (job, control) = queue.next(&mut lib).unwrap();
    let mut fetched = vec![];
    let state = net::run_download_with(
        &job,
        &control,
        &[],
        |n, _| {
            fetched.push(n);
            page(n)
        },
        |_| {},
    );
    assert_eq!(state, TransferState::Completed);
    queue.finish(&mut lib, &g.url, state);
    assert_eq!(fetched, [2, 3]);
    let target = net::archive_path(&g, dir.path())?;
    let old = fs::read(&target)?;
    assert!(!lib.redownload(&g.url, Some(4)));
    assert!(lib.redownload(&g.url, None));
    let (job, control) = queue.next(&mut lib).unwrap();
    let state = net::run_download_with(
        &job,
        &control,
        &[],
        |n, _| page(n + 6),
        |n| {
            if n == 2 {
                assert!(queue.act(&mut lib, &g.url, TransferAction::Cancel));
            }
        },
    );
    queue.finish(&mut lib, &g.url, state);
    assert_eq!(fs::read(&target)?, old);
    assert!(lib.redownload(&g.url, Some(2)));
    let (job, control) = queue.next(&mut lib).unwrap();
    let state = net::run_download_with(
        &job,
        &control,
        &[],
        |n, _| {
            assert_eq!(n, 2);
            page(8)
        },
        |_| {},
    );
    assert_eq!(state, TransferState::Completed);
    for n in 1..=3 {
        assert_eq!(
            net::read_page(&g, n, dir.path())?,
            page(if n == 2 { 8 } else { n })?
        );
    }
    Ok(())
}

#[test]
fn upgrade_reuses_reordered_pages_and_migrates_the_reading_record_once() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut old = book(1);
    old.tags.push(Tag::new("local", "notes"));
    let new = book(2);
    let mut lib = Library::default();
    lib.read(&old, 2);
    lib.opened.insert(old.url.clone(), 1_700_000_000);
    lib.favorites.push(old.url.clone());
    lib.later.push(old.url.clone());
    let mut queue = TransferQueue::default();
    assert!(lib.queue_transfer(&old, dir.path()));
    let (job, control) = queue.next(&mut lib).unwrap();
    let state = net::run_transfer(&job, &control, page, |_| {});
    queue.finish(&mut lib, &old.url, state);
    assert!(lib.queue_upgrade(&old.url, &new));
    assert!(!lib.queue_upgrade(&old.url, &new));
    assert!(lib.version_in_use(&old.url));
    assert!(!queue.act(&mut lib, &old.url, TransferAction::Dismiss));
    let (job, control) = queue.next(&mut lib).unwrap();
    let from = r#"<div id="gdt"><a href="/s/x/1-1"><div data-orghash="aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"></div></a><a href="/s/y/1-2"><div data-orghash="bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"></div></a></div>"#;
    let to = from.replace("1-1", "2-3").replace("1-2", "2-1");
    let reuse = net::reuse_pages(&old, &new, &[from], &[&to]);
    let state = net::run_download_with(
        &job,
        &control,
        &reuse,
        |n, _| {
            assert_eq!(n, 2);
            page(9)
        },
        |_| {},
    );
    assert_eq!(state, TransferState::Completed);
    queue.finish(&mut lib, &new.url, state);
    assert_eq!(lib.entries.len(), 1);
    assert_eq!(lib.transfers.len(), 1);
    assert_eq!(lib.history, std::slice::from_ref(&new.url));
    assert_eq!(lib.favorites, lib.history);
    assert_eq!(lib.later, lib.history);
    assert_eq!(lib.progress[&new.url], 2);
    assert_eq!(lib.opened[&new.url], 1_700_000_000);
    assert!(!lib.opened.contains_key(&old.url));
    assert!(lib.entries[0].tags.contains(&Tag::new("local", "notes")));
    for (n, expected) in [(1, 2), (2, 9), (3, 1)] {
        assert_eq!(net::read_page(&new, n, dir.path())?, page(expected)?);
    }
    assert_eq!(net::read_page(&old, 1, dir.path())?, page(1)?);
    Ok(())
}

#[test]
fn removing_selected_files_never_removes_an_untracked_collision_or_other_copy() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut lib = Library::default();
    let mut queue = TransferQueue::default();
    for n in [1, 2, 3] {
        assert!(lib.queue_transfer(&book(n), dir.path()));
        let (job, control) = queue.next(&mut lib).unwrap();
        if n == 3 {
            fs::write(
                net::archive_path(&book(n), dir.path())?,
                b"someone else's ZIP",
            )?;
        }
        let state = net::run_transfer(&job, &control, page, |_| {});
        queue.finish(&mut lib, &job.gallery.url, state);
    }
    let selected = [0, 2].map(|i| DownloadMetadata::Gallery(lib.transfers[i].clone()));
    let results = net::delete_downloads(&selected, dir.path());
    assert!(results[0].1.is_ok());
    assert!(results[1].1.is_err());
    assert!(!net::archive_path(&book(1), dir.path())?.exists());
    assert_eq!(net::read_page(&book(2), 0, dir.path())?, page(1)?);
    assert_eq!(
        fs::read(net::archive_path(&book(3), dir.path())?)?,
        b"someone else's ZIP"
    );
    Ok(())
}

#[test]
fn metadata_recovery_is_idempotent_and_refresh_skips_bad_tokens_across_pages() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut lib = Library::default();
    let mut queue = TransferQueue::default();
    let g = book(1);
    lib.read(&g, 2);
    assert!(lib.queue_transfer(&g, dir.path()));
    let (job, control) = queue.next(&mut lib).unwrap();
    let state = net::run_transfer(&job, &control, page, |_| {});
    queue.finish(&mut lib, &g.url, state);
    net::save_download_metadata(
        &DownloadMetadata::Gallery(lib.transfers[0].clone()),
        dir.path(),
    )?;
    let mut archive = book(2);
    let path = dir.path().join("exhentai.org-2-site.original.zip");
    fs::copy(net::archive_path(&g, dir.path())?, &path)?;
    archive.site = Site::Local;
    archive.url = fs::canonicalize(&path)?.to_string_lossy().into_owned();
    archive.cover.clone_from(&archive.url);
    lib.record_archive(&book(2), &archive);
    net::save_download_metadata(
        &DownloadMetadata::Archive(lib.transfer_options.archives[0].clone()),
        dir.path(),
    )?;
    let raw = fs::read(&path)?;
    let mut restored = Library::default();
    assert_eq!(
        restored.recover_downloads(net::recover_downloads(dir.path())?),
        2
    );
    assert_eq!(
        restored.recover_downloads(net::recover_downloads(dir.path())?),
        0
    );
    let mut books = vec![];
    for id in 1..=52 {
        books.push(book(id));
    }
    let mut invalid = book(90);
    invalid.url = "https://exhentai.org/g/90//".into();
    books.insert(25, invalid);
    books.push(book(2));
    let mut called = vec![];
    let updates = net::refresh_downloads_with(books, |g| {
        called.push(g.url.clone());
        if g.url == book(27).url {
            bail!("expired")
        };
        let mut item = g.clone();
        item.tags = vec![Tag::new("tag", "new")];
        Ok(item)
    });
    assert_eq!(called.len(), 52);
    assert_eq!(updates.len(), 51);
    lib.apply_download_tags(&updates);
    assert_eq!(lib.progress[&g.url], 2);
    assert_eq!(
        lib.transfer_options.archives[0].book.tags,
        [Tag::new("tag", "new")]
    );
    assert_eq!(fs::read(&path)?, raw);
    assert!(
        fs::read_to_string(path.with_extension("zip.ComicInfo.xml"))?.contains("Rain &amp; Sky")
    );
    Ok(())
}
