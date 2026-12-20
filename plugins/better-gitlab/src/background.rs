//! Reading from GitLab in the background, one request per step.
//!
//! The plugin runs on one thread: while it waits for GitLab, every click of the user waits too.
//! So background work (the list's update, Details shown from the cache or from the list, the
//! changed files, an expanded merge request's timeline, preparing Details of other merge
//! requests) never runs inside a user's action. The page asks for one step at a time (a
//! background poll with the `tick` message) only while the user is not clicking or typing, and
//! each step makes at most one GitLab request, so a click waits at most for that one request.

use crate::api::{self, Approvals, Discussion, DraftNote, FileDiff, MergeRequest, TimelineEvent};
use crate::{DETAILS, EVENTS_KEY, GitLab, LIST, cache, gitlab_project, local_diff, preference, refresh_mr_view, review_diff};
use openidea_plugin::{Error, Invocation, LogLevel, host};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// The message of the page's background poll.
pub(crate) const TICK: &str = "tick";
/// How often the page asks for the next step while there is work.
pub(crate) const TICK_MS: u32 = 150;
/// No background request starts this soon after the user's last action: shorter for what the
/// user is waiting to see (the opened merge request, its files, an expanded timeline), longer for
/// work nobody waits for yet (the list's update, preparing other merge requests).
pub(crate) const URGENT_QUIET_MS: u32 = 500;
pub(crate) const IDLE_QUIET_MS: u32 = 2500;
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
    events: Vec<TimelineEvent>,
    kind: usize,
}

#[derive(Default)]
pub(crate) struct Background {
    details: Option<Partial>,
    prefetch: VecDeque<u64>,
    list_due: bool,
    changes: Option<ChangesLoad>,
    timelines: VecDeque<TimelineLoad>,
    last_user: Option<Instant>,
    failed_at: Option<Instant>,
    /// A fetch left to finish after GitLab's API was faster: (job, repository root, project).
    finishing: Option<(local_diff::Job, String, String)>,
}

impl Background {
    /// The user clicked or typed: background requests wait.
    pub(crate) fn user_acted(&mut self) {
        self.last_user = Some(Instant::now());
    }

    /// Work the user is waiting to see.
    pub(crate) fn urgent(&self) -> bool {
        self.details.as_ref().is_some_and(|p| p.selected && p.discussions.is_none())
            || self.changes.as_ref().is_some_and(|c| !c.ahead)
            || self.timelines.front().is_some_and(|t| t.kind == 0 && t.events.is_empty())
    }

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

    /// How long the page waits after the user's last input before asking for a step.
    pub(crate) fn quiet_ms(&self) -> u32 {
        if self.urgent() { URGENT_QUIET_MS } else { IDLE_QUIET_MS }
    }

    pub(crate) fn has_work(&self) -> bool {
        self.details.is_some() || !self.prefetch.is_empty() || self.list_due || self.changes.is_some() || !self.timelines.is_empty() || self.finishing.is_some()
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
                self.details = Some(Partial { iid, selected: true, mr: None, approvals: None, drafts: None, discussions: None });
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
            self.timelines.push_back(TimelineLoad { iid, events: Vec::new(), kind: 0 });
        }
    }

    pub(crate) fn timeline_pending(&self, iid: u64) -> bool {
        self.timelines.iter().any(|t| t.iid == iid)
    }

    /// As if the user had been idle for a while (tests).
    #[cfg(test)]
    pub(crate) fn quiet(&mut self) {
        self.last_user = None;
        self.failed_at = None;
    }

    /// Forgets all work (another repository, account or filter).
    pub(crate) fn clear(&mut self) {
        let last_user = self.last_user;
        *self = Self { last_user, ..Self::default() };
    }
}

