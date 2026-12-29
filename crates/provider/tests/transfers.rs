use anyhow::{Result, bail};
use image::{DynamicImage, ImageFormat};
use koma_domain::{Gallery, Library, Site, TransferAction, TransferQueue, TransferState};
use koma_provider::{archive_from_pages, archive_path, read_page, run_transfer};
use std::{fs, io::Cursor, sync::Barrier};

fn book(id: usize) -> Gallery {
    Gallery {
        site: Site::Nh,
        url: format!("https://nhentai.net/g/{id}/"),
        title: "雨".into(),
        cover: String::new(),
        pages: 3,
        tags: vec![],
    }
}

fn page(n: usize) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    let format = [ImageFormat::WebP, ImageFormat::Jpeg, ImageFormat::Png][n - 1];
    DynamicImage::new_rgb8(n as u32, 4).write_to(&mut out, format)?;
    Ok(out.into_inner())
}

#[test]
fn two_workers_share_the_queue_and_resuming_an_idle_job_starts_it() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut lib = Library::default();
    let mut queue = TransferQueue::default();
    for id in 1..=3 {
        assert!(lib.queue_transfer(&book(id), dir.path()));
        assert!(!lib.queue_transfer(&book(id), dir.path()));
    }
    lib.png = true;
    let first = queue.next(&mut lib).unwrap();
    let second = queue.next(&mut lib).unwrap();
    assert_eq!(first.0.gallery.url, book(1).url);
    assert_eq!(second.0.gallery.url, book(2).url);
    assert!(queue.next(&mut lib).is_none());
    assert_eq!(lib.transfers[2].state, TransferState::Queued);
    assert!(queue.act(&mut lib, &book(3).url, TransferAction::Pause));
    let barrier = Barrier::new(2);
    std::thread::scope(|scope| {
        let workers = [first, second].map(|(job, control)| {
            let both = &barrier;
            scope.spawn(move || {
                let result = run_transfer(
                    &job,
                    &control,
                    |n| {
                        if n == 1 {
                            both.wait();
                        }
                        page(n)
                    },
                    |_| {},
                );
                (job.gallery.url, result)
            })
        });
        for worker in workers {
            let (url, result) = worker.join().unwrap();
            assert_eq!(result, TransferState::Completed);
            queue.finish(&mut lib, &url, result);
        }
    });
    assert!(queue.next(&mut lib).is_none());
    assert!(queue.act(&mut lib, &book(3).url, TransferAction::Resume));
    let (third, control) = queue.next(&mut lib).unwrap();
    assert!(!third.png);
    let result = run_transfer(&third, &control, page, |_| {});
    assert_eq!(result, TransferState::Completed);
    queue.finish(&mut lib, &third.gallery.url, result);
    assert_eq!(lib.transfers[2].done, 3);
    assert_eq!(read_page(&book(3), 0, dir.path())?, page(1)?);
    assert!(!queue.act(&mut lib, &book(3).url, TransferAction::Cancel));
    assert!(queue.act(&mut lib, &book(3).url, TransferAction::Dismiss));
    lib.remove(&book(3).url);
    assert_eq!(read_page(&book(3), 3, dir.path())?, page(3)?);
    Ok(())
}

