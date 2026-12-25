//! The merge request page of Details (Overview and Discussion): a header with the state, checks and
//! the main actions, the rendered description, and the threads with in-place reply, resolve and
//! reactions. The web view component `web/gitlab-mr.js` draws it from the JSON built here and sends
//! the actions back as `{"gl": …}` messages.
//!
//! Data comes from memory, else from the storage cache (shown at once, then refreshed by a
//! background poll), else from GitLab. Actions update the page optimistically and refresh after.
use openidea_plugin::host::{self, storage};
use openidea_plugin::views::{Body, View};
use openidea_plugin::{Error, Invocation};
use serde_json::{Value, json};

use crate::api::{self, Discussion, Note};
use crate::cache::{self, DetailsSnapshot};
use crate::sections::Section;
use crate::{
    AS_DRAFT_KEY, DETAILS, Details, GitLab, branch, checkout, copy_link, gitlab_project, is_window_repository, markdown, merge_status_label,
    pipeline_label, preference, refresh_mr_view, safe, state_label,
};

pub(crate) const KIND: &str = "gitlab-mr";
/// How many merge requests of the list the background prepares after the list is updated.
pub(crate) const PREFETCH: usize = 10;

/// Bots: GitLab's own flag, else the usual naming of bot accounts.
fn is_bot(user: &api::User) -> bool {
    let name = user.username.to_ascii_lowercase();
    user.bot || name.ends_with("bot") || name.ends_with("[bot]") || name.contains("-bot") || name.contains("_bot") || name.starts_with("bot-")
}

fn note_json(note: &Note, me: &str, base: &str) -> Value {
    json!({
        "id": note.id,
        "author": note.author.username,
        "name": note.author.name,
        "bot": is_bot(&note.author),
        "own": !me.is_empty() && note.author.username == me,
        "at": note.created_at,
        "html": markdown::fragment(&note.body, base),
        "system": note.system,
    })
}

fn thread_json(thread: &Discussion, me: &str, base: &str) -> Value {
    let first = &thread.notes[0];
    let (path, line) = first.location().map(|(p, l)| (Some(p.to_owned()), Some(l))).unwrap_or((None, None));
    json!({
        "id": thread.id,
        "resolvable": thread.resolvable(),
        "resolved": thread.resolvable() && thread.resolved(),
        "system": thread.is_system(),
        "path": path,
        "line": line,
        "notes": thread.notes.iter().map(|n| note_json(n, me, base)).collect::<Vec<_>>(),
    })
}

impl GitLab {
    pub(crate) fn apply_snapshot(&mut self, snapshot: DetailsSnapshot) {
        let iid = snapshot.mr.iid;
        self.details_partial = None;
        self.threads.insert(iid, snapshot.discussions);
        self.details_at = Some((iid, snapshot.at));
        self.details = Some(Details {
            remove_source_branch: snapshot.mr.force_remove_source_branch.unwrap_or(false),
            squash: snapshot.mr.squash,
            mr: snapshot.mr,
            approvals: snapshot.approvals,
            drafts: snapshot.drafts,
        });
    }

    fn snapshot(&self, iid: u64) -> Option<DetailsSnapshot> {
        if self.details_partial == Some(iid) {
            return None;
        }
        let details = self.details.as_ref().filter(|d| d.mr.iid == iid)?;
        Some(DetailsSnapshot {
            at: self.details_at.filter(|(i, _)| *i == iid).map_or(0, |(_, at)| at),
            mr: details.mr.clone(),
            approvals: details.approvals.clone(),
            drafts: details.drafts.clone(),
            discussions: self.threads.get(&iid).cloned().unwrap_or_default(),
        })
    }

    /// Whether Details of `iid` should be read again from GitLab (shown from the cache, or old).
    pub(crate) fn details_stale(&self, iid: u64) -> bool {
        self.details_at.is_none_or(|(i, at)| i != iid || cache::now_secs().saturating_sub(at) >= cache::FRESH_SECS)
    }

    /// Reads Details of `iid` from GitLab now and keeps it in memory and in the cache.
    pub(crate) fn refresh_details(&mut self, project: &str, iid: u64) -> Result<(), Error> {
        let snapshot = cache::fetch_details(project, iid)?;
        cache::save_details(project, &snapshot);
        self.apply_snapshot(snapshot);
        Ok(())
    }

