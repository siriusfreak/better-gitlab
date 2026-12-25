//! Reading from GitLab in the background without holding up the user.
//!
//! The plugin runs on one thread. Background requests (the list's update, Details shown from
//! the cache or the list, the changed files, an expanded merge request's timeline, preparing
//! other merge requests, the current branch's merge request) are started with `host::start_fetch`
//! (API 1.26): the host runs them while the plugin keeps answering clicks, at most
//! [`MAX_IN_FLIGHT`] at a time. A finished request fires the [`TIMER`] event, and the page's
//! background poll asks for a step too; a step only looks at what has arrived and starts what is
//! next, so it never waits for the network.

use crate::api::{self, Approvals, Discussion, DraftNote, FileDiff, MergeRequest, TimelineEvent};
use crate::{DETAILS, EVENTS_KEY, GitLab, LIST, cache, gitlab_project, local_diff, preference, refresh_mr_view, review_diff};
use openidea_plugin::{Error, Invocation, LogLevel, host};
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

/// The message of the page's background poll.
pub(crate) const TICK: &str = "tick";
/// How often the page asks for a step while there is work (completions also wake the plugin).
pub(crate) const TICK_MS: u32 = 250;
/// Requests in flight at most: under the host's eight, leaving room for the user's own.
pub(crate) const MAX_IN_FLIGHT: usize = 4;
/// The timer the host fires when a background request finishes.
pub(crate) const TIMER: &str = "gitlab-background";
/// After a failed request the background waits this long before the next one.
const AFTER_FAILURE: Duration = Duration::from_secs(15);

/// Details of a merge request read piece by piece.
#[derive(Debug)]
struct Partial {
    iid: u64,
    /// The selected merge request (shown as soon as it is complete), else one being prepared.
    selected: bool,
    mr: Option<MergeRequest>,
    approvals: Option<Approvals>,
    drafts: Option<Vec<DraftNote>>,
    discussions: Option<Vec<Discussion>>,
    pages: Vec<Value>,
}

struct ChangesLoad {
    project: String,
    mr: MergeRequest,
    page: usize,
    files: Vec<FileDiff>,
    local: Local,
    /// Prepared ahead (nobody opened Changes yet): only when git can do it, never the API.
    ahead: bool,
}

/// Reading the changes from the local repository first.
enum Local {
    Untried,
    /// A `git fetch` of the missing commits, left running; `next` is the attempt after it.
    Fetching { job: local_diff::Job, next: usize, started: Instant, root: String },
    /// Not possible here: the API reads them.
    Failed,
}

/// A fetch that has not ended by then is given up (the API reads the changes instead).
const FETCH_LIMIT: Duration = Duration::from_secs(120);

struct TimelineLoad {
    iid: u64,
    pages: Vec<Value>,
    events: BTreeMap<&'static str, Vec<TimelineEvent>>,
}

/// A request started on the host, by what it is for.
struct Flight {
    pending: host::PendingResponse,
    started: Instant,
}

#[derive(Default)]
pub(crate) struct Background {
    /// Requests in flight, by URL.
    flights: BTreeMap<String, Flight>,
    /// Finished requests not taken yet, by URL, and when they arrived (ones nobody takes go after a minute).
    arrived: BTreeMap<String, (Result<Value, Error>, Instant)>,
    /// Responses of replayed work (the list's update, the branch lookup), by job and URL.
    replays: BTreeMap<&'static str, BTreeMap<String, Value>>,
    /// The current branch's merge request is looked up again (`true`: even when fresh).
    branch_due: Option<bool>,
    /// Files opened while it is: their threads are shown once it is done.
    pub(crate) opened: std::collections::BTreeSet<String>,
    details: Option<Partial>,
    prefetch: VecDeque<u64>,
    list_due: bool,
    changes: Option<ChangesLoad>,
    timelines: VecDeque<TimelineLoad>,
    failed_at: Option<Instant>,
    /// A fetch left to finish after GitLab's API was faster: (job, repository root, project).
    finishing: Option<(local_diff::Job, String, String)>,
}

