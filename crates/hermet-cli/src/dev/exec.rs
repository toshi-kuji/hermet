//! `hermet dev exec [options] -- <command> [args…]` (Issue #253): builds and starts the site as `hermet dev` does, runs the
//! command once the site answers, stops the site, and ends with the command's exit status.
//!
//! - The command gets the site's address in `HERMET_DEV_URL` and the mode in `HERMET_MODE` (a `cargo test` of the site
//!   compiles its `cloudflare.rs`, for that mode). Its folder, its input and its output are this process's.
//! - Without `--port` the operating system gives workerd a free port as it starts to listen. A port looked for first and
//!   listened on afterwards could be taken by another process in between.
//! - workerd's output goes to a file ([`LOG_FILE`]), so that the command's is readable. The end of it is printed when the
//!   command fails. What `hermet dev` prints before the command starts (the build, `Ready`) is printed as it is.
//! - Files are not watched: the command sees one version of the site until it ends.
//! - Told to stop (SIGINT, SIGTERM or SIGHUP), it stops the command and the site, and ends with 128 and the signal's number,
//!   as a shell does. See [`Running`] for what is stopped with the command.

use std::{
    fs,
    io::{IsTerminal, Read, Seek, SeekFrom},
    path::Path,
    process::{Child, Command, ExitCode, ExitStatus},
    time::Duration,
};

use super::{
    forget_child, launch, lock, options, stop_signal, stop_with_parent, stopping, Launched, Live,
    STOP_WAIT,
};

/// The environment variable the command finds the site's address in (`http://127.0.0.1:<port>`, and the base path of
/// a site that has one: `http://127.0.0.1:<port>/blog`).
const URL_ENV: &str = "HERMET_DEV_URL";

/// Where workerd's output goes, in the mode's folder (`.hermet/dev/<mode>/`). Each run starts it again.
pub(super) const LOG_FILE: &str = "exec.log";

/// How many lines of the site's log are printed when the command fails.
const LOG_LINES: usize = 100;

const USAGE: &str = "usage: hermet dev exec [--mode <name>] [--port <n>] [--fresh] [--no-build] [--dir <site folder>] -- <command> [args...]";

/// The options (before the first `--`) and the command (after it).
fn split(args: &[String]) -> Result<(&[String], &[String]), String> {
    let at = args
        .iter()
        .position(|a| a == "--")
        .ok_or_else(|| format!("dev exec: put -- before the command\n{USAGE}"))?;
    let (options, command) = (&args[..at], &args[at + 1..]);
    if command.first().is_none_or(String::is_empty) {
        return Err(format!("dev exec: no command after --\n{USAGE}"));
    }
    Ok((options, command))
}

pub(super) fn run(args: &[String]) -> Result<ExitCode, String> {
    let (own, words) = split(args)?;
    let asked = options(own, "dev exec")?;
    if asked.no_watch || !asked.watch.is_empty() {
        return Err(format!("dev exec: files are not watched while the command runs: leave out --watch and --no-watch\n{USAGE}"));
    }
    let mut site = asked.site;
    site.port = asked.port.unwrap_or(0);
    site.to_log = true;
    let Some(_lock) = lock(&site) else {
        return Ok(ExitCode::from(1));
    };
    let mode = site.env.clone().unwrap_or_else(|| "default".to_string());
    let log = site
        .dir
        .join(".hermet")
        .join("dev")
        .join(&mode)
        .join(LOG_FILE);
    // The log of an earlier run is not this one's, if this one ends before workerd starts
    let _ = fs::remove_file(&log);
    let mut live = None;
    let launched = launch(&site, asked.fresh, &mut live, || false);
    let Some(mut live) = live else {
        print_log(&log);
        println!("The command was not run");
        return if stopping() {
            Ok(stopped_status())
        } else {
            launched.map(|_| ExitCode::from(1))
        };
    };
    debug_assert!(matches!(launched, Ok(Launched::New)));

    let url = format!("http://127.0.0.1:{}{}", live.port, live.base_path);
    println!(
        "Running: {} ({URL_ENV}={url}; the site's log is in {})",
        words.join(" "),
        log.display()
    );
    let mut command = Command::new(&words[0]);
    command
        .args(&words[1..])
        .env(URL_ENV, &url)
        .env(hermet_build::MODE_ENV, &mode);
    let mut running = match Running::start(command) {
        Ok(running) => running,
        Err(e) => {
            live.stop();
            println!(
                "Failed: cannot start {} ({e}). The site was stopped",
                words[0]
            );
            // As a shell does for a command that is not there
            return Ok(ExitCode::from(127));
        }
    };
    let (status, site_ended) = running.wait(&mut live);
    live.stop();
    println!();
    if site_ended {
        println!("The site's workerd ended before the command did");
    }
    let Some(status) = status.filter(|_| !stopping()) else {
        println!("Told to stop: the command and the site were stopped");
        return Ok(stopped_status());
    };
    if !status.success() || site_ended {
        print_log(&log);
    }
    println!("The command ended ({status}). The site was stopped");
    let code = code_of(status);
    // On Windows a status may be larger than ExitCode takes. Everything is stopped by now
    Ok(u8::try_from(code)
        .map(ExitCode::from)
        .unwrap_or_else(|_| std::process::exit(code)))
}

/// 128 and the number of the signal that told this process to stop.
fn stopped_status() -> ExitCode {
    ExitCode::from(128 + stop_signal() as u8)
}

/// The command's exit status as a number: on Unix, 128 and the signal's number when a signal ended it.
fn code_of(status: ExitStatus) -> i32 {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return 128 + signal;
    }
    status.code().unwrap_or(1)
}

