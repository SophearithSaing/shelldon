use crate::model::{Commit, DiffFile, FileStat, Hunk, Line, Pr, PrKey, Snapshot};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::borrow::Cow;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use std::{env, str};

pub mod explore;

pub fn data_dir() -> PathBuf {
    if let Some(path) = env::var_os("SHELLDON_HOME").filter(|path| !path.is_empty()) {
        return PathBuf::from(path);
    }
    let home = env::home_dir();
    let local = if cfg!(windows) {
        env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| home.map(|path| path.join("AppData/Local")))
    } else if cfg!(target_os = "macos") {
        home.map(|path| path.join("Library/Application Support"))
    } else {
        env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| home.map(|path| path.join(".local/share")))
    };
    local.map_or_else(|| PathBuf::from(".shelldon"), |path| path.join("shelldon"))
}

/// Create the app data root before storing any local data, including an
/// appearance preference stored under `SHELLDON_HOME`.
pub fn ensure_data_dir() -> Result<()> {
    ensure_data_dir_at(&data_dir()).map(drop)
}

fn ensure_data_dir_at(root: &Path) -> Result<PathBuf> {
    // Remove trailing `/` and `/.` so symlink_metadata checks the final entry.
    let root: PathBuf = root.components().collect();
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    if entry(&root)?.is_none() {
        if let Some(parent) = root.parent().filter(|path| !path.as_os_str().is_empty()) {
            fs::create_dir_all(parent)
                .with_context(|| format!("Cannot create {}", parent.display()))?;
        }
        match builder.create(&root) {
            Ok(()) => {}
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {}
            Err(err) => {
                return Err(err).with_context(|| format!("Cannot create {}", root.display()));
            }
        }
    }
    private_data_dir(&root)
}