impl Background {
    /// What the Changes section says while its files are on their way.
    pub(crate) fn changes_activity(&self, iid: u64) -> Option<&'static str> {
        let load = self.changes.as_ref().filter(|c| c.mr.iid == iid)?;
        Some(match load.local {
            Local::Fetching { .. } => "Fetching the merge request's commits…",
            _ => "Loading the changed files…",
        })
    }

    /// The changed files of `iid` read so far, while more are being read.
    pub(crate) fn changes_so_far(&self, iid: u64) -> Option<&[FileDiff]> {
        self.changes.as_ref().filter(|c| c.mr.iid == iid && !c.files.is_empty()).map(|c| c.files.as_slice())
    }

    pub(crate) fn has_work(&self) -> bool {
        self.details.is_some()
            || !self.prefetch.is_empty()
            || self.list_due
            || self.changes.is_some()
            || !self.timelines.is_empty()
            || self.finishing.is_some()
            || self.branch_due.is_some()
            || !self.flights.is_empty()
    }

    pub(crate) fn branch_pending(&self) -> bool {
        self.branch_due.is_some()
    }

    /// The GitLab Changes window and the editor look up the branch's merge request through this.
    pub(crate) fn want_branch(&mut self, force: bool) {
        self.branch_due = Some(self.branch_due.unwrap_or(false) || force);
    }

    /// Takes the requests that have finished (never waits).
    fn collect(&mut self) {
        let done: Vec<String> = self.flights.iter().filter_map(|(url, f)| f.pending.poll().map(|r| (url.clone(), r))).map(|(url, r)| {
            let flight = &self.flights[&url];
            crate::timing::request(flight.started, r.as_ref().map_or(0, |r| r.body.len()));
            self.arrived.insert(url.clone(), (r.and_then(api::answer), Instant::now()));
            url
        }).collect();
        for url in done {
            self.flights.remove(&url);
        }
        self.arrived.retain(|_, (_, at)| at.elapsed() < Duration::from_secs(60));
    }

    /// The response of `url` once it has arrived (taken), else `None`: started now when there is room.
    fn get(&mut self, url: &str) -> Result<Option<Value>, Error> {
        if let Some((result, _)) = self.arrived.remove(url) {
            return result.map(Some);
        }
        if !self.flights.contains_key(url) && self.flights.len() < MAX_IN_FLIGHT {
            let pending = api::start_get(url, TIMER)?;
            self.flights.insert(url.to_owned(), Flight { pending, started: Instant::now() });
        }
        Ok(None)
    }

    /// Every page of `path` (`per_page` each, a short page is the last) once all have arrived:
    /// the items and whether there were more than `max_pages`.
    fn get_pages(&mut self, path: &str, per_page: usize, max_pages: usize, pages: &mut Vec<Value>) -> Result<Option<(Vec<Value>, bool)>, Error> {
        loop {
            let page = pages.len() + 1;
            let Some(value) = self.get(&api::api_url(&api::page_path(path, per_page, page)))? else { return Ok(None) };
            let full = value.as_array().is_some_and(|items| items.len() >= per_page);
            pages.push(value);
            if !full || page >= max_pages {
                let items = pages.drain(..).flat_map(|v| match v {
                    Value::Array(items) => items,
                    _ => Vec::new(),
                }).collect();
                return Ok(Some((items, full)));
            }
        }
    }


    /// Reads Details of the selected `iid` again; it is shown from the cache or the list meanwhile.
    pub(crate) fn want_details(&mut self, iid: u64) {
        match &mut self.details {
            Some(partial) if partial.iid == iid => partial.selected = true,
            _ => {
                if let Some(old) = self.details.take().filter(|p| !p.selected) {
                    self.prefetch.push_front(old.iid);
                }
                self.prefetch.retain(|i| *i != iid);
                self.details = Some(Partial { iid, selected: true, mr: None, approvals: None, drafts: None, discussions: None, pages: Vec::new() });
            }
        }
    }

    /// Prepares Details of `iids` in the cache, in this order, after everything the user waits for.
    pub(crate) fn want_prefetch(&mut self, iids: impl IntoIterator<Item = u64>) {
        for iid in iids {
            if !self.prefetch.contains(&iid) && self.details.as_ref().is_none_or(|p| p.iid != iid) {
                self.prefetch.push_back(iid);
            }
        }
    }

    pub(crate) fn want_list(&mut self) {
        self.list_due = true;
    }

    /// Reads the changed files of `mr` page by page.
    pub(crate) fn want_changes(&mut self, project: &str, mr: &MergeRequest) {
        let same = self.changes.as_ref().is_some_and(|c| c.project == project && c.mr.iid == mr.iid && review_diff::head_sha(&c.mr) == review_diff::head_sha(mr));
        match &mut self.changes {
            Some(load) if same => load.ahead = false,
            _ => self.changes = Some(ChangesLoad { project: project.to_owned(), mr: mr.clone(), page: 1, files: Vec::new(), local: Local::Untried, ahead: false }),
        }
    }

    /// Prepares the changed files of `mr` from the local repository while nothing else waits.
    pub(crate) fn want_changes_ahead(&mut self, project: &str, mr: &MergeRequest) {
        if self.changes.is_none() {
            self.changes = Some(ChangesLoad { project: project.to_owned(), mr: mr.clone(), page: 1, files: Vec::new(), local: Local::Untried, ahead: true });
        }
    }

    /// Reads the threads and events of the expanded `iid`.
    pub(crate) fn want_timeline(&mut self, iid: u64) {
        if !self.timelines.iter().any(|t| t.iid == iid) {
            self.timelines.push_back(TimelineLoad { iid, pages: Vec::new(), events: BTreeMap::new() });
        }
    }

    pub(crate) fn timeline_pending(&self, iid: u64) -> bool {
        self.timelines.iter().any(|t| t.iid == iid)
    }

    #[cfg(test)]
    pub(crate) fn debug(&self) -> String {
        format!("details={:?} prefetch={:?} list={} changes={} timelines={} branch={:?} arrived={:?} replays={:?}", self.details.as_ref().map(|p| p.iid), self.prefetch, self.list_due, self.changes.is_some(), self.timelines.len(), self.branch_due, self.arrived.keys().collect::<Vec<_>>(), self.replays.keys().collect::<Vec<_>>())
    }

    #[cfg(test)]
    pub(crate) fn flights_empty(&self) -> bool {
        self.flights.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn flight_count(&self) -> usize {
        self.flights.len()
    }

    /// As if a failure had been a while ago (tests).
    #[cfg(test)]
    pub(crate) fn quiet(&mut self) {
        self.failed_at = None;
    }

    /// Forgets all work (another repository, account or filter); requests in flight are dropped,
    /// which cancels them.
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }
}

