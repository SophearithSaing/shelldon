# Shelldon

Shelldon is a native Rust/GPUI app for understanding GitHub pull requests. Browse the diff, mark lines understood, ask questions about selected lines, or generate a multiple-choice quiz and semantic groups of related changes. It does not post comments, approve PRs, or merge them. The desktop build has been exercised on Linux.

## Build and run

Use a recent stable Rust toolchain with Cargo (tested with Rust 1.100.1). On Linux, use a Wayland or X11 desktop with working graphics drivers. On Debian/Ubuntu:

```sh
sudo apt install build-essential pkg-config libfontconfig-dev libfreetype-dev \
  libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev git gh
cargo run --locked
```

### Real PRs (default)

1. Put Git and GitHub CLI (`gh`) on `PATH`. Run `gh auth login --hostname github.com` if needed and make sure the account can read the repository.
2. In **Pull requests**, choose **Import PR** and enter `owner/repo#123` or `https://github.com/owner/repo/pull/123`. Open the result, then select **Files changed** to fetch and review the source. Import adds metadata to the library; it does not check out code by itself.
3. For questions, quizzes, and semantic review, install and authenticate either the [OpenCode v2 CLI](https://opencode.ai/docs/) or the [Claude Code CLI](https://code.claude.com/docs/en/overview). Put it on `PATH` and configure its model/provider outside Shelldon. The default is `opencode`; select the other CLI with `SHELLDON_AGENT=claude cargo run --locked`. GitHub authentication is separate from agent authentication.

**Check for updates** compares GitHub metadata without replacing the loaded diff. **Refresh** fetches the new source; it does not regenerate study results. After a successful refresh, understood marks carry over only for identical file diffs. Drafts and conversations keep their source anchors, and older quiz and semantic results stay readable but are marked outdated. Review progress counts marked diff rows, not how much code has been changed or how much of an agent job has run.

### Offline demo

```sh
cargo run --locked -- --demo
```

The demo uses fixtures, not GitHub, Git worktrees, or an agent CLI. Open **acme/platform #248 — Deduplicate concurrent session refreshes** for the full walkthrough. In **Files changed**, select lines to ask a question or mark them understood; try **Quiz** and **Semantic review** for sample results. In **Overview**, use **Demo: add 2 commits**, then **Refresh** to see the new fixture revision and how existing review state changes. The other sample PRs are overview-only.

## Data and sessions

- On Linux, the real PR index (`index.json`), bare Git repositories, and detached `pr-<number>` worktrees live under `$XDG_DATA_HOME/shelldon`, or `~/.local/share/shelldon`. Set `SHELLDON_HOME="$HOME/shelldon-data"` to use another directory; that override also stores the appearance preference there. Closing a tab or exiting leaves the index and worktrees on disk. Treat the managed checkouts as read-only: Shelldon refuses to move a dirty worktree to a new revision.
- On Unix, the data directory must be a real directory you own, with no group or other permissions. Shelldon creates new roots with owner-only permissions. If an existing root is too permissive, run `chmod 700` on it (for example, `chmod 700 "$HOME/shelldon-data"`) only if you own it and it is dedicated to Shelldon. Otherwise, point `SHELLDON_HOME` at a new directory rather than changing permissions on a shared one.
- Drafts, review marks, generated results, and the agent session ID live in the open PR tab, not in the index. Questions reuse one agent session per open PR tab and send the full thread being replied to. Closing the tab or app ends Shelldon's use of that session; it does not erase any history kept by the CLI or provider.
- Import and refresh contact GitHub. Asking a question supplies PR context, the relevant pinned file diff, and the conversation to the selected CLI; generating a quiz or semantic review supplies the pinned PR diff. A remote provider can receive and retain this data according to its settings and policies. Use the demo if you do not want to send review data.

## Checks

```sh
cargo check --locked --all-targets
cargo test --locked
cargo fmt --check
```

Automated tests use local fixtures, temporary Git repositories, fake agent CLIs, and headless GPUI. GitHub and agent credentials are not required for these checks.
