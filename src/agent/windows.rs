use super::check_cancel;
use anyhow::{Context, Result, ensure};
use std::{
    io::{ErrorKind, Read, Write},
    process::{Command, ExitStatus, Stdio},
    sync::{atomic::AtomicBool, mpsc},
    thread,
    time::Duration,
};

const STDOUT_LIMIT: usize = 8 * 1024 * 1024;
const STDERR_LIMIT: usize = 64 * 1024;
const POLL: Duration = Duration::from_millis(10);

pub(super) fn exchange(
    mut command: Command,
    prompt: &[u8],
    cancel: &AtomicBool,
) -> Result<(ExitStatus, Vec<u8>, Vec<u8>)> {
    enum Event {
        Input(bool),
        Output(Vec<u8>),
        Diagnostics(Vec<u8>),
    }

    check_cancel(cancel)?;
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let (mut child, job) = crate::windows_process::spawn(&mut command)
        .context("Could not start the installed native CLI")?;

    thread::scope(|scope| {
        // The scope must never join a blocked worker while the job is still open.
        let job = job;
        let (mut input, mut output, mut diagnostics) = (false, Vec::new(), Vec::new());
        let mut collect = |event| match event {
            Event::Input(complete) => input = complete,
            Event::Output(bytes) => output = bytes,
            Event::Diagnostics(bytes) => diagnostics = bytes,
        };
        let (send, receive) = mpsc::channel();
        let exited = (|| -> Result<_> {
            let mut stdin = child.stdin.take().context("Missing agent stdin pipe")?;
            let stdout = child.stdout.take().context("Missing agent stdout pipe")?;
            let stderr = child.stderr.take().context("Missing agent stderr pipe")?;

            let input_done = send.clone();
            thread::Builder::new().spawn_scoped(scope, move || {
                let written = stdin.write_all(prompt);
                drop(stdin); // EOF tells both CLIs to start the turn.
                let result = match written {
                    Ok(()) => Ok(Event::Input(true)),
                    Err(error) if error.kind() == ErrorKind::BrokenPipe => Ok(Event::Input(false)),
                    Err(error) => Err(error).context("Could not write agent stdin"),
                };
                let _ = input_done.send(result);
            })?;
            let output_done = send.clone();
            thread::Builder::new().spawn_scoped(scope, move || {
                let _ = output_done.send(read_pipe(stdout, STDOUT_LIMIT, true).map(Event::Output));
            })?;
            thread::Builder::new().spawn_scoped(scope, move || {
                let _ = send.send(read_pipe(stderr, STDERR_LIMIT, false).map(Event::Diagnostics));
            })?;

            loop {
                check_cancel(cancel)?;
                if child.try_wait()?.is_some() {
                    return Ok(());
                }
                match receive.recv_timeout(POLL) {
                    Ok(event) => collect(event?),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => thread::sleep(POLL),
                }
            }
        })();

        // Also stop descendants after a normal leader exit: they can still hold any pipe open.
        // This runs even if a worker could not start, stdout overflowed, or the turn was cancelled.
        drop(job);
        let waited = child.wait();
        exited?;
        let status = waited?;
        for event in receive {
            collect(event?);
        }
        check_cancel(cancel)?;
        ensure!(!status.success() || input, "CLI did not read the prompt");
        Ok((status, output, diagnostics))
    })
}

fn read_pipe(mut pipe: impl Read, limit: usize, strict: bool) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    let mut buffer = [0; 16 * 1024];
    loop {
        match pipe.read(&mut buffer) {
            Ok(0) => return Ok(data),
            Ok(count) => {
                let room = limit - data.len();
                ensure!(
                    !strict || count <= room,
                    "Agent response exceeded the output limit"
                );
                data.extend_from_slice(&buffer[..count.min(room)]);
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error).context("Could not read agent output"),
        }
    }
}

#[cfg(test)]
mod tests;
