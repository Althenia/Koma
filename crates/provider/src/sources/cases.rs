use super::*;
use crate::sources::tests::{DETAILS, GONE, QUOTE, archive, book, reply, sent};
use serde_json::json;

const START: &str =
    r#"<div id="continue"><a href="https://dl.e-hentai.org/start">Continue</a></div>"#;
const LINK: &str = r#"<div id="db"><p><a href="/file">Save</a></p></div>"#;
const META: &str = r#"{"gmetadata":[{"gid":7,"token":"abc","filesize":1000000,"posted":"10000"}]}"#;
const FUNDS: &str = r#"{"code":0,"msg":"","data":{"current_GP":70}}"#;

#[test]
fn pause_resume_keeps_progress_and_never_unlocks_twice() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let stop = AtomicBool::new(false);
    for page in [DETAILS, QUOTE, QUOTE, START, LINK] {
        reply(page);
    }
    let bytes = archive()?;
    reply(bytes.clone());
    let mut job = preview(&book(Site::Ex), Source::Archives)?.job(0, dir.path(), false)?;
    assert!(
        job.run(&stop, 2, false, |p| if matches!(p, Progress::Bytes(_)) {
            stop.store(true, Ordering::Release)
        })
        .is_err()
    );
    assert!(job.can_resume());
    assert_eq!(sent().iter().filter(|r| r.method() == "POST").count(), 1);
    stop.store(false, Ordering::Release);
    let mut extracting = false;
    let Outcome::Book(zip) = job.run(&stop, 2, false, |p| {
        extracting |= matches!(p, Progress::Extracting)
    })?
    else {
        panic!()
    };
    assert!(extracting);
    assert_eq!(fs::read(&zip.url)?, bytes);
    assert_eq!(
        local::read_page(job.pages().unwrap(), 1)?,
        local::read_page(&zip, 1)?
    );
    assert!(!job.can_resume());
    assert!(job.run(&stop, 1, false, |_| {}).is_err());
    assert!(sent().is_empty());
    Ok(())
}

#[test]
fn waiting_retries_only_the_existing_link_and_removal_needs_success() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let stop = AtomicBool::new(false);
    for page in [DETAILS, QUOTE, QUOTE, START, "Preparing"] {
        reply(page);
    }
    let mut job = preview(&book(Site::Ex), Source::Archives)?.job(1, dir.path(), false)?;
    assert!(job.run(&stop, 2, true, |_| {}).is_err());
    assert!(job.can_resume());
    sent();
    reply(LINK);
    reply(archive()?);
    let Outcome::Pages(pages) = job.run(&stop, 2, true, |_| {})? else {
        panic!()
    };
    assert_eq!(
        sent()
            .iter()
            .map(|r| r.method().as_str())
            .collect::<Vec<_>>(),
        ["GET", "GET"]
    );
    assert_eq!(fs::read_dir(dir.path())?.count(), 1);
    assert!(!local::read_page(&pages, 1)?.is_empty());
    Ok(())
}

#[test]
fn unconfirmed_unlock_and_rejected_cancellation_are_not_success_or_retryable_posts() -> Result<()> {
    for (quote, index, reason) in [(QUOTE, 0, "Unlock"), (START, 1, "cancel")] {
        let dir = tempfile::tempdir()?;
        for page in [
            DETAILS,
            quote,
            quote,
            "<div id='db'><p>Request rejected</p></div>",
        ] {
            reply(page);
        }
        let mut job = preview(&book(Site::Ex), Source::Archives)?.job(index, dir.path(), false)?;
        let error = job
            .run(&AtomicBool::new(false), 1, false, |_| {})
            .err()
            .unwrap();
        assert!(error.to_string().contains(reason), "{error}");
        assert!(!job.can_resume());
        assert_eq!(sent().iter().filter(|r| r.method() == "POST").count(), 1);
    }
    Ok(())
}

fn bot(protocol: Protocol, proxy: bool) -> Result<Bot> {
    Bot::new(protocol, "https://reader.example.org/service", proxy)
}