    /// Loads Details of `iid`: memory, else the cache (`true`: shown from the cache, refresh it), else GitLab.
    pub(crate) fn load_details_cached(&mut self, project: &str, iid: u64) -> Result<bool, Error> {
        if self.details.as_ref().is_some_and(|d| d.mr.iid == iid) {
            return Ok(self.details_stale(iid));
        }
        if let Some(snapshot) = cache::load_details(project, iid) {
            self.apply_snapshot(snapshot);
            return Ok(true);
        }
        // Not read yet: shown at once from the list (title, author, branches, description), the
        // rest arrives in the background.
        let listed = self.list.iter().find(|mr| mr.iid == iid).cloned().or_else(|| {
            // After a restart the list may not be shown yet: its cached copy has the merge request too.
            let key = format!("{}&{}", crate::filter(), crate::extra_filter());
            cache::load_list(project, &key)?.mrs.into_iter().find(|mr| mr.iid == iid)
        });
        if let Some(mr) = listed {
            let known_threads = self.threads.get(&iid).cloned();
            let partial_threads = known_threads.is_none();
            self.apply_snapshot(DetailsSnapshot { at: 0, mr, approvals: Default::default(), drafts: Vec::new(), discussions: known_threads.unwrap_or_default() });
            if partial_threads {
                self.threads.remove(&iid);
            }
            self.details_partial = Some(iid);
            self.background.want_details(iid);
            return Ok(true);
        }
        let _task = host::begin_task("Loading merge request", false);
        self.refresh_details(project, iid)?;
        Ok(false)
    }

