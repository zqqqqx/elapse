//! Long work (speech recognition, scene search, renders) runs in the background: clients give up on
//! a call after about a minute. A call waits a little and hands out the result, or a job number to
//! ask for later.

use crate::{Out, ToolErr};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// A call answers after this long at the latest
pub const MAX_WAIT: f64 = 25.0;
/// Finished jobs kept for a late question
const KEEP: usize = 16;

pub struct Job {
    pub what: &'static str,
    pub cancel: Arc<AtomicBool>,
    progress: Mutex<f32>,
    result: Mutex<Option<Result<Out, String>>>,
    done: Condvar,
    started: Instant,
    /// Called once with the result (the live display follows the job, not the call that started it)
    end: Mutex<Option<End>>,
}

type End = Box<dyn FnOnce(Option<&Out>) + Send>;

impl Job {
    pub fn new(what: &'static str) -> Self {
        Job {
            what,
            cancel: Default::default(),
            progress: Mutex::new(0.0),
            result: Mutex::new(None),
            done: Condvar::new(),
            started: Instant::now(),
            end: Mutex::new(None),
        }
    }
    pub fn progress(&self, f: f32) {
        *self.progress.lock().unwrap() = f.clamp(0.0, 1.0);
    }
    /// Hand the result to whoever waits for the end; also right away if it is there already
    fn finish(&self) {
        let r = self.result.lock().unwrap();
        let Some(r) = &*r else { return };
        if let Some(f) = self.end.lock().unwrap().take() {
            f(r.as_ref().ok());
        }
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

#[derive(Default)]
struct State {
    next: u64,
    jobs: BTreeMap<u64, Arc<Job>>,
}

#[derive(Default)]
pub struct Jobs(Mutex<State>);

impl Jobs {
    /// Run `f` in the background; answer with its result if it is done within `wait` seconds.
    pub fn run(&self, what: &'static str, wait: f64, f: impl FnOnce(&Job) -> Result<Out, String> + Send + 'static) -> Result<Out, ToolErr> {
        let job = Arc::new(Job::new(what));
        let id = {
            let mut s = self.0.lock().unwrap();
            s.next += 1;
            let id = s.next;
            s.jobs.insert(id, job.clone());
            let old: Vec<u64> = s.jobs.iter().filter(|(_, j)| j.result.lock().unwrap().is_some()).map(|(i, _)| *i).collect();
            for i in old.iter().take(old.len().saturating_sub(KEEP)) {
                s.jobs.remove(i);
            }
            id
        };
        let j = job.clone();
        std::thread::Builder::new().name(format!("mcp-{what}")).spawn(move || {
            // a panic must not leave the client waiting for a job that never ends
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&j))).unwrap_or_else(|_| Err("Internal error".into()));
            *j.result.lock().unwrap() = Some(if j.cancelled() && r.is_err() { Err("Canceled".into()) } else { r });
            j.done.notify_all();
            j.finish();
        })?;
        self.status(id, wait)
    }

    pub fn status(&self, id: u64, wait: f64) -> Result<Out, ToolErr> {
        let job = self.0.lock().unwrap().jobs.get(&id).cloned().ok_or_else(|| ToolErr(format!("Job {id} not found")))?;
        let until = Instant::now() + Duration::from_secs_f64(wait.clamp(0.0, MAX_WAIT));
        let mut r = job.result.lock().unwrap();
        while r.is_none() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            r = job.done.wait_timeout(r, left).unwrap().0;
        }
        match &*r {
            Some(Ok(o)) => Ok(o.clone()),
            Some(Err(e)) => Err(ToolErr(e.clone())),
            None => Ok(json!({
                "status": "running", "job_id": id, "what": job.what,
                "progress": (*job.progress.lock().unwrap() * 100.0).round() / 100.0,
                "running_for": job.started.elapsed().as_secs(),
                "next": "Call job_status with this job_id to wait for the result."
            }).into()),
        }
    }

    /// `f` runs when job `id` is done (at once if it is)
    pub fn at_end(&self, id: u64, f: impl FnOnce(Option<&Out>) + Send + 'static) {
        let job = self.0.lock().unwrap().jobs.get(&id).cloned();
        match job {
            Some(j) => {
                *j.end.lock().unwrap() = Some(Box::new(f));
                j.finish();
            }
            None => f(None),
        }
    }

    pub fn cancel(&self, id: u64) -> Result<&'static str, ToolErr> {
        let job = self.0.lock().unwrap().jobs.get(&id).cloned().ok_or_else(|| ToolErr(format!("Job {id} not found")))?;
        if job.result.lock().unwrap().is_some() {
            return Ok("already finished");
        }
        job.cancel.store(true, Ordering::Relaxed);
        Ok("canceling")
    }

    /// The server goes away (switched off, app closes): no render keeps running for nobody.
    pub fn cancel_all(&self) {
        for j in self.0.lock().unwrap().jobs.values() {
            j.cancel.store(true, Ordering::Relaxed);
        }
    }
}
