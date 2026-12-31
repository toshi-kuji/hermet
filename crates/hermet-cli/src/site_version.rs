//! Whether the site builds with the same Hermet as this `hermet` (2026-11-30).
//!
//! A site and the `hermet` command are two installs of Hermet. The site's `Cargo.toml` names a tag for `hermet`,
//! `hermet-build` and `hermet-config`, and its `build.rs` runs that `hermet-build`; the command links its own for
//! `hermet check`, the deploy checks and the build record. "The checks call the same diagnostics as the build" holds
//! only while the two are the same version. After a release, one of them is updated and not the other: `hermet check` can
//! then pass what the site's build refuses (or the reverse), and `hermet deploy --no-build` reads a build record that
//! another version wrote.
//!
//! So `hermet check`, `build`, `dev` and `deploy` warn (`site.hermet_version`) when the `hermet-build` the site's build
//! script is built with is not this command's version. It is a warning, not an error: trying a newer `hermet` on an older
//! site stays possible.
//!
//! - Which `hermet-build` that is comes from Cargo, not from reading `Cargo.lock` here: the `cargo metadata` run that
//!   evaluating `cloudflare.rs` already makes in the site folder ([`crate::config_runner::SiteCrates`]). Cargo brings the
//!   lock file in step with the manifests first, names the workspace the site is in, and resolves this site's own copy, so
//!   another member of the workspace with another version does not count, and neither does a lock file that is not the
//!   site's. (The first version read lock files by hand and got each of these wrong; found in review.)
//! - A path dependency (`hermet new --hermet-path`, the samples of this repository) is not compared: its version is
//!   whatever the checkout is. Cargo gives such a package no source.
//! - Only versions are compared. A dependency on a branch or a commit of the same version number is not told apart from
//!   the tag: this command does not know which commit it was built from.
//! - `hermet secret put` and `hermet d1 migrate` go through the same checks and do not give the warning: they neither check
//!   the site's code nor build it. `hermet dev` gives it once, not at every rebuild.

use std::sync::atomic::{AtomicBool, Ordering};

use hermet_build::diag::Diagnostic;

use crate::config_runner::SiteCrates;

/// The version of this `hermet` (the crates of Hermet share one version, which the release workflow checks).
const OWN: &str = env!("CARGO_PKG_VERSION");

/// The warnings about the Hermet version the site builds with. Empty when it is the same, is a path, or the site's build
/// does not use `hermet-build`.
pub(crate) fn diagnose(site: &SiteCrates) -> Vec<Diagnostic> {
    site.hermet_build
        .iter()
        .filter_map(|found| problem(&found.version, found.source.as_deref()?, OWN, &site.lock))
        .collect()
}

/// [`diagnose`], said once in this process: `hermet dev` checks the site again at every rebuild.
pub(crate) fn diagnose_once(site: &SiteCrates) -> Vec<Diagnostic> {
    static SAID: AtomicBool = AtomicBool::new(false);
    let found = diagnose(site);
    if found.is_empty() || SAID.swap(true, Ordering::Relaxed) {
        return Vec::new();
    }
    found
}

/// The warning for a site that builds with `hermet-build` `version` from `source` while this command is `own`. `None` when
/// they are the same. `lock` is the site's lock file, relative to the site folder.
fn problem(version: &str, source: &str, own: &str, lock: &str) -> Option<Diagnostic> {
    if version == own {
        return None;
    }
    // The source without the commit it was resolved to (git+https://…?tag=v0.1.0#<commit>)
    let from = source.split('#').next().unwrap_or(source);
    Some(
        Diagnostic::new(
            "site.hermet_version",
            lock,
            format!(
                "the site builds with Hermet {version} (hermet-build, from {from}) and this hermet is {own}. The checks of this command and the site's build are then two versions of the same code: one can pass what the other refuses, and a build record written by one may not be read by the other"
            ),
        )
        .fix(format!(
            "use one version for both. To move the site to {own}: hermet update (it sets the site's dependencies on Hermet to this hermet's version; then read the release notes and run hermet check --full, which compiles the site's code)\nTo keep the site as it is: install hermet {version} (cargo install hermet-cli --version {version} --locked; hermet --version shows the one installed)"
        ))
        .warning(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_runner::HermetBuild;

    const SOURCE: &str = "git+https://github.com/toshi-kuji/hermet?tag=v0.1.0#a2e067e254d014dea654a902d4feee86208df75c";

    fn site(found: &[(&str, Option<&str>)], lock: &str) -> SiteCrates {
        SiteCrates {
            config_dir: std::path::PathBuf::new(),
            hermet_build: found
                .iter()
                .map(|(version, source)| HermetBuild {
                    version: version.to_string(),
                    source: source.map(str::to_string),
                })
                .collect(),
            lock: lock.to_string(),
        }
    }

    #[test]
    fn warns_only_when_the_versions_differ() {
        assert!(problem("0.1.0", SOURCE, "0.1.0", "Cargo.lock").is_none());
        let d = problem("0.1.0", SOURCE, "0.2.0", "Cargo.lock").unwrap();
        assert_eq!(
            (d.code, d.severity, d.file.as_str()),
            (
                "site.hermet_version",
                hermet_build::diag::Severity::Warning,
                "Cargo.lock"
            )
        );
        // Both versions and where the site's comes from, without the commit; the fix names the tag to write and the version to install
        assert!(
            d.message.contains("builds with Hermet 0.1.0")
                && d.message.contains("this hermet is 0.2.0")
                && d.message.contains(
                    "(hermet-build, from git+https://github.com/toshi-kuji/hermet?tag=v0.1.0)"
                ),
            "{}",
            d.message
        );
        assert!(!d.message.contains("a2e067e"), "{}", d.message);
        let fix = d.fix.unwrap();
        assert!(
            fix.contains("To move the site to 0.2.0: hermet update")
                && fix.contains("install hermet 0.1.0"),
            "{fix}"
        );
        // An older command on a newer site is told the same way
        assert!(problem("0.2.0", SOURCE, "0.1.0", "Cargo.lock")
            .unwrap()
            .message
            .contains("builds with Hermet 0.2.0"));
    }

    #[test]
    fn a_path_dependency_and_the_same_version_say_nothing() {
        // No hermet-build in the site's build (it depends on hermet-config alone)
        assert!(diagnose(&site(&[], "Cargo.lock")).is_empty());
        // A path dependency (no source), whatever its version
        assert!(diagnose(&site(&[("9.9.9", None)], "Cargo.lock")).is_empty());
        // The command's own version from a tag
        assert!(diagnose(&site(&[(OWN, Some(SOURCE))], "Cargo.lock")).is_empty());
        // Another version from a tag or a registry: the file is the lock file Cargo named, relative to the site folder
        let found = diagnose(&site(&[("9.9.9", Some(SOURCE))], "../Cargo.lock"));
        assert!(
            found.len() == 1
                && found[0].file == "../Cargo.lock"
                && found[0].message.contains("builds with Hermet 9.9.9"),
            "{found:?}"
        );
        assert_eq!(
            diagnose(&site(
                &[(
                    "0.0.1",
                    Some("registry+https://github.com/rust-lang/crates.io-index")
                )],
                "Cargo.lock"
            ))
            .len(),
            1
        );
    }
}
