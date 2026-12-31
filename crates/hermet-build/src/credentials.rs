//! Do not pass Cloudflare credentials to child processes (plan 5.8, Hermet CLI design doc).
//!
//! The CLI (`hermet deploy`, `hermet secret put`) reads the token from the environment. Neither the builds nor the tools
//! they start (including the site's build.rs) need it, so it is not passed on.
//!
//! Every child process is created with [`command`]. The filtering lives in one place so the generator and the CLI
//! cannot drift apart (2026-11-22. Previously the same filtering existed in two places, prerender.rs and the CLI's deploy.rs).

use std::{
    ffi::{OsStr, OsString},
    process::Command,
};

/// Whether an environment variable is withheld from child processes: anything starting with `CLOUDFLARE_`, plus the legacy
/// names wrangler reads. Case-insensitive. `CF_` variables that are not credentials, such as `CF_PAGES`, are passed.
pub fn is_cloudflare_credential(name: &OsStr) -> bool {
    let name = name.to_string_lossy().to_ascii_uppercase();
    name.starts_with("CLOUDFLARE_")
        || ["CF_API_TOKEN", "CF_ACCOUNT_ID", "CF_API_KEY", "CF_EMAIL"].contains(&name.as_str())
}

/// Keeps only the entries of `vars` (this process's environment) that may be passed to a child process.
///
/// [`crate::CHECK_ONLY_ENV`] is withheld too: it makes a site's build script write no build, and only the `cargo build`
/// of `hermet check --full` sets it, on its own command. Taken from the environment a command was started in, it would
/// reach a build.
pub fn child_env(vars: impl Iterator<Item = (OsString, OsString)>) -> Vec<(OsString, OsString)> {
    vars.filter(|(k, _)| !is_cloudflare_credential(k) && k != crate::CHECK_ONLY_ENV)
        .collect()
}

/// `Command` for a child process. Clears the environment, then copies back everything except Cloudflare credentials
/// (rather than removing them one by one with `env_remove`, so a later `env` call cannot add a removed one back).
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut c = Command::new(program);
    c.env_clear().envs(child_env(std::env::vars_os()));
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The filtering. Both the generator and the CLI use it
    #[test]
    fn names() {
        let vars = [
            "CLOUDFLARE_API_TOKEN",
            "CLOUDFLARE_ACCOUNT_ID",
            "cloudflare_api_key",
            "CF_API_TOKEN",
            "CF_ACCOUNT_ID",
            "CF_API_KEY",
            "CF_EMAIL",
            "PATH",
            "CF_PAGES",
            "MY_CLOUDFLARE_NOTE",
            "CARGO_TARGET_DIR",
        ]
        .map(|k| (OsString::from(k), OsString::from("v")));
        let kept: Vec<_> = child_env(vars.into_iter())
            .into_iter()
            .map(|(k, _)| k.into_string().unwrap())
            .collect();
        assert_eq!(
            kept,
            ["PATH", "CF_PAGES", "MY_CLOUDFLARE_NOTE", "CARGO_TARGET_DIR"]
        );
        // The variable of `hermet check --full` is not handed on from the environment either
        let kept = child_env(
            [
                (OsString::from(crate::CHECK_ONLY_ENV), OsString::from("1")),
                (OsString::from("PATH"), OsString::from("v")),
            ]
            .into_iter(),
        );
        assert_eq!(kept.len(), 1);
    }

    /// A `Command` built by `command` sets its environment explicitly (a sign it was cleared and refilled). No credential names
    #[test]
    fn command_sets_the_filtered_environment() {
        let c = command("true");
        let names: Vec<&OsStr> = c.get_envs().map(|(k, _)| k).collect();
        assert!(names.iter().all(|k| !is_cloudflare_credential(k)));
        if std::env::var_os("PATH").is_some() {
            assert!(names.contains(&OsStr::new("PATH")));
        }
    }
}
