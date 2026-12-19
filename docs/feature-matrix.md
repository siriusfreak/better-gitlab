# Feature matrix

What the merge request and pull request plugins of the OpenIDEA registry offered in December 2026, OpenIDEA's built-in GitHub review, and JetBrains' GitLab integration in IntelliJ (the UX reference), and what Better GitLab took from them. "Inspired" means the idea, implemented anew; no code was copied from another plugin.

| Plugin | Platform | Licence | Review surface |
|---|---|---|---|
| [aritti.gitlab](https://github.com/arnaud-ritti/openidea-plugins/tree/main/plugins/gitlab) | GitLab | MIT | Web view tool window; base of Better GitLab |
| [wjqburning.codeup](https://github.com/wjqburning/openidea-codeup) | Alibaba Codeup | Apache-2.0 | Native changes tree (API 1.24), web tabs for details and comments |
| [muutot.pr-review-lens](https://github.com/muutot/openidea-pr-review-lens) | GitHub, GitCode | none (ideas only) | Read-only review comments at the end of editor lines, Markdown hover |
| [code2y6m.gitee-plugin](https://github.com/Code2Y6M/gitee-plugin) | Gitee | Apache-2.0 | Tool window, problems, gutter markers, plain diffs |
| [wildcatdownstairs.bitbucket](https://github.com/wildcatDownstairs/openidea-bitbucket) | Bitbucket | MIT | Tool window, threaded comments, no line review |
| [matheus.gitea-pr](https://github.com/mpassos11/openidea-gitea-pr) | Gitea | none (ideas only) | Web view, plain diffs |
| [fxtong.gitlab-merge-requests](https://github.com/fxtong/openidea_plugins) | GitLab (glab) | MIT | List and create only |
| OpenIDEA built-in | GitHub | — | Review mode in the editor, review diffs with threads, changes tree |
| IntelliJ GitLab | GitLab | — | Reference UX |

## Features for daily merge request review

| Feature | Where it comes from | Better GitLab |
|---|---|---|
| Merge request list with quick filters (assigned, review, mine, open, closed) and author/label/reviewer filters | IntelliJ, aritti.gitlab | Yes |
| List opens at once, then updates only what changed | — | Yes (cache + `updated_after`) |
| Details: state, author, branches, pipeline, approvals, unresolved threads, conflicts | IntelliJ, GitLab web | Yes (header chips) |
| Rendered description | GitLab web, bitbucket | Yes |
| Discussion with replies, resolve, reactions, filters (unresolved/mine, bots, system) | IntelliJ timeline, bitbucket | Yes |
| Next/previous unresolved thread | IntelliJ | Yes (Alt+↑/↓ and commands) |
| Changes tree with per-file thread counts | codeup (native tree), IntelliJ | Yes (GitLab Changes tool window and Details › Changes) |
| Review diff in the IDE's diff viewer with threads on lines | OpenIDEA built-in GitHub review, IntelliJ | Yes (comment, range, reply, resolve) |
| Pending review: comments kept until submitted | IntelliJ, GitLab web | Yes (Add to review, review bar, pending comments in diffs) |
| Review mode: threads in the editor of the checked-out branch | OpenIDEA built-in, pr-review-lens (line-end label, Markdown hover) | Yes (line-end label, hover with Open in Diff and Resolve) |
| Gutter markers on thread lines | gitee, aritti.gitlab | Yes |
| Check out the merge request branch | IntelliJ, bitbucket | Yes (row, Details, command; stash or cancel; worktrees; single-branch clones) |
| Approve / revoke, merge with squash and branch deletion | IntelliJ, gitee, gitea | Yes |
| Pipelines and jobs, retry and cancel, job logs | IntelliJ | Yes |
| Create merge request form | IntelliJ, gitee, gitea, fxtong | Yes |
| Commits with their diffs | IntelliJ | Yes |
| Status bar: the current branch's merge request | IntelliJ, aritti.gitlab | Yes |
| Self-hosted server approved once in Settings | — | Yes (`net:setting:server`) |
| Large repositories within the host's call limits | — | Yes |
| Multiple accounts | IntelliJ | Two token slots |
| Notifications inbox | gitee | No |
| Issues | gitee, IntelliJ (GitHub) | No |
| AI-agent tools (MCP) | gitee | No |
| Markdown in diff comments | — | No (the host's diff viewer shows plain text) |