#[test]
fn bot_routes_are_isolated_and_daily_checkin_distinguishes_already() -> Result<()> {
    for invalid in [
        "http://reader.example.org",
        "https://u@reader.example.org",
        "https://reader.example.org/?key=x",
        "https://127.0.0.1",
        "https://e-hentai.org",
        "https://reader.example.org/#x",
    ] {
        assert!(Bot::new(Protocol::EhArBot, invalid, false).is_err());
    }
    for protocol in [Protocol::EhArBot, Protocol::ArchiveAtHome] {
        let home = protocol == Protocol::ArchiveAtHome;
        let api = bot(protocol, home)?;
        let mut days = std::collections::HashMap::new();
        assert!(api.reserve_check_in(&mut days));
        assert!(!bot(protocol, !home)?.reserve_check_in(&mut days));
        reply(if home {
            r#"{"code":0,"data":{"balance":70}}"#
        } else {
            FUNDS
        });
        assert_eq!(api.balance()?, 70);
        reply(if home {
            r#"{"code":0,"data":{"balance":80,"reward":10}}"#
        } else {
            r#"{"code":0,"data":{"current_GP":80,"get_GP":10}}"#
        });
        assert_eq!(
            api.check_in()?,
            CheckIn::Received {
                reward: 10,
                balance: 80
            }
        );
        reply(r#"{"code":7}"#);
        assert_eq!(api.check_in()?, CheckIn::Already);
        let requests = sent();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[0].method(), if home { "GET" } else { "POST" });
        assert!(requests[0].uri().path().ends_with("/balance"));
        assert!(requests[1].uri().path().ends_with("/checkin"));
        for req in requests {
            assert_eq!(req.extensions().get::<BotRoute>(), Some(&BotRoute(home)));
            assert!(!req.headers().contains_key("cookie"));
            assert!(req.uri().query().is_none());
            if home {
                assert_eq!(req.headers()["authorization"], "Bearer synthetic");
                assert!(req.body().is_empty());
            } else {
                assert_eq!(
                    serde_json::from_slice::<Value>(req.body())?,
                    json!({"apikey":"synthetic"})
                );
            }
        }
    }
    Ok(())
}

