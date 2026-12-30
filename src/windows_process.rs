use anyhow::{Context, Result, ensure};
use std::{
    env,
    ffi::OsStr,
    io,
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::{ChildExt, CommandExt},
    },
    process::{Child, Command},
    ptr,
};
use windows_sys::Win32::System::{
    JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    },
    Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED, ResumeThread},
};

/// Resolve a bare CLI name without the current-directory or batch-file fallback.
pub(crate) fn command(name: &str) -> Result<Command> {
    command_on_path(name, &env::var_os("PATH").unwrap_or_default())
}

fn command_on_path(name: &str, path: &OsStr) -> Result<Command> {
    ensure!(
        !name.is_empty()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')),
        "Expected a bare CLI name, got {name:?}"
    );
    let filename = format!("{name}.exe");
    let program = env::split_paths(path)
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join(&filename))
        .find(|candidate| candidate.is_file())
        .with_context(|| {
            format!("Install the native {filename} CLI and add its directory to PATH")
        })?;
    let mut command = Command::new(program);
    command.creation_flags(CREATE_NO_WINDOW);
    Ok(command)
}

/// Spawn a child in a private job. Drop the job handle on cancellation or after
/// the child exits to terminate any processes still in the job.
pub(crate) fn spawn(command: &mut Command) -> io::Result<(Child, OwnedHandle)> {
    // SAFETY: Null attributes and name request a noninheritable, unnamed job.
    let job = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
    if job.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: The successful call returned a new handle owned by this function.
    let job = unsafe { OwnedHandle::from_raw_handle(job) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: The handle is live and the pointer and size describe the requested info type.
    if unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }

    // Assign the child before it can run or start descendants.
    let mut child = command
        .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
        .spawn()?;
    let started = (|| {
        // SAFETY: Both handles are live and owned by job and child, respectively.
        if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: The live primary thread handle is borrowed from child.
        match unsafe { ResumeThread(child.main_thread_handle().as_raw_handle()) } {
            1 => Ok(()),
            u32::MAX => Err(io::Error::last_os_error()),
            _ => Err(io::Error::other("Unexpected child thread suspend count")),
        }
    })();
    if let Err(error) = started {
        // Assignment may have failed, so killing the job alone is not enough.
        let _ = child.kill();
        drop(job);
        let _ = child.wait();
        return Err(error);
    }
    Ok((child, job))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn cli_lookup_uses_only_native_exes_in_absolute_path_entries() -> Result<()> {
        // Use a directory under the working directory to test a relative path
        // that would actually resolve, without changing the test process's cwd.
        let cwd = env::current_dir()?;
        let temp = tempfile::tempdir_in(&cwd)?;
        let shims = temp.path().join("shims");
        let bin = temp.path().join("bin with spaces");
        fs::create_dir(&shims)?;
        fs::create_dir(&bin)?;
        for shim in ["gh.cmd", "gh.bat", "gh.com", "gh"] {
            fs::write(shims.join(shim), "")?;
        }
        let program = bin.join("gh.exe");
        fs::write(&program, "")?;

        let relative = bin.strip_prefix(&cwd)?;
        let path = env::join_paths([shims.as_path(), relative])?;
        let error = command_on_path("gh", &path).unwrap_err().to_string();
        assert!(
            error.contains("gh.exe") && error.contains("PATH"),
            "{error}"
        );
        let path = env::join_paths([shims.as_path(), relative, bin.as_path()])?;
        assert_eq!(
            command_on_path("gh", &path)?.get_program(),
            program.as_os_str()
        );
        Ok(())
    }
}