    /// The Overview or Discussion page of the selected merge request.
    pub(crate) fn render_mr_page(&mut self, ctx: &Invocation, section: Section) -> Result<View, Error> {
        let Some(iid) = Self::selected() else {
            return Ok(View::message("Select a merge request in the Merge Requests tab: click it, or double-click it to open it here."));
        };
        let repo = gitlab_project(ctx)?;
        let stale = self.load_details_cached(&repo.path, iid)?;
        let loading = self.details_partial == Some(iid);
        let me = self.me().map(|me| me.username).unwrap_or_default();
        let details = self.details.as_ref().ok_or("The merge request is not loaded; refresh it.")?;
        let mr = &details.mr;
        // The same base the link check uses (`open_markdown_link`), so relative links open.
        let base = format!("{}/{}/-/merge_requests/{iid}", api::server(), repo.path);
        let mut threads: Vec<&Discussion> = self.threads.get(&iid).map(|t| t.iter().filter(|d| !d.notes.is_empty()).collect()).unwrap_or_default();
        // File and line order: the order Address Review Comments walks them in.
        threads.sort_by(|a, b| {
            let at = |d: &Discussion| d.notes.first().and_then(|n| n.location()).map(|(p, l)| (p.to_owned(), l));
            match (at(a), at(b)) {
                (Some(x), Some(y)) => x.cmp(&y),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            }
        });
        let unresolved = threads.iter().filter(|d| d.resolvable() && !d.resolved()).count();
        let local = branch::local_branch(mr);
        let window = is_window_repository(&repo, ctx);
        let checked_out = window && repo.status.branch.as_deref() == Some(local.as_str());
        // With the branch checked out: threads whose lines were edited locally since (likely fixed).
        let changed = match checked_out {
            true => {
                let head = details.mr.diff_refs.as_ref().map(|r| r.head_sha.clone()).unwrap_or_default();
                let all: Vec<Discussion> = threads.iter().filter(|d| d.resolvable() && !d.resolved()).map(|d| (*d).clone()).collect();
                crate::address::changed_locally(&crate::local_diff::root_for(&repo.status.root), &head, &all)
            }
            false => Default::default(),
        };
        let given = details.approvals.approved_by.len();
        let can_merge = mr.user.as_ref().is_some_and(|u| u.can_merge);
        let merge_status = mr.detailed_merge_status.as_deref().unwrap_or("");
        let opened = mr.state == "opened";

        let mut menu: Vec<(&str, String)> = Vec::new();
        if opened {
            for (key, label) in crate::attributes::ATTRIBUTES {
                menu.push((key, format!("Edit {label}…")));
            }
            menu.push(("draft", if mr.draft { "Mark as Ready".into() } else { "Mark as Draft".into() }));
            if !mr.reviewers.is_empty() {
                menu.push(("rerequest-review", "Re-request Review…".into()));
            }
            menu.push(("rebase", "Rebase onto Target".into()));
            menu.push(("close", "Close Merge Request…".into()));
        }
        if mr.state == "closed" {
            menu.push(("reopen", "Reopen".into()));
        }
        menu.extend([
            ("copy", "Copy Link".into()),
            ("open-existing-worktree", "Open Existing Worktree".into()),
            ("open-overview-snapshot", "Open MR Snapshot".into()),
            ("open-diff-snapshot", "Open Diff Snapshot".into()),
            ("timeline", "Activity Table".into()),
            ("refresh", "Refresh".into()),
        ]);

        let data = json!({
            "section": match section { Section::Discussion => "discussion", _ => "overview" },
            "iid": mr.iid,
            "title": mr.title,
            "state": mr.state,
            "stateLabel": state_label(&mr.state),
            "draft": mr.draft,
            "webUrl": mr.web_url,
            "author": {"username": mr.author.username, "name": mr.author.name},
            "source": mr.source_branch,
            "target": mr.target_branch,
            "localBranch": local,
            "checkedOut": checked_out,
            "canCheckout": window && mr.state != "merged",
            "pipeline": mr.head_pipeline.as_ref().map(|p| json!({"status": p.status, "label": pipeline_label(&p.status), "url": p.web_url})),
            "approvals": {
                "given": given,
                "left": details.approvals.approvals_left,
                "by": details.approvals.approved_by.iter().map(|a| a.user.username.clone()).collect::<Vec<_>>(),
                "canApprove": opened && details.approvals.user_can_approve && !details.approvals.user_has_approved,
                "hasApproved": details.approvals.user_has_approved,
            },
            "merge": {
                "canMerge": opened && can_merge,
                "mergeable": merge_status == "mergeable",
                "status": merge_status_label(merge_status),
                "squash": details.squash,
                "removeSource": details.remove_source_branch,
                "needsRebase": merge_status == "need_rebase",
            },
            "conflicts": mr.has_conflicts || merge_status == "conflict",
            "unresolved": unresolved,
            "labels": mr.labels,
            "reviewers": mr.reviewers.iter().map(|u| u.username.clone()).collect::<Vec<_>>(),
            "assignees": mr.assignees.iter().map(|u| u.username.clone()).collect::<Vec<_>>(),
            "milestone": mr.milestone.as_ref().map(|m| m.title.clone()),
            "descriptionHtml": markdown::fragment(mr.description.as_deref().unwrap_or(""), &base),
            "drafts": details.drafts.len(),
            "me": me,
            "replyAsDraft": preference(AS_DRAFT_KEY, true),
            "reactions": safe::EMOJIS.iter().take(4).map(|name| json!({"name": name, "glyph": emoji_glyph(name)})).collect::<Vec<_>>(),
            "threads": threads.iter().map(|t| {
                let mut json = thread_json(t, &me, &base);
                json["changedLocally"] = Value::Bool(changed.contains(&t.id));
                json
            }).collect::<Vec<_>>(),
            "resolvable": threads.iter().filter(|d| d.resolvable()).count(),
            "resolvedCount": threads.iter().filter(|d| d.resolvable() && d.resolved()).count(),
            "changes": self.diffs.as_ref().filter(|(i, _)| *i == iid).map(|(_, f)| f.len()),
            "menu": menu.iter().map(|(id, label)| json!({"id": id, "label": label})).collect::<Vec<_>>(),
            "message": self.status,
            "updating": stale,
            // Only the list's data so far: approvals, merge state and threads are still being read.
            "loading": loading,
        });
        if stale {
            self.background.want_details(iid);
        }
        let body = Body::Other { kind: KIND.into(), data: data.to_string() };
        Ok(View::new(body))
    }

