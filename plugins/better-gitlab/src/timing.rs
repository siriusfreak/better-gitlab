//! Where the time of a UI action goes: waiting for the plugin (queued behind other work), the
//! plugin's own work, GitLab requests (count, time, bytes) and the cache. One compact line per
//! action in the IDE log (`Better GitLab timing …`); the last actions for the Copy Timing Report
//! command. Only kinds, counts and durations: no URLs, ids, paths or text.

use openidea_plugin::{LogLevel, host};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::Instant;

const KEPT: usize = 60;

#[derive(Clone, Default)]
pub(crate) struct Entry {
    /// Seconds since the Unix epoch when the action started.
    at: u64,
    kind: String,
    /// From the page sending the request to the plugin starting it.
    queue_ms: Option<u64>,
    handler_ms: u64,
    requests: u32,
    net_ms: u64,
    bytes: u64,
    cache_hits: u32,
    cache_misses: u32,
    /// From the click to the page painting the answer, as the page measured it.
    paint_ms: Option<u64>,
    frame: Option<String>,
    sequence: Option<u64>,
}

struct Active {
    started: Instant,
    entry: Entry,
}

thread_local! {
    static ACTIVE: RefCell<Option<Active>> = const { RefCell::new(None) };
    static DONE: RefCell<VecDeque<Entry>> = const { RefCell::new(VecDeque::new()) };
}

/// Milliseconds since the Unix epoch (the page stamps its requests with the same clock).
pub(crate) fn epoch_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Measures one action until the guard drops. Nested actions count towards the outer one.
pub(crate) struct Action {
    owner: bool,
}

/// Nothing to measure.
pub(crate) fn none() -> Action {
    Action { owner: false }
}

pub(crate) fn begin(kind: &str) -> Action {
    begin_queued(kind, None, None, None)
}

/// An action of the web page: `sent_at` (epoch ms) gives the time it waited before it started.
pub(crate) fn begin_queued(kind: &str, sent_at: Option<u64>, frame: Option<&str>, sequence: Option<u64>) -> Action {
    let owner = ACTIVE.with(|active| {
        let mut active = active.borrow_mut();
        if active.is_some() {
            return false;
        }
        let now = epoch_ms();
        *active = Some(Active {
            started: Instant::now(),
            entry: Entry {
                at: now / 1000,
                kind: kind.chars().take(60).collect(),
                // A clock that went backwards, or a stale stamp, is no measurement.
                queue_ms: sent_at.filter(|sent| *sent <= now && now - *sent < 600_000).map(|sent| now - sent),
                frame: frame.map(str::to_owned),
                sequence,
                ..Entry::default()
            },
        });
        true
    });
    Action { owner }
}

impl Drop for Action {
    fn drop(&mut self) {
        if !self.owner {
            return;
        }
        let Some(mut active) = ACTIVE.with(|a| a.borrow_mut().take()) else { return };
        active.entry.handler_ms = active.started.elapsed().as_millis() as u64;
        host::log(LogLevel::Info, &format!("Better GitLab timing {}", line(&active.entry)));
        DONE.with(|done| {
            let mut done = done.borrow_mut();
            done.push_back(active.entry);
            while done.len() > KEPT {
                done.pop_front();
            }
        });
    }
}

/// A GitLab request of the current action.
pub(crate) fn request(started: Instant, bytes: usize) {
    let ms = started.elapsed().as_millis() as u64;
    ACTIVE.with(|active| {
        if let Some(active) = active.borrow_mut().as_mut() {
            active.entry.requests += 1;
            active.entry.net_ms += ms;
            active.entry.bytes += bytes as u64;
        }
    });
}

/// A cache lookup of the current action.
pub(crate) fn cache(hit: bool) {
    ACTIVE.with(|active| {
        if let Some(active) = active.borrow_mut().as_mut() {
            match hit {
                true => active.entry.cache_hits += 1,
                false => active.entry.cache_misses += 1,
            }
        }
    });
}

/// The page's click-to-paint time of an earlier request of `frame`.
pub(crate) fn painted(frame: &str, sequence: u64, ms: u64) {
    DONE.with(|done| {
        if let Some(entry) = done.borrow_mut().iter_mut().rev().find(|e| e.frame.as_deref() == Some(frame) && e.sequence == Some(sequence)) {
            entry.paint_ms = Some(ms.min(600_000));
            host::log(LogLevel::Info, &format!("Better GitLab timing paint {} {ms} ms", entry.kind));
        }
    });
}

fn line(e: &Entry) -> String {
    let queue = e.queue_ms.map_or("-".to_owned(), |ms| format!("{ms}ms"));
    let paint = e.paint_ms.map_or(String::new(), |ms| format!(" paint={ms}ms"));
    format!(
        "{} queue={queue} handler={}ms requests={} net={}ms bytes={} cache={}/{}{paint}",
        e.kind,
        e.handler_ms,
        e.requests,
        e.net_ms,
        e.bytes,
        e.cache_hits,
        e.cache_hits + e.cache_misses
    )
}

/// The last actions, oldest first, as text to paste into an issue.
pub(crate) fn report(version: &str) -> String {
    DONE.with(|done| {
        let done = done.borrow();
        let mut out = format!(
            "Better GitLab {version} timing report: the last {} actions (queue: waiting for the plugin; handler: its work; net: GitLab requests; cache: hits/lookups; paint: click to screen)\n",
            done.len()
        );
        let first = done.front().map_or(0, |e| e.at);
        for e in done.iter() {
            out.push_str(&format!("+{:>5}s {}\n", e.at.saturating_sub(first), line(e)));
        }
        out
    })
}

#[cfg(test)]
pub(crate) fn reset() {
    ACTIVE.with(|a| *a.borrow_mut() = None);
    DONE.with(|d| d.borrow_mut().clear());
}
