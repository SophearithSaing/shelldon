use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    #[cfg(windows)]
    let mut git = {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        let path = env::var_os("PATH").unwrap_or_default();
        let exe = env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join("git.exe"))
            .find(|path| path.is_file())
            .context("Cannot find git.exe on PATH")?;
        let mut git = Command::new(exe);
        git.creation_flags(CREATE_NO_WINDOW);
        git
    };
    #[cfg(not(windows))]
    let mut git = Command::new("git");
    for (key, _) in env::vars_os().filter(|(key, _)| key.to_string_lossy().starts_with("GIT_")) {
        git.env_remove(key);
    }
    let result = git
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .output()?;
    ensure!(
        result.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(String::from_utf8(result.stdout)?)
}

fn exchange(child: &mut Child) -> Result<String> {
    const TIMEOUT: Duration = Duration::from_secs(10);
    let mut stdin = child.stdin.take().context("Missing Shelldon stdin")?;
    let mut stdout = BufReader::new(child.stdout.take().context("Missing Shelldon stdout")?);
    let (send, receive) = mpsc::channel();
    thread::Builder::new().spawn(move || {
        let mut first = String::new();
        if send
            .send(stdout.read_line(&mut first).map(|_| first))
            .is_ok()
        {
            let mut rest = String::new();
            let _ = send.send(stdout.read_to_string(&mut rest).map(|_| rest));
        }
    })?;

    stdin.write_all(
        br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}
"#,
    )?;
    let first = receive
        .recv_timeout(TIMEOUT)
        .context("Waiting for initialize reply with stdin still open")??;
    ensure!(
        first.ends_with('\n'),
        "Incomplete initialize reply: {first:?}"
    );
    let reply: Value = serde_json::from_str(&first)?;
    ensure!(
        reply["jsonrpc"] == "2.0"
            && reply["id"] == 1
            && reply["result"]["protocolVersion"] == "2024-11-05",
        "Unexpected initialize reply: {reply}"
    );

    stdin.write_all(
        br#"{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/list"}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list","arguments":{"path":".","offset":1,"limit":1}}}
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"read","arguments":{"path":"sample.txt","line":2,"limit":1}}}
{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"search","arguments":{"query":"needle [a]","path":"sample.txt"}}}
{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"read","arguments":{"path":"../outside.txt"}}}
"#,
    )?;
    drop(stdin);
    Ok(receive
        .recv_timeout(TIMEOUT)
        .context("Waiting for tool replies and stdout EOF")??)
}

#[test]
fn repository_tools_serve_mcp_over_stdio() -> Result<()> {
    let home = tempfile::tempdir()?;
    #[cfg(unix)]
    fs::set_permissions(
        home.path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )?;
    let bare = "repositories/owner-octo/repo-repo/git";
    git(home.path(), &["init", "--bare", "--template=", bare])?;
    git(home.path(), &["init", "--template=", "work"])?;
    let work = home.path().join("work");
    fs::write(work.join("earlier.txt"), "other file\n")?;
    fs::write(
        work.join("sample.txt"),
        "first line\r\nneedle [a]\r\nlast line\r\n",
    )?;
    git(&work, &["add", "."])?;
    git(&work, &["commit", "-m", "fixture"])?;
    git(
        &work,
        &["push", &format!("../{bare}"), "HEAD:refs/shelldon/pr/7"],
    )?;
    let head = git(&work, &["rev-parse", "HEAD"])?;

    let mut child = Command::new(env!("CARGO_BIN_EXE_shelldon"))
        .args(["--shelldon-repository-tools", "octo/repo", "7", head.trim()])
        .env("SHELLDON_HOME", home.path())
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let result = exchange(&mut child);
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait();
    let stdout = result?;
    let status = status?;
    ensure!(status.success(), "Shelldon exited with {status}");
    assert!(stdout.ends_with('\n'));
    let replies: Vec<Value> = stdout
        .lines()
        .map(serde_json::from_str)
        .collect::<serde_json::Result<_>>()?;
    assert_eq!(replies.len(), 5);
    for (i, reply) in replies.iter().enumerate() {
        assert_eq!(reply["jsonrpc"], "2.0");
        assert_eq!(reply["id"], i + 2);
    }
    let tools = replies[0]["result"]["tools"].as_array().unwrap();
    let names: Vec<_> = tools.iter().map(|tool| tool["name"].as_str()).collect();
    assert_eq!(names, [Some("list"), Some("read"), Some("search")]);
    let text = |i: usize| {
        let content = &replies[i]["result"]["content"][0];
        assert_eq!(content["type"], "text");
        content["text"].as_str().unwrap()
    };
    for reply in &replies[1..4] {
        assert_eq!(reply["result"]["isError"], false, "{reply}");
    }
    assert!(text(1).contains("sample.txt") && !text(1).contains("earlier.txt"));
    assert!(text(2).contains("needle [a]") && !text(2).contains("first line"));
    assert!(text(3).contains("needle [a]"));
    assert_eq!(replies[4]["result"]["isError"], true);
    assert!(!text(4).contains("outside.txt"));
    Ok(())
}
