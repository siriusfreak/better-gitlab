//! A merge request's changes from the local git repository instead of GitLab's diff API.
//!
//! GitLab compares `base_sha` with `head_sha` (its `diff_refs`); with both commits in the local
//! repository, `git diff base head` gives the same files and patches in milliseconds, and
//! `git show` the file contents for the diff viewer. Missing commits are fetched by a git process
//! left running (`host::start`) that the background polls, so the plugin keeps answering clicks
//! meanwhile. Anything that fails (no `process:git`, no network, not the merge request's project,
//! a partial clone that would download blobs) falls back to the API.

use crate::api::FileDiff;
use openidea_plugin::{Error, host};

/// Git never asks for credentials here and never downloads objects behind a command's back
/// (a partial clone would fetch every missing blob, one request each).
const ENV: [(&str, &str); 3] = [("GIT_TERMINAL_PROMPT", "0"), ("GIT_NO_LAZY_FETCH", "1"), ("GIT_OPTIONAL_LOCKS", "0")];
/// The whole patch of a merge request read at once, at most.
const MAX_PATCH: u32 = 32 << 20;
/// A file's patch above this is left out (shown as too large), as GitLab does.
const MAX_FILE_PATCH: usize = 1 << 20;
/// File contents shown in the diff viewer, at most.
pub(crate) const MAX_FILE: u64 = 4 << 20;

pub(crate) struct Output {
    pub status: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

fn command(root: &str, args: &[&str]) -> host::Command {
    let mut all = vec!["-C".to_owned(), root.to_owned(), "-c".into(), "core.quotepath=false".into()];
    all.extend(args.iter().map(|a| (*a).to_owned()));
    host::Command { program: "git".into(), args: all, env: ENV.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect() }
}

/// Runs a quick local git command (never one that uses the network) and waits for it.
#[cfg(not(test))]
pub(crate) fn run(root: &str, args: &[&str], max: u32) -> Result<Output, Error> {
    let options = host::ProcessOptions { max_output_bytes: Some(max), buffer_bytes: None };
    let output = host::run_captured(&command(root, args), None, None, Some(options))?;
    Ok(Output { status: output.status, stdout: output.stdout, stderr: output.stderr })
}

/// Tests run the real git.
#[cfg(test)]
pub(crate) fn run(root: &str, args: &[&str], max: u32) -> Result<Output, Error> {
    let cmd = command(root, args);
    let output = std::process::Command::new("git").args(&cmd.args).envs(cmd.env.iter().map(|(k, v)| (k, v))).output().map_err(|e| Error::Failed(e.to_string()))?;
    if output.stdout.len() > max as usize {
        return Err(Error::Failed("output too large".into()));
    }
    Ok(Output { status: output.status.code(), stdout: String::from_utf8_lossy(&output.stdout).into_owned(), stderr: String::from_utf8_lossy(&output.stderr).into_owned() })
}

/// A git command left running (a fetch).
pub(crate) struct Job {
    #[cfg(not(test))]
    child: host::Child,
    #[cfg(test)]
    done: Option<Output>,
    stderr: String,
}

impl Job {
    #[cfg(not(test))]
    pub(crate) fn start(root: &str, args: &[&str]) -> Result<Self, Error> {
        Ok(Self { child: host::start(&command(root, args), None)?, stderr: String::new() })
    }

    #[cfg(test)]
    pub(crate) fn start(root: &str, args: &[&str]) -> Result<Self, Error> {
        Ok(Self { done: Some(run(root, args, 1 << 20)?), stderr: String::new() })
    }

