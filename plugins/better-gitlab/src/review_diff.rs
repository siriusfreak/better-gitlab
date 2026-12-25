//! Review in the IDE's own diff viewer (API 1.24): a merge request's file opens as a reviewable diff
//! with its GitLab threads on their lines. New comments, replies and resolve/unresolve come back as
//! `diff-review-action` events and are written to GitLab, then the diff gets the updated threads.
//! The changes tree (the native review tool window and the Changes section) lists the files with
//! their unresolved thread counts.
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};

use openidea_plugin::host::{self, storage};
use openidea_plugin::{DiffReview, DiffReviewAction, DiffReviewEvent, Error, FileDiff as ViewDiff, ReviewComment, ReviewSide, ReviewThread};
use serde::{Deserialize, Serialize};

use crate::api::{self, Discussion, DraftNote, FileDiff, MergeRequest};
use crate::cache;
use crate::review::parse_diff;

/// The merge request a review diff or the changes tree is about: the one selected in Details.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Target {
    /// `group/name` on the server.
    pub project: String,
    /// The repository root in this window, for opening local files.
    pub root: String,
    pub iid: u64,
}

/// The selection the GitLab window stored (`selected` and its scope `[path, root, remote, token]`).
pub(crate) fn selected_target() -> Option<Target> {
    let iid = storage::get(crate::SELECTED_KEY).ok().flatten()?.parse().ok()?;
    let scope: Vec<String> = serde_json::from_str(&storage::get(crate::SELECTED_SCOPE_KEY).ok().flatten()?).ok()?;
    Some(Target { project: scope.first()?.clone(), root: scope.get(1).cloned().unwrap_or_default(), iid })
}

thread_local! {
    /// File texts by (sha, path), the last few: a file stays open while it is reviewed.
    static TEXTS: RefCell<VecDeque<((String, String), String)>> = const { RefCell::new(VecDeque::new()) };
    /// The changes of a merge request at a head commit, too large for the storage cache maybe.
    static CHANGES: RefCell<Option<KeptChanges>> = const { RefCell::new(None) };
}
const TEXTS_KEPT: usize = 24;
/// (project, iid, head commit, files).
type KeptChanges = (String, u64, String, Vec<FileDiff>);
/// Review diffs per window the host allows (keys are reused per file and head commit).
pub(crate) const KEY_PREFIX: &str = "gl";

#[derive(Default, Deserialize, Serialize)]
struct ChangesSnapshot {
    head: String,
    files: Vec<FileDiff>,
}

fn changes_key(project: &str, iid: u64) -> String {
    format!("changes:{project}:{iid}")
}

/// The merge request's changed files at `head` (memory, storage, then GitLab).
pub(crate) fn changes(project: &str, mr: &MergeRequest) -> Result<Vec<FileDiff>, Error> {
    if let Some(files) = cached_changes(project, mr) {
        return Ok(files);
    }
    let files = api::Project(project).diffs(mr.iid)?;
    store_changes(project, mr, files.clone());
    Ok(files)
}

/// [`changes`], from the local repository at `root` first when it has both commits.
pub(crate) fn changes_local_first(project: &str, mr: &MergeRequest, root: Option<&str>) -> Result<Vec<FileDiff>, Error> {
    if let Some(files) = cached_changes(project, mr) {
        return Ok(files);
    }
    if let (Some(root), Some(refs)) = (root, mr.diff_refs.as_ref())
        && crate::local_diff::has_commits(root, &[&refs.head_sha, &refs.base_sha])
        && let Ok(files) = crate::local_diff::diff(root, &refs.base_sha, &refs.head_sha)
    {
        crate::local_diff::remember_root(project, root);
        store_changes(project, mr, files.clone());
        return Ok(files);
    }
    changes(project, mr)
}

/// The changed files of `mr` at its head when memory or the cache has them: no request.
pub(crate) fn cached_changes(project: &str, mr: &MergeRequest) -> Option<Vec<FileDiff>> {
    let head = head_sha(mr);
    if let Some(files) = CHANGES.with(|c| c.borrow().as_ref().filter(|(p, i, h, _)| p == project && *i == mr.iid && *h == head).map(|(_, _, _, f)| f.clone())) {
        return Some(files);
    }
    let files = cache::load_raw::<ChangesSnapshot>(&changes_key(project, mr.iid)).filter(|s| s.head == head)?.files;
    CHANGES.with(|c| *c.borrow_mut() = Some((project.to_owned(), mr.iid, head, files.clone())));
    Some(files)
}