impl GitLab {
    /// Runs `work` against the responses it read before; the reads it still needs are started.
    /// `Some` once it ran to the end.
    fn replay<T>(&mut self, job: &'static str, mut work: impl FnMut(&mut GitLab) -> Result<T, Error>) -> Result<Option<T>, Error> {
        let mut ready = self.background.replays.remove(job).unwrap_or_default();
        // Again while every read it is missing has arrived already (a paged list, one page per run).
        for _ in 0..32 {
            let (result, missing, back) = api::replay(ready, || work(self));
            ready = back;
            if missing.is_empty() {
                return result.map(Some);
            }
            let mut waiting = false;
            for url in missing {
                match self.background.get(&url)? {
                    Some(value) => {
                        ready.insert(url, value);
                    }
                    None => waiting = true,
                }
            }
            if waiting {
                break;
            }
        }
        self.background.replays.insert(job, ready);
        Ok(None)
    }

    /// One background step: takes what has arrived and starts what is next. Never waits for
    /// GitLab and never fails the caller: a failed request is logged and the work paused a while.
    pub(crate) fn background_step(&mut self, ctx: &Invocation) {
        if self.background.failed_at.is_some_and(|at| at.elapsed() < AFTER_FAILURE) {
            return;
        }
        let had_work = self.background.has_work();
        self.background.collect();
        if let Err(error) = self.step(ctx) {
            host::log(LogLevel::Warn, &format!("Better GitLab background update: {error}"));
            self.background.clear();
            self.background.failed_at = Some(Instant::now());
            refresh_mr_view(LIST);
            refresh_mr_view(DETAILS);
        }
        // The pages drop their poll once there is nothing left.
        if had_work && !self.background.has_work() {
            refresh_mr_view(LIST);
            refresh_mr_view(DETAILS);
        }
    }

