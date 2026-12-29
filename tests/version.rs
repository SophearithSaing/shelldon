use std::{fs, process::Command};

#[test]
fn version_flags_work_without_a_display() -> anyhow::Result<()> {
    for flag in ["--version", "-V"] {
        let home = tempfile::tempdir()?;
        let output = Command::new(env!("CARGO_BIN_EXE_shelldon"))
            .arg(flag)
            .current_dir(home.path())
            .env("SHELLDON_HOME", home.path())
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .output()?;

        assert!(output.status.success(), "{flag}: {output:?}");
        assert_eq!(
            output.stdout,
            concat!("shelldon ", env!("CARGO_PKG_VERSION"), "\n").as_bytes(),
            "{flag}"
        );
        assert!(output.stderr.is_empty(), "{flag}: {output:?}");
        assert!(fs::read_dir(home.path())?.next().is_none(), "{flag}");
    }
    Ok(())
}