fn private_data_dir(root: &Path) -> Result<PathBuf> {
    let info = entry(root)?
        .filter(|info| info.is_dir())
        .with_context(|| format!("Not a real Shelldon data directory: {}", root.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid takes no arguments and has no memory side effects.
        let uid = unsafe { libc::geteuid() };
        ensure!(
            info.uid() == uid && info.mode() & 0o077 == 0,
            "Shelldon data directory must be owned by you and accessible only to you: {}. \
             Use a new SHELLDON_HOME or make the existing directory private if it is dedicated to Shelldon.",
            root.display()
        );
    }
    #[cfg(not(unix))]
    let _ = info;
    root.canonicalize()
        .with_context(|| format!("Cannot resolve {}", root.display()))
}

pub fn load_index() -> Result<Vec<Pr>> {
    load_index_at(&data_dir())
}

pub fn save_index(prs: &[Pr]) -> Result<()> {
    save_index_at(&data_dir(), prs)
}

fn load_index_at(root: &Path) -> Result<Vec<Pr>> {
    let root = ensure_data_dir_at(root)?;
    let path = root.join("index.json");
    match File::open(&path) {
        Ok(file) => serde_json::from_reader(std::io::BufReader::new(file))
            .with_context(|| format!("Invalid index at {}", path.display())),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(err).with_context(|| format!("Cannot open {}", path.display())),
    }
}

fn save_index_at(root: &Path, prs: &[Pr]) -> Result<()> {
    let root = ensure_data_dir_at(root)?;
    let temp = Scratch::new(&root)?;
    let path = temp.0.join("index.json");
    let mut file = File::create(&path)?;
    serde_json::to_writer_pretty(&mut file, prs)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    drop(file);
    let index = root.join("index.json");
    fs::rename(path, &index).with_context(|| format!("Cannot replace {}", index.display()))
}

// A private staging directory on the same filesystem as the destination.
struct Scratch(PathBuf);

impl Scratch {
    fn new(parent: &Path) -> Result<Self> {
        Self::with_prefix(parent, ".shelldon")
    }

    fn with_prefix(parent: &Path, prefix: &str) -> Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let path = parent.join(format!(
                "{prefix}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
                Err(err) => {
                    return Err(err).with_context(|| format!("Cannot create {}", path.display()));
                }
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn repo_parts(repo: &str) -> Result<(&str, &str)> {
    let (owner, name) = repo.split_once('/').context("Expected owner/repo")?;
    ensure!(
        !owner.is_empty()
            && owner.len() <= 39
            && !owner.starts_with('-')
            && !owner.ends_with('-')
            && owner
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            && !name.is_empty()
            && name.len() <= 100
            && !name.ends_with('.')
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')),
        "Invalid GitHub repository: {repo}"
    );
    Ok((owner, name))
}

fn validate_key(key: &PrKey) -> Result<(&str, &str)> {
    ensure!(key.number > 0, "PR number must be positive");
    repo_parts(&key.repo)
}

pub fn parse_pr(input: &str) -> Result<PrKey> {
    let input = input.trim();
    let (repo, number) = if let Some((scheme, rest)) = input.split_once("://") {
        ensure!(
            scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"),
            "Expected a GitHub pull request URL"
        );
        let (host, path) = rest.split_once('/').context("Missing GitHub URL path")?;
        ensure!(
            host.eq_ignore_ascii_case("github.com"),
            "Expected a github.com URL"
        );
        let path = path.split(['?', '#']).next().unwrap_or_default();
        let mut parts = path.trim_end_matches('/').split('/');
        match (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) {
            (
                Some(owner),
                Some(name),
                Some("pull"),
                Some(number),
                None | Some("files" | "commits" | "checks"),
                None,
            ) => (format!("{owner}/{name}"), number),
            _ => bail!("Expected a GitHub pull request URL"),
        }
    } else {
        let (repo, number) = input
            .split_once('#')
            .context("Expected owner/repo#123 or a GitHub PR URL")?;
        (repo.to_owned(), number)
    };
    ensure!(
        !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()),
        "Invalid PR number"
    );
    let key = PrKey {
        repo: repo.to_ascii_lowercase(),
        number: number.parse().context("Invalid PR number")?,
    };
    validate_key(&key)?;
    Ok(key)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhPr {
    number: u64,
    title: String,
    author: Option<GhAuthor>,
    body: String,
    state: String,
    head_ref_name: String,
    base_ref_name: String,
    head_ref_oid: String,
    updated_at: String,
    additions: usize,
    deletions: usize,
    commits: Vec<GhCommit>,
    files: Vec<FileStat>,
    status_check_rollup: Option<Vec<GhCheck>>,
}

#[derive(Deserialize)]
struct GhAuthor {
    login: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhCommit {
    oid: String,
    message_headline: String,
}

#[derive(Deserialize)]
struct GhCheck {
    status: Option<String>,
    conclusion: Option<String>,
    state: Option<String>,
}

pub fn metadata(key: &PrKey) -> Result<Pr> {
    read_pr_metadata(key, run)
}

fn read_pr_metadata(
    key: &PrKey,
    run_command: impl FnOnce(&mut Command, &str) -> Result<Vec<u8>>,
) -> Result<Pr> {
    validate_key(key)?;
    let repo = format!("github.com/{}", key.repo);
    let number = key.number.to_string();
    let mut command = cli("gh")?;
    command.args([
        "pr", "view", &number, "--repo", &repo, "--json",
        "number,title,author,body,state,headRefName,baseRefName,headRefOid,updatedAt,additions,deletions,commits,files,statusCheckRollup",
    ]);
    command.env("GH_PROMPT_DISABLED", "1");
    let bytes = run_command(&mut command, &format!("Read {}#{number} with gh", key.repo))?;
    parse_metadata(key, &bytes)
}

fn parse_metadata(key: &PrKey, bytes: &[u8]) -> Result<Pr> {
    let gh: GhPr = serde_json::from_slice(bytes).context("Invalid PR metadata from gh")?;
    ensure!(gh.number == key.number, "gh returned the wrong PR number");
    ensure!(
        is_oid(&gh.head_ref_oid),
        "gh returned an invalid PR head object ID"
    );
    Ok(Pr {
        key: key.clone(),
        title: gh.title,
        author: gh
            .author
            .map_or_else(|| "Unknown".into(), |author| author.login),
        body: gh.body,
        state: gh.state,
        branch: gh.head_ref_name,
        base: gh.base_ref_name,
        head: gh.head_ref_oid.to_ascii_lowercase(),
        updated: gh.updated_at,
        additions: gh.additions,
        deletions: gh.deletions,
        commits: gh
            .commits
            .into_iter()
            .map(|commit| Commit {
                oid: commit.oid,
                title: commit.message_headline,
            })
            .collect(),
        files: gh.files,
        checks: checks_summary(gh.status_check_rollup.as_deref().unwrap_or_default()).into(),
    })
}

fn checks_summary(checks: &[GhCheck]) -> &'static str {
    if checks.is_empty() {
        return "No checks";
    }
    let mut pending = false;
    for check in checks {
        let result = match check.status.as_deref() {
            Some("COMPLETED") => check.conclusion.as_deref(),
            Some(_) => None,
            None => check.state.as_deref(),
        };
        match result {
            Some(
                "FAILURE" | "ERROR" | "CANCELLED" | "TIMED_OUT" | "ACTION_REQUIRED"
                | "STARTUP_FAILURE" | "STALE",
            ) => {
                return "Checks failed";
            }
            Some("SUCCESS" | "NEUTRAL" | "SKIPPED") => {}
            _ => pending = true,
        }
    }
    if pending {
        "Checks pending"
    } else {
        "All checks passed"
    }
}

fn is_oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn repository_dir(root: &Path, owner: &str, name: &str) -> PathBuf {
    root.join("repositories")
        .join(format!("owner-{}", owner.to_ascii_lowercase()))
        .join(format!("repo-{}", name.to_ascii_lowercase()))
}

pub fn worktree(key: &PrKey) -> PathBuf {
    let root = data_dir();
    match validate_key(key) {
        Ok((owner, name)) => repository_dir(&root, owner, name).join(format!("pr-{}", key.number)),
        // Invalid, manually constructed keys must never turn into filesystem traversal.
        Err(_) => root.join("invalid-pr"),
    }
}

pub fn load_source(key: &PrKey, cancel: &AtomicBool) -> Result<Snapshot> {
    validate_key(key)?;
    let origin = format!("https://github.com/{}.git", key.repo.to_ascii_lowercase());
    load_source_at(
        &data_dir(),
        key,
        &origin,
        cancel,
        |network| read_pr_metadata(key, |command, action| network.run(command, action)),
        |network| recorded_diff(key, network),
    )
}

fn recorded_diff(key: &PrKey, network: &Network<'_>) -> Result<Vec<u8>> {
    let endpoint = format!("repos/{}/pulls/{}", key.repo, key.number);
    network.run(
        cli("gh")?.env("GH_PROMPT_DISABLED", "1").args([
            "api",
            "--hostname",
            "github.com",
            "--header",
            "Accept: application/vnd.github.diff",
            &endpoint,
        ]),
        "Read the recorded PR diff from GitHub",
    )
}

fn load_source_at(
    root: &Path,
    key: &PrKey,
    origin: &str,
    cancel: &AtomicBool,
    mut read_metadata: impl FnMut(&Network<'_>) -> Result<Pr>,
    mut read_recorded_diff: impl FnMut(&Network<'_>) -> Result<Vec<u8>>,
) -> Result<Snapshot> {
    let (owner, name) = validate_key(key)?;
    let root = ensure_data_dir_at(root)?;
    let repo = repository_dir(&root, owner, name);
    for dir in [
        root.join("repositories"),
        repo.parent().unwrap().to_owned(),
        repo.clone(),
    ] {
        ensure_dir(&dir)?;
    }
    let bare = repo.join("git");
    let checkout = repo.join(format!("pr-{}", key.number));
    // An in-flight load can outlive its tab. Order metadata reads and checkout
    // together, including when another process opens this PR.
    let _lock = lock_pr(&repo.join(format!("pr-{}.lock", key.number)))?;
    let network = Network {
        directory: &repo,
        cancel,
    };
    check_source_cancel(cancel)?;
    let mut pr = read_metadata(&network)?;
    ensure_bare(&bare, origin)?;
    for attempt in 0..2 {
        check_source_cancel(cancel)?;
        ensure!(is_oid(&pr.head), "Invalid PR head object ID");
        // After a PR closes, the target may contain the head or no longer exist.
        // Use GitHub's recorded comparison instead of the live target.
        let live_base =
            (!matches!(pr.state.as_str(), "MERGED" | "CLOSED")).then_some(pr.base.as_str());
        let (head, base) = fetch_revision(&bare, key.number, live_base, origin, &network)?;
        check_source_cancel(cancel)?;
        if !head.eq_ignore_ascii_case(&pr.head) {
            ensure!(
                attempt == 0,
                "PR head changed during fetch; try refreshing again"
            );
            pr = read_metadata(&network)?;
            continue;
        }
        let files = if let Some(base) = base {
            diff_files(&bare, &base, &head)?
        } else {
            let bytes = read_recorded_diff(&network)?;
            // Unlike a local diff, the recorded comparison is requested by PR
            // number, not an immutable object ID. Check it before parsing.
            let latest = read_metadata(&network)?;
            if pr.state != latest.state
                || pr.head != latest.head
                || pr.base != latest.base
                || pr.updated != latest.updated
            {
                ensure!(
                    attempt == 0,
                    "PR comparison changed during fetch; try refreshing again"
                );
                pr = latest;
                continue;
            }
            pr = latest;
            let files = parse_patch(&bytes).context("Invalid recorded PR diff")?;
            ensure!(
                !files.is_empty()
                    || (pr.files.is_empty() && pr.additions == 0 && pr.deletions == 0),
                "GitHub returned an empty recorded diff for a PR with changes"
            );
            files
        };
        check_source_cancel(cancel)?;
        pin_worktree(&bare, &checkout, &head, cancel)?;
        return Ok(Snapshot { pr, files });
    }
    unreachable!("last failed attempt returns its error")
}

fn check_source_cancel(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Acquire), "PR source load cancelled");
    Ok(())
}

#[cfg(not(windows))]
type PrLock = File;

#[cfg(windows)]
struct PrLock(File);

#[cfg(windows)]
impl Drop for PrLock {
    fn drop(&mut self) {
        // Closing the handle also releases the lock, but Windows can defer
        // that release. Unlock explicitly so another PR load can proceed.
        let _ = self.0.unlock();
    }
}

fn lock_pr(path: &Path) -> Result<PrLock> {
    let options = || {
        let mut options = File::options();
        options.read(true).write(true);
        options
    };
    let file = match options().create_new(true).open(path) {
        Err(err) if err.kind() == ErrorKind::AlreadyExists => {
            ensure!(
                entry(path)?.is_some_and(|info| info.is_file()),
                "Not a regular PR lock file: {}",
                path.display()
            );
            options().open(path)
        }
        result => result,
    }
    .with_context(|| format!("Cannot open PR lock {}", path.display()))?;
    // Keep the lock file in place; removing it allows a second inode to be
    // locked while another caller is still using the first.
    file.lock()
        .with_context(|| format!("Cannot lock {}", path.display()))?;
    #[cfg(windows)]
    let file = PrLock(file);
    Ok(file)
}

fn entry(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(info) => Ok(Some(info)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err).with_context(|| format!("Cannot inspect {}", path.display())),
    }
}

fn ensure_dir(path: &Path) -> Result<()> {
    if entry(path)?.is_none() {
        match fs::create_dir(path) {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {}
            Err(err) => {
                return Err(err).with_context(|| format!("Cannot create {}", path.display()));
            }
        }
    }
    ensure!(
        entry(path)?.is_some_and(|info| info.is_dir()),
        "Not a real directory: {}",
        path.display()
    );
    Ok(())
}

fn cli(name: &str) -> Result<Command> {
    #[cfg(windows)]
    {
        let mut command = crate::windows_process::command(name)?;
        let path = env::var_os("PATH").unwrap_or_default();
        // Descendants such as Git's shell must not search relative PATH entries
        // either. In particular, never look for an executable in a PR checkout.
        let path = env::join_paths(env::split_paths(&path).filter(|dir| dir.is_absolute()))?;
        command.env("PATH", path);
        Ok(command)
    }
    #[cfg(not(windows))]
    Ok(Command::new(name))
}

fn git() -> Result<Command> {
    let mut command = cli("git")?;
    // Don't inherit a caller's repository, configuration, hooks, or external filters.
    for (key, _) in env::vars_os() {
        if key.as_encoded_bytes().get(..4).is_some_and(|prefix| {
            if cfg!(windows) {
                prefix.eq_ignore_ascii_case(b"GIT_")
            } else {
                prefix == b"GIT_"
            }
        }) {
            command.env_remove(key);
        }
    }
    command
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_GLOBAL", "")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "--no-optional-locks",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "submodule.recurse=false",
        ]);
    // The Git for Windows system setting is deliberately not inherited.
    #[cfg(windows)]
    command.args(["-c", "core.longpaths=true"]);
    Ok(command)
}

fn bare_git(path: &Path) -> Result<Command> {
    let mut command = git()?;
    command.arg("--git-dir").arg(git_cli_path(path).as_os_str());
    Ok(command)
}

fn tree_git(path: &Path) -> Result<Command> {
    let mut command = git()?;
    command.arg("-C").arg(git_cli_path(path).as_os_str());
    Ok(command)
}

fn git_cli_path(path: &Path) -> Cow<'_, Path> {
    #[cfg(windows)]
    {
        use std::ffi::OsString;
        use std::path::{Component, Prefix};

        // Keep the verbatim form for Rust filesystem operations. Git for
        // Windows expects ordinary drive or UNC paths when parsing arguments.
        let mut components = path.components();
        if let Some(Component::Prefix(prefix)) = components.next() {
            let root = match prefix.kind() {
                Prefix::VerbatimDisk(drive) => {
                    Some(OsString::from(format!("{}:\\", char::from(drive))))
                }
                Prefix::VerbatimUNC(server, share) => {
                    let mut root = OsString::from(r"\\");
                    root.push(server);
                    root.push(r"\");
                    root.push(share);
                    root.push(r"\");
                    Some(root)
                }
                _ => None,
            };
            if let Some(root) = root
                && matches!(components.next(), Some(Component::RootDir))
            {
                return Cow::Owned(Path::new(&root).join(components.as_path()));
            }
        }
    }
    Cow::Borrowed(path)
}

fn output(command: &mut Command, action: &str) -> Result<Output> {
    command.stdin(Stdio::null()).output().with_context(|| {
        format!(
            "{action}: cannot run {}",
            command.get_program().to_string_lossy()
        )
    })
}

fn checked(output: Output, action: &str) -> Result<Vec<u8>> {
    ensure!(
        output.status.success(),
        "{action} ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(output.stdout)
}

fn run(command: &mut Command, action: &str) -> Result<Vec<u8>> {
    checked(output(command, action)?, action)
}

fn run_checkout(command: &mut Command, action: &str) -> Result<()> {
    let output = output(command, action)?;
    #[cfg(windows)]
    if !output.status.success() && checkout_reported_invalid_path(&output.stderr) {
        return checked(output, action)
            .context("Windows requires a checkout-compatible tree; this revision contains an incompatible path")
            .map(drop);
    }
    checked(output, action).map(drop)
}

#[cfg(any(windows, test))]
fn checkout_reported_invalid_path(stderr: &[u8]) -> bool {
    // Git emits these for paths rejected during checkout, including names
    // blocked by its NTFS protections. Other errors retain their diagnostics.
    String::from_utf8_lossy(stderr).lines().any(|line| {
        line.starts_with("error: invalid path '") || line.starts_with("fatal: invalid path '")
    })
}

struct Network<'a> {
    directory: &'a Path,
    cancel: &'a AtomicBool,
}

impl Network<'_> {
    fn run(&self, command: &mut Command, action: &str) -> Result<Vec<u8>> {
        check_source_cancel(self.cancel)?;
        let scratch = Scratch::new(self.directory)?;
        let stdout = scratch.0.join("stdout");
        let stderr = scratch.0.join("stderr");
        // Files avoid pipe backpressure and a stuck descendant holding a pipe
        // open. The staging directory is under the private app data root.
        command
            .stdin(Stdio::null())
            .stdout(File::create(&stdout)?)
            .stderr(File::create(&stderr)?);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        #[cfg(windows)]
        let child = crate::windows_process::spawn(command);
        #[cfg(not(windows))]
        let child = command.spawn();
        let child = child.with_context(|| {
            format!(
                "{action}: cannot run {}",
                command.get_program().to_string_lossy()
            )
        })?;
        #[cfg(windows)]
        let (mut child, job) = child;
        #[cfg(not(windows))]
        let mut child = child;
        let deadline = Instant::now() + Duration::from_secs(300);
        let result = loop {
            if let Err(err) = check_source_cancel(self.cancel) {
                break Err(err);
            }
            if Instant::now() >= deadline {
                break Err(anyhow::anyhow!("{action} timed out"));
            }
            match network_child_exited(&mut child) {
                Ok(true) => break Ok(()),
                Ok(false) => std::thread::sleep(Duration::from_millis(10)),
                Err(err) => break Err(err).context("Wait for the network subprocess"),
            }
        };
        #[cfg(unix)]
        {
            let group = -(child.id() as libc::pid_t);
            // SAFETY: the child is in a group identified by its own PID, and
            // has not been reaped. Let Git's signal handler remove ref locks.
            if result.is_err() && unsafe { libc::kill(group, libc::SIGTERM) } == 0 {
                std::thread::sleep(Duration::from_millis(250));
            }
            // SAFETY: the PID is still reserved. Stop any remaining descendants
            // before reaping the child, including if the leader already exited.
            unsafe { libc::kill(group, libc::SIGKILL) };
        }
        // The kill-on-close job includes descendants, even after the leader
        // exits. Close it before waiting or reading the captured files.
        #[cfg(windows)]
        drop(job);
        #[cfg(not(any(unix, windows)))]
        if result.is_err() {
            let _ = child.kill();
        }
        let status = child.wait();
        result?;
        checked(
            Output {
                status: status?,
                stdout: fs::read(stdout)?,
                stderr: fs::read(stderr)?,
            },
            action,
        )
    }
}

#[cfg(unix)]
pub(crate) fn network_child_exited(child: &mut Child) -> std::io::Result<bool> {
    // WNOWAIT keeps the PID reserved until we have cleaned up its process
    // group. A zero signal means waitid did not find a status to report.
    // SAFETY: siginfo_t is plain C storage; waitid initializes it on success.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let result = unsafe {
        libc::waitid(
            libc::P_PID,
            child.id(),
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    if result == 0 {
        Ok(info.si_signo != 0)
    } else {
        let error = std::io::Error::last_os_error();
        if error.kind() == ErrorKind::Interrupted {
            Ok(false)
        } else {
            Err(error)
        }
    }
}

#[cfg(not(unix))]
fn network_child_exited(child: &mut Child) -> std::io::Result<bool> {
    child.try_wait().map(|status| status.is_some())
}

fn ensure_bare(bare: &Path, origin: &str) -> Result<()> {
    if entry(bare)?.is_none() {
        let temp = Scratch::new(bare.parent().unwrap())?;
        let staged = temp.0.join("git");
        run(
            git()?
                .args(["init", "--bare", "--template="])
                .arg(git_cli_path(&staged).as_os_str()),
            "Initialize Shelldon bare Git repository",
        )?;
        run(
            bare_git(&staged)?.args(["config", "--local", "remote.origin.url", origin]),
            "Configure repository origin",
        )?;
        // Multiple PRs from the same repository may be opened at the same time.
        if entry(bare)?.is_none()
            && let Err(err) = fs::rename(&staged, bare)
            && entry(bare)?.is_none()
        {
            return Err(err).with_context(|| format!("Cannot install {}", bare.display()));
        }
    }
    ensure!(
        entry(bare)?.is_some_and(|info| info.is_dir()),
        "Not a real bare repository directory: {}",
        bare.display()
    );
    let is_bare = run(
        bare_git(bare)?.args(["rev-parse", "--is-bare-repository"]),
        "Verify bare repository",
    )?;
    ensure!(
        git_line(&is_bare) == Some(b"true"),
        "Not a bare Git repository: {}",
        bare.display()
    );
    let common = run(
        bare_git(bare)?.args(["rev-parse", "--path-format=absolute", "--git-common-dir"]),
        "Verify bare repository path",
    )?;
    #[cfg(windows)]
    let bare: &Path = &bare.canonicalize()?;
    ensure!(
        git_path(&common)?.canonicalize()? == bare,
        "Unexpected Git directory at {}",
        bare.display()
    );
    let mut command = bare_git(bare)?;
    command.args(["config", "--local"]);
    // A CR in the configured URL is not a Windows line terminator.
    #[cfg(windows)]
    command.arg("--null");
    let actual = run(
        command.args(["--get-all", "remote.origin.url"]),
        "Verify repository origin",
    )?;
    #[cfg(windows)]
    let actual = actual.strip_suffix(b"\0");
    #[cfg(not(windows))]
    let actual = git_line(&actual);
    ensure!(
        actual == Some(origin.as_bytes()),
        "Unexpected repository origin at {}",
        bare.display()
    );
    Ok(())
}

fn fetch_revision(
    bare: &Path,
    number: u64,
    base: Option<&str>,
    origin: &str,
    network: &Network<'_>,
) -> Result<(String, Option<String>)> {
    #[cfg(windows)]
    {
        fetch_revision_staged(bare, number, base, origin, network.cancel, |command| {
            network.run(command, "Fetch PR revision").map(drop)
        })
    }
    #[cfg(not(windows))]
    {
        let head_ref = format!("refs/shelldon/pr/{number}");
        let base_ref = format!("refs/shelldon/base/{number}");
        let mut command = fetch_command(
            bare_git(bare)?,
            number,
            base,
            origin,
            &head_ref,
            &base_ref,
            &[],
        )?;
        network.run(&mut command, "Fetch PR revision")?;
        let head = fetched_oid(bare, &head_ref, "Resolve fetched PR head")?;
        let base = base
            .map(|_| merge_base(bare, &base_ref, &head))
            .transpose()?;
        Ok((head, base))
    }
}

#[cfg(any(windows, all(test, unix)))]
fn fetch_revision_staged(
    bare: &Path,
    number: u64,
    base: Option<&str>,
    origin: &str,
    cancel: &AtomicBool,
    transfer: impl FnOnce(&mut Command) -> Result<()>,
) -> Result<(String, Option<String>)> {
    check_source_cancel(cancel)?;
    // A Windows job can stop Git after it creates ref locks but before Git
    // removes them. Keep those locks in a unique, disposable refs directory.
    // This isolation relies on the app cache's files ref backend.
    let storage = output(
        bare_git(bare)?.args(["config", "--local", "--get", "extensions.refstorage"]),
        "Check local Git ref storage",
    )?;
    ensure!(
        storage.stderr.is_empty()
            && ((storage.status.code() == Some(1) && storage.stdout.is_empty())
                || (storage.status.success() && git_line(&storage.stdout) == Some(b"files"))),
        "Staged fetch requires the Git files ref backend"
    );
    let refs = bare.join("refs");
    ensure_dir(&refs)?;
    let refs = refs.join("shelldon");
    ensure_dir(&refs)?;
    let scratch = Scratch::with_prefix(&refs, "fetch")?;
    let prefix = scratch.0.file_name().unwrap().to_str().unwrap();
    let staged_head = format!("refs/shelldon/{prefix}/head");
    let staged_base = format!("refs/shelldon/{prefix}/base");
    let mut command = bare_git(bare)?;
    command.args(["-c", "core.logAllRefUpdates=false"]);
    let mut command = fetch_command(
        command,
        number,
        base,
        origin,
        &staged_head,
        &staged_base,
        &["--no-prune", "--no-prune-tags", "--refmap="],
    )?;
    transfer(&mut command)?;
    check_source_cancel(cancel)?;
    let head = fetched_oid(bare, &staged_head, "Resolve fetched PR head")?;
    let base_oid = base
        .map(|_| fetched_oid(bare, &staged_base, "Resolve fetched PR base"))
        .transpose()?;
    let merge = base_oid
        .as_ref()
        .map(|base| merge_base(bare, base, &head))
        .transpose()?;
    check_source_cancel(cancel)?;
    publish_refs(bare, number, &head, base_oid.as_deref())?;
    Ok((head, merge))
}

#[cfg(any(windows, all(test, unix)))]
fn publish_refs(bare: &Path, number: u64, head: &str, base: Option<&str>) -> Result<()> {
    use std::fmt::Write as _;

    const ACTION: &str = "Publish fetched PR refs";
    let mut input = format!("start\noption no-deref\nupdate refs/shelldon/pr/{number} {head}\n");
    if let Some(base) = base {
        writeln!(
            input,
            "option no-deref\nupdate refs/shelldon/base/{number} {base}"
        )?;
    }
    input.push_str("prepare\ncommit\n");
    // No cancellation or timeout here: only the local ref transaction owns
    // durable locks. Git can finish committing or clean up on normal errors.
    let mut child = bare_git(bare)?
        .args(["update-ref", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("{ACTION}: cannot run Git"))?;
    let written = child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(input.as_bytes());
    checked(child.wait_with_output().context(ACTION)?, ACTION)?;
    written.context(ACTION)
}

fn fetch_command(
    mut command: Command,
    number: u64,
    base: Option<&str>,
    origin: &str,
    head_ref: &str,
    base_ref: &str,
    options: &[&str],
) -> Result<Command> {
    if origin.starts_with("https://") {
        command
            .env("GIT_ALLOW_PROTOCOL", "https")
            .env("GH_PROMPT_DISABLED", "1")
            .args(["-c", "credential.helper=", "-c"]);
        #[cfg(windows)]
        {
            let gh = cli("gh")?;
            command
                .env(
                    "SHELLDON_GH_EXE",
                    git_cli_path(Path::new(gh.get_program())).as_os_str(),
                )
                // Expand the path inside quotes, never interpolate it into
                // shell code or have Git's shell look up a bare command name.
                .arg(r#"credential.https://github.com.helper=!"$SHELLDON_GH_EXE" auth git-credential"#);
        }
        #[cfg(not(windows))]
        command.arg("credential.https://github.com.helper=!gh auth git-credential");
    }
    command
        .args([
            "fetch",
            "--atomic",
            "--no-tags",
            "--no-recurse-submodules",
            "--no-write-fetch-head",
            "--no-auto-maintenance",
        ])
        .args(options)
        .args([
            "--",
            origin,
            &format!("+refs/pull/{number}/head:{head_ref}"),
        ]);
    if let Some(base) = base {
        let branch = format!("refs/heads/{base}");
        run(
            git()?.args(["check-ref-format", &branch]),
            "Validate PR base branch",
        )?;
        command.arg(format!("+{branch}:{base_ref}"));
    }
    Ok(command)
}

fn fetched_oid(bare: &Path, reference: &str, action: &str) -> Result<String> {
    git_oid(run(
        bare_git(bare)?.args(["rev-parse", "--verify", reference]),
        action,
    )?)
}

fn merge_base(bare: &Path, base: &str, head: &str) -> Result<String> {
    git_oid(run(
        bare_git(bare)?.args(["merge-base", base, head]),
        "Find merge base for PR",
    )?)
}

fn git_oid(bytes: Vec<u8>) -> Result<String> {
    let oid = str::from_utf8(&bytes)?.trim_end();
    ensure!(is_oid(oid), "Git returned an invalid object ID");
    Ok(oid.to_owned())
}

fn git_line(bytes: &[u8]) -> Option<&[u8]> {
    let line = bytes.strip_suffix(b"\n")?;
    #[cfg(windows)]
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    Some(line)
}

fn git_path(bytes: &[u8]) -> Result<&Path> {
    let bytes = git_line(bytes).context("Invalid Git path output")?;
    #[cfg(unix)]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        Ok(Path::new(OsStr::from_bytes(bytes)))
    }
    #[cfg(not(unix))]
    {
        Ok(Path::new(str::from_utf8(bytes)?))
    }
}

fn pin_worktree(bare: &Path, path: &Path, head: &str, cancel: &AtomicBool) -> Result<()> {
    if let Some(info) = entry(path)? {
        let marker = path.join(".git");
        ensure!(
            info.is_dir() && entry(&marker)?.is_some_and(|info| info.is_file()),
            "Refusing to use an unrelated worktree path: {}",
            path.display()
        );
        let top = run(
            tree_git(path)?.args(["rev-parse", "--show-toplevel"]),
            "Verify worktree root",
        )?;
        let common = run(
            tree_git(path)?.args(["rev-parse", "--path-format=absolute", "--git-common-dir"]),
            "Verify worktree repository",
        )?;
        let admin = run(
            tree_git(path)?.args(["rev-parse", "--absolute-git-dir"]),
            "Verify worktree registration",
        )?;
        let admin = git_path(&admin)?.canonicalize()?;
        #[cfg(windows)]
        let (bare, path): (&Path, &Path) = (&bare.canonicalize()?, &path.canonicalize()?);
        #[cfg(windows)]
        let marker = path.join(".git");
        ensure!(
            git_path(&top)?.canonicalize()? == path
                && git_path(&common)?.canonicalize()? == bare
                && admin.parent() == Some(bare.join("worktrees").as_path())
                && git_path(&fs::read(admin.join("gitdir"))?)?.canonicalize()? == marker,
            "Refusing to use a worktree registered elsewhere: {}",
            path.display()
        );
        let current = git_oid(run(
            tree_git(path)?.args(["rev-parse", "--verify", "HEAD"]),
            "Read worktree HEAD",
        )?)?;
        let branch = output(
            tree_git(path)?.args(["symbolic-ref", "--quiet", "HEAD"]),
            "Read worktree branch",
        )?;
        let detached = branch.status.code() == Some(1);
        if !detached {
            checked(branch, "Read worktree branch")?;
        }
        if current == head && detached {
            return Ok(());
        }
        let changes = run(
            tree_git(path)?.args([
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
                "--ignore-submodules=none",
            ]),
            "Check for unsaved worktree changes",
        )?;
        ensure!(
            changes.is_empty(),
            "Refusing to refresh dirty worktree: {}",
            path.display()
        );
        check_source_cancel(cancel)?;
        run_checkout(
            tree_git(path)?.args([
                "checkout",
                "--detach",
                "--no-overwrite-ignore",
                "--no-recurse-submodules",
                head,
            ]),
            "Check out the fetched PR revision",
        )?;
    } else {
        check_source_cancel(cancel)?;
        run_checkout(
            bare_git(bare)?
                .args(["worktree", "add", "--detach", "--"])
                .arg(git_cli_path(path).as_os_str())
                .arg(head),
            "Create PR worktree",
        )?;
    }
    Ok(())
}

fn diff_files(bare: &Path, base: &str, head: &str) -> Result<Vec<DiffFile>> {
    let bytes = run(
        bare_git(bare)?.args([
            "diff",
            "--patch",
            "--find-renames",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--ignore-submodules=none",
            "--submodule=short",
            base,
            head,
            "--",
        ]),
        "Compare PR head with merge base",
    )?;
    parse_patch(&bytes)
}

struct FilePatch<'a> {
    file: DiffFile,
    old_mode: Option<&'a str>,
    new_mode: Option<&'a str>,
}

fn parse_patch(bytes: &[u8]) -> Result<Vec<DiffFile>> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let patch = String::from_utf8_lossy(bytes);
    // A CR in a Git path is quoted, so a CR at the end of the first header
    // identifies CRLF framing, not source content. Leave CRs in LF-framed
    // patches alone; they may belong to files with CRLF endings.
    #[cfg(windows)]
    let patch = if patch
        .split_once('\n')
        .is_some_and(|(header, _)| header.ends_with('\r'))
    {
        Cow::Owned(patch.replace("\r\n", "\n"))
    } else {
        patch
    };
    let patch = patch
        .strip_prefix("diff --git ")
        .context("Missing Git patch header")?;
    let mut sections: Vec<FilePatch> = Vec::new();
    for section in patch.split("\ndiff --git ") {
        let current = parse_file_patch(section)?;
        // A type change is emitted as a deletion and addition of the same path.
        if current.file.status == "A"
            && let Some(previous) = sections.last_mut()
            && previous.file.status == "D"
            && previous.file.path == current.file.path
        {
            previous.file.status = "T".into();
            previous.file.hunks.extend(current.file.hunks);
            previous.file.details.extend(current.file.details);
            previous.new_mode = current.new_mode;
        } else {
            sections.push(current);
        }
    }
    Ok(sections
        .into_iter()
        .map(|mut patch| {
            let mode = match (patch.old_mode, patch.new_mode) {
                (Some(old), Some(new)) if old != new => Some(format!("File mode {old} -> {new}")),
                (None, Some(new)) if new != "100644" => Some(format!("New file mode {new}")),
                (Some(old), None) if old != "100644" => Some(format!("Deleted file mode {old}")),
                _ => None,
            };
            if let Some(mode) = mode {
                patch.file.details.insert(0, mode);
            }
            patch.file
        })
        .collect())
}

fn parse_file_patch(section: &str) -> Result<FilePatch<'_>> {
    let (header, body) = section
        .split_once('\n')
        .context("Incomplete Git file patch")?;
    let mut status = "M";
    let mut old_mode = None;
    let mut new_mode = None;
    let mut moved_from = None;
    let mut moved_to = None;
    for line in body.split('\n').take_while(|line| !line.starts_with("@@ ")) {
        if let Some(mode) = line.strip_prefix("new file mode ") {
            status = "A";
            new_mode = Some(mode);
        } else if let Some(mode) = line.strip_prefix("deleted file mode ") {
            status = "D";
            old_mode = Some(mode);
        } else if let Some(mode) = line.strip_prefix("old mode ") {
            old_mode = Some(mode);
        } else if let Some(mode) = line.strip_prefix("new mode ") {
            new_mode = Some(mode);
        } else if let Some(path) = line.strip_prefix("rename from ") {
            status = "R";
            moved_from = Some(path);
        } else if let Some(path) = line.strip_prefix("copy from ") {
            status = "C";
            moved_from = Some(path);
        } else if let Some(path) = line
            .strip_prefix("rename to ")
            .or_else(|| line.strip_prefix("copy to "))
        {
            moved_to = Some(path);
        }
    }
    let (old_path, path) = match (moved_from, moved_to) {
        (Some(from), Some(to)) => (Some(unquote_git_path(from)?), unquote_git_path(to)?),
        (None, None) => {
            // Without a rename/copy both sides are the same path. Split in the
            // middle, not on spaces (which may be unquoted inside a filename).
            let (old, new) = header
                .split_at_checked(header.len() / 2)
                .context("Invalid Git patch paths")?;
            let old = unquote_git_path(old)?;
            let new = unquote_git_path(
                new.strip_prefix(' ')
                    .context("Missing Git patch path separator")?,
            )?;
            let path = new
                .strip_prefix("b/")
                .context("Missing destination path in Git patch")?;
            ensure!(
                old.strip_prefix("a/") == Some(path),
                "Mismatched paths in Git patch"
            );
            (None, path.to_owned())
        }
        _ => bail!("Incomplete rename or copy in Git patch"),
    };
    let mut file = DiffFile {
        path,
        old_path,
        status: status.into(),
        ..DiffFile::default()
    };
    parse_hunks(body, &mut file)?;
    Ok(FilePatch {
        file,
        old_mode,
        new_mode,
    })
}