    /// `None` while it runs; never waits.
    #[cfg(not(test))]
    pub(crate) fn poll(&mut self) -> Option<Result<(), String>> {
        match self.child.poll(64 * 1024) {
            Err(e) => Some(Err(e.to_string())),
            Ok(chunk) => {
                if self.stderr.len() < 4096 {
                    self.stderr.push_str(&chunk.stderr);
                }
                chunk.status.map(|status| match status {
                    0 => Ok(()),
                    _ => Err(last_line(&self.stderr)),
                })
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn poll(&mut self) -> Option<Result<(), String>> {
        let output = self.done.take()?;
        self.stderr = output.stderr;
        Some(match output.status {
            Some(0) => Ok(()),
            _ => Err(last_line(&self.stderr)),
        })
    }
}

fn last_line(text: &str) -> String {
    text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("git failed").chars().take(200).collect()
}

thread_local! {
    /// Where local git reads work for a GitLab project (`group/name` → repository root), learnt
    /// when its changes were read locally; the diff viewer then reads file contents there too.
    static ROOTS: std::cell::RefCell<std::collections::BTreeMap<String, String>> = const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}

#[cfg(test)]
thread_local! {
    static TEST_ROOT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// The repository root to read locally: the workspace's, or a test fixture's.
pub(crate) fn root_for(workspace_root: &str) -> String {
    #[cfg(test)]
    if let Some(root) = TEST_ROOT.with(|r| r.borrow().clone()) {
        return root;
    }
    workspace_root.to_owned()
}

#[cfg(test)]
pub(crate) fn set_test_root(root: Option<&str>) {
    TEST_ROOT.with(|r| *r.borrow_mut() = root.map(str::to_owned));
}

thread_local! {
    /// The workspace repository of each GitLab project, as the window last resolved it.
    static WORKSPACE: std::cell::RefCell<std::collections::BTreeMap<String, String>> = const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}

pub(crate) fn note_workspace(project: &str, root: &str) {
    WORKSPACE.with(|w| w.borrow_mut().insert(project.to_owned(), root.to_owned()));
}

/// The repository root of `project` in this window (for the GitLab Changes tool window).
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) fn workspace_of(project: &str) -> Option<String> {
    WORKSPACE.with(|w| w.borrow().get(project).cloned()).map(|root| root_for(&root))
}

pub(crate) fn remember_root(project: &str, root: &str) {
    ROOTS.with(|r| r.borrow_mut().insert(project.to_owned(), root.to_owned()));
}

pub(crate) fn root_of(project: &str) -> Option<String> {
    ROOTS.with(|r| r.borrow().get(project).cloned())
}

/// Whether every one of `shas` is a commit the repository has.
pub(crate) fn has_commits(root: &str, shas: &[&str]) -> bool {
    shas.iter().all(|sha| {
        is_sha(sha) && run(root, &["cat-file", "-e", &format!("{sha}^{{commit}}")], 4096).is_ok_and(|o| o.status == Some(0))
    })
}

pub(crate) fn is_sha(sha: &str) -> bool {
    (7..=64).contains(&sha.len()) && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The fetches that bring `shas` (the merge request's head, then its base) into the repository,
/// tried in order: the commits themselves (GitLab serves reachable commits by id), then the
/// merge request's own ref with the target branch.
pub(crate) fn fetch_attempts(remote: &str, iid: u64, target: &str, shas: &[&str]) -> Vec<Vec<String>> {
    let base = ["fetch", "--no-tags", "--no-write-fetch-head", "--quiet", "--no-recurse-submodules", remote];
    let with = |refs: Vec<String>| base.iter().map(|s| (*s).to_owned()).chain(refs).collect::<Vec<_>>();
    let mut by_ref = vec![format!("refs/merge-requests/{iid}/head")];
    if !target.is_empty() && !target.starts_with('-') {
        by_ref.push(format!("refs/heads/{target}"));
    }
    vec![with(shas.iter().map(|s| (*s).to_owned()).collect()), with(by_ref)]
}

/// The changed files between `base` and `head` with their patches, as GitLab's diff API lists
/// them. `None` when git can't say (missing objects, too much output).
pub(crate) fn diff(root: &str, base: &str, head: &str) -> Result<Vec<FileDiff>, Error> {
    if !is_sha(base) || !is_sha(head) {
        return Err(Error::Invalid("not a commit id".into()));
    }
    let names = run(root, &["diff", "--no-ext-diff", "--no-color", "-M", "-z", "--name-status", base, head], MAX_PATCH)?;
    if names.status != Some(0) {
        return Err(Error::Failed(last_line(&names.stderr)));
    }
    let mut files = parse_name_status(&names.stdout);
    let patch = run(root, &["diff", "--no-ext-diff", "--no-color", "-M", "-U3", base, head], MAX_PATCH)?;
    if patch.status != Some(0) {
        return Err(Error::Failed(last_line(&patch.stderr)));
    }
    let patches = split_patch(&patch.stdout);
    // Both list the files in the same order; a mismatch would pair the wrong patches.
    if patches.len() != files.len() {
        return Err(Error::Failed(format!("git listed {} files and {} patches", files.len(), patches.len())));
    }
    for (file, (binary, text)) in files.iter_mut().zip(patches) {
        file.binary = binary;
        match text.len() > MAX_FILE_PATCH {
            true => file.too_large = true,
            false => file.diff = text,
        }
    }
    Ok(files)
}

/// `git diff -z --name-status -M`: `A\0path\0`, `R100\0old\0new\0`, …
pub(crate) fn parse_name_status(text: &str) -> Vec<FileDiff> {
    let mut parts = text.split('\0').filter(|p| !p.is_empty());
    let mut files = Vec::new();
    while let Some(status) = parts.next() {
        let kind = status.chars().next().unwrap_or('M');
        let Some(first) = parts.next() else { break };
        let (old, new) = match kind {
            'R' | 'C' => match parts.next() {
                Some(second) => (first, second),
                None => break,
            },
            _ => (first, first),
        };
        files.push(FileDiff {
            old_path: old.to_owned(),
            new_path: new.to_owned(),
            new_file: kind == 'A' || kind == 'C',
            deleted_file: kind == 'D',
            renamed_file: kind == 'R',
            ..FileDiff::default()
        });
    }
    files
}

/// Each file's part of a whole patch: whether it is binary, and its hunks (from the first `@@`,
/// as GitLab's API gives them).
pub(crate) fn split_patch(text: &str) -> Vec<(bool, String)> {
    let mut out = Vec::new();
    for section in text.split("\ndiff --git ").enumerate().map(|(i, s)| if i == 0 { s.strip_prefix("diff --git ").unwrap_or(s) } else { s }) {
        if section.trim().is_empty() {
            continue;
        }
        let binary = section.lines().take(8).any(|l| l.starts_with("Binary files ") || l == "GIT binary patch");
        let hunks = match section.find("\n@@ ") {
            Some(at) => {
                let mut hunks = section[at + 1..].to_owned();
                if !hunks.ends_with('\n') {
                    hunks.push('\n');
                }
                hunks
            }
            None => String::new(),
        };
        out.push((binary, hunks));
    }
    out
}

/// The text of `path` at `sha`; `None` when it is binary or larger than [`MAX_FILE`].
pub(crate) fn show(root: &str, sha: &str, path: &str) -> Result<Option<String>, Error> {
    if !is_sha(sha) || path.is_empty() || path.starts_with('-') {
        return Err(Error::Invalid("not a file at a commit".into()));
    }
    let object = format!("{sha}:{path}");
    let size = run(root, &["cat-file", "-s", &object], 4096)?;
    if size.status != Some(0) {
        return Err(Error::Failed(last_line(&size.stderr)));
    }
    if size.stdout.trim().parse::<u64>().map_or(true, |n| n > MAX_FILE) {
        return Ok(None);
    }
    let blob = run(root, &["cat-file", "blob", &object], (MAX_FILE + 4096) as u32)?;
    if blob.status != Some(0) {
        return Err(Error::Failed(last_line(&blob.stderr)));
    }
    // Text only: a NUL byte means binary.
    Ok((!blob.stdout.contains('\0')).then_some(blob.stdout))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;

    fn git(dir: &std::path::Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .arg("-C").arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main"])
            .args(args)
            .output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    /// A repository with a base commit and a head commit that adds, changes, renames, deletes
    /// and adds a binary file, and a clone that has only the base.
    pub(crate) fn fixture() -> (tempdir::Dir, String, String) {
        let dir = tempdir::Dir::new();
        let origin = dir.path.join("origin");
        std::fs::create_dir_all(origin.join("src")).unwrap();
        git(&origin, &["init", "-q"]);
        std::fs::write(origin.join("src/keep.rs"), "fn a() {}\nfn b() {}\nfn c() {}\n").unwrap();
        std::fs::write(origin.join("src/old name.rs"), (0..40).map(|i| format!("line {i}\n")).collect::<String>()).unwrap();
        std::fs::write(origin.join("gone.txt"), "bye\n").unwrap();
        git(&origin, &["add", "-A"]);
        git(&origin, &["commit", "-q", "-m", "base"]);
        let base = git(&origin, &["rev-parse", "HEAD"]);
        git(&origin, &["checkout", "-q", "-b", "feature"]);
        std::fs::write(origin.join("src/keep.rs"), "fn a() {}\nfn b2() {}\nfn c() {}\n").unwrap();
        git(&origin, &["mv", "src/old name.rs", "src/new name.rs"]);
        std::fs::write(origin.join("src/new name.rs"), (0..40).map(|i| if i == 5 { "changed\n".into() } else { format!("line {i}\n") }).collect::<String>()).unwrap();
        git(&origin, &["rm", "-q", "gone.txt"]);
        std::fs::write(origin.join("added.md"), "# New\n").unwrap();
        std::fs::write(origin.join("logo.png"), [0u8, 159, 146, 150, 0, 1, 2, 3]).unwrap();
        git(&origin, &["add", "-A"]);
        git(&origin, &["commit", "-q", "-m", "head"]);
        let head = git(&origin, &["rev-parse", "HEAD"]);
        git(&origin, &["update-ref", "refs/merge-requests/7/head", &head]);
        git(&origin, &["checkout", "-q", "main"]);
        // The user's clone: the base only.
        let clone = dir.path.join("clone");
        let status = std::process::Command::new("git").args(["clone", "-q", "--no-local", "--single-branch", "-b", "main"]).arg(&origin).arg(&clone).status().unwrap();
        assert!(status.success());
        (dir, base, head)
    }

    pub(crate) mod tempdir {
        pub struct Dir {
            pub path: std::path::PathBuf,
        }
        impl Dir {
            pub fn new() -> Self {
                use std::sync::atomic::{AtomicUsize, Ordering};
                static N: AtomicUsize = AtomicUsize::new(0);
                let path = std::env::temp_dir().join(format!("bg-local-diff-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
                let _ = std::fs::remove_dir_all(&path);
                std::fs::create_dir_all(&path).unwrap();
                Self { path }
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.path);
            }
        }
    }

    #[test]
    fn missing_commits_are_fetched_then_diffed_like_gitlab() {
        let _host = MockHost::install();
        let (dir, base, head) = fixture();
        let clone = dir.path.join("clone").to_string_lossy().into_owned();

        assert!(has_commits(&clone, &[&base]));
        assert!(!has_commits(&clone, &[&head, &base]), "the head is only on the server");
        let mut fetched = false;
        for args in fetch_attempts("origin", 7, "main", &[&head, &base]) {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let mut job = Job::start(&clone, &args).unwrap();
            if job.poll().unwrap().is_ok() && has_commits(&clone, &[&head, &base]) {
                fetched = true;
                break;
            }
        }
        assert!(fetched, "by id or by the merge request's ref");

        let files = diff(&clone, &base, &head).unwrap();
        let summary: Vec<(String, String, &str)> = files.iter().map(|f| (f.old_path.clone(), f.new_path.clone(), crate::review_diff::status(f))).collect();
        assert_eq!(summary, [
            ("added.md".into(), "added.md".into(), "added"),
            ("gone.txt".into(), "gone.txt".into(), "deleted"),
            ("logo.png".into(), "logo.png".into(), "added"),
            ("src/keep.rs".into(), "src/keep.rs".into(), "modified"),
            ("src/old name.rs".into(), "src/new name.rs".into(), "renamed"),
        ]);
        let keep = &files[3];
        assert!(keep.diff.starts_with("@@ -1,3 +1,3 @@\n") && keep.diff.contains("-fn b() {}\n+fn b2() {}\n"), "{}", keep.diff);
        assert!(files[2].binary && files[2].diff.is_empty(), "{:?}", files[2]);
        assert!(files[4].diff.contains("+changed"), "the rename keeps its change");

        assert_eq!(show(&clone, &head, "src/keep.rs").unwrap().as_deref(), Some("fn a() {}\nfn b2() {}\nfn c() {}\n"));
        assert_eq!(show(&clone, &head, "logo.png").unwrap(), None, "binary");
        assert!(show(&clone, &head, "-x").is_err());
    }

    #[test]
    fn name_status_and_patches_parse_tricky_paths() {
        let files = parse_name_status("R087\0a b.rs\0c d.rs\0M\0x\0D\0y\0");
        assert_eq!(files.len(), 3);
        assert!(files[0].renamed_file && files[0].old_path == "a b.rs" && files[0].new_path == "c d.rs");
        assert!(files[2].deleted_file);
        let parts = split_patch("diff --git a/x b/x\nindex 1..2\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\ndiff --git a/y b/y\nBinary files a/y and b/y differ\n");
        assert_eq!(parts, [(false, "@@ -1 +1 @@\n-a\n+b\n".to_owned()), (true, String::new())]);
    }
}
