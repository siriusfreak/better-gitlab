//! Addressing review comments in the real code: the merge request's branch checked out, its
//! unresolved threads walked one by one in the normal editor, each at its line in the working
//! copy (mapped from the commit the comment was made on), with Reply, Resolve and quick replies
//! on the line, and the next thread after each answer.

use crate::api::{self, Discussion};
use crate::{GitLab, gitlab_project, local_diff, safe};
use openidea_plugin::{Error, Invocation, LogLevel, NotificationLevel, PickItem, StatusItem, host};

/// A changed range of `git diff -U0`: old lines `old_start..old_start+old_count` became
/// `new_start..new_start+new_count` (1-based; a count of 0 means an insertion or a deletion
/// after that line).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hunk {
    pub old_start: u32,
    pub old_count: u32,
    pub new_start: u32,
    pub new_count: u32,
}

/// The hunks of a multi-file `git diff -U0`, by the file's new path.
pub(crate) fn hunks_by_file(diff: &str) -> std::collections::BTreeMap<String, Vec<Hunk>> {
    let mut out = std::collections::BTreeMap::new();
    for section in diff.split("\ndiff --git ").map(|s| s.strip_prefix("diff --git ").unwrap_or(s)) {
        let Some(path) = section.lines().find_map(|l| l.strip_prefix("+++ b/").or_else(|| l.strip_prefix("--- a/"))) else { continue };
        out.insert(path.trim_end().to_owned(), parse_hunks(section));
    }
    out
}

/// Which of `threads` sit on lines changed in the working copy since the commit they were made on:
/// likely fixed, worth a reply or a resolution. Paths of the merge request only; one git call.
pub(crate) fn changed_locally(root: &str, head: &str, threads: &[Discussion]) -> std::collections::BTreeSet<String> {
    let mut paths: Vec<String> = threads.iter().filter_map(|d| d.notes.first()?.location().map(|(p, _)| p.to_owned())).filter(|p| safe::repo_file_path(p).is_ok()).collect();
    paths.sort();
    paths.dedup();
    if paths.is_empty() || !local_diff::is_sha(head) {
        return Default::default();
    }
    let mut args = vec!["diff", "--no-ext-diff", "--no-color", "-U0", head, "--"];
    args.extend(paths.iter().map(String::as_str));
    let Ok(out) = local_diff::run(root, &args, 8 << 20) else { return Default::default() };
    if out.status != Some(0) {
        return Default::default();
    }
    let hunks = hunks_by_file(&out.stdout);
    threads
        .iter()
        .filter(|d| {
            let Some((path, line)) = d.notes.first().and_then(|n| n.location()) else { return false };
            hunks.get(path).is_some_and(|h| matches!(map_line(h, line), Mapped::Changed(_)))
        })
        .map(|d| d.id.clone())
        .collect()
}

/// Where a line of the reviewed version is in the working copy (1-based).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mapped {
    /// The line is unchanged, maybe moved by edits above it.
    Line(u32),
    /// The line itself was edited or deleted: the comment is outdated here; nearest line.
    Changed(u32),
}

impl Mapped {
    pub(crate) fn line(self) -> u32 {
        match self {
            Mapped::Line(line) | Mapped::Changed(line) => line,
        }
    }
}

/// The hunks of a `git diff -U0` (one file).
pub(crate) fn parse_hunks(diff: &str) -> Vec<Hunk> {
    let range = |text: &str| -> Option<(u32, u32)> {
        let (start, count) = match text.split_once(',') {
            Some((start, count)) => (start, count),
            None => (text, "1"),
        };
        Some((start.parse().ok()?, count.parse().ok()?))
    };
    diff.lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("@@ -")?;
            let (old, rest) = rest.split_once(" +")?;
            let new = rest.split(' ').next()?;
            let (old_start, old_count) = range(old)?;
            let (new_start, new_count) = range(new)?;
            Some(Hunk { old_start, old_count, new_start, new_count })
        })
        .collect()
}

