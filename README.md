# Shelldon

Shelldon is a native Rust/GPUI app for understanding GitHub pull requests. Browse the diff, mark lines understood, ask questions about selected lines, or generate a multiple-choice quiz and semantic groups of related changes. It does not post comments, approve PRs, or merge them. The desktop build has been exercised on Linux.

## Local Linux release

For runtime requirements, checksum verification, and installation, see `docs/releases/0.1.0.md` in the source tree, `/usr/share/doc/shelldon/RELEASE-NOTES.md` after installing the `.deb`, or `RELEASE-NOTES.md` in the extracted tarball. The local builds target Linux x86_64; the desktop demo was tested on Zorin OS 18.2 (Ubuntu 24.04 base).

To match the prepared artifacts' runtime baseline, build on amd64 Ubuntu 24.04 or Zorin OS 18.2. Newer build environments may require a newer glibc on the target. Install the build dependencies below plus `binutils`, `dpkg-dev`, and `perl`, then run `./packaging/linux/build.sh` from the repository root. It writes these files to `target/dist/`:

- `shelldon_0.1.0_amd64.deb` — install with `sudo apt install ./target/dist/shelldon_0.1.0_amd64.deb`, then open **Shelldon** from the app menu or run `shelldon` in a terminal. Only the `.deb` installs the desktop launcher and icon. The installed README is at `/usr/share/doc/shelldon/README.md`.
- `shelldon-0.1.0-linux-x86_64.tar.gz` — contains the executable, README, release notes, and license notices. Extract it and run `./shelldon` from the extracted directory. It uses host libraries.
- `SHA256SUMS` and `RELEASE-NOTES.md` — verify the packages with `(cd target/dist && sha256sum -c SHA256SUMS)`.

Run `shelldon --version` to check the installed version or `shelldon --demo` to try the offline fixtures. For the tarball, use `./shelldon` in both commands.

## Local Windows source release