    fn step(&mut self, ctx: &Invocation) -> Result<(), Error> {
        let repo = gitlab_project(ctx)?;
        let project = repo.path.clone();

        // A fetch finishing on its own (no request; just look whether it ended).
        if let Some((job, root, project)) = self.background.finishing.as_mut()
            && let Some(result) = job.poll()
        {
            if result.is_ok() {
                local_diff::remember_root(project, root);
            }
            self.background.finishing = None;
        }
        // In order of what the user waits for; each part starts its requests while there is room.
        // 1. The selected merge request's Details, threads first.
        if let Some(iid) = self.background.details.as_ref().filter(|p| p.selected).map(|p| p.iid) {
            self.details_step(&project, iid)?;
        }
        // 2. The changed files: from the local repository when it can, else GitLab (both meanwhile
        // for a user who waits; whichever ends first is shown).
        if self.background.changes.as_ref().is_some_and(|c| !matches!(c.local, Local::Failed)) {
            self.local_changes_step(&repo)?;
        }
        self.api_changes_step()?;
        // 3. Expanded merge requests' threads and events.
        self.timeline_step(&project)?;
        // 4. The current branch's merge request (status bar, threads in the editor).
        if let Some(force) = self.background.branch_due {
            // The lookup is the editor's usual code, its reads answered by the background.
            match self.replay("branch", |this| this.update_branch(ctx, force)) {
                Ok(None) => {}
                Ok(Some(())) => {
                    self.background.branch_due = None;
                    self.branch_error = None;
                    for path in std::mem::take(&mut self.background.opened) {
                        self.publish_review(&path);
                        self.decorate_threads(&path, ctx.project().as_ref());
                    }
                }
                Err(e) => {
                    self.background.branch_due = None;
                    self.background.opened.clear();
                    self.background.replays.remove("branch");
                    let message = e.to_string();
                    // The same failure (no approved host, no network) is logged once, not on every event.
                    if self.branch_error.as_deref() != Some(message.as_str()) {
                        host::log(LogLevel::Warn, &format!("merge request of the current branch: {message}"));
                    }
                    self.branch_error = Some(message);
                }
            }
        }
        // 5. What changed in the list since it was read.
        if self.background.list_due && self.replay("list", |this| this.refresh_list_in_background(ctx))?.is_some() {
                self.background.list_due = false;
                let branch = self.branch.as_ref().and_then(|b| b.mr.as_ref()).map(|mr| mr.iid);
                let first: Vec<u64> = branch.into_iter().chain(self.list.iter().take(crate::mr_view::PREFETCH).map(|mr| mr.iid)).collect();
                self.background.want_prefetch(first);
        }
        // 6. Details of other merge requests, prepared in the cache.
        if self.background.details.is_none() {
            while let Some(iid) = self.background.prefetch.pop_front() {
                let fresh = cache::load_details(&project, iid).is_some_and(|s| {
                    cache::now_secs().saturating_sub(s.at) < cache::FRESH_SECS * 5
                        && self.list.iter().find(|mr| mr.iid == iid).is_none_or(|mr| mr.updated_at == s.mr.updated_at)
                });
                if !fresh {
                    self.background.details = Some(Partial { iid, selected: false, mr: None, approvals: None, drafts: None, discussions: None, pages: Vec::new() });
                    break;
                }
            }
        }
        if let Some(iid) = self.background.details.as_ref().filter(|p| !p.selected).map(|p| p.iid) {
            self.details_step(&project, iid)?;
        }
        Ok(())
    }

    /// GitLab's pages of the changed files, shown as they arrive.
    fn api_changes_step(&mut self) -> Result<(), Error> {
        let Some(load) = self.background.changes.as_ref().filter(|c| matches!(c.local, Local::Failed) || (matches!(c.local, Local::Fetching { .. }) && !c.ahead)) else {
            return Ok(());
        };
        let url = api::api_url(&api::page_path(&api::mr_path(&load.project, load.mr.iid, "/diffs"), api::DIFFS_PER_PAGE, load.page));
        let Some(value) = self.background.get(&url)? else { return Ok(()) };
        let files: Vec<FileDiff> = api::parse_value(value)?;
        let load = self.background.changes.as_mut().expect("checked above");
        let more = files.len() >= api::DIFFS_PER_PAGE && load.page < api::MAX_PAGES;
        load.files.extend(files);
        load.page += 1;
        if more {
            // The tree grows page by page.
            refresh_mr_view(DETAILS);
            return self.api_changes_step();
        }
        let load = self.background.changes.take().expect("checked above");
        if Self::selected() == Some(load.mr.iid) {
            self.diffs = Some((load.mr.iid, load.files.clone()));
        }
        // A fetch still running finishes on its own: the next reads come from git.
        if let Local::Fetching { job, root, .. } = load.local {
            self.background.finishing = Some((job, root, load.project.clone()));
        }
        review_diff::store_changes(&load.project, &load.mr, load.files);
        refresh_mr_view(DETAILS);
        Ok(())
    }

