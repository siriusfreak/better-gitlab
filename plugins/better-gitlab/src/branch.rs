//! The merge request of the current branch, as the original's branch widget
//! and editor review: a status bar item (or "Create Merge Request" when the pushed branch
//! has none), its unresolved threads on the lines of open files, and checking
//! out a merge request's branch with `git`.

use openidea_plugin::host;
use openidea_plugin::providers::{CodeAction, Document, LineMarker};
use openidea_plugin::{ActionableDecoration, CardAction, Diagnostic, Error, Invocation, LogLevel, Position, ProcessOutput, Project, Range, StatusItem, StatusMenuEntry, TextEdit};

use crate::api::{self, Discussion, MergeRequest};
use crate::sections::Section;
use crate::{DETAILS, GitLab, relative_path, review, safe};

pub const STATUS_ITEM: &str = "merge-request";
/// The editor decoration set of the review threads.
pub(crate) const THREAD_SET: &str = "gitlab-threads";
pub(crate) const THREAD_MARKER: &str = "icons/marker-thread.svg";
const RECHECK_SECS: u64 = 300;
/// After a failed lookup (no approved host, no network, a rejected token) events wait this long
/// before trying again, so a broken setup does not cost a request on every event.
const RETRY_AFTER_FAILURE_SECS: u64 = 60;

/// The menu of the branch's merge request item, from the merge request already fetched.
fn status_menu(mr: &MergeRequest) -> Vec<StatusMenuEntry> {
    let title: String = mr.title.chars().take(60).collect();
    let mut menu = vec![
        StatusMenuEntry::Header(format!("!{} {title}", mr.iid)),
        StatusMenuEntry::action("Show Merge Request", "show-branch-merge-request"),
        StatusMenuEntry::action("Open Merge Request on GitLab", "open-in-browser").with_argument(&mr.web_url),
    ];
    if let Some(pipeline) = mr.head_pipeline.as_ref().filter(|pipeline| !pipeline.web_url.is_empty()) {
        let status = pipeline.status.replace('_', " ");
        menu.push(StatusMenuEntry::action(format!("Open Pipeline ({status}) on GitLab"), "open-in-browser").with_argument(&pipeline.web_url));
    }
    menu
}

pub struct BranchReview {
    /// Repository root, upstream and commit the lookup was made for.
    key: String,
    checked_at: u64,
    pub root: String,
    pub mr: Option<MergeRequest>,
    /// Unresolved threads on the new side, shown only while the branch has
    /// every commit of the merge request (the original hides them otherwise).
    pub threads: Vec<Discussion>,
}

pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn editor_review_enabled() -> bool {
    host::setting_bool("editorReview").unwrap_or(true)
}

/// A thread at the end of its line: a short label, the conversation as Markdown on hover, and
/// buttons to open it in the diff viewer or resolve it.
fn thread_decoration(text: &str, line: u32, d: &Discussion) -> ActionableDecoration {
    let end = text.lines().nth(line as usize).map(|l| l.encode_utf16().count() as u32).unwrap_or(0);
    let at = Position::new(line, end);
    let mut hover = String::new();
    for note in d.notes.iter().filter(|n| !n.system) {
        if !hover.is_empty() {
            hover.push_str("\n\n---\n\n");
        }
        let body = crate::markdown::without_comments(&note.body);
        hover.push_str(&format!("**{}** · {}\n\n{}", note.author.username, note.created_at.get(..10).unwrap_or(""), body.chars().take(4000).collect::<String>()));
    }
    let id = d.id.clone();
    ActionableDecoration {
        range: Range::new(at, at),
        style: "info".into(),
        hover: Some(thread_text(d)),
        after: Some(format!("   💬 {}", thread_text(d).chars().take(100).collect::<String>())),
        markdown_hover: Some(hover),
        colors: None,
        actions: vec![
            CardAction { icon: Some("review-comment".into()), label: "Reply…".into(), tooltip: Some("Done, Fixed, Won't fix, or your own text".into()), command: "reply-thread".into(), argument: Some(id.clone()) },
            CardAction { icon: Some("check".into()), label: "Reply & Resolve…".into(), tooltip: None, command: "reply-resolve-thread".into(), argument: Some(id.clone()) },
            CardAction { icon: Some("check".into()), label: "Resolve".into(), tooltip: None, command: "resolve-thread".into(), argument: Some(id.clone()) },
            CardAction { icon: None, label: "Next Unresolved".into(), tooltip: None, command: "next-unresolved-thread".into(), argument: None },
            CardAction { icon: Some("diff".into()), label: "Open in Diff".into(), tooltip: Some("The thread in the diff viewer".into()), command: "open-thread-diff".into(), argument: Some(id) },
        ],
    }
}