/// `line` (1-based) of the old version, in the new one.
pub(crate) fn map_line(hunks: &[Hunk], line: u32) -> Mapped {
    let mut shift: i64 = 0;
    for hunk in hunks {
        match hunk.old_count {
            // Lines inserted after old line `old_start`.
            0 => {
                if hunk.old_start < line {
                    shift += i64::from(hunk.new_count);
                } else {
                    break;
                }
            }
            count => {
                let end = hunk.old_start + count; // first old line after the hunk
                if line < hunk.old_start {
                    break;
                }
                if line < end {
                    // Edited or deleted: the nearest line of what replaced it.
                    let at = match hunk.new_count {
                        0 => hunk.new_start.max(1),
                        n => hunk.new_start + (line - hunk.old_start).min(n - 1),
                    };
                    return Mapped::Changed(at);
                }
                shift += i64::from(hunk.new_count) - i64::from(count);
            }
        }
    }
    Mapped::Line((i64::from(line) + shift).max(1) as u32)
}

/// The working-copy path and line of `line` of `path` at commit `head` in the repository at
/// `root`. A renamed file is followed; an unreadable diff keeps the line as it is.
pub(crate) fn local_position(root: &str, head: &str, path: &str, line: u32) -> (String, Mapped) {
    if !local_diff::is_sha(head) || safe::repo_file_path(path).is_err() {
        return (path.to_owned(), Mapped::Line(line));
    }
    let mut local = path.to_owned();
    if !std::path::Path::new(&format!("{root}/{path}")).exists() {
        // Renamed since: the working copy against that commit says where it went.
        if let Ok(out) = local_diff::run(root, &["diff", "-M", "--name-status", "-z", "--diff-filter=R", head], 1 << 20)
            && let Some(file) = local_diff::parse_name_status(&out.stdout).into_iter().find(|f| f.old_path == path)
        {
            local = file.new_path;
        }
    }
    let mut args = vec!["diff", "--no-ext-diff", "--no-color", "-U0", "-M", head, "--"];
    let both;
    if local == path {
        args.push(path);
    } else {
        both = [path.to_owned(), local.clone()];
        args.extend(both.iter().map(String::as_str));
    }
    match local_diff::run(root, &args, 8 << 20) {
        Ok(out) if out.status == Some(0) => (local, map_line(&parse_hunks(&out.stdout), line)),
        _ => (local, Mapped::Line(line)),
    }
}