fn unquote_git_path(path: &str) -> Result<String> {
    let Some(quoted) = path.strip_prefix('"') else {
        return Ok(path.to_owned());
    };
    let quoted = quoted
        .strip_suffix('"')
        .context("Unterminated Git path quote")?;
    let mut bytes = quoted.bytes();
    let mut path = Vec::new();
    while let Some(byte) = bytes.next() {
        if byte != b'\\' {
            path.push(byte);
            continue;
        }
        path.push(match bytes.next().context("Missing Git path escape")? {
            byte @ (b'\\' | b'"') => byte,
            b'a' => 7,
            b'b' => 8,
            b't' => b'\t',
            b'n' => b'\n',
            b'v' => 11,
            b'f' => 12,
            b'r' => b'\r',
            a @ b'0'..=b'3' => {
                let mut octal_digit = || {
                    bytes
                        .next()
                        .filter(|b| matches!(b, b'0'..=b'7'))
                        .map(|b| b - b'0')
                        .context("Invalid Git path octal escape")
                };
                (a - b'0') * 64 + octal_digit()? * 8 + octal_digit()?
            }
            _ => bail!("Invalid Git path escape"),
        });
    }
    Ok(String::from_utf8_lossy(&path).into_owned())
}

fn parse_hunks(section: &str, file: &mut DiffFile) -> Result<()> {
    let mut old = 0;
    let mut new = 0;
    let mut current: Option<Hunk> = None;
    for line in section.split_terminator('\n') {
        if line.starts_with("@@ ") {
            if let Some(hunk) = current.take() {
                file.hunks.push(hunk);
            }
            let mut ranges = line.split_ascii_whitespace().skip(1);
            old = hunk_start(ranges.next(), '-')?;
            new = hunk_start(ranges.next(), '+')?;
            current = Some(Hunk {
                header: line.to_owned(),
                lines: Vec::new(),
            });
        } else if let Some(hunk) = &mut current {
            let (old, new) = match line.as_bytes().first() {
                Some(b' ') => (Some(line_number(&mut old)?), Some(line_number(&mut new)?)),
                Some(b'-') => (Some(line_number(&mut old)?), None),
                Some(b'+') => (None, Some(line_number(&mut new)?)),
                Some(b'\\') if line == "\\ No newline at end of file" => {
                    let previous = hunk
                        .lines
                        .last()
                        .context("Git EOF marker without a source line")?;
                    for (side, index) in [("old", previous.old), ("new", previous.new)] {
                        if let Some(index) = index {
                            file.details
                                .push(format!("No newline at end of {side} file (line {index})"));
                        }
                    }
                    continue;
                }
                _ => bail!("Invalid line in Git diff hunk"),
            };
            hunk.lines.push(Line {
                old,
                new,
                text: line[1..].to_owned(),
            });
        }
    }
    if let Some(hunk) = current {
        file.hunks.push(hunk);
    }
    Ok(())
}

