//! Read-only access to tracked source at a locally loaded PR revision.

use super::{
    bare_git, data_dir, entry, git_cli_path, git_line, git_oid, is_oid, output, private_data_dir,
    repository_dir,
};
use crate::model::PrKey;
use anyhow::{Context, Result, bail, ensure};
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{ChildStdout, Command, Stdio};

const MAX_PATH: usize = 4096;
const MAX_QUERY: usize = 1024;
const MAX_RESULTS: usize = 100;
const MAX_OUTPUT: usize = 64 * 1024;
const MAX_LINE: usize = 2048;
const BINARY_SAMPLE: u64 = 8000;

/// A view of one commit's tree in Shelldon's private bare repository.
///
/// Paths are literal, slash-separated paths relative to the tree. Symlinks and
/// submodules are visible in listings but cannot be read or traversed.
#[derive(Debug)]
pub struct Source {
    bare: PathBuf,
    tree: String,
}

impl Source {
    /// Open an existing local snapshot. Neither the PR ref nor its checkout
    /// determines what gets read, and no fetch or checkout is performed.
    pub fn open(key: &PrKey, head: &str) -> Result<Self> {
        Self::open_at(&data_dir(), key, head)
    }

    pub(super) fn open_at(root: &Path, key: &PrKey, head: &str) -> Result<Self> {
        ensure!(is_oid(head), "Expected a full PR head commit ID");
        let (owner, name) = super::validate_key(key)?;
        let root = private_data_dir(&root.components().collect::<PathBuf>())?;
        let repo = repository_dir(&root, owner, name);
        let bare = repo.join("git");
        for dir in [
            root.join("repositories"),
            repo.parent()
                .context("Missing repository owner")?
                .to_owned(),
            repo,
            bare.clone(),
        ] {
            ensure!(
                entry(&dir)?.is_some_and(|info| info.is_dir()),
                "No local Shelldon repository at {}",
                dir.display()
            );
        }
        check_layout(&bare)?;
        let mut command = source_git(&bare)?;
        let is_bare = super::run(
            command.args(["rev-parse", "--is-bare-repository"]),
            "Verify local bare repository",
        )?;
        ensure!(
            git_line(&is_bare) == Some(b"true"),
            "Not a bare Shelldon repository"
        );

        let format = super::run(
            source_git(&bare)?.args(["rev-parse", "--show-object-format"]),
            "Check local Git object format",
        )?;
        let oid_len = match git_line(&format) {
            Some(b"sha1") => 40,
            Some(b"sha256") => 64,
            _ => bail!("Unsupported local Git object format"),
        };
        ensure!(head.len() == oid_len, "Expected a full PR head commit ID");
        let head = head.to_ascii_lowercase();
        let kind = super::run(
            source_git(&bare)?.args(["cat-file", "-t", &head]),
            "Read PR head from local Git objects",
        )?;
        ensure!(
            git_line(&kind) == Some(b"commit"),
            "The PR head is not a commit"
        );
        let tree = git_oid(super::run(
            source_git(&bare)?.args([
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{head}^{{tree}}"),
            ]),
            "Resolve the PR head's tree",
        )?)?;
        ensure!(tree.len() == oid_len, "Invalid PR head tree ID");
        Ok(Self { bare, tree })
    }

    /// List immediate children. Use `""` or `"."` for the root and a
    /// zero-based result offset to continue a truncated page.
    pub fn list(&self, path: &str, offset: usize, limit: usize) -> Result<String> {
        let mut page = Page::new(limit)?;
        let path = normalized_path(path)?;
        let (kind, oid) = self.lookup(path)?;
        ensure!(kind == Kind::Directory, "Not a tracked directory: {path}");

        let mut skipped = false;
        let mut position = 0;
        self.visit_tree(&oid, None, |item| {
            let Some(child) = item.path.filter(|child| {
                !child.contains('/')
                    && valid_component(child)
                    && child.len() + path.len() + usize::from(!path.is_empty()) <= MAX_PATH
            }) else {
                skipped = true;
                return false;
            };
            let index = position;
            position += 1;
            index >= offset
                && page.push(
                    &format!("{}\t{}", item.kind.label(), join_path(path, child)),
                    index,
                )
        })?;
        let mut result = page.finish("No directory entries at this offset.", "offset");
        if skipped {
            result.push_str("[Some paths could not be represented as supported relative paths.]\n");
        }
        Ok(result)
    }