/// Keeps the changed files of `mr` in memory, and in the cache when they fit there.
pub(crate) fn store_changes(project: &str, mr: &MergeRequest, files: Vec<FileDiff>) {
    let head = head_sha(mr);
    cache::save_raw(&changes_key(project, mr.iid), &ChangesSnapshot { head: head.clone(), files: files.clone() });
    CHANGES.with(|c| *c.borrow_mut() = Some((project.to_owned(), mr.iid, head, files)));
}

pub(crate) fn head_sha(mr: &MergeRequest) -> String {
    mr.diff_refs.as_ref().map(|r| r.head_sha.clone()).filter(|s| !s.is_empty()).or_else(|| mr.sha.clone()).unwrap_or_default()
}

fn text_at(project: &str, path: &str, sha: &str) -> Result<String, Error> {
    let key = (sha.to_owned(), path.to_owned());
    if let Some(text) = TEXTS.with(|t| t.borrow().iter().find(|(k, _)| *k == key).map(|(_, v)| v.clone())) {
        return Ok(text);
    }
    // The local repository first when the changes came from there (it has both commits).
    let local = crate::local_diff::root_of(project).and_then(|root| match crate::local_diff::show(&root, sha, path) {
        Ok(Some(text)) => Some(text),
        Ok(None) => Some(format!("{path}: binary, or larger than {} MiB; not shown.\n", crate::local_diff::MAX_FILE >> 20)),
        Err(_) => None,
    });
    let text = match local {
        Some(text) => text,
        None => api::Project(project).raw_file(path, sha)?,
    };
    TEXTS.with(|t| {
        let mut texts = t.borrow_mut();
        texts.push_back((key, text.clone()));
        while texts.len() > TEXTS_KEPT {
            texts.pop_front();
        }
    });
    Ok(text)
}

/// `added`, `deleted`, `renamed` or `modified`, as the changes tree names it.
pub(crate) fn status(file: &FileDiff) -> &'static str {
    match (file.new_file, file.deleted_file, file.renamed_file) {
        (true, _, _) => "added",
        (_, true, _) => "deleted",
        (_, _, true) => "renamed",
        _ => "modified",
    }
}

/// The before and after of `file`: the base and head versions from GitLab.
pub(crate) fn file_texts(project: &str, mr: &MergeRequest, file: &FileDiff) -> Result<ViewDiff, Error> {
    let refs = mr.diff_refs.as_ref().ok_or("GitLab didn't say which commits this merge request compares. Refresh it.")?;
    let left = match file.new_file {
        true => None,
        false => Some(text_at(project, &file.old_path, &refs.base_sha)?),
    };
    let right = match file.deleted_file {
        true => None,
        false => Some(text_at(project, &file.new_path, &refs.head_sha)?),
    };
    let short = |sha: &str| sha.chars().take(8).collect::<String>();
    Ok(ViewDiff {
        left,
        right,
        left_label: Some(format!("{} @ {}", mr.target_branch, short(&refs.base_sha))),
        right_label: Some(format!("!{} @ {}", mr.iid, short(&refs.head_sha))),
        title: Some(format!("!{} {} @ {}", mr.iid, file.new_path, short(&refs.head_sha))),
    })
}

/// Whether `thread` sits on `file`, and on which side and 1-based line.
fn anchor(thread: &Discussion, file: &FileDiff, head: &str) -> Option<(ReviewSide, u32)> {
    let position = thread.notes.first()?.position.as_ref()?;
    // Threads made on an older version of the diff would land on unrelated lines.
    if position.head_sha.as_deref().is_some_and(|sha| !sha.is_empty() && !head.is_empty() && sha != head) {
        return None;
    }
    match (position.new_line, position.old_line) {
        (Some(line), _) if position.new_path.as_deref() == Some(file.new_path.as_str()) => Some((ReviewSide::Right, line)),
        (None, Some(line)) if position.old_path.as_deref() == Some(file.old_path.as_str()) => Some((ReviewSide::Left, line)),
        _ => None,
    }
}

/// The plain text of a comment for the diff viewer (it doesn't render Markdown): hidden HTML
/// comments go, the rest stays as written.
fn plain(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        rest = rest[start + 4..].find("-->").map_or("", |end| &rest[start + 4 + end + 3..]);
    }
    out.push_str(rest);
    let text = out.trim();
    let mut clipped: String = text.chars().take(16 * 1024).collect();
    if clipped.len() < text.len() {
        clipped.push('…');
    }
    clipped
}

