//! Check out a merge request's branch in the window's repository in one action: from its row in the
//! list, the Details button or GitLab: Check Out Merge Request Branch. Only that branch is fetched,
//! local changes are never discarded (stash or cancel), and a branch already checked out in another
//! worktree offers that worktree instead.
use openidea_plugin::{Error, Invocation, PickItem, Project, host};

use crate::api::{self, MergeRequest};
use crate::{GitLab, Key, Repo, branch, gitlab_project, no_token, safe, window_repository, workspace};

/// The worktree other than `current_root` that has `local` checked out, if any.
fn other_worktree(project: &Project, local: &str, current_root: &str) -> Result<Option<String>, Error> {
    let listing = branch::git_ok(project, &["worktree", "list", "--porcelain", "-z"])?;
    if listing.is_empty() {
        return Ok(None);
    }
    let wanted = format!("refs/heads/{local}");
    Ok(branch::existing_worktrees(&listing)?
        .into_iter()
        .find(|worktree| worktree.branch.as_deref() == Some(wanted.as_str()) && !workspace::same_root(&worktree.path, current_root))
        .map(|worktree| worktree.path))
}

/// Fetches `mr`'s branch and switches the window's repository to it. Asks before stashing local changes.
pub(crate) fn check_out(project: &Project, repo: &Repo, mr: &MergeRequest) -> Result<Option<String>, Error> {
    let local = branch::local_branch(mr);
    safe::ref_name(&local)?;
    let task = host::begin_task(&format!("Checking out !{} ({local})", mr.iid), false);

    task.report(0, Some(3), Some("Looking for other worktrees"));
    if let Some(path) = other_worktree(project, &local, &repo.status.root)? {
        let open = host::confirm(
            &format!("Open the worktree that has {local}?"),
            &format!("{local} is already checked out in {path}, and Git checks a branch out in one place only.\nOpen that folder in a new window?"),
        )?;
        if !open {
            return Ok(None);
        }
        host::open_project(&path, true)?;
        return Ok(Some(format!("Opened {path}, where {local} is checked out.")));
    }

    workspace::forget_status();
    let status = workspace::status(project)?.ok_or(crate::NO_REPOSITORY)?;
    if let Some(operation) = status.operation.as_deref() {
        return Err(format!("A {operation} is in progress in {}. Finish or abort it first.", status.root).into());
    }
    let mut stashed = false;
    if status.changed_files > 0 && status.branch.as_deref() != Some(local.as_str()) {
        let current = status.branch.as_deref().unwrap_or("the detached HEAD");
        let items = [
            PickItem::new("stash", &format!("Stash the {}, then check out {local}", match status.changed_files {
                1 => "changed file".to_owned(),
                n => format!("{n} changed files"),
            })),
            PickItem::new("cancel", "Cancel and keep working on the changes"),
        ];
        if host::pick(&format!("{current} has uncommitted changes"), &items)?.as_deref() != Some("stash") {
            return Ok(Some("Checkout cancelled. Your changes are untouched.".into()));
        }
        branch::git_ok(project, &["stash", "push", "--message", &format!("GitLab: before checking out !{}", mr.iid)])?;
        stashed = true;
    }

    task.report(1, Some(3), Some(&format!("Fetching {} from {}", mr.source_branch, repo.remote)));
    let result = branch::checkout(project, &repo.remote, mr);
    workspace::forget_status();
    task.report(3, Some(3), None);
    let stash_note = " Your changes are in the stash: run git stash pop to get them back.";
    match result {
        Ok(message) if stashed => Ok(Some(format!("{message}{stash_note}"))),
        Ok(message) => Ok(Some(message)),
        Err(error) if stashed => Err(format!("{error}{stash_note}").into()),
        Err(error) => Err(error),
    }
}

impl GitLab {
    /// GitLab: Check Out Merge Request Branch, and the list row's Check Out Branch (`key` = `mr:<iid>`).
    pub(crate) fn check_out_merge_request(&mut self, ctx: &Invocation, key: Option<&str>) -> Result<Option<String>, Error> {
        if !host::secret_is_set(api::token()) {
            return Err(no_token().into());
        }
        let repo = gitlab_project(ctx)?;
        window_repository(&repo, ctx)?;
        let iid = match key.and_then(Key::parse) {
            Some(Key::MergeRequest(iid)) => iid,
            _ => self.command_target(&repo)?,
        };
        let mr = api::Project(&repo.path).merge_request(iid)?;
        if mr.state == "merged" {
            return Err(format!("!{iid} is merged; its branch may be gone. Check out {} instead.", mr.target_branch).into());
        }
        let project = ctx.project().ok_or("No project is open.")?;
        let done = check_out(&project, &repo, &mr).map_err(|e| match e {
            Error::Denied(_) => ui_kit::denied::message("Checking out a branch", "process:git", "Better GitLab").into(),
            e => e,
        })?;
        // The status bar and the threads in the editor follow the new branch.
        let _ = self.update_branch(ctx, true);
        Ok(done)
    }
}