    /// A `{"gl": …}` message of the merge request page. `Ok(false)`: not one of ours.
    pub(crate) fn handle_mr_message(&mut self, raw: &str, ctx: &Invocation) -> Result<bool, Error> {
        if raw.len() > 64 * 1024 {
            return Ok(false);
        }
        let Ok(message) = serde_json::from_str::<Value>(raw) else { return Ok(false) };
        let Some(action) = message["gl"].as_str() else { return Ok(false) };
        let repo = gitlab_project(ctx)?;
        let iid = self.checked_selection(&repo, ctx)?;
        if message["iid"].as_u64().is_some_and(|sent| sent != iid) {
            return Err(Error::Stale);
        }
        let api = api::Project(&repo.path);
        let text = |key: &str| message[key].as_str().unwrap_or("").to_owned();

        if self.handle_changes_page(action, &message, ctx)? {
            return Ok(true);
        }

        if action == "refresh" {
            self.background.want_details(iid);
            refresh_mr_view(DETAILS);
            return Ok(true);
        }

        self.load_details_cached(&repo.path, iid)?;
        let mr = self.details.as_ref().map(|d| d.mr.clone()).ok_or(Error::Stale)?;
        let _task = host::begin_task("Updating merge request", false);
        let done: Option<String> = match action {
            "reply" | "comment" => {
                let body = text("body");
                if body.trim().is_empty() {
                    return Err("Write a comment first.".into());
                }
                let as_draft = message["draft"].as_bool().unwrap_or(true);
                storage::set(AS_DRAFT_KEY, &as_draft.to_string())?;
                let thread = (action == "reply").then(|| text("thread"));
                if let Some(thread) = &thread {
                    safe::discussion_id(thread)?;
                }
                match (as_draft, thread.as_deref()) {
                    (true, thread) => api.create_draft(iid, &body, None, thread)?,
                    (false, Some(thread)) => api.reply(iid, thread, &body)?,
                    (false, None) => api.discuss(iid, &body, None)?,
                }
                if !as_draft {
                    // Shown at once; the refresh brings GitLab's copy.
                    let me = self.me()?;
                    let note = Note { id: 0, body: body.clone(), author: me, created_at: String::new(), ..Note::default() };
                    let threads = self.threads.entry(iid).or_default();
                    match thread.and_then(|id| threads.iter_mut().find(|d| d.id == id)) {
                        Some(found) => found.notes.push(note),
                        None => threads.push(Discussion { id: String::new(), notes: vec![note] }),
                    }
                } else if let Some(details) = self.details.as_mut() {
                    details.drafts.push(api::DraftNote { note: body, ..Default::default() });
                }
                Some(if as_draft { "Added to your review.".into() } else { "Comment posted.".into() })
            }
            "resolve" => {
                let thread = text("thread");
                safe::discussion_id(&thread)?;
                let resolved = message["resolved"].as_bool().unwrap_or(true);
                api.resolve(iid, &thread, resolved)?;
                if let Some(found) = self.threads.get_mut(&iid).and_then(|t| t.iter_mut().find(|d| d.id == thread)) {
                    found.notes.iter_mut().filter(|n| n.resolvable).for_each(|n| n.resolved = resolved);
                }
                None
            }
            "react" => {
                let emoji = safe::emoji(&text("emoji"))?;
                let note = message["note"].as_u64().filter(|n| *n != 0);
                let me = self.me()?;
                let mine = api.awards(iid, note)?.into_iter().find(|a| a.name == emoji && me.id != 0 && a.user.id == me.id);
                Some(match mine {
                    Some(award) => api.remove_award(iid, note, award.id).map(|_| format!("Removed your {}.", emoji_glyph(emoji)))?,
                    None => api.add_award(iid, note, emoji).map(|_| format!("Reacted with {}.", emoji_glyph(emoji)))?,
                })
            }
            "approve" | "unapprove" => {
                let approve = action == "approve";
                if approve { api.approve(iid)? } else { api.unapprove(iid)? }
                if let Some(details) = self.details.as_mut() {
                    details.approvals.user_has_approved = approve;
                }
                Some(if approve { "Approved.".into() } else { "Approval revoked.".into() })
            }
            "merge" => {
                let squash = message["squash"].as_bool().unwrap_or(mr.squash);
                let remove = message["removeSource"].as_bool().unwrap_or(mr.force_remove_source_branch.unwrap_or(false));
                let options: Vec<&str> =
                    [(squash, "squashes the commits"), (remove, "deletes the source branch")].into_iter().filter_map(|(on, o)| on.then_some(o)).collect();
                let effect = match options.is_empty() { true => "It keeps the commits and the source branch.".to_owned(), false => format!("It {}.", options.join(" and ")) };
                if !host::confirm(&format!("Merge !{iid} into {}?", mr.target_branch), &format!("{} → {}\n{effect}\nThis can't be undone from the IDE.", mr.source_branch, mr.target_branch))? {
                    return Ok(true);
                }
                api.merge(&mr, remove, squash)?;
                Some(format!("Merged !{iid} into {}.", mr.target_branch))
            }
            "close" | "reopen" => {
                if action == "close" && !host::confirm(&format!("Close !{iid}?"), &format!("{}\nIt can be reopened later.", mr.title))? {
                    return Ok(true);
                }
                api.set_state(iid, if action == "close" { "close" } else { "reopen" })?;
                Some(if action == "close" { "Closed.".into() } else { "Reopened.".into() })
            }
            "draft" => {
                api.set_draft(iid, !mr.draft)?;
                Some(if mr.draft { "Marked as ready.".into() } else { "Marked as draft.".into() })
            }
            "rebase" => {
                api.rebase(iid)?;
                Some("GitLab is rebasing the source branch.".into())
            }
            "submit-review" => {
                api.publish_drafts(iid)?;
                Some("Review submitted.".into())
            }
            "discard-review" => {
                let drafts = self.details.as_ref().map(|d| d.drafts.clone()).unwrap_or_default();
                if !host::confirm(&format!("Discard {} pending comments?", drafts.len()), "They were never published and can't be restored.")? {
                    return Ok(true);
                }
                for draft in drafts.iter().filter(|d| d.id != 0) {
                    api.delete_draft(iid, draft.id)?;
                }
                Some("Pending comments discarded.".into())
            }
            "checkout" => {
                let project = ctx.project().ok_or("No project is open.")?;
                crate::window_repository(&repo, ctx)?;
                let done = checkout::check_out(&project, &repo, &mr).map_err(|e| match e {
                    Error::Denied(_) => ui_kit::denied::message("Checking out a branch", "process:git", "Better GitLab").into(),
                    e => e,
                })?;
                let _ = self.update_branch(ctx, true);
                done
            }
            "copy" => {
                copy_link(&mr.web_url)?;
                None
            }
            "copy-branch" => {
                copy_link(&mr.source_branch)?;
                Some(format!("Copied {}.", mr.source_branch))
            }
            "browser" => {
                host::open_url(safe::gitlab_url(&mr.web_url)?)?;
                None
            }
            "pipeline" => {
                // Only the merge request's own pipeline page.
                match mr.head_pipeline.as_ref().filter(|p| !p.web_url.is_empty() && p.web_url.starts_with(&api::server_prefix())) {
                    Some(p) => host::open_url(&p.web_url)?,
                    None => self.set_section(Section::Pipelines)?,
                }
                None
            }
            "open-location" => {
                // The file's reviewable diff, with this thread; the local file when the diff can't open.
                let thread = text("thread");
                let (path, line) = self.threads.get(&iid).and_then(|t| t.iter().find(|d| d.id == thread)).and_then(|d| d.notes.first()).and_then(|n| n.location()).map(|(p, l)| (p.to_owned(), l)).ok_or(Error::Stale)?;
                if self.open_review_file_at(ctx, &path, Some(line)).is_ok() {
                    return Ok(true);
                }
                let found = self.threads.get(&iid).and_then(|t| t.iter().find(|d| d.id == thread)).and_then(|d| d.notes.first());
                let (path, line) = found.and_then(|n| n.location()).ok_or(Error::Stale)?;
                host::open_location(&format!("{}/{}", repo.status.root, safe::repo_file_path(path)?), line.saturating_sub(1), 0)?;
                None
            }
            "open-file" => {
                // The working copy at the thread's line, followed through local edits.
                let thread = text("thread");
                let found = self.threads.get(&iid).and_then(|t| t.iter().find(|d| d.id == thread)).cloned().ok_or(Error::Stale)?;
                self.open_thread_locally(ctx, &found)?;
                self.address_current = Some(found.id.clone());
                None
            }
            "address" => {
                self.address_review(ctx)?;
                return Ok(true);
            }
            "changes-window" => {
                host::reveal_view(crate::native_review_view())?;
                return Ok(true);
            }
            "link" => {
                self.open_markdown_link(ctx, &text("url"))?;
                None
            }
            "section" => {
                let section = Section::parse(&text("section")).ok_or(Error::Stale)?;
                self.set_section(section)?;
                return Ok(true);
            }
            "attribute" => {
                let attribute = text("attribute");
                self.edit_context_attribute(ctx, &attribute)?;
                return Ok(true);
            }
            "menu" => {
                let id = text("id");
                return match id.as_str() {
                    "close" | "reopen" | "draft" | "rebase" | "copy" => self.handle_mr_message(&json!({"gl": id, "iid": iid}).to_string(), ctx),
                    key if crate::attributes::ATTRIBUTES.iter().any(|(k, _)| *k == key) => {
                        self.edit_context_attribute(ctx, key)?;
                        Ok(true)
                    }
                    "rerequest-review" | "open-existing-worktree" | "open-overview-snapshot" | "open-diff-snapshot" | "refresh" | "timeline" => {
                        match id.as_str() {
                            "timeline" => self.set_section(Section::Timeline)?,
                            _ => self.handle_section(openidea_plugin::views::ViewEvent::Button(id.clone()), ctx)?,
                        }
                        Ok(true)
                    }
                    _ => Err(Error::NotFound(format!("action {id}"))),
                };
            }
            _ => return Ok(false),
        };
        self.status = done;
        // Shown from memory now; the background refresh brings GitLab's state.
        self.details_at = Some((iid, 0));
        if let Some(snapshot) = self.snapshot(iid) {
            cache::save_details(&repo.path, &snapshot);
        }
        self.loaded = None;
        refresh_mr_view(DETAILS);
        refresh_mr_view(crate::LIST);
        Ok(true)
    }
}