    /// Read numbered lines of a tracked text file, starting at line `1` or
    /// later. Very long lines are clipped and marked as truncated.
    pub fn read(&self, path: &str, line: usize, limit: usize) -> Result<String> {
        ensure!(line > 0, "Start line must be at least 1");
        let mut page = Page::new(limit)?;
        let path = normalized_path(path)?;
        let (kind, oid) = self.lookup(path)?;
        ensure!(kind == Kind::File, "Not a regular tracked file: {path}");

        let mut command = source_git(&self.bare)?;
        stream(
            command.args(["cat-file", "blob", &oid]),
            "Read tracked file",
            false,
            |reader| {
                // Like Git's binary detection, sample the start of the blob for
                // NUL bytes. Replay the sample when consuming the stream.
                let mut sample = Vec::new();
                reader.take(BINARY_SAMPLE).read_to_end(&mut sample)?;
                ensure!(!sample.contains(&0), "Binary file: {path}");
                let mut reader = BufReader::new(sample.as_slice().chain(reader));
                let mut bytes = Vec::new();
                let mut number = 0;
                while let Some(clipped) = record(&mut reader, b'\n', MAX_LINE, &mut bytes)? {
                    number += 1;
                    if number >= line
                        && page.push(&format!("{number}: {}", snippet(&bytes, clipped)), number)
                    {
                        return Ok(true);
                    }
                }
                Ok(false)
            },
        )?;
        Ok(page.finish("No lines at or after the requested line.", "line"))
    }

    /// Find case-sensitive literal text on matching lines in a tracked file or
    /// below a directory. Use a zero-based match offset to continue a page.
    pub fn search(&self, query: &str, path: &str, offset: usize, limit: usize) -> Result<String> {
        ensure!(
            !query.is_empty() && query.len() <= MAX_QUERY && !query.contains(['\0', '\r', '\n']),
            "Expected a nonempty single-line query of at most {MAX_QUERY} bytes"
        );
        let mut page = Page::new(limit)?;
        let path = normalized_path(path)?;
        let (kind, oid) = self.lookup(path)?;
        ensure!(
            matches!(kind, Kind::File | Kind::Directory),
            "Not a tracked file or directory: {path}"
        );

        // Search the resolved tree/blob without a pathspec. This keeps grep
        // out of unrelated subtrees and the working directory.
        let mut command = source_git(&self.bare)?;
        command.args([
            "grep",
            "--no-color",
            "--no-textconv",
            "--no-recurse-submodules",
            "--threads=1",
            "-F",
            "-I",
            "-n",
            "--column",
            "-z",
            "-e",
            query,
            &oid,
            "--",
        ]);
        let mut skipped = false;
        stream(&mut command, "Search tracked text", true, |reader| {
            let mut filename = Vec::new();
            let mut position_field = Vec::new();
            let mut bytes = Vec::new();
            let mut position = 0;
            while let Some(path_clipped) = record(reader, 0, MAX_PATH + 65, &mut filename)? {
                let number = search_position(reader, &mut position_field, "line number")?;
                let column = search_position(reader, &mut position_field, "column")?;
                let (starts_late, ends_early) =
                    search_window(reader, column - 1, query.as_bytes(), &mut bytes)?;
                let name = search_path(&filename, path_clipped, kind, &oid, path)?;
                let Some(name) = name else {
                    skipped = true;
                    continue;
                };
                let index = position;
                position += 1;
                let prefix = if starts_late {
                    "[line truncated] … "
                } else {
                    ""
                };
                if index >= offset
                    && page.push(
                        &format!("{name}:{number}: {prefix}{}", snippet(&bytes, ends_early)),
                        index,
                    )
                {
                    return Ok(true);
                }
            }
            Ok(false)
        })?;
        let mut result = page.finish("No text matches at this offset.", "offset");
        if skipped {
            result.push_str("[Some paths could not be represented as supported relative paths.]\n");
        }
        Ok(result)
    }

