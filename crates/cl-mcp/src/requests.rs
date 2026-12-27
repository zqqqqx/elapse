//! Writes a client named with a `request_id`: after a lost answer it sends the same again and must
//! not change the project twice.
//!
//! One list for all clients: the transport has no sessions, and the client's name is only that of
//! the one that connected last. An id therefore belongs to the open project, not to a client.
//!
//! The app keeps the list when it restarts the server ([`crate::Memory`]). It is not saved: after a
//! restart of the app (or of the headless process) a repeated call is done again.

use crate::jobs::Job;
use crate::ToolErr;
use serde_json::Value;
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Requests remembered at most …
const KEEP: usize = 256;
/// … and how much their answers may take together (bytes)
const KEEP_BYTES: usize = 4 << 20;
/// Longest `request_id` (bytes)
const MAX_ID: usize = 200;

/// What is only known once the request runs
#[derive(Default)]
pub struct Notes {
    /// [`cl_core::Document::id`] it runs on, 0 = not yet
    pub doc: AtomicU64,
    /// Size of its answer
    pub bytes: AtomicUsize,
}

struct Request {
    id: String,
    /// Tool and arguments
    what: u64,
    job: Arc<Job>,
    notes: Arc<Notes>,
}

#[derive(Default)]
pub struct Requests(Mutex<VecDeque<Request>>);

/// The `request_id` in `a`
pub fn id(a: &Value) -> Result<Option<&str>, ToolErr> {
    match a.get("request_id") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if !s.is_empty() && s.len() <= MAX_ID => Ok(Some(s)),
        _ => Err(ToolErr(format!("'request_id' must be a text of 1 to {MAX_ID} characters. Nothing was done."))),
    }
}

/// Tool and arguments as one number; how long to wait for the answer does not count.
fn fingerprint(tool: &str, a: &Value) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    tool.hash(&mut h);
    for kv in a.as_object().into_iter().flatten().filter(|(k, _)| !matches!(k.as_str(), "request_id" | "wait")) {
        kv.hash(&mut h);
    }
    h.finish()
}

impl Requests {
    /// The job of request `id` and whether it was there already; else `start` it. `doc`: the open
    /// project, if known.
    pub fn claim(&self, id: &str, tool: &str, a: &Value, doc: Option<u64>, start: impl FnOnce(Arc<Notes>) -> std::io::Result<Arc<Job>>) -> Result<(Arc<Job>, bool), ToolErr> {
        let what = fingerprint(tool, a);
        // held until the job is in the list: of two equal ones at the same moment only one starts
        let mut l = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = l.iter().position(|r| r.id == id) {
            let r = &l[i];
            let ran_on = r.notes.doc.load(Ordering::Relaxed);
            if r.job.failed() {
                // it changed nothing, so trying again is no second time
                l.remove(i);
            } else if r.what != what {
                return Err(ToolErr(format!("request_id '{id}' was already used for another call. Nothing was done; take a new one.")));
            } else if ran_on != 0 && doc.is_none() && r.job.ended() {
                // the answer would be wrong if another project is open by now
                return Err(ToolErr("The project is busy, so it is not certain that this call was made in it. Nothing was done; try again with the same request_id.".into()));
            } else if ran_on != 0 && doc.is_some_and(|d| d != ran_on) {
                return Err(ToolErr(format!("The call with request_id '{id}' was made in the project that was open before, and there it was carried out. Nothing was done in the project open now. Read list_timeline first; if you want the change here too, send it with a new request_id.")));
            } else {
                return Ok((r.job.clone(), true));
            }
        }
        let size = |r: &Request| r.id.len() + r.notes.bytes.load(Ordering::Relaxed);
        while l.len() >= KEEP || l.iter().map(size).sum::<usize>() > KEEP_BYTES {
            // one that still runs is never forgotten
            let Some(i) = l.iter().position(|r| r.job.ended()) else { break };
            l.remove(i);
        }
        if l.len() >= KEEP {
            return Err(ToolErr("Too many calls are still running. Nothing was done; wait for them with job_status.".into()));
        }
        let notes = Arc::<Notes>::default();
        let job = start(notes.clone())?;
        l.push_back(Request { id: id.into(), what, job: job.clone(), notes });
        Ok((job, false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn job(answer: usize) -> impl FnOnce(Arc<Notes>) -> std::io::Result<Arc<Job>> {
        move |n| {
            n.bytes.store(answer, Ordering::Relaxed);
            let j = Job::start("test", |_| Ok(json!({}).into()))?;
            while !j.ended() {
                std::thread::yield_now();
            }
            Ok(j)
        }
    }

    #[test]
    fn the_list_stays_small() {
        let r = Requests::default();
        for i in 0..KEEP * 2 {
            assert!(!r.claim(&i.to_string(), "t", &json!({}), None, job(10)).ok().unwrap().1);
        }
        assert_eq!(r.0.lock().unwrap().len(), KEEP);
        for i in 0..20 {
            assert!(r.claim(&format!("big{i}"), "t", &json!({}), None, job(KEEP_BYTES / 4)).is_ok());
        }
        assert!(r.0.lock().unwrap().len() <= 6);
        // the newest is still known
        assert!(r.claim("big19", "t", &json!({}), None, job(0)).ok().unwrap().1);
    }
}
