use super::*;
use std::{
    env,
    fs::{self, OpenOptions},
    io,
    os::windows::fs::OpenOptionsExt,
    path::Path,
    process::{self, Child},
    sync::atomic::Ordering,
    time::Instant,
};

const READY_LIMIT: Duration = Duration::from_secs(5);
const FIXTURE_TIMEOUT: Duration = Duration::from_secs(15);
const IOPAYLOAD: usize = 512 * 1024;

fn fixture(mode: &str) -> Command {
    let mut command = Command::new(env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "agent::windows::tests::fixture_child",
            "--nocapture",
        ])
        .env("SHELLDON_WINDOWS_AGENT_FIXTURE", mode);
    command
}

fn wait_until(mut ready: impl FnMut() -> bool, timeout: Duration) -> bool {
    let start = Instant::now();
    while !ready() {
        if start.elapsed() >= timeout {
            return false;
        }
        thread::sleep(POLL);
    }
    true
}

fn spawn_lingering_child() -> Child {
    let child = fixture("linger")
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    assert!(wait_until(|| Path::new("ready").is_file(), READY_LIMIT));
    child
}

#[test]
fn fixture_child() {
    let Ok(mode) = env::var("SHELLDON_WINDOWS_AGENT_FIXTURE") else {
        return;
    };
    // Put a ceiling on hangs even if the exchange stops observing cancellation.
    thread::spawn(|| {
        thread::sleep(FIXTURE_TIMEOUT);
        process::exit(88);
    });

    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    match mode.as_str() {
        "io" => {
            // Both output pipes fill before the fixture reads any input.
            stdout.write_all(&vec![b'x'; IOPAYLOAD]).unwrap();
            stderr.write_all(&vec![b'y'; IOPAYLOAD]).unwrap();
            let mut prompt = Vec::new();
            io::stdin().read_to_end(&mut prompt).unwrap();
            assert_eq!(prompt, vec![b'p'; IOPAYLOAD]);
            stdout.write_all(b"received prompt").unwrap();
        }
        "overflow" => {
            // Close only the handle; the job, not the fixture, must stop the descendant.
            drop(spawn_lingering_child());
            // The reader may close the pipe as soon as it sees the overflow.
            let _ = stdout.write_all(&vec![b'x'; STDOUT_LIMIT + 1]);
            let _ = stdout.flush();
            thread::sleep(FIXTURE_TIMEOUT);
        }
        "blocked" => {
            let mut child = spawn_lingering_child();
            child.wait().unwrap();
        }
        "exit-success" => {
            let mut prompt = Vec::new();
            io::stdin().read_to_end(&mut prompt).unwrap();
            assert_eq!(prompt, b"prompt");
            drop(spawn_lingering_child());
            stdout.write_all(b"final response").unwrap();
            stderr.write_all(b"diagnostic").unwrap();
        }
        "exit-early" => {
            drop(spawn_lingering_child());
            stderr.write_all(b"early failure").unwrap();
            stderr.flush().unwrap();
            process::exit(7);
        }
        "linger" => {
            let _hold = OpenOptions::new()
                .write(true)
                .create_new(true)
                .share_mode(0)
                .open("held")
                .unwrap();
            stdout.flush().unwrap();
            fs::write("ready", "").unwrap();
            thread::sleep(FIXTURE_TIMEOUT);
        }
        _ => panic!("Unknown Windows agent fixture"),
    }
    stdout.flush().unwrap();
    stderr.flush().unwrap();
    process::exit(0);
}

fn assert_descendant_stopped(dir: &Path) {
    assert!(dir.join("ready").is_file(), "fixture descendant never ran");
    let held = dir.join("held");
    assert!(
        wait_until(
            || OpenOptions::new().write(true).open(&held).is_ok(),
            READY_LIMIT
        ),
        "fixture descendant still holds the file"
    );
}

#[test]
fn streams_prompt_and_drains_both_outputs() {
    let cancel = AtomicBool::new(false);
    let (status, stdout, stderr) =
        exchange(fixture("io"), &vec![b'p'; IOPAYLOAD], &cancel).unwrap();
    assert!(status.success(), "fixture exited with {status}");
    let output = stdout.strip_suffix(b"received prompt").unwrap();
    assert!(output.ends_with(&vec![b'x'; IOPAYLOAD]));
    assert_eq!(stderr, vec![b'y'; STDERR_LIMIT]);
}

#[test]
fn stdout_overflow_stops_the_job_without_waiting_for_exit() {
    let dir = tempfile::tempdir().unwrap();
    let mut command = fixture("overflow");
    command.current_dir(dir.path());
    let start = Instant::now();
    let error = exchange(command, b"", &AtomicBool::new(false)).unwrap_err();
    assert!(error.to_string().contains("output limit"), "{error:#}");
    assert!(start.elapsed() < FIXTURE_TIMEOUT);
    assert_descendant_stopped(dir.path());
}

#[test]
fn cancellation_stops_a_job_with_blocked_stdin() {
    let dir = tempfile::tempdir().unwrap();
    let mut command = fixture("blocked");
    command.current_dir(dir.path());
    let cancel = AtomicBool::new(false);
    let start = Instant::now();
    thread::scope(|scope| {
        scope.spawn(|| {
            let ready = wait_until(|| dir.path().join("ready").is_file(), READY_LIMIT);
            cancel.store(true, Ordering::Release);
            assert!(ready);
        });
        let error = exchange(command, &vec![b'p'; IOPAYLOAD], &cancel).unwrap_err();
        assert!(error.to_string().contains("cancelled"), "{error:#}");
    });
    assert!(start.elapsed() < FIXTURE_TIMEOUT);
    assert_descendant_stopped(dir.path());
}

#[test]
fn leader_exit_stops_descendants_holding_the_pipes() {
    for (mode, prompt, code, diagnostic) in [
        (
            "exit-success",
            b"prompt".to_vec(),
            0,
            b"diagnostic".as_slice(),
        ),
        (
            "exit-early",
            vec![b'p'; IOPAYLOAD],
            7,
            b"early failure".as_slice(),
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut command = fixture(mode);
        command.current_dir(dir.path());
        let start = Instant::now();
        let (status, stdout, stderr) = exchange(command, &prompt, &AtomicBool::new(false)).unwrap();
        assert_eq!(status.code(), Some(code));
        assert_eq!(stderr, diagnostic);
        if status.success() {
            assert!(stdout.ends_with(b"final response"));
        }
        assert!(start.elapsed() < FIXTURE_TIMEOUT);
        assert_descendant_stopped(dir.path());
    }
}