#[test]
fn bot_quote_is_metadata_only_until_confirmed_and_resolution_never_forwards_secrets() -> Result<()>
{
    for home in [true, false] {
        let dir = tempfile::tempdir()?;
        let funds = if home {
            r#"{"code":0,"data":{"balance":70}}"#
        } else {
            FUNDS
        };
        let api = bot(
            if home {
                Protocol::ArchiveAtHome
            } else {
                Protocol::EhArBot
            },
            true,
        )?;
        reply(META);
        reply(funds);
        let list = api.preview(&book(Site::Ex))?;
        assert!(list.balance().contains("70 GP"));
        assert!(list.offers()[0].detail.contains("63 GP"));
        let initial = sent();
        assert_eq!(initial.len(), 2);
        assert_eq!(initial[0].uri(), "https://api.e-hentai.org/api.php");
        assert_eq!(
            serde_json::from_slice::<Value>(initial[0].body())?,
            json!({"method":"gdata","gidlist":[[7,"abc"]],"namespace":1})
        );
        reply(META);
        reply(funds);
        reply(r#"{"code":0,"data":{"archive_url":"https://dl.e-hentai.org/file"}}"#);
        reply(archive()?);
        assert!(matches!(
            list.authorize(0, dir.path(), &AtomicBool::new(false), |_| {})?,
            Outcome::Book(_)
        ));
        let requests = sent();
        assert_eq!(requests.len(), 4);
        let expected = if home {
            json!({"gallery_id":"7","gallery_key":"abc","force":false})
        } else {
            json!({"gid":7,"token":"abc","apikey":"synthetic","force_resolve":false})
        };
        assert_eq!(
            serde_json::from_slice::<Value>(requests[2].body())?,
            expected
        );
        assert!(!requests[2].headers().contains_key("cookie"));
        assert!(requests[3].headers().is_empty());
        assert!(requests[3].body().is_empty());
    }
    Ok(())
}

#[test]
fn bot_rejections_do_not_fallback_or_repeat_and_changed_cost_stops_before_resolve() -> Result<()> {
    let api = bot(Protocol::EhArBot, false)?;
    assert!(api.preview(&book(Site::Nh)).is_err());
    for (code, reason) in [
        (1, "input"),
        (2, "credential"),
        (3, "banned"),
        (4, "gallery"),
        (5, "funds"),
        (6, "resolve"),
        (99, "service"),
    ] {
        reply(json!({"code":code,"msg":"private detail"}).to_string());
        let e = api.balance().unwrap_err().to_string();
        assert!(e.contains(reason) && !e.contains("private"), "{e}");
        assert_eq!(sent().len(), 1);
    }
    for changed in [false, true] {
        let dir = tempfile::tempdir()?;
        reply(META);
        reply(FUNDS);
        let list = api.preview(&book(Site::Ex))?;
        sent();
        reply(if changed {
            META.replace("1000000", "900000")
        } else {
            META.to_owned()
        });
        reply(FUNDS);
        if !changed {
            reply(r#"{"code":3}"#);
        }
        let mut job = list.job(0, dir.path(), false)?;
        assert!(job.run(&AtomicBool::new(false), 1, false, |_| {}).is_err());
        assert!(!job.can_resume());
        assert_eq!(sent().len(), if changed { 2 } else { 3 });
    }
    Ok(())
}

#[test]
fn archive_queue_pauses_one_or_all_and_only_resumes_eligible_work() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut queue = ArchiveQueue::default();
    for id in 1..=3 {
        let mut g = book(Site::Nh);
        g.url = format!("https://nhentai.net/g/{id}/");
        queue.add(
            preview(&g, Source::Archives)?.job(0, dir.path(), false)?,
            false,
        )?;
        assert!(
            queue
                .add(
                    preview(&g, Source::Archives)?.job(0, dir.path(), false)?,
                    false
                )
                .is_err()
        );
    }
    let mut first = queue.next_job(1).unwrap();
    assert!(queue.next_job(1).is_none());
    let second = queue.next_job(2).unwrap();
    queue.pause(Some(first.id));
    assert!(first.stopped());
    assert!(!second.stopped());
    let result = first.run(2, |_| {});
    assert!(result.is_err());
    queue.finish(first, result);
    queue.pause(None);
    assert!(second.stopped());
    assert!(queue.next_job(2).is_none());
    queue.cancel(second.id);
    queue.finish(second, Err(anyhow::anyhow!("Stopped")));
    queue.resume(None);
    assert!(queue.next_job(2).is_some());
    assert!(queue.next_job(2).is_some());
    assert!(queue.next_job(3).is_none());
    assert!(sent().is_empty());
    Ok(())
}

#[test]
fn interrupted_jobs_restore_for_review_without_replaying_a_provider_action() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut queue = ArchiveQueue::default();
    let g = book(Site::Nh);
    for book in [g.clone(), g] {
        queue.restore(KeptArchive {
            book,
            offer: "ZIP".into(),
            link: None,
            opened: false,
            paid: false,
            saved: None,
            pages: None,
        });
    }
    assert_eq!(queue.entries().len(), 1);
    queue.resume(None);
    assert!(queue.next_job(1).is_none());
    assert_eq!(queue.entries()[0].state, JobState::Review);
    queue.cancel(queue.entries()[0].id);
    assert!(queue.entries().is_empty());
    assert_eq!(fs::read_dir(dir.path())?.count(), 0);
    assert!(sent().is_empty());
    Ok(())
}

#[test]
fn malformed_or_unsafe_pages_never_publish_and_retry_does_not_issue_another_link() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let stop = AtomicBool::new(false);
    let mut job = preview(&book(Site::Nh), Source::Archives)?.job(0, dir.path(), false)?;
    reply(r#"{"url":"https://files.nhentai.net/a.zip","expires_at":9999999999}"#);
    for name in ["../outside.png", "1.png"] {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file(name, zip::write::SimpleFileOptions::default())?;
        zip.write_all(b"not an image")?;
        reply(zip.finish()?.into_inner());
        assert!(job.run(&stop, 2, true, |_| {}).is_err());
        assert!(
            fs::read_dir(dir.path())?.all(|e| e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with('.'))
        );
    }
    reply(archive()?);
    assert!(matches!(
        job.run(&stop, 2, false, |_| {})?,
        Outcome::Book(_)
    ));
    assert_eq!(sent().iter().filter(|r| r.method() == "POST").count(), 1);
    Ok(())
}