/// The command while it runs.
///
/// On Unix it is started in a process group of its own, so that a stop reaches what the command started as well (the
/// test program under `cargo test`), and nothing else of the caller's. Not when the input is a terminal: another group
/// could not read from it, and there Ctrl-C reaches the command and what it started without help. A SIGTERM sent to
/// this process alone is then passed on to the command alone.
struct Running {
    child: Child,
    #[cfg_attr(not(unix), allow(dead_code))]
    own_group: bool,
}

impl Running {
    fn start(mut command: Command) -> std::io::Result<Running> {
        let own_group = cfg!(unix) && !std::io::stdin().is_terminal();
        #[cfg(unix)]
        if own_group {
            std::os::unix::process::CommandExt::process_group(&mut command, 0);
        }
        stop_with_parent(&mut command);
        Ok(Running {
            child: command.spawn()?,
            own_group,
        })
    }

    /// Waits for the command. `None` when this process was told to stop: the command has been stopped then. The second is
    /// whether workerd ended first, without being told to.
    fn wait(&mut self, live: &mut Live) -> (Option<ExitStatus>, bool) {
        let mut site_ended = false;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => return (Some(status), site_ended),
                Ok(None) => {}
                Err(_) => {
                    self.stop();
                    return (None, site_ended);
                }
            }
            if stopping() {
                self.stop();
                return (None, site_ended);
            }
            if !site_ended && matches!(live.child.try_wait(), Ok(Some(_))) && !stopping() {
                forget_child();
                site_ended = true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Stops the command: SIGTERM, then SIGKILL for what is left after [`STOP_WAIT`].
    #[cfg(unix)]
    fn stop(&mut self) {
        extern "C" {
            fn kill(pid: std::os::raw::c_int, sig: std::os::raw::c_int) -> std::os::raw::c_int;
        }
        const SIGINT: i32 = 2;
        const SIGKILL: i32 = 9;
        const SIGTERM: i32 = 15;
        let pid = self.child.id() as std::os::raw::c_int;
        if !self.own_group {
            // Ctrl-C has reached the command already: it is left to end by itself first
            if stop_signal() != SIGINT {
                // SAFETY: the child has not been waited for, so the id is still its own
                unsafe { kill(pid, SIGTERM) };
            }
            return super::wait_or_kill(&mut self.child, STOP_WAIT);
        }
        // SAFETY (each call): a negative id names the group the child was started as the leader of. The number stays
        // taken while the group has a process in it, and nothing is sent once it has none
        unsafe { kill(-pid, SIGTERM) };
        let began = std::time::Instant::now();
        loop {
            // The leader is waited for, or it would stay in the group as a zombie
            let _ = self.child.try_wait();
            if unsafe { kill(-pid, 0) } != 0 {
                return;
            }
            if began.elapsed() > STOP_WAIT {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        unsafe { kill(-pid, SIGKILL) };
        let _ = self.child.wait();
    }

    /// Only for an error while waiting: Ctrl-C ends this process and the command together on Windows.
    #[cfg(not(unix))]
    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Prints the end of the site's log, if there is one.
fn print_log(log: &Path) {
    let Ok(text) = end_of(log) else { return };
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.starts_with(LISTENING))
        .collect();
    if lines.is_empty() {
        return println!("The site logged nothing");
    }
    println!(
        "The site's log{} ({}):",
        if lines.len() > LOG_LINES {
            format!(", its last {LOG_LINES} lines")
        } else {
            String::new()
        },
        log.display()
    );
    for line in &lines[lines.len().saturating_sub(LOG_LINES)..] {
        println!("  {line}");
    }
}

/// The last 256 KiB of a file, as text.
fn end_of(file: &Path) -> std::io::Result<String> {
    let mut file = fs::File::open(file)?;
    let from = file.metadata()?.len().saturating_sub(256 * 1024);
    file.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// What workerd writes for each socket once it listens, before the address.
const LISTENING: &str = "Listening on http";

/// The port workerd listens on for the site, from its log: the first line it writes for the plain socket.
pub(super) fn port_in(log: &str) -> Option<u16> {
    // A line without its end may still be being written: half a port number is a number too
    log.split_inclusive('\n')
        .filter(|line| line.ends_with('\n'))
        .find_map(|line| {
            line.strip_prefix(LISTENING)?
                .strip_prefix("://127.0.0.1:")?
                .trim_end()
                .parse()
                .ok()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn the_command_is_what_follows_the_first_dashes() {
        let args = words("--mode local -- cargo test --test e2e -- --ignored");
        let (options, command) = split(&args).unwrap();
        assert_eq!(
            (options.join(" "), command.join(" ")),
            (
                "--mode local".into(),
                "cargo test --test e2e -- --ignored".into()
            )
        );
        for bad in ["cargo test", "--fresh", "--fresh --", ""] {
            assert!(
                split(&words(bad))
                    .unwrap_err()
                    .contains("usage: hermet dev exec"),
                "{bad}"
            );
        }
        for bad in ["--watch x -- true", "--no-watch -- true"] {
            assert!(
                run(&words(bad))
                    .unwrap_err()
                    .contains("files are not watched"),
                "{bad}"
            );
        }
    }

    #[test]
    fn the_port_is_the_plain_sockets() {
        assert_eq!(
            port_in("Listening on https://127.0.0.1:43867\nListening on http://127.0.0.1:46083\n"),
            Some(46083)
        );
        assert_eq!(port_in("Listening on http://127.0.0.1:460"), None);
        assert_eq!(port_in("Listening on https://127.0.0.1:43867\n"), None);
        assert_eq!(port_in(""), None);
    }
}