fn hunk_start(range: Option<&str>, prefix: char) -> Result<u64> {
    let range = range
        .and_then(|range| range.strip_prefix(prefix))
        .context("Invalid Git hunk range")?;
    Ok(range
        .split(',')
        .next()
        .unwrap_or_default()
        .parse::<u32>()?
        .into())
}

fn line_number(number: &mut u64) -> Result<u32> {
    let current = u32::try_from(*number).context("Git diff line number overflow")?;
    *number += 1;
    Ok(current)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load_open_at(
        root: &Path,
        key: &PrKey,
        origin: &str,
        mut read_metadata: impl FnMut() -> Result<Pr>,
    ) -> Result<Snapshot> {
        load_source_at(
            root,
            key,
            origin,
            &AtomicBool::new(false),
            |_| read_metadata(),
            |_| panic!("unexpected recorded-diff request for an open PR"),
        )
    }

    #[test]
    fn accepts_github_urls_and_shorthand() {
        let key = PrKey {
            repo: "octo/.repo_name".into(),
            number: 123,
        };
        for input in [
            " Octo/.repo_name#123 ",
            "https://github.com/Octo/.repo_name/pull/123",
            "https://GITHUB.COM/Octo/.repo_name/pull/123/files/?view=split#diff-abc",
        ] {
            assert_eq!(parse_pr(input).unwrap(), key);
        }
    }

    #[test]
    fn rejects_unsafe_or_invalid_pr_keys() {
        for input in [
            "https://github.com.evil.test/o/r/pull/1",
            "https://github.com@evil.test/o/r/pull/1",
            "https://github.com/o/r/issues/1",
            "https://github.com/o/r/pull/1/../../2",
            "https://github.com/o/%2e%2e/pull/1",
            "o/../r#1",
            "o/..#1",
            "o\\p/r#1",
            "-o/r#1",
            "o/r;hello#1",
            "o/r#0",
            "o/r#+1",
            "o/r#18446744073709551616",
        ] {
            assert!(parse_pr(input).is_err(), "accepted {input}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn git_paths_use_normal_drive_and_unc_syntax() -> Result<()> {
        for (native, git) in [
            (r"\\?\C:\repo with spaces\git", r"C:\repo with spaces\git"),
            (
                r"\\?\UNC\server\share\repo with spaces\git",
                r"\\server\share\repo with spaces\git",
            ),
            (r"C:\repo with spaces\git", r"C:\repo with spaces\git"),
        ] {
            assert_eq!(git_cli_path(Path::new(native)).as_ref(), Path::new(git));
            assert_eq!(git_path(format!("{git}\r\n").as_bytes())?, Path::new(git));
        }
        Ok(())
    }

    #[test]
    fn git_patch_keeps_cr_bytes_in_source_lines() -> Result<()> {
        let lf = "diff --git a/file b/file\n--- a/file\n+++ b/file\n@@ -1 +1 @@\n\
                  -old\r\n+new\r\n\\ No newline at end of file\n";
        let files = parse_patch(lf.as_bytes())?;
        assert_eq!(files[0].hunks[0].lines[0].text, "old\r");
        assert_eq!(files[0].hunks[0].lines[1].text, "new\r");
        #[cfg(windows)]
        assert_eq!(parse_patch(lf.replace('\n', "\r\n").as_bytes())?, files);
        Ok(())
    }

    #[test]
    fn checkout_diagnostic_recognizes_invalid_paths_not_other_failures() {
        assert!(checkout_reported_invalid_path(
            b"Preparing worktree (detached HEAD abc)\r\nerror: invalid path 'question?.txt'\r\n\
              fatal: Could not reset index file to revision 'HEAD'.\r\n"
        ));
        for error in [
            "fatal: cannot create directory at 'source': Permission denied",
            "error: unable to create file 'source.txt': Invalid argument",
            "error: unable to create file 'invalid path example.txt': Permission denied",
            "fatal: invalid reference: wrong-head",
        ] {
            assert!(!checkout_reported_invalid_path(error.as_bytes()), "{error}");
        }
    }

    #[test]
    fn index_is_empty_initially_and_replaced_atomically() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("data");
        assert!(load_index_at(&root)?.is_empty());
        let first = Pr {
            title: "First".into(),
            ..Pr::default()
        };
        let second = Pr {
            title: "Second".into(),
            ..Pr::default()
        };
        save_index_at(&root, std::slice::from_ref(&first))?;
        assert_eq!(load_index_at(&root)?, vec![first]);
        let old_index = File::open(root.join("index.json"))?;
        save_index_at(&root, std::slice::from_ref(&second))?;
        assert_eq!(load_index_at(&root)?, vec![second]);
        // An already open reader still sees the original complete contents.
        let old: Vec<Pr> = serde_json::from_reader(old_index)?;
        assert_eq!(old[0].title, "First");
        assert_eq!(fs::read_dir(&root)?.count(), 1);
        fs::write(root.join("index.json"), b"{invalid")?;
        assert!(load_index_at(&root).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn private_data_root_created_under_permissive_umask() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;

        const CHILD: &str = "SHELLDON_TEST_PERMISSIVE_UMASK";
        if env::var_os(CHILD).is_none() {
            let mut command = Command::new("sh");
            command
                .env(CHILD, "1")
                .args(["-c", "umask 000; exec \"$@\"", "sh"])
                .arg(env::current_exe()?)
                .args([
                    "--exact",
                    "repository::tests::private_data_root_created_under_permissive_umask",
                ]);
            let output = run(&mut command, "Run data directory test with umask 000")?;
            assert!(String::from_utf8_lossy(&output).contains("1 passed"));
            return Ok(());
        }

        let temp = tempfile::tempdir()?;
        let load_root = temp.path().join("new-parent/load");
        assert!(load_index_at(&load_root)?.is_empty());
        assert_eq!(fs::metadata(load_root)?.permissions().mode() & 0o777, 0o700);
        let save_root = temp.path().join("save");
        save_index_at(&save_root, &[])?;
        assert_eq!(fs::metadata(save_root)?.permissions().mode() & 0o777, 0o700);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn refuses_permissive_or_symlink_data_roots_without_changing_them() -> Result<()> {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let temp = tempfile::tempdir()?;
        let root = temp.path().join("permissive");
        fs::create_dir(&root)?;
        fs::set_permissions(&root, fs::Permissions::from_mode(0o755))?;
        fs::write(root.join("index.json"), "[]")?;
        assert!(
            load_index_at(&root)
                .unwrap_err()
                .to_string()
                .contains("accessible only to you")
        );
        assert!(save_index_at(&root, &[]).is_err());
        let key = parse_pr("octo/repo#7")?;
        assert!(
            load_open_at(&root, &key, "", || panic!(
                "metadata read in a permissive root"
            ))
            .is_err()
        );
        assert_eq!(fs::metadata(&root)?.permissions().mode() & 0o777, 0o755);
        assert_eq!(fs::read_to_string(root.join("index.json"))?, "[]");

        fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
        let link = temp.path().join("link");
        symlink(&root, &link)?;
        assert!(load_index_at(&link.join(".")).is_err());
        assert_eq!(fs::metadata(&root)?.permissions().mode() & 0o777, 0o700);
        Ok(())
    }

    #[test]
    fn converts_gh_metadata_and_checks() -> Result<()> {
        let key = parse_pr("octo/repo#4")?;
        let oid = "a".repeat(40);
        let mut response = serde_json::json!({
            "number": 4, "title": "A PR", "author": {"login": "octocat"}, "body": "Summary",
            "state": "OPEN", "headRefName": "features/first", "baseRefName": "main",
            "headRefOid": oid, "updatedAt": "2026-12-27T11:00:00Z",
            "additions": 5, "deletions": 2,
            "commits": [{"oid": oid, "messageHeadline": "Fix the thing"}],
            "files": [{"path": "a file", "additions": 5, "deletions": 2}],
            "statusCheckRollup": [
                {"status": "COMPLETED", "conclusion": "SUCCESS"},
                {"state": "SUCCESS"}, {"status": "COMPLETED", "conclusion": "SKIPPED"}
            ]
        });
        let pr = parse_metadata(&key, &serde_json::to_vec(&response)?)?;
        assert_eq!(pr.key, key);
        assert_eq!(pr.author, "octocat");
        assert_eq!(pr.head, oid);
        assert_eq!(pr.branch, "features/first");
        assert_eq!(pr.base, "main");
        assert_eq!(pr.commits[0].title, "Fix the thing");
        assert_eq!(pr.files[0].path, "a file");
        assert_eq!(pr.files[0].deletions, 2);
        assert_eq!(pr.checks, "All checks passed");
        for (rollup, expected) in [
            (
                serde_json::json!([{"status": "IN_PROGRESS", "conclusion": ""}]),
                "Checks pending",
            ),
            (
                serde_json::json!([{"state": "PENDING"}, {"state": "ERROR"}]),
                "Checks failed",
            ),
            (serde_json::Value::Null, "No checks"),
        ] {
            response["statusCheckRollup"] = rollup;
            let pr = parse_metadata(&key, &serde_json::to_vec(&response)?)?;
            assert_eq!(pr.checks, expected);
        }
        response["headRefOid"] = serde_json::json!("refs/heads/main");
        assert!(parse_metadata(&key, &serde_json::to_vec(&response)?).is_err());
        Ok(())
    }

    struct LocalRepo {
        _temp: tempfile::TempDir,
        root: PathBuf,
        remote: PathBuf,
        key: PrKey,
    }

    impl LocalRepo {
        fn new() -> Result<Self> {
            let temp = tempfile::tempdir()?;
            let remote = git_cli_path(&temp.path().join("remote with spaces")).into_owned();
            let root = temp.path().join("data with spaces");
            let key = parse_pr("octo/repo#7")?;
            run(
                git()?
                    .args(["init", "-b", "main", "--template="])
                    .arg(git_cli_path(&remote).as_os_str()),
                "Init local remote",
            )?;
            let fixture = Self {
                _temp: temp,
                root,
                remote,
                key,
            };
            fs::write(fixture.remote.join("edit.txt"), "unchanged\nold\nlast\n")?;
            fs::write(fixture.remote.join("delete.txt"), "gone\n")?;
            fs::write(fixture.remote.join("rename from.txt"), "identical\n")?;
            fixture.commit("Base")?;
            fixture.git(&["branch", "proposal"])?;
            fs::write(fixture.remote.join("base-only.txt"), "not part of the PR\n")?;
            fixture.commit("Advance base after divergence")?;
            fixture.git(&["checkout", "proposal"])?;
            Ok(fixture)
        }

        fn git(&self, args: &[&str]) -> Result<Vec<u8>> {
            run(
                tree_git(&self.remote)?.args(args),
                "Run local test Git command",
            )
        }

        fn commit(&self, message: &str) -> Result<String> {
            self.git(&["add", "-A"])?;
            self.git(&[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "-m",
                message,
            ])?;
            git_oid(self.git(&["rev-parse", "HEAD"])?)
        }

        fn publish(&self, message: &str) -> Result<Pr> {
            let head = self.commit(message)?;
            let pull = format!("refs/pull/{}/head", self.key.number);
            self.git(&["update-ref", &pull, &head])?;
            Ok(Pr {
                key: self.key.clone(),
                base: "main".into(),
                head,
                ..Pr::default()
            })
        }

        fn checkout(&self) -> PathBuf {
            repository_dir(&self.root, "octo", "repo").join(format!("pr-{}", self.key.number))
        }

        fn load(&self, pr: &Pr) -> Result<Snapshot> {
            load_open_at(&self.root, &self.key, self.remote.to_str().unwrap(), || {
                Ok(pr.clone())
            })
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_opens_and_refreshes_checkout_files_past_max_path() -> Result<()> {
        use std::os::windows::ffi::OsStrExt;

        let repo = LocalRepo::new()?;
        let tracked = format!("{}/{}/source.txt", "a".repeat(100), "b".repeat(100));
        let checkout_file = repo.checkout().join(&tracked);
        assert!(
            git_cli_path(&checkout_file)
                .as_os_str()
                .encode_wide()
                .count()
                > 260
        );
        let remote_file = repo.remote.join(&tracked);
        fs::create_dir_all(remote_file.parent().unwrap())?;
        fs::write(&remote_file, "first long path revision\n")?;
        let first = repo.load(&repo.publish("Add a long checkout path")?)?;
        assert_eq!(
            fs::read_to_string(&checkout_file)?,
            "first long path revision\n"
        );
        let source = explore::Source::open_at(&repo.root, &repo.key, &first.pr.head)?;
        assert_eq!(
            source.read(&tracked, 1, 10)?,
            "1: first long path revision\n"
        );

        fs::write(&remote_file, "updated long path revision\n")?;
        let next = repo.load(&repo.publish("Refresh the long checkout path")?)?;
        assert_eq!(
            fs::read_to_string(&checkout_file)?,
            "updated long path revision\n"
        );
        let source = explore::Source::open_at(&repo.root, &repo.key, &next.pr.head)?;
        assert_eq!(
            source.read(&tracked, 1, 10)?,
            "1: updated long path revision\n"
        );
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn windows_incompatible_tree_fails_worktree_add_and_refresh() -> Result<()> {
        let repo = LocalRepo::new()?;
        fs::write(repo.remote.join("edit.txt"), "original checkout\n")?;
        let first = repo.publish("Compatible revision")?;
        repo.load(&first)?;

        // Build the incompatible commit in Git's object store without ever
        // trying to create a file whose name Windows does not support.
        let blob = git_oid(repo.git(&["rev-parse", "HEAD:edit.txt"])?)?;
        repo.git(&[
            "-c",
            "core.protectNTFS=false",
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("100644,{blob},question?.txt"),
        ])?;
        let tree = git_oid(repo.git(&["-c", "core.protectNTFS=false", "write-tree"])?)?;
        let head = git_oid(repo.git(&[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit-tree",
            &tree,
            "-p",
            &first.head,
            "-m",
            "Incompatible revision",
        ])?)?;
        repo.git(&["update-ref", "refs/pull/7/head", &head])?;
        let incompatible = Pr {
            head,
            ..first.clone()
        };

        let edit = repo.checkout().join("edit.txt");
        fs::write(&edit, "local changes\n")?;
        let dirty = repo.load(&incompatible).unwrap_err().to_string();
        assert!(dirty.contains("dirty worktree"), "{dirty}");
        assert!(!dirty.contains("checkout-compatible tree"), "{dirty}");
        assert_eq!(fs::read_to_string(&edit)?, "local changes\n");
        fs::write(&edit, "original checkout\n")?;

        let refresh = repo.load(&incompatible).unwrap_err();
        assert_eq!(fs::read_to_string(edit)?, "original checkout\n");
        let checkout_head = git_oid(run(
            tree_git(&repo.checkout())?.args(["rev-parse", "--verify", "HEAD"]),
            "Read checkout HEAD",
        )?)?;
        assert_eq!(checkout_head, first.head);

        let fresh_root = repo.root.join("fresh");
        let fresh = load_open_at(
            &fresh_root,
            &repo.key,
            repo.remote.to_str().unwrap(),
            || Ok(incompatible.clone()),
        )
        .unwrap_err();
        for error in [refresh, fresh] {
            assert!(
                error
                    .to_string()
                    .contains("Windows requires a checkout-compatible tree"),
                "{error:#}"
            );
            let git_error = error.root_cause().to_string();
            assert!(
                git_error.contains("invalid path 'question?.txt'"),
                "{git_error}"
            );
        }
        Ok(())
    }

    #[test]
    fn exploration_reads_unchanged_source_at_the_snapshot_even_after_refresh() -> Result<()> {
        let repo = LocalRepo::new()?;
        fs::create_dir(repo.remote.join("nested"))?;
        fs::write(
            repo.remote.join("nested/-[literal].txt"),
            "first\nneedle\nNeedle\nlast",
        )?;
        let first = repo.load(&repo.publish("First PR head")?)?;
        assert!(
            !first
                .files
                .iter()
                .any(|file| file.path == "rename from.txt")
        );
        let open = |head: &str| explore::Source::open_at(&repo.root, &repo.key, head);
        let source = open(&first.pr.head)?;
        assert_eq!(source.read("rename from.txt", 1, 10)?, "1: identical\n");
        assert_eq!(
            source.search("identical", ".", 0, 10)?,
            "rename from.txt:1: identical\n"
        );

        fs::write(repo.remote.join("nested/-[literal].txt"), "replaced\n")?;
        let next = repo.load(&repo.publish("Second PR head")?)?;
        assert_eq!(
            open(&next.pr.head)?.read("nested/-[literal].txt", 1, 10)?,
            "1: replaced\n"
        );
        let bare = repo.checkout().with_file_name("git");
        run(
            bare_git(&bare)?.args(["replace", &first.pr.head, &next.pr.head]),
            "Install local replacement ref",
        )?;
        let dirty = repo.checkout().join("nested/-[literal].txt");
        fs::write(&dirty, "local edit only\n")?;
        fs::write(repo.checkout().join("untracked.txt"), "needle\n")?;

        let reopened = open(&first.pr.head.to_ascii_uppercase())?;
        for source in [&source, &reopened] {
            assert!(source.list("", 0, 10)?.contains("dir\tnested\n"));
            assert_eq!(
                source.list("nested", 0, 10)?,
                "file\tnested/-[literal].txt\n"
            );
            assert_eq!(
                source.read("nested/-[literal].txt", 2, 10)?,
                "2: needle\n3: Needle\n4: last\n"
            );
            assert_eq!(
                source.search("needle", "nested", 0, 10)?,
                "nested/-[literal].txt:2: needle\n"
            );
            assert_eq!(
                source.search("needle", "nested/-[literal].txt", 0, 10)?,
                "nested/-[literal].txt:2: needle\n"
            );
            assert!(source.read("untracked.txt", 1, 10).is_err());
            assert!(source.read("base-only.txt", 1, 10).is_err());
        }
        assert_eq!(fs::read_to_string(dirty)?, "local edit only\n");
        assert_eq!(
            git_oid(run(
                tree_git(&repo.checkout())?.args(["rev-parse", "HEAD"]),
                "Verify exploration left the checkout on its latest head",
            )?)?,
            next.pr.head
        );
        Ok(())
    }

    #[test]
    fn exploration_rejects_unsafe_arguments_and_does_not_initialize_a_repo() -> Result<()> {
        let repo = LocalRepo::new()?;
        fs::write(repo.remote.join("edit.txt"), "PR change\n")?;
        let pr = repo.publish("PR head")?;
        let open = |head: &str| explore::Source::open_at(&repo.root, &repo.key, head);
        assert!(open(&pr.head).is_err());
        assert!(!repo.root.exists());
        repo.load(&pr)?;
        let blob = git_oid(repo.git(&["rev-parse", "HEAD:edit.txt"])?)?;
        for revision in [
            "HEAD",
            &pr.head[..12],
            &format!("{}^{{commit}}", pr.head),
            "--help",
            &"0".repeat(40),
            &"0".repeat(64),
            &blob,
        ] {
            assert!(open(revision).is_err(), "accepted {revision}");
        }
        let wrong_key = PrKey {
            repo: "../repo".into(),
            number: 1,
        };
        assert!(explore::Source::open_at(&repo.root, &wrong_key, &pr.head).is_err());
        let source = open(&pr.head)?;
        for path in [
            "/etc/passwd",
            "../edit.txt",
            "nested/../edit.txt",
            ".git/config",
            ".GIT",
            "nested//edit.txt",
            "nested\\edit.txt",
            "nul\0",
        ] {
            assert!(source.list(path, 0, 10).is_err(), "listed {path:?}");
            assert!(source.read(path, 1, 10).is_err(), "read {path:?}");
            assert!(
                source.search("unchanged", path, 0, 10).is_err(),
                "searched {path:?}"
            );
        }
        assert!(source.read(".", 1, 10).is_err());
        assert!(source.list("edit.txt", 0, 10).is_err());
        assert!(source.read("edit.txt", 0, 10).is_err());
        assert!(source.read("edit.txt", 1, 0).is_err());
        assert!(source.list("", 0, 0).is_err());
        assert!(source.search("unchanged", "", 0, 0).is_err());
        for query in ["", "a\nb", "\0", &"a".repeat(2048)] {
            assert!(source.search(query, "", 0, 10).is_err());
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn exploration_uses_literal_git_paths_and_does_not_follow_links() -> Result<()> {
        use std::os::unix::fs::symlink;

        let repo = LocalRepo::new()?;
        let external = repo._temp.path().join("external");
        fs::create_dir(&external)?;
        fs::write(external.join("secret.txt"), "external needle\n")?;
        symlink(&external, repo.remote.join("link"))?;
        fs::write(repo.remote.join(":(glob)*"), "-needle\n")?;
        let nested = "-[dir]/:(glob)*";
        let nested_file = format!("{nested}/--help");
        fs::create_dir_all(repo.remote.join(nested))?;
        fs::write(repo.remote.join(&nested_file), "nested needle\n")?;
        fs::write(
            repo.remote.join(".gitattributes"),
            "edit.txt diff=external filter=external\n",
        )?;
        let previous = repo.publish("Add symlink and literal path")?;
        repo.git(&[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{},module", previous.head),
        ])?;
        repo.git(&[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-m",
            "Record a gitlink",
        ])?;
        let head = git_oid(repo.git(&["rev-parse", "HEAD"])?)?;
        let pull = format!("refs/pull/{}/head", repo.key.number);
        repo.git(&["update-ref", &pull, &head])?;
        let snapshot = repo.load(&Pr { head, ..previous })?;
        let bare = repo.checkout().with_file_name("git");
        let canary = external.join("filter-ran");
        let filter = format!("touch '{}'", canary.display());
        for key in ["diff.external.textconv", "filter.external.smudge"] {
            run(
                bare_git(&bare)?.args(["config", key, &filter]),
                "Install prohibited external Git filters",
            )?;
        }
        let source = explore::Source::open_at(&repo.root, &repo.key, &snapshot.pr.head)?;
        let entries = source.list(".", 0, 100)?;
        assert!(entries.contains("symlink\tlink\n"));
        assert!(entries.contains("submodule\tmodule\n"));
        assert!(entries.contains("file\t:(glob)*\n"));
        assert_eq!(source.read(":(glob)*", 1, 10)?, "1: -needle\n");
        assert_eq!(
            source.search("-needle", "", 0, 10)?,
            ":(glob)*:1: -needle\n"
        );
        assert_eq!(
            source.list(nested, 0, 10)?,
            format!("file\t{nested_file}\n")
        );
        assert_eq!(source.read(&nested_file, 1, 10)?, "1: nested needle\n");
        assert_eq!(
            source.search("nested needle", "-[dir]", 0, 10)?,
            format!("{nested_file}:1: nested needle\n")
        );
        assert!(source.list("-[dir]/*", 0, 10).is_err());
        assert_eq!(
            source.read("edit.txt", 1, 1)?.lines().next(),
            Some("1: unchanged")
        );
        assert_eq!(
            source.search("unchanged", "", 0, 10)?,
            "edit.txt:1: unchanged\n"
        );
        assert!(!canary.exists());
        for path in ["link", "link/secret.txt", "module", "module/edit.txt"] {
            assert!(source.list(path, 0, 10).is_err());
            assert!(source.read(path, 1, 10).is_err());
            assert!(source.search("needle", path, 0, 10).is_err());
        }

        // Do not let a cache redirect its object lookups or its Git config to
        // arbitrary files outside the Shelldon repository.
        let alternates = bare.join("objects/info/alternates");
        fs::write(&alternates, format!("{}\n", external.display()))?;
        assert!(explore::Source::open_at(&repo.root, &repo.key, &snapshot.pr.head).is_err());
        fs::remove_file(alternates)?;
        run(
            bare_git(&bare)?
                .args(["config", "include.path"])
                .arg(external.join("secret.txt")),
            "Configure local Git include",
        )?;
        assert!(explore::Source::open_at(&repo.root, &repo.key, &snapshot.pr.head).is_err());
        Ok(())
    }

    #[test]
    fn exploration_bounds_output_and_paginates_directories_lines_and_matches() -> Result<()> {
        let repo = LocalRepo::new()?;
        for name in ["a.txt", "b.txt", "c.txt"] {
            fs::write(repo.remote.join(name), "first hit\nsecond hit\nthird hit\n")?;
        }
        let nested = repo.remote.join("nested");
        fs::create_dir(&nested)?;
        let prefix = "é".repeat(50_000);
        let suffix = "x".repeat(100_000);
        fs::write(
            nested.join("long.txt"),
            format!("{prefix}before late match after{suffix}\nunmatched\nlate match again\r\n"),
        )?;
        fs::write(nested.join("next.txt"), "late match in another file")?;
        fs::write(repo.remote.join("many.txt"), "many\n".repeat(300))?;
        fs::write(
            repo.remote.join("wide.txt"),
            format!("{}wide\n", "x".repeat(4000)).repeat(100),
        )?;
        fs::write(repo.remote.join("binary.dat"), b"\0 see this hit")?;
        let snapshot = repo.load(&repo.publish("Pagination and binary examples")?)?;
        let source = explore::Source::open_at(&repo.root, &repo.key, &snapshot.pr.head)?;

        assert_eq!(
            source.list(".", 0, 1)?,
            "file\ta.txt\n[Results truncated; next offset: 1.]\n"
        );
        assert!(source.list(".", 1, 1)?.starts_with("file\tb.txt\n"));
        assert!(
            source
                .list(".", usize::MAX, 1)?
                .starts_with("No directory entries")
        );
        assert_eq!(
            source.read("a.txt", 1, 2)?,
            "1: first hit\n2: second hit\n[Results truncated; next line: 3.]\n"
        );
        assert_eq!(source.read("a.txt", 3, 2)?, "3: third hit\n");
        assert_eq!(
            source.search("hit", "", 2, 2)?,
            "a.txt:3: third hit\nb.txt:1: first hit\n[Results truncated; next offset: 4.]\n"
        );
        assert_eq!(source.search("hit", "", 8, 2)?, "c.txt:3: third hit\n");
        assert!(source.read("binary.dat", 1, 1).is_err());
        let clipped = source.read("nested/long.txt", 1, 1)?;
        assert!(clipped.contains("line truncated"));
        assert!(!clipped.contains("late match"));
        let late = source.search("late match", "nested", 0, 1)?;
        assert!(late.starts_with("nested/long.txt:1: [line truncated]"));
        assert!(late.contains("before late match after"));
        assert!(late.ends_with("[Results truncated; next offset: 1.]\n"));
        assert!(late.len() < 2200);
        assert_eq!(
            source.search("late match", "nested", 1, 2)?,
            "nested/long.txt:3: late match again\nnested/next.txt:1: late match in another file\n"
        );

        let rows = source.read("many.txt", 1, usize::MAX)?;
        assert!(rows.contains("next line: 101"));
        let rows = source.search("many", "many.txt", 0, usize::MAX)?;
        assert!(rows.contains("next offset: 100"));
        let bytes = source.read("wide.txt", 1, 100)?;
        assert!(bytes.len() < 66_000 && bytes.contains("Results truncated"));
        let bytes = source.search("wide", "wide.txt", 0, 100)?;
        assert!(bytes.len() < 66_000 && bytes.contains("Results truncated"));
        Ok(())
    }

    #[test]
    fn local_git_pins_head_and_reads_real_merge_base_diffs() -> Result<()> {
        let repo = LocalRepo::new()?;
        fs::write(repo.remote.join("edit.txt"), "unchanged\nnew\nlast")?;
        fs::remove_file(repo.remote.join("delete.txt"))?;
        let rename_to = if cfg!(windows) {
            "rename to é.txt"
        } else {
            "rename to\té.txt"
        };
        fs::rename(
            repo.remote.join("rename from.txt"),
            repo.remote.join(rename_to),
        )?;
        fs::write(repo.remote.join("binary.dat"), b"\0\x01\x02")?;
        fs::write(repo.remote.join("empty.txt"), "")?;
        let pr = repo.publish("Change, delete, rename and add")?;

        let snapshot = repo.load(&pr)?;
        let checkout = repo.checkout();
        assert_eq!(snapshot.pr.head, pr.head);
        assert_eq!(
            git_oid(run(
                tree_git(&checkout)?.args(["rev-parse", "HEAD"]),
                "Test checkout HEAD"
            )?)?,
            pr.head
        );
        assert_eq!(
            fs::read_to_string(checkout.join("edit.txt"))?,
            "unchanged\nnew\nlast"
        );
        assert!(!checkout.join("base-only.txt").exists());
        assert_eq!(snapshot.files.len(), 5);
        let file = |path: &str| {
            snapshot
                .files
                .iter()
                .find(|file| file.path == path)
                .unwrap()
        };
        assert_eq!(file("delete.txt").status, "D");
        assert_eq!(
            file("delete.txt").hunks[0].lines,
            vec![Line {
                old: Some(1),
                new: None,
                text: "gone".into()
            }],
        );
        let renamed = file(rename_to);
        assert_eq!(renamed.status, "R");
        assert_eq!(renamed.old_path.as_deref(), Some("rename from.txt"));
        assert!(renamed.hunks.is_empty());
        for path in ["binary.dat", "empty.txt"] {
            assert_eq!(file(path).status, "A");
            assert!(file(path).hunks.is_empty());
        }
        let edited = file("edit.txt");
        assert_eq!(edited.status, "M");
        assert_eq!(edited.hunks[0].header, "@@ -1,3 +1,3 @@");
        let lines = &edited.hunks[0].lines;
        assert_eq!(lines.len(), 5);
        assert_eq!(
            lines[0],
            Line {
                old: Some(1),
                new: Some(1),
                text: "unchanged".into()
            }
        );
        assert_eq!(
            lines[3],
            Line {
                old: None,
                new: Some(2),
                text: "new".into()
            }
        );
        assert_eq!(
            lines[4],
            Line {
                old: None,
                new: Some(3),
                text: "last".into()
            }
        );
        assert_eq!(repo.load(&pr)?, snapshot);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn local_git_combines_both_halves_of_type_changes() -> Result<()> {
        let repo = LocalRepo::new()?;
        fs::remove_file(repo.remote.join("delete.txt"))?;
        std::os::unix::fs::symlink("edit.txt", repo.remote.join("delete.txt"))?;
        let pr = repo.publish("Use a symlink")?;
        let snapshot = repo.load(&pr)?;
        assert_eq!(snapshot.files.len(), 1);
        let file = &snapshot.files[0];
        assert_eq!(file.status, "T");
        assert_eq!(file.details[0], "File mode 100644 -> 120000");
        assert_eq!(file.hunks.len(), 2);
        assert_eq!(file.hunks[0].lines[0].old, Some(1));
        assert_eq!(file.hunks[1].lines[0].new, Some(1));
        assert_eq!(file.hunks[1].lines[0].text, "edit.txt");
        Ok(())
    }

    #[test]
    fn merged_pr_uses_recorded_comparison_after_merge_or_fast_forward() -> Result<()> {
        for fast_forward in [false, true] {
            let repo = LocalRepo::new()?;
            if fast_forward {
                // Undo the fixture's divergent base tip before publishing the PR.
                repo.git(&["branch", "-f", "main", "proposal"])?;
            }
            fs::write(repo.remote.join("edit.txt"), "PR-only change\n")?;
            let odd_name = if cfg!(windows) {
                "odd b name é.txt"
            } else {
                "odd b name\té.txt"
            };
            fs::write(repo.remote.join(odd_name), "new source\n")?;
            let open = repo.publish("PR proposal")?;
            let expected = repo.load(&open)?;
            let original_base = git_oid(repo.git(&["merge-base", "main", &open.head])?)?;
            let recorded = repo.git(&["diff", "--no-color", &original_base, &open.head, "--"])?;
            repo.git(&["checkout", "main"])?;
            repo.git(&[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "merge",
                if fast_forward { "--ff-only" } else { "--no-ff" },
                "-m",
                "Merge PR",
                "proposal",
            ])?;
            assert_eq!(
                git_oid(repo.git(&["merge-base", "main", &open.head])?)?,
                open.head
            );
            let merged = Pr {
                state: "MERGED".into(),
                additions: 2,
                ..open
            };
            let load = || {
                load_source_at(
                    &repo.root,
                    &repo.key,
                    repo.remote.to_str().unwrap(),
                    &AtomicBool::new(false),
                    |_| Ok(merged.clone()),
                    |_| Ok(recorded.clone()),
                )
            };
            let loaded = load()?;
            assert_eq!(loaded.pr, merged);
            assert_eq!(loaded.files, expected.files);
            assert_eq!(loaded.files.len(), 2);

            // Even a fresh clone must not require the deleted target branch.
            repo.git(&["checkout", "proposal"])?;
            repo.git(&["branch", "-D", "main"])?;
            let fresh_root = repo.root.join("after-base-deletion");
            let loaded = load_source_at(
                &fresh_root,
                &repo.key,
                repo.remote.to_str().unwrap(),
                &AtomicBool::new(false),
                |_| Ok(merged.clone()),
                |_| Ok(recorded.clone()),
            )?;
            assert_eq!(loaded.files, expected.files);
            let checkout = repository_dir(&fresh_root, "octo", "repo").join("pr-7");
            assert_eq!(
                git_oid(run(
                    tree_git(&checkout)?.args(["rev-parse", "HEAD"]),
                    "Test merged PR checkout"
                )?)?,
                merged.head
            );
            assert!(
                load_source_at(
                    &fresh_root,
                    &repo.key,
                    repo.remote.to_str().unwrap(),
                    &AtomicBool::new(false),
                    |_| Ok(merged.clone()),
                    |_| Ok(Vec::new()),
                )
                .unwrap_err()
                .to_string()
                .contains("empty recorded diff")
            );
        }
        Ok(())
    }

    #[test]
    fn closed_pr_loads_recorded_diff_without_its_target_branch() -> Result<()> {
        let repo = LocalRepo::new()?;
        fs::write(repo.remote.join("edit.txt"), "closed without merging\n")?;
        let open = repo.publish("Unmerged proposal")?;
        let previous = repo.load(&open)?;
        let original_base = git_oid(repo.git(&["merge-base", "main", &open.head])?)?;
        let recorded = repo.git(&["diff", "--no-color", &original_base, &open.head, "--"])?;
        repo.git(&["branch", "-D", "main"])?;
        let closed = Pr {
            state: "CLOSED".into(),
            ..open
        };
        let root = repo.root.join("fresh-after-base-deletion");
        let snapshot = load_source_at(
            &root,
            &repo.key,
            repo.remote.to_str().unwrap(),
            &AtomicBool::new(false),
            |_| Ok(closed.clone()),
            |_| Ok(recorded.clone()),
        )?;
        assert_eq!(snapshot.pr, closed);
        assert_eq!(snapshot.files, previous.files);
        let checkout = repository_dir(&root, "octo", "repo").join("pr-7");
        assert_eq!(
            fs::read_to_string(checkout.join("edit.txt"))?,
            "closed without merging\n"
        );
        Ok(())
    }

    #[test]
    fn recorded_diff_is_discarded_when_a_closed_pr_reopens_during_the_read() -> Result<()> {
        use std::cell::Cell;

        let repo = LocalRepo::new()?;
        fs::write(
            repo.remote.join("closed-only.txt"),
            "already in the new target\n",
        )?;
        let closed = Pr {
            state: "CLOSED".into(),
            ..repo.publish("Closed revision")?
        };
        repo.git(&["branch", "new-target", &closed.head])?;
        fs::write(repo.remote.join("edit.txt"), "new source after reopening\n")?;
        let reopened = Pr {
            state: "OPEN".into(),
            base: "new-target".into(),
            head: repo.commit("Reopened revision")?,
            ..closed.clone()
        };
        let response = repo.git(&["diff", "--no-color", "main...proposal", "--"])?;
        assert!(String::from_utf8_lossy(&response).contains("closed-only.txt"));
        let reopened_during_diff = Cell::new(false);
        let mut metadata_reads = 0;
        let snapshot = load_source_at(
            &repo.root,
            &repo.key,
            repo.remote.to_str().unwrap(),
            &AtomicBool::new(false),
            |_| {
                metadata_reads += 1;
                Ok(if reopened_during_diff.get() {
                    reopened.clone()
                } else {
                    closed.clone()
                })
            },
            |_| {
                assert!(!reopened_during_diff.replace(true));
                repo.git(&["update-ref", "refs/pull/7/head", &reopened.head])?;
                Ok(response.clone())
            },
        )?;
        assert_eq!(metadata_reads, 2);
        assert_eq!(snapshot.pr, reopened);
        assert_eq!(snapshot.files.len(), 1);
        assert_eq!(snapshot.files[0].path, "edit.txt");
        assert_eq!(
            git_oid(run(
                tree_git(&repo.checkout())?.args(["rev-parse", "HEAD"]),
                "Test reopened PR checkout"
            )?)?,
            snapshot.pr.head
        );
        Ok(())
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn cancelling_stalled_local_git_fetch_closes_remote_and_releases_pr_lock() -> Result<()> {
        use std::{
            io::{BufRead, BufReader, Read},
            net::{Ipv4Addr, TcpListener},
            sync::mpsc,
        };

        const LIMIT: Duration = Duration::from_secs(if cfg!(windows) { 20 } else { 5 });
        let repo = LocalRepo::new()?;
        fs::write(repo.remote.join("edit.txt"), "PR change\n")?;
        let pr = repo.publish("PR proposal")?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let origin = format!("http://{}/test.git", listener.local_addr()?);
        let lock_path = repo.checkout().with_extension("lock");
        let cancel = AtomicBool::new(false);
        std::thread::scope(|scope| -> Result<()> {
            let (done, result) = mpsc::channel();
            let (repo, cancel) = (&repo, &cancel);
            let worker = scope.spawn(move || {
                let load = load_source_at(
                    &repo.root,
                    &repo.key,
                    &origin,
                    cancel,
                    |_| Ok(pr.clone()),
                    |_| panic!("unexpected recorded diff"),
                );
                let _ = done.send(load);
            });
            // Hold the Git HTTP transport open without ever replying.
            let test_result = (|| -> Result<()> {
                let deadline = Instant::now() + LIMIT;
                let stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(err) if err.kind() == ErrorKind::WouldBlock => {
                            ensure!(
                                Instant::now() < deadline,
                                "Git did not contact the fake remote"
                            );
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(err) => return Err(err.into()),
                    }
                };
                stream.set_read_timeout(Some(LIMIT))?;
                let mut received = BufReader::new(stream);
                let mut line = String::new();
                received.read_line(&mut line)?;
                assert!(line.starts_with("GET /test.git/info/refs?service=git-upload-pack "));
                loop {
                    line.clear();
                    assert!(received.read_line(&mut line)? > 0);
                    if line == "\r\n" {
                        break;
                    }
                }
                let lock = File::options().read(true).write(true).open(&lock_path)?;
                assert!(lock.try_lock().is_err());
                cancel.store(true, Ordering::Release);
                assert_eq!(
                    result.recv_timeout(LIMIT)?.unwrap_err().to_string(),
                    "PR source load cancelled"
                );
                // git-remote-http (a descendant of git fetch) held this
                // socket, so EOF proves it was stopped too.
                let closed = received.read(&mut [0]);
                #[cfg(windows)]
                let closed = match closed {
                    Err(err) if err.kind() == ErrorKind::ConnectionReset => Ok(0),
                    result => result,
                };
                assert_eq!(closed?, 0);
                // Allow for delayed release of the previous owner's file lock.
                let deadline = Instant::now() + LIMIT;
                loop {
                    match lock.try_lock() {
                        Ok(()) => break,
                        Err(fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(err) => return Err(err.into()),
                    }
                }
                assert!(!repo.checkout().exists());
                Ok(())
            })();
            cancel.store(true, Ordering::Release);
            worker.join().unwrap();
            test_result
        })
    }

    #[cfg(unix)]
    #[test]
    fn cancelled_atomic_fetch_releases_prepared_ref_locks() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;

        let repo = LocalRepo::new()?;
        fs::write(repo.remote.join("edit.txt"), "first revision\n")?;
        let first = repo.publish("First revision")?;
        repo.load(&first)?;
        fs::write(repo.remote.join("edit.txt"), "next revision\n")?;
        let next = repo.publish("Next revision")?;

        let bare = repo.checkout().with_file_name("git");
        let hooks = repo.root.join("test-hooks");
        let prepared = repo.root.join("transaction-prepared");
        fs::create_dir(&hooks)?;
        let hook = hooks.join("reference-transaction");
        fs::write(
            &hook,
            "#!/bin/sh\nif [ \"$1\" = prepared ]; then\n\
             printf 'prepared\\n' > \"$TEST_PREPARED_MARKER\"\n\
             exec sleep 30\nfi\n",
        )?;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o700))?;
        let cancel = AtomicBool::new(false);
        std::thread::scope(|scope| -> Result<()> {
            let worker = scope.spawn(|| {
                let network = Network {
                    directory: &repo.root,
                    cancel: &cancel,
                };
                network.run(
                    bare_git(&bare)?
                        .arg("-c")
                        .arg(format!("core.hooksPath={}", hooks.display()))
                        .env("TEST_PREPARED_MARKER", &prepared)
                        .args([
                            "fetch",
                            "--atomic",
                            "--no-tags",
                            "--no-auto-maintenance",
                            "--",
                        ])
                        .arg(&repo.remote)
                        .arg("+refs/pull/7/head:refs/shelldon/pr/7"),
                    "Test atomic fetch",
                )
            });
            let deadline = Instant::now() + Duration::from_secs(5);
            while !prepared.exists() && !worker.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            let held_ref_lock = bare.join("refs/shelldon/pr/7.lock").is_file();
            cancel.store(true, Ordering::Release);
            let result = worker.join().unwrap();
            assert!(
                prepared.is_file(),
                "fetch did not prepare its ref update: {result:?}"
            );
            assert!(
                held_ref_lock,
                "fixture must cancel while the ref lock is held"
            );
            assert_eq!(result.unwrap_err().to_string(), "PR source load cancelled");
            Ok(())
        })?;

        // Production fetch disables the test hook; no lock cleanup is needed.
        assert_eq!(repo.load(&next)?.pr.head, next.head);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn force_killed_staged_fetch_leaves_published_refs_intact_and_can_retry() -> Result<()> {
        use std::os::unix::{fs::PermissionsExt, process::CommandExt};

        let repo = LocalRepo::new()?;
        fs::write(repo.remote.join("edit.txt"), "previous revision\n")?;
        let first = repo.publish("Previous revision")?;
        repo.load(&first)?;
        fs::write(repo.remote.join("edit.txt"), "next revision\n")?;
        let next = repo.publish("Next revision")?;
        repo.git(&["update-ref", "refs/heads/main", &next.head])?;

        let bare = repo.checkout().with_file_name("git");
        let refs = bare.join("refs/shelldon");
        let old_base = fetched_oid(&bare, "refs/shelldon/base/7", "Read previous base")?;
        let foreign_lock = refs.join("base/7.lock");
        fs::write(&foreign_lock, "existing lock")?;
        let hooks = repo.root.join("test-hooks");
        let prepared = repo.root.join("staged-transaction-prepared");
        fs::create_dir(&hooks)?;
        let hook = hooks.join("reference-transaction");
        fs::write(
            &hook,
            "#!/bin/sh\nif [ \"$1\" = prepared ]; then\n\
             printf 'prepared\\n' > \"$TEST_PREPARED_MARKER\"\n\
             exec sleep 30\nfi\n",
        )?;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o700))?;
        let cancel = AtomicBool::new(false);
        let origin = repo.remote.to_str().unwrap();
        let staged = || {
            fs::read_dir(&refs)
                .unwrap()
                .map(|entry| entry.unwrap())
                .find(|entry| entry.file_name().to_string_lossy().starts_with("fetch-"))
        };
        let fetch = |transfer: &mut dyn FnMut(&mut Command) -> Result<()>| {
            fetch_revision_staged(&bare, 7, Some("main"), origin, &cancel, transfer)
        };
        let failure = fetch(&mut |command| {
            // Run the exact production fetch, but stall after Git acquires
            // its locks and kill without the Unix runner's SIGTERM grace.
            let stage = staged().context("Missing fetch staging directory")?.path();
            let mut test = Command::new(command.get_program());
            for (key, value) in command.get_envs() {
                if let Some(value) = value {
                    test.env(key, value);
                } else {
                    test.env_remove(key);
                }
            }
            for arg in command.get_args() {
                if arg == "fetch" {
                    test.arg("-c")
                        .arg(format!("core.hooksPath={}", hooks.display()));
                }
                test.arg(arg);
            }
            let mut child = test
                .env("TEST_PREPARED_MARKER", &prepared)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .process_group(0)
                .spawn()?;
            let deadline = Instant::now() + Duration::from_secs(5);
            let phase = loop {
                if prepared.is_file() || Instant::now() >= deadline {
                    break Ok(());
                }
                match network_child_exited(&mut child) {
                    Ok(false) => std::thread::sleep(Duration::from_millis(10)),
                    outcome => break outcome.map(drop),
                }
            };
            // SAFETY: the unreaped leader still reserves this process group ID.
            unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
            let output = child.wait_with_output()?;
            phase?;
            ensure!(
                prepared.is_file()
                    && stage.join("head.lock").is_file()
                    && stage.join("base.lock").is_file(),
                "fetch did not leave both staged locks after hard kill: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            cancel.store(true, Ordering::Release);
            check_source_cancel(&cancel)
        });
        assert_eq!(failure.unwrap_err().to_string(), "PR source load cancelled");
        assert!(staged().is_none());
        assert_eq!(fs::read_to_string(&foreign_lock)?, "existing lock");
        assert_eq!(
            fetched_oid(&bare, "refs/shelldon/pr/7", "Read head")?,
            first.head
        );
        assert_eq!(
            fetched_oid(&bare, "refs/shelldon/base/7", "Read base")?,
            old_base
        );

        // An unrelated lock also makes publication fail atomically. Only the
        // fixture can remove it; a clean retry then publishes both new refs.
        cancel.store(false, Ordering::Release);
        let mut transfer = |command: &mut Command| {
            Network {
                directory: &repo.root,
                cancel: &cancel,
            }
            .run(command, "Fetch test PR")
            .map(drop)
        };
        assert!(
            fetch(&mut transfer)
                .unwrap_err()
                .to_string()
                .contains("Publish fetched PR refs")
        );
        assert_eq!(fs::read_to_string(&foreign_lock)?, "existing lock");
        assert_eq!(
            fetched_oid(&bare, "refs/shelldon/pr/7", "Read head")?,
            first.head
        );
        fs::remove_file(foreign_lock)?;
        let cancelled = fetch(&mut |command| {
            transfer(command)?;
            cancel.store(true, Ordering::Release);
            Ok(())
        });
        assert_eq!(
            cancelled.unwrap_err().to_string(),
            "PR source load cancelled"
        );
        assert_eq!(
            fetched_oid(&bare, "refs/shelldon/pr/7", "Read head")?,
            first.head
        );
        assert_eq!(
            fetched_oid(&bare, "refs/shelldon/base/7", "Read base")?,
            old_base
        );
        cancel.store(false, Ordering::Release);
        assert_eq!(
            fetch(&mut transfer)?,
            (next.head.clone(), Some(next.head.clone()))
        );
        assert_eq!(
            fetched_oid(&bare, "refs/shelldon/pr/7", "Read head")?,
            next.head
        );
        assert_eq!(
            fetched_oid(&bare, "refs/shelldon/base/7", "Read base")?,
            next.head
        );
        assert!(staged().is_none());
        Ok(())
    }

    #[test]
    fn cancellation_during_diff_load_preserves_existing_checkout() -> Result<()> {
        let repo = LocalRepo::new()?;
        fs::write(repo.remote.join("edit.txt"), "previous revision\n")?;
        let previous = repo.publish("Previous revision")?;
        repo.load(&previous)?;
        fs::write(repo.remote.join("edit.txt"), "new revision\n")?;
        let next = Pr {
            state: "CLOSED".into(),
            ..repo.publish("New revision")?
        };
        let base = git_oid(repo.git(&["merge-base", "main", &next.head])?)?;
        let recorded = repo.git(&["diff", "--no-color", &base, &next.head, "--"])?;
        let cancel = AtomicBool::new(false);
        let err = load_source_at(
            &repo.root,
            &repo.key,
            repo.remote.to_str().unwrap(),
            &cancel,
            |_| Ok(next.clone()),
            |_| {
                cancel.store(true, Ordering::Release);
                Ok(recorded.clone())
            },
        )
        .unwrap_err();
        assert_eq!(err.to_string(), "PR source load cancelled");
        assert_eq!(
            fs::read_to_string(repo.checkout().join("edit.txt"))?,
            "previous revision\n"
        );
        Ok(())
    }

    fn assert_details_refresh(
        previous: Snapshot,
        next: Snapshot,
        previous_details: &[&str],
        next_details: &[&str],
    ) -> Result<()> {
        use crate::model::ReviewState;

        assert_eq!(previous.files.len(), 1);
        assert_eq!(next.files.len(), 1);
        assert_eq!(previous.files[0].hunks, next.files[0].hunks);
        assert_eq!(previous.files[0].details, previous_details);
        assert_eq!(next.files[0].details, next_details);
        let mut equivalent_head = next.clone();
        equivalent_head.pr.head = previous.pr.head.clone();
        assert!(!previous.same_revision(&equivalent_head));
        if !previous_details.is_empty() {
            assert_eq!(
                serde_json::to_value(&previous.files[0])?["details"],
                serde_json::json!(previous_details)
            );
        }
        if !next_details.is_empty() {
            assert_eq!(
                serde_json::to_value(&next.files[0])?["details"],
                serde_json::json!(next_details)
            );
        }
        let anchor = previous.hunk_anchor(0, 0).unwrap();
        let mut review = ReviewState::new(previous);
        review.set_understood(anchor, true)?;
        let marked = review.progress();
        assert!(marked.is_complete());
        review.refresh(next)?;
        assert_eq!(review.progress().marked, 0);
        assert_eq!(review.progress().total, marked.total);
        Ok(())
    }

    #[test]
    fn eof_only_refresh_updates_details_without_counting_extra_rows() -> Result<()> {
        let repo = LocalRepo::new()?;
        let file = repo.remote.join("edit.txt");
        fs::write(&file, "unchanged\nold\ndifferent")?;
        let before = repo.load(&repo.publish("File without trailing newline")?)?;
        fs::write(&file, "unchanged\nold\ndifferent\n")?;
        let after = repo.load(&repo.publish("Add trailing newline only")?)?;
        assert_eq!(before.files[0].hunks[0].lines.len(), 4);
        assert_details_refresh(
            before,
            after,
            &["No newline at end of new file (line 3)"],
            &[],
        )
    }

    #[cfg(unix)]
    #[test]
    fn mode_only_refresh_updates_details_and_clears_stale_understanding() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;

        let repo = LocalRepo::new()?;
        let file = repo.remote.join("edit.txt");
        fs::write(&file, "unchanged\nold\ndifferent\n")?;
        let before = repo.load(&repo.publish("Change file contents")?)?;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755))?;
        let after = repo.load(&repo.publish("Make executable without changing contents")?)?;
        assert_details_refresh(before, after, &[], &["File mode 100644 -> 100755"])
    }

    #[test]
    fn local_git_retries_a_racing_revision_and_refreshes_only_when_clean() -> Result<()> {
        let repo = LocalRepo::new()?;
        fs::write(repo.remote.join("edit.txt"), "first revision\n")?;
        let previous = repo.publish("First PR revision")?;
        repo.load(&previous)?;
        fs::write(repo.remote.join("edit.txt"), "second revision\n")?;
        let next = repo.publish("Second PR revision")?;
        let checkout = repo.checkout();

        fs::write(checkout.join("edit.txt"), "local change\n")?;
        let err = repo.load(&next).unwrap_err();
        assert!(err.to_string().contains("dirty worktree"));
        assert_eq!(
            fs::read_to_string(checkout.join("edit.txt"))?,
            "local change\n"
        );
        fs::write(checkout.join("edit.txt"), "first revision\n")?;
        fs::write(checkout.join("untracked"), "another local change\n")?;
        assert!(
            repo.load(&next)
                .unwrap_err()
                .to_string()
                .contains("dirty worktree")
        );
        fs::remove_file(checkout.join("untracked"))?;

        assert!(
            repo.load(&previous)
                .unwrap_err()
                .to_string()
                .contains("head changed")
        );
        assert_eq!(
            fs::read_to_string(checkout.join("edit.txt"))?,
            "first revision\n"
        );
        let mut queries = [&previous, &next].into_iter();
        let snapshot = load_open_at(&repo.root, &repo.key, repo.remote.to_str().unwrap(), || {
            Ok(queries.next().unwrap().clone())
        })?;
        assert_eq!(snapshot.pr.head, next.head);
        assert_eq!(
            fs::read_to_string(checkout.join("edit.txt"))?,
            "second revision\n"
        );
        Ok(())
    }

    #[test]
    fn local_git_refuses_unrelated_checkouts_and_wrong_origin() -> Result<()> {
        let repo = LocalRepo::new()?;
        fs::write(repo.remote.join("edit.txt"), "PR change\n")?;
        let pr = repo.publish("Initial PR revision")?;
        let checkout = repo.checkout();
        ensure_data_dir_at(&repo.root)?;
        fs::create_dir_all(&checkout)?;
        fs::write(checkout.join("precious"), "keep me")?;
        assert!(
            repo.load(&pr)
                .unwrap_err()
                .to_string()
                .contains("unrelated worktree")
        );
        assert_eq!(fs::read_to_string(checkout.join("precious"))?, "keep me");
        fs::remove_dir_all(&checkout)?;
        repo.load(&pr)?;
        let other = checkout.with_file_name("pr-8");
        fs::create_dir(&other)?;
        fs::copy(checkout.join(".git"), other.join(".git"))?;
        let bare = checkout.with_file_name("git");
        assert!(
            pin_worktree(&bare, &other, &pr.head, &AtomicBool::new(false))
                .unwrap_err()
                .to_string()
                .contains("registered elsewhere")
        );
        assert!(
            ensure_bare(&bare, "https://github.com/wrong/repo.git")
                .unwrap_err()
                .to_string()
                .contains("Unexpected repository origin")
        );
        Ok(())
    }

    #[test]
    fn local_git_shares_bare_repo_across_concurrent_pr_loads() -> Result<()> {
        let repo = LocalRepo::new()?;
        fs::write(repo.remote.join("edit.txt"), "first PR\n")?;
        let first = repo.publish("First PR")?;
        fs::write(repo.remote.join("edit.txt"), "other PR\n")?;
        let second_head = repo.commit("Other PR")?;
        repo.git(&["update-ref", "refs/pull/8/head", &second_head])?;
        let second = Pr {
            key: parse_pr("octo/repo#8")?,
            head: second_head,
            ..first.clone()
        };
        std::thread::scope(|scope| -> Result<()> {
            let first_job = scope.spawn(|| repo.load(&first));
            let second_job = scope.spawn(|| {
                load_open_at(
                    &repo.root,
                    &second.key,
                    repo.remote.to_str().unwrap(),
                    || Ok(second.clone()),
                )
            });
            assert_eq!(first_job.join().unwrap()?.pr.head, first.head);
            assert_eq!(second_job.join().unwrap()?.pr.head, second.head);
            Ok(())
        })?;
        let checkout = repo.checkout();
        assert_eq!(fs::read_to_string(checkout.join("edit.txt"))?, "first PR\n");
        assert_eq!(
            fs::read_to_string(checkout.with_file_name("pr-8").join("edit.txt"))?,
            "other PR\n"
        );
        Ok(())
    }

    #[test]
    fn local_git_serializes_same_pr_before_metadata_through_checkout() -> Result<()> {
        use std::{sync::mpsc, time::Duration};

        let repo = LocalRepo::new()?;
        fs::write(repo.remote.join("edit.txt"), "first revision\n")?;
        let first = repo.publish("First PR revision")?;
        fs::write(repo.remote.join("edit.txt"), "newer revision\n")?;
        let second = Pr {
            head: repo.commit("Newer revision")?,
            ..first.clone()
        };
        let origin = repo.remote.to_str().unwrap();
        std::thread::scope(|scope| -> Result<()> {
            let (first_entered, first_stalled) = mpsc::channel();
            let (release_first, release) = mpsc::channel();
            let (second_starting, second_started) = mpsc::channel();
            let (second_entered, second_metadata) = mpsc::channel();
            let (root, key) = (&repo.root, &repo.key);
            let first = &first;
            let old_job = scope.spawn(move || {
                load_open_at(root, key, origin, || {
                    first_entered.send(())?;
                    release.recv()?;
                    Ok(first.clone())
                })
            });
            first_stalled.recv_timeout(Duration::from_secs(5))?;
            let (repo, second) = (&repo, &second);
            let new_job = scope.spawn(move || {
                second_starting.send(())?;
                load_open_at(root, key, origin, || {
                    second_entered.send(())?;
                    assert_eq!(
                        fs::read_to_string(repo.checkout().join("edit.txt"))?,
                        "first revision\n"
                    );
                    repo.git(&["update-ref", "refs/pull/7/head", &second.head])?;
                    Ok(second.clone())
                })
            });
            second_started.recv_timeout(Duration::from_secs(5))?;
            let blocked = second_metadata.recv_timeout(Duration::from_millis(100));
            release_first.send(())?;
            assert_eq!(blocked, Err(mpsc::RecvTimeoutError::Timeout));
            assert_eq!(old_job.join().unwrap()?.pr.head, first.head);
            assert_eq!(new_job.join().unwrap()?.pr.head, second.head);
            Ok(())
        })?;
        assert_eq!(
            fs::read_to_string(repo.checkout().join("edit.txt"))?,
            "newer revision\n"
        );
        Ok(())
    }

    #[test]
    fn cancelled_old_load_acquiring_the_lock_last_does_not_touch_checkout() -> Result<()> {
        use std::{sync::mpsc, time::Duration};

        let repo = LocalRepo::new()?;
        fs::write(repo.remote.join("edit.txt"), "older revision\n")?;
        let older = repo.publish("Older revision")?;
        repo.load(&older)?;
        fs::write(repo.remote.join("edit.txt"), "newer revision\n")?;
        let newer = repo.publish("Newer revision")?;
        let cancel = AtomicBool::new(false);
        let origin = repo.remote.to_str().unwrap();
        std::thread::scope(|scope| -> Result<()> {
            let (new_has_lock, wait_for_lock) = mpsc::channel();
            let (release_new, wait_for_release) = mpsc::channel();
            let (root, key, newer) = (&repo.root, &repo.key, &newer);
            let reopened = scope.spawn(move || {
                load_open_at(root, key, origin, || {
                    new_has_lock.send(())?;
                    wait_for_release.recv()?;
                    Ok(newer.clone())
                })
            });
            wait_for_lock.recv_timeout(Duration::from_secs(5))?;

            let (old_starting, wait_for_old) = mpsc::channel();
            let cancel = &cancel;
            let dropped = scope.spawn(move || {
                old_starting.send(())?;
                load_source_at(
                    root,
                    key,
                    origin,
                    cancel,
                    |_| panic!("a cancelled load acquired the lock and queried metadata"),
                    |_| panic!("a cancelled load queried the recorded diff"),
                )
            });
            wait_for_old.recv_timeout(Duration::from_secs(5))?;
            cancel.store(true, Ordering::Release);
            release_new.send(())?;
            assert_eq!(reopened.join().unwrap()?.pr.head, newer.head);
            let err = dropped.join().unwrap().unwrap_err();
            assert_eq!(err.to_string(), "PR source load cancelled");
            Ok(())
        })?;
        assert_eq!(
            fs::read_to_string(repo.checkout().join("edit.txt"))?,
            "newer revision\n"
        );
        Ok(())
    }

    #[test]
    fn local_git_does_not_overwrite_ignored_files() -> Result<()> {
        let repo = LocalRepo::new()?;
        fs::write(repo.remote.join(".gitignore"), "ignored.txt\n")?;
        let first = repo.publish("Ignore local data")?;
        repo.load(&first)?;
        let checkout = repo.checkout();
        fs::write(checkout.join("ignored.txt"), "local data")?;
        fs::write(
            repo.remote.join("ignored.txt"),
            "tracked in the next revision",
        )?;
        repo.git(&["add", "-f", "ignored.txt"])?;
        let next = repo.publish("Override ignore rule for a now-tracked file")?;
        assert!(repo.load(&next).is_err());
        assert_eq!(
            fs::read_to_string(checkout.join("ignored.txt"))?,
            "local data"
        );
        Ok(())
    }
}
