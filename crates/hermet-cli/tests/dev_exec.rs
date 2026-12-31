//! `hermet dev exec` (Issue #253): the site is started, the command run against it, both stopped, and the exit status is
//! the command's. With stand-ins for worker-build and workerd (`dev_site`). examples/queue runs it with the real ones.
#![cfg(unix)]

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

mod dev_site;
mod free_port;
use dev_site::{setup_site, wait_for_log, ChildGuard, TempDir};
use free_port::free_port;

struct Site {
    root: TempDir,
    dir: PathBuf,
    workerd: PathBuf,
    path: std::ffi::OsString,
}

impl Site {
    fn new(tag: &str) -> Site {
        let (root, dir, workerd, path) = setup_site(tag);
        Site {
            root,
            dir,
            workerd,
            path,
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_hermet"));
        command
            .args(["dev", "exec"])
            .args(args)
            .current_dir(&self.dir)
            .stdin(Stdio::null());
        command
            .env("PATH", &self.path)
            .env("HERMET_WORKERD_BIN", &self.workerd)
            .env("FAKE_WORKERD_PIDS", self.pids());
        command
    }

    /// Runs `hermet dev exec` to its end: its exit status, and what it printed.
    fn exec(&self, args: &[&str]) -> (Option<i32>, String) {
        let Output {
            status,
            stdout,
            stderr,
        } = self.command(args).output().unwrap();
        (
            status.code(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&stdout),
                String::from_utf8_lossy(&stderr)
            ),
        )
    }

    fn pids(&self) -> PathBuf {
        self.root.0.join("workerd.pids")
    }

    /// No workerd of this site is left, and nothing says how to reach one.
    fn assert_stopped(&self, workerds: usize) {
        let pids = fs::read_to_string(self.pids()).unwrap_or_default();
        assert_eq!(pids.lines().count(), workerds, "{pids}");
        for line in pids.lines() {
            assert_gone(line.split(' ').next().unwrap());
        }
        assert!(!self.dir.join(".hermet/dev/default/admin.json").exists());
    }
}

/// The process is not there, or has ended and waits to be collected.
fn assert_gone(pid: &str) {
    let out = Command::new("ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .unwrap();
    let state = String::from_utf8_lossy(&out.stdout).trim().to_string();
    assert!(
        state.is_empty() || state.starts_with('Z'),
        "process {pid} is still there ({state})"
    );
}

/// The site answers when the command starts, at the address the command is given. Its status 0 is the status.
#[test]
fn a_command_that_succeeds() {
    let site = Site::new("exec-succeeds");
    let test = r#"require("node:http").get(process.env.HERMET_DEV_URL, { agent: false }, async (answer) => {
  const text = (await answer.toArray()).join("");
  require("node:assert").equal(answer.statusCode, 200);
  console.log("the command got", text.trim().split("\n").at(-1), "in mode", process.env.HERMET_MODE);
})"#;
    let (code, out) = site.exec(&["--", "node", "-e", test]);
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains("the command got export default {}; // v1 in mode default"),
        "{out}"
    );
    // What the site logged is kept out of the command's output, and is in the file
    assert!(!out.contains("fake-workerd: POST"), "{out}");
    assert!(
        fs::read_to_string(site.dir.join(".hermet/dev/default/exec.log"))
            .unwrap()
            .contains("fake-workerd: POST /ready")
    );
    site.assert_stopped(1);

    // The build in place, on a port that is named; what follows the first -- is the command's
    let port = free_port().to_string();
    let (code, out) = site.exec(&[
        "--no-build",
        "--port",
        &port,
        "--",
        "sh",
        "-c",
        "echo \"$HERMET_DEV_URL $*\"",
        "sh",
        "--",
        "--fresh",
    ]);
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains(&format!("\nhttp://127.0.0.1:{port} -- --fresh\n")),
        "{out}"
    );
    site.assert_stopped(2);
}

#[test]
fn a_command_that_fails() {
    let site = Site::new("exec-fails");
    let (code, out) = site.exec(&["--", "sh", "-c", "echo from the command; exit 7"]);
    assert_eq!(code, Some(7), "{out}");
    // What the site logged follows the command's output
    let (command, log) = (
        out.find("from the command\n").unwrap(),
        out.find("fake-workerd: POST /ready").unwrap(),
    );
    assert!(command < log, "{out}");
    site.assert_stopped(1);

    // Ended by a signal, and one that cannot be started: as a shell says them
    let (code, out) = site.exec(&["--no-build", "--", "sh", "-c", "kill -9 $$"]);
    assert_eq!(code, Some(137), "{out}");
    let (code, out) = site.exec(&["--no-build", "--", "no-such-command-here"]);
    assert_eq!(code, Some(127), "{out}");
    assert!(out.contains("cannot start no-such-command-here"), "{out}");
    site.assert_stopped(3);
}

/// The command is not run against a site that does not build, or that does not become ready.
#[test]
fn a_site_that_does_not_start() {
    let site = Site::new("exec-no-site");
    let ran = site.root.0.join("ran");
    let command = ["--", "touch", ran.to_str().unwrap()];
    fs::write(site.dir.join("src/version.txt"), "fail-build\n").unwrap();
    let (code, out) = site.exec(&command);
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("told to fail") && out.contains("The command was not run"),
        "{out}"
    );
    site.assert_stopped(0);

    fs::write(site.dir.join("src/version.txt"), "fail-startup\n").unwrap();
    let (code, out) = site.exec(&command);
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("simulated workerd startup failure")
            && out.contains("The command was not run"),
        "{out}"
    );
    site.assert_stopped(1);
    assert!(!ran.exists());
}

/// Told to stop, it leaves nothing running: not the command, not what the command started, not workerd.
fn stopped_by(signal: &str, status: i32) {
    let site = Site::new(&format!("exec-{signal}"));
    let log = site.root.0.join("exec.out");
    let out = fs::File::create(&log).unwrap();
    // A command that ignores SIGINT, as one started in the background of a script does, with a process under it
    let script = "trap '' INT; sleep 600 & echo \"started $$ $!\"; wait";
    let mut cli = ChildGuard(Some(
        site.command(&["--", "sh", "-c", script])
            .stderr(out.try_clone().unwrap())
            .stdout(out)
            .spawn()
            .unwrap(),
    ));
    let cli = cli.0.as_mut().unwrap();
    // The line that names the command has "started" too: the pids are on the line that begins with it
    let text = wait_for_log(&log, cli, "\nstarted ", Duration::from_secs(60));
    let pids: Vec<String> = loop {
        let text = fs::read_to_string(&log).unwrap();
        let line = text.split("\nstarted ").nth(1).unwrap();
        if let Some((line, _)) = line.split_once('\n') {
            break line.split(' ').map(str::to_string).collect();
        }
    };
    assert_eq!(pids.len(), 2, "{text}");
    assert!(Command::new("kill")
        .args([&format!("-{signal}"), &cli.id().to_string()])
        .status()
        .unwrap()
        .success());
    let began = Instant::now();
    let code = cli.wait().unwrap().code();
    assert_eq!(code, Some(status), "{}", read(&log));
    assert!(began.elapsed() < Duration::from_secs(20));
    pids.iter().for_each(|pid| assert_gone(pid));
    site.assert_stopped(1);
}

fn read(file: &Path) -> String {
    fs::read_to_string(file).unwrap_or_default()
}

#[test]
fn stopped_by_sigint_while_the_command_runs() {
    stopped_by("INT", 130);
}

#[test]
fn stopped_by_sigterm_while_the_command_runs() {
    stopped_by("TERM", 143);
}
