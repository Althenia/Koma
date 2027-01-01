//! Per-page restoration jobs that survive restarts.
//!
//! The queue only decides what runs next and records what happened; the runtime does the work.
//! Every start hands out a run number, and a result is accepted only for the current run, so a
//! cancelled, paused or superseded run can never land a stale result.

use crate::{Error, PageId, PageMasks, Recipe, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub type JobId = u64;

/// How many times a failing job is retried automatically before it waits for a person.
pub const MAX_ATTEMPTS: u32 = 3;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum JobState {
    Queued,
    Running {
        run: u64,
        progress: f32,
    },
    Paused,
    Done {
        variant: String,
    },
    /// Nothing to do, such as reconstruction with no accepted mask.
    Skipped {
        reason: String,
    },
    Failed {
        error: String,
    },
    Cancelled,
}

impl JobState {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running { .. } => "running",
            Self::Paused => "paused",
            Self::Done { .. } => "done",
            Self::Skipped { .. } => "skipped",
            Self::Failed { .. } => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    /// Finished one way or another; nothing more will happen without a retry.
    pub fn is_final(&self) -> bool {
        matches!(
            self,
            Self::Done { .. } | Self::Skipped { .. } | Self::Failed { .. } | Self::Cancelled
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Priority {
    /// The page a person is looking at.
    Visible,
    Batch,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub id: JobId,
    /// [`crate::VariantKey::id`] of the result this job makes.
    pub key: String,
    pub page: PageId,
    pub recipe: Recipe,
    /// Frozen at submission. Later edits belong to the next preview, even across restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed: Option<PageMasks>,
    /// Jobs queued together, such as one book or a page range.
    pub batch: u64,
    pub state: JobState,
    pub attempts: u32,
}

/// Counts for one batch or the whole queue.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub queued: usize,
    pub running: usize,
    pub paused: usize,
    pub done: usize,
    pub skipped: usize,
    pub failed: usize,
    pub cancelled: usize,
}

impl Summary {
    pub fn total(&self) -> usize {
        self.queued
            + self.running
            + self.paused
            + self.done
            + self.skipped
            + self.failed
            + self.cancelled
    }

    pub fn finished(&self) -> usize {
        self.done + self.skipped + self.failed + self.cancelled
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Queue {
    jobs: Vec<Job>,
    next_id: JobId,
    next_run: u64,
    visible: Option<PageId>,
    /// Holds every job back without changing its state.
    pub held: bool,
}

impl Queue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn jobs(&self) -> &[Job] {
        &self.jobs
    }

    pub fn get(&self, id: JobId) -> Option<&Job> {
        self.jobs.iter().find(|j| j.id == id)
    }

    fn find(&mut self, id: JobId) -> Result<&mut Job> {
        self.jobs
            .iter_mut()
            .find(|j| j.id == id)
            .ok_or_else(|| Error::NotFound(format!("job {id}")))
    }

    /// Queues work for a page. Identical work (same key) already queued, running, paused or done
    /// is reused instead of repeated; its id is returned.
    pub fn enqueue(&mut self, key: &str, page: &PageId, recipe: &Recipe, batch: u64) -> JobId {
        self.enqueue_page(key, page, recipe, batch, None, |_| true)
    }

    /// A reviewed preview retains the detector classes and the exact edits submitted.
    /// Completed work can be reused only if the corresponding preview still exists.
    pub fn enqueue_page(
        &mut self,
        key: &str,
        page: &PageId,
        recipe: &Recipe,
        batch: u64,
        reviewed: Option<&PageMasks>,
        available: impl Fn(&str) -> bool,
    ) -> JobId {
        if let Some(j) = self.jobs.iter().find(|j| {
            j.key == key
                && !matches!(&j.state, JobState::Done { variant } if !available(variant))
                && matches!(
                    j.state,
                    JobState::Queued
                        | JobState::Running { .. }
                        | JobState::Paused
                        | JobState::Done { .. }
                        | JobState::Skipped { .. }
                )
        }) {
            return j.id;
        }
        self.next_id += 1;
        let id = self.next_id;
        self.jobs.push(Job {
            id,
            key: key.to_string(),
            page: page.clone(),
            recipe: recipe.clone(),
            reviewed: reviewed.cloned(),
            batch,
            state: JobState::Queued,
            attempts: 0,
        });
        id
    }

    /// Marks the page on screen; its jobs run before batch work.
    pub fn set_visible(&mut self, page: Option<PageId>) {
        self.visible = page;
    }

    pub fn priority(&self, job: &Job) -> Priority {
        if self.visible.as_ref() == Some(&job.page) {
            Priority::Visible
        } else {
            Priority::Batch
        }
    }

    /// The job to start next: visible page first, then in the order queued.
    pub fn next(&self) -> Option<JobId> {
        if self.held {
            return None;
        }
        self.jobs
            .iter()
            .filter(|j| j.state == JobState::Queued)
            .min_by_key(|j| (self.priority(j), j.id))
            .map(|j| j.id)
    }

    /// Starts a queued job and returns its run number.
    pub fn start(&mut self, id: JobId) -> Result<u64> {
        self.next_run += 1;
        let run = self.next_run;
        let job = self.find(id)?;
        match job.state {
            JobState::Queued => {
                job.state = JobState::Running { run, progress: 0.0 };
                job.attempts += 1;
                Ok(run)
            }
            ref s => Err(Error::Transition {
                job: id,
                from: s.name(),
                to: "running",
            }),
        }
    }

    fn running(&mut self, id: JobId, run: u64) -> Result<&mut Job> {
        let job = self.find(id)?;
        match job.state {
            JobState::Running { run: r, .. } if r == run => Ok(job),
            _ => Err(Error::Stale { job: id }),
        }
    }

    pub fn progress(&mut self, id: JobId, run: u64, progress: f32) -> Result<()> {
        let job = self.running(id, run)?;
        job.state = JobState::Running {
            run,
            progress: progress.clamp(0.0, 1.0),
        };
        Ok(())
    }

    /// Records a committed result for the current run.
    pub fn finish(&mut self, id: JobId, run: u64, variant: &str) -> Result<()> {
        let job = self.running(id, run)?;
        job.reviewed = None;
        job.state = JobState::Done {
            variant: variant.to_string(),
        };
        Ok(())
    }

    pub fn skip(&mut self, id: JobId, run: u64, reason: &str) -> Result<()> {
        let job = self.running(id, run)?;
        job.reviewed = None;
        job.state = JobState::Skipped {
            reason: reason.to_string(),
        };
        Ok(())
    }

    /// Records a failure. A retryable one goes back to the queue until [`MAX_ATTEMPTS`].
    pub fn fail(&mut self, id: JobId, run: u64, error: &str, retryable: bool) -> Result<()> {
        let job = self.running(id, run)?;
        job.state = if retryable && job.attempts < MAX_ATTEMPTS {
            JobState::Queued
        } else {
            JobState::Failed {
                error: error.to_string(),
            }
        };
        Ok(())
    }

    /// Pauses a queued or running job. A running job's run is abandoned; resuming starts again.
    pub fn pause(&mut self, id: JobId) -> Result<()> {
        let job = self.find(id)?;
        match job.state {
            JobState::Queued | JobState::Running { .. } => {
                job.state = JobState::Paused;
                Ok(())
            }
            JobState::Paused => Ok(()),
            ref s => Err(Error::Transition {
                job: id,
                from: s.name(),
                to: "paused",
            }),
        }
    }

    pub fn resume(&mut self, id: JobId) -> Result<()> {
        let job = self.find(id)?;
        match job.state {
            JobState::Paused => {
                job.state = JobState::Queued;
                Ok(())
            }
            JobState::Queued | JobState::Running { .. } => Ok(()),
            ref s => Err(Error::Transition {
                job: id,
                from: s.name(),
                to: "queued",
            }),
        }
    }

    /// Cancels a job that has not finished. Finished jobs keep their result.
    pub fn cancel(&mut self, id: JobId) -> Result<()> {
        let job = self.find(id)?;
        if !job.state.is_final() {
            job.reviewed = None;
            job.state = JobState::Cancelled;
        }
        Ok(())
    }

    fn batch_ids(&self, batch: u64) -> Vec<JobId> {
        self.jobs
            .iter()
            .filter(|j| j.batch == batch)
            .map(|j| j.id)
            .collect()
    }

    pub fn pause_batch(&mut self, batch: u64) -> usize {
        self.batch_ids(batch)
            .into_iter()
            .filter(|id| self.pause(*id).is_ok())
            .count()
    }

    pub fn resume_batch(&mut self, batch: u64) -> usize {
        self.batch_ids(batch)
            .into_iter()
            .filter(|id| {
                self.get(*id).is_some_and(|j| j.state == JobState::Paused)
                    && self.resume(*id).is_ok()
            })
            .count()
    }

    pub fn cancel_batch(&mut self, batch: u64) -> usize {
        let ids: Vec<_> = self.batch_ids(batch);
        let mut n = 0;
        for id in ids {
            if self.get(id).is_some_and(|j| !j.state.is_final()) {
                let _ = self.cancel(id);
                n += 1;
            }
        }
        n
    }

    /// Cancels unfinished work for a page whose recipe or mask changed, except the job for `keep`.
    pub fn supersede(&mut self, page: &PageId, keep: &str) -> usize {
        let mut n = 0;
        for j in self
            .jobs
            .iter_mut()
            .filter(|j| &j.page == page && j.key != keep && !j.state.is_final())
        {
            j.reviewed = None;
            j.state = JobState::Cancelled;
            n += 1;
        }
        n
    }

    /// Queues failed jobs again, leaving finished and cancelled work as it is.
    pub fn retry_failed(&mut self, batch: Option<u64>) -> usize {
        let mut n = 0;
        for j in self
            .jobs
            .iter_mut()
            .filter(|j| batch.is_none_or(|b| j.batch == b))
        {
            if matches!(j.state, JobState::Failed { .. }) {
                j.state = JobState::Queued;
                j.attempts = 0;
                n += 1;
            }
        }
        n
    }

    /// After a crash or restart, work that was running is queued again. Returns how many.
    pub fn reconcile(&mut self) -> usize {
        let mut n = 0;
        for j in self.jobs.iter_mut() {
            if matches!(j.state, JobState::Running { .. }) {
                j.state = JobState::Queued;
                n += 1;
            }
        }
        n
    }

    /// Forgets finished jobs, keeping anything that can still run.
    pub fn prune(&mut self) -> usize {
        let before = self.jobs.len();
        self.jobs
            .retain(|j| !j.state.is_final() || matches!(j.state, JobState::Failed { .. }));
        before - self.jobs.len()
    }

    pub fn summary(&self, batch: Option<u64>) -> Summary {
        let mut s = Summary::default();
        for j in self
            .jobs
            .iter()
            .filter(|j| batch.is_none_or(|b| j.batch == b))
        {
            match j.state {
                JobState::Queued => s.queued += 1,
                JobState::Running { .. } => s.running += 1,
                JobState::Paused => s.paused += 1,
                JobState::Done { .. } => s.done += 1,
                JobState::Skipped { .. } => s.skipped += 1,
                JobState::Failed { .. } => s.failed += 1,
                JobState::Cancelled => s.cancelled += 1,
            }
        }
        s
    }

    /// Writes the queue atomically: a crash leaves either the old file or the new one.
    pub fn save(&self, path: &Path) -> Result<()> {
        crate::store::write_atomic(path, &serde_json::to_vec_pretty(self)?)
    }

    /// Loads a saved queue and reconciles interrupted work. A missing file is an empty queue.
    pub fn load(path: &Path) -> Result<(Self, usize)> {
        let mut q: Queue = match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Queue::default(),
            Err(e) => return Err(e.into()),
        };
        let n = q.reconcile();
        Ok((q, n))
    }
}
