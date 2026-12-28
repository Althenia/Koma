use super::*;
use crate::sources::tests::{DETAILS, QUOTE, archive, book, reply, sent};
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
    let mut job = preview(&book(Site::Eh), Source::Archives)?.job(0, dir.path())?;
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
    let mut job = preview(&book(Site::Eh), Source::Archives)?.job(1, dir.path())?;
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
        let mut job = preview(&book(Site::Eh), Source::Archives)?.job(index, dir.path())?;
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
        let list = api.preview(&book(Site::Eh))?;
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
        let list = api.preview(&book(Site::Eh))?;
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
        let mut job = list.job(0, dir.path())?;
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
        queue.add(preview(&g, Source::Archives)?.job(0, dir.path())?, false)?;
        assert!(
            queue
                .add(preview(&g, Source::Archives)?.job(0, dir.path())?, false)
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
    queue.restore(g.clone(), "ZIP".into());
    queue.restore(g, "ZIP".into());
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
    let mut job = preview(&book(Site::Nh), Source::Archives)?.job(0, dir.path())?;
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
    let mut job = preview(&book(Site::Nh), Source::Archives)?.job(0, dir.path())?;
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
        queue.add(preview(&g, Source::Archives)?.job(0, dir.path())?, false)?;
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
    let mut job = preview(&book(Site::Eh), Source::Archives)?.job(0, dir.path())?;
    let stop = AtomicBool::new(false);
    assert!(job.run(&stop, 2, false, |_| {}).is_err());
    assert_eq!(sent().iter().filter(|r| r.method() == "POST").count(), 1);
    tests::change_login();
    assert!(job.run(&stop, 2, false, |_| {}).is_err());
    assert!(!job.can_resume());
    assert!(sent().is_empty());
    Ok(())
}