For Windows 11 x64 build, install, and demo instructions, see `docs/releases/0.1.0-windows.md` in the source tree. This workflow has not been verified on Windows.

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
3. For questions, quizzes, and semantic review, install either the [OpenCode v2 CLI](https://opencode.ai/docs/) (tested with 2.6.7) or the [Claude Code CLI](https://code.claude.com/docs/en/overview) (requires restricted mode, available in 2.1.248 or newer). Put it on `PATH` and use a model that supports tool calling. The default is `opencode`; see the separate OpenCode credential setup below. To use Claude Code, authenticate it normally and run `SHELLDON_AGENT=claude cargo run --locked`. GitHub authentication is separate from agent authentication.

**Check for updates** compares GitHub metadata without replacing the loaded diff. **Refresh** fetches the new source; it does not regenerate study results. After a successful refresh, understood marks carry over only for identical file diffs. Drafts and conversations keep their source anchors, and older quiz and semantic results stay readable but are marked outdated. Review progress counts marked diff rows, not how much code has been changed or how much of an agent job has run.

#### OpenCode credentials

Set your direct model provider's [supported credential environment variables](https://opencode.ai/docs/cli/providers/#environment) when launching Shelldon, or sign in separately for a saved login. OpenCode stores saved keys and OAuth accounts in SQLite. Shelldon does not copy your normal OpenCode database or legacy credentials.

To save a login, name a direct model provider explicitly (for example, `openai`) and use the absolute path to the same private data directory Shelldon uses (see **Data and sessions**):

```sh
root=/absolute/path/to/shelldon-data
(
  cd "$root" || exit
  unset OPENCODE_CONFIG OPENCODE_CONFIG_CONTENT OPENCODE_FLAGS
  export OPENCODE_DB="$root/opencode-review.db"
  export OPENCODE_CONFIG_DIR="$root/opencode-runtime-config"
  export XDG_DATA_HOME="$root/opencode-runtime-data"
  export XDG_STATE_HOME="$root/opencode-runtime-state"
  export XDG_CACHE_HOME="$root/opencode-runtime-cache"
  export OPENCODE_CONFIG_PROJECT_DISABLE=1 OPENCODE_DISABLE_CLAUDE_CODE=1
  opencode --standalone auth login openai
)
```

Do not connect an OpenCode Console workspace, a well-known configuration URL, or any other integration in this profile. Console and administrator-managed policies outrank Shelldon's inline rules, and config-bearing integrations can add MCP servers. Shelldon cannot override those policies or guarantee tool isolation on such setups. Use a clean Shelldon profile with only direct model providers.

### Offline demo

```sh
cargo run --locked -- --demo
```

The demo uses fixtures, not GitHub, Git worktrees, or an agent CLI. Open **acme/platform #248 — Deduplicate concurrent session refreshes** for the full walkthrough. In **Files changed**, select lines to ask a question or mark them understood; try **Quiz** and **Semantic review** for sample results. In **Overview**, use **Demo: add 2 commits**, then **Refresh** to see the new fixture revision and how existing review state changes. The other sample PRs are overview-only.

## Data and sessions

- On Linux, the real PR index (`index.json`), bare Git repositories, and detached `pr-<number>` worktrees live under `$XDG_DATA_HOME/shelldon`, or `~/.local/share/shelldon`. Set `SHELLDON_HOME="$HOME/shelldon-data"` to use another directory; that override also stores the appearance preference there. Closing a tab or exiting leaves the index and worktrees on disk. Treat the managed checkouts as read-only: Shelldon refuses to move a dirty worktree to a new revision.
- On Unix, the data directory must be a real directory you own, with no group or other permissions. Shelldon creates new roots with owner-only permissions. If an existing root is too permissive, run `chmod 700` on it (for example, `chmod 700 "$HOME/shelldon-data"`) only if you own it and it is dedicated to Shelldon. Otherwise, point `SHELLDON_HOME` at a new directory rather than changing permissions on a shared one.
- Drafts, review marks, generated results, and the agent session ID live in the open PR tab, not in the index. Questions reuse one agent session per open PR tab and send the full thread being replied to. Closing the tab or app ends Shelldon's use of that session; it does not erase any history kept by the CLI or provider.
- OpenCode stores Shelldon sessions and integrations in `opencode-review.db` inside Shelldon's private data directory, overriding any inherited `OPENCODE_DB`. Shelldon sets `automations: false`, exposes no scheduling tools, and keeps normal OpenCode schedules out of its separate database. Do not use this profile to set up automations.
- Import and refresh contact GitHub. Asking a question supplies PR context, the selected pinned file diff, and the conversation to the selected CLI; generating a quiz or semantic review supplies the pinned PR diff. For each of these jobs, the agent can also list, read, and search tracked files at the pinned PR head, including **unchanged files**. This local access does not fetch new data, follow symlinks or submodules, or read untracked working files. Quiz and semantic source links still point to diff rows.
- A remote model provider can receive and retain the prompts, diffs, and any repository content retrieved by the tools, including sensitive material that's tracked but not in the diff. The CLI may keep its own history. Only use an agent and provider you trust with the repository, or use the offline demo to avoid sending review data.
- The CLIs run outside the PR checkout. In supported setups, they receive only Shelldon's repository MCP server, with no shell, edit, web, or general filesystem tools. OpenCode uses a separate runtime config and imports only model and provider preferences from the standard global `opencode.json`/`opencode.jsonc`. Both legacy `provider` and native `providers` are supported; OpenCode V2 gives valid native settings precedence within one file. If both files define the same provider (including aliases) and either definition uses legacy `provider`, Shelldon refuses to run rather than risk choosing the wrong endpoint or credentials. Consolidate that provider in one file or use native `providers` in both. Project config, user MCP servers, and user plugins are not loaded. Use absolute paths or environment variables for imported provider settings, not relative file references. Claude Code runs in restricted mode; user/project customizations, connectors, and artifact publishing are disabled, and model settings from the normal Claude Code configuration may not carry over. Claude Code may still expose its built-in `EndConversation` safeguard, which cannot read or modify data. Administrator-managed CLI settings can take precedence over app settings; verify that any managed policy permits this restricted setup.

## Checks

```sh
cargo check --locked --all-targets
cargo test --locked
cargo fmt --check
```

Automated tests use local fixtures, temporary Git repositories, fake agent CLIs, and headless GPUI. GitHub and agent credentials are not required for these checks.