    fn lookup(&self, path: &str) -> Result<(Kind, String)> {
        if path.is_empty() {
            return Ok((Kind::Directory, self.tree.clone()));
        }
        let mut found = None;
        self.visit_tree(&self.tree, Some(path), |item| {
            if item.path == Some(path) {
                found = Some((item.kind, item.oid.to_owned()));
            }
            false
        })?;
        found.with_context(|| format!("No tracked path: {path}"))
    }

    fn visit_tree(
        &self,
        oid: &str,
        path: Option<&str>,
        mut visit: impl FnMut(TreeEntry<'_>) -> bool,
    ) -> Result<()> {
        let mut command = source_git(&self.bare)?;
        command.args([
            "--literal-pathspecs",
            "ls-tree",
            "-z",
            "--full-tree",
            oid,
            "--",
        ]);
        if let Some(path) = path {
            command.arg(path);
        }
        stream(&mut command, "Inspect tracked directory", false, |reader| {
            let mut bytes = Vec::new();
            while let Some(clipped) = record(reader, 0, MAX_PATH + 80, &mut bytes)? {
                if visit(TreeEntry::parse(&bytes, clipped, self.tree.len())?) {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }
}

fn source_git(bare: &Path) -> Result<Command> {
    let mut command = bare_git(bare)?;
    command
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .args([
            "--no-pager",
            "--no-replace-objects",
            "-c",
            "advice.objectNameWarning=false",
            "-c",
            "core.attributesFile=/dev/null",
            "-c",
            "core.fsmonitor=false",
        ]);
    Ok(command)
}

// The object cache is private app-owned state, not part of the PR. Refuse Git
// layout/config redirects before a command opens the cache.
fn check_layout(bare: &Path) -> Result<()> {
    for path in ["objects", "objects/info", "objects/pack", "info", "refs"] {
        let dir = bare.join(path);
        let info = entry(&dir)?;
        ensure!(
            info.map_or(path != "objects", |info| info.is_dir()),
            "Not a real Git directory: {}",
            dir.display()
        );
    }
    for path in [
        "commondir",
        "config.worktree",
        "objects/info/alternates",
        "objects/info/http-alternates",
    ] {
        ensure!(
            entry(&bare.join(path))?.is_none(),
            "Unsupported Git repository metadata: {path}"
        );
    }
    for path in ["HEAD", "config", "packed-refs", "info/attributes"] {
        let info = entry(&bare.join(path))?;
        ensure!(
            info.as_ref().is_none_or(std::fs::Metadata::is_file),
            "Not a regular Git metadata file: {path}"
        );
        if matches!(path, "HEAD" | "config") {
            ensure!(
                info.is_some_and(|info| info.len() <= 64 * 1024),
                "Missing or oversized Git metadata: {path}"
            );
        }
    }
    let config = bare.join("config");
    // Use a deliberately nonexistent git-dir so `git config` reads only the
    // explicit file, even if Shelldon was launched inside another repository.
    let checks = output(
        source_git(&config.join("no-repository"))?
            .args(["config", "--no-includes", "--file"])
            .arg(git_cli_path(&config).as_os_str())
            .args([
                "--name-only",
                "--get-regexp",
                r"^(include(if)?\.|core\.worktree$|extensions\.worktreeconfig$)",
            ]),
        "Check local Git configuration",
    )?;
    ensure!(
        checks.status.code() == Some(1) && checks.stderr.is_empty(),
        "Unsupported local Git configuration"
    );
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Directory,
    File,
    Symlink,
    Submodule,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Directory => "dir",
            Self::File => "file",
            Self::Symlink => "symlink",
            Self::Submodule => "submodule",
        }
    }
}

struct TreeEntry<'a> {
    kind: Kind,
    oid: &'a str,
    path: Option<&'a str>,
}

impl<'a> TreeEntry<'a> {
    fn parse(bytes: &'a [u8], clipped: bool, oid_len: usize) -> Result<Self> {
        let tab = bytes
            .iter()
            .position(|&byte| byte == b'\t')
            .context("Invalid Git tree entry")?;
        let (mode, oid) = std::str::from_utf8(&bytes[..tab])?
            .rsplit_once(' ')
            .context("Missing Git tree object ID")?;
        let kind = match mode {
            "040000 tree" => Kind::Directory,
            "100644 blob" | "100755 blob" => Kind::File,
            "120000 blob" => Kind::Symlink,
            "160000 commit" => Kind::Submodule,
            _ => bail!("Unsupported Git tree entry mode"),
        };
        ensure!(
            oid.len() == oid_len && is_oid(oid),
            "Invalid Git tree object ID"
        );
        let path = (!clipped)
            .then(|| std::str::from_utf8(&bytes[tab + 1..]).ok())
            .flatten();
        Ok(Self { kind, oid, path })
    }
}

fn normalized_path(path: &str) -> Result<&str> {
    match path {
        "" | "." => Ok(""),
        path => {
            ensure!(
                path.len() <= MAX_PATH
                    && !matches!(
                        Path::new(path).components().next(),
                        Some(std::path::Component::Prefix(_))
                    )
                    && path.split('/').all(valid_component),
                "Expected a literal relative Git path without '.', '..', or '.git' components"
            );
            Ok(path)
        }
    }
}

fn valid_component(component: &str) -> bool {
    !matches!(component, "" | "." | "..")
        && !component.eq_ignore_ascii_case(".git")
        && !component.contains('\\')
        && !component.chars().any(char::is_control)
}

fn join_path(parent: &str, child: &str) -> String {
    if parent.is_empty() {
        child.to_owned()
    } else {
        format!("{parent}/{child}")
    }
}

fn search_path(
    bytes: &[u8],
    clipped: bool,
    kind: Kind,
    oid: &str,
    path: &str,
) -> Result<Option<String>> {
    if kind == Kind::File {
        ensure!(bytes == oid.as_bytes(), "Unexpected Git search object");
        return Ok(Some(path.to_owned()));
    }
    let relative = bytes
        .strip_prefix(oid.as_bytes())
        .and_then(|suffix| suffix.strip_prefix(b":"))
        .context("Unexpected Git search tree")?;
    if clipped {
        return Ok(None);
    }
    let Ok(relative) = std::str::from_utf8(relative) else {
        return Ok(None);
    };
    let full = join_path(path, relative);
    Ok((!relative.is_empty() && relative != "." && normalized_path(&full).is_ok()).then_some(full))
}

fn search_position(reader: &mut impl BufRead, bytes: &mut Vec<u8>, field: &str) -> Result<usize> {
    ensure!(
        record(reader, 0, 32, bytes)? == Some(false),
        "Invalid Git search {field}"
    );
    let position = std::str::from_utf8(bytes)?.parse()?;
    ensure!(position > 0, "Invalid Git search {field}");
    Ok(position)
}

fn search_window(
    reader: &mut impl BufRead,
    match_start: usize,
    query: &[u8],
    bytes: &mut Vec<u8>,
) -> Result<(bool, bool)> {
    // Git gives the first match's byte position. Keep the usual line prefix
    // when it contains the whole match; otherwise center a window on it.
    let context = MAX_LINE - query.len();
    let start = if match_start > context {
        match_start - context / 2
    } else {
        0
    };
    let mut skip = start;
    while skip > 0 {
        let chunk = reader.fill_buf()?;
        let len = chunk.len().min(skip);
        ensure!(
            len > 0 && !chunk[..len].contains(&b'\n'),
            "Invalid Git search column"
        );
        reader.consume(len);
        skip -= len;
    }

    let clipped = record(reader, b'\n', MAX_LINE, bytes)?.context("Incomplete Git match")?;
    ensure!(
        bytes
            .get(match_start - start..)
            .is_some_and(|tail| tail.starts_with(query)),
        "Invalid Git search column"
    );
    Ok((start > 0, clipped))
}

// The visitor returns true when it already has a page and we can stop Git
// rather than capturing or draining all remaining rows.
fn stream(
    command: &mut Command,
    action: &str,
    allow_no_matches: bool,
    visit: impl FnOnce(&mut BufReader<ChildStdout>) -> Result<bool>,
) -> Result<()> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("{action}: cannot run Git"))?;
    let mut stdout = BufReader::new(child.stdout.take().expect("piped stdout"));
    let mut stderr = child.stderr.take().expect("piped stderr");
    let diagnostics = std::thread::spawn(move || -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        stderr.by_ref().take(4096).read_to_end(&mut bytes)?;
        io::copy(&mut stderr, &mut io::sink())?;
        Ok(bytes)
    });
    let result = visit(&mut stdout);
    if !matches!(result, Ok(false)) {
        let _ = child.kill();
    }
    let status = child.wait();
    let diagnostics = diagnostics
        .join()
        .map_err(|_| anyhow::anyhow!("Cannot read Git diagnostics"))?;
    let stopped = result?;
    let status = status?;
    let diagnostics = diagnostics?;
    ensure!(
        diagnostics.is_empty()
            && (stopped || status.success() || (allow_no_matches && status.code() == Some(1))),
        "{action} ({status}): {}",
        String::from_utf8_lossy(&diagnostics).trim()
    );
    Ok(())
}

