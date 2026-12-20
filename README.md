# Better GitLab

GitLab merge request review for [OpenIDEA](https://github.com/l0ng-ai/openidea): review in the IDE's own diff viewer with the threads on their lines, see the current branch's open threads in the editor, and handle approvals, pipelines, merge, checkout and new merge requests from the GitLab window. Works with gitlab.com and self-hosted servers, and stays fast in large repositories.

![The merge request page](docs/screenshots/details-discussion-dark.png)

- **Install:** Settings › Plugins › Marketplace › **Better GitLab** (OpenIDEA 0.1.61 or newer), or download the `.oiplugin` from [Releases](https://github.com/siriusfreak/better-gitlab/releases) and use *Install Plugin from Package File…*.
- **Documentation:** [plugins/better-gitlab/README.md](plugins/better-gitlab/README.md) — quick start, features, commands, settings, permissions, troubleshooting.
- **What it offers compared with other plugins:** [docs/feature-matrix.md](docs/feature-matrix.md).
- **Changes:** [CHANGELOG.md](CHANGELOG.md).

## Coming from aritti.gitlab

Better GitLab has its own id, `gleisdreieck.better-gitlab`. OpenIDEA keeps each plugin's settings, token and permissions separate and doesn't let one plugin read another's, so enter the GitLab server, the token and the permissions once more, then uninstall aritti.gitlab.

## Credits

Based on [aritti.gitlab](https://github.com/arnaud-ritti/openidea-plugins/tree/main/plugins/gitlab) by Arnaud Ritti (MIT) and its shared ui-kit; the New Merge Request form was contributed there by Rodrigo N Bertin. Third-party material is listed in [NOTICE](NOTICE). Licence: MIT ([LICENSE](LICENSE)).

## Building

```sh
cd plugins/better-gitlab
cargo test
cargo build --release --target wasm32-wasip2 && cp target/wasm32-wasip2/release/better_gitlab.wasm dist/plugin.wasm
openidea-plugin check
```

`scripts/sync-plugin-ui.py` regenerates `web/resources` and `src/ui_config.json` from `crates/ui-kit` and the plugin's `src/ui_*.json`.

If the GitLab window feels slow, run **GitLab: Copy Timing Report** and paste the report into an issue. It lists, for the last actions, how long each waited for the plugin, how long the plugin and GitLab took, and how long until the page showed the result. It contains no names, paths or links.

Checks of the web page: `python3 scripts/check-web-compat.py` (no browser APIs that WebKit lacks; the IDE uses WebKit on macOS and Linux) and `PLAYWRIGHT=<path to node_modules/playwright> node scripts/webkit-check.mjs` (the page in WebKit, set up the way OpenIDEA shows it).