/// Unresolved threads with a line, in file and line order.
pub(crate) fn in_order(threads: &[Discussion]) -> Vec<(String, u32, &Discussion)> {
    let mut out: Vec<(String, u32, &Discussion)> = threads
        .iter()
        .filter(|d| d.resolvable() && !d.resolved() && !d.is_system())
        .filter_map(|d| {
            let (path, line) = d.notes.first()?.location()?;
            Some((path.to_owned(), line, d))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    out
}

/// The thread after (or before) `current` in [`in_order`], wrapping around.
pub(crate) fn step<'a>(ordered: &'a [(String, u32, &'a Discussion)], current: Option<&str>, forward: bool) -> Option<&'a Discussion> {
    if ordered.is_empty() {
        return None;
    }
    let at = current.and_then(|id| ordered.iter().position(|(_, _, d)| d.id == id));
    let next = match (at, forward) {
        (None, true) => 0,
        (None, false) => ordered.len() - 1,
        (Some(i), true) => (i + 1) % ordered.len(),
        (Some(i), false) => (i + ordered.len() - 1) % ordered.len(),
    };
    Some(ordered[next].2)
}

/// After a reply or a resolution, the next unresolved thread opens (`addressNext`, on by default).
fn auto_next() -> bool {
    host::setting_bool("addressNext").unwrap_or(true)
}

const QUICK_REPLIES: [(&str, &str); 4] = [("write", "Write a reply…"), ("done", "Done."), ("fixed", "Fixed in the latest push."), ("wontfix", "Won't fix: …")];

impl GitLab {
    /// GitLab: Address Review Comments — the branch checked out and current, then the first
    /// unresolved thread in the editor.
    pub(crate) fn address_review(&mut self, ctx: &Invocation) -> Result<Option<String>, Error> {
        let repo = gitlab_project(ctx)?;
        let iid = self.command_target(&repo)?;
        let project = ctx.project().ok_or("No project is open.")?;
        let mr = api::Project(&repo.path).merge_request(iid)?;
        let local = crate::branch::local_branch(&mr);
        let checked_out = crate::is_window_repository(&repo, ctx) && repo.status.branch.as_deref() == Some(local.as_str());
        if !checked_out {
            if !host::confirm(&format!("Check out !{iid} to address its comments?"), &format!("Comments are fixed in the real code: Better GitLab checks out {local} and opens each unresolved thread at its line."))? {
                return Ok(None);
            }
            self.check_out_merge_request(ctx, Some(&format!("mr:{iid}")))?;
        } else if repo.status.behind > 0
            && host::confirm(&format!("Pull {local}?"), &format!("The branch is {} commits behind its upstream; the comments refer to the newest one.", repo.status.behind))?
        {
            let _task = host::begin_task(&format!("Pulling {local}"), false);
            crate::branch::git_ok(&project, &["pull", "--ff-only", "--no-rebase"])?;
        }
        let _ = self.update_branch(ctx, true);
        self.address_current = None;
        let ordered = self.branch_threads_in_order();
        if ordered.is_empty() {
            return Ok(Some(format!("!{iid} has no unresolved threads on lines. Nothing to address.")));
        }
        self.step_thread(ctx, true)
    }

    fn branch_threads_in_order(&self) -> Vec<(String, u32, Discussion)> {
        let Some(branch) = self.branch.as_ref() else { return Vec::new() };
        in_order(&branch.threads).into_iter().map(|(p, l, d)| (p, l, d.clone())).collect()
    }

    /// Next or previous unresolved thread of the checked-out merge request, at its line in the
    /// local file; without one, the Discussion page moves to it.
    pub(crate) fn step_thread(&mut self, ctx: &Invocation, forward: bool) -> Result<Option<String>, Error> {
        let owned = self.branch_threads_in_order();
        let ordered: Vec<(String, u32, &Discussion)> = owned.iter().map(|(p, l, d)| (p.clone(), *l, d)).collect();
        let Some(thread) = step(&ordered, self.address_current.as_deref(), forward).cloned() else {
            return Ok(None);
        };
        let position = ordered.iter().position(|(_, _, d)| d.id == thread.id).unwrap_or(0) + 1;
        let total = ordered.len();
        let place = self.open_thread_locally(ctx, &thread)?;
        self.address_current = Some(thread.id.clone());
        host::set_status_item(
            ADDRESS_ITEM,
            &StatusItem { text: format!("💬 {position}/{total}"), tooltip: Some(format!("Unresolved thread {position} of {total}: {place}. Click for the next one.")), command: Some("next-unresolved-thread".into()) },
        );
        Ok(None)
    }

    /// Opens the working-copy file of `thread` at its mapped line; returns `path:line`.
    pub(crate) fn open_thread_locally(&mut self, ctx: &Invocation, thread: &Discussion) -> Result<String, Error> {
        let repo = gitlab_project(ctx)?;
        let note = thread.notes.first().ok_or(Error::Stale)?;
        let (path, line) = note.location().ok_or("This thread is not on a line.")?;
        let head = note.position.as_ref().and_then(|p| p.head_sha.clone()).unwrap_or_default();
        let root = local_diff::root_for(&repo.status.root);
        let (local, mapped) = local_position(&root, &head, path, line);
        let local = safe::repo_file_path(&local)?.to_owned();
        host::open_location(&format!("{}/{local}", repo.status.root), mapped.line().saturating_sub(1), 0)?;
        Ok(match mapped {
            Mapped::Line(line) => format!("{local}:{line}"),
            Mapped::Changed(line) => format!("{local}:{line} (changed locally)"),
        })
    }

    /// Reply (quick reply or your text) to a thread of the checked-out merge request, and resolve it too
    /// when asked; then the next unresolved thread.
    pub(crate) fn reply_thread(&mut self, ctx: &Invocation, id: &str, resolve: bool) -> Result<Option<String>, Error> {
        safe::discussion_id(id)?;
        let repo = gitlab_project(ctx)?;
        let mr = self.branch.as_ref().and_then(|b| b.mr.clone()).ok_or("The current branch has no open merge request.")?;
        let items: Vec<PickItem> = QUICK_REPLIES.iter().map(|(key, label)| PickItem::new(key, label)).collect();
        let title = if resolve { "Reply and resolve" } else { "Reply" };
        let Some(choice) = host::pick(title, &items)? else { return Ok(None) };
        let body = match choice.as_str() {
            "write" => host::input_multiline("Reply", None)?,
            "wontfix" => host::input("Won't fix: why?", Some("Won't fix: "))?,
            key => QUICK_REPLIES.iter().find(|(k, _)| *k == key).map(|(_, text)| (*text).to_owned()),
        };
        let Some(body) = body.filter(|b| !b.trim().is_empty()) else { return Ok(None) };
        let _task = host::begin_task(if resolve { "Replying and resolving" } else { "Replying" }, false);
        let api = api::Project(&repo.path);
        api.reply(mr.iid, id, &body)?;
        if resolve {
            api.resolve(mr.iid, id, true)?;
            if let Some(branch) = self.branch.as_mut() {
                branch.threads.retain(|d| d.id != id);
            }
        } else if let Some(thread) = self.branch.as_mut().and_then(|b| b.threads.iter_mut().find(|d| d.id == id)) {
            let me = self.me.clone().unwrap_or_default();
            thread.notes.push(api::Note { body: body.clone(), author: me, ..api::Note::default() });
        }
        self.threads.remove(&mr.iid);
        self.details = None;
        self.redecorate(ctx.project().as_ref());
        crate::refresh_mr_view(crate::DETAILS);
        if auto_next()
            && let Err(e) = self.step_thread(ctx, true)
        {
            host::log(LogLevel::Debug, &format!("next thread: {e}"));
        }
        Ok(Some(if resolve { "Replied and resolved.".into() } else { "Replied.".into() }))
    }

    /// The thread a command acts on: the card's, else (from a shortcut) the one the walk is at.
    pub(crate) fn thread_argument(&self, arg: Option<&str>) -> Result<String, Error> {
        match arg {
            Some(id) => Ok(id.to_owned()),
            None => self
                .address_current
                .clone()
                .filter(|id| self.branch.as_ref().is_some_and(|b| b.threads.iter().any(|d| &d.id == id)))
                .ok_or_else(|| "Go to a thread first: GitLab: Next Unresolved Thread.".into()),
        }
    }

    /// After a resolution from the editor: the next thread when wanted.
    pub(crate) fn after_resolve(&mut self, ctx: &Invocation) {
        if auto_next() && self.address_current.is_some() && self.step_thread(ctx, true).is_err() {
            host::notify(NotificationLevel::Info, "Better GitLab", "No more unresolved threads.");
        }
    }
}

/// The status bar item showing where the walk through the threads is.
pub(crate) const ADDRESS_ITEM: &str = "gitlab-address";

#[cfg(test)]
mod tests {
    use super::*;

    fn hunk(old_start: u32, old_count: u32, new_start: u32, new_count: u32) -> Hunk {
        Hunk { old_start, old_count, new_start, new_count }
    }

    #[test]
    fn hunks_parse_with_and_without_counts() {
        let diff = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -3,0 +4,2 @@ fn a()\n+x\n+y\n@@ -10 +12 @@\n-a\n+b\n@@ -20,3 +22,0 @@\n";
        assert_eq!(parse_hunks(diff), [hunk(3, 0, 4, 2), hunk(10, 1, 12, 1), hunk(20, 3, 22, 0)]);
    }

    #[test]
    fn hunks_split_by_file() {
        let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -2 +2 @@\n-x\n+y\ndiff --git a/b c.rs b/b c.rs\n--- a/b c.rs\n+++ b/b c.rs\n@@ -1,0 +2 @@\n+z\n";
        let by = hunks_by_file(diff);
        assert_eq!(by["a.rs"], [hunk(2, 1, 2, 1)]);
        assert_eq!(by["b c.rs"], [hunk(1, 0, 2, 1)]);
    }

    #[test]
    fn lines_follow_insertions_and_deletions_above() {
        // Two lines inserted after line 3, one line deleted at 6.
        let hunks = [hunk(3, 0, 4, 2), hunk(6, 1, 7, 0)];
        assert_eq!(map_line(&hunks, 2), Mapped::Line(2), "above every change");
        assert_eq!(map_line(&hunks, 3), Mapped::Line(3), "the line the insertion follows");
        assert_eq!(map_line(&hunks, 4), Mapped::Line(6), "pushed down by two");
        assert_eq!(map_line(&hunks, 9), Mapped::Line(10), "+2 -1");
    }

    #[test]
    fn an_edited_or_deleted_line_is_outdated() {
        let hunks = [hunk(5, 2, 5, 3)];
        assert_eq!(map_line(&hunks, 5), Mapped::Changed(5));
        assert_eq!(map_line(&hunks, 6), Mapped::Changed(6));
        assert_eq!(map_line(&hunks, 7), Mapped::Line(8), "after the edit: +1");
        assert_eq!(map_line(&[hunk(5, 1, 4, 0)], 5), Mapped::Changed(4), "deleted: the line before");
        assert_eq!(map_line(&[hunk(1, 1, 0, 0)], 1), Mapped::Changed(1), "deleted first line");
    }

    #[test]
    fn threads_step_in_file_and_line_order_and_wrap() {
        let thread = |id: &str, path: &str, line: u32, resolved: bool| {
            serde_json::from_value::<Discussion>(serde_json::json!({"id": id, "notes": [{"id": 1, "body": "b", "author": {"username": "a"}, "resolvable": true, "resolved": resolved,
                "position": {"new_path": path, "new_line": line}}]})).unwrap()
        };
        let threads = [thread("c", "src/b.rs", 3, false), thread("a", "src/a.rs", 9, false), thread("x", "src/a.rs", 1, true), thread("b", "src/a.rs", 20, false)];
        let ordered = in_order(&threads);
        let ids: Vec<&str> = ordered.iter().map(|(_, _, d)| d.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "c"], "resolved threads are skipped");
        assert_eq!(step(&ordered, None, true).unwrap().id, "a");
        assert_eq!(step(&ordered, Some("a"), true).unwrap().id, "b");
        assert_eq!(step(&ordered, Some("c"), true).unwrap().id, "a", "wraps");
        assert_eq!(step(&ordered, Some("a"), false).unwrap().id, "c");
        assert_eq!(step(&ordered, Some("gone"), true).unwrap().id, "a");
        assert!(step(&[], None, true).is_none());
    }

    #[test]
    fn a_working_copy_line_comes_from_git_with_renames() {
        let _host = openidea_plugin::mock::MockHost::install();
        let (dir, _base, head) = crate::local_diff::tests::fixture();
        let origin = dir.path.join("origin");
        let root = origin.to_string_lossy().into_owned();
        let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&origin).args(args).status().unwrap().success());
        git(&["checkout", "-q", "feature"]);
        // In the working copy: two lines inserted at the top of new name.rs, which is then renamed.
        let text = std::fs::read_to_string(origin.join("src/new name.rs")).unwrap();
        std::fs::write(origin.join("src/new name.rs"), format!("// a\n// b\n{text}")).unwrap();
        git(&["mv", "src/new name.rs", "src/renamed.rs"]);
        // keep.rs: line 2 edited.
        std::fs::write(origin.join("src/keep.rs"), "fn a() {}\nfn b3() {}\nfn c() {}\n").unwrap();

        assert_eq!(local_position(&root, &head, "src/keep.rs", 1), ("src/keep.rs".into(), Mapped::Line(1)));
        assert_eq!(local_position(&root, &head, "src/keep.rs", 2), ("src/keep.rs".into(), Mapped::Changed(2)));
        assert_eq!(local_position(&root, &head, "src/new name.rs", 10), ("src/renamed.rs".into(), Mapped::Line(12)));
    }
}
