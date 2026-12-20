//! The **GitLab Changes** tool window: the IDE's own changes tree (API 1.24 change-review) for the
//! merge request selected in the GitLab window, with each file's unresolved thread count. Opening a
//! file opens it as a reviewable diff with its threads (see `review_diff`).
use std::cell::{Cell, RefCell};

use openidea_plugin::change_review::*;
use openidea_plugin::host;

use crate::cache;
use crate::review_diff::{self, ChangeRow};
use crate::GitLab;

pub(crate) const VIEW: &str = "gitlab-changes";

openidea_plugin::change_review::export!(GitLab with_types_in openidea_plugin::change_review);

#[derive(Default)]
pub struct Pane {
    flat: Cell<bool>,
    collapsed: RefCell<std::collections::BTreeSet<String>>,
    /// The selected row, for Mark Viewed.
    selected: RefCell<Option<String>>,
}

impl Guest for GitLab {
    type ReviewView = Pane;

    fn open(view: String, _: &Invocation) -> Result<Option<ReviewView>, Error> {
        Ok((view == VIEW).then(|| ReviewView::new(Pane::default())))
    }
}

/// The SDK's file diff as the change-review interface takes it.
fn view_diff(diff: openidea_plugin::FileDiff) -> FileDiff {
    FileDiff { left: diff.left, right: diff.right, left_label: diff.left_label, right_label: diff.right_label, title: diff.title }
}

fn failed(error: openidea_plugin::Error) -> Error {
    Error::Failed(error.to_string())
}

impl Pane {
    /// The selected merge request (cached Details; GitLab when none) and its changes.
    fn load(&self, _: &Invocation) -> Result<Option<(review_diff::Target, cache::DetailsSnapshot, Vec<crate::api::FileDiff>)>, Error> {
        let Some(target) = review_diff::selected_target() else { return Ok(None) };
        // An old snapshot may name an old head, whose diffs refuse new comments: read it again.
        let fresh = |s: &cache::DetailsSnapshot| cache::now_secs().saturating_sub(s.at) < cache::FRESH_SECS;
        let snapshot = match cache::load_details(&target.project, target.iid).filter(fresh) {
            Some(snapshot) => snapshot,
            None => {
                let _task = host::begin_task("Loading merge request", false);
                let snapshot = cache::fetch_details(&target.project, target.iid).map_err(failed)?;
                cache::save_details(&target.project, &snapshot);
                snapshot
            }
        };
        let _task = host::begin_task("Loading changes", false);
        // The local repository when it has the commits (fast, no download), else GitLab.
        let root = crate::local_diff::workspace_of(&target.project);
        let files = review_diff::changes_local_first(&target.project, &snapshot.mr, root.as_deref()).map_err(failed)?;
        Ok(Some((target, snapshot, files)))
    }

    fn target_of(&self, rows: &[ChangeRow], snapshot: &cache::DetailsSnapshot, key: &str) -> Result<Target, Error> {
        let row = rows.iter().find(|r| r.key == key && r.file.is_some()).ok_or_else(|| Error::NotFound(key.into()))?;
        let path = &row.file.as_ref().unwrap().0;
        Ok(Target { row_key: row.key.clone(), comparison_key: comparison(snapshot, path) })
    }
}

fn comparison(snapshot: &cache::DetailsSnapshot, path: &str) -> String {
    let head: String = review_diff::head_sha(&snapshot.mr).chars().take(12).collect();
    format!("{}:{head}:{}", snapshot.mr.iid, cache::short_hash(path))
}

impl GuestReviewView for Pane {
    fn render(&self, ctx: &Invocation) -> Result<Review, Error> {
        let _timing = crate::timing::begin("changes-window render");
        crate::api::begin_budget();
        let Some((_, snapshot, files)) = self.load(ctx)? else {
            return Ok(Review {
                rows: Vec::new(),
                grouping: "directory".into(),
                toolbar: Vec::new(),
                status: Some("Select a merge request in the GitLab window to see its changes here.".into()),
            });
        };
        let flat = self.flat.get();
        let unresolved = review_diff::unresolved_by_path(&snapshot.discussions);
        let collapsed = self.collapsed.borrow();
        let project = review_diff::selected_target().map(|t| t.project).unwrap_or_default();
        let root = crate::local_diff::workspace_of(&project).unwrap_or_default();
        let viewed = crate::review::viewed_paths(&root, &project, snapshot.mr.iid, snapshot.mr.diff_refs.as_ref());
        let rows = review_diff::change_rows(&files, &unresolved, &viewed, flat)
            .into_iter()
            .map(|row| {
                let item = TreeItem {
                    key: row.key.clone(),
                    parent: row.parent.clone(),
                    label: row.label.clone(),
                    icon: row.file.is_none().then(|| "folder".into()),
                    detail: row.detail.clone(),
                    expandable: row.file.is_none(),
                    expanded: row.file.is_none() && !collapsed.contains(&row.key),
                };
                match &row.file {
                    None => Row::Group(item),
                    Some((path, status)) => Row::File(File {
                        item,
                        file_name: path.clone(),
                        status: (*status).into(),
                        comparison_key: comparison(&snapshot, path),
                    }),
                }
            })
            .collect();
        let threads: usize = unresolved.values().sum();
        Ok(Review {
            rows,
            grouping: if flat { "flat" } else { "directory" }.into(),
            toolbar: vec![
                Button { id: "viewed".into(), label: "Mark Viewed".into(), icon: Some("check".into()), enabled: self.selected.borrow().as_deref().is_some_and(|k| k.starts_with("file:")) },
                Button { id: "refresh".into(), label: "Refresh".into(), icon: Some("refresh".into()), enabled: true },
            ],
            status: Some(format!(
                "!{} · {} files · {} unresolved {}",
                snapshot.mr.iid,
                files.len(),
                threads,
                if threads == 1 { "thread" } else { "threads" }
            )),
        })
    }

