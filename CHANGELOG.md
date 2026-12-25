# Changelog

## 1.1.0 (2026-12-25)

- **Requires OpenIDEA 0.1.63** (plugin API 1.26): one background implementation instead of a second, blocking one for older IDEs. Better GitLab 1.0.6 stays available for 0.1.61–0.1.62.
- **Clicks never wait for background reads.** The background now starts its GitLab requests on the IDE side (`net.start`), at most four at a time, and keeps answering clicks while they run. A finished request wakes the plugin (a timer event), which shows the result and starts the next. This covers:
  - the list's update and the prefetch of Details;
  - the opened merge request's threads, merge request, approvals and pending review, read side by side;
  - the changed files;
  - expanded timelines (threads and the three event kinds side by side);
  - the current branch's merge request for the status bar and the editor's threads.

  Background work no longer waits for the user to stop clicking.
- **Open in Diff is back on the editor thread card** (up to eight actions with a ⋯ menu, API 1.26).
- A thread's diff opens scrolled to its line. Opening the same file's diff again (from Discussion, a command or the card) focuses its tab: OpenIDEA 0.1.63 reuses the tab for the same review.

## 1.0.6 (2026-12-20)

- Default shortcuts. They rank below the IDE's and your own, and you can rebind them in Settings › Keymap:
  - next / previous unresolved thread: **Ctrl+Alt+Shift+.** / **Ctrl+Alt+Shift+,** (**⌘⌥⇧.** / **⌘⌥⇧,** on macOS);
  - reply to the current thread: **Ctrl+Alt+Shift+/** (**⌘⌥⇧/**);
  - resolve it: **Ctrl+Alt+Shift+Enter** (**⌘⌥⇧↩**).
- Reply, Reply and Resolve, and Resolve also work without the card: they act on the thread the walk is at.

## 1.0.5 (2026-12-20)

- **Fix review comments in the real code.** Use **Fix comments** in Details, or **GitLab: Address Review Comments**:
  - it checks out the merge request's branch, or offers to pull it when it is behind;
  - it opens the first unresolved thread in the normal editor at its line;
  - the line follows your local edits: it is mapped from the commit the comment was made on through `git diff -U0`, and renamed files are followed;
  - the status bar shows `💬 n/m` (click it for the next thread).
- The thread card on the line now has **Reply…** (quick replies *Done.*, *Fixed in the latest push.*, *Won't fix: …*, or your text), **Reply & Resolve…**, **Resolve** and **Next Unresolved**. After an answer, the next thread opens (setting `addressNext`).
- **GitLab: Next / Previous Unresolved Thread** open the local file at the thread's line while the branch is checked out.
- **Details › Discussion** lists the threads in file and line order, with a progress line (*3 of 9 resolved*) and **Changed locally** on threads whose lines you edited since (likely fixed). Nothing is resolved automatically. `path:line` opens the local file; the diff icon opens the review diff.
- **No duplicate diff tabs.** The changed files have one place, the **GitLab Changes** tool window (the IDE's own changes tree). It opens diffs the IDE's way: a click opens a preview tab that the next file replaces, a double-click keeps it, and a file already open is focused. Its rows show `+N −M`, unresolved threads and *✓ viewed*, folders with one child are folded together, and **Mark Viewed** marks the selected file. Details › Changes is gone; Details has a **Changes (N)** button for the window. Diffs opened from Discussion or by command still open a new tab each time: the host offers no reuse for those yet ([openidea#11762](https://github.com/l0ng-ai/openidea/issues/11762)).
- The GitLab Changes window reads the changes from the local repository when it has the commits.

## 1.0.4 (2026-12-20)

- **Changes from the local repository.** With `process:git`, the changed files and the contents shown in the diff viewer come from git (`git diff base head`, `git show`), as GitLab compares them (`diff_refs`). Commits the repository lacks are fetched by a git process left running: by id, else the merge request's ref. The plugin keeps answering clicks meanwhile, and GitLab's pages are shown until the fetch is done. Nothing is fetched in full; partial clones never download blobs behind the plugin's back; binary and large files (over 4 MiB) are not read. Without git, the API is used as before.
- After the opened merge request is read, its changes are prepared from git in the background, so Changes opens at once.
- **Changes and Files are one tab**, drawn like the IDE's changes tree:
  - the IDE's file icons;
  - names coloured by status (added, modified, renamed with the old name, deleted struck through);
  - +N −M on the same row;
  - unresolved thread badges;
  - a viewed checkbox per file;
  - single-line rows with compact indentation;
  - folders with one child folded into one row;
  - tree or flat list;
  - keyboard: arrows, Enter opens the review diff, Space marks viewed.
- More colour on the merge request page: tinted status chips, a pipeline status icon, avatar initials on a colour per person, accented code blocks. All from the IDE's theme, light and dark.

## 1.0.3 (2026-12-20)

- **Navigation no longer waits for background work.** The plugin runs on one thread, so while it waited for GitLab in the background (the list's update, preparing other merge requests), every click waited too. Background reading now runs one GitLab request at a time and only while you are not clicking, typing or scrolling. A click waits for at most the one request already under way.
- **Opening a merge request** shows its title, author, branches and description at once from the list. The threads arrive first, then approvals and merge state.
- **Details › Changes** shows at once and lists the changed files page by page as they arrive. A review diff opens from the files already read, without downloading all of them a second time.
- **Expanding a merge request in the list** shows at once; its comments, then its events, fill in.
- A long list whose merge requests have long descriptions is cached again (before, it could exceed the cache entry limit and was read from GitLab on every start).
- **Timing:** every action writes one line to the IDE log (`Better GitLab timing …`): the time it waited before the plugin started it, the plugin's own time, the GitLab requests (count, time, bytes), cache hits and the time until the page showed the answer. **GitLab: Copy Timing Report** copies the last 60 actions. The report holds only kinds of actions, times, counts and sizes: no names, paths or links.

## 1.0.2 (2026-12-20)

- The Merge Requests window no longer hangs on macOS. While a request is out the page disables its toolbar and tabs (the tab strip turns into a grey block); when the plugin's call failed and no answer came, they stayed disabled for good. Now they work again after 10 s, and a late answer is still shown. A background update also spends at most 4 s preparing other merge requests, so a click waits less behind it.
- No more floods of "Script error." notifications. In the IDE's sandboxed web view WebKit hides every page error, even harmless browser notices, as "Script error." without details, and the page turned each one into a notification. Now the page catches errors where its code runs and sends each distinct one, with its message, file, line and stack, to the IDE log; one notification at most, and none for the hidden kind.
- The first frame of the page is transparent until the IDE theme arrives instead of guessing light or dark from the system setting.
- Checks: `scripts/webkit-check.mjs` runs the page in WebKit the way OpenIDEA shows it (sandboxed frame, theme after load); `scripts/check-web-compat.py` rejects browser APIs that WebKit lacks, such as `requestIdleCallback`.

## 1.0.1 (2026-12-20)

- **GitLab server** accepts a bare host such as `gitlab.example.com` and reads it as `https://gitlab.example.com`; with a port or a path prefix (`gitlab.example.com:8443`, `gitlab.example.com/gitlab`) as well. In OpenIDEA 0.1.61 the Settings field drops `:` and `/` while a URL is typed ([openidea#11648](https://github.com/l0ng-ai/openidea/issues/11648)), so the bare host is what can be typed there; pasting a full `https://` URL works too. Plain HTTP, user names, queries and fragments are still refused.
- The host the plugin talks to is the one OpenIDEA approves for the value (bare host, trailing slash, port, path prefix).

## 1.0.0 (2026-12-20)

First release of Better GitLab, based on aritti.gitlab 0.5.0 by Arnaud Ritti.

### Review in the IDE
- Review diffs in the IDE's diff viewer: the merge request's threads on their lines; comment on a line or range, reply, resolve or unresolve; comments go to the pending review or are posted at once.
- **GitLab Changes** tool window (the IDE's changes tree) and **Details › Changes**: the changed files with their unresolved thread counts; preview and open as a review diff.
- Review mode in the editor: the current branch's unresolved threads at the end of their lines, the conversation on hover with **Open in Diff** and **Resolve**.
- Commands **GitLab: Open Thread in Diff**, **GitLab: Resolve Thread**, **GitLab: Next/Previous Unresolved Thread**.

### GitLab window
- Details is a merge request page: header with state, author, branches, pipeline, approvals, unresolved threads and conflicts; **Check out** (or **Pull**), **Approve**, **Merge** with squash and branch deletion, **Open in browser**, more in ⋯.
- Overview with the rendered description, reviewers, assignees, labels and milestone; Discussion with inline replies (Ctrl/⌘+Enter), Add to review, Resolve, emoji reactions, filters and next/previous unresolved thread; a review bar to submit or discard pending comments.
- The list and Details show at once from a cache (per server and account) and update in the background; the background update prepares Details of the list's first merge requests.
- **Check Out Branch** on list rows, in Details and as a command: fetches only that branch, asks before stashing local changes, offers a worktree that already has the branch, works in single-branch clones.
- The list marks the merge request whose branch is checked out (*Checked out*).
- Double-click opens a merge request in Details, a thread at its line; thread titles hide HTML comments and Markdown markup.
- New Merge Request tab with a create form (contributed upstream by Rodrigo N Bertin).

### Large repositories and self-hosted servers
- No repository scan or GitLab request on opening or saving a file; one repository status read per click; the folder scan only on **Repository**; event requests stop after 3 s.
- A self-hosted server is approved once in Settings (`net:setting:server`); messages name the server, setting or permission to change.

### Requirements
- OpenIDEA 0.1.61 or newer (plugin API 1.24).