#[test]
fn pause_keeps_verified_pages_and_groups_across_a_manual_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let g = book(1);
    let mut lib = Library {
        png: true,
        ..Library::default()
    };
    assert!(lib.add_transfer_group("Shelf"));
    assert!(!lib.add_transfer_group(" shelf "));
    assert!(lib.add_transfer_group("日本語"));
    assert!(lib.queue_transfer(&g, dir.path()));
    assert!(lib.move_transfer(&g.url, "Shelf"));
    assert!(lib.rename_transfer_group("Shelf", "Fiction"));
    assert!(lib.reorder_transfer_group("日本語", -1));
    assert_eq!(lib.transfer_options.groups, ["日本語", "Fiction"]);
    lib.transfer_options.manual = true;
    let mut queue = TransferQueue::default();
    let (job, control) = queue.next(&mut lib).unwrap();
    let mut fetched = vec![];
    let state = run_transfer(
        &job,
        &control,
        |n| {
            fetched.push(n);
            page(n)
        },
        |n| {
            queue.progress(&mut lib, &g.url, n);
            if n == 1 {
                assert!(queue.act(&mut lib, &g.url, TransferAction::Pause));
            }
        },
    );
    assert_eq!(state, TransferState::Paused);
    assert_eq!(fetched, [1]);
    queue.finish(&mut lib, &g.url, state);
    assert!(!archive_path(&g, dir.path())?.exists());
    assert!(lib.queue_transfer(&book(2), dir.path()));
    let mut lib: Library = serde_json::from_slice(&serde_json::to_vec(&lib)?)?;
    let mut queue = TransferQueue::default();
    lib.restore_transfers();
    assert!(queue.next(&mut lib).is_none());
    assert_eq!(lib.transfers[0].group, "Fiction");
    assert_eq!(lib.transfers[0].done, 1);
    assert!(lib.remove_transfer_group("Fiction"));
    assert_eq!(lib.transfers[0].group, "");
    assert!(queue.act(&mut lib, &g.url, TransferAction::Resume));
    let (job, control) = queue.next(&mut lib).unwrap();
    let state = run_transfer(
        &job,
        &control,
        |n| {
            fetched.push(n);
            page(n)
        },
        |_| {},
    );
    assert_eq!(state, TransferState::Completed);
    assert_eq!(fetched, [1, 2, 3]);
    assert_eq!(fs::read_dir(dir.path())?.count(), 1);
    let path = archive_path(&g, dir.path())?;
    let archive = zip::ZipArchive::new(fs::File::open(path)?)?;
    assert_eq!(
        archive.file_names().collect::<Vec<_>>(),
        ["0001.png", "0002.jpg", "0003.png", "ComicInfo.xml"]
    );
    let cover = read_page(&g, 0, dir.path())?;
    assert_eq!(image::guess_format(&cover)?, ImageFormat::Png);
    assert_eq!(image::load_from_memory(&cover)?.width(), 1);
    assert_eq!(cover, read_page(&g, 1, dir.path())?);
    for n in 2..=3 {
        assert_eq!(read_page(&g, n, dir.path())?, page(n)?);
    }
    Ok(())
}

#[test]
fn interrupted_active_job_reconciles_a_published_archive_and_does_not_fetch_again() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let g = book(1);
    let mut lib = Library::default();
    assert!(lib.queue_transfer(&g, dir.path()));
    let (job, signal) = TransferQueue::default().next(&mut lib).unwrap();
    let snapshot = serde_json::to_vec(&lib)?;
    assert_eq!(
        run_transfer(&job, &signal, page, |_| {}),
        TransferState::Completed
    );
    let mut recovered: Library = serde_json::from_slice(&snapshot)?;
    recovered.restore_transfers();
    let (job, signal) = TransferQueue::default().next(&mut recovered).unwrap();
    assert_eq!(
        run_transfer(&job, &signal, |_| panic!("refetch"), |_| {}),
        TransferState::Completed
    );
    assert_eq!(read_page(&g, 2, dir.path())?, page(2)?);
    Ok(())
}

#[test]
fn cancellation_at_finalization_or_while_paused_discards_only_partials_then_retry_succeeds()
-> Result<()> {
    let dir = tempfile::tempdir()?;
    let g = book(1);
    let mut queue = TransferQueue::default();
    let mut lib = Library::default();
    assert!(lib.queue_transfer(&g, dir.path()));
    for (at, action) in [(1, TransferAction::Pause), (3, TransferAction::Cancel)] {
        let (job, control) = queue.next(&mut lib).unwrap();
        let state = run_transfer(&job, &control, page, |n| {
            if n == at {
                assert!(queue.act(&mut lib, &g.url, action));
            }
        });
        queue.finish(&mut lib, &g.url, state);
        if action == TransferAction::Pause {
            assert!(queue.act(&mut lib, &g.url, TransferAction::Cancel));
            let (job, control) = queue.next(&mut lib).unwrap();
            let state = run_transfer(&job, &control, |_| panic!("fetch after cancel"), |_| {});
            queue.finish(&mut lib, &g.url, state);
        }
        assert_eq!(lib.transfers[0].state, TransferState::Cancelled);
        assert_eq!(fs::read_dir(dir.path())?.count(), 0);
        assert!(queue.act(&mut lib, &g.url, TransferAction::Retry));
        assert!(!queue.act(&mut lib, &g.url, TransferAction::Retry));
    }
    let (job, control) = queue.next(&mut lib).unwrap();
    let state = run_transfer(
        &job,
        &control,
        |n| if n == 2 { bail!("timed out") } else { page(n) },
        |_| {},
    );
    assert!(matches!(&state, TransferState::Failed(message) if message.contains("timed out")));
    queue.finish(&mut lib, &g.url, state);
    assert_eq!(fs::read_dir(dir.path())?.count(), 0);
    assert!(queue.act(&mut lib, &g.url, TransferAction::Retry));
    let (job, control) = queue.next(&mut lib).unwrap();
    assert_eq!(
        run_transfer(&job, &control, page, |_| {}),
        TransferState::Completed
    );
    assert_eq!(read_page(&g, 0, dir.path())?, page(1)?);
    Ok(())
}

