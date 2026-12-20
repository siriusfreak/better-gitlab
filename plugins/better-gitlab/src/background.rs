//! Reading from GitLab in the background, one request per step.
//!
//! The plugin runs on one thread: while it waits for GitLab, every click of the user waits too.
//! So background work (the list's update, Details shown from the cache or from the list, the
//! changed files, an expanded merge request's timeline, preparing Details of other merge
//! requests) never runs inside a user's action. The page asks for one step at a time (a
//! background poll with the `tick` message) only while the user is not clicking or typing, and
//! each step makes at most one GitLab request, so a click waits at most for that one request.

use crate::api::{self, Approvals, Discussion, DraftNote, FileDiff, MergeRequest, TimelineEvent};
use crate::{DETAILS, EVENTS_KEY, GitLab, LIST, cache, gitlab_project, preference, refresh_mr_view, review_diff};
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
}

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
}

impl Background {
    /// The user clicked or typed: background requests wait.
    pub(crate) fn user_acted(&mut self) {
        self.last_user = Some(Instant::now());
    }

    /// Work the user is waiting to see.
    pub(crate) fn urgent(&self) -> bool {
        self.details.as_ref().is_some_and(|p| p.selected && p.discussions.is_none())
            || self.changes.is_some()
            || self.timelines.front().is_some_and(|t| t.kind == 0 && t.events.is_empty())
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
        self.details.is_some() || !self.prefetch.is_empty() || self.list_due || self.changes.is_some() || !self.timelines.is_empty()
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
        if !same {
            self.changes = Some(ChangesLoad { project: project.to_owned(), mr: mr.clone(), page: 1, files: Vec::new() });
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

        // 1. What the user is looking at: the selected merge request's threads.
        if let Some(iid) = self.background.details.as_ref().filter(|p| p.selected && p.discussions.is_none()).map(|p| p.iid) {
            return self.details_step(&project, iid);
        }
        // 2. The changed files of the Changes section.
        if let Some(load) = self.background.changes.as_mut() {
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
            self.apply_snapshot(snapshot);
            refresh_mr_view(DETAILS);
        }
        Ok(())
    }
}
