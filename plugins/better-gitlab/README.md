# Better GitLab

GitLab merge request review in OpenIDEA, on gitlab.com or a self-hosted server. Review in the IDE's own diff viewer with the threads on their lines, see the current branch's open threads in the editor, and handle the rest — approvals, pipelines, merge, checkout, new merge requests — from the GitLab window. Built for large repositories and busy self-hosted servers. MIT; see `LICENSE` and `NOTICE`.

Based on [aritti.gitlab](https://github.com/arnaud-ritti/openidea-plugins/tree/main/plugins/gitlab) by Arnaud Ritti.

![Details of a merge request](../../docs/screenshots/details-discussion-dark.png)

## Requirements

- OpenIDEA 0.1.63 or newer (plugin API 1.26). Better GitLab 1.0.6 is the last version for OpenIDEA 0.1.61–0.1.62.
- A gitlab.com account, or a self-hosted GitLab served over HTTPS.
- A personal access token with the `api` and `read_user` scopes.
- A project with a git remote on that server (`https://`, `ssh://` or `git@host:`). When several remotes point there, `origin` wins.
- `git` on the `PATH` for checkout, worktrees, clone and Share Project.
- Optional: `glab` 1.x, signed in on its own, for **Follow Job Log (glab)** and **GitLab: Check Out Merge Request Source (glab)…**.

## Quick start

1. Install the plugin: Settings › Plugins › Marketplace, search for **Better GitLab**.
2. **gitlab.com:** skip to step 4.
3. **Self-hosted GitLab** (before making the token, so the token page opens on your server):
   1. Settings › Plugins › Better GitLab › **Permissions**: allow `net:setting:server`.
   2. Settings › Plugins › Better GitLab: set **GitLab server** to its host, for example `gitlab.example.com`, and click **Allow** when OpenIDEA asks to approve the host. (Server already set? Click **Approve** next to the host under **Permissions**.)

      Type the bare host: OpenIDEA 0.1.61 checks the field on every keystroke and drops `:` and `/` while you type a URL ([openidea#11648](https://github.com/l0ng-ai/openidea/issues/11648)). A server with a port or a path prefix needs the full URL: paste it, e.g. `https://gitlab.example.com:8443/gitlab`. `https://` is assumed; plain HTTP isn't supported.
4. Run **GitLab: Create Access Token** (or click **Create Access Token** in the GitLab tool window). GitLab's token page opens with the name `OpenIDEA GitLab` and the `api` and `read_user` scopes filled in.
5. Paste the token into Settings › Plugins › Better GitLab › **GitLab personal access token**.
6. Optional permissions, in Settings › Plugins › Better GitLab › **Permissions**: `events` (status bar and threads in the editor), `process:git` (checkout, worktrees, clone, changes read from the local repository) and `project.read` (jump to lines, child repositories).
7. Open the **GitLab** tool window (left). Your merge requests appear. A self-hosted server asks once whether to send your token there. Double-click a merge request to open it in **Details**.

If the window shows a message instead of merge requests, it names the setting or permission to change. See [Troubleshooting](#troubleshooting).

### Coming from aritti.gitlab

Better GitLab has its own id (`gleisdreieck.better-gitlab`), so OpenIDEA keeps its settings, token and permissions apart: enter the server, the token and the permissions once more (the Quick start above). A plugin can't read another plugin's settings or secrets, so they can't be imported. Uninstall aritti.gitlab afterwards, so the two don't both show a GitLab window and status bar item.

## How it works

- The **GitLab** window shows the list and Details at once from a cache and then updates them in the background; the background update also prepares Details of the list's first 10 merge requests and of the current branch's one. Nothing polls while the window is closed.
- The status bar item and the threads in the editor come from one lookup of the current branch's merge request. It runs after a repository change when the branch, its upstream or its commit changed, and at most every 5 minutes otherwise. Opening and saving files never triggers it. After a failure it waits a minute.
- Every network or git call runs as a task with progress, never in an editor provider; large repositories don't slow the editor down.

## Features

### Browse merge requests

The **GitLab** tool window has three tabs: **Merge Requests**, **Details** and **Projects**. Commands select the tab they need.

The **Merge Requests** tab lists the project's merge requests as `!iid title`, with author, branches and draft state; the one whose branch is checked out here says *Checked out*. Hover a row for its **Check Out Branch** button.

- **Repository** picks which GitLab repository of the workspace the tab shows. See [Several repositories in one window](#several-repositories-in-one-window).
- **Filter** cycles through the quick filters: Open, Include my changes, Need my review, Assigned to me (the default) and Closed. It can also pick an author, reviewer, label or text filter.
- Expand a merge request to load its timeline in date order: threads (author, reply count, resolved or not, `path:line`) with their replies, plus GitLab's system notes and state, label and milestone changes.
- **Hide Events** / **Show Events** toggles the system notes and changes.
- Select an item to show it in **Details**. A selected thread or reply is the one you reply to.
- Diff threads open their local source line when available. Other threads keep their GitLab links.

### Several repositories in one window

A workspace folder can hold several independent git repositories: the folder's own, plus clones in child folders.

- **Repository** in the **Merge Requests** tab lists the GitLab repositories it finds (the window's own first) and switches the tab and **Details** to the one you pick. The status line shows its `group/name`.
- Without a pick, the window's own repository is shown. When the window's repository has no remote on the GitLab server, the workspace's only GitLab repository is used; with several, the tab asks you to pick one.
- **GitLab: Open on GitLab** and **GitLab: Copy Link** use the repository containing the file, whichever one the tab shows.
- **Check Out Branch**, worktrees and **GitLab: Create Merge Request** run git in the window's own repository only. For a child repository, open its folder in its own window.
- **GitLab: Show Current Branch's Merge Request** switches back to the window's own repository.
- Child folders are found from the project index. **Repository** also lists the folders git ignores or doesn't track, where clones usually are; in a large repository that takes a few seconds and shows progress. Up to 32 child repositories are read.

### Review a merge request

**Details** shows the selected merge request. Its tabs are **Overview**, **Discussion**, **Changes**, **Files**, **Commits** and **Pipelines**; the choice is remembered when you select another merge request.

The header is the same on every tab:

- Title and `!iid`, state (Open, Draft, Merged, Closed), author, and `source → target` with a button that copies the source branch.
- Chips: the pipeline (click to open it), approvals given out of required, unresolved threads (click to jump to the first one), conflicts or the merge status.
- **Check out** (the main button) switches to the merge request's branch; when it is already checked out it reads **Pull** and fetches its latest commits. **Approve** / **Revoke approval**. **Merge**, with **▾** for **Squash commits** and **Delete source branch**; it asks before merging. **Open in browser**.
- **⋯** holds the rest: edit labels, assignees, reviewers, milestone or title, mark as draft or ready, re-request review, rebase, close or reopen, copy link, open an existing worktree, MR and diff snapshots, the activity table, refresh. In a narrow window the header stacks and the buttons that don't fit move into **⋯**.

**Overview** shows the description, rendered, with reviewers, assignees, labels and milestone, and a box to comment on the merge request.

**Discussion** shows the threads:

- **Unresolved**, **All** or **Mine**; **Hide bots** and **Hide system events**.
- Each comment shows its author, when it was written, and its text rendered. A thread on a diff line has a `path:line` link that opens the file at that line.
- **Reply…** opens a reply box under the thread. Ctrl+Enter (⌘+Enter on macOS) sends it, Esc closes it, and the text survives refreshes.
- **Add to review** next to the send button keeps the reply pending until you submit the review (on by default; your choice is remembered). Without it the comment is posted at once.
- **Resolve** / **Unresolve** on every resolvable thread. Resolved threads are collapsed; click **Show** to read them.
- Emoji buttons under the first comment of a thread add or remove your reaction.
- Alt+↓ and Alt+↑ move to the next and previous unresolved thread; so do **GitLab: Next Unresolved Thread** and **GitLab: Previous Unresolved Thread**.

When you have pending review comments, a bar at the bottom reads *Review: n pending comments* with **Submit review** and **Discard**.

Details shows at once when the merge request was opened before (also after an IDE restart) or prepared in the background, and then updates itself; "Updating…" shows next to the title meanwhile. Your own actions show at once and are confirmed by the update.

**Changes** shows the full diff, one block per file with `+added −removed`. Existing threads and pending comments sit under their lines.

- Click a line number to comment (**Add to Review** or **Comment Now**). Threads have **Reply** and **Resolve** / **Unresolve**.
- **Viewed** collapses a file until it changes again.
- Click a file name to open it locally, or to open it in the IDE's side-by-side diff viewer. An added or deleted file shows as added or deleted, with no empty side. Click the header to fold it.
- Binary and very large files have no diff here; open them on GitLab.

**Commits** lists the merge request's commits. Double-click one to see its diff, read-only, in **Changes**. Commit diffs have no comments and no viewed marks.

**Files** shows the changed files as a tree or a list (**Tree** / **List**). Double-click a file to toggle Viewed, or use **Mark All Viewed** and **Clear Viewed**. It shares the marks of **Changes** and works without page scripts.

**Pipelines** shows the newest 20 pipelines with their jobs by stage. Retry a job or pipeline, cancel a pipeline (click twice), or open it on GitLab. See [job logs](#read-only-snapshots-and-job-logs).

**Activity table** (**⋯** › **Activity Table**) lists discussions and activity with Kind, Author, When, Status and Summary columns, plus search and facets.

- **Refresh Timeline** reads new data from GitLab. Opening and filtering use cached data only.
- **Open** opens the merge request or comment page on GitLab.
- **Reply in Overview** selects the discussion and returns to the reply form. It doesn't post or clear an unsent draft.

**Local Drafts** (no longer a tab; earlier drafts stay in plugin storage) kept up to 50 unsent review comments per merge request.

- **Add Draft**, **Edit**, **Delete**, **Clear All**.
- **Submit All to Review** adds them to your pending review.
- A draft is bound to the project, merge request and head commit. After a new push it is flagged stale and never submitted. **Rebind to Current Head** fixes that.

The `commitsView` and `pipelineView` settings turn off **Commits** and **Pipelines**. `noteActions` turns off the comment actions.

### Read descriptions and comments

Descriptions, comments and diff comments render CommonMark: tables, task lists, strikethrough and code blocks.

- Raw HTML is shown as text.
- Only HTTP(S) links without embedded credentials are kept.
- Images show their alternative text and are never fetched.
- `@mentions` show as highlighted plain text, never links. A small set of `:emoji:` shortcodes is shown, outside code.
- `$math$`, `$$math$$` and ` ```math ` blocks show as labelled source, not rendered.
- Large inputs are visibly truncated.

### Review in the diff viewer

The review happens in the IDE's own diff viewer, as for a GitHub pull request:

- The **GitLab Changes** tool window (left) is the one place for the changed files of the merge request selected in the GitLab window. It is the IDE's own changes tree: file icons and status colours, `+N −M`, unresolved threads (*2 unresolved*), *✓ viewed*, folders with a single child folded together, a tree or a flat list. **Mark Viewed** marks the selected file. The **Changes (N)** button in Details opens the tool window.
- Opening files works as in the IDE's Changes view: a single click opens a preview tab that the next file replaces; a double-click (or Enter) keeps the tab; opening a file that is already open focuses its tab.
- The diff shows the merge request's threads on their lines, and your pending review comments. Comment on a line or a range, reply to a thread, resolve or unresolve it there.
- Comments and replies go to your pending review while **Add to review** is on (the choice you made last in Details); otherwise they're posted at once. **Submit review** in Details publishes them.
- A diff opened on an older commit refuses new comments and says so: open the file again.
- In **Details › Discussion**, a thread's `path:line` opens the local file at that line in the editor; the diff icon next to it opens the file's review diff instead.
- Comments in the diff viewer are plain text (the viewer doesn't render Markdown); Details › Discussion shows them rendered.

![Details › Discussion: progress, threads in file order, Changed locally](../../docs/screenshots/address-dark.png)

### Review mode in the editor

When the checked-out branch has an open merge request, its unresolved threads show at the end of their lines in open files: `💬 bob: Why is this needed? (1 reply)`. Hovering shows the whole conversation, rendered, with **Reply…**, **Reply & Resolve…**, **Resolve**, **Next Unresolved** and **Open in Diff**. A gutter marker sits on the same line. Turn it off with **Show the current branch's unresolved merge request threads in the editor**.

### Address review comments

To fix review comments in the real, editable code:

1. In Details, click **Fix comments**, or run **GitLab: Address Review Comments**. If the merge request's branch isn't checked out, it offers to check it out; if it is behind its upstream, it offers to pull.
2. The first unresolved thread opens in the normal editor at its line. Threads go in file and line order. The line follows your local edits: lines added or removed above it are counted (from `git diff` against the commit the comment was made on), and a renamed file is followed. The status bar shows where you are (`💬 3/9`); click it for the next thread.
3. Fix the code. Then, in the thread's card at the end of the line, choose **Reply…** or **Reply & Resolve…**. The quick replies are *Done.*, *Fixed in the latest push.* and *Won't fix: …*, or write your own. **Resolve** resolves without a reply. After each answer the next unresolved thread opens (setting **After replying to or resolving a thread from the editor, open the next unresolved thread**).
4. Move through the threads at any time with **Ctrl+Alt+Shift+.** / **Ctrl+Alt+Shift+,** (**⌘⌥⇧.** / **⌘⌥⇧,** on macOS), or **GitLab: Next / Previous Unresolved Thread**. **Ctrl+Alt+Shift+/** (**⌘⌥⇧/**) replies and **Ctrl+Alt+Shift+Enter** (**⌘⌥⇧↩**) resolves the thread you are at. These defaults rank below the IDE's and your own: a keystroke your keymap already uses keeps its action, and you can rebind them in Settings › Keymap.
5. **Details › Discussion** is the list of all of them. It shows progress (*3 of 9 resolved*) and the threads in file and line order. A thread whose lines you edited since the comment shows **Changed locally** (likely fixed): reply or resolve it once you've pushed. Nothing is resolved automatically.

### Work with the current branch

When the branch's upstream is on a GitLab remote, the status bar shows `!iid on <branch>` for its open merge request. Forks are skipped. Click it for a menu: **Show Merge Request** selects it in **Details**, **Open Merge Request on GitLab** opens its page, and **Open Pipeline on GitLab** appears when GitLab reported its latest pipeline.

A branch other than the default branch with no open merge request shows **GitLab: Create Merge Request** instead. After a repository change the plugin asks GitLab again only when the branch, its upstream or its commit changed; otherwise it asks again at most every 5 minutes. Opening or saving files doesn't trigger a lookup. After a failed lookup (no network, host not approved, token rejected) it waits a minute and logs the reason once.

Its unresolved threads show in the editor (see [Review mode in the editor](#review-mode-in-the-editor)); they're hidden while the local branch is behind its upstream.

### Apply a review suggestion

When a review thread has a suggestion block (` ```suggestion:-N+M `) on a line of an open file, press ⌥⏎ there and choose **GitLab: Apply suggestion**.

- It replaces the N lines above, the commented line and the M lines below with the suggestion.
- A plain ` ```suggestion ` replaces the commented line. An empty one deletes it.
- It is offered only for unresolved threads shown in the editor.
- It edits the open file only. Nothing is posted, and GitLab doesn't mark the suggestion as applied.
- Check the lines first: the plugin compares them with the cached **Changes** diff only when it has one.

### Check out a merge request

- **Check Out Branch** switches the window's repository to the merge request's branch in one step. It is in the row's context menu in **Merge Requests**, a button in **Details**, and the command **GitLab: Check Out Merge Request Branch** for the selected merge request.
  - Only that branch is fetched (no tags, no other branches), in the background with progress. A single-branch clone gets the branch added to its fetch list.
  - A new local branch tracks the remote one. An existing one is fast-forwarded, or left alone if it has diverged. Fork merge requests are fetched from `refs/merge-requests/<iid>/head` into `fork/<author>/<branch>`.
  - With uncommitted changes it asks: stash them (`git stash pop` brings them back) or cancel. Nothing is discarded.
  - If another worktree already has the branch, it offers to open that worktree instead.
- **GitLab: Open Merge Request in Worktree** fetches the selected merge request (else the current branch's) and runs `git worktree add --detach` in a sibling folder `<repository>-<branch>`. Git refuses a folder that already holds files. A notification shows the path and offers **Open Worktree**.
- **GitLab: Open Existing Merge Request Worktree** lists your local worktrees that match the merge request's head, and opens the one you pick in a new window. It creates nothing.
- **GitLab: Check Out Merge Request Source (glab)…** checks out the source branch with `glab` in a terminal. See [Commands](#commands).
- **GitLab: Rebase Merge Request** asks GitLab to rebase the selected merge request (else the current branch's) onto its target, after you confirm which one. It is the same call as **Rebase** and reports conflicts.

### Create merge requests, snippets and projects

These ask a few questions in a row instead of opening a window, except creating a merge request, which opens the **New Merge Request** tab.

- **GitLab: Create Merge Request** opens the **New Merge Request** tab: source branch (local branches, current first), target branch (project branches, default first), title (the last commit subject), description, assignee, reviewers, labels, **Squash commits**, **Delete source branch** and draft. Same branch twice disables **Create Merge Request** with *Unable to create merge request from X to Y*. Pressing it asks to confirm the summary with OK/Cancel. If GitLab refuses, a notification offers to open the new-MR page on GitLab. Set the milestone afterwards with **GitLab: Edit Merge Request**.
- **GitLab: Create Snippet** uses the focused file or its selection, or the files selected in the Project view. It asks for the title, the visibility (public needs a confirm) and more project files, one path per prompt until an empty answer. Dismissing any prompt creates nothing. The URL is copied and shown.
- **GitLab: Share Project** asks for the name and visibility. When the project has no git repository or no GitLab remote, the tool window offers it as **Share Project on GitLab…**. It creates the project in your namespace, adds it as `origin` (or `gitlab` if `origin` exists) and runs `git push -u` in a terminal. A repository without a commit is initialised and committed after a confirm that lists the files. Files that look secret (`.env*`, `*.pem`, `*.key`, `id_rsa*`, `id_ed25519*`) are refused.

### Clone a project

The **Projects** tab lists the projects you're a member of, most recently active first. Double-click one to run `git clone` in a terminal, into the **Clone directory**. When none is set, the plugin asks for a directory. A notification offers **Open Clone** once the clone has started.

### Link to code

- **GitLab: Open on GitLab** opens the file at the current commit, with the selected lines (`#L3-L5`). It is in the editor, editor tab and Project view context menus.
- **GitLab: Copy Link** copies the same link.

### Read-only snapshots and job logs

**Open MR Snapshot** and **Open Diff Snapshot** (Overview › **More…**; Changes has the diff one) open read-only editor tabs. The MR snapshot holds the title, description and branch details. The diff snapshot holds the unified text diffs. You can't save or comment in these tabs.

- **Reload Cached Snapshot** shows the cached copy again, without contacting GitLab.
- **Refresh Snapshot** re-reads GitLab. It keeps the old snapshot on failure. Retry after a transient failure, or open a new snapshot after a new push.
- **Return to Review** goes back to **Details** without clearing your draft.

**Open Job Trace Snapshot** (on a selected pipeline job) opens the job's log as it is now, read-only. It doesn't follow new output or retry on its own.

**Follow Job Log (glab)** opens a live log tab running `glab ci trace <job-id> --repo <repository-url>`. It needs an approved `glab` 1.x (`process:glab`), signed in on its own. The plugin checks the CLI version and asks you to confirm the repository and job. The tab owns output, restart and cancel. Live log tabs don't run in remote projects.

### Use two accounts

Settings › Plugins › Better GitLab has two tokens: **GitLab personal access token** and **Secondary GitLab.com personal access token**. **GitLab.com account slot** picks which one to use. Switching clears the old account's cached data. Finish or clear an unsent comment before switching; switching back lets you finish it.

### Edit GitLab CI files

In `.gitlab-ci.yml` and the other CI file names below, problems appear on open and save:

- `needs`, `dependencies`, `extends` or `!reference` naming a job that isn't in the file.
- A job `stage` that isn't in `stages` (or the default stages).
- A job listed twice in one `needs`, `dependencies` or `extends`.
- `$VAR` inside `echo '…'` / `printf '…'` script lines, which the shell doesn't expand.

Cmd+click a job name in `needs`, `dependencies`, `extends` or `!reference` to open the job. Cmd+click a `stage` value to open its entry in `stages`.

Completion offers:

- top-level keywords, and job keywords one level inside a job or `default`;
- the predefined `CI_*` variables after `$` or `${`;
- values for `when`, `stage` (from `stages`), `allow_failure` and `interruptible`;
- job names for `extends`, `needs` and `dependencies` (inline, flow or list items);
- the job, then the key, inside `!reference [`.

The popup opens on letters, not on `$`.

`include: local:` files are read (up to three levels), so their jobs and stages count.

The GitLab icon is shown on `.gitlab-ci.yml`, `.gitlab-ci.yaml`, `*.gitlab-ci.yml`, `*.gitlab-ci.yaml`, `*.gitlab-ci.*.yml` and `*.gitlab-ci.*.yaml`.

## Commands

Find them in Search Everywhere › Actions (⇧⇧) under **GitLab**. Default shortcuts (rebind in Settings › Keymap): next / previous unresolved thread **Ctrl+Alt+Shift+.** / **Ctrl+Alt+Shift+,** (**⌘⌥⇧.** / **⌘⌥⇧,**), reply **Ctrl+Alt+Shift+/** (**⌘⌥⇧/**), resolve **Ctrl+Alt+Shift+Enter** (**⌘⌥⇧↩**).

**Edit Merge Request**, **Re-request Review…**, **Check Out Merge Request Branch**, **Open Existing Merge Request Worktree** and **Check Out Merge Request Source (glab)…** stay disabled until you select a merge request. **Open Cloned or Worktree Folder** stays disabled until a clone or worktree is offered.

| Command | What it does | Menus |
|---|---|---|
| **GitLab: Open on GitLab** | Opens the file at the current commit, with the selected lines (`#L3-L5`). In the Project view, the first selected file or folder. | Editor, editor tab and Project view context |
| **GitLab: Copy Link** | Copies the same link; in the Project view, the selected file or folder's link. | Editor and Project view context |
| **GitLab: Edit Merge Request** | Picks labels, assignees, reviewers, milestone and title from the project's lists. | Details button **Edit Labels, People, Milestone…** |
| **GitLab: Create Snippet** | Creates a snippet from the selection, the file or the selected files. | Editor, editor tab and Project view context |
| **GitLab: Create Merge Request** | Opens the **New Merge Request** tab (branches, title, description, assignee, reviewers, labels, squash, branch deletion, draft), then creates the merge request. | Tools |
| **GitLab: Share Project** | Creates a GitLab project and pushes this repository to it. Needs a commit, a checked-out branch and no GitLab remote yet. | Tool window button, when there is no GitLab remote |
| **GitLab: Show Current Branch's Merge Request** | Selects the current branch's merge request (also in the status bar item's menu). | — |
| **GitLab: Address Review Comments** | Checks out (or pulls) the merge request's branch and opens its first unresolved thread in the editor. | Details button **Fix comments** |
| **GitLab: Next Unresolved Thread** / **GitLab: Previous Unresolved Thread** | With the merge request's branch checked out, opens the next or previous unresolved thread's line in the local file. Otherwise, moves to it in **Discussion**. | Status bar `💬 n/m`, editor card **Next Unresolved**; Alt+↓ / Alt+↑ in **Discussion** |
| **GitLab: Open Thread in Diff** | Opens a thread of the current branch's (or the selected) merge request in its review diff, scrolled to the thread. Opening it again focuses the same tab. | Editor hover card **Open in Diff** |
| **GitLab: Resolve Thread** | Resolves a thread of the current branch's merge request. | Editor hover card **Resolve** |
| **GitLab: Reply to Thread** / **Reply and Resolve Thread** | Quick reply (*Done.*, *Fixed in the latest push.*, *Won't fix: …*) or your own text, then the next thread. | Editor hover card **Reply…** / **Reply & Resolve…** |
| **GitLab: Check Out Merge Request Branch** | Fetches only the selected merge request's branch and switches to it; asks to stash local changes; offers a worktree that already has the branch. | Merge Requests row context menu **Check Out Branch**, Details button **Check Out Branch** |
| **GitLab: Open Merge Request in Worktree** | Adds a detached worktree for the merge request in a sibling folder. | — |
| **GitLab: Open Existing Merge Request Worktree** | Opens a local worktree that matches the merge request's head, in a new window. Creates nothing. | Details › **More…** |
| **GitLab: Open Cloned or Worktree Folder** | Opens the folder from the last clone or new worktree in a new window. The **Open Clone** / **Open Worktree** notification buttons run it. | — |
| **GitLab: Rebase Merge Request** | Asks GitLab to rebase the merge request onto its target, after you confirm; reports conflicts. | — |
| **GitLab: Create Access Token** | Opens GitLab's token page with name and scopes filled in. | Tool window button |
| **GitLab: Re-request Review…** | Picks an assigned reviewer, confirms, and asks GitLab for a new review. Cancelling sends nothing. | Details › **More…** |
| **GitLab: Check Out Merge Request Source (glab)…** | Checks out the merge request's source branch with `glab` in a terminal. | — |

**GitLab: Check Out Merge Request Source (glab)…** in detail: it needs a clean working tree and saved editors. It asks you to confirm the merge request, source branch and new local branch. Then it opens a terminal running `glab mr checkout <iid> --repo https://gitlab.com/<target> --branch review/mr-<iid>-<head-prefix>` (any glab 1.x; no `--force`). It may update branch tracking and configuration, and prompt about conflicts. This is a source-branch checkout, not an exact-head snapshot. Stop cancels the process, but fetched refs and configuration may remain.

Editor quick fix (⌥⏎): **GitLab: Apply suggestion**.

## Settings

Settings › Plugins › Better GitLab.

| Setting | Key | Default | What it changes |
|---|---|---|---|
| GitLab personal access token | `token` (secret) | — | The token for gitlab.com or your server (`api`, `read_user`). |
| Secondary GitLab.com personal access token | `secondary-token` (secret) | — | Optional second account. |
| GitLab.com account slot | `accountSlot` | `primary` | Which token to use: `primary` or `secondary`. |
| GitLab server | `server` | empty (`https://gitlab.com`) | Host (`gitlab.example.com`) or HTTPS URL of a self-hosted GitLab. Its host is approved through `net:setting:server`. |
| Show the current branch's unresolved merge request threads in the editor | `editorReview` | `true` | Threads as gutter markers and problems. |
| After replying to or resolving a thread from the editor, open the next unresolved thread | `addressNext` | `true` | The walk through review comments moves on by itself. |
| Edit and delete your own comments and react with emoji in the merge request details | `noteActions` | `true` | Comment actions in **Details**. |
| Show the commits of the selected merge request and each commit's changes | `commitsView` | `true` | The **Commits** section. |
| Show the pipelines and jobs of the selected merge request, with retry and cancel | `pipelineView` | `true` | The **Pipelines** section. |
| Clone and share using SSH | `cloneUsingSsh` | `false` | SSH URL instead of HTTPS. |
| Clone directory | `cloneDirectory` | empty | Where clones go. Empty: next to the current project, or ask. |
| Report needs, dependencies and extends that name a job missing from .gitlab-ci.yml | `ciJobReferences` | `true` | Also covers `!reference`. |
| Report a job stage that is not in stages | `ciStages` | `true` | |
| Report a job listed twice in needs, dependencies or extends | `ciDuplicateJobUsage` | `true` | |
| Report $VARIABLE inside single quotes in script lines | `ciSingleQuotedVariables` | `true` | |

## Permissions

Optional permissions are off until you allow them in Settings › Plugins › Better GitLab.

| Permission | Used for | Without it |
|---|---|---|
| `clipboard` | **Copy Link**, the snippet URL | The link is shown in a notification that says the permission is off. |
| `project.read` | Jumping to a thread's line, threads in the editor, finding the repositories in child folders | A thread's double-click opens its GitLab page. **Repository** offers only the window's own repository. |
| `events` | Status bar item and threads in the editor | Neither is shown. |
| `process:git` | **Check Out Branch**, worktrees, clone, **Share Project**, Viewed tracking, reading the remotes of child repositories, changed files and file contents from the local repository (missing commits are fetched in the background) | Those actions fail with a message to allow git. Viewed compares with the head commit. Child repositories aren't found. Changes come from GitLab's diff API. |
| `process:glab` | **Follow Job Log (glab)**, **Check Out Merge Request Source (glab)…** | Those actions fail. |
| `net:setting:server` | The self-hosted server set in **GitLab server**, approved once in Settings. Works everywhere: the GitLab window, the status bar and commands. | Only gitlab.com works, unless `net:ask` is allowed. |
| `net:ask` | The same server, approved in a dialog the first time a command reaches it. Fallback for when `net:setting:server` is off. | Only gitlab.com works, unless `net:setting:server` is allowed. The GitLab window and the status bar can't show this dialog. |

The token is added to requests by the IDE; the plugin never reads it ([how tokens work](../../README.md#tokens-and-secrets)).

## Troubleshooting

| Problem | What to do |
|---|---|
| "No GitLab access token yet…" | Self-hosted GitLab: set **GitLab server** first, so the token page opens on your server. Then run **GitLab: Create Access Token** and paste the token in Settings › Plugins › Better GitLab. |
| "The remote origin is on …, but the GitLab server setting is …" | The repository's remote is on another host than **GitLab server**. If that host is your GitLab, set **GitLab server** to its HTTPS URL. |
| "GitLab rejected the access token." (401) | The token is wrong, expired or missing `api` / `read_user`. Make a new one. Check **GitLab.com account slot** points at the token you set. |
| "The repository has no remote on the configured GitLab server…" | Click **Share Project on GitLab…** to publish it, add a remote on your GitLab server, or set **GitLab server** to match your remote. Plain-HTTP servers aren't supported. |
| A self-hosted server isn't used | The value must be a host or an HTTPS URL; anything else is reported as an error, and nothing falls back to gitlab.com. |
| "GitLab server must be a host such as gitlab.example.com or an HTTPS URL…" | Set **GitLab server** to the host (or HTTPS URL) of a self-hosted server, or clear it to use gitlab.com. Plain HTTP, user names, queries and fragments are refused. |
| Typing a URL in **GitLab server** loses `:` and `/` | An OpenIDEA 0.1.61 issue ([#11648](https://github.com/l0ng-ai/openidea/issues/11648)). Type the bare host, or paste the full URL. |
| "OpenIDEA has not allowed the GitLab plugin to connect to … yet" or "permission denied: net:… is not granted" | In Settings › Plugins › Better GitLab, under **Permissions**, allow `net:setting:server` and click **Approve** next to your server's host. |
| "Token not sent to … yet" | Open the GitLab window or run a GitLab command, and confirm sending the token to your server. |
| "Checking out a branch needs the process:git permission. Allow it in Settings › Plugins › Better GitLab." (or "Adding a worktree needs…") | Allow `process:git`. |
| "… needs GitLab CLI glab 1.x (found …)" | Install glab 1.x, sign in with `glab auth login`, and allow `process:glab`. |
| "The commit list is off" / "The pipeline view is off" | Turn on `commitsView` / `pipelineView` in Settings › Plugins › Better GitLab. |
| "Select a merge request in the GitLab window." | Select one in the **Merge Requests** tab first. |
| "This workspace has several GitLab repositories…" | Click **Repository** in the **Merge Requests** tab and pick one. |
| "The selected merge request belongs to another workspace repository…" | Open that repository's folder in its own window to check out, add worktrees or create merge requests. |
| "Finish or clear … unsent comment before switching…" | Post or clear the comment in the original project or account first. |
| "The IDE shows pickers only for commands." | Run **GitLab: Edit Merge Request** from Search Everywhere. |
| Clicking a diff line does nothing in **Changes** | The desktop IDE blocks scripts in plugin pages. Comment from **Overview** or on GitLab. Use **Files** for Viewed. |
| "Snapshot … budget exhausted; retry explicitly." | Wait a moment, then **Refresh Snapshot** again. |
| Lists look incomplete | The merge request list shows the 100 newest for the filter; other long lists stop after 10 pages or 35 s. Use **Filter** to narrow them. |
| The IDE feels slow with the plugin in a large repository | Update to this version: it no longer reads the repository on every file open. If it still lags, turn off **Show the current branch's unresolved merge request threads in the editor**, or turn off the `events` permission (no status bar item then). |
| A child clone that git ignores isn't offered | Click **Repository**: it lists the ignored and untracked folders, which the panel doesn't do on its own. |

More: [repository troubleshooting](../../README.md#troubleshooting).

## Limitations

- One server at a time (gitlab.com or one HTTPS self-hosted instance), with two account slots. No OAuth login and no account manager.
- The merge request list shows the 100 newest per filter. Other lists stop at 10 pages: 1,000 threads per merge request, 1,000 projects, 1,000 diff files.
- No commenting from the editor gutter. Per-commit diffs are read-only.
- Line comments, replies, resolving and Viewed in **Changes** need scripts, which the desktop IDE currently blocks in plugin pages. Comment from **Overview** or on GitLab instead. Viewed also works in **Files**.
- Threads in the editor don't move with unsaved edits.
- No `@mention` completion or attachments in notes. GitLab custom emoji, math and server-side markup extensions are not rendered.
- The snippet and share prompts have no user, label or milestone pickers, no file chooser and no file tree. Extra snippet files are typed as paths. The **New Merge Request** tab has no milestone picker.
- Branch names, refs and paths must use `[A-Za-z0-9._/@+-]`. Project paths over 64 characters can't be cloned.
- Pipelines have no live log in the plugin (use glab) and no manual job play.
- CI files: only the four checks listed. No schema validation. Remote, project, template and component includes are not followed. Keyword lists date from November 2026 and may miss newer names.
- No usage statistics.

## Technical details

<details>
<summary>Limits, caching and safety checks</summary>

### Connection

- REST API under `https://gitlab.com/api/v4` (or `<server>/api/v4`). `https://gitlab.com/api/graphql` is used for Mark as Draft / Mark as Ready.
- The IDE puts the token in the `Authorization` header; the plugin only gets secret placeholders.
- A self-hosted server uses `net:setting:server`: OpenIDEA derives the host from **GitLab server** and asks you to approve it when you apply the value; changing the value needs a new approval, and clearing it drops the approval. `net:ask` remains as a fallback for commands. Both are revocable under Settings › Plugins.
- Background requests use `net.start` (plugin API 1.26, OpenIDEA 0.1.63); review diffs and the GitLab Changes tool window need API 1.24.
- Lists are read page by page: merge requests 50 per page, projects 100 per page, up to 10 pages each. All the lists of one command or refresh share a 35 s budget; lists after it are partial or empty.
- Background lookups (the current branch's merge request) share 3 s for all their requests, because the IDE stops an event handler after 5 s.

### Background requests

GitLab is read in the background without holding up the plugin. The requests are started on the IDE's side (`net.start`, API 1.26), at most four at a time, and the plugin keeps answering clicks while they run. A finished request wakes the plugin, which shows the result and starts the next one. This covers the list's update, the opened merge request's details and threads, the changed files, an expanded timeline, the Details of the list's first merge requests, and the current branch's merge request. A failed request is logged and the background pauses for 15 s.

### Large repositories

- The repository status (a full working-tree scan in Git) is read once and reused until a repository change, a command, **Refresh**, or 10 s, instead of on every view render and editor event.
- Child repositories found by **Repository** are kept until **Refresh** or the next **Repository**; a repository change re-reads their remotes and branches, without listing the folders again.
- The folder listing uses `git ls-files --others --directory`, which doesn't refresh or lock the index, so it doesn't cause a repository change event of its own.

### Input checks

Values that go into a URL or a git command (branch and ref names, remote names, usernames, commit SHAs, repository paths, clone URLs) are checked first and refused when they fail. A branch or path outside `[A-Za-z0-9._/@+-]` can't be pushed or cloned through the plugin. Clones outlast the 60 s call limit and may ask for credentials, so they run in a terminal.

### Ownership and caching

- MR caches belong to the exact repository root, GitLab project path and selected remote. A changed or unavailable owner clears list, details, thread, diff, commit, job, pipeline and branch caches. Equal MR IDs in different projects or worktrees can't reuse an old cache.
- A non-empty unsent comment blocks selecting in another scope, rather than exposing or discarding it.
- Refreshing the review pane also invalidates the list cache. MR data is never broadcast in invalidation messages.
- Switching account slots expires account identity, project lists, selected-MR ownership and snapshot caches, so an old account's controls can't act as the new one.
- Viewed marks are compared with the last merge request commit touching the file, read from local git history. Without `process:git` or the commits locally, the head commit is used.
- Local drafts are stored in plugin storage (up to 50 per merge request, 8 KiB each), bound to project, MR and head commit.

### Suggestions

**Apply suggestion** isn't offered when the cached **Changes** diff shows different text on any line of the replaced range that appears in that diff. Lines outside the diff aren't checked. Without a cached diff it doesn't check at all.

### Markdown

Rendering is bounded CommonMark with shared native tokens. Link clicks must belong to the selected MR snapshot before opening externally.

### Timeline

Built from cached discussions and optional activity data, with selected bounded plain-text body facts. **Refresh Timeline** commits only after rechecking the merge request owner and head. Display is capped at 500 rows and 384 KiB with 4 KiB bodies. An untruncated snapshot is still labelled bounded/historical.

### Snapshots

- Each snapshot is bound to the current GitLab project, root and remote, the selected MR and its full head commit. A fresh owner/head check after loading blocks publishing when those change. Refresh refuses to rebind an old tab to a changed head.
- Snapshot content never grants write or review authority: save and unknown actions are rejected as read-only.
- Content opens are tied to the packaged-view frame that started them, so two windows with the same local request ID can't resolve each other's replies. Frame routing is UI correlation, not an authentication boundary.
- Capped at 384 KiB of UTF-8 text with a visible truncation marker. NUL and control characters are replaced; Unicode boundaries are kept.
- At most four snapshots per plugin instance; the oldest is evicted, and its callbacks report expiration. Reopen from the current MR view.
- API pagination, server limits and binary files can omit diff content, so a diff snapshot doesn't claim to be complete. Refresh is subject to the host's content-action timeout and the request budget.
- Job trace snapshots (API 1.4) use the REST trace route, never a process or browser. MR, pipeline and job membership and owner/head guards are rechecked before fetching. Up to 1 MiB of response is accepted (host transfer cap 8 MiB) and shown within the 384 KiB cap. HTTP reads share the request budget, with a timeout up to 20 s. No polling or retry.
- **Follow Job Log (glab)** verifies MR, pipeline and job membership before opening the tab. glab uses its own credentials and configuration; the plugin doesn't export its token.

### Existing worktrees

- The merge request must be selected in the current project's list. Selection is bound to the GitLab project path, repository root and remote. The project root must equal the repository root; nested project folders are rejected.
- Fresh GitLab reads verify the target project and current head.
- Only `git worktree list --porcelain -z` runs: no fetch, checkout, clone or worktree creation.
- A branch checkout must match the merge request's local branch (including `fork/<author>/` ownership). A detached checkout must have the exact full head commit.
- Locked, prunable, ambiguous and malformed records are excluded or rejected. Lists are bounded to 1 MiB and 256 records.
- Dismissing the picker or cancelling opens nothing. Selection, project, remote, head and worktree registration are rechecked before requesting a new window; the host runs its normal trust flow.
- Worktree paths must be on the UI machine, as `open_project` requires. No local-to-remote path mapping is inferred.

### Re-request Review

Rechecks the current repository, MR, head and reviewer membership before using GitLab's re-review mutation.

### CI files

The reader is a line scanner, not a YAML parser: unusual shapes are skipped. Checks stay quiet when the file has a remote, project, template or component include, a glob, or a local include that can't be read. They also stay quiet for `needs` entries with `project:` or `pipeline:`, and for names built from variables. Keyword and variable lists are typed from the GitLab docs as of November 2026.

</details>

## Development

```sh
cd plugins/better-gitlab
cargo test
openidea-plugin build          # cargo build --release --target wasm32-wasip2, then check
python3 ../../scripts/sync-plugin-ui.py   # after changing crates/ui-kit/web or src/ui_*.json
```