fn bounded(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// The threads of `file`, plus your pending review comments on it, as the diff viewer shows them.
pub(crate) fn diff_review(mr: &MergeRequest, discussions: &[Discussion], drafts: &[DraftNote], file: &FileDiff) -> DiffReview {
    let open = mr.state == "opened";
    let head = head_sha(mr);
    let mut threads: Vec<ReviewThread> = discussions
        .iter()
        .filter(|d| !d.is_system())
        .filter_map(|d| {
            let (side, line) = anchor(d, file, &head)?;
            let line = line.saturating_sub(1);
            Some(ReviewThread {
                id: bounded(&d.id, 200),
                side,
                start: line,
                end: line,
                resolved: d.resolvable() && d.resolved(),
                can_reply: open,
                can_resolve: open && d.resolvable(),
                comments: d
                    .notes
                    .iter()
                    .filter(|n| !n.system)
                    .map(|n| ReviewComment { author: bounded(&n.author.username, 120), body: plain(&n.body), date: bounded(&n.created_at, 120) })
                    .collect(),
            })
        })
        .collect();
    for draft in drafts {
        let Some(position) = draft.position.as_ref() else { continue };
        let (side, line) = match (position.new_line, position.old_line) {
            (Some(line), _) if position.new_path.as_deref() == Some(file.new_path.as_str()) => (ReviewSide::Right, line),
            (None, Some(line)) if position.old_path.as_deref() == Some(file.old_path.as_str()) => (ReviewSide::Left, line),
            _ => continue,
        };
        threads.push(ReviewThread {
            id: format!("draft:{}", draft.id),
            side,
            start: line.saturating_sub(1),
            end: line.saturating_sub(1),
            resolved: false,
            can_reply: false,
            can_resolve: false,
            comments: vec![ReviewComment { author: "Pending (your review)".into(), body: plain(&draft.note), date: String::new() }],
        });
    }
    DiffReview { can_comment: open, threads }
}

/// The key of a review diff: merge request, head commit and file. Actions on an older head are refused.
pub(crate) fn review_key(mr: &MergeRequest, file: &FileDiff) -> String {
    let head: String = head_sha(mr).chars().take(12).collect();
    let mut key = format!("{KEY_PREFIX}:{}:{head}:{}", mr.iid, file.new_path);
    if key.encode_utf16().count() > 250 {
        key = format!("{KEY_PREFIX}:{}:{head}:#{}", mr.iid, crate::cache::short_hash(&file.new_path));
    }
    key
}

fn parse_key(key: &str) -> Option<(u64, &str)> {
    let mut parts = key.splitn(4, ':');
    (parts.next()? == KEY_PREFIX).then_some(())?;
    let iid = parts.next()?.parse().ok()?;
    Some((iid, parts.next().filter(|head| head.len() >= 7 && head.bytes().all(|b| b.is_ascii_hexdigit()))?))
}

/// The GitLab position of a new comment on 1-based `line` of `side`: a line of the patch keeps its
/// own numbers; an unchanged line outside the patch gets both, shifted by the hunks before it.
pub(crate) fn line_position(file: &FileDiff, side: ReviewSide, line: u32) -> (Option<u32>, Option<u32>) {
    let lines = parse_diff(&file.diff);
    let found = lines.iter().find(|l| l.kind != '@' && match side {
        ReviewSide::Right => l.new == Some(line),
        ReviewSide::Left => l.old == Some(line),
    });
    if let Some(found) = found {
        return (found.old, found.new);
    }
    // Outside every hunk: unchanged, shifted by what the hunks before it added or removed.
    let mut shift: i64 = 0;
    for header in lines.iter().filter(|l| l.kind == '@') {
        let Some((old_start, old_count, new_start, new_count)) = hunk_counts(&header.text) else { continue };
        let (start, count) = match side { ReviewSide::Right => (new_start, new_count), ReviewSide::Left => (old_start, old_count) };
        if u64::from(line) >= u64::from(start) + u64::from(count) {
            shift += i64::from(new_count) - i64::from(old_count);
        }
    }
    let other = |value: i64| u32::try_from(value).ok().filter(|v| *v > 0);
    match side {
        ReviewSide::Right => (other(i64::from(line) - shift), Some(line)),
        ReviewSide::Left => (Some(line), other(i64::from(line) + shift)),
    }
}

fn hunk_counts(header: &str) -> Option<(u32, u32, u32, u32)> {
    let mut parts = header.split_whitespace();
    (parts.next()? == "@@").then_some(())?;
    let range = |text: &str| -> Option<(u32, u32)> {
        let mut numbers = text.split(',');
        let start = numbers.next()?.parse().ok()?;
        let count = numbers.next().map_or(Some(1), |c| c.parse().ok())?;
        Some((start, count))
    };
    let (old_start, old_count) = range(parts.next()?.strip_prefix('-')?)?;
    let (new_start, new_count) = range(parts.next()?.strip_prefix('+')?)?;
    Some((old_start, old_count, new_start, new_count))
}

/// Opens `file` of `mr` as a reviewable diff with its threads.
/// Opens `file` as a review diff. The host reuses the tab of the same review (same key and path),
/// so opening it again focuses it. `line` (1-based, new side) scrolls to a thread.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))] // the GitLab Changes tool window
pub(crate) fn open(project: &str, mr: &MergeRequest, file: &FileDiff, discussions: &[Discussion], drafts: &[DraftNote]) -> Result<(), Error> {
    open_at(project, mr, file, discussions, drafts, None)
}

pub(crate) fn open_at(project: &str, mr: &MergeRequest, file: &FileDiff, discussions: &[Discussion], drafts: &[DraftNote], line: Option<u32>) -> Result<(), Error> {
    let diff = file_texts(project, mr, file)?;
    // The host limits a review diff's path to 256 UTF-16 units: longer ones open read-only.
    if file.new_path.encode_utf16().count() > 250 {
        return host::open_file_diff(&diff, Some(&file.new_path));
    }
    let review = diff_review(mr, discussions, drafts, file);
    match line {
        Some(line) => host::open_review_diff_at(&diff, &review_key(mr, file), &file.new_path, &review, line.saturating_sub(1), ReviewSide::Right),
        None => host::open_review_diff(&diff, &review_key(mr, file), &file.new_path, &review),
    }
}

/// Writes a comment, reply or resolution from a review diff to GitLab and returns the diff's threads
/// afterwards. Comments go to your pending review when "Add to review" is on (the remembered choice).
pub(crate) fn act(event: &DiffReviewEvent) -> Result<DiffReview, String> {
    let target = selected_target().ok_or("Select the merge request in the GitLab window first.")?;
    let (iid, head) = parse_key(&event.key).ok_or("This diff wasn't opened by Better GitLab.")?;
    if iid != target.iid {
        return Err(format!("This diff is for !{iid}; the GitLab window shows !{}. Select !{iid} again.", target.iid));
    }
    let api = api::Project(&target.project);
    let mr = api.merge_request(iid).map_err(|e| e.to_string())?;
    if !head_sha(&mr).starts_with(head) {
        return Err("The merge request has new commits since this diff opened. Open the file again.".into());
    }
    let files = changes(&target.project, &mr).map_err(|e| e.to_string())?;
    let file = files.iter().find(|f| f.new_path == event.path).ok_or("This file is no longer part of the merge request.")?;
    let as_draft = crate::preference(crate::AS_DRAFT_KEY, true);
    let result = match &event.action {
        DiffReviewAction::Comment { side, end, body, .. } => {
            if body.trim().is_empty() {
                return Err("Write a comment first.".into());
            }
            let refs = mr.diff_refs.as_ref().ok_or("GitLab didn't say which commits this merge request compares.")?;
            if file.diff.is_empty() && !file.new_file && !file.deleted_file {
                return Err("GitLab didn't send this file's diff (too large or binary). Comment on GitLab.".into());
            }
            let (old, new) = line_position(file, *side, end + 1);
            let position = api::diff_position(refs, &file.old_path, &file.new_path, old, new);
            match as_draft {
                true => api.create_draft(iid, body, Some(position), None),
                false => api.discuss(iid, body, Some(position)),
            }
        }
        DiffReviewAction::Reply { thread, body } => {
            if body.trim().is_empty() {
                return Err("Write a reply first.".into());
            }
            match as_draft {
                true => api.create_draft(iid, body, None, Some(thread)),
                false => api.reply(iid, thread, body),
            }
        }
        DiffReviewAction::SetResolved { thread, resolved } => api.resolve(iid, thread, *resolved),
    };
    result.map_err(|e| e.to_string())?;
    // Fresh threads, kept for Details and the editor too.
    let snapshot = cache::fetch_details(&target.project, iid).map_err(|e| e.to_string())?;
    cache::save_details(&target.project, &snapshot);
    Ok(diff_review(&snapshot.mr, &snapshot.discussions, &snapshot.drafts, file))
}

/// Unresolved threads per file path (new path), for the changes tree.
pub(crate) fn unresolved_by_path(discussions: &[Discussion]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for d in discussions.iter().filter(|d| d.resolvable() && !d.resolved()) {
        let path = d.notes.first().and_then(|n| n.position.as_ref()).and_then(|p| p.new_path.clone().or_else(|| p.old_path.clone()));
        if let Some(path) = path {
            *counts.entry(path).or_insert(0) += 1;
        }
    }
    counts
}

/// One row of the changes tree, independent of the host's tree types.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))] // the GitLab Changes tool window (wasm only)
pub(crate) struct ChangeRow {
    pub key: String,
    pub parent: Option<String>,
    pub label: String,
    /// `None` for a folder.
    pub file: Option<(String, &'static str)>,
    pub detail: Option<String>,
}

/// Added and removed lines in a patch.
pub(crate) fn line_counts(patch: &str) -> (usize, usize) {
    let mut counts = (0, 0);
    for line in patch.lines() {
        match line.as_bytes().first() {
            Some(b'+') => counts.0 += 1,
            Some(b'-') => counts.1 += 1,
            _ => {}
        }
    }
    counts
}

/// Folders before their files, sorted, folders with a single child folder folded into one row
/// ("src/main/java"); each file's detail: +/- lines, unresolved threads, viewed.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) fn change_rows(files: &[FileDiff], unresolved: &BTreeMap<String, usize>, viewed: &std::collections::BTreeSet<String>, flat: bool) -> Vec<ChangeRow> {
    let mut rows: Vec<ChangeRow> = Vec::new();
    let mut folders: BTreeMap<String, ()> = BTreeMap::new();
    let mut sorted: Vec<&FileDiff> = files.iter().collect();
    sorted.sort_by(|a, b| a.new_path.cmp(&b.new_path));
    for file in sorted {
        let (dir, name) = file.new_path.rsplit_once('/').unwrap_or(("", file.new_path.as_str()));
        let parent = (!flat && !dir.is_empty()).then(|| format!("dir:{dir}"));
        if !flat && !dir.is_empty() {
            let mut path = String::new();
            for part in dir.split('/') {
                let parent_key = (!path.is_empty()).then(|| format!("dir:{path}"));
                if !path.is_empty() {
                    path.push('/');
                }
                path.push_str(part);
                if folders.insert(path.clone(), ()).is_none() {
                    rows.push(ChangeRow { key: format!("dir:{path}"), parent: parent_key, label: part.to_owned(), file: None, detail: None });
                }
            }
        }
        let mut parts: Vec<String> = Vec::new();
        if flat && !dir.is_empty() {
            parts.push(dir.to_owned());
        }
        parts.push(match (file.binary, file.too_large) {
            (true, _) => "binary".into(),
            (_, true) => "too large".into(),
            _ => {
                let (added, deleted) = line_counts(&file.diff);
                format!("+{added} −{deleted}")
            }
        });
        if let Some(n) = unresolved.get(&file.new_path).filter(|n| **n > 0) {
            parts.push(format!("{n} unresolved"));
        }
        if viewed.contains(&file.new_path) {
            parts.push("✓ viewed".into());
        }
        let label = match file.renamed_file {
            true => format!("{name} ← {}", file.old_path),
            false => name.to_owned(),
        };
        rows.push(ChangeRow { key: format!("file:{}", file.new_path), parent, label, file: Some((file.new_path.clone(), status(file))), detail: Some(parts.join(" · ")) });
    }
    fold_folders(&mut rows);
    rows
}

/// A folder whose only child is a folder becomes one row with it ("a/b/c").
fn fold_folders(rows: &mut Vec<ChangeRow>) {
    loop {
        let mut children: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (i, row) in rows.iter().enumerate() {
            if let Some(parent) = &row.parent {
                children.entry(parent.as_str()).or_default().push(i);
            }
        }
        let fold = rows.iter().enumerate().find_map(|(i, row)| {
            let kids = children.get(row.key.as_str())?;
            (row.file.is_none() && kids.len() == 1 && rows[kids[0]].file.is_none()).then_some((i, kids[0]))
        });
        let Some((outer, inner)) = fold else { return };
        let (label, parent) = (rows[outer].label.clone(), rows[outer].parent.clone());
        rows[inner].label = format!("{label}/{}", rows[inner].label);
        rows[inner].parent = parent;
        rows.remove(outer);
    }
}
