//! Long work (speech recognition, scene search, renders) runs in the background: clients give up on
//! a call after about a minute. A call waits a little and hands out the result, or a job number to
//! ask for later.

use crate::{Out, ToolErr};
use serde_json::json;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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
    /// Number for the client, 0 = none was needed yet
    id: AtomicU64,
    /// The job this one only started: its result is the one that counts
    pub then: Mutex<Option<Arc<Job>>>,
    /// [`cl_core::Document::id`] of the project it works on, 0 = not yet; one started by this job
    /// shares it
    pub doc: Arc<AtomicU64>,
}

/// Error of a job that broke down: what it did until then is not known
const BROKEN: &str = "Internal error";

type End = Box<dyn FnOnce(Option<&Out>) + Send>;

thread_local! {
    /// `cancel` and `doc` of the job this thread works on
    static WITHIN: RefCell<Option<(Arc<AtomicBool>, Arc<AtomicU64>)>> = const { RefCell::new(None) };
}

/// Was the job this thread works on canceled?
pub fn cancelled_here() -> bool {
    WITHIN.with_borrow(|w| w.as_ref().is_some_and(|(c, _)| c.load(Ordering::Relaxed)))
}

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
            id: Default::default(),
            then: Default::default(),
            doc: Default::default(),
        }
    }
    /// Run `f` in the background. Without a number: a call answered in time needs none. Started by
    /// another job, it is canceled together with that one from its first moment on.
    pub fn start(what: &'static str, f: impl FnOnce(&Job) -> Result<Out, String> + Send + 'static) -> std::io::Result<Arc<Job>> {
        let mut job = Job::new(what);
        if let Some(c) = WITHIN.with_borrow(Clone::clone) {
            (job.cancel, job.doc) = c;
        }
        let job = Arc::new(job);
        let j = job.clone();
        std::thread::Builder::new().name(format!("mcp-{what}")).spawn(move || {
            WITHIN.set(Some((j.cancel.clone(), j.doc.clone())));
            // a panic must not leave the client waiting for a job that never ends
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&j))).unwrap_or_else(|_| Err(BROKEN.into()));
            *j.result.lock().unwrap() = Some(if j.cancelled() && r.is_err() { Err("Canceled".into()) } else { r });
            j.done.notify_all();
            j.finish();
        })?;
        Ok(job)
    }
    fn next(&self) -> Option<Arc<Job>> {
        self.then.lock().unwrap().clone()
    }
    pub fn ended(&self) -> bool {
        self.next().map_or_else(|| self.result.lock().unwrap().is_some(), |j| j.ended())
    }
    /// Ended with an error that says nothing was changed: the same may be tried again
    pub fn failed(&self) -> bool {
        self.next().map_or_else(|| matches!(&*self.result.lock().unwrap(), Some(Err(e)) if e != BROKEN), |j| j.failed())
    }
    pub fn progress(&self, f: f32) {
        *self.progress.lock().unwrap() = f.clamp(0.0, 1.0);
    }
    #[cfg(test)]
    pub fn progress_now(&self) -> f32 {
        *self.progress.lock().unwrap()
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

struct State {
    next: u64,
    jobs: BTreeMap<u64, Arc<Job>>,
    /// Changes of the project that may still run (see [`Jobs::settle`])
    writes: Vec<Arc<Job>>,
}

impl Default for State {
    fn default() -> Self {
        // anywhere, not at 1: a number from before a restart of the app must not name another job
        let next = uuid::Uuid::new_v4().as_u128() as u64 & 0x3fff_ffff;
        State { next, jobs: Default::default(), writes: Default::default() }
    }
}

#[derive(Default)]
pub struct Jobs(Mutex<State>, #[cfg(test)] Arc<Mutex<()>>);

impl Jobs {
    /// Jobs of [`Self::run`] do not begin as long as this is held: what a test does while one runs
    /// must not depend on how fast it is.
    #[cfg(test)]
    pub fn hold(&self) -> std::sync::MutexGuard<'_, ()> {
        self.1.lock().unwrap()
    }

    /// Run `f` in the background; answer with its result if it is done within `wait` seconds.
    pub fn run(&self, what: &'static str, wait: f64, f: impl FnOnce(&Job) -> Result<Out, String> + Send + 'static) -> Result<Out, ToolErr> {
        #[cfg(test)]
        let f = {
            let hold = self.1.clone();
            move |job: &Job| {
                drop(hold.lock());
                f(job)
            }
        };
        let job = Job::start(what, f)?;
        self.number(&job);
        self.answer(&job, Duration::from_secs_f64(wait.clamp(0.0, MAX_WAIT)), true)
    }

    /// The number a client asks for `job` with; given once and kept
    fn number(&self, job: &Arc<Job>) -> u64 {
        let mut s = self.0.lock().unwrap();
        let id = job.id.load(Ordering::Relaxed);
        if id != 0 {
            return id;
        }
        s.next += 1;
        let id = s.next;
        job.id.store(id, Ordering::Relaxed);
        s.jobs.insert(id, job.clone());
        let old: Vec<u64> = s.jobs.iter().filter(|(_, j)| j.ended()).map(|(i, _)| *i).collect();
        for i in old.iter().take(old.len().saturating_sub(KEEP)) {
            s.jobs.remove(i);
        }
        id
    }

    pub fn get(&self, id: u64) -> Result<Arc<Job>, ToolErr> {
        self.0.lock().unwrap().jobs.get(&id).cloned().ok_or_else(|| ToolErr(format!("Job {id} not found")))
    }

    pub fn status(&self, id: u64, wait: f64) -> Result<Out, ToolErr> {
        self.answer(&self.get(id)?, Duration::from_secs_f64(wait.clamp(0.0, MAX_WAIT)), true)
    }

    /// The result of `job` if it comes within `wait`, else a number to ask for it. `follow`: if it
    /// only started another job, wait for the result of that one.
    pub fn answer(&self, job: &Arc<Job>, wait: Duration, follow: bool) -> Result<Out, ToolErr> {
        let until = Instant::now() + wait;
        let mut job = job.clone();
        loop {
            // without the lock from here on: `number` looks at the results of all jobs
            let r = {
                let mut r = job.result.lock().unwrap();
                while r.is_none() {
                    let left = until.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        break;
                    }
                    r = job.done.wait_timeout(r, left).unwrap().0;
                }
                r.clone()
            };
            match (r, job.next().filter(|_| follow)) {
                (Some(_), Some(next)) => job = next,
                (Some(r), None) => return r.map_err(ToolErr),
                (None, _) => {
                    return Ok(json!({
                        "status": "running", "job_id": self.number(&job), "what": job.what,
                        "progress": (*job.progress.lock().unwrap() * 100.0).round() / 100.0,
                        "running_for": job.started.elapsed().as_secs(),
                        "next": "Call job_status with this job_id to wait for the result."
                    }).into())
                }
            }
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
        let job = self.get(id)?;
        if job.ended() {
            return Ok("already finished");
        }
        job.cancel.store(true, Ordering::Relaxed);
        Ok("canceling")
    }

    /// Cancel everything that works on the project `doc` ([`cl_core::Document::id`])
    pub fn cancel_on(&self, doc: u64) {
        let s = self.0.lock().unwrap();
        for j in s.jobs.values().chain(&s.writes).filter(|j| j.doc.load(Ordering::Relaxed) == doc) {
            j.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// `job` changes the project: see [`Self::settle`]
    pub fn watch(&self, job: &Arc<Job>) {
        let mut s = self.0.lock().unwrap();
        s.writes.retain(|j| !j.ended());
        s.writes.push(job.clone());
    }

    /// Wait, `limit` at most, for the changes still running; `false` if one was not done by then.
    pub fn settle(&self, limit: Duration) -> bool {
        let until = Instant::now() + limit;
        let writes = self.0.lock().unwrap().writes.clone();
        while !writes.iter().all(|j| j.ended()) {
            if Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        true
    }

    /// The server goes away (switched off, app closes): no render keeps running for nobody.
    pub fn cancel_all(&self) {
        for j in self.0.lock().unwrap().jobs.values() {
            j.cancel.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{watch, LIMIT};

    /// Bug: between the start of an inner job and the end of the call that started it, a cancel
    /// reached only the outer one, and the export or cut went on.
    #[test]
    fn a_cancel_reaches_the_inner_job_at_once() {
        let _watch = watch();
        let jobs = Arc::new(Jobs::default());
        let (j, (tx, rx)) = (jobs.clone(), std::sync::mpsc::channel());
        let outer = Job::start("outer", move |job| {
            job.doc.store(7, Ordering::Relaxed);
            j.run("inner", 20.0, move |job| {
                tx.send(job.doc.load(Ordering::Relaxed)).unwrap();
                let until = Instant::now() + LIMIT;
                while Instant::now() < until {
                    if job.cancelled() {
                        return Err("Canceled".into());
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Ok(json!({ "done": true }).into())
            })
            .map_err(|e| e.0)
        })
        .unwrap();
        assert_eq!(rx.recv().unwrap(), 7, "the inner job works on the same project");
        let id = jobs.answer(&outer, Duration::ZERO, true).ok().unwrap().value["job_id"].as_u64().unwrap();
        assert_eq!(jobs.cancel(id).ok(), Some("canceling"));
        let until = Instant::now() + LIMIT;
        let r = loop {
            match jobs.status(id, MAX_WAIT) {
                Ok(o) if o.value["status"] == "running" && Instant::now() < until => {}
                r => break r,
            }
        };
        assert_eq!(r.err().map(|e| e.0).as_deref(), Some("Canceled"), "the inner job went on");
    }

    /// Bug: numbers began at 1 after every start, so an old one named someone else's job.
    #[test]
    fn a_number_of_another_run_names_no_job() {
        let _watch = watch();
        let start = || {
            let jobs = Jobs::default();
            // runs until the number is there
            let (_end, ended) = std::sync::mpsc::channel::<()>();
            let r = jobs.run("test", 0.0, move |_| {
                let _ = ended.recv();
                Ok(json!({}).into())
            });
            (r.ok().unwrap().value["job_id"].as_u64().unwrap(), jobs)
        };
        let ((old, _), (_, jobs)) = (start(), start());
        assert!(jobs.get(old).is_err());
    }

    #[test]
    fn settling_ends_at_its_limit() {
        let _watch = watch();
        let jobs = Jobs::default();
        let job = Job::start("test", |job| {
            while !job.cancelled() {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(json!({}).into())
        })
        .unwrap();
        jobs.watch(&job);
        assert!(!jobs.settle(Duration::from_millis(50)));
        job.cancel.store(true, Ordering::Relaxed);
        assert!(jobs.settle(LIMIT));
    }
}
