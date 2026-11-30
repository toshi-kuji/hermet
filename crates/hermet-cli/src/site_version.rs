//! Whether the site builds with the same Hermet as this `hermet` (2026-11-30).
//!
//! A site and the `hermet` command are two installs of Hermet. The site's `Cargo.toml` names a tag for `hermet`,
//! `hermet-build` and `hermet-config`, and its `build.rs` runs that `hermet-build`; the command links its own for
//! `hermet check`, the deploy checks and the build record. "The checks call the same diagnostics as the build" holds
//! only while the two are the same version. After a release, one of them is updated and not the other: `hermet check` can
//! then pass what the site's build refuses (or the reverse), and `hermet deploy --no-build` reads a build record that
//! another version wrote.
//!
//! So `hermet check`, `build`, `dev` and `deploy` read the `Cargo.lock` the site builds with, find `hermet-build`, and
//! warn (`site.hermet_version`) when its version is not this command's. It is a warning, not an error: trying a newer
//! `hermet` on an older site stays possible.
//!
//! - A path dependency (`hermet new --hermet-path`, the samples of this repository) is not compared: its version is
//!   whatever the checkout is. In `Cargo.lock` such a package has no `source`.
//! - With no `Cargo.lock` yet (a site that was never built), nothing is said.
//! - Only versions are compared. A dependency on a branch or a commit of the same version number is not told apart from
//!   the tag: this command does not know which commit it was built from.

use std::path::{Path, PathBuf};

use hermet_build::diag::Diagnostic;

/// The version of this `hermet` (the crates of Hermet share one version, which the release workflow checks).
const OWN: &str = env!("CARGO_PKG_VERSION");

/// The warnings about the Hermet version of the site in `dir`. Empty when it is the same, is a path, or cannot be told.
pub(crate) fn diagnose(dir: &Path) -> Vec<Diagnostic> {
    let Some((lock, text)) = lock_of(dir) else { return Vec::new() };
    let file = lock.to_string_lossy().replace('\\', "/");
    pinned(&text).into_iter().filter_map(|(version, source)| problem(&version, &source, OWN, &file)).collect()
}

/// The `Cargo.lock` the site builds with, and its text: the one in the site folder, or, when the site is a member of a
/// workspace above it (its `Cargo.toml` has no `[workspace]` of its own), the nearest one above.
fn lock_of(dir: &Path) -> Option<(PathBuf, String)> {
    let own = dir.join("Cargo.lock");
    if let Ok(text) = std::fs::read_to_string(&own) {
        return Some((PathBuf::from("Cargo.lock"), text));
    }
    let manifest = std::fs::read_to_string(dir.join("Cargo.toml")).ok()?;
    if manifest.lines().any(|l| l.trim() == "[workspace]") {
        return None;
    }
    let dir = std::path::absolute(dir).ok()?;
    dir.ancestors().skip(1).find_map(|up| {
        let lock = up.join("Cargo.lock");
        std::fs::read_to_string(&lock).ok().map(|text| (lock, text))
    })
}

/// The `hermet-build` packages of a `Cargo.lock` that have a `source` (a git repository or a registry), as
/// (version, source). A package without one is a path dependency and is left out.
fn pinned(lock: &str) -> Vec<(String, String)> {
    let value = |line: &str, key: &str| line.strip_prefix(key).and_then(|v| v.trim().strip_prefix("= \"")).and_then(|v| v.strip_suffix('"')).map(str::to_string);
    let mut found = Vec::new();
    for package in lock.split("[[package]]").skip(1) {
        let (mut name, mut version, mut source) = (None, None, None);
        // The fields of the package come before its dependencies list
        for line in package.lines().map(str::trim).take_while(|l| !l.starts_with('[')) {
            name = name.or(value(line, "name"));
            version = version.or(value(line, "version"));
            source = source.or(value(line, "source"));
        }
        if let (Some("hermet-build"), Some(version), Some(source)) = (name.as_deref(), version, source) {
            found.push((version, source));
        }
    }
    found
}