    /// The threads, then the events of the expanded merge requests; their requests run side by side.
    fn timeline_step(&mut self, project: &str) -> Result<(), Error> {
        let mut index = 0;
        while index < self.background.timelines.len() {
            let iid = self.background.timelines[index].iid;
            let mut done = true;
            if !self.threads.contains_key(&iid) {
                let mut pages = std::mem::take(&mut self.background.timelines[index].pages);
                let path = api::mr_path(project, iid, "/discussions");
                match self.background.get_pages(&path, 100, api::MAX_PAGES, &mut pages)? {
                    Some((items, _)) => {
                        let mut threads: Vec<Discussion> = api::parse_value(Value::Array(items))?;
                        threads.retain(|d| !d.notes.is_empty());
                        self.threads.insert(iid, threads);
                        refresh_mr_view(LIST);
                    }
                    None => {
                        self.background.timelines[index].pages = pages;
                        done = false;
                    }
                }
            }
            if preference(EVENTS_KEY, true) && !self.events.contains_key(&iid) {
                for kind in api::EVENT_KINDS {
                    if self.background.timelines[index].events.contains_key(kind) {
                        continue;
                    }
                    let url = api::api_url(&api::mr_path(project, iid, &format!("/resource_{kind}_events?per_page=100")));
                    match self.background.get(&url)? {
                        Some(value) => {
                            let list: Vec<Value> = api::parse_value(value)?;
                            let events = list.iter().map(|e| api::timeline_event(kind, e)).collect();
                            self.background.timelines[index].events.insert(kind, events);
                        }
                        None => done = false,
                    }
                }
                if done {
                    let mut events: Vec<TimelineEvent> = std::mem::take(&mut self.background.timelines[index].events).into_values().flatten().collect();
                    events.sort_by(|a, b| a.created_at.cmp(&b.created_at));
                    self.events.insert(iid, events);
                }
            }
            if done {
                self.background.timelines.remove(index);
                refresh_mr_view(LIST);
            } else {
                index += 1;
            }
        }
        Ok(())
    }

    /// One step of reading the changes locally: check the commits, start or poll the fetch, diff.
    /// Never makes the plugin wait for the network; any failure hands over to the API.
    fn local_changes_step(&mut self, repo: &crate::Repo) -> Result<bool, Error> {
        let load = self.background.changes.as_mut().expect("the caller checked");
        // A merge request shown from the list doesn't say which commits it compares yet.
        if load.mr.diff_refs.is_none() {
            let url = api::api_url(&api::mr_path(&load.project, load.mr.iid, ""));
            let Some(value) = self.background.get(&url)? else { return Ok(true) };
            let mr: MergeRequest = api::parse_value(value)?;
            let load = self.background.changes.as_mut().expect("still there");
            if let Some(details) = self.details.as_mut().filter(|d| d.mr.iid == mr.iid) {
                details.mr = mr.clone();
            }
            load.mr = mr;
            return Ok(true);
        }
        let refs = load.mr.diff_refs.clone().expect("checked above");
        let (base, head) = (refs.base_sha.clone(), refs.head_sha.clone());
        let outcome: Result<Option<Vec<FileDiff>>, String> = match &mut load.local {
            Local::Untried => {
                let root = local_diff::root_for(&repo.status.root);
                if root.is_empty() || load.project != repo.path || !local_diff::is_sha(&base) || !local_diff::is_sha(&head) {
                    Err("no local repository of this project".into())
                } else if local_diff::has_commits(&root, &[&head, &base]) {
                    local_diff::diff(&root, &base, &head).map(Some).map_err(|e| e.to_string())
                } else {
                    let attempts = local_diff::fetch_attempts(&repo.remote, load.mr.iid, &load.mr.target_branch, &[&head, &base]);
                    let args: Vec<&str> = attempts[0].iter().map(String::as_str).collect();
                    match local_diff::Job::start(&root, &args) {
                        Ok(job) => {
                            load.local = Local::Fetching { job, next: 1, started: Instant::now(), root };
                            refresh_mr_view(DETAILS);
                            Ok(None)
                        }
                        Err(e) => Err(e.to_string()),
                    }
                }
            }
            Local::Fetching { job, next, started, root } => match job.poll() {
                None if started.elapsed() > FETCH_LIMIT => Err("the fetch took too long".into()),
                None => return Ok(false),
                Some(result) => {
                    let root = root.clone();
                    if result.is_ok() && local_diff::has_commits(&root, &[&head, &base]) {
                        local_diff::diff(&root, &base, &head).map(Some).map_err(|e| e.to_string())
                    } else {
                        let attempts = local_diff::fetch_attempts(&repo.remote, load.mr.iid, &load.mr.target_branch, &[&head, &base]);
                        match attempts.get(*next) {
                            Some(args) => {
                                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                                match local_diff::Job::start(&root, &args) {
                                    Ok(new_job) => {
                                        *job = new_job;
                                        *next += 1;
                                        *started = Instant::now();
                                        Ok(None)
                                    }
                                    Err(e) => Err(e.to_string()),
                                }
                            }
                            None => Err(result.err().unwrap_or_else(|| "the commits are not on the remote".into())),
                        }
                    }
                }
            },
            Local::Failed => unreachable!("the caller checked"),
        };
        match outcome {
            Ok(None) => {}
            Ok(Some(files)) => {
                let load = self.background.changes.take().expect("still there");
                local_diff::remember_root(&load.project, &local_diff::root_for(&repo.status.root));
                host::log(LogLevel::Info, &format!("Better GitLab: {} changed files read from the local repository", files.len()));
                if Self::selected() == Some(load.mr.iid) {
                    self.diffs = Some((load.mr.iid, files.clone()));
                }
                review_diff::store_changes(&load.project, &load.mr, files);
                refresh_mr_view(DETAILS);
            }
            Err(why) if load.ahead => {
                host::log(LogLevel::Info, &format!("Better GitLab: changes not prepared locally: {why}"));
                self.background.changes = None;
            }
            Err(why) => {
                host::log(LogLevel::Info, &format!("Better GitLab: changes read from GitLab, not locally: {why}"));
                load.local = Local::Failed;
                refresh_mr_view(DETAILS);
            }
        }
        Ok(true)
    }