    fn handle(&self, event: Event, ctx: &Invocation) -> Result<(), Error> {
        let _timing = crate::timing::begin("changes-window action");
        crate::api::begin_budget();
        match event {
            Event::Tree(ViewEvent::Activate(key)) => {
                let Some((target, snapshot, files)) = self.load(ctx)? else { return Err(Error::Stale) };
                let path = key.strip_prefix("file:").ok_or_else(|| Error::NotFound(key.clone()))?;
                let file = files.iter().find(|f| f.new_path == path).ok_or_else(|| Error::NotFound(key.clone()))?;
                let _task = host::begin_task(&format!("Opening {path}"), false);
                // The reviewable diff, with threads; a host that refuses it gets the plain one.
                if review_diff::open(&target.project, &snapshot.mr, file, &snapshot.discussions, &snapshot.drafts).is_err() {
                    let rows = review_diff::change_rows(&files, &Default::default(), &Default::default(), self.flat.get());
                    let diff = review_diff::file_texts(&target.project, &snapshot.mr, file).map_err(failed)?;
                    open_diff(&self.target_of(&rows, &snapshot, &key)?, &view_diff(diff), Some(path))?;
                }
            }
            Event::Tree(ViewEvent::Button(id)) if id == "refresh" => {
                if let Some(target) = review_diff::selected_target() {
                    let _task = host::begin_task("Refreshing changes", false);
                    let snapshot = cache::fetch_details(&target.project, target.iid).map_err(failed)?;
                    cache::save_details(&target.project, &snapshot);
                }
            }
            Event::Tree(ViewEvent::Select(key)) => {
                *self.selected.borrow_mut() = Some(key);
            }
            Event::Tree(ViewEvent::Button(id)) if id == "viewed" => {
                let key = self.selected.borrow().clone().ok_or(Error::Stale)?;
                let path = key.strip_prefix("file:").ok_or(Error::Stale)?.to_owned();
                let Some((target, snapshot, _)) = self.load(ctx)? else { return Err(Error::Stale) };
                let root = crate::local_diff::workspace_of(&target.project).unwrap_or_default();
                crate::review::toggle_viewed(&root, &target.project, target.iid, snapshot.mr.diff_refs.as_ref(), &path).map_err(failed)?;
            }
            Event::Tree(ViewEvent::Collapse(key)) => {
                self.collapsed.borrow_mut().insert(key);
            }
            Event::Tree(ViewEvent::Expand(key)) => {
                self.collapsed.borrow_mut().remove(&key);
            }
            Event::CollapseAll => {
                let Some((_, _, files)) = self.load(ctx)? else { return Ok(()) };
                let rows = review_diff::change_rows(&files, &Default::default(), &Default::default(), false);
                *self.collapsed.borrow_mut() = rows.into_iter().filter(|r| r.file.is_none()).map(|r| r.key).collect();
            }
            Event::ExpandAll => self.collapsed.borrow_mut().clear(),
            Event::SetGrouping(mode) => self.flat.set(mode == "flat"),
            Event::Locate(key) => {
                let Some((_, snapshot, files)) = self.load(ctx)? else { return Err(Error::NotFound(key)) };
                let file = files.iter().find(|f| comparison(&snapshot, &f.new_path) == key).ok_or_else(|| Error::NotFound(key.clone()))?;
                // Expose the file's folders.
                let mut collapsed = self.collapsed.borrow_mut();
                let mut dir = file.new_path.as_str();
                while let Some((parent, _)) = dir.rsplit_once('/') {
                    collapsed.remove(&format!("dir:{parent}"));
                    dir = parent;
                }
            }
            Event::Tree(_) | Event::Other(_) => {}
        }
        Ok(())
    }

    fn read_preview(&self, target: Target, ctx: &Invocation) -> Result<Preview, Error> {
        let _timing = crate::timing::begin("changes-window preview");
        crate::api::begin_budget();
        let Some((selected, snapshot, files)) = self.load(ctx)? else { return Err(Error::Stale) };
        let path = target.row_key.strip_prefix("file:").unwrap_or_default();
        let file = files.iter().find(|f| f.new_path == path).ok_or(Error::Stale)?;
        if comparison(&snapshot, path) != target.comparison_key {
            return Err(Error::Stale);
        }
        let _task = host::begin_task(&format!("Loading {path}"), false);
        let body = match review_diff::file_texts(&selected.project, &snapshot.mr, file) {
            Ok(diff) => PreviewBody::Diff(view_diff(diff)),
            Err(error) => PreviewBody::Message(error.to_string()),
        };
        Ok(Preview { target, body })
    }
}