#[test]
fn malformed_zip_and_unwritable_destination_do_not_trigger_replacement() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let g = book(1);
    let path = archive_path(&g, dir.path())?;
    fs::write(&path, b"not a zip")?;
    assert!(read_page(&g, 0, dir.path()).is_err());
    for destination in [dir.path(), path.as_path()] {
        assert!(
            archive_from_pages(
                &g,
                destination,
                false,
                |_| panic!("unexpected fetch"),
                |_| Ok(())
            )
            .is_err()
        );
    }
    assert_eq!(fs::read(&path)?, b"not a zip");
    Ok(())
}

#[test]
fn cancellation_survives_restart_and_only_high_priority_jobs_jump_the_queue() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut lib = Library::default();
    lib.transfer_options.workers = 1;
    for id in 1..=4 {
        assert!(lib.queue_transfer(&book(id), dir.path()));
    }
    let mut queue = TransferQueue::default();
    let (job, control) = queue.next(&mut lib).unwrap();
    assert!(queue.next(&mut lib).is_none());
    assert!(queue.act(&mut lib, &book(4).url, TransferAction::TogglePriority));
    let state = run_transfer(&job, &control, page, |n| {
        if n == 1 {
            assert!(queue.act(&mut lib, &book(1).url, TransferAction::Pause));
        }
    });
    queue.finish(&mut lib, &book(1).url, state);
    assert!(queue.act(&mut lib, &book(1).url, TransferAction::Cancel));
    let mut restored: Library = serde_json::from_slice(&serde_json::to_vec(&lib)?)?;
    restored.restore_transfers();
    let (job, control) = queue.next(&mut restored).unwrap();
    let stopped = run_transfer(&job, &control, |_| panic!("cancelled"), |_| {});
    assert_eq!(stopped, TransferState::Cancelled);
    assert_eq!(fs::read_dir(dir.path())?.count(), 0);
    queue.finish(&mut restored, &job.gallery.url, stopped);
    for id in [4, 2, 3] {
        let (job, control) = queue.next(&mut restored).unwrap();
        assert_eq!(job.gallery.url, book(id).url);
        let state = run_transfer(&job, &control, page, |_| {});
        assert_eq!(state, TransferState::Completed);
        queue.finish(&mut restored, &job.gallery.url, state);
    }
    Ok(())
}

#[test]
fn read_rejects_wrong_order_and_corrupt_crc_without_touching_existing_bytes() -> Result<()> {
    use std::io::Write;
    let dir = tempfile::tempdir()?;
    let g = book(1);
    let path = archive_path(&g, dir.path())?;
    let mut zip = zip::ZipWriter::new(fs::File::create(&path)?);
    for n in [2, 1, 3] {
        zip.start_file(
            format!("{n:04}.png"),
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored),
        )?;
        zip.write_all(&page(3)?)?;
    }
    drop(zip.finish()?);
    assert!(read_page(&g, 1, dir.path()).is_err());
    let mut data = fs::read(&path)?;
    let png = page(3)?;
    let offset = data
        .windows(png.len())
        .rposition(|bytes| bytes == png)
        .unwrap();
    data[offset + png.len() - 1] ^= 1;
    fs::write(&path, &data)?;
    assert!(read_page(&g, 3, dir.path()).is_err());
    assert_eq!(fs::read(&path)?, data);
    Ok(())
}