#[test]
fn extraction_stop_keeps_staged_bytes_without_publishing_incomplete_pages() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let stop = AtomicBool::new(false);
    let mut job = preview(&book(Site::Nh), Source::Archives)?.job(0, dir.path(), false)?;
    reply(r#"{"url":"https://files.nhentai.net/a.zip","expires_at":9999999999}"#);
    let bytes = archive()?;
    reply(bytes.clone());
    assert!(
        job.run(&stop, 1, true, |p| if matches!(p, Progress::Extracting) {
            stop.store(true, Ordering::Release)
        })
        .is_err()
    );
    assert!(
        fs::read_dir(dir.path())?.all(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with('.'))
    );
    assert_eq!(sent().len(), 2);
    stop.store(false, Ordering::Release);
    let Outcome::Book(saved) = job.run(&stop, 2, false, |_| {})? else {
        panic!()
    };
    assert_eq!(fs::read(saved.url)?, bytes);
    assert!(sent().is_empty());
    Ok(())
}

#[test]
fn account_change_retains_every_job_but_never_replays_authorization() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut queue = ArchiveQueue::default();
    for id in 1..=3 {
        let mut g = book(Site::Nh);
        g.url = format!("https://nhentai.net/g/{id}/");
        queue.add(
            preview(&g, Source::Archives)?.job(0, dir.path(), false)?,
            false,
        )?;
    }
    let mut running = queue.next_job(1).unwrap();
    queue.pause(Some(queue.entries()[1].id));
    queue.account_changed();
    assert!(queue.busy());
    assert!(running.stopped());
    let result = running.run(1, |_| {});
    queue.finish(running, result);
    queue.resume(None);
    assert!(!queue.busy());
    assert_eq!(queue.entries().len(), 3);
    assert!(queue.entries().iter().all(|e| e.state == JobState::Review));
    assert!(queue.next_job(2).is_none());
    assert!(sent().is_empty());
    Ok(())
}

#[test]
fn paid_session_cannot_resume_under_a_different_login() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for page in [DETAILS, QUOTE, QUOTE, START, "Preparing"] {
        reply(page);
    }
    let mut job = preview(&book(Site::Ex), Source::Archives)?.job(0, dir.path(), false)?;
    let stop = AtomicBool::new(false);
    assert!(job.run(&stop, 2, false, |_| {}).is_err());
    assert_eq!(sent().iter().filter(|r| r.method() == "POST").count(), 1);
    tests::change_login();
    assert!(job.run(&stop, 2, false, |_| {}).is_err());
    assert!(!job.can_resume());
    assert!(sent().is_empty());
    Ok(())
}

#[test]
fn a_site_archive_carries_the_tags_when_asked_and_keeps_its_pages() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut book = book(Site::Nh);
    book.tags = vec![koma_domain::Tag::new("artist", "Mio Arai")];
    reply(r#"{"url":"https://files.nhentai.net/a.zip","expires_at":9999999999}"#);
    reply(archive()?);
    let mut job = preview(&book, Source::Archives)?.job(0, dir.path(), true)?;
    let Outcome::Book(saved) = job.run(&AtomicBool::new(false), 0, false, |_| {})? else {
        panic!()
    };
    let mut zip = zip::ZipArchive::new(fs::File::open(&saved.url)?)?;
    let mut info = String::new();
    zip.by_name("ComicInfo.xml")?.read_to_string(&mut info)?;
    assert!(info.contains("<Title>Rain</Title>") && info.contains("<Writer>mio arai</Writer>"));
    assert_eq!(local::import(Path::new(&saved.url))?.pages, 1);
    assert!(!local::read_page(&saved, 1)?.is_empty());
    sent();
    Ok(())
}

#[test]
fn the_preferred_archive_size_picks_the_matching_offer() -> Result<()> {
    reply(DETAILS);
    reply(QUOTE);
    let list = preview(&book(Site::Ex), Source::Archives)?;
    assert_eq!(list.preferred(true), Some(0));
    assert_eq!(list.preferred(false), Some(1));
    assert_eq!(list.offers()[0].archive_price(), Some("12 GP"));
    assert_eq!(
        list.offers()[0].authorization(),
        "Authorize {price} and download"
    );
    assert_eq!(list.offers()[1].authorization(), "Download site archive");
    assert_eq!(list.offers()[2].archive_price(), None);
    sent();
    Ok(())
}