/// The emoji of a GitLab award name, for buttons and messages (never the word).
pub(crate) fn emoji_glyph(name: &str) -> &'static str {
    match name {
        "thumbsup" => "👍",
        "thumbsdown" => "👎",
        "heart" => "❤️",
        "tada" => "🎉",
        "laughing" => "😆",
        "confused" => "😕",
        "rocket" => "🚀",
        "eyes" => "👀",
        _ => "❓",
    }
}

impl GitLab {
    /// Reads the list of `filter` from GitLab (the first pages) and keeps it in the cache.
    pub(crate) fn reload_list(&mut self, project: &str, filter: &str) -> Result<(), Error> {
        let query = crate::full_filter_query(filter, &self.me()?);
        (self.list, self.list_more) = api::Project(project).merge_requests_first(&query, crate::LIST_PAGES)?;
        self.save_list(project);
        Ok(())
    }

    fn save_list(&self, project: &str) {
        let Some((_, key)) = &self.loaded else { return };
        let newest = self.list.iter().map(|mr| mr.updated_at.clone()).max().unwrap_or_default();
        cache::save_list(project, key, &cache::ListSnapshot { at: cache::now_secs(), newest, more: self.list_more, mrs: self.list.clone() });
    }

    /// The list's background poll: only the merge requests updated since the cached list are read
    /// (one page); more changes than a page read the list again. Then Details of the first ones
    /// are prepared.
    pub(crate) fn refresh_list_in_background(&mut self, ctx: &Invocation) -> Result<(), Error> {
        let repo = gitlab_project(ctx)?;
        let Some(wanted) = self.loaded.clone().filter(|(path, _)| *path == repo.path) else {
            return Ok(());
        };
        let filter = crate::filter();
        let task = (!api::replaying()).then(|| host::begin_task("Updating merge requests", false));
        let newest = self.list.iter().map(|mr| mr.updated_at.clone()).max().unwrap_or_default();
        let query = crate::full_filter_query(filter, &self.me()?);
        let wanted_state = query.split('&').find_map(|p| p.strip_prefix("state=")).unwrap_or("opened").to_owned();
        let changed_query: String = query.split('&').filter(|p| !p.starts_with("state=")).collect::<Vec<_>>().join("&");
        let changed = match newest.is_empty() {
            true => None,
            false => {
                let (changed, more) = api::Project(&repo.path)
                    .merge_requests_first(&format!("{changed_query}&state=all&updated_after={}", api::encode(&newest)), 1)?;
                (!more).then_some(changed)
            }
        };
        match changed {
            Some(changed) => {
                for mr in changed {
                    let keep = mr.state == wanted_state || wanted_state == "all";
                    match self.list.iter().position(|old| old.iid == mr.iid) {
                        Some(at) if keep => self.list[at] = mr,
                        Some(at) => {
                            self.list.remove(at);
                        }
                        None if keep => self.list.insert(0, mr),
                        None => {}
                    }
                }
                self.save_list(&repo.path);
            }
            None => self.reload_list(&repo.path, filter)?,
        }
        self.list_fresh = Some(wanted);
        refresh_mr_view(crate::LIST);
        drop(task);
        Ok(())
    }
}