fn thread_text(d: &Discussion) -> String {
    let first = &d.notes[0];
    let replies = match d.notes.len() - 1 {
        0 => String::new(),
        1 => " (1 reply)".into(),
        n => format!(" ({n} replies)"),
    };

    format!("{}: {}{replies}", first.author.username, crate::note_line(&first.body))
}

impl BranchReview {
    /// `(0-based line, thread)` of the threads on `path` (absolute).
    fn threads_on<'a>(&'a self, path: &str) -> Vec<(u32, &'a Discussion)> {
        let Some(relative) = relative_path(&self.root, path) else {
            return Vec::new();
        };

        let relative = relative.replace('\\', "/");
        self.threads
            .iter()
            .filter_map(|d| {
                let p = d.notes[0].position.as_ref()?;
                let line = p.new_line?;
                // A thread on an older version of the diff would sit on an unrelated line now.
                let head = self.mr.as_ref().and_then(|mr| mr.sha.as_deref()).unwrap_or("");
                let current = p.head_sha.as_deref().is_none_or(|sha| sha.is_empty() || head.is_empty() || sha == head);
                (current && p.new_path.as_deref() == Some(relative.as_str())).then_some((line.saturating_sub(1), d))
            })
            .collect()
    }
}

/// A GitLab suggestion block: replaces `above` lines before and `below` lines after the commented line with `text`.
#[derive(Debug, PartialEq)]
pub struct Suggestion {
    pub above: u32,
    pub below: u32,
    pub text: String,
}

/// The blocks opened by ```` ```suggestion ```` or ```` ```suggestion:-N+M ````.
pub fn suggestions(body: &str) -> Vec<Suggestion> {
    let mut found = Vec::new();
    let mut open: Option<(u32, u32, String)> = None;

    for line in body.lines() {
        let fence = line.trim_end();
        match open.take() {
            Some((above, below, text)) if fence == "```" => found.push(Suggestion { above, below, text }),
            Some((above, below, mut text)) => {
                text.push_str(line);
                text.push('\n');
                open = Some((above, below, text));
            }
            None => {
                let Some(range) = fence.strip_prefix("```suggestion") else {
                    continue;
                };
                let parsed = match range.strip_prefix(':') {
                    None if range.is_empty() => Some((0, 0)),
                    None => None,
                    Some(range) => range
                        .strip_prefix('-')
                        .and_then(|r| r.split_once('+'))
                        .and_then(|(above, below)| Some((above.parse().ok()?, below.parse().ok()?))),
                };
                // GitLab allows at most 100 lines around the comment; larger ranges are refused.
                open = parsed.filter(|(above, below): &(u32, u32)| *above <= 100 && *below <= 100).map(|(above, below)| (above, below, String::new()));
            }
        }
    }

    found
}

