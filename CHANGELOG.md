# Changelog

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
