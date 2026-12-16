//! A shared, timestamped log of everything that happened, from every source: typed input,
//! controller reports, the notices it sent the host and the actions the host performed.

use std::fmt::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub at: Duration,
    pub lane: &'static str,
    pub text: String,
}

#[derive(Clone)]
pub struct Timeline {
    t0: Arc<Mutex<Instant>>,
    entries: Arc<Mutex<Vec<Entry>>>,
}

impl Timeline {
    pub fn new() -> Self {
        Self { t0: Arc::new(Mutex::new(Instant::now())), entries: Arc::default() }
    }

    pub fn push(&self, lane: &'static str, text: impl Into<String>) {
        let at = self.t0.lock().unwrap().elapsed();
        self.entries.lock().unwrap().push(Entry { at, lane, text: text.into() });
    }

    /// Drop what was logged and count from now (after warm-up, before the user's command).
    pub fn reset(&self) {
        *self.t0.lock().unwrap() = Instant::now();
        self.entries.lock().unwrap().clear();
    }

    pub fn entries(&self) -> Vec<Entry> {
        self.entries.lock().unwrap().clone()
    }

    pub fn render(&self) -> String {
        render(&self.entries())
    }
}

impl Default for Timeline {
    fn default() -> Self {
        Self::new()
    }
}

pub fn render(entries: &[Entry]) -> String {
    let mut out = String::new();
    for e in entries {
        let _ = writeln!(out, "  +{:>7.1} ms  {:<7} {}", e.at.as_secs_f64() * 1000.0, e.lane, e.text);
    }
    out
}