fn interrupted(queue: &mut ArchiveQueue) {
    queue.restore(KeptArchive {
        book: book(Site::Ex),
        offer: "Original archive".into(),
        link: None,
        opened: false,
        paid: false,
        saved: None,
        pages: None,
    });
}

fn quote_of(queue: &mut ArchiveQueue, page: &str) -> Result<u64> {
    let (id, g) = queue.next_quote().context("nothing to quote")?;
    reply(DETAILS);
    reply(page);
    queue.quoted(id, preview(&g, Source::Archives), false);
    sent();
    Ok(id)
}

fn posts(requests: &[Request<Vec<u8>>]) -> usize {
    requests.iter().filter(|r| r.method() == "POST").count()
}

#[test]
fn one_yes_pays_once_and_a_restart_never_pays_again() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut queue = ArchiveQueue::default();
    interrupted(&mut queue);
    let id = quote_of(&mut queue, QUOTE)?;
    let ask = Ask::Pay("12 GP".into());
    assert_eq!(queue.entries()[0].ask(), Some(&ask));
    assert!(queue.pay(id, &ask, dir.path(), false, |_| Ok(()))?);
    assert!(!queue.pay(id, &ask, dir.path(), false, |_| Ok(()))?);
    let mut task = queue.next_job(2).context("paid job")?;
    assert!(queue.next_job(2).is_none());
    for page in [QUOTE, START, "Preparing"] {
        reply(page);
    }
    let result = task.run(1, |_| {});
    assert_eq!(posts(&sent()), 1);

    let mut restarted = ArchiveQueue::default();
    for kept in queue.kept() {
        restarted.restore(kept);
    }
    let id = restarted.entries()[0].id;
    assert_eq!(restarted.entries()[0].state, JobState::Review);
    assert!(!restarted.pay(id, &ask, dir.path(), false, |_| Ok(()))?);
    assert!(restarted.next_job(2).is_none());
    let open = format!("{START}{QUOTE}");
    let id = quote_of(&mut restarted, &open)?;
    assert_eq!(restarted.entries()[0].ask(), Some(&Ask::GoOn));
    assert!(!restarted.pay(id, &ask, dir.path(), false, |_| Ok(()))?);
    queue.finish(task, result);
    Ok(())
}

#[test]
fn a_changed_price_is_shown_before_anything_is_paid() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut queue = ArchiveQueue::default();
    interrupted(&mut queue);
    let id = quote_of(&mut queue, QUOTE)?;
    let seen = Ask::Pay("12 GP".into());
    assert!(queue.pay(id, &seen, dir.path(), false, |_| Ok(()))?);
    let dearer = QUOTE.replace("12 GP", "380 GP");
    let mut task = queue.next_job(1).context("paid job")?;
    reply(dearer.clone());
    let result = task.run(1, |_| {});
    queue.finish(task, result);
    assert_eq!(posts(&sent()), 0);
    assert_eq!(queue.entries()[0].state, JobState::Review);
    let id = quote_of(&mut queue, &dearer)?;
    assert_eq!(queue.entries()[0].ask(), Some(&Ask::Pay("380 GP".into())));
    assert!(!queue.pay(id, &seen, dir.path(), false, |_| Ok(()))?);
    assert!(queue.next_job(1).is_none());
    Ok(())
}

#[test]
fn an_expired_link_asks_for_a_yes_instead_of_retrying() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut queue = ArchiveQueue::default();
    for page in [DETAILS, QUOTE] {
        reply(page);
    }
    let job = preview(&book(Site::Ex), Source::Archives)?.job(0, dir.path(), false)?;
    queue.add(job, false)?;
    let mut task = queue.next_job(1).context("job")?;
    for page in [QUOTE, START, GONE] {
        reply(page);
    }
    let result = task.run(1, |_| {});
    queue.finish(task, result);
    assert_eq!(posts(&sent()), 1);
    assert_eq!(queue.entries()[0].state, JobState::Review);
    queue.resume(Some(queue.entries()[0].id));
    assert!(queue.next_job(1).is_none());
    quote_of(&mut queue, QUOTE)?;
    assert_eq!(queue.entries()[0].ask(), Some(&Ask::Pay("12 GP".into())));
    Ok(())
}

