//! Whether the Rust that builds the site has the standard library of the Worker's target (Issue #103). Without it cargo
//! fails with one "can't find crate for `core`" per dependency, and its own hint is one line among them.

use std::path::{Path, PathBuf};

use hermet_build::{credentials, Diagnostic};

const TARGET: &str = "wasm32-unknown-unknown";

/// The problem, when the target is not installed. `adds_it`: a build with worker-build follows, which adds the target
/// itself where Rust was installed with rustup, so only a Rust installed another way is a problem.
/// `None` also when rustc cannot say: cargo then runs as before.
pub(crate) fn missing(dir: &Path, adds_it: bool) -> Option<Diagnostic> {
    let rustc = std::env::var_os("RUSTC")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "rustc".into());
    // In the site's folder: a toolchain file there chooses the Rust that cargo uses
    let out = credentials::command(rustc)
        .args([
            "--print",
            "sysroot",
            "--print",
            "target-libdir",
            "--target",
            TARGET,
        ])
        .current_dir(dir)
        .output()
        .ok()?;
    let text = String::from_utf8(out.stdout)
        .ok()
        .filter(|_| out.status.success())?;
    let mut lines = text.lines();
    let (sysroot, libdir) = (lines.next()?, PathBuf::from(lines.next()?));
    // How worker-build tells it
    let rustup = sysroot.contains("rustup");
    if libdir.exists() || (adds_it && rustup) || builds_std(dir) {
        return None;
    }
    let fix = if rustup {
        format!("rustup target add {TARGET}")
    } else {
        format!("this Rust ({sysroot}) was not installed with rustup: add the target the way it was installed, or install Rust with rustup (https://rustup.rs ) and run rustup target add {TARGET}")
    };
    Some(
        Diagnostic::new(
            "tool.wasm_target_missing",
            "rustc",
            format!("the {TARGET} target, which a Worker is built for, is not installed"),
        )
        .fix(fix),
    )
}

/// Whether cargo is told to build the standard library itself (`build-std`, nightly only): the target is not needed then.
fn builds_std(dir: &Path) -> bool {
    let told = |folder: &Path| {
        ["config.toml", "config"].iter().any(|f| {
            std::fs::read_to_string(folder.join(f)).is_ok_and(|text| text.contains("build-std"))
        })
    };
    let home = std::env::var_os("CARGO_HOME").map(PathBuf::from);
    std::env::var_os("CARGO_UNSTABLE_BUILD_STD").is_some()
        || home.is_some_and(|home| told(&home))
        || crate::canonical(dir)
            .is_ok_and(|dir| dir.ancestors().any(|folder| told(&folder.join(".cargo"))))
}

#[cfg(all(test, unix))]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt};

    use super::*;

    /// A rustc that prints the two folders it is asked for stands in for one with and without the target.
    /// In a process of its own, because `RUSTC` is read from the environment.
    #[test]
    fn the_target_is_looked_for_where_rustc_says() {
        const CHILD: &str = "HERMET_TEST_WASM_TARGET_CHILD";
        let Some(base) = std::env::var_os(CHILD).map(PathBuf::from) else {
            let base =
                std::env::temp_dir().join(format!("hermet-wasm-target-{}", std::process::id()));
            let _ = fs::remove_dir_all(&base);
            fs::create_dir_all(base.join("site")).unwrap();
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "wasm_target::tests::the_target_is_looked_for_where_rustc_says",
                    "--test-threads=1",
                ])
                .env(CHILD, &base)
                .env("RUSTC", base.join("rustc"))
                .env("CARGO_HOME", base.join("cargo-home"))
                .env_remove("CARGO_UNSTABLE_BUILD_STD")
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout).to_string()
                + &String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success() && text.contains("1 passed"), "{text}");
            fs::remove_dir_all(&base).unwrap();
            return;
        };
        let site = base.join("site");
        let rustc = |sysroot: &str, code: u8| {
            fs::write(
                base.join("rustc"),
                format!(
                    "#!/bin/sh\necho {sysroot}\necho {}\nexit {code}\n",
                    base.join("lib").display()
                ),
            )
            .unwrap();
            fs::set_permissions(base.join("rustc"), fs::Permissions::from_mode(0o755)).unwrap();
        };
        // rustup: said before cargo runs, and left to worker-build before a build
        rustc("/home/me/.rustup/toolchains/stable", 0);
        let found = missing(&site, false).unwrap();
        assert_eq!(
            (found.code, found.fix.as_deref()),
            (
                "tool.wasm_target_missing",
                Some("rustup target add wasm32-unknown-unknown")
            )
        );
        assert!(missing(&site, true).is_none());
        // Another installation: worker-build cannot add it, so it is said before a build too
        rustc("/usr", 0);
        for adds_it in [false, true] {
            assert!(missing(&site, adds_it)
                .unwrap()
                .fix
                .unwrap()
                .starts_with("this Rust (/usr) was not installed with rustup"));
        }
        // cargo builds the standard library itself
        fs::create_dir_all(site.join(".cargo")).unwrap();
        fs::write(
            site.join(".cargo/config.toml"),
            "[unstable]\nbuild-std = [\"core\"]\n",
        )
        .unwrap();
        assert!(missing(&site, false).is_none());
        fs::remove_dir_all(site.join(".cargo")).unwrap();
        // rustc fails (nothing is claimed), and the target is there
        rustc("/usr", 1);
        assert!(missing(&site, false).is_none());
        rustc("/usr", 0);
        fs::create_dir_all(base.join("lib")).unwrap();
        assert!(missing(&site, false).is_none());
    }
}