// Consume a complete delimited record, but only retain its first `cap` bytes.
// This also handles the last source line, which need not end with a newline.
fn record(
    reader: &mut impl BufRead,
    delimiter: u8,
    cap: usize,
    bytes: &mut Vec<u8>,
) -> io::Result<Option<bool>> {
    bytes.clear();
    if reader.take(cap as u64 + 1).read_until(delimiter, bytes)? == 0 {
        return Ok(None);
    }
    if bytes.last() == Some(&delimiter) {
        bytes.pop();
        return Ok(Some(false));
    }
    let clipped = bytes.len() > cap;
    if clipped {
        bytes.truncate(cap);
        reader.skip_until(delimiter)?;
    }
    Ok(Some(clipped))
}

fn snippet(bytes: &[u8], clipped: bool) -> String {
    let bytes = if clipped {
        bytes
    } else {
        bytes.strip_suffix(b"\r").unwrap_or(bytes)
    };
    let mut text = String::new();
    for ch in String::from_utf8_lossy(bytes).chars() {
        if ch != '\t' && ch.is_control() {
            text.extend(ch.escape_default());
        } else {
            text.push(ch);
        }
    }
    if clipped {
        text.push_str(" … [line truncated]");
    }
    text
}

struct Page {
    text: String,
    count: usize,
    limit: usize,
    next: Option<usize>,
}