/// The edit of `text` that applies `suggestion` to the 0-based commented `line`; `None` past the end of the file.
fn suggestion_edit(text: &str, line: u32, suggestion: &Suggestion) -> Option<TextEdit> {
    let first = line.checked_sub(suggestion.above)?;
    let last = line.checked_add(suggestion.below)?;
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let last_line = *lines.get(last as usize)?;

    let (end, replacement) = match last_line.ends_with('\n') {
        true => (Position::new(last + 1, 0), suggestion.text.clone()),
        false => (Position::new(last, last_line.chars().count() as u32), suggestion.text.trim_end_matches(['\r', '\n']).to_owned()),
    };

    let replacement = match text.contains("\r\n") {
        true => replacement.replace("\r\n", "\n").replace('\n', "\r\n"),
        false => replacement,
    };

    Some(TextEdit { range: Range::new(Position::new(first, 0), end), text: replacement })
}

fn git(project: &Project, args: &[&str]) -> Result<ProcessOutput, Error> {
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();

    project.run_process("git", &args, None)
}

/// `rev-parse --verify --quiet` exits 1 for a missing ref; any other status (a signal, 128) is an error, not "absent".
fn branch_exists(project: &Project, local: &str) -> Result<bool, Error> {
    let output = git(project, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{local}")])?;

    match output.status {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        status => Err(Error::Failed(format!("Git rev-parse failed (status {status:?}): {}", output.stderr.trim()))),
    }
}

pub fn git_ok(project: &Project, args: &[&str]) -> Result<String, Error> {
    let output = git(project, args)?;
    if output.status != Some(0) {
        return Err(Error::Failed(format!("Git {} failed: {}", args[0], output.stderr.trim())));
    }

    Ok(output.stdout)
}

/// The local branch a merge request is checked out to; fork branches get the original's `fork/<owner>/` prefix.
pub fn local_branch(mr: &MergeRequest) -> String {
    match mr.source_project_id == mr.target_project_id {
        true => mr.source_branch.clone(),
        false => format!("fork/{}/{}", mr.author.username, mr.source_branch),
    }
}

/// Makes `remote`'s fetch refspecs cover `branch` when they don't (a single-branch or narrowed clone,
/// common for large repositories): otherwise Git refuses it as an upstream, and later fetches skip it.
fn track_on_fetch(project: &Project, remote: &str, branch: &str) -> Result<(), Error> {
    let output = git(project, &["config", "--get-all", &format!("remote.{remote}.fetch")])?;
    let wanted = format!("refs/heads/{branch}:refs/remotes/{remote}/{branch}");
    let covered = output.stdout.lines().map(|spec| spec.trim().trim_start_matches('+')).any(|spec| {
        spec == wanted || spec == format!("refs/heads/*:refs/remotes/{remote}/*")
    });
    // A missing key (status 1) is no refspec at all; the mock and older setups answer nothing.
    if covered || output.stdout.trim().is_empty() {
        return Ok(());
    }
    git_ok(project, &["remote", "set-branches", "--add", "--", remote, branch])?;
    Ok(())
}

/// Fetches and checks out `mr`'s branch from `remote` (the target project).
/// `git checkout` reads a name after `--` as a path, so the checked names pass [`safe::ref_name`] instead.
pub fn checkout(project: &Project, remote: &str, mr: &MergeRequest) -> Result<String, Error> {
    let remote = safe::remote_name(remote)?;
    let local = local_branch(mr);
    safe::ref_name(&local)?;

    if mr.source_project_id != mr.target_project_id {
        // ponytail: forks come from the target's refs/merge-requests/<iid>/head, never a fork remote.
        let exists = branch_exists(project, &local)?;
        if exists
            && !host::confirm(
                "Overwrite local branch",
                &format!("The local branch {local} already exists. Checking out this merge request resets it, and commits only on it become unreachable. Continue?"),
            )?
        {
            return Ok(format!("Left {local} unchanged."));
        }
        git_ok(project, &["fetch", "--no-tags", "--", remote, &format!("+refs/merge-requests/{}/head:refs/heads/{local}", mr.iid)])?;
        git_ok(project, &["checkout", &local])?;
        return Ok(format!("Checked out {local}."));
    }

    let tracking = format!("{remote}/{local}");
    track_on_fetch(project, remote, local.as_str())?;
    git_ok(project, &["fetch", "--no-tags", "--", remote, &format!("+refs/heads/{local}:refs/remotes/{tracking}")])?;

    let exists = branch_exists(project, &local)?;
    if !exists {
        git_ok(project, &["checkout", "-b", &local, "--track", &tracking])?;
        return Ok(format!("Checked out {local}."));
    }

    git_ok(project, &["checkout", &local])?;
    if git_ok(project, &["merge", "--ff-only", &tracking]).is_err() {
        return Ok(format!("Checked out {local}. It has diverged from {tracking}, so it was not fast-forwarded."));
    }

    Ok(format!("Checked out {local}."))
}

/// A registered local worktree. `-z` avoids Git's quoted path ambiguity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExistingWorktree {
    pub path: String,
    pub head: String,
    pub branch: Option<String>,
}