/// The warning for a site that builds with `hermet-build` `version` from `source` while this command is `own`. `None` when they are the same.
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
            "use one version for both. To move the site: in Cargo.toml set the tag of hermet, hermet-build and hermet-config to v{own}, then cargo update -p hermet-build\nTo keep the site as it is: install hermet {version} (hermet --version shows the one installed)"
        ))
        .warning(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCK: &str = r#"# This file is automatically @generated by Cargo.
version = 4

[[package]]
name = "hermet"
version = "0.1.0"
source = "git+https://github.com/toshi-kuji/hermet?tag=v0.1.0#a2e067e254d014dea654a902d4feee86208df75c"
dependencies = [
 "hermet-build",
]

[[package]]
name = "hermet-build"
version = "0.1.0"
source = "git+https://github.com/toshi-kuji/hermet?tag=v0.1.0#a2e067e254d014dea654a902d4feee86208df75c"
dependencies = [
 "hermet-config",
 "toml",
]

[[package]]
name = "hermet-build-extra"
version = "9.9.9"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;

    #[test]
    fn finds_hermet_build_with_a_source_and_only_that() {
        assert_eq!(pinned(LOCK), [("0.1.0".to_string(), "git+https://github.com/toshi-kuji/hermet?tag=v0.1.0#a2e067e254d014dea654a902d4feee86208df75c".to_string())]);
        // A path dependency has no source: nothing to compare
        let path = "[[package]]\nname = \"hermet-build\"\nversion = \"0.1.0\"\ndependencies = [\n \"hermet-config\",\n]\n";
        assert!(pinned(path).is_empty());
        // Two versions in one lock file are both found
        let two = format!("{LOCK}\n[[package]]\nname = \"hermet-build\"\nversion = \"0.0.1\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\nchecksum = \"00\"\n");
        assert_eq!(pinned(&two).iter().map(|(v, _)| v.as_str()).collect::<Vec<_>>(), ["0.1.0", "0.0.1"]);
        assert!(pinned("").is_empty() && pinned("not a lock file").is_empty());
    }

    #[test]
    fn warns_only_when_the_versions_differ() {
        let source = "git+https://github.com/toshi-kuji/hermet?tag=v0.1.0#a2e067e254d014dea654a902d4feee86208df75c";
        assert!(problem("0.1.0", source, "0.1.0", "Cargo.lock").is_none());
        let d = problem("0.1.0", source, "0.2.0", "Cargo.lock").unwrap();
        assert_eq!((d.code, d.severity, d.file.as_str()), ("site.hermet_version", hermet_build::diag::Severity::Warning, "Cargo.lock"));
        // Both versions and where the site's comes from, without the commit; the fix names the tag to write and the version to install
        assert!(d.message.contains("builds with Hermet 0.1.0") && d.message.contains("this hermet is 0.2.0") && d.message.contains("(hermet-build, from git+https://github.com/toshi-kuji/hermet?tag=v0.1.0)"), "{}", d.message);
        assert!(!d.message.contains("a2e067e"), "{}", d.message);
        let fix = d.fix.unwrap();
        assert!(fix.contains("to v0.2.0") && fix.contains("install hermet 0.1.0"), "{fix}");
        // An older command on a newer site is told the same way
        assert!(problem("0.2.0", source, "0.1.0", "Cargo.lock").unwrap().message.contains("builds with Hermet 0.2.0"));
    }

    #[test]
    fn reads_the_lock_file_the_site_builds_with() {
        let root = std::env::temp_dir().join(format!("hermet-site-version-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let site = root.join("work/site");
        std::fs::create_dir_all(&site).unwrap();
        let other = LOCK.replace("version = \"0.1.0\"", "version = \"9.9.9\"").replace("tag=v0.1.0", "tag=v9.9.9");
        // No Cargo.lock anywhere: nothing is said
        std::fs::write(site.join("Cargo.toml"), "[package]\nname = \"site\"\n").unwrap();
        assert!(diagnose(&site).is_empty());
        // A member of a workspace above: the workspace's lock file is read
        std::fs::write(root.join("work/Cargo.lock"), &other).unwrap();
        let found = diagnose(&site);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].message.contains("builds with Hermet 9.9.9") && found[0].file.ends_with("work/Cargo.lock"), "{:?}", found[0]);
        // A site that is its own workspace does not read a lock file above it
        std::fs::write(site.join("Cargo.toml"), "[package]\nname = \"site\"\n\n[workspace]\n").unwrap();
        assert!(diagnose(&site).is_empty());
        // Its own lock file: a path dependency says nothing, another version warns, the same version says nothing
        std::fs::write(site.join("Cargo.lock"), "[[package]]\nname = \"hermet-build\"\nversion = \"9.9.9\"\n").unwrap();
        assert!(diagnose(&site).is_empty());
        std::fs::write(site.join("Cargo.lock"), &other).unwrap();
        let found = diagnose(&site);
        assert!(found.len() == 1 && found[0].file == "Cargo.lock", "{found:?}");
        std::fs::write(site.join("Cargo.lock"), LOCK.replace("0.1.0", OWN)).unwrap();
        assert!(diagnose(&site).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