#[test]
fn a_copied_torrent_survives_a_restart_beside_the_archive_task() {
    let mut queue = ArchiveQueue::default();
    interrupted(&mut queue);
    queue.keep_torrent(book(Site::Ex), "magnet:?xt=urn:btih:one".into());
    queue.keep_torrent(book(Site::Ex), "magnet:?xt=urn:btih:two".into());
    let mut restarted = ArchiveQueue::default();
    for kept in queue.kept() {
        restarted.restore(kept);
    }
    assert_eq!(restarted.entries().len(), 2);
    let torrent = restarted.entries().iter().find(|e| e.link.is_some());
    assert_eq!(
        torrent.and_then(|e| e.link.as_deref()),
        Some("magnet:?xt=urn:btih:two")
    );
    assert!(restarted.next_job(1).is_none());
}

#[test]
fn a_crash_between_paying_and_the_answer_asks_the_site_and_pays_nothing() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut queue = ArchiveQueue::default();
    interrupted(&mut queue);
    let id = quote_of(&mut queue, QUOTE)?;
    let ask = Ask::Pay("12 GP".into());
    let mut disk = vec![];
    assert!(queue.pay(id, &ask, dir.path(), false, |kept| {
        assert!(sent().is_empty());
        disk = serde_json::to_vec(kept)?;
        Ok(())
    })?);
    let mut task = queue.next_job(1).context("paid job")?;
    for page in [QUOTE, START, "Preparing"] {
        reply(page);
    }
    let mut steps = vec![];
    assert!(task.run(1, |step| steps.push(step)).is_err());
    assert_eq!(posts(&sent()), 1);
    for step in steps {
        queue.progress(id, step);
    }
    assert!(queue.kept()[0].paid);
    for record in [disk, serde_json::to_vec(&queue.kept())?] {
        let mut after = ArchiveQueue::default();
        for kept in serde_json::from_slice::<Vec<KeptArchive>>(&record)? {
            after.restore(kept);
        }
        assert_eq!(after.entries()[0].state, JobState::Review);
        after.resume(None);
        assert!(after.next_job(1).is_none());
        assert!(sent().is_empty());
        quote_of(&mut after, &format!("{START}{QUOTE}"))?;
        assert_eq!(after.entries()[0].ask(), Some(&Ask::GoOn));
    }
    Ok(())
}

#[test]
fn nothing_is_paid_when_the_record_cannot_be_written() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut queue = ArchiveQueue::default();
    interrupted(&mut queue);
    let id = quote_of(&mut queue, QUOTE)?;
    let ask = Ask::Pay("12 GP".into());
    let refused = queue.pay(id, &ask, dir.path(), false, |_| bail!("disk full"));
    assert!(refused.is_err());
    assert!(queue.next_job(1).is_none());
    assert_eq!(queue.entries()[0].state, JobState::Review);
    assert!(sent().is_empty());
    Ok(())
}

#[test]
fn a_torrent_row_says_opened_only_when_the_system_took_the_link() {
    let link = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567";
    for (accepted, now, after_restart) in [
        (
            true,
            "Opened in your torrent app",
            "Opened in your torrent app",
        ),
        (
            false,
            "No torrent app found. The link is copied.",
            "Torrent link kept",
        ),
    ] {
        let mut queue = ArchiveQueue::default();
        queue.keep_torrent(book(Site::Ex), link.into());
        let mut handed = vec![];
        let answer = open_torrent(link, |given| {
            handed.push(given.to_owned());
            accepted
        });
        queue.torrent_opened(link, answer);
        assert_eq!(handed, [link]);
        assert_eq!(queue.entries()[0].message, now);
        let mut restarted = ArchiveQueue::default();
        for kept in queue.kept() {
            restarted.restore(kept);
        }
        assert_eq!(restarted.entries()[0].message, after_restart);
        assert!(restarted.next_job(1).is_none());
    }
    for other in [
        "https://exhentai.org/a.torrent",
        "magnet:?xt=urn:btih:short",
        "-a Calculator",
    ] {
        assert!(!open_torrent(other, |_| panic!("handed over {other}")));
    }
}
