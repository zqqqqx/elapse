//! What a client is doing right now, for the running app: one entry per tool call, with the place in
//! the timeline it is about. The app shows it next to the user's own playhead and nothing else
//! depends on it; headless mode ignores it.

use cl_core::{ClipId, Time};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Entries kept (the app looks at the newest ones only)
const KEEP: usize = 64;

/// Kind of a call, for its text in the app (which translates it)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Read,
    Listen,
    Look,
    Cut,
    Edit,
    Move,
    Add,
    Check,
    Render,
    Export,
    Undo,
}

#[derive(Debug, Clone)]
pub struct Entry {
    /// Rises with every entry
    pub seq: u64,
    pub client: String,
    pub kind: Kind,
    /// Timeline range the call is about (`from == to`: a point); `None` = the whole project
    pub range: Option<(Time, Time)>,
    /// Time a cut removed (`Kind::Cut`), known when the call is done
    pub removed: Option<Time>,
    /// Clips it is about, as far as it names them
    pub clips: Vec<ClipId>,
    pub started: Instant,
    /// `None` = still running
    pub ended: Option<Instant>,
    /// Picture the client got (JPEG) and its place
    pub image: Option<Arc<Vec<u8>>>,
}

type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct State {
    seq: u64,
    entries: VecDeque<Entry>,
    wake: Option<Wake>,
    background: bool,
}

/// Shared by the server's threads and the app
#[derive(Default)]
pub struct Activity(Mutex<State>);

impl Activity {
    /// Called after every change (the app repaints: an idle window would show it only on the next
    /// mouse move).
    pub fn on_change(&self, f: impl Fn() + Send + Sync + 'static) {
        self.lock().wake = Some(Arc::new(f));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn change<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        let (r, wake) = {
            let mut s = self.lock();
            (f(&mut s), s.wake.clone())
        };
        // without the lock: the callback may look at the entries
        if let Some(w) = wake {
            w();
        }
        r
    }

    pub(crate) fn begin(&self, client: String, kind: Kind, range: Option<(Time, Time)>) -> u64 {
        self.change(|s| {
            s.seq += 1;
            s.entries.push_back(Entry { seq: s.seq, client, kind, range, removed: None, clips: Vec::new(), started: Instant::now(), ended: None, image: None });
            while s.entries.len() > KEEP {
                s.entries.pop_front();
            }
            s.seq
        })
    }

    pub(crate) fn update(&self, seq: u64, f: impl FnOnce(&mut Entry)) {
        self.change(|s| {
            if let Some(e) = s.entries.iter_mut().find(|e| e.seq == seq) {
                f(e);
            }
        });
    }

    pub(crate) fn end(&self, seq: u64) {
        self.update(seq, |e| e.ended = Some(Instant::now()));
    }

    /// The client works in the background: the app leaves view, playhead and player alone.
    pub fn background(&self) -> bool {
        self.lock().background
    }

    pub fn set_background(&self, on: bool) {
        self.change(|s| s.background = on);
    }

    /// Was a client at work within the last `t`?
    pub fn active(&self, t: std::time::Duration) -> bool {
        self.lock().entries.iter().any(|e| e.ended.is_none_or(|x| x.elapsed() < t))
    }

    /// Entries newer than `seq` or still running, oldest first
    pub fn since(&self, seq: u64) -> Vec<Entry> {
        self.lock().entries.iter().filter(|e| e.seq > seq || e.ended.is_none()).cloned().collect()
    }
}