impl Page {
    fn new(limit: usize) -> Result<Self> {
        ensure!(limit > 0, "Limit must be at least 1");
        Ok(Self {
            text: String::new(),
            count: 0,
            limit: limit.min(MAX_RESULTS),
            next: None,
        })
    }

    fn push(&mut self, row: &str, index: usize) -> bool {
        if self.count == self.limit || self.text.len() + row.len() + 1 > MAX_OUTPUT {
            self.next = Some(index);
            return true;
        }
        self.text.push_str(row);
        self.text.push('\n');
        self.count += 1;
        false
    }

    fn finish(mut self, empty: &str, cursor: &str) -> String {
        if let Some(next) = self.next {
            self.text
                .push_str(&format!("[Results truncated; next {cursor}: {next}.]\n"));
        } else if self.text.is_empty() {
            self.text.push_str(empty);
            self.text.push('\n');
        }
        self.text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_window_keeps_a_match_across_reader_buffers() -> Result<()> {
        let prefix = "x".repeat(MAX_LINE + 1);
        let query = "needle élément";
        let input = format!("{prefix}{query} after\nnext line\n");
        let mut reader = BufReader::with_capacity(3, input.as_bytes());
        let mut bytes = Vec::new();
        assert_eq!(
            search_window(&mut reader, prefix.len(), query.as_bytes(), &mut bytes)?,
            (true, false)
        );
        assert!(bytes.len() <= MAX_LINE);
        assert!(bytes.ends_with(format!("{query} after").as_bytes()));
        assert_eq!(
            record(&mut reader, b'\n', MAX_LINE, &mut bytes)?,
            Some(false)
        );
        assert_eq!(bytes, b"next line");
        Ok(())
    }
}
