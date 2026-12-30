use koma_restore::job::{MAX_ATTEMPTS, Summary};
use koma_restore::*;

fn page(i: u32) -> PageId {
    PageId::new("book", i, format!("{:03}.png", i + 1))
}

fn queue(n: u32) -> (Queue, Vec<JobId>) {
    let mut q = Queue::new();
    let ids = (0..n)
        .map(|i| q.enqueue(&format!("key-{i}"), &page(i), &Recipe::auto(), 1))
        .collect();
    (q, ids)
}

#[test]
fn the_visible_page_runs_first_then_queue_order() {
    let (mut q, ids) = queue(4);
    assert_eq!(q.next(), Some(ids[0]));
    q.set_visible(Some(page(2)));
    assert_eq!(q.next(), Some(ids[2]));
    let run = q.start(ids[2]).unwrap();
    q.finish(ids[2], run, "v2").unwrap();
    assert_eq!(q.next(), Some(ids[0]));
}

#[test]
fn identical_work_is_queued_once() {
    let (mut q, ids) = queue(2);
    assert_eq!(q.enqueue("key-0", &page(0), &Recipe::auto(), 2), ids[0]);
    let run = q.start(ids[0]).unwrap();
    q.finish(ids[0], run, "v").unwrap();
    assert_eq!(
        q.enqueue("key-0", &page(0), &Recipe::auto(), 3),
        ids[0],
        "a finished result is reused"
    );
    assert_eq!(q.jobs().len(), 2);
}

#[test]
fn results_from_an_old_run_are_refused() {
    let (mut q, ids) = queue(1);
    let first = q.start(ids[0]).unwrap();
    q.pause(ids[0]).unwrap();
    assert!(matches!(
        q.finish(ids[0], first, "late"),
        Err(Error::Stale { .. })
    ));
    q.resume(ids[0]).unwrap();
    let second = q.start(ids[0]).unwrap();
    assert!(matches!(
        q.finish(ids[0], first, "late"),
        Err(Error::Stale { .. })
    ));
    q.progress(ids[0], second, 0.5).unwrap();
    q.cancel(ids[0]).unwrap();
    assert!(matches!(
        q.finish(ids[0], second, "late"),
        Err(Error::Stale { .. })
    ));
    assert_eq!(q.get(ids[0]).unwrap().state, JobState::Cancelled);
}

#[test]
fn a_recipe_change_supersedes_unfinished_work_for_that_page() {
    let (mut q, ids) = queue(2);
    let new = q.enqueue("key-0b", &page(0), &Recipe::detect_only(), 1);
    assert_eq!(q.supersede(&page(0), "key-0b"), 1);
    assert_eq!(q.get(ids[0]).unwrap().state, JobState::Cancelled);
    assert_eq!(q.get(new).unwrap().state, JobState::Queued);
    assert_eq!(q.get(ids[1]).unwrap().state, JobState::Queued);
}

#[test]
fn pause_and_resume_hold_work_without_losing_it() {
    let (mut q, ids) = queue(3);
    assert_eq!(q.pause_batch(1), 3);
    assert_eq!(q.next(), None);
    assert_eq!(q.resume_batch(1), 3);
    assert_eq!(q.next(), Some(ids[0]));
    q.held = true;
    assert_eq!(q.next(), None);
    q.held = false;
    assert!(q.start(ids[0]).is_ok());
    assert!(
        matches!(q.start(ids[0]), Err(Error::Transition { .. })),
        "cannot start twice"
    );
}

#[test]
fn failures_retry_a_bounded_number_of_times_then_wait() {
    let (mut q, ids) = queue(1);
    for attempt in 1..=MAX_ATTEMPTS {
        let run = q.start(ids[0]).unwrap();
        q.fail(ids[0], run, "gpu out of memory", true).unwrap();
        let expect_final = attempt == MAX_ATTEMPTS;
        assert_eq!(
            matches!(q.get(ids[0]).unwrap().state, JobState::Failed { .. }),
            expect_final
        );
    }
    assert_eq!(q.next(), None);
}

#[test]
fn retry_failed_only_requeues_failures() {
    let (mut q, ids) = queue(3);
    let r0 = q.start(ids[0]).unwrap();
    q.finish(ids[0], r0, "v0").unwrap();
    let r1 = q.start(ids[1]).unwrap();
    q.fail(ids[1], r1, "worker crashed", false).unwrap();
    q.cancel(ids[2]).unwrap();
    assert_eq!(q.retry_failed(Some(1)), 1);
    assert_eq!(
        q.get(ids[0]).unwrap().state,
        JobState::Done {
            variant: "v0".into()
        }
    );
    assert_eq!(q.get(ids[1]).unwrap().state, JobState::Queued);
    assert_eq!(q.get(ids[2]).unwrap().state, JobState::Cancelled);
    assert_eq!(q.retry_failed(None), 0, "nothing else failed");
}

#[test]
fn a_restart_requeues_interrupted_work_and_keeps_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("jobs.json");
    let (mut q, ids) = queue(3);
    let r0 = q.start(ids[0]).unwrap();
    q.finish(ids[0], r0, "v0").unwrap();
    let r1 = q.start(ids[1]).unwrap();
    q.progress(ids[1], r1, 0.4).unwrap();
    q.save(&path).unwrap();

    let (mut back, reconciled) = Queue::load(&path).unwrap();
    assert_eq!(reconciled, 1);
    assert_eq!(back.get(ids[1]).unwrap().state, JobState::Queued);
    assert_eq!(
        back.get(ids[0]).unwrap().state,
        JobState::Done {
            variant: "v0".into()
        }
    );
    // The pre-crash run can no longer report.
    assert!(back.finish(ids[1], r1, "late").is_err());
    let r = back.start(ids[1]).unwrap();
    assert!(r > r1, "run numbers keep increasing across restarts");
    assert_eq!(
        back.summary(Some(1)),
        Summary {
            queued: 1,
            running: 1,
            done: 1,
            ..Default::default()
        }
    );
}

#[test]
fn a_missing_queue_file_is_an_empty_queue() {
    let dir = tempfile::tempdir().unwrap();
    let (q, n) = Queue::load(&dir.path().join("none.json")).unwrap();
    assert!(q.jobs().is_empty());
    assert_eq!(n, 0);
}

#[test]
fn skipped_pages_count_as_finished() {
    let (mut q, ids) = queue(1);
    let run = q.start(ids[0]).unwrap();
    q.skip(ids[0], run, "no mosaic found").unwrap();
    let s = q.summary(None);
    assert_eq!((s.skipped, s.finished(), s.total()), (1, 1, 1));
    assert_eq!(q.prune(), 1);
}
