//! Explicit, late input of the Cloudflare API token. Neither site configuration nor the environment
//! selects an executable. The operator must trust the helper and control its installation directory.

use std::{
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const MAX_TOKEN: usize = 4096;

pub(crate) enum TokenInput {
    Prompt,
    Helper(PathBuf),
}

impl TokenInput {
    /// Validate before running any site code. Resolve the trusted path once and keep only that path.
    pub(crate) fn check(&mut self, site: &Path) -> Result<(), String> {
        for name in ["CLOUDFLARE_API_TOKEN", "CF_API_TOKEN"] {
            if std::env::var_os(name).is_some() {
                return Err(format!(
                    "unset {name} when using --token-prompt or --token-helper"
                ));
            }
        }
        if let Self::Helper(path) = self {
            *path = helper_path(path, site)?;
        }
        Ok(())
    }

    pub(crate) fn read(self) -> Result<String, String> {
        match self {
            // The controlling terminal, even when stdin is the value for 'secret put'.
            Self::Prompt => {
                let value = rpassword::prompt_password("Cloudflare API token: ")
                    .map_err(|_| "cannot read the Cloudflare API token from the terminal")?;
                token(value.into_bytes())
            }
            Self::Helper(path) => from_helper(&path),
        }
    }
}

fn helper_path(path: &Path, site: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err("--token-helper requires an absolute path".into());
    }
    let path = path
        .canonicalize()
        .map_err(|_| "cannot resolve --token-helper")?;
    let site = site
        .canonicalize()
        .map_err(|_| "cannot resolve the site folder")?;
    if !path.is_file() || path.starts_with(&site) {
        return Err("--token-helper must be a trusted executable outside the site folder".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if !path
            .metadata()
            .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
        {
            return Err("--token-helper must be executable".into());
        }
    }
    // Windows Command runs .bat and .cmd through cmd.exe, even without explicit shell arguments.
    #[cfg(windows)]
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return Err("--token-helper requires an .exe on Windows".into());
    }
    Ok(path)
}

fn from_helper(path: &Path) -> Result<String, String> {
    run_helper(path, Duration::from_secs(10))
}