    /// Details of `iid`: the threads, the merge request, approvals and your pending review, read
    /// side by side; shown (and cached) once all are in.
    fn details_step(&mut self, project: &str, iid: u64) -> Result<(), Error> {
        let path = |rest: &str| api::mr_path(project, iid, rest);
        let partial = self.background.details.as_mut().expect("the caller checked");
        let selected = partial.selected;
        // The threads first: what the opened merge request's page waits for most.
        if partial.discussions.is_none() {
            let mut pages = std::mem::take(&mut partial.pages);
            let result = self.background.get_pages(&path("/discussions"), 100, api::MAX_PAGES, &mut pages);
            let partial = self.background.details.as_mut().expect("still there");
            partial.pages = pages;
            if let Some((items, _)) = result? {
                let mut discussions: Vec<Discussion> = api::parse_value(Value::Array(items))?;
                discussions.retain(|d| !d.notes.is_empty());
                if selected && Self::selected() == Some(iid) {
                    self.threads.insert(iid, discussions.clone());
                    refresh_mr_view(DETAILS);
                }
                self.background.details.as_mut().expect("still there").discussions = Some(discussions);
            }
        }
        if self.background.details.as_ref().is_some_and(|p| p.mr.is_none())
            && let Some(value) = self.background.get(&api::api_url(&path("")))?
        {
            self.background.details.as_mut().expect("still there").mr = Some(api::parse_value(value)?);
        }
        if self.background.details.as_ref().is_some_and(|p| p.approvals.is_none())
            && let Some(value) = self.background.get(&api::api_url(&path("/approvals")))?
        {
            self.background.details.as_mut().expect("still there").approvals = Some(api::parse_value(value)?);
        }
        if self.background.details.as_ref().is_some_and(|p| p.drafts.is_none())
            && let Some(value) = self.background.get(&api::api_url(&path("/draft_notes")))?
        {
            self.background.details.as_mut().expect("still there").drafts = Some(api::parse_value(value)?);
        }
        let complete = self.background.details.as_ref().is_some_and(|p| p.mr.is_some() && p.approvals.is_some() && p.drafts.is_some() && p.discussions.is_some());
        if !complete {
            return Ok(());
        }
        let partial = self.background.details.take().expect("checked above");
        let snapshot = cache::DetailsSnapshot {
            at: cache::now_secs(),
            mr: partial.mr.expect("checked"),
            approvals: partial.approvals.expect("checked"),
            drafts: partial.drafts.expect("checked"),
            discussions: partial.discussions.expect("checked"),
        };
        cache::save_details(project, &snapshot);
        // Shown when it is still the selected merge request; the cache has it either way.
        if Self::selected() == Some(iid) {
            // Where git reads changes locally, they are prepared too: Changes then opens at once.
            if snapshot.mr.diff_refs.is_some() && review_diff::cached_changes(project, &snapshot.mr).is_none() {
                self.background.want_changes_ahead(project, &snapshot.mr);
            }
            self.apply_snapshot(snapshot);
            refresh_mr_view(DETAILS);
        }
        Ok(())
    }
}