fn object_id(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn absolute_worktree_path(path: &str) -> bool {
    let absolute = path.starts_with('/')
        || (path.as_bytes().get(1) == Some(&b':')
            && path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            && path.as_bytes().get(2).is_some_and(|byte| matches!(byte, b'/' | b'\\')));
    absolute && !path.chars().any(char::is_control) && !path.split(['/', '\\']).any(|part| matches!(part, "." | ".."))
}

pub fn existing_worktrees(output: &str) -> Result<Vec<ExistingWorktree>, Error> {
    if output.len() > 1024 * 1024 || !output.ends_with("\0\0") {
        return Err("Git returned an incomplete or oversized worktree list.".into());
    }
    let mut result = Vec::new();
    for (count, record) in output.split("\0\0").filter(|record| !record.is_empty()).enumerate() {
        if count >= 256 {
            return Err("Too many worktrees to inspect safely.".into());
        }
        let mut path = None;
        let mut head = None;
        let mut branch = None;
        let mut detached = false;
        let mut unavailable = false;
        for field in record.split('\0') {
            if let Some(value) = field.strip_prefix("worktree ") {
                if path.replace(value).is_some() {
                    return Err("Duplicate worktree path.".into());
                }
            } else if let Some(value) = field.strip_prefix("HEAD ") {
                if head.replace(value).is_some() {
                    return Err("Duplicate worktree HEAD.".into());
                }
            } else if let Some(value) = field.strip_prefix("branch ") {
                if branch.replace(value.to_owned()).is_some() {
                    return Err("Duplicate worktree branch.".into());
                }
            } else if field == "detached" {
                detached = true;
            } else if field == "bare"
                || field == "locked"
                || field.starts_with("locked ")
                || field == "prunable"
                || field.starts_with("prunable ")
            {
                unavailable = true;
            } else {
                return Err("Unrecognized worktree metadata; refresh using a supported Git version.".into());
            }
        }
        let path = path.ok_or("Worktree path is missing.")?;
        if !absolute_worktree_path(path) {
            return Err("Worktree path is not an unambiguous absolute directory.".into());
        }
        if unavailable {
            continue;
        }
        let head = head.filter(|value| object_id(value)).ok_or("Worktree HEAD is missing or invalid.")?;
        if branch.is_some() == detached {
            return Err("Worktree branch state is ambiguous.".into());
        }
        result.push(ExistingWorktree { path: path.to_owned(), head: head.to_owned(), branch });
    }
    Ok(result)
}

/// A checked out branch must belong to this MR; detached worktrees must have its exact head.
pub fn matching_worktrees(output: &str, mr: &MergeRequest) -> Result<Vec<ExistingWorktree>, Error> {
    let sha = mr.sha.as_deref().filter(|value| object_id(value)).ok_or("The merge request has no complete head commit; refresh it.")?;
    let branch = format!("refs/heads/{}", local_branch(mr));
    safe::ref_name(branch.strip_prefix("refs/heads/").unwrap())?;
    let trees = existing_worktrees(output)?;
    let mut paths = std::collections::BTreeSet::new();
    if trees.iter().any(|tree| !paths.insert(tree.path.clone())) {
        return Err("Duplicate registered worktree paths.".into());
    }
    Ok(trees.into_iter().filter(|tree| tree.head == sha && tree.branch.as_ref().is_none_or(|name| name == &branch)).collect())
}

/// The `git` calls that add a worktree for a merge request's branch.
#[derive(Debug, PartialEq)]
pub struct WorktreePlan {
    pub path: String,
    pub fetch: Vec<String>,
    pub add: Vec<String>,
}

/// `<parent of root>/<repository folder>-<branch>`, the branch reduced to `[A-Za-z0-9_.]` words; `None` when nothing is left of it.
pub fn worktree_path(root: &str, branch: &str) -> Option<String> {
    let root = root.trim_end_matches(['/', '\\']);
    let (parent, name) = root.rsplit_once(['/', '\\']).unwrap_or(("", root));
    let words: String = branch.chars().map(|c| if c.is_ascii_alphanumeric() || "_.".contains(c) { c } else { '-' }).collect();
    let words = words.split('-').filter(|w| !w.trim_matches('.').is_empty()).collect::<Vec<_>>().join("-");
    let words = words.trim_matches(['-', '.']);

    (!words.is_empty()).then(|| format!("{parent}/{name}-{words}"))
}

/// Same sources as [`checkout`] (the branch, or `refs/merge-requests/<iid>/head` for forks), fetched to a remote-tracking ref and checked out detached.
pub fn worktree_plan(root: &str, remote: &str, mr: &MergeRequest) -> Result<WorktreePlan, Error> {
    let remote = safe::remote_name(remote)?;
    let local = local_branch(mr);
    safe::ref_name(&local)?;

    let path = worktree_path(root, &mr.source_branch)
        .ok_or_else(|| Error::Failed(format!("`{}` is not a usable branch name.", mr.source_branch)))?;
    let tracking = format!("{remote}/{local}");
    let source = match mr.source_project_id == mr.target_project_id {
        true => format!("refs/heads/{local}"),
        false => format!("refs/merge-requests/{}/head", mr.iid),
    };

    Ok(WorktreePlan {
        fetch: vec!["fetch".into(), "--".into(), remote.into(), format!("+{source}:refs/remotes/{tracking}")],
        add: ["worktree", "add", "--detach", "--", &path, &tracking].map(String::from).to_vec(),
        path,
    })
}

impl GitLab {
    fn clear_branch(&mut self) {
        if self.branch.take().is_some() {
            host::remove_status_item(STATUS_ITEM);
            self.republish();
            self.redecorate(None);
        }
    }

    pub(crate) fn default_branch(&mut self, project: &str) -> Result<String, Error> {
        if let Some(branch) = self.default_branches.get(project) {
            return Ok(branch.clone());
        }

        let branch = api::Project(project).info()?.default_branch.unwrap_or_default();
        self.default_branches.insert(project.to_owned(), branch.clone());

        Ok(branch)
    }

    /// Whether an event should look up the current branch's merge request now: after a VCS change
    /// (not right after a failure), and otherwise only when it was never looked up or the last lookup
    /// is [`RECHECK_SECS`] old. Opening or saving a file alone does not. A lookup reaches GitLab only
    /// when the branch, its upstream or its commit changed, or the result is [`RECHECK_SECS`] old.
    pub(crate) fn branch_lookup_due(&self, repository_changed: bool) -> bool {
        let Some(attempt) = self.branch_attempt else {
            return true;
        };
        let since = now_secs().saturating_sub(attempt);
        if self.branch_error.is_some() {
            return since >= RETRY_AFTER_FAILURE_SECS;
        }
        repository_changed || since >= RECHECK_SECS
    }

    /// Finds the open merge request of the window's branch (its upstream on a
    /// gitlab.com remote; not forks, as in the original) and shows it.
    pub(crate) fn update_branch(&mut self, ctx: &Invocation, force: bool) -> Result<(), Error> {
        let Some(project) = ctx.project() else {
            return Ok(());
        };

        let Some(status) = crate::workspace::status(&project)? else {
            self.clear_branch();
            return Ok(());
        };

        let upstream = status.upstream.clone().unwrap_or_default();
        let remote_url = upstream
            .split_once('/')
            .and_then(|(remote, _)| project.vcs_remotes().ok()?.into_iter().find(|(name, _)| name == remote).map(|(_, url)| url));
        let (Some((_, branch)), Some(path)) = (upstream.split_once('/'), remote_url.as_deref().and_then(api::project_path)) else {
            self.clear_branch();
            return Ok(());
        };

        let key = format!("{}|{upstream}|{}", status.root, status.commit.as_deref().unwrap_or(""));
        let fresh = self.branch.as_ref().is_some_and(|b| b.key == key && now_secs() - b.checked_at < RECHECK_SECS);
        if fresh && !force {
            return Ok(());
        }

        let api = api::Project(&path);
        let query = format!("state=opened&source_branch={}", api::encode(branch));
        let mr = api.merge_requests(&query)?.into_iter().find(|mr| mr.source_project_id == mr.target_project_id);

        let threads = match &mr {
            Some(mr) if status.behind == 0 && editor_review_enabled() => {
                api.discussions(mr.iid)?.into_iter().filter(|d| !d.is_system() && !(d.resolvable() && d.resolved())).collect()
            }
            _ => Vec::new(),
        };

        let item = match &mr {
            Some(mr) => {
                let mut tooltip = mr.title.clone();
                if status.behind > 0 {
                    tooltip.push_str("\nThis branch is behind its upstream. Pull to see the review threads in the editor.");
                }

                Some(StatusItem {
                    text: format!("!{} on {branch}", mr.iid),
                    tooltip: Some(tooltip),
                    command: Some("show-branch-merge-request".into()),
                })
            }
            None if self.default_branch(&path)? != branch => Some(StatusItem {
                text: "GitLab: Create Merge Request".into(),
                tooltip: Some(format!("{branch} has no open merge request")),
                command: Some("create-merge-request".into()),
            }),
            None => None,
        };

        match (item, &mr) {
            // Older IDEs refuse the menu: the item then shows the merge request, as before.
            (Some(item), Some(mr)) => {
                if host::set_status_item_menu(STATUS_ITEM, &item, &status_menu(mr)).is_err() {
                    host::set_status_item(STATUS_ITEM, &item);
                }
            }
            (Some(item), None) => host::set_status_item(STATUS_ITEM, &item),
            (None, _) => host::remove_status_item(STATUS_ITEM),
        }

        let _ = host::set_context("branchMergeRequest", mr.is_some());
        self.branch = Some(BranchReview { key, checked_at: now_secs(), root: status.root, mr, threads });
        self.republish();
        self.redecorate(Some(&project));
        self.branch_error = None;

        Ok(())
    }

    /// Whether `url` is the web page of the branch's merge request or of its pipeline: the only
    /// links the status bar menu passes to GitLab: Open on GitLab.
    pub(crate) fn is_branch_link(&self, url: &str) -> bool {
        self.branch.as_ref().and_then(|b| b.mr.as_ref()).is_some_and(|mr| {
            mr.web_url == url || mr.head_pipeline.as_ref().is_some_and(|pipeline| pipeline.web_url == url)
        })
    }

    /// Review mode on the current branch's merge request: its unresolved threads at the end of
    /// their lines in `path`, the whole thread in the hover card, with Open in Diff and Resolve.
    pub(crate) fn decorate_threads(&mut self, path: &str, project: Option<&Project>) {
        let threads: Vec<(u32, Discussion)> = match editor_review_enabled() {
            true => self.branch.iter().flat_map(|b| b.threads_on(path)).map(|(line, d)| (line, d.clone())).collect(),
            false => Vec::new(),
        };
        if threads.is_empty() && !self.decorated.contains(path) {
            return;
        }
        let text = project.and_then(|p| p.read_file(path).ok()).unwrap_or_default();
        let items: Vec<ActionableDecoration> = threads.iter().map(|(line, d)| thread_decoration(&text, *line, d)).collect();
        match host::set_actionable_decorations(path, THREAD_SET, &items) {
            Ok(()) if items.is_empty() => {
                self.decorated.remove(path);
            }
            Ok(()) => {
                self.decorated.insert(path.to_owned());
            }
            Err(e) => host::log(LogLevel::Debug, &format!("editor review for {path}: {e}")),
        }
    }

    /// Decorates every open editor again (the branch or its threads changed).
    pub(crate) fn redecorate(&mut self, project: Option<&Project>) {
        let mut paths: Vec<String> = self.decorated.iter().cloned().collect();
        paths.extend(host::open_editors().unwrap_or_default().into_iter().map(|e| e.path));
        paths.sort();
        paths.dedup();
        for path in paths {
            self.decorate_threads(&path, project);
        }
    }

    /// Shows the CI problems of `path` (or clears them).
    pub(crate) fn publish_review(&mut self, path: &str) {
        let diagnostics: Vec<Diagnostic> = self.ci_problems.get(path).cloned().unwrap_or_default();

        if diagnostics.is_empty() && !self.published.contains(path) {
            return;
        }

        match host::publish_diagnostics(path, &diagnostics) {
            Ok(()) if diagnostics.is_empty() => {
                self.published.remove(path);
            }
            Ok(()) => {
                self.published.insert(path.to_owned());
            }
            Err(e) => host::log(LogLevel::Debug, &format!("editor review for {path}: {e}")),
        }
    }

    fn republish(&mut self) {
        let paths: Vec<String> = self.published.iter().cloned().collect();
        for path in paths {
            self.publish_review(&path);
        }
    }

    pub(crate) fn branch_line_markers(&self, doc: &Document) -> Vec<LineMarker> {
        self.branch
            .iter()
            .flat_map(|b| b.threads_on(&doc.path))
            .map(|(line, d)| LineMarker { line, icon: Some(THREAD_MARKER.into()), tooltip: thread_text(d), target: None })
            .collect()
    }

    /// False when the Changes view's cached diff has a line of the range the suggestion replaces and the open
    /// file's text differs. Without the cached diff, or for lines outside it, there is nothing to compare with.
    fn matches_cached_diff(&self, doc: &Document, line: u32, suggestion: &Suggestion) -> bool {
        let Some(branch) = &self.branch else {
            return true;
        };
        let (Some(mr), Some((iid, diffs))) = (&branch.mr, &self.diffs) else {
            return true;
        };
        let Some(relative) = relative_path(&branch.root, &doc.path) else {
            return true;
        };
        let relative = relative.replace('\\', "/");
        let Some(file) = diffs.iter().find(|d| d.new_path == relative).filter(|_| *iid == mr.iid) else {
            return true;
        };

        let committed = review::parse_diff(&file.diff);
        let current: Vec<&str> = doc.text.lines().collect();
        let first = line.saturating_sub(suggestion.above);

        (first..=line + suggestion.below).all(|l| {
            let in_diff = committed.iter().find(|c| c.kind != '-' && c.new == Some(l + 1));

            match (in_diff, current.get(l as usize)) {
                (Some(c), Some(now)) => *now == c.text.trim_end_matches('\r'),
                _ => true,
            }
        })
    }

    /// "Apply suggestion" for the suggestion blocks of the threads on the selected lines of the open file.
    /// The file may have changed since the comment: the lines are replaced as they are now.
    pub(crate) fn suggestion_actions(&self, doc: &Document, selection: Range) -> Vec<CodeAction> {
        let Some(branch) = &self.branch else {
            return Vec::new();
        };

        branch
            .threads_on(&doc.path)
            .into_iter()
            .filter(|(line, _)| (selection.start.line..=selection.end.line).contains(line))
            .flat_map(|(line, d)| d.notes.iter().flat_map(|n| suggestions(&n.body)).map(move |s| (line, s)))
            .filter(|(line, suggestion)| self.matches_cached_diff(doc, *line, suggestion))
            .filter_map(|(line, suggestion)| {
                let edit = suggestion_edit(&doc.text, line, &suggestion)?;

                Some(CodeAction {
                    title: "GitLab: Apply suggestion".into(),
                    kind: Some("quickfix".into()),
                    preferred: false,
                    edits: vec![(doc.path.clone(), vec![edit])],
                    data: None,
                })
            })
            .collect()
    }

    /// Opens the thread `id` (of the current branch's merge request, else the selected one) in the
    /// diff viewer, where it can be replied to and resolved.
    pub(crate) fn open_thread_diff(&mut self, ctx: &Invocation, id: &str) -> Result<(), Error> {
        crate::safe::discussion_id(id)?;
        let from_branch = self.branch.as_ref().and_then(|b| {
            let mr = b.mr.as_ref()?;
            let (path, line) = b.threads.iter().find(|d| d.id == id)?.notes.first()?.location()?;
            Some((mr.iid, path.to_owned(), line))
        });
        if let Some((iid, path, line)) = from_branch {
            // The branch's merge request becomes the selected one, as Show Current Branch's Merge Request does.
            let repo = crate::gitlab_project(ctx)?;
            if Self::selected() != Some(iid) {
                self.select_merge_request(iid)?;
            }
            openidea_plugin::host::storage::set(crate::SELECTED_SCOPE_KEY, &crate::selection_scope(&repo))?;
            return self.open_review_file_at(ctx, &path, Some(line));
        }
        let iid = Self::selected().ok_or("Select a merge request in the GitLab window first.")?;
        let at = self.threads.get(&iid).and_then(|t| t.iter().find(|d| d.id == id)).and_then(|d| d.notes.first()).and_then(|n| n.location()).map(|(p, l)| (p.to_owned(), l));
        let (path, line) = at.ok_or("This thread is not on a file of the merge request.")?;
        self.open_review_file_at(ctx, &path, Some(line))
    }

    /// Resolves the thread `id` of the current branch's merge request (the editor's hover card).
    pub(crate) fn resolve_branch_thread(&mut self, ctx: &Invocation, id: &str) -> Result<Option<String>, Error> {
        crate::safe::discussion_id(id)?;
        let repo = crate::gitlab_project(ctx)?;
        let mr = self.branch.as_ref().and_then(|b| b.mr.clone()).ok_or("The current branch has no open merge request.")?;
        let _task = host::begin_task("Resolving thread", false);
        api::Project(&repo.path).resolve(mr.iid, id, true)?;
        if let Some(branch) = self.branch.as_mut() {
            branch.threads.retain(|d| d.id != id);
        }
        self.redecorate(ctx.project().as_ref());
        Ok(Some("Thread resolved.".into()))
    }

    pub(crate) fn show_branch_merge_request(&mut self) -> Result<Option<String>, Error> {
        let mr = self.branch.as_ref().and_then(|b| b.mr.as_ref()).ok_or("The current branch has no open merge request.")?;
        let iid = mr.iid;

        if Self::selected() != Some(iid) {
            self.select_merge_request(iid)?;
        }
        self.commit = None;
        self.confirm = None;
        self.reload_merge_request(iid);
        self.set_section(Section::Overview)?;

        if ui_kit::web::reveal_view(DETAILS, include_str!("ui_config.json")).is_ok() {
            return Ok(Some(format!("!{iid} is open in the GitLab window.")));
        }

        Ok(Some(format!("!{iid} is open in the GitLab window.")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fork_branches_get_a_prefix() {
        let mut mr = MergeRequest { source_branch: "fix".into(), source_project_id: 1, target_project_id: 1, ..MergeRequest::default() };
        assert_eq!(local_branch(&mr), "fix");

        mr.source_project_id = 2;
        mr.author.username = "ann".into();
        assert_eq!(local_branch(&mr), "fork/ann/fix");
    }
}