impl GitLab {
    /// One background step, asked for by the page's poll. Never fails the page: a failed request
    /// is logged and the work paused for a while.
    pub(crate) fn background_step(&mut self, ctx: &Invocation) {
        let background = &self.background;
        let quiet = Duration::from_millis(u64::from(background.quiet_ms()));
        if background.last_user.is_some_and(|at| at.elapsed() < quiet) || background.failed_at.is_some_and(|at| at.elapsed() < AFTER_FAILURE) {
            return;
        }
        let had_work = self.background.has_work();
        if let Err(error) = self.step(ctx) {
            host::log(LogLevel::Warn, &format!("Better GitLab background update: {error}"));
            self.background.failed_at = Some(Instant::now());
            // The part that failed is dropped; what the user opens later asks again.
            self.background.details = None;
            self.background.changes = None;
            self.background.timelines.clear();
            self.background.list_due = false;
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
        let api = api::Project(&project);

        // 0. A fetch finishing on its own (no request; just look whether it ended).
        if let Some((job, root, project)) = self.background.finishing.as_mut()
            && let Some(result) = job.poll()
        {
            if result.is_ok() {
                local_diff::remember_root(project, root);
            }
            self.background.finishing = None;
        }
        // 1. What the user is looking at: the selected merge request's threads.
        if let Some(iid) = self.background.details.as_ref().filter(|p| p.selected && p.discussions.is_none()).map(|p| p.iid) {
            return self.details_step(&project, iid);
        }
        // 2. The changed files of the Changes section: from the local repository when it can, else GitLab.
        // While a fetch runs, the other work goes on (its process does not hold the plugin).
        if self.background.changes.as_ref().is_some_and(|c| !matches!(c.local, Local::Failed)) && self.local_changes_step(&repo)? {
            return Ok(());
        }
        // GitLab's pages meanwhile for a user who waits; whichever ends first is shown.
        if let Some(load) = self.background.changes.as_mut().filter(|c| matches!(c.local, Local::Failed) || (matches!(c.local, Local::Fetching { .. }) && !c.ahead)) {
            let (files, more) = api::Project(&load.project).diffs_page(load.mr.iid, load.page)?;
            load.files.extend(files);
            load.page += 1;
            if more {
                // The tree grows page by page.
                refresh_mr_view(DETAILS);
            } else {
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
            }
            return Ok(());
        }
        // 3. An expanded merge request's threads, then its events.
        if let Some(load) = self.background.timelines.front_mut() {
            let iid = load.iid;
            if let std::collections::btree_map::Entry::Vacant(entry) = self.threads.entry(iid) {
                entry.insert(api.discussions(iid)?);
                refresh_mr_view(LIST);
                return Ok(());
            }
            if preference(EVENTS_KEY, true) && !self.events.contains_key(&iid) && load.kind < api::EVENT_KINDS.len() {
                let kind = api::EVENT_KINDS[load.kind];
                load.events.extend(api.events_of(iid, kind)?);
                load.kind += 1;
                if load.kind < api::EVENT_KINDS.len() {
                    return Ok(());
                }
                let mut events = std::mem::take(&mut load.events);
                events.sort_by(|a, b| a.created_at.cmp(&b.created_at));
                self.events.insert(iid, events);
            }
            self.background.timelines.pop_front();
            refresh_mr_view(LIST);
            return Ok(());
        }
        // 4. The rest of the selected merge request's Details (approvals, merge state, your review).
        if let Some(iid) = self.background.details.as_ref().filter(|p| p.selected).map(|p| p.iid) {
            return self.details_step(&project, iid);
        }
        // 5. What changed in the list since it was read.
        if self.background.list_due {
            self.background.list_due = false;
            self.refresh_list_in_background(ctx)?;
            let branch = self.branch.as_ref().and_then(|b| b.mr.as_ref()).map(|mr| mr.iid);
            let first: Vec<u64> = branch.into_iter().chain(self.list.iter().take(crate::mr_view::PREFETCH).map(|mr| mr.iid)).collect();
            self.background.want_prefetch(first);
            return Ok(());
        }
        // 6. Details of other merge requests, prepared in the cache.
        if self.background.details.is_none() {
            while let Some(iid) = self.background.prefetch.pop_front() {
                let fresh = cache::load_details(&project, iid).is_some_and(|s| {
                    cache::now_secs().saturating_sub(s.at) < cache::FRESH_SECS * 5
                        && self.list.iter().find(|mr| mr.iid == iid).is_none_or(|mr| mr.updated_at == s.mr.updated_at)
                });
                if !fresh {
                    self.background.details = Some(Partial { iid, selected: false, mr: None, approvals: None, drafts: None, discussions: None });
                    break;
                }
            }
        }
        if let Some(iid) = self.background.details.as_ref().map(|p| p.iid) {
            return self.details_step(&project, iid);
        }
        Ok(())
    }

    /// One step of reading the changes locally: check the commits, start or poll the fetch, diff.
    /// Never makes the plugin wait for the network; any failure hands over to the API.
    fn local_changes_step(&mut self, repo: &crate::Repo) -> Result<bool, Error> {
        let load = self.background.changes.as_mut().expect("the caller checked");
        // A merge request shown from the list doesn't say which commits it compares yet.
        if load.mr.diff_refs.is_none() {
            let mr = api::Project(&load.project).merge_request(load.mr.iid)?;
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

    /// The next piece of Details of `iid`: the merge request, approvals, pending review, threads.
    fn details_step(&mut self, project: &str, iid: u64) -> Result<(), Error> {
        let api = api::Project(project);
        let partial = self.background.details.as_mut().expect("the caller checked");
        // The threads first: what the opened merge request's page waits for most.
        if partial.discussions.is_none() {
            let discussions = api.discussions(iid)?;
            if partial.selected && Self::selected() == Some(iid) {
                self.threads.insert(iid, discussions.clone());
                refresh_mr_view(DETAILS);
            }
            self.background.details.as_mut().expect("still there").discussions = Some(discussions);
            return Ok(());
        }
        if partial.mr.is_none() {
            partial.mr = Some(api.merge_request(iid)?);
            return Ok(());
        }
        if partial.approvals.is_none() {
            partial.approvals = Some(api.approvals(iid)?);
            return Ok(());
        }
        if partial.drafts.is_none() {
            partial.drafts = Some(api.draft_notes(iid)?);
        }
        let partial = self.background.details.take().expect("checked above");
        let snapshot = cache::DetailsSnapshot {
            at: cache::now_secs(),
            mr: partial.mr.expect("read first"),
            approvals: partial.approvals.expect("read second"),
            drafts: partial.drafts.expect("read third"),
            discussions: partial.discussions.expect("read first"),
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
