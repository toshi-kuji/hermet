//! Hermet runs Cargo before worker-build, so that worker-build finds the site compiled (`cargo_before` in
//! `src/prerender.rs`, Issue #686). This starts a build with a `cargo` that only writes down how it was started, and
//! compares the one Hermet starts with the one worker-build starts: arguments, folder and environment (the names of all
//! variables, and the values of the ones Cargo, rustc and wasm-bindgen read).
//! If they differ, Cargo compiles the site twice. When `WORKER_BUILD_REV` changes and this fails, change `cargo_before`.
//!
//! The builds run in an environment made for the test, so that nothing of the machine's is written or printed.
//!
//! Needs worker-build, so it runs only when HERMET_GENERATE_TEST=1.
#![cfg(unix)]

use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

use hermet_build::prerender::{run_worker_build, Options};

#[test]
fn cargo_is_started_as_worker_build_starts_it() {
    if !std::env::var("HERMET_GENERATE_TEST").is_ok_and(|v| v == "1") {
        eprintln!("runs only when HERMET_GENERATE_TEST=1 (needs worker-build)");
        return;
    }
    const CHILD: &str = "HERMET_TEST_WORKER_BUILD_CARGO";
    if std::env::var_os(CHILD).is_none() {
        let mut child = Command::new(std::env::current_exe().unwrap());
        child.args(["--exact", "cargo_is_started_as_worker_build_starts_it"]);
        child.args(["--nocapture", "--test-threads=1"]).env_clear();
        // Where the tools are, and nothing else
        for name in [
            "PATH",
            "HOME",
            "CARGO_HOME",
            "RUSTUP_HOME",
            "RUSTUP_TOOLCHAIN",
            "TMPDIR",
        ] {
            if let Some(value) = std::env::var_os(name) {
                child.env(name, value);
            }
        }
        child.env(CHILD, "1").env("HERMET_GENERATE_TEST", "1");
        assert!(child.status().unwrap().success());
        return;
    }
    let base =
        std::env::temp_dir().join(format!("hermet-worker-build-cargo-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    for command in [
        "worker-build --release",
        "worker-build --dev",
        "worker-build --release --features a,b",
        "worker-build --dev --features a,b",
    ] {
        let at = base.join(command.replace([' ', ','], "-"));
        let (hermets, worker_builds) = starts(&at, command);
        // Hermet asks also which file was compiled. That changes what Cargo prints, and nothing it compiles
        let hermets = hermets.replacen("--message-format=json-render-diagnostics\n", "", 1);
        assert_eq!(hermets, worker_builds, "{command}");
    }
    fs::remove_dir_all(&base).unwrap();
}

/// How `cargo build` was started by Hermet, and then by worker-build, for the build command `command`.
fn starts(at: &Path, command: &str) -> (String, String) {
    let site = at.join("site");
    let bin = at.join("bin");
    fs::create_dir_all(site.join("src")).unwrap();
    fs::create_dir_all(&bin).unwrap();
    // worker-build reads the packages of the site before it compiles: the versions are the ones of this repository
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let manifest = fs::read_to_string(repo.join("Cargo.toml")).unwrap();
    let worker = manifest
        .lines()
        .find(|l| l.starts_with("worker = "))
        .expect("the worker dependency of the workspace");
    fs::write(
        site.join("Cargo.toml"),
        format!("[package]\nname = \"site\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[lib]\ncrate-type = [\"cdylib\"]\n\n[features]\na = []\nb = []\n\n[dependencies]\n{worker}\n\n[workspace]\n"),
    )
    .unwrap();
    fs::write(site.join("src/lib.rs"), "").unwrap();
    fs::copy(repo.join("Cargo.lock"), site.join("Cargo.lock")).unwrap();
    let recorder = bin.join("cargo");
    fs::write(at.join("site.wasm"), "").unwrap();
    // The first build succeeds and says what it compiled, so worker-build is started with a folder of its own to write
    // into; its own build stops there. Anything else is for the real one
    fs::write(
        &recorder,
        format!(
            "#!/bin/sh\n[ \"$1\" = build ] || exec '{}' \"$@\"\nto='{at}/first'\ncode=0\n[ -e \"$to\" ] && to='{at}/second' && code=1\nprintf '%s\\n' '{{\"reason\":\"compiler-artifact\",\"manifest_path\":\"{at}/site/Cargo.toml\",\"filenames\":[\"{at}/site.wasm\"]}}'\n{{ printf '%s\\n' \"$@\"; pwd -P; env | sed 's/=.*//' | sort; env | grep -E '^(CARGO|RUST|WASM)' | sort; }} > \"$to\"\nexit $code\n",
            env!("CARGO"),
            at = at.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&recorder, fs::Permissions::from_mode(0o755)).unwrap();

    let mut words = command.split(' ');
    let mut build = Command::new(words.next().unwrap());
    build.args(words).current_dir(&site);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let folders = std::iter::once(bin).chain(std::env::split_paths(&path));
    build.env("PATH", std::env::join_paths(folders).unwrap());
    let status = run_worker_build(&site, build, None, "", &Options { progress: &|_| {} }).unwrap();
    assert!(!status.success(), "the second cargo build fails");
    let apart = if command.contains("--dev") {
        "dev"
    } else {
        "release"
    };
    let apart = site.join(format!(".hermet/worker-build/{apart}.new/build"));
    assert!(
        apart.is_dir(),
        "{command}: worker-build writes into a folder of its own"
    );
    let read = |name: &str| {
        fs::read_to_string(at.join(name)).unwrap_or_else(|e| panic!("{command}: {name}: {e}"))
    };
    (read("first"), read("second"))
}