fn run_helper(path: &Path, timeout: Duration) -> Result<String, String> {
    let folder = path.parent().ok_or("missing --token-helper directory")?;
    // The same environment filter as other children. Never pass stdin through, log the helper's
    // diagnostics, or include its output in errors. Limit the pipe read even if the helper misbehaves.
    let mut child = hermet_build::credentials::command(path)
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "cannot start --token-helper")?;
    // A background process can inherit the pipe even after the helper exits. Conversely,
    // the helper can close stdout and keep running. Apply one deadline to both events.
    let deadline = Instant::now() + timeout;
    let stdout = child.stdout.take().expect("piped stdout");
    let result = (|| {
        let (sender, receiver) = mpsc::channel();
        // Do not join the reader on timeout: it may still be waiting for that inherited
        // pipe. The CLI exits on error without accepting partial output or retrying.
        thread::Builder::new()
            .spawn(move || {
                let mut output = Vec::new();
                let read = stdout.take((MAX_TOKEN + 3) as u64).read_to_end(&mut output);
                let _ = sender.send(read.map(|_| output));
            })
            .map_err(|_| "cannot start --token-helper reader")?;
        let expired = "--token-helper timed out waiting for exit and closed stdout";
        let output = receiver
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|e| match e {
                mpsc::RecvTimeoutError::Timeout => expired,
                mpsc::RecvTimeoutError::Disconnected => "cannot read --token-helper output",
            })?
            .map_err(|_| "cannot read --token-helper output")?;
        if output.len() > MAX_TOKEN + 2 {
            return Err("cannot read one token from --token-helper".into());
        }
        loop {
            if let Some(status) = child
                .try_wait()
                .map_err(|_| "cannot wait for --token-helper")?
            {
                if !status.success() {
                    return Err("--token-helper did not exit successfully".into());
                }
                return token(output);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(expired.into());
            }
            thread::sleep(remaining.min(Duration::from_millis(10)));
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

// Accept a single header-safe token with an optional LF or CRLF. Reject malformed output as a
// whole, including helper messages before or after a token, without printing any part of it.
fn token(mut bytes: Vec<u8>) -> Result<String, String> {
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
        if bytes.last() == Some(&b'\r') {
            bytes.pop();
        }
    }
    if bytes.is_empty() || bytes.len() > MAX_TOKEN || !bytes.iter().all(u8::is_ascii_graphic) {
        return Err(
            "expected one nonempty Cloudflare API token (up to 4096 visible ASCII characters)"
                .into(),
        );
    }
    Ok(String::from_utf8(bytes).expect("ASCII"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_bounded_token_and_no_output_in_errors() {
        for ending in ["", "\n", "\r\n"] {
            let line = format!("example-123{ending}");
            assert_eq!(token(line.into_bytes()).unwrap(), "example-123");
        }
        assert_eq!(token(vec![b't'; MAX_TOKEN]).unwrap().len(), MAX_TOKEN);
        assert!(token(vec![b't'; MAX_TOKEN + 1]).is_err());
        for line in [
            "",
            "\n",
            "example\n\n",
            "example\r",
            "example\nsecond",
            " example",
            "example value",
            "example\0",
            "example\t",
            "exampleé",
        ] {
            assert!(!token(line.as_bytes().to_vec())
                .unwrap_err()
                .contains("example"));
        }
        assert!(token(vec![0xff]).is_err());
    }

    // A native helper exercises the same pipe and process handling on Windows, macOS and Linux.
    #[test]
    fn native_helper_must_succeed_with_one_token_and_no_stdin() {
        let dir = std::env::temp_dir().join(format!("hermet token test {}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let helper = dir.join(format!("example{}", std::env::consts::EXE_SUFFIX));
        let source = dir.join("example.rs");
        std::fs::write(
            &source,
            r#"
            fn main() {
                assert_eq!(std::env::args().count(), 1);
                assert!(std::env::var_os("CF_API_TOKEN").is_none());
                assert_eq!(std::io::stdin().read_line(&mut String::new()).unwrap(), 0);
                let mode = std::fs::read_to_string("mode").unwrap();
                eprintln!("private diagnostics");
                if mode == "too much" {
                    print!("{}", "x".repeat(200_000));
                }
                println!("example-value");
                if mode == "error" {
                    std::process::exit(1);
                }
            }
        "#,
        )
        .unwrap();
        assert!(hermet_build::credentials::command("rustc")
            .arg(&source)
            .arg("-o")
            .arg(&helper)
            .status()
            .unwrap()
            .success());
        let path = helper_path(&helper, &std::env::current_dir().unwrap()).unwrap();
        for mode in ["ok", "error", "too much"] {
            std::fs::write(dir.join("mode"), mode).unwrap();
            let result = from_helper(&path);
            if mode == "ok" {
                assert_eq!(result.unwrap(), "example-value");
            } else {
                let message = result.unwrap_err();
                assert!(
                    !message.contains("example-value") && !message.contains("private diagnostics")
                );
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn helper_deadline_covers_inherited_stdout_and_exit_after_eof() {
        use std::os::unix::fs::PermissionsExt;
        let dir =
            std::env::temp_dir().join(format!("hermet-helper-timeout-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let helper = dir.join("helper");
        for script in ["sleep 4 &", "exec 1>&-; exec sleep 4"] {
            std::fs::write(
                &helper,
                format!("#!/bin/sh\necho example-value\n{script}\n"),
            )
            .unwrap();
            std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
            let start = Instant::now();
            let message = run_helper(&helper, Duration::from_millis(500)).unwrap_err();
            assert!(message.contains("timed out") && !message.contains("example-value"));
            assert!(start.elapsed() < Duration::from_secs(3));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn helper_must_resolve_outside_site() {
        let site = std::env::current_dir().unwrap();
        assert!(helper_path(Path::new("relative"), &site).is_err());
        assert!(helper_path(&site.join("Cargo.toml"), &site).is_err());
        assert!(helper_path(&site, &site).is_err());
    }
}
