//! `hermet check` on a site configured in Rust (`cloudflare.rs`), by running `hermet`.
//!
//! The site is the smallest that has everything the checks look at: `cloudflare.rs`, a build script that takes it in and
//! calls `hermet_build::run_site`, and one page template. Its package has no runtime dependencies, so `--full`
//! (a debug `cargo build` for wasm32) only has to build the build script and an empty library.

// The tests put a stand-in worker-build (a shell script) on PATH, so they do not depend on one being installed
#![cfg(unix)]

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

struct Site(PathBuf);

/// A PATH that starts with a folder holding a stand-in `worker-build` that prints the version Hermet expects.
/// `--mode` turns the deploy checks on, and those look for worker-build; with the stand-in the result is the same on a
/// machine that has the real one and on one that has none (its origin cannot be verified, which is a `tool.` warning).
fn path_with_worker_build() -> std::ffi::OsString {
    use std::os::unix::fs::PermissionsExt;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/check-rust-tools");
    let script = dir.join("worker-build");
    if !script.exists() {
        fs::create_dir_all(&dir).unwrap();
        // Written under another name and renamed, so a test running in parallel never sees a half-written script
        // (the tests of this file run as threads of one process: the name has the thread in it too, or two of them
        // write and rename the same file, and the second rename finds nothing; seen on macOS, 2026-11-29)
        let tmp = dir.join(format!(
            "worker-build.{}.{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::write(&tmp, "#!/bin/sh\necho 'worker-build 0.9.0'\n").unwrap();
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755)).unwrap();
        fs::rename(&tmp, &script).unwrap();
    }
    let mut paths = vec![dir];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    std::env::join_paths(paths).unwrap()
}

/// `default` needs a variable that is never set in these tests, so a run that evaluates `default` when it was asked for
/// `dev` fails. `dev` needs nothing.
const CLOUDFLARE_RS: &str = r#"use hermet_config::*;
pub fn site() -> Site { Site::new(default).mode("dev", dev) }
fn base() -> Config { Config::new() }
fn default(ctx: &Ctx) -> Result<Config, ConfigError> {
    Ok(base().worker(Worker::new(format!("check-site-{}", ctx.require_env("HERMET_CHECK_TEST_NEVER_SET")?)).compatibility_date("2026-11-13")))
}
fn dev(_: &Ctx) -> Result<Config, ConfigError> { Ok(base().worker(Worker::new("check-site-dev").compatibility_date("2026-11-13"))) }
"#;

impl Site {
    fn new(tag: &str, cloudflare_rs: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("hermet-check-rust-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src/pages")).unwrap();
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let dep = |name: &str| {
            format!(
                "{name} = {{ path = {:?} }}",
                crates.join(name).to_string_lossy()
            )
        };
        // The package name is the site's own. The --full builds share one target directory, and Cargo tells packages
        // apart there by name and by their path relative to the workspace root, which is the same (empty) for every one
        // of these sites: with one name, two tests building at once would run each other's build script
        fs::write(
            dir.join("Cargo.toml"),
            format!("[package]\nname = \"check-site-{tag}\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[lib]\ncrate-type = [\"cdylib\"]\n\n[build-dependencies]\n{}\n{}\n\n[workspace]\n", dep("hermet-build"), dep("hermet-config")),
        )
        .unwrap();
        fs::write(dir.join("build.rs"), "#[path = \"cloudflare.rs\"]\nmod site;\nfn main() {\n    hermet_build::run_site(&site::site());\n}\n").unwrap();
        fs::write(dir.join("src/lib.rs"), "").unwrap();
        fs::write(dir.join("src/pages/home.html"), "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>t</title>\n</head>\n<body>\n<p>{message}</p>\n</body>\n</html>\n").unwrap();
        fs::write(dir.join("cloudflare.rs"), cloudflare_rs).unwrap();
        Site(dir)
    }

    fn write(&self, name: &str, content: &str) {
        fs::write(self.0.join(name), content).unwrap();
    }

    /// `hermet check --format json …`: the exit code, the error codes, the warning codes, and the whole JSON.
    /// worker-build checks (`tool.…`) are left out so the tests pass on machines without it.
    fn check(&self, args: &[&str]) -> (i32, Vec<String>, Vec<String>, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_hermet"))
            .args(["check", "--format", "json"])
            .args(args)
            .current_dir(&self.0)
            // The --full builds share one target directory (the build script's dependencies are built once)
            .env(
                "CARGO_TARGET_DIR",
                Path::new(env!("CARGO_MANIFEST_DIR")).join("target/check-rust-sites"),
            )
            .env("PATH", path_with_worker_build())
            .env_remove("HERMET_CHECK_TEST_NEVER_SET")
            .env_remove("HERMET_MODE")
            .env_remove("RUSTFLAGS")
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .output()
            .unwrap();
        let json = String::from_utf8(out.stdout).unwrap();
        assert!(
            json.starts_with("{\"ok\":"),
            "not JSON: {json}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let codes = |severity: &str| -> Vec<String> {
            json.split(&format!("{{\"severity\":\"{severity}\",\"code\":\""))
                .skip(1)
                .map(|rest| rest.split('"').next().unwrap().to_string())
                .filter(|code| !code.starts_with("tool."))
                .collect()
        };
        (
            out.status.code().unwrap(),
            codes("error"),
            codes("warning"),
            json,
        )
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Reproduce Cargo retaining the site's direct dependency after another package raises its minimum.
/// Two local patches supply both versions without the network or a registry cache.
#[test]
fn check_and_build_name_the_crate_held_back_by_the_lockfile() {
    let site = Site::new("locked", CLOUDFLARE_RS);
    let package = |name: &str, version: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"{version}\"\nedition = \"2021\"\n[workspace]\n")
    };
    for (dir, name, version) in [
        ("old", "hermet-test-shared", "1.0.0"),
        ("other", "hermet-test-shared", "2.0.0"),
        ("new", "hermet-test-shared", "1.1.0"),
        ("helper", "helper", "1.0.0"),
    ] {
        fs::create_dir_all(site.0.join(dir).join("src")).unwrap();
        site.write(&format!("{dir}/Cargo.toml"), &package(name, version));
        site.write(&format!("{dir}/src/lib.rs"), "");
    }
    let manifest = package("site", "1.0.0")
        + r#"exclude = ["old", "new", "other", "helper"]
[dependencies]
hermet-test-shared = "1"
second = { package = "hermet-test-shared", version = "2" }
helper = { path = "helper" }
[patch.crates-io]
hermet-test-shared = { path = "old" }
other = { package = "hermet-test-shared", path = "other" }
"#;
    site.write("Cargo.toml", &manifest);
    let cargo = |args: &[&str]| {
        Command::new("cargo")
            .args(args)
            .arg("--offline")
            .current_dir(&site.0)
            .status()
            .unwrap()
    };
    assert!(cargo(&["generate-lockfile"]).success());
    site.write(
        "Cargo.toml",
        &(manifest + "newer = { package = \"hermet-test-shared\", path = \"new\" }\n"),
    );
    site.write(
        "helper/Cargo.toml",
        &(package("helper", "1.0.0") + "[dependencies]\nhermet-test-shared = \"1.1\"\n"),
    );
    for args in [&["check", "--format", "json"][..], &["build"]] {
        let out = Command::new(env!("CARGO_BIN_EXE_hermet"))
            .args(args)
            .env("CARGO_NET_OFFLINE", "true")
            .current_dir(&site.0)
            .output()
            .unwrap();
        let (stdout, stderr) = (
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );
        assert!(
            !out.status.success() && stderr.contains("failed to select a version"),
            "{stdout}\n{stderr}"
        );
        assert!(
            stdout.contains("cargo update -p hermet-test-shared@1.0.0"),
            "{stdout}\n{stderr}"
        );
    }
    assert!(cargo(&["update", "-p", "hermet-test-shared@1.0.0"]).success());
}

/// A mistake the site checks find without the configuration and without compiling: component CSS that does not start from
/// a class of its own file.
const BAD_TEMPLATE: &str = "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>t</title>\n{hermet:head}\n</head>\n<body>\n<p>{message}</p>\n<style>button { color: red; }</style>\n</body>\n</html>\n";

#[test]
fn a_mode_is_checked_alone_and_without_one_every_mode_is_evaluated() {
    let site = Site::new("modes", CLOUDFLARE_RS);
    // --mode dev: only dev is evaluated (default would fail), and --env is another name for --mode
    for flag in ["--mode", "--env"] {
        let (code, errors, warnings, json) = site.check(&[flag, "dev"]);
        assert_eq!(
            (code, errors.as_slice(), warnings.as_slice()),
            (0, &[][..], &[][..]),
            "{json}"
        );
    }
    // --mode default: its variable is not set
    let (code, errors, _, json) = site.check(&["--mode", "default"]);
    assert_eq!(
        (code, errors.as_slice()),
        (1, &["config.env_missing".to_string()][..]),
        "{json}"
    );
    assert!(
        json.contains("the environment variable HERMET_CHECK_TEST_NEVER_SET is not set"),
        "{json}"
    );
    // No mode: every mode is evaluated. default only lacks a variable here: a warning, not a failure, and since default
    // is the one the site-wide checks run on, they are reported as skipped
    let (code, errors, warnings, json) = site.check(&[]);
    assert_eq!((code, errors.as_slice()), (0, &[][..]), "{json}");
    assert_eq!(
        warnings,
        ["config.mode_skipped", "config.checks_skipped"],
        "{json}"
    );
    // The same site with --deploy and no mode: the deploy target is default, and it could not be evaluated, so nothing
    // about the deploy target was checked. That is an error (exit 1), naming default's missing variable; it is not the
    // warning it is for a plain check
    let (code, errors, warnings, json) = site.check(&["--deploy"]);
    assert_eq!(
        (code, errors.as_slice()),
        (1, &["config.env_missing".to_string()][..]),
        "{json}"
    );
    assert!(
        json.contains("the environment variable HERMET_CHECK_TEST_NEVER_SET is not set"),
        "{json}"
    );
    assert_eq!(warnings, ["config.checks_skipped"], "{json}");
    // A mode that is not registered
    let (code, errors, _, json) = site.check(&["--mode", "staging"]);
    assert_eq!(
        (code, errors.as_slice()),
        (1, &["config.mode_unknown".to_string()][..]),
        "{json}"
    );
    assert!(
        json.contains("there is no mode \\\"staging\\\" (modes: default, dev)"),
        "{json}"
    );
}

#[test]
fn the_other_checks_run_when_the_configuration_cannot_be_evaluated() {
    // The mode is not registered: the template mistake is still found
    let site = Site::new("continue", CLOUDFLARE_RS);
    site.write("src/pages/home.html", BAD_TEMPLATE);
    let (code, errors, warnings, json) = site.check(&["--mode", "staging"]);
    assert_eq!(code, 1);
    assert_eq!(
        errors.first().map(String::as_str),
        Some("config.mode_unknown"),
        "{json}"
    );
    assert_eq!(
        errors,
        ["config.mode_unknown", "css.invalid"],
        "the template problem is reported too: {json}"
    );
    assert_eq!(warnings, ["config.checks_skipped"], "{json}");
    let template_code = errors[1].clone();
    // cloudflare.rs does not compile: one diagnostic for that, and the same template problem
    site.write(
        "cloudflare.rs",
        "use hermet_config::*;\npub fn site() -> Site { Site::new(nothing_by_this_name) }\n",
    );
    let (code, errors, warnings, json) = site.check(&["--mode", "dev"]);
    assert_eq!(
        (code, errors.as_slice()),
        (
            1,
            &["config.unevaluated".to_string(), template_code.clone()][..]
        ),
        "{json}"
    );
    assert_eq!(warnings, ["config.checks_skipped"], "{json}");
    // With the configuration evaluated, only the template problem is left
    site.write("cloudflare.rs", CLOUDFLARE_RS);
    let (code, errors, warnings, json) = site.check(&["--mode", "dev"]);
    assert_eq!(
        (code, errors.as_slice(), warnings.as_slice()),
        (1, &[template_code][..], &[][..]),
        "{json}"
    );
}

/// Without a mode, the configuration of every mode that can be evaluated is checked, not only default's:
/// a flag Hermet does not allow, written only in dev, is reported under dev.
#[test]
fn a_mistake_in_another_modes_configuration_is_found_without_naming_the_mode() {
    let only_dev = CLOUDFLARE_RS
        // default can be evaluated here, so the site-wide checks have something to run on
        .replace("ctx.require_env(\"HERMET_CHECK_TEST_NEVER_SET\")?", "\"x\"")
        .replace("Ok(base().worker(Worker::new(\"check-site-dev\").compatibility_date(\"2026-11-13\")))", "Ok(base().worker(Worker::new(\"check-site-dev\").compatibility_date(\"2026-11-13\").compatibility_flags([\"disable_ctx_exports\"])))");
    let site = Site::new("other-mode", &only_dev);
    let (code, errors, _, json) = site.check(&[]);
    assert_eq!((code, errors.len()), (1, 1), "{json}");
    assert!(
        json.contains("disable_ctx_exports")
            && json.contains("\"env\":\"dev\"")
            && json.contains("\"file\":\"cloudflare.rs\""),
        "{json}"
    );
    // default itself is fine
    let (code, errors, _, json) = site.check(&["--mode", "default"]);
    assert_eq!((code, errors.as_slice()), (0, &[][..]), "{json}");
}

/// A problem that is not one mode's (the registration itself), with a tab and a line break in its text, arrives as one
/// diagnostic with its own code, under no mode, whether or not a mode is named. (With tab-separated lines, the fourth field
/// made it look like a mode's problem, with the code taken for the mode's name.)
#[test]
fn a_registration_problem_with_tabs_and_line_breaks_is_one_diagnostic() {
    // A site() that reports its own registration as wrong would need hermet-config's internals; a duplicate name does it,
    // and the tab and line break are in a mode's own error, which travels the same way
    let twice = CLOUDFLARE_RS.replace(
        "Site::new(default).mode(\"dev\", dev)",
        "Site::new(default).mode(\"dev\", dev).mode(\"dev\", dev)",
    );
    let site = Site::new("registration", &twice);
    for args in [&[][..], &["--mode", "dev"][..]] {
        let (code, errors, _, json) = site.check(args);
        assert_eq!(
            (code, errors.as_slice()),
            (1, &["config.modes_invalid".to_string()][..]),
            "{args:?}: {json}"
        );
        assert!(json.contains("\"code\":\"config.modes_invalid\",\"file\":\"cloudflare.rs\",\"line\":null,\"env\":null"), "{args:?}: {json}");
        assert!(
            json.contains("the mode \\\"dev\\\" is registered twice"),
            "{args:?}: {json}"
        );
    }
    let multiline = CLOUDFLARE_RS.replace(
        "Ok(base().worker(Worker::new(\"check-site-dev\").compatibility_date(\"2026-11-13\")))",
        "Err(ConfigError::Invalid(\"first\\tsecond\\nthird\".to_string()))",
    );
    let site = Site::new("multiline", &multiline);
    for args in [&[][..], &["--mode", "dev"][..]] {
        let (code, errors, _, json) = site.check(args);
        assert_eq!(code, 1, "{args:?}: {json}");
        // One diagnostic for it, under dev, with the whole text
        assert_eq!(
            errors.iter().filter(|c| *c == "config.invalid").count(),
            1,
            "{args:?}: {json}"
        );
        assert!(
            !errors.contains(&"config.error".to_string()),
            "{args:?}: {json}"
        );
        assert!(
            json.contains("\"env\":\"dev\",\"key\":null,\"message\":\"first\\tsecond\\nthird\""),
            "{args:?}: {json}"
        );
    }
}

/// A problem text with a tab in it stays one text.
#[test]
fn a_tab_in_a_problem_text_does_not_break_the_line() {
    let tabbed = CLOUDFLARE_RS.replace(
        "Ok(base().worker(Worker::new(\"check-site-dev\").compatibility_date(\"2026-11-13\")))",
        "Err(ConfigError::Invalid(\"left\\tright\".to_string()))",
    );
    let site = Site::new("tab", &tabbed);
    for args in [&["--mode", "dev"][..], &[][..]] {
        let (code, errors, _, json) = site.check(args);
        assert_eq!(code, 1, "{json}");
        assert!(
            errors.contains(&"config.invalid".to_string())
                && !errors.contains(&"config.error".to_string()),
            "{json}"
        );
        assert!(json.contains("left\\tright"), "{json}");
    }
}

#[test]
fn problems_in_the_configuration_name_cloudflare_rs_and_stop_the_deploy_checks() {
    // A flag Hermet does not allow: found by the site-wide checks on the resolved environment
    let site = Site::new("problem", &CLOUDFLARE_RS.replace("Worker::new(\"check-site-dev\").compatibility_date(\"2026-11-13\")", "Worker::new(\"check-site-dev\").compatibility_date(\"2026-11-13\").compatibility_flags([\"disable_ctx_exports\"])"));
    let (code, errors, _, json) = site.check(&["--mode", "dev"]);
    assert_eq!((code, errors.len()), (1, 1), "{json}");
    assert!(
        json.contains("\"file\":\"cloudflare.rs\"") && !json.contains("wrangler.toml"),
        "{json}"
    );
    // A value hermet-config refuses at evaluation: a Worker name that cannot be used, under the code of the deploy checks
    let site = Site::new(
        "invalid",
        &CLOUDFLARE_RS.replace(
            "Worker::new(\"check-site-dev\")",
            "Worker::new(\"check-site-dev-\")",
        ),
    );
    let (code, errors, _, json) = site.check(&["--mode", "dev", "--deploy"]);
    assert_eq!(
        (code, errors.as_slice()),
        (1, &["deploy.name_invalid".to_string()][..]),
        "{json}"
    );
}

/// `--full --mode dev`: the config runner and the site's build script both evaluate dev. `default` cannot be evaluated in
/// this site, so if the mode did not reach the build script (HERMET_MODE), its build script would stop and cargo build fail.
#[test]
fn full_passes_the_mode_to_the_build_script() {
    // --full runs cargo build for the Worker target. Without it every assertion below fails on cargo's own error, which
    // does not say that the machine is missing a prerequisite rather than that Hermet is wrong. The test is not skipped
    let installed = Command::new("rustup")
        .args(["target", "list", "--installed"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string());
    if let Ok(list) = &installed {
        assert!(
            list.lines().any(|l| l.trim() == "wasm32-unknown-unknown"),
            "test setup: this test needs the Rust target wasm32-unknown-unknown, which is not installed here. Run: rustup target add wasm32-unknown-unknown"
        );
    }
    let site = Site::new("full", CLOUDFLARE_RS);
    let (code, errors, _, json) = site.check(&["--mode", "dev", "--full"]);
    assert_eq!((code, errors.as_slice()), (0, &[][..]), "{json}");
    assert!(json.contains("\"cargo_check\":true"), "{json}");
    // The build script evaluated dev: the copy it wrote is dev's
    let copy = fs::read_to_string(site.0.join(".hermet/wrangler/dev.json"))
        .expect("the build script wrote dev's resolved configuration");
    assert!(copy.contains("\"name\":\"check-site-dev\""), "{copy}");
    assert!(!site.0.join(".hermet/wrangler/default.json").exists());

    // The other way round, to see the test can fail: a site whose default works and whose dev does not. --full without a
    // mode checks default; cargo build must evaluate default too, not a HERMET_MODE left in the caller's environment
    let swapped = CLOUDFLARE_RS.replace(
        "Site::new(default).mode(\"dev\", dev)",
        "Site::new(dev).mode(\"dev\", default)",
    );
    let site = Site::new("full-default", &swapped);
    let out = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["check", "--format", "json", "--mode", "default", "--full"])
        .current_dir(&site.0)
        .env(
            "CARGO_TARGET_DIR",
            Path::new(env!("CARGO_MANIFEST_DIR")).join("target/check-rust-sites"),
        )
        .env("PATH", path_with_worker_build())
        .env_remove("HERMET_CHECK_TEST_NEVER_SET")
        // What the caller's renderer holds must not win over --mode
        .env("HERMET_MODE", "dev")
        .output()
        .unwrap();
    let json = String::from_utf8(out.stdout).unwrap();
    assert!(
        json.contains("\"ok\":true") && json.contains("\"cargo_check\":true"),
        "{json}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(site.0.join(".hermet/wrangler/default.json").exists());
}

/// The diagnostics of one JSON result, as (code, file, env), sorted. worker-build checks (`tool.…`) are left out.
fn diagnostics(json: &str) -> Vec<(String, String, String)> {
    let field = |d: &str, name: &str| {
        d.split(&format!("\"{name}\":"))
            .nth(1)
            .map(|rest| {
                rest.split([',', '}'])
                    .next()
                    .unwrap()
                    .trim_matches('"')
                    .to_string()
            })
            .unwrap()
    };
    let mut list: Vec<_> = json
        .split("{\"severity\":")
        .skip(1)
        .map(|d| (field(d, "code"), field(d, "file"), field(d, "env")))
        .filter(|(code, _, _)| !code.starts_with("tool."))
        .collect();
    list.sort();
    list
}

/// Mistakes in one mode (`dev`), read as a program reads them (`--format json`) and as a person does: `config.*` codes (or
/// `deploy.*` for the deploy), `cloudflare.rs` as the file, the mode's name, and no TOML spelling.
#[test]
fn mistakes_are_reported_in_the_sites_terms() {
    // dev: two bindings on one KV namespace
    let rust = Site::new(
        "terms-rust",
        r#"use hermet_config::*;
pub fn site() -> Site { Site::new(default).mode("dev", dev) }
const A: Kv = Kv::binding("A");
const B: Kv = Kv::binding("B");
// default has the same two bindings (a name is one kind in every mode), each on its own namespace
fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(Worker::new("terms-site").compatibility_date("2026-11-13").env(A, bindings::kv().id("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")).env(B, bindings::kv().id("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"))))
}
fn dev(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(
        Worker::new("terms-site-dev").compatibility_date("2026-11-13").env(A, bindings::kv().id("0123456789abcdef0123456789abcdef")).env(B, bindings::kv().id("0123456789abcdef0123456789abcdef")),
    ))
}
"#,
    );
    let expected = |prefix: &str, file: &str| -> Vec<(String, String, String)> {
        let mut list: Vec<_> = [format!("{prefix}.binding_same_target")]
            .into_iter()
            .map(|code| (code, file.to_string(), "dev".to_string()))
            .collect();
        list.sort();
        list
    };
    // --mode and --env are two names for the same flag
    for flag in ["--mode", "--env"] {
        let (code, _, _, json) = rust.check(&[flag, "dev"]);
        assert_eq!(
            (code, diagnostics(&json)),
            (1, expected("config", "cloudflare.rs")),
            "{json}"
        );
    }
    // No wrangler.* code and no TOML spelling
    let (_, _, _, json) = rust.check(&["--mode", "dev"]);
    for toml_word in ["wrangler.", "[env.", "[[", "[vars]"] {
        assert!(!json.contains(toml_word), "{toml_word} in {json}");
    }

    // Without a mode, dev's mistakes are reported under dev's name (the deploy checks are for default, so a placeholder
    // in dev would not be among them)
    let without = |list: Vec<(String, String, String)>| {
        list.into_iter()
            .filter(|(code, _, _)| code != "deploy.placeholder")
            .collect::<Vec<_>>()
    };
    let (code, _, _, json) = rust.check(&[]);
    assert_eq!(
        (code, diagnostics(&json)),
        (1, without(expected("config", "cloudflare.rs"))),
        "{json}"
    );

    // For people: the place is named as the site names it
    let text = |site: &Site, flag: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_hermet"))
            .args(["check", flag, "dev"])
            .current_dir(&site.0)
            .env("PATH", path_with_worker_build())
            .env_remove("HERMET_MODE")
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).to_string()
    };
    let out = text(&rust, "--mode");
    assert!(out.contains("error [config.binding_same_target] cloudflare.rs: mode dev: the kv_namespaces bindings A and B point to the same storage"), "{out}");
    assert!(
        !out.contains("[env.") && !out.contains("wrangler.toml"),
        "{out}"
    );

    // Mistakes hermet-config finds when the mode is evaluated (it stops at the first): (what dev's configuration is, the code)
    let config_of = |dev: &str| {
        format!(
            "use hermet_config::*;\npub fn site() -> Site {{ Site::new(default).mode(\"dev\", dev) }}\nconst A: Kv = Kv::binding(\"A\");\nconst B: Kv = Kv::binding(\"B\");\nfn default(_: &Ctx) -> Result<Config, ConfigError> {{ Ok(Config::new().worker(Worker::new(\"terms-site\").compatibility_date(\"2026-11-13\"))) }}\nfn dev(ctx: &Ctx) -> Result<Config, ConfigError> {{ let _ = (A, B, ctx); {dev} }}\n"
        )
    };
    for (dev, rust_code) in [
        // An old date: a later one is needed
        (
            r#"Ok(Config::new().worker(Worker::new("terms-site-dev").compatibility_date("2025-01-01")))"#,
            "config.compatibility_date_old",
        ),
        // A placeholder left in: the real ID is to be filled in
        (
            r#"Ok(Config::new().worker(Worker::new("terms-site-dev").compatibility_date("2026-11-13").env(A, bindings::kv().id("<kv-id>"))))"#,
            "deploy.placeholder",
        ),
        // A date that is not a date (the value is to be corrected, not moved later)
        (
            r#"Ok(Config::new().worker(Worker::new("terms-site-dev").compatibility_date("2026-13-40")))"#,
            "config.compatibility_date_invalid",
        ),
        // A site's own rule in a mode's function, which is the general config.invalid
        (
            r#"Err(ConfigError::Invalid(format!("mode {} needs a region", ctx.mode())))"#,
            "config.invalid",
        ),
    ] {
        rust.write("cloudflare.rs", &config_of(dev));
        let (code, errors, _, json) = rust.check(&["--mode", "dev"]);
        assert_eq!(
            (code, errors.as_slice()),
            (1, &[rust_code.to_string()][..]),
            "{json}"
        );
        assert!(
            diagnostics(&json).contains(&(
                rust_code.to_string(),
                "cloudflare.rs".to_string(),
                "dev".to_string()
            )),
            "{rust_code}: {json}"
        );
    }

    // A message quotes the site's own values as they are, whatever they contain: here a namespace ID made of TOML words
    let odd = "x the top level [env.dev] [[kv_namespaces]] in [vars] wrangler.toml x";
    rust.write("cloudflare.rs", &config_of(&format!(r#"Ok(Config::new().worker(Worker::new("terms-site-dev").compatibility_date("2026-11-13").env(A, bindings::kv().id("{odd}")).env(B, bindings::kv().id("{odd}"))))"#)));
    let (code, errors, _, json) = rust.check(&["--mode", "dev"]);
    assert_eq!(
        (code, errors.as_slice()),
        (1, &["config.binding_same_target".to_string()][..]),
        "{json}"
    );
    assert!(json.contains(&format!("the kv_namespaces bindings A and B point to the same storage in production (id = {odd})")), "{json}");
}

/// Two modes, each with one storage binding called STORE. `default` is `default_store`, `dev` is `dev_store`.
fn two_stores(default_store: &str, dev_store: &str) -> String {
    format!(
        r#"use hermet_config::*;
pub fn site() -> Site {{ Site::new(default).mode("dev", dev) }}
const STORE_KV: Kv = Kv::binding("STORE");
const STORE_D1: D1 = D1::binding("STORE");
fn base() -> Config {{ Config::new() }}
fn default(_: &Ctx) -> Result<Config, ConfigError> {{ let _ = (STORE_KV, STORE_D1); Ok(base().worker(Worker::new("stores-site").compatibility_date("2026-11-13"){default_store})) }}
fn dev(_: &Ctx) -> Result<Config, ConfigError> {{ Ok(base().worker(Worker::new("stores-site-dev").compatibility_date("2026-11-13"){dev_store})) }}
"#
    )
}

/// The site's code uses one typed constant per binding name, so a name must be the same kind of storage in every mode.
/// What it connects to is each mode's own: the check on kinds must not ask for the same storage.
#[test]
fn a_binding_name_must_be_one_kind_in_every_mode_and_may_connect_to_different_storage() {
    let kv = |id: &str| format!(r#".env(STORE_KV, bindings::kv().id("{id}"))"#);
    // STORE is a KV namespace in default and a D1 database in dev
    let site = Site::new(
        "stores-kinds",
        &two_stores(
            &kv("0123456789abcdef0123456789abcdef"),
            r#".env(STORE_D1, bindings::d1().id("11111111-2222-3333-4444-555555555555"))"#,
        ),
    );
    let (code, errors, _, json) = site.check(&[]);
    assert_eq!(
        (code, errors.as_slice()),
        (1, &["config.bindings_differ".to_string()][..]),
        "{json}"
    );
    assert!(
        json.contains(
            "the binding STORE is a KV namespace in mode default and a D1 database in mode dev"
        ),
        "{json}"
    );
    // It is about the two modes together, not inside one of them
    assert!(
        diagnostics(&json).contains(&(
            "config.bindings_differ".to_string(),
            "cloudflare.rs".to_string(),
            "null".to_string()
        )),
        "{json}"
    );

    // STORE is a KV namespace in both, and each mode has its own namespace: nothing to report
    let site = Site::new(
        "stores-targets",
        &two_stores(
            &kv("0123456789abcdef0123456789abcdef"),
            &kv("fedcba9876543210fedcba9876543210"),
        ),
    );
    let (code, errors, _, json) = site.check(&[]);
    assert_eq!((code, errors.as_slice()), (0, &[][..]), "{json}");
    // ... and the two modes do connect it to different namespaces
    for (mode, id) in [
        ("default", "0123456789abcdef0123456789abcdef"),
        ("dev", "fedcba9876543210fedcba9876543210"),
    ] {
        let (code, errors, _, json) = site.check(&["--mode", mode, "--full"]);
        assert_eq!((code, errors.as_slice()), (0, &[][..]), "{json}");
        let built =
            fs::read_to_string(site.0.join(format!(".hermet/wrangler/{mode}.json"))).unwrap();
        assert!(
            built.contains(&format!(
                r#""kv_namespaces":[{{"binding":"STORE","id":"{id}"}}]"#
            )),
            "{mode}: {built}"
        );
    }

    // A binding that only one mode has is a difference too (the constant would not exist in the other mode's build)
    let site = Site::new(
        "stores-missing",
        &two_stores(&kv("0123456789abcdef0123456789abcdef"), ""),
    );
    let (code, errors, _, json) = site.check(&[]);
    assert_eq!(
        (code, errors.as_slice()),
        (1, &["config.bindings_differ".to_string()][..]),
        "{json}"
    );
    assert!(
        json.contains("the binding STORE (a KV namespace) is in mode default and not in mode dev"),
        "{json}"
    );
}

/// The three mistakes a person writing `cloudflare.rs` is most likely to make, read as that person reads them (the text
/// output): the exit code, and a line that names the mode and what to change, so they can fix it without the source.
/// dev needs DEV_SUFFIX and gives STORE another kind of storage than default does.
#[test]
fn common_mistakes_name_the_mode_and_what_to_change() {
    let site = Site::new(
        "misuse",
        r#"use hermet_config::*;
pub fn site() -> Site { Site::new(default).mode("dev", dev) }
const STORE_KV: Kv = Kv::binding("STORE");
const STORE_D1: D1 = D1::binding("STORE");
fn base() -> Config { Config::new() }
fn default(_: &Ctx) -> Result<Config, ConfigError> { let _ = STORE_D1; Ok(base().worker(Worker::new("misuse-site").compatibility_date("2026-11-13").env(STORE_KV, bindings::kv().id("0123456789abcdef0123456789abcdef")))) }
fn dev(ctx: &Ctx) -> Result<Config, ConfigError> { Ok(base().worker(Worker::new(format!("misuse-site-{}", ctx.require_env("HERMET_CHECK_TEST_DEV_SUFFIX")?)).compatibility_date("2026-11-13").env(STORE_D1, bindings::d1().id("11111111-2222-3333-4444-555555555555")))) }
"#,
    );
    let text = |args: &[&str], suffix: Option<&str>| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_hermet"));
        cmd.arg("check")
            .args(args)
            .current_dir(&site.0)
            .env("PATH", path_with_worker_build())
            .env_remove("HERMET_MODE")
            .env_remove("HERMET_CHECK_TEST_DEV_SUFFIX");
        if let Some(v) = suffix {
            cmd.env("HERMET_CHECK_TEST_DEV_SUFFIX", v);
        }
        let out = cmd.output().unwrap();
        (
            out.status.code().unwrap(),
            String::from_utf8_lossy(&out.stdout).to_string(),
        )
    };

    // 1. A mode that does not exist: the line names it and lists the modes there are
    let (code, out) = text(&["--mode", "staging"], None);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("error [config.mode_unknown] cloudflare.rs: mode staging: there is no mode \"staging\" (modes: default, dev)"), "{out}");

    // 2. A variable the mode needs is not set: named with the mode, when that mode is checked
    let (code, out) = text(&["--mode", "dev"], None);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("error [config.env_missing] cloudflare.rs: mode dev: the environment variable HERMET_CHECK_TEST_DEV_SUFFIX is not set"), "{out}");
    // Without a mode it is a warning (exit 0) that says how to check that mode. dev's other mistake (3) is not found
    // until it can be evaluated
    let (code, out) = text(&[], None);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("warning [config.mode_skipped] cloudflare.rs: mode dev: mode dev was not evaluated: the environment variable HERMET_CHECK_TEST_DEV_SUFFIX is not set. Pass --mode dev with its variables set to check it"), "{out}");
    assert!(!out.contains("config.bindings_differ"), "{out}");

    // 3. With the variable set: one binding name, a different kind of storage in each mode. Both modes and both kinds
    // are named, and the rule to follow
    let (code, out) = text(&[], Some("x"));
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("error [config.bindings_differ] cloudflare.rs: the binding STORE is a KV namespace in mode default and a D1 database in mode dev. A binding name must be the same kind in every mode"), "{out}");
}

/// `hermet check` finds what stops a Preview before one is made. A deploy's own checks do not evaluate it
#[test]
fn the_configuration_for_previews_is_checked_with_the_modes() {
    let site = |call: &str, preview: &str| {
        Site::new(
            "previews",
            &format!(
                r#"use hermet_config::*;
const STORE: Kv = Kv::binding("STORE");
pub fn site() -> Site {{ Site::new(default){call} }}
fn default(_: &Ctx) -> Result<Config, ConfigError> {{ Ok(Config::new().worker(Worker::new("previews-site").compatibility_date("2026-11-13").env(STORE, bindings::kv().id("0123456789abcdef0123456789abcdef")))) }}
#[allow(dead_code)]
fn preview(_ctx: &Ctx) -> Result<Preview, ConfigError> {{ Ok(Preview::new().env(STORE, bindings::kv().id({preview}))) }}
"#
            ),
        )
    };
    let check = |site: &Site, args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_hermet"))
            .arg("check")
            .args(args)
            .current_dir(&site.0)
            .env("PATH", path_with_worker_build())
            .env_remove("HERMET_MODE")
            .output()
            .unwrap();
        (
            out.status.code().unwrap(),
            String::from_utf8_lossy(&out.stdout).to_string(),
        )
    };
    let call = ".preview(preview)";
    let shared = site(call, "\"0123456789ABCDEF0123456789abcdef\"");
    let (code, out) = check(&shared, &[]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("error [config.preview_invalid] cloudflare.rs: for Previews: STORE in Site::preview connects to what production's STORE does (a KV namespace)"), "{out}");
    // A mode that is named is checked alone
    let (code, out) = check(&shared, &["--mode", "default"]);
    assert_eq!(code, 0, "{out}");

    let (code, out) = check(
        &site(call, "_ctx.require_env(\"HERMET_CHECK_TEST_PREVIEW_ID\")?"),
        &[],
    );
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("warning [config.preview_skipped] cloudflare.rs: for Previews: ")
            && out.contains("HERMET_CHECK_TEST_PREVIEW_ID is not set"),
        "{out}"
    );

    // A site that has no Previews is told nothing
    for (call, own) in [("", "x"), (call, "ffff456789abcdef0123456789abcdef")] {
        let (code, out) = check(&site(call, &format!("\"{own}\"")), &[]);
        assert!(code == 0 && !out.contains("preview"), "{out}");
    }
}

fn copy(from: &Path, to: &Path) {
    if from.is_dir() {
        fs::create_dir_all(to).unwrap();
        for e in fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            copy(&e.path(), &to.join(e.file_name()));
        }
    } else {
        fs::copy(from, to).unwrap();
    }
}

/// The typed constants reach the site's code: the build writes one per storage binding of `cloudflare.rs`
/// (`hermet::bindings!()`), and the App manifest takes them by kind. A D1 constant is accepted where a D1 is declared
/// (`App::shared_d1`); a KV constant there does not compile.
///
/// The site is examples/prerender-worker (a real Worker crate, compiled for wasm32 by `hermet check --full`) with a
/// `cloudflare.rs` that has a D1 and a KV namespace. Needs the wasm32-unknown-unknown target and the sample's
/// dependencies (as building any sample does).
#[test]
fn a_generated_constant_is_accepted_only_where_its_kind_is() {
    let installed = Command::new("rustup")
        .args(["target", "list", "--installed"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string());
    if let Ok(list) = &installed {
        assert!(list.lines().any(|l| l.trim() == "wasm32-unknown-unknown"), "test setup: this test needs the Rust target wasm32-unknown-unknown, which is not installed here. Run: rustup target add wasm32-unknown-unknown");
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let from = repo.join("examples/prerender-worker");
    let dir = std::env::temp_dir().join(format!(
        "hermet-check-rust-constants-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    copy(&from.join("src"), &dir.join("src"));
    fs::copy(repo.join("Cargo.lock"), dir.join("Cargo.lock")).unwrap();
    let root_toml = fs::read_to_string(repo.join("Cargo.toml")).unwrap();
    let crates = repo.join("crates").to_string_lossy().to_string();
    let mut toml = fs::read_to_string(from.join("Cargo.toml"))
        .unwrap()
        .replace("path = \"../../crates/", &format!("path = \"{crates}/"));
    toml = toml.replace(
        "worker = { workspace = true }",
        root_toml
            .lines()
            .find(|l| l.starts_with("worker = "))
            .unwrap(),
    );
    // (the sample is configured in cloudflare.rs itself and already has hermet-config in its build dependencies)
    toml.push_str("\n[workspace]\n\n");
    toml.push_str(&root_toml[root_toml.find("[profile.release]").unwrap()..]);
    fs::write(dir.join("Cargo.toml"), toml).unwrap();
    fs::write(dir.join("build.rs"), "#[path = \"cloudflare.rs\"]\nmod site;\nfn main() {\n    hermet_build::run_site(&site::site());\n}\n").unwrap();
    // The same names and kinds in both modes; dev has its own database and namespace
    fs::write(
        dir.join("cloudflare.rs"),
        r#"use hermet_config::*;
pub fn site() -> Site { Site::new(default).mode("dev", dev) }
pub const CATALOG: D1 = D1::binding("CATALOG");
pub const SESSIONS: Kv = Kv::binding("SESSIONS");
pub const FILES: R2 = R2::binding("FILES");
// Names the configuration accepts that are awkward as Rust constants: `_` cannot be an identifier at all (it gets no
// constant), `r#type` is a keyword, `my_cache` is not upper case
pub const UNDERSCORE: Kv = Kv::binding("_");
pub const KEYWORD: Kv = Kv::binding("type");
pub const LOWER: Kv = Kv::binding("my_cache");
fn base() -> Config { Config::new().build(Build::prerender()) }
fn worker(name: &str, n: char) -> Worker {
    let id = |k: char| format!("{}", [k, n].iter().collect::<String>().repeat(16));
    Worker::new(name)
        .compatibility_date("2026-11-13")
        .env(CATALOG, bindings::d1().id(format!("{n}1111111-2222-3333-4444-555555555555")))
        .env(SESSIONS, bindings::kv().id(id('a')))
        .env(UNDERSCORE, bindings::kv().id(id('b')))
        .env(KEYWORD, bindings::kv().id(id('c')))
        .env(LOWER, bindings::kv().id(id('d')))
        .env(FILES, bindings::r2().name(format!("files-{n}")))
}
fn default(_: &Ctx) -> Result<Config, ConfigError> { Ok(base().worker(worker("constants-site", '1'))) }
fn dev(_: &Ctx) -> Result<Config, ConfigError> { Ok(base().worker(worker("constants-site-dev", '9'))) }
"#,
    )
    .unwrap();
    // The site's code: the generated constants in a module, and the D1 declared as shared data in the App manifest
    let lib = dir.join("src/lib.rs");
    let text = fs::read_to_string(&lib).unwrap();
    assert!(text.contains("mod manifest;\n"));
    // (warnings are errors in this site, as some sites build: the generated constants must not warn; the uses below
    // are the places the samples pass a binding to outside the manifest: a shared-data query and an R2 file)
    let uses = r#"#![deny(warnings)]
pub mod bindings {
    hermet::bindings!();
}
pub async fn count(shared: &hermet::Shared) -> hermet::Result<Option<()>> {
    shared.first(bindings::CATALOG, "SELECT 1", &[]).await
}
pub fn file() -> hermet::File {
    hermet::File::r2(hermet::FileKind::Mpeg, bindings::FILES, "public/a.mp3")
}
pub fn other_names() -> [hermet::Kv; 2] {
    [bindings::r#type, bindings::my_cache]
}
// A plain name of any lifetime is accepted where a binding is used, as before the typed constants: a function's
// argument passed on, and a name built at run time (borrowed and owned)
pub async fn count_in(shared: &hermet::Shared, db: &str) -> hermet::Result<Option<()>> {
    let _all: Vec<()> = shared.all(db, "SELECT 1", &[]).await?;
    shared.first(db, "SELECT 1", &[]).await
}
pub fn file_in(bucket: &str, n: u8) -> [hermet::File; 3] {
    let built = format!("{bucket}_{n}");
    [hermet::File::r2(hermet::FileKind::Mpeg, bucket, "a.mp3"), hermet::File::r2(hermet::FileKind::Mpeg, &built, "a.mp3"), hermet::File::r2(hermet::FileKind::Mpeg, built.clone(), "a.mp3")]
}
pub fn stores(bindings: &hermet::Bindings, name: &str) -> hermet::Result<()> {
    let built = name.to_string();
    bindings.d1(name)?;
    bindings.d1(bindings::CATALOG)?;
    bindings.kv(&built)?;
    bindings.kv(bindings::SESSIONS)?;
    Ok(())
}
// A shared-data KV (App::shared_kv; 2026-11-27): the four read-only methods of Shared, with a constant and with a plain
// name, and the writable store the scheduled job gets
pub async fn notices(shared: &hermet::Shared, name: &str) -> hermet::Result<(Option<String>, Option<Vec<String>>, Option<Vec<u8>>, Option<hermet::TrustedHtml>)> {
    let _plain: Option<String> = shared.kv_text(name, "k").await?;
    Ok((shared.kv_text(bindings::my_cache, "k").await?, shared.kv_json::<Vec<String>>(bindings::my_cache, "k").await?, shared.kv_bytes(bindings::my_cache, "k").await?, shared.kv_html(bindings::my_cache, "k").await?))
}
pub async fn job(ctx: hermet::context::Cron) -> hermet::Result<()> {
    let _store: worker::kv::KvStore = ctx.shared_kv(bindings::my_cache)?;
    Ok(())
}
WRONG_KIND
"#;
    let (docs, rest) = text
        .split_once("\npub mod components;")
        .expect("the sample's lib.rs changed");
    let write_lib = |wrong_kind: &str| {
        fs::write(
            &lib,
            format!(
                "{docs}\n{}\npub mod components;{rest}",
                uses.replace("WRONG_KIND", wrong_kind)
            ),
        )
        .unwrap()
    };
    write_lib("");
    let manifest = dir.join("src/manifest.rs");
    let text = fs::read_to_string(&manifest).unwrap();
    let app = "App::new(hermet::generated!())\n";
    assert!(text.contains(app), "the sample's manifest changed: {text}");
    let with_kv = |constant: &str, kv: &str| {
        fs::write(&manifest, text.replace(app, &format!("App::new(hermet::generated!())\n        .shared_d1(crate::bindings::{constant})\n        .shared_kv(crate::bindings::{kv})\n        .shared_r2(crate::bindings::FILES, \"public/\")\n        .cron(crate::job)\n"))).unwrap()
    };
    let with = |constant: &str| with_kv(constant, "my_cache");
    let check = |mode: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_hermet"))
            .args(["check", "--format", "json", "--full", "--mode", mode])
            .current_dir(&dir)
            .env("CARGO_TARGET_DIR", repo.join("target"))
            .env("PATH", path_with_worker_build())
            .env_remove("HERMET_MODE")
            .output()
            .unwrap();
        (
            String::from_utf8_lossy(&out.stdout).to_string(),
            String::from_utf8_lossy(&out.stderr).to_string(),
        )
    };

    // The D1 constant where a D1 is declared and the R2 constant where an R2 is: compiles, in either mode (the constants
    // are the same; only what they connect to differs). The binding called `_` is in the configuration and has no constant
    with("CATALOG");
    for mode in ["default", "dev"] {
        let (json, stderr) = check(mode);
        assert!(
            json.contains("\"ok\":true") && json.contains("\"cargo_check\":true"),
            "{mode}: {json}\n{stderr}"
        );
    }
    // The KV constant in the same place: the configuration checks pass (nothing is wrong in cloudflare.rs), the compiler stops it
    with("SESSIONS");
    let (json, stderr) = check("default");
    assert!(
        json.contains("\"errors\":0")
            && json.contains("\"cargo_check\":false")
            && json.contains("\"ok\":false"),
        "{json}\n{stderr}"
    );
    // The compiler names the line and the reason: a Kv is not a D1
    assert!(
        stderr.contains("the trait bound `hermet::D1: std::convert::From<Kv>` is not satisfied")
            && stderr.contains("src/manifest.rs"),
        "{stderr}"
    );

    // ... and a D1 constant where a shared-data KV is declared (App::shared_kv; 2026-11-27)
    with_kv("CATALOG", "CATALOG");
    let (json, stderr) = check("default");
    assert!(
        json.contains("\"errors\":0")
            && json.contains("\"cargo_check\":false")
            && json.contains("\"ok\":false"),
        "{json}\n{stderr}"
    );
    // (the compiler spells the kinds with or without the crate name, depending on what else is in scope)
    let named = [
        "the trait bound `hermet::Kv: std::convert::From<D1>` is not satisfied",
        "the trait bound `Kv: std::convert::From<hermet::D1>` is not satisfied",
    ];
    assert!(
        named.iter().any(|n| stderr.contains(n)) && stderr.contains("src/manifest.rs"),
        "{stderr}"
    );

    // The same where a binding is used at run time: a constant of another kind does not compile there either
    with("CATALOG");
    for (wrong, expected) in [ // the line, and the kind the place takes
        ("pub async fn wrong(shared: &hermet::Shared) -> hermet::Result<Option<()>> { shared.first(bindings::SESSIONS, \"SELECT 1\", &[]).await }", "D1"),
        ("pub fn wrong() -> hermet::File { hermet::File::r2(hermet::FileKind::Mpeg, bindings::CATALOG, \"a.mp3\") }", "R2"),
        ("pub fn wrong(b: &hermet::Bindings) -> hermet::Result<()> { b.kv(bindings::FILES).map(|_| ()) }", "Kv"),
        ("pub async fn wrong(shared: &hermet::Shared) -> hermet::Result<Option<String>> { shared.kv_text(bindings::CATALOG, \"k\").await }", "Kv"),
        ("pub fn wrong(ctx: &hermet::context::Cron) -> hermet::Result<()> { ctx.shared_kv(bindings::CATALOG).map(|_| ()) }", "Kv"),
    ] {
        write_lib(wrong);
        let (json, stderr) = check("default");
        assert!(json.contains("\"errors\":0") && json.contains("\"cargo_check\":false"), "{wrong}: {json}\n{stderr}");
        // (the compiler spells the kind with or without the crate name, depending on what else is in scope)
        let named = [format!("BindingName<{expected}>` is not satisfied"), format!("BindingName<hermet::{expected}>` is not satisfied")];
        assert!(named.iter().any(|n| stderr.contains(n)) && stderr.contains("src/lib.rs"), "{wrong}: {stderr}");
    }
    // Shared only reads a shared-data KV: it has no put and no delete, and does not hand out the store (2026-11-27)
    for (wrong, method) in [
        (
            "pub fn wrong(shared: &hermet::Shared) { let _ = shared.put(\"k\", \"v\"); }",
            "put",
        ),
        (
            "pub fn wrong(shared: &hermet::Shared) { let _ = shared.delete(\"k\"); }",
            "delete",
        ),
        (
            "pub fn wrong(shared: &hermet::Shared) { let _ = shared.kv_store(\"my_cache\"); }",
            "kv_store",
        ),
    ] {
        write_lib(wrong);
        let (json, stderr) = check("default");
        assert!(
            json.contains("\"errors\":0") && json.contains("\"cargo_check\":false"),
            "{wrong}: {json}\n{stderr}"
        );
        let refused = stderr.contains(&format!("no method named `{method}` found"))
            || stderr.contains(&format!("method `{method}` is private"));
        assert!(
            refused && stderr.contains("src/lib.rs"),
            "{wrong}: {stderr}"
        );
    }
    // ... and without the wrong line the site compiles again (the failures above were that line's)
    write_lib("");
    let (json, stderr) = check("default");
    assert!(json.contains("\"cargo_check\":true"), "{json}\n{stderr}");
    let _ = fs::remove_dir_all(&dir);
}

/// A site as `hermet new` writes it, reduced to one page that is a whole document and whose `load` is registered as it
/// is: no layout, no component, no page rendered at build time, no JS and no CSS. The tests below add their own pages, layout and Islands to it.
fn plain(dir: &Path) {
    fs::remove_dir_all(dir.join("src/components")).unwrap();
    fs::remove_dir_all(dir.join("src/bin")).unwrap();
    fs::remove_file(dir.join("src/global.css")).unwrap();
    // Each replacement must find its text: the helper follows what hermet new writes
    let edit = |file: &str, from: &str, to: &str| {
        let text = fs::read_to_string(dir.join(file)).unwrap();
        assert!(text.contains(from), "{file}: {from}");
        fs::write(dir.join(file), text.replace(from, to)).unwrap();
    };
    edit("src/lib.rs", "pub mod components;\n", "");
    edit("cloudflare.rs", ".build(Build::prerender())", "");
    let cargo = fs::read_to_string(dir.join("Cargo.toml")).unwrap();
    let (from, to) = (
        cargo.find("# The render program").unwrap(),
        cargo.find("[dependencies]").unwrap(),
    );
    fs::write(
        dir.join("Cargo.toml"),
        format!("{}{}", &cargo[..from], &cargo[to..]),
    )
    .unwrap();
    fs::write(dir.join("src/manifest.rs"), "use hermet::{App, Page};\n\nuse crate::pages::home;\n\npub fn app() -> App {\n    App::new(hermet::generated!())\n        .page(Page::at(\"/\", home::load).until_deploy())\n}\n").unwrap();
    fs::write(dir.join("src/pages/home.rs"), "use hermet::Result;\n\npub struct HomeView {\n    message: &'static str,\n}\nhermet::template!(HomeView, \"pages/home.html\");\n\npub async fn load() -> Result<HomeView> {\n    Ok(HomeView { message: \"Running on Hermet.\" })\n}\n").unwrap();
    fs::write(dir.join("src/pages/home.html"), "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>t</title>\n{hermet:head}\n</head>\n<body>\n<p>{message}</p>\n</body>\n</html>\n").unwrap();
}

/// A page's `load` function passed to `Page::at` as it is (2026-11-25): the eight shapes of its arguments and both shapes
/// of what it returns compile, and each misuse stops at compile time, for the reason it should. Compiled for
/// wasm32-unknown-unknown through `hermet check --full` (the runtime exists only there, so a host `compile_fail` test would
/// fail for the wrong reason: `Page` not found).
///
/// The site is the one `hermet new` writes, reduced to one page (`plain`), which has no JS and no CSS: whether a view is a whole document is decided by
/// its own template, not by the site's head (a fragment fails and a document passes on a site with neither).
/// One site and one target directory for every case, one after the other, so the dependencies are compiled once.
#[test]
fn a_load_function_is_a_page_and_its_misuse_stops_at_compile_time() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let base =
        std::env::temp_dir().join(format!("hermet-check-rust-direct-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let made = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["new", "direct", "--hermet-path"])
        .arg(&repo)
        .current_dir(&base)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let dir = base.join("direct");
    fs::copy(repo.join("Cargo.lock"), dir.join("Cargo.lock")).unwrap();
    plain(&dir);
    // The page registers its load directly
    let manifest = fs::read_to_string(dir.join("src/manifest.rs")).unwrap();
    let home = r#".page(Page::at("/", home::load).until_deploy())"#;
    assert!(manifest.contains(home), "{manifest}");
    assert!(fs::read_to_string(dir.join("src/pages/home.rs"))
        .unwrap()
        .contains("pub async fn load() -> Result<HomeView>"));

    const DOCUMENT: &str = "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>t</title>\n</head>\n<body>\n<p>{text}</p>\n</body>\n</html>\n";
    fs::write(dir.join("src/pages/doc.html"), DOCUMENT).unwrap();
    fs::write(dir.join("src/pages/fragment.html"), "<p>{text}</p>\n").unwrap();
    // <head> and <body> only where they do not count: in a comment and inside <template>
    fs::write(dir.join("src/pages/commented.html"), "<!-- <head></head><body></body> -->\n<template><head></head><body></body></template>\n<p>{text}</p>\n").unwrap();
    fs::write(
        dir.join("src/pages/mod.rs"),
        "pub mod home;\npub mod shapes;\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/pages/shapes.rs"),
        r#"use hermet::{context, Result};

pub struct Doc { pub text: String }
hermet::template!(Doc, "pages/doc.html");
pub struct Fragment { pub text: String }
hermet::template!(Fragment, "pages/fragment.html");
pub struct Commented { pub text: String }
hermet::template!(Commented, "pages/commented.html");

fn doc(text: &str) -> Doc { Doc { text: text.to_string() } }

// The four contexts of a page and a load without arguments, with both return shapes
pub async fn nothing() -> Result<Doc> { Ok(doc("nothing")) }
pub async fn nothing_or_404() -> Result<Option<Doc>> { Ok(None) }
pub async fn shared(ctx: context::Page) -> Result<Doc> { let _ = ctx.shared(); Ok(doc("shared")) }
pub async fn shared_or_404(ctx: context::Page) -> Result<Option<Doc>> { Ok(ctx.params().get("id").map(doc)) }
pub async fn bundled(ctx: context::BundledPage) -> Result<Option<Doc>> { Ok(ctx.params().get("id").map(doc)) }
pub async fn member(ctx: context::MemberPage) -> Result<Doc> { let _ = ctx.shared(); Ok(doc(ctx.member().name())) }
pub async fn bundled_member(ctx: context::BundledMemberPage) -> Result<Option<Doc>> { Ok(Some(doc(ctx.member().name()))) }

// The arguments of before 0.14: each stops
pub async fn old_shared(_shared: hermet::Shared) -> Result<Doc> { Ok(doc("o")) }
pub async fn old_params(_params: hermet::RouteParams) -> Result<Option<Doc>> { Ok(None) }
pub async fn old_both(_shared: hermet::Shared, _params: hermet::RouteParams) -> Result<Option<Doc>> { Ok(None) }
pub async fn old_member(_member: hermet::Member) -> Result<Doc> { Ok(doc("o")) }
pub async fn old_all(_shared: hermet::Shared, _params: hermet::RouteParams, _member: hermet::Member) -> Result<Option<Doc>> { Ok(None) }

// What must not be registered
pub async fn fragment() -> Result<Fragment> { Ok(Fragment { text: "f".into() }) }
pub async fn commented() -> Result<Commented> { Ok(Commented { text: "c".into() }) }
pub async fn markup() -> Result<hermet::Markup> { Ok(hermet::Markup::of(&Fragment { text: "f".into() })) }
pub async fn with_request(_req: worker::Request) -> Result<Doc> { Ok(doc("r")) }
pub async fn with_deps(_deps: hermet::Deps) -> Result<Doc> { Ok(doc("d")) }

// A PageBody passed to Page::at as it is when its view is a whole document (2026-11-26: no .plain()). A fragment goes
// through the site's layout (.map) first
pub async fn doc_body(_ctx: context::BundledPage) -> Result<Option<Doc>> { Ok(Some(doc("p"))) }
pub async fn member_body(ctx: context::BundledMemberPage) -> Result<Option<Doc>> { Ok(Some(doc(ctx.member().name()))) }
pub async fn fragment_body(_ctx: context::BundledPage) -> Result<Option<Fragment>> { Ok(Some(Fragment { text: "f".into() })) }
pub async fn markup_body(_ctx: context::BundledPage) -> Result<Option<hermet::Markup>> { Ok(Some(hermet::Markup::of(&Fragment { text: "f".into() }))) }
pub fn doc_page() -> hermet::BundledPageBody<Doc> { hermet::PageBody::bundled(doc_body) }
pub fn member_page() -> hermet::BundledMemberPageBody<Doc> { hermet::PageBody::per_member_bundled(member_body) }
pub fn fragment_page() -> hermet::BundledPageBody<Fragment> { hermet::PageBody::bundled(fragment_body) }
fn in_layout(f: Fragment) -> Doc { Doc { text: f.text } }
// .map(layout) closes the body (2026-11-26: the layout returns a whole document)
pub fn framed_page() -> hermet::BundledPageBody { hermet::PageBody::bundled(fragment_body).map(in_layout) }

// A form and the two kinds of API, each for one member type (2026-11-28)
pub async fn form(_ctx: hermet::context::Form, _form: hermet::FormData) -> std::result::Result<hermet::Redirect, hermet::Reject> {
    Err(hermet::Reject::Forbidden)
}
pub async fn api_post(_ctx: hermet::context::LoggedInApiPost, _body: hermet::ApiBody) -> std::result::Result<hermet::Json<u8>, hermet::Reject> {
    Ok(hermet::Json::new(1))
}
pub async fn api_get(_ctx: hermet::context::LoggedInApiGet) -> std::result::Result<hermet::Text, hermet::Reject> {
    Ok(hermet::Text::json(&1)?)
}
"#,
    )
    .unwrap();
    let manifest = manifest.replace("use hermet::{App, Page};", "use hermet::{App, Cache, Member, Page};\nuse crate::pages::shapes;\npub const REGULAR: Member = Member::new(\"regular\");");
    let with = |extra: &str| {
        fs::write(
            dir.join("src/manifest.rs"),
            manifest.replace(home, &format!("{home}\n{extra}")),
        )
        .unwrap()
    };
    let check = || {
        let out = Command::new(env!("CARGO_BIN_EXE_hermet"))
            .args(["check", "--format", "json", "--full"])
            .current_dir(&dir)
            .env("CARGO_TARGET_DIR", repo.join("target"))
            .env("PATH", path_with_worker_build())
            .env_remove("HERMET_MODE")
            .env_remove("RUSTFLAGS")
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .output()
            .unwrap();
        (
            String::from_utf8_lossy(&out.stdout).to_string(),
            String::from_utf8_lossy(&out.stderr).to_string(),
        )
    };
    let started = std::time::Instant::now();

    // Every shape, with the cache each may choose: a page that can read Shared has no until_deploy, and one per member type
    // needs only_for first
    with(
        r#"        .page(Page::at("/nothing", shapes::nothing).until_deploy())
        .page(Page::at("/nothing-or-404", shapes::nothing_or_404).cache(Cache::Ttl(60)))
        .page(Page::at("/shared", shapes::shared).cache(Cache::Ttl(60)))
        .page(Page::at("/shared/{id}", shapes::shared_or_404).cache(Cache::None))
        .page(Page::at("/bundled/{id}", shapes::bundled).until_deploy())
        .page(Page::at("/bundled-ttl/{id}", shapes::bundled).cache(Cache::Ttl(60)))
        .page(Page::at("/member", shapes::member).only_for([REGULAR]).cache(Cache::Ttl(60)))
        .page(Page::at("/bundled-member", shapes::bundled_member).only_for([REGULAR]).until_deploy())
        .page(Page::at("/body", shapes::doc_page()).until_deploy())
        .page(Page::at("/member-body", shapes::member_page()).only_for([REGULAR]).cache(Cache::Ttl(60)))
        .page(Page::at("/framed", shapes::framed_page()).until_deploy())
        .form(hermet::Form::at("/f", shapes::form).only_for([REGULAR]))
        .api(hermet::Api::post(hermet::only_for([REGULAR], "/api/p"), shapes::api_post))
        .api(hermet::Api::get(hermet::only_for([REGULAR], "/api/g"), shapes::api_get))"#,
    );
    let (json, stderr) = check();
    assert!(
        json.contains("\"ok\":true") && json.contains("\"cargo_check\":true"),
        "{json}\n{stderr}"
    );
    let first = started.elapsed();

    // [what is wrong, the line, what the compiler must say]
    let document = "is not a whole HTML document, so a page cannot return it as it is";
    let not_a_load = "cannot be registered as a page with `Page::at`";
    let takes_a_context =
        "a `load` that took `Shared`, `RouteParams` or `Member` takes the context that has them";
    let map_closes = "`PageBody::map(f)` closes the page, so `f` returns a whole document";
    // The first case matches the type up to `Doc`: what follows is the load function's own type, which rustc shortens
    // by the width of the output and by its version. `Live` is what tells why
    let cases: [(&str, &str, &[&str]); 19] = [
        ("until_deploy on a load that can read Shared", r#".page(Page::at("/x", shapes::shared).until_deploy())"#, &["no method named `until_deploy` found for struct `PageAt<Live, Doc"]),
        ("the cache chosen before only_for on a load per member type", r#".page(Page::at("/x", shapes::member).cache(Cache::None))"#, &["no method named `cache` found for struct `MemberPageAt<"]),
        ("a load that takes the request", r#".page(Page::at("/x", shapes::with_request).cache(Cache::None))"#, &[not_a_load, "cannot take the request, the session or `Deps`"]),
        ("a load that takes Deps", r#".page(Page::at("/x", shapes::with_deps).cache(Cache::None))"#, &[not_a_load, "cannot take the request, the session or `Deps`"]),
        ("the old arguments: Shared", r#".page(Page::at("/x", shapes::old_shared).cache(Cache::None))"#, &[not_a_load, takes_a_context]),
        ("the old arguments: RouteParams", r#".page(Page::at("/x", shapes::old_params).cache(Cache::None))"#, &[not_a_load, takes_a_context]),
        ("the old arguments: Shared, RouteParams", r#".page(Page::at("/x", shapes::old_both).cache(Cache::None))"#, &[not_a_load, takes_a_context]),
        ("the old arguments: Member", r#".page(Page::at("/x", shapes::old_member).only_for([REGULAR]).cache(Cache::None))"#, &[not_a_load, takes_a_context]),
        ("the old arguments: Shared, RouteParams, Member", r#".page(Page::at("/x", shapes::old_all).only_for([REGULAR]).cache(Cache::None))"#, &[not_a_load, takes_a_context]),
        ("the old arguments in a PageBody", r#".page(Page::at("/x", hermet::PageBody::new(shapes::old_both)).cache(Cache::None))"#, &["E0593", "function is expected to take 1 argument, but it takes 2 arguments"]),
        ("a fragment registered without a layout", r#".page(Page::at("/x", shapes::fragment).cache(Cache::None))"#, &["`Fragment` is not a whole HTML document", document, "put the page in the site's layout"]),
        ("<head> and <body> only in a comment and in <template>", r#".page(Page::at("/x", shapes::commented).until_deploy())"#, &["`Commented` is not a whole HTML document", document]),
        ("a load that returns Markup", r#".page(Page::at("/x", shapes::markup).until_deploy())"#, &["`Markup` is not a whole HTML document", "a `load` cannot return `Markup`"]),
        // A PageBody whose view is a fragment: not without the layout
        ("a PageBody of a fragment registered without the layout", r#".page(Page::at("/x", shapes::fragment_page()).until_deploy())"#, &["`PageBody<Fragment, Everyone, Bundled>` cannot be registered as a page with `Page::at`", "a fragment is put in the site's layout first, on the page side"]),
        // A PageBody per member type: the cache still waits for only_for
        ("a PageBody per member type: the cache chosen before only_for", r#".page(Page::at("/x", shapes::member_page()).cache(Cache::None))"#, &["no method named `cache` found for struct `MemberPageAt<"]),
        // .plain() is gone (2026-11-26): a whole document goes to Page::at as it is
        ("PageBody::plain()", r#".page(Page::at("/x", hermet::PageBody::bundled(shapes::doc_body).plain()).until_deploy())"#, &["no method named `plain` found"]),
        // Rendered Markup is not a closed page (2026-11-26): a load cannot return it in place of its view, in a PageBody too
        ("a PageBody whose load returns Markup", r#".page(Page::at("/x", hermet::PageBody::bundled(shapes::markup_body)).until_deploy())"#, &["`PageBody<Markup, Everyone, Bundled>` cannot be registered as a page with `Page::at`", "returns rendered `Markup` is not a page"]),
        // .map(f) closes the page, so f returns a whole document: not the fragment, and not Markup
        (".map(f) whose f returns the fragment", r#".page(Page::at("/x", hermet::PageBody::bundled(shapes::fragment_body).map(|f: shapes::Fragment| f)).until_deploy())"#, &["`Fragment` is not a whole HTML document", map_closes]),
        (".map(f) whose f returns Markup", r#".page(Page::at("/x", hermet::PageBody::bundled(shapes::fragment_body).map(|f: shapes::Fragment| hermet::Markup::of(&f))).until_deploy())"#, &["`Markup` is not a whole HTML document", map_closes]),
    ];
    for (what, line, expected) in cases {
        with(&format!("        {line}"));
        let (json, stderr) = check();
        // The configuration and templates are fine; it is the compiler that stops it
        assert!(
            json.contains("\"errors\":0") && json.contains("\"cargo_check\":false"),
            "{what}: {json}\n{stderr}"
        );
        for text in expected {
            assert!(
                stderr.contains(text),
                "{what}: expected the compiler to say {text:?}\n{stderr}"
            );
        }
        assert!(stderr.contains("src/manifest.rs"), "{what}: {stderr}");
    }
    // A template that is not a .html file (2026-11-26): the build finds templates by that name, so from cart.htm the <script>
    // and the CSS would be left out without an error. The macro stops it instead
    fs::create_dir_all(dir.join("src/components")).unwrap();
    fs::write(dir.join("src/components/cart.htm"), "<x-cart>{text}</x-cart>\n<script type=\"module\">customElements.define(\"x-cart\", class extends HTMLElement {});</script>\n").unwrap();
    fs::write(
        dir.join("src/pages/htm.rs"),
        "pub struct Cart { pub text: String }\nhermet::template!(Cart, \"components/cart.htm\");\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/pages/mod.rs"),
        "pub mod home;\npub mod shapes;\npub mod htm;\n",
    )
    .unwrap();
    with("");
    let (json, stderr) = check();
    assert!(
        json.contains("\"cargo_check\":false")
            && stderr.contains("components/cart.htm: a template must be a .html file"),
        "{json}\n{stderr}"
    );
    // A site's own PageDocument (2026-11-26): only Hermet implements it (a sealed trait), so a site type cannot pass for a
    // closed page and reach Page::at without the layout
    fs::write(
        dir.join("src/pages/own.rs"),
        "pub struct Own;\nimpl hermet::PageDocument for Own {}\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/pages/mod.rs"),
        "pub mod home;\npub mod shapes;\npub mod own;\n",
    )
    .unwrap();
    let (json, stderr) = check();
    assert!(
        json.contains("\"cargo_check\":false")
            && stderr.contains("src/pages/own.rs")
            && stderr.contains("`PageDocument` is a \"sealed trait\"")
            && stderr.contains(
                "only Hermet implements `PageDocument`: `Own` cannot be made a page by hand"
            ),
        "{json}\n{stderr}"
    );
    fs::write(
        dir.join("src/pages/mod.rs"),
        "pub mod home;\npub mod shapes;\n",
    )
    .unwrap();
    // ... and without the wrong line the site compiles again
    with("");
    let (json, stderr) = check();
    assert!(json.contains("\"cargo_check\":true"), "{json}\n{stderr}");
    println!(
        "direct load: first check {:.1}s, all {} checks {:.1}s",
        first.as_secs_f32(),
        cases.len() + 3,
        started.elapsed().as_secs_f32()
    );
    let _ = fs::remove_dir_all(&base);
}

/// A page made of an HTML file alone (`hermet::html!("pages/about.html")`, Issue #197): a whole document is a page as it
/// is and a fragment is one after `.layout(f)`, with each way of choosing the cache; the same file may be used twice and
/// bound to a type as well. A file that needs what such a page cannot give (a value for a `{field}`, a Server Island
/// for a placeholder) stops at compile time and says what to write, and so do a fragment without the layout and a
/// path that is not one file under `src/`. Each mistake is the only error the compiler reports.
///
/// Compiled for wasm32-unknown-unknown through `hermet check --full`, on the site `hermet new` writes, reduced to one
/// page (`plain`; as the test of a `load` function above).
#[test]
fn an_html_file_alone_is_a_page_and_its_misuse_stops_at_compile_time() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let base = std::env::temp_dir().join(format!("hermet-check-rust-html-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let made = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["new", "alone", "--hermet-path"])
        .arg(&repo)
        .current_dir(&base)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let dir = base.join("alone");
    fs::copy(repo.join("Cargo.lock"), dir.join("Cargo.lock")).unwrap();
    plain(&dir);
    let manifest = fs::read_to_string(dir.join("src/manifest.rs")).unwrap();
    let home = r#".page(Page::at("/", home::load).until_deploy())"#;
    assert!(manifest.contains(home), "{manifest}");

    let document = |body: &str| {
        format!("<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>t</title>\n</head>\n<body>\n{body}\n</body>\n</html>\n")
    };
    fs::write(
        dir.join("src/pages/doc.html"),
        document(
            "<p class=\"note\">A whole document.</p>\n<style>\n.note { color: #123; }\n</style>",
        ),
    )
    .unwrap();
    fs::write(
        dir.join("src/pages/fragment.html"),
        "<p>Only the content.</p>\n",
    )
    .unwrap();
    // What a page made of the file alone cannot have: a field (line 8), a field in an attribute, a Server Island's placeholder
    fs::write(dir.join("src/pages/field.html"), document("<p>{text}</p>")).unwrap();
    // The field's text is in a comment too, one line above the field
    fs::write(
        dir.join("src/pages/commented.html"),
        document("<!-- {text} goes below -->\n<p>{text}</p>"),
    )
    .unwrap();
    fs::write(
        dir.join("src/pages/attr.html"),
        "<p>Before.</p>\n<a href=\"{link}\">next</a>\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/pages/island.html"),
        document("<div data-island=\"cart\"></div>"),
    )
    .unwrap();
    // A placeholder only inside <template> is not one (a browser does not look there), so the file has nothing to wire
    fs::write(
        dir.join("src/pages/in_template.html"),
        document("<template><div data-island=\"cart\"></div></template>"),
    )
    .unwrap();
    fs::write(
        dir.join("src/pages/frame.html"),
        document("<main>{main}</main>"),
    )
    .unwrap();
    fs::write(
        dir.join("src/pages/mod.rs"),
        "pub mod home;\npub mod frame;\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/pages/frame.rs"),
        r#"use hermet::{PageMain, PageMarkup, Template};

pub struct Frame { main: PageMarkup }
hermet::template!(Frame, "pages/frame.html");
pub fn layout<V: Template>(main: PageMain<V>) -> Frame { Frame { main: main.into_markup() } }

// The file of the page made of it alone, bound to a type of the site's own too
pub struct Doc;
hermet::template!(Doc, "pages/doc.html");
pub async fn doc() -> hermet::Result<Doc> { Ok(Doc) }

pub fn paths() -> Vec<String> { vec!["/each/a".to_string()] }
"#,
    )
    .unwrap();
    let manifest = manifest.replace("use hermet::{App, Page};", "use hermet::{App, Cache, Member, Page};\nuse crate::pages::frame;\npub const REGULAR: Member = Member::new(\"regular\");");
    let with = |extra: &str| {
        fs::write(
            dir.join("src/manifest.rs"),
            manifest.replace(home, &format!("{home}\n{extra}")),
        )
        .unwrap()
    };
    let check = || {
        let out = Command::new(env!("CARGO_BIN_EXE_hermet"))
            .args(["check", "--format", "json", "--full"])
            .current_dir(&dir)
            .env("CARGO_TARGET_DIR", repo.join("target"))
            .env("PATH", path_with_worker_build())
            .env_remove("HERMET_MODE")
            .env_remove("RUSTFLAGS")
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .output()
            .unwrap();
        (
            String::from_utf8_lossy(&out.stdout).to_string(),
            String::from_utf8_lossy(&out.stderr).to_string(),
        )
    };
    let started = std::time::Instant::now();

    // A whole document with each way of choosing the cache, and for members only; a fragment in the layout, generated
    // and rendered on request; the same file at several paths, and bound to a type in frame.rs
    with(
        r#"        .page(Page::at("/doc", hermet::html!("pages/doc.html")).until_deploy())
        .page(Page::at("/doc-built", hermet::html!("pages/doc.html")).prerender())
        .page(Page::at("/each/{name}", hermet::html!("pages/doc.html")).prerender_each(frame::paths))
        .page(Page::at("/doc-timed", hermet::html!("pages/doc.html",)).cache(Cache::Ttl(60)))
        .page(Page::at("/doc-members", hermet::html!("pages/doc.html")).until_deploy().only_for([REGULAR]))
        .page(Page::at("/doc-typed", frame::doc).until_deploy())
        .page(Page::at("/part", hermet::html!("pages/fragment.html")).layout(frame::layout).prerender())
        .page(Page::at("/part-live", hermet::html!("pages/fragment.html")).layout(frame::layout).until_deploy())
        .page(Page::at("/part-timed", hermet::html!("pages/fragment.html")).layout(frame::layout).cache(Cache::None))
        .page(Page::at("/in-template", hermet::html!("pages/in_template.html")).until_deploy())"#,
    );
    let (json, stderr) = check();
    assert!(
        json.contains("\"ok\":true") && json.contains("\"cargo_check\":true"),
        "{json}\n{stderr}"
    );
    // ... and the compiler has nothing to say about the code the macro wrote (an unused item, a name not in camel case)
    assert!(!stderr.contains("warning"), "{stderr}");
    let first = started.elapsed();

    let write_a_type = "Write a type";
    // [what is wrong, the line, what the compiler must say]
    let cases: [(&str, &str, &[&str]); 10] = [
        ("a file with a field", r#".page(Page::at("/x", hermet::html!("pages/field.html")).until_deploy())"#, &["pages/field.html:8: {text} takes a value, and a page given as hermet::html!(\"pages/field.html\") has none", write_a_type, "hermet::template!(View, \"pages/field.html\");"]),
        ("a file with a field, and the same text in a comment above it", r#".page(Page::at("/x", hermet::html!("pages/commented.html")).until_deploy())"#, &["pages/commented.html:9: {text} takes a value", write_a_type]),
        ("a file with a field in an attribute, in the layout", r#".page(Page::at("/x", hermet::html!("pages/attr.html")).layout(frame::layout).prerender())"#, &["pages/attr.html:2: {link} takes a value", write_a_type]),
        ("a file with a Server Island's placeholder", r#".page(Page::at("/x", hermet::html!("pages/island.html")).until_deploy())"#, &["pages/island.html:8: data-island=\"cart\" is a Server Island's placeholder, and a page given as hermet::html!(\"pages/island.html\") has no declaration to wire it in", write_a_type, "islands { \"cart\": path::to::render }"]),
        ("a fragment without the layout", r#".page(Page::at("/x", hermet::html!("pages/fragment.html")).prerender())"#, &["`pages_fragment_html` is not a whole HTML document", "put the page in the site's layout", "`.layout(f)`"]),
        ("a file that is not there", r#".page(Page::at("/x", hermet::html!("pages/none.html")).until_deploy())"#, &["cannot read", "pages/none.html"]),
        ("a path that is not relative to src/", r#".page(Page::at("/x", hermet::html!("./pages/doc.html")).until_deploy())"#, &["./pages/doc.html: write the path relative to src/"]),
        ("a file that is not .html", r#".page(Page::at("/x", hermet::html!("pages/frame.rs")).until_deploy())"#, &["pages/frame.rs: a template must be a .html file"]),
        ("a type before the path, as for hermet::template!", r#".page(Page::at("/x", hermet::html!(View, "pages/doc.html")).until_deploy())"#, &["usage: hermet::html!(\"pages/about.html\"), as the second argument of Page::at"]),
        ("no path", r#".page(Page::at("/x", hermet::html!()).until_deploy())"#, &["usage: hermet::html!(\"pages/about.html\"), as the second argument of Page::at"]),
    ];
    for (what, line, expected) in cases {
        with(&format!("        {line}"));
        let (json, stderr) = check();
        assert!(
            json.contains("\"errors\":0") && json.contains("\"cargo_check\":false"),
            "{what}: {json}\n{stderr}"
        );
        for text in expected {
            assert!(
                stderr.contains(text),
                "{what}: expected the compiler to say {text:?}\n{stderr}"
            );
        }
        // That mistake alone: what follows hermet::html!(…) in the line still compiles
        assert!(
            stderr.contains("due to 1 previous error") && stderr.contains("src/manifest.rs"),
            "{what}: {stderr}"
        );
    }
    // ... and without the wrong line the site compiles again
    with("");
    let (json, stderr) = check();
    assert!(json.contains("\"cargo_check\":true"), "{json}\n{stderr}");
    println!(
        "an HTML file alone: first check {:.1}s, all {} checks {:.1}s",
        first.as_secs_f32(),
        cases.len() + 2,
        started.elapsed().as_secs_f32()
    );
    let _ = fs::remove_dir_all(&base);
}

/// `#[derive(hermet::Locale)]` (Issue #302): a site's languages compile into the Worker, and each mistake the derive
/// refuses stops at compile time with the derive's own words, at the language to change. The doctests of
/// `hermet::locale` only see that these do not compile; this sees what the compiler says.
///
/// Compiled for wasm32-unknown-unknown through `hermet check --full`, on the site `hermet new` writes, reduced to one
/// page (`plain`).
#[test]
fn the_languages_of_a_site_are_checked_with_the_derives_words() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let base =
        std::env::temp_dir().join(format!("hermet-check-rust-locale-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let made = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["new", "languages", "--hermet-path"])
        .arg(&repo)
        .current_dir(&base)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let dir = base.join("languages");
    fs::copy(repo.join("Cargo.lock"), dir.join("Cargo.lock")).unwrap();
    plain(&dir);
    let lib = fs::read_to_string(dir.join("src/lib.rs")).unwrap();
    fs::write(dir.join("src/lib.rs"), format!("{lib}pub mod lang;\n")).unwrap();
    const GOOD: &str = r#"#[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
pub enum Lang {
    #[locale(default)]
    En,
    Ja,
    #[locale(tag = "pt-br")]
    PtBr,
    #[locale(tag = "ku", dir = "rtl")]
    Kurdish,
}

pub fn urls() -> Result<Vec<hermet::Url>, hermet::PagePathRefused> {
    Ok(Lang::urls(&Lang::path("/articles/1")?))
}
"#;
    let check = || {
        let out = Command::new(env!("CARGO_BIN_EXE_hermet"))
            .args(["check", "--format", "json", "--full"])
            .current_dir(&dir)
            .env("CARGO_TARGET_DIR", repo.join("target"))
            .env("PATH", path_with_worker_build())
            .env_remove("HERMET_MODE")
            .output()
            .unwrap();
        (
            String::from_utf8_lossy(&out.stdout).to_string(),
            String::from_utf8_lossy(&out.stderr).to_string(),
        )
    };

    // The languages compile, and the compiler has nothing to say about the code the derive wrote
    fs::write(dir.join("src/lang.rs"), GOOD).unwrap();
    let (json, stderr) = check();
    assert!(
        json.contains("\"ok\":true") && json.contains("\"cargo_check\":true"),
        "{json}\n{stderr}"
    );
    assert!(!stderr.contains("warning"), "{stderr}");

    // [the enum, what the compiler must say]. Each enum is its own mistake: the compiler reports each one
    let cases: [(&str, &str); 7] = [
        ("pub enum NoDefault { En, Ja }", "one language is the default: write #[locale(default)] on it"),
        ("pub enum TwoDefaults { #[locale(default)] En, #[locale(default)] Ja }", "En and Ja are both the default: a site has one default language"),
        ("pub enum SameTag { #[locale(default)] En, #[locale(tag = \"EN\")] English }", "English and En have the same tag (en): two languages cannot answer one URL"),
        ("pub enum WrongForm { #[locale(default)] En, #[locale(tag = \"pt_BR\")] PtBr }", "\"pt_BR\" is not a language tag"),
        ("pub enum NameIsNoTag { #[locale(default)] En, PtBr }", "the language tag of PtBr is not its name: write it, as in #[locale(tag = \"pt-BR\")]"),
        ("pub enum WrongDir { #[locale(default)] En, #[locale(tag = \"ku\", dir = \"right\")] Ku }", "dir is \"ltr\" (left to right) or \"rtl\" (right to left), not \"right\""),
        ("pub enum HoldsValue { #[locale(default)] En, Ja(u8) }", "Ja holds a value: a language is a variant with nothing in it"),
    ];
    let wrong: String = cases
        .iter()
        .map(|(item, _)| {
            format!("#[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]\n{item}\n")
        })
        .collect();
    fs::write(dir.join("src/lang.rs"), format!("{GOOD}{wrong}")).unwrap();
    let (json, stderr) = check();
    assert!(
        json.contains("\"errors\":0") && json.contains("\"cargo_check\":false"),
        "{json}\n{stderr}"
    );
    for (item, says) in cases {
        assert!(
            stderr.contains(says),
            "{item}: expected the compiler to say {says:?}\n{stderr}"
        );
    }
    // Those mistakes and no other: the code that uses the good languages still compiles
    assert!(
        stderr.contains(&format!("due to {} previous errors", cases.len()))
            && stderr.contains("src/lang.rs"),
        "{stderr}"
    );
    let _ = fs::remove_dir_all(&base);
}

/// A template's Server Islands wired in `hermet::template!(…, islands { … })` (2026-11-26), checked by `hermet check --full`
/// on a site `hermet new` writes, reduced to one page (`plain`): a page and a layout that each wire their own Islands compile, a placeholder only inside
/// `<template>` is not one, and each mistake in one template stops with the file and line to fix. The same name wired by
/// two different pages is fine. A template with placeholders and no block does not compile (2026-11-27: the block is the
/// only way to register an Island).
#[test]
fn islands_wired_in_a_template_are_checked_before_the_first_request() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let base =
        std::env::temp_dir().join(format!("hermet-check-rust-islands-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let made = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["new", "wired", "--hermet-path"])
        .arg(&repo)
        .current_dir(&base)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let dir = base.join("wired");
    fs::copy(repo.join("Cargo.lock"), dir.join("Cargo.lock")).unwrap();
    plain(&dir);
    // A fragment page with two placeholders (and one inside <template>, which is not one), and a layout with its own
    const PAGE: &str = "<h1>{text}</h1>\n<div data-island=\"cart\"></div>\n<template><div data-island=\"preview\"></div></template>\n<div data-island=\"recent\"></div>\n";
    const LAYOUT: &str = "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>t</title>\n{hermet:head}\n</head>\n<body>\n<template>{label}</template>\n<header data-island=\"header\"></header>\n{main}\n</body>\n</html>\n";
    let page_rs = |block: &str, extra: &str| {
        format!(
            r#"use hermet::{{context, Markup, PageBody, Result}};

pub struct Part;
hermet::template!(Part, "components/part.html");
pub async fn part(_ctx: context::ServerIsland) -> Result<Part> {{ Ok(Part) }}

pub struct Layout {{ main: hermet::PageMarkup, label: String }}
hermet::template!(Layout, "components/layout.html", islands {{ "header": part }});
impl Layout {{ pub fn of(main: impl Into<hermet::PageMarkup>) -> Self {{ Layout {{ main: main.into(), label: String::new() }} }} }}

pub struct WiredView {{ text: String }}
hermet::template!(WiredView, "pages/wired.html"{block});

pub async fn load(_ctx: context::BundledPage) -> Result<Option<WiredView>> {{ Ok(Some(WiredView {{ text: "w".into() }})) }}
pub fn page() -> hermet::BundledPageBody {{ PageBody::bundled(load).layout(|m: hermet::PageMain<WiredView>| Layout::of(m.into_markup())){extra} }}

// A field named like a stand-in the macro once used for render functions: the generated code must leave it alone
pub struct Named {{ __hermet_island_render_0: String }}
hermet::template!(Named, "pages/named.html", islands {{ "cart": part }});
pub fn named() -> Named {{ Named {{ __hermet_island_render_0: "n".into() }} }}

// A Load returning plain data (not a template), turned into a whole document with .map: no new bound on the data
pub struct Data {{ pub count: u32 }}
pub async fn load_data(_ctx: context::BundledPage) -> Result<Option<Data>> {{ Ok(Some(Data {{ count: 1 }})) }}
pub fn data_page() -> hermet::BundledPageBody {{ PageBody::bundled(load_data).map(|d: Data| {{ let _ = d.count; Layout::of(Markup::of(&Part)) }}) }}

// An Island that takes part of the page's query (with query(…)): its context has query(), and None keeps the placeholder
pub async fn with_q(ctx: context::ServerIslandWithQuery) -> Result<Option<Part>> {{ Ok(ctx.query().get("sort").map(|_| Part)) }}
"#
        )
    };
    let wired = r#", islands {
    "cart": part,
    "recent": part,
}"#;
    fs::create_dir_all(dir.join("src/components")).unwrap();
    fs::write(dir.join("src/components/part.html"), "<p>part</p>\n").unwrap();
    fs::write(
        dir.join("src/pages/named.html"),
        "<p>{__hermet_island_render_0}</p>\n<div data-island=\"cart\"></div>\n",
    )
    .unwrap();
    fs::write(dir.join("src/components/layout.html"), LAYOUT).unwrap();
    fs::write(
        dir.join("src/pages/mod.rs"),
        "pub mod home;\npub mod wired;\n",
    )
    .unwrap();
    let manifest = fs::read_to_string(dir.join("src/manifest.rs")).unwrap();
    let home = r#".page(Page::at("/", home::load).until_deploy())"#;
    fs::write(dir.join("src/manifest.rs"), manifest.replace("use hermet::{App, Page};", "use hermet::{App, Page};\nuse crate::pages::wired;").replace(home, &format!("{home}\n        .page(Page::at(\"/w\", wired::page()).until_deploy())\n        .page(Page::at(\"/d\", wired::data_page()).until_deploy())"))).unwrap();
    let write = |html: &str, rs: &str| {
        fs::write(dir.join("src/pages/wired.html"), html).unwrap();
        fs::write(dir.join("src/pages/wired.rs"), rs).unwrap();
    };
    let check = || {
        let out = Command::new(env!("CARGO_BIN_EXE_hermet"))
            .args(["check", "--format", "json", "--full"])
            .current_dir(&dir)
            .env("CARGO_TARGET_DIR", repo.join("target"))
            // Without colours: the compiler's lines are compared as text (CI sets CARGO_TERM_COLOR=always)
            .env("CARGO_TERM_COLOR", "never")
            .env("PATH", path_with_worker_build())
            .env_remove("HERMET_MODE")
            .output()
            .unwrap();
        (
            String::from_utf8_lossy(&out.stdout).to_string(),
            String::from_utf8_lossy(&out.stderr).to_string(),
        )
    };

    // The page wires cart and recent, the layout wires header: it compiles
    write(PAGE, &page_rs(wired, ""));
    let (json, stderr) = check();
    assert!(
        json.contains("\"ok\":true") && json.contains("\"cargo_check\":true"),
        "{json}\n{stderr}"
    );

    // An Island that receives the declared names of the page's query (2026-11-28), registered with them
    let with_query =
        |entry: &str| wired.replace("\"recent\": part", &format!("\"recent\": {entry}"));
    write(
        PAGE,
        &page_rs(&with_query("with_q with query(\"sort\", \"page\")"), ""),
    );
    let (json, stderr) = check();
    assert!(
        json.contains("\"ok\":true")
            && json.contains("\"cargo_check\":true")
            && json.contains("\"warnings\":0"),
        "an Island with query(…): {json}\n{stderr}"
    );

    // Another page wires "cart" in its own template: a different page, so nothing to report
    fs::write(
        dir.join("src/pages/other.html"),
        "<p>other</p>\n<div data-island=\"cart\"></div>\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/pages/other.rs"),
        r#"use hermet::{context, PageBody, Result};
use crate::pages::wired::{part, Layout};

pub struct OtherView;
hermet::template!(OtherView, "pages/other.html", islands { "cart": part });
pub async fn load(_ctx: context::BundledPage) -> Result<Option<OtherView>> { Ok(Some(OtherView)) }
pub fn page() -> hermet::BundledPageBody { PageBody::bundled(load).layout(|m: hermet::PageMain<OtherView>| Layout::of(m.into_markup())) }
"#,
    )
    .unwrap();
    fs::write(
        dir.join("src/pages/mod.rs"),
        "pub mod home;\npub mod wired;\npub mod other;\n",
    )
    .unwrap();
    let manifest = fs::read_to_string(dir.join("src/manifest.rs")).unwrap();
    fs::write(dir.join("src/manifest.rs"), manifest.replace("use crate::pages::wired;", "use crate::pages::{other, wired};").replace(".page(Page::at(\"/w\", wired::page()).until_deploy())", ".page(Page::at(\"/w\", wired::page()).until_deploy())\n        .page(Page::at(\"/o\", other::page()).until_deploy())")).unwrap();
    let (json, stderr) = check();
    assert!(
        json.contains("\"ok\":true")
            && json.contains("\"cargo_check\":true")
            && json.contains("\"warnings\":0"),
        "page A and page B both wire cart: {json}\n{stderr}"
    );

    // [what is wrong, the template, the page's Rust, what must be said, where]
    let path_only = "an Island's render function is written as its path";
    // The functions of before 0.14, and what the compiler says of a function of another type: what it expects at the entry
    let old = "pub async fn old(_d: hermet::Deps, _s: Option<hermet::Session>, _p: hermet::RouteParams) -> Result<Part> { Ok(Part) }\npub async fn old_q(_d: hermet::Deps, _s: Option<hermet::Session>, _p: hermet::RouteParams, _q: hermet::Query) -> Result<Option<Part>> { Ok(None) }\n";
    let cases: [(&str, String, String, &[&str], &str); 20] = [
        // The render function is a path: an expression is stopped at its entry, and the site's tokens keep their place
        ("a half-written path", PAGE.into(), page_rs(&wired.replace("\"recent\": part", "\"recent\": crate::pages::"), ""), &[path_only], "src/pages/wired.rs:14:"),
        ("a closure", PAGE.into(), page_rs(&wired.replace("\"recent\": part", "\"recent\": |ctx| part(ctx)"), ""), &[path_only], "src/pages/wired.rs:14:15"),
        ("a function of the wrong type", PAGE.into(), page_rs(&wired.replace("\"recent\": part", "\"recent\": load"), ""), &["E0631", "expected function signature `fn(ServerIsland<_>)", "found function signature `fn(BundledPage)"], "src/pages/wired.rs:14:15"),
        ("a misspelled name in the block", PAGE.into(), page_rs(&wired.replace("\"recent\"", "\"recnt\""), ""), &["pages/wired.html has no data-island=\"recnt\" outside <template>", "its placeholders: cart, recent"], "src/pages/wired.rs:14:5"),
        // A placeholder inside another (2026-11-27): the outer one's content is replaced when its Island arrives
        ("a placeholder inside another", PAGE.replace("<div data-island=\"cart\"></div>", "<div data-island=\"cart\">\n<span data-island=\"recent\"></span></div>").replace("\n<div data-island=\"recent\"></div>", ""), page_rs(wired, ""), &["pages/wired.html:3: data-island=\"recent\" is inside data-island=\"cart\": a placeholder's content is replaced when its Island arrives"], "src/pages/wired.rs:12"),
        // An Island that returns a template with placeholders (2026-11-27): nothing would wire them
        ("an Island returning a template with placeholders", PAGE.into(), format!("{}pub async fn wired_island(_ctx: context::ServerIsland) -> Result<WiredView> {{ Ok(WiredView {{ text: String::new() }}) }}\n", page_rs(&wired.replace("\"cart\": part", "\"cart\": wired_island"), "")), &["`WiredView` has Server Island placeholders (data-island), or is a whole document"], "src/pages/wired.rs:13:"),
        // The block removed: the placeholders are left without an Island (2026-11-27: before .island was removed, a warning)
        ("the block removed", PAGE.into(), page_rs("", ""), &["pages/wired.html:2: data-island=\"cart\" has no Island: a template with Server Island placeholders wires them in its declaration, islands { \"cart\": path::to::render, \"recent\": path::to::render }"], "src/pages/wired.rs:12"),
        ("a placeholder left out of the block", PAGE.into(), page_rs(&wired.replace("    \"recent\": part,\n", ""), ""), &["pages/wired.html:4: data-island=\"recent\" has no Island"], "src/pages/wired.rs:12"),
        ("a placeholder written twice in the template", PAGE.replace("<div data-island=\"recent\">", "<div data-island=\"cart\"></div>\n<div data-island=\"recent\">"), page_rs(wired, ""), &["pages/wired.html:4: data-island=\"cart\" is already at line 2"], "src/pages/wired.rs:12"),
        ("a name twice in the block", PAGE.into(), page_rs(&wired.replace("    \"recent\"", "    \"cart\": part,\n    \"recent\""), ""), &["\"cart\" is wired twice in islands"], "src/pages/wired.rs:14:5"),
        ("a second islands block (ignored before)", PAGE.into(), page_rs(&format!("{wired}, islands {{ \"other\": part }}"), ""), &["nothing may follow islands { … }: put every Island in the one block"], "src/pages/wired.rs:15:"),
        // with query(…) (2026-11-28): the names are written out, once each; the function's arguments must fit the entry
        ("with query() and no names", PAGE.into(), page_rs(&with_query("with_q with query()"), ""), &["with query() names no query"], "src/pages/wired.rs:14:"),
        ("a query name twice", PAGE.into(), page_rs(&with_query("with_q with query(\"sort\", \"sort\")"), ""), &["the query name \"sort\" is written twice"], "src/pages/wired.rs:14:"),
        ("an empty query name", PAGE.into(), page_rs(&with_query("with_q with query(\"\")"), ""), &["a query name cannot be empty"], "src/pages/wired.rs:14:"),
        ("with something other than query", PAGE.into(), page_rs(&with_query("with_q with cookies(\"a\")"), ""), &["after the render function, write with query("], "src/pages/wired.rs:14:"),
        ("a function without the query, registered with query(…)", PAGE.into(), page_rs(&with_query("part with query(\"sort\")"), ""), &["E0631", "expected function signature `fn(ServerIslandWithQuery<_>)", "found function signature `fn(ServerIsland)"], "src/pages/wired.rs:14:15"),
        ("a function with the query, registered without with query(…)", PAGE.into(), page_rs(&with_query("with_q"), ""), &["E0631", "expected function signature `fn(ServerIsland<_>)", "found function signature `fn(ServerIslandWithQuery)"], "src/pages/wired.rs:14:15"),
        ("the three arguments of before", PAGE.into(), format!("{}{old}", page_rs(&with_query("old"), "")), &["E0593", "function is expected to take 1 argument, but it takes 3 arguments"], "src/pages/wired.rs:14:15"),
        ("the four arguments of before, with query(…)", PAGE.into(), format!("{}{old}", page_rs(&with_query("old_q with query(\"sort\")"), "")), &["E0593", "function is expected to take 1 argument, but it takes 4 arguments"], "src/pages/wired.rs:14:15"),
        ("a placeholder only inside <template>, in the block", PAGE.into(), page_rs(&wired.replace("    \"recent\"", "    \"preview\": part,\n    \"recent\""), ""), &["pages/wired.html has no data-island=\"preview\" outside <template>"], "src/pages/wired.rs:14:5"),
    ];
    for (what, html, rs, expected, at) in cases {
        write(&html, &rs);
        let (json, stderr) = check();
        let all = format!("{json}\n{stderr}");
        assert!(!json.contains("\"ok\":true"), "{what}: {all}");
        for text in expected {
            assert!(all.contains(text), "{what}: expected {text:?}\n{all}");
        }
        assert!(all.contains(at), "{what}: expected the place {at:?}\n{all}");
        // Only that mistake: the template's impls are still there, so no follow-on errors about the view
        assert!(
            !all.contains("is not satisfied"),
            "{what}: a follow-on error\n{all}"
        );
    }
    // A placeholder on a <p> left unclosed, then one on a <ul>: a browser closes the <p> first, so they are side by side and
    // the page compiles (review, 2026-11-27: <ul> was missing from the tags that close a <p>)
    write(
        &PAGE
            .replace(
                "<div data-island=\"cart\"></div>",
                "<p data-island=\"cart\">Loading the cart",
            )
            .replace(
                "<div data-island=\"recent\"></div>",
                "<ul data-island=\"recent\"><li>Loading</li></ul>",
            ),
        &page_rs(wired, ""),
    );
    let (json, stderr) = check();
    assert!(
        json.contains("\"ok\":true") && json.contains("\"cargo_check\":true"),
        "an unclosed <p> placeholder then a <ul> one: {json}\n{stderr}"
    );
    // A <p> placeholder then a <table> one, in a whole document: a browser closes the <p> before <table> only in no-quirks
    // mode, so with <!doctype html> they are side by side and it compiles; without it the <table> stays inside the <p>
    // and it stops at the declaration (review, 2026-11-27)
    let table_doc = |doctype: &str| {
        format!("{doctype}<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>t</title>\n{{hermet:head}}\n</head>\n<body>\n<p data-island=\"intro\">Loading\n<table data-island=\"rows\"><tr><td>Loading</td></tr></table>\n</body>\n</html>\n")
    };
    let table_rs = format!("{}pub struct DocTable;\nhermet::template!(DocTable, \"pages/doc_table.html\", islands {{ \"intro\": part, \"rows\": part }});\n", page_rs(wired, ""));
    fs::write(
        dir.join("src/pages/doc_table.html"),
        table_doc("<!doctype html>\n"),
    )
    .unwrap();
    write(PAGE, &table_rs);
    let (json, stderr) = check();
    assert!(
        json.contains("\"ok\":true") && json.contains("\"cargo_check\":true"),
        "<p> then <table> after <!doctype html>: {json}\n{stderr}"
    );
    fs::write(dir.join("src/pages/doc_table.html"), table_doc("")).unwrap();
    let (json, stderr) = check();
    let all = format!("{json}\n{stderr}");
    assert!(
        !json.contains("\"ok\":true")
            && all.contains(
                "pages/doc_table.html:9: data-island=\"rows\" is inside data-island=\"intro\""
            ),
        "<p> then <table> without a doctype (quirks mode): {all}"
    );
    // A fragment that starts with <!doctype html> (no <head>, no <body>): it is put in another document, whose mode its
    // doctype does not set, so the <table> may stay inside the <p>: stopped too (review, 2026-11-27)
    fs::write(dir.join("src/pages/doc_table.html"), "<!doctype html>\n<p data-island=\"intro\">Loading\n<table data-island=\"rows\"><tr><td>Loading</td></tr></table>\n").unwrap();
    let (json, stderr) = check();
    let all = format!("{json}\n{stderr}");
    assert!(
        !json.contains("\"ok\":true")
            && all.contains(
                "pages/doc_table.html:3: data-island=\"rows\" is inside data-island=\"intro\""
            ),
        "a fragment with <!doctype html>: {all}"
    );
    fs::remove_file(dir.join("src/pages/doc_table.html")).unwrap();
    // Two documents composed one after the other that wire the same name compile: each .map adds the Islands of the document
    // it makes, and .layout's build-time check compares only a page with its layout. The Gate stops that page at run time,
    // before any Island starts (the shop's tests/islands.mjs, /checks/island-twice)
    write(
        PAGE,
        &page_rs(
            wired,
            "\n    .map(|_page: hermet::Closed| Layout::of(Markup::of(&Part)))",
        ),
    );
    let (json, stderr) = check();
    assert!(
        json.contains("\"ok\":true") && json.contains("\"cargo_check\":true"),
        "{json}\n{stderr}"
    );
    // Markup::of and Markup::each refuse a template with placeholders (EmbeddableTemplate; prototype, 2026-11-26): the view would lose
    // its Islands' wiring. The error names the type and the site's call. A view put in the layout with .map instead of
    // .layout is caught the same way (the layout embeds it with Markup::of), at compile time instead of a 500
    let base_rs = page_rs(wired, "");
    let next = base_rs.lines().count() + 1;
    for (what, line) in [
        ("Markup::of", "pub fn bad() -> Markup { Markup::of(&WiredView { text: String::new() }) }"),
        ("Markup::each", "pub fn bad() -> Markup { Markup::each(vec![WiredView { text: String::new() }]) }"),
        // Over references (#314): the error names the template, not `&WiredView`
        ("Markup::each over references", "pub fn bad(views: &[WiredView]) -> Markup { Markup::each(views) }"),
        (".map instead of .layout", "pub fn bad() -> hermet::BundledPageBody { PageBody::bundled(load).map(|v: WiredView| Layout::of(Markup::of(&v))) }"),
    ] {
        write(PAGE, &format!("{base_rs}{line}\n"));
        let (json, stderr) = check();
        let all = format!("{json}\n{stderr}");
        assert!(!json.contains("\"ok\":true"), "{what}: {all}");
        assert!(all.contains("`WiredView` has Server Island placeholders (data-island), or is a whole document: it is not embedded in another template"), "{what}: the message names the type\n{all}");
        assert!(!all.contains("`&WiredView` has Server Island placeholders"), "{what}: the message names the template, not the reference\n{all}");
        assert!(all.contains(&format!("src/pages/wired.rs:{next}:")), "{what}: the site's call (line {next})\n{all}");
        assert!(all.contains("PageMain"), "{what}: the note says how to put a view in the layout\n{all}");
    }
    // A template without placeholders is still embedded (the layout's Part above, in data_page), and so is a reference to
    // one: `Markup::each(&parts)` compiles (#314)
    write(
        PAGE,
        &format!("{base_rs}pub fn good(parts: &Vec<Part>) -> Markup {{ Markup::each(parts) }}\n"),
    );
    let (json, stderr) = check();
    assert!(
        json.contains("\"ok\":true")
            && json.contains("\"cargo_check\":true")
            && json.contains("\"warnings\":0"),
        "Markup::each over references: {json}\n{stderr}"
    );
    // The page's own HTML (PageMarkup, from PageMain::into_markup) inside a placeholder once the page is put in its layout
    // (2026-11-27): the layout's {main} inside its header placeholder. And in a fragment, which could be embedded anywhere.
    // Both stop at the template's declaration, naming the type
    // The layout has a field inside <template> before it ({label}): the check must still be on {main} (review, 2026-11-27)
    fs::write(
        dir.join("src/components/layout.html"),
        LAYOUT.replace(
            "<header data-island=\"header\"></header>\n{main}",
            "<header data-island=\"header\">{main}</header>",
        ),
    )
    .unwrap();
    write(PAGE, &base_rs);
    let (json, stderr) = check();
    let all = format!("{json}\n{stderr}");
    assert!(!json.contains("\"ok\":true") && all.contains("`PageMarkup` is the page's HTML: it goes only in a layout document, outside any Server Island placeholder") && all.contains("src/pages/wired.rs:8:"), "the page inside the layout's placeholder: {all}");
    fs::write(dir.join("src/components/layout.html"), LAYOUT).unwrap();
    fs::write(
        dir.join("src/components/frame.html"),
        "<div class=\"frame\">{main}</div>\n",
    )
    .unwrap();
    write(PAGE, &format!("{base_rs}pub struct Frame {{ main: hermet::PageMarkup }}\nhermet::template!(Frame, \"components/frame.html\");\n"));
    let (json, stderr) = check();
    let all = format!("{json}\n{stderr}");
    assert!(
        !json.contains("\"ok\":true")
            && all.contains("`PageMarkup` is the page's HTML")
            && all.contains(&format!("src/pages/wired.rs:{}:", next + 1)),
        "the page in a fragment: {all}"
    );
    // The same field can embed a component as Markup. Neither a raw component nor an unrelated
    // type is the page's HTML (#594).
    for ty in ["Part", "bool"] {
        write(PAGE, &format!("{base_rs}pub struct Frame {{ main: {ty} }}\nhermet::template!(Frame, \"components/frame.html\");\n"));
        let (json, stderr) = check();
        let all = format!("{json}\n{stderr}");
        // rustc can qualify the component name with its module.
        let diagnostic = all.replace("wired::Part", "Part");
        assert!(
            !json.contains("\"ok\":true")
                && diagnostic.contains(&format!("`{ty}` cannot be used as template content here")),
            "{ty}: {all}"
        );
        assert!(
            !diagnostic.contains(&format!("`{ty}` is the page's HTML"))
                && all.contains("Markup::of(&component)")
                && all.contains("TrustedHtml")
                && all.contains("String"),
            "{ty}: {all}"
        );
    }
    write(PAGE, &format!("{base_rs}pub struct Frame {{ main: Markup }}\nhermet::template!(Frame, \"components/frame.html\");\npub fn frame() -> Frame {{ Frame {{ main: Markup::of(&Part) }} }}\n"));
    let (json, stderr) = check();
    assert!(
        json.contains("\"ok\":true"),
        "component in a fragment: {json}\n{stderr}"
    );
    // Outside an Island in a complete document, the macro checks TextValue alone.
    fs::write(dir.join("src/components/frame.html"), "<!doctype html><html lang=\"en\"><head><title>Test</title>{hermet:head}</head><body>{main}</body></html>").unwrap();
    write(PAGE, &format!("{base_rs}pub struct Frame {{ main: Part }}\nhermet::template!(Frame, \"components/frame.html\");\n"));
    let (json, stderr) = check();
    let all = format!("{json}\n{stderr}");
    assert!(
        !json.contains("\"ok\":true")
            && all.contains("cannot be used as template text")
            && all.contains("Markup::of(&component)"),
        "component in a document: {all}"
    );
    fs::remove_file(dir.join("src/components/frame.html")).unwrap();
    // A page and its layout with a placeholder of the same name (Issue #386). Each template is right on its own; the pair
    // is stopped where the page is put in its layout, by a `const` assertion inside a generic function. Such an assertion
    // is evaluated only when code is generated, which `cargo check` does not do: `--full` builds the site's code, so the
    // mistake stops here and not at hermet build. Both ways to put a page in its layout: PageBody::layout (wired.rs) and
    // Page::at(…).layout (the manifest)
    let same_name = "the page's template and its layout have a Server Island placeholder (data-island) with the same name";
    let layout_rs = |rs: String| {
        assert!(rs.contains(r#"islands { "header": part }"#));
        rs.replace(
            r#"islands { "header": part }"#,
            r#"islands { "cart": part }"#,
        )
    };
    fs::write(
        dir.join("src/components/layout.html"),
        LAYOUT.replace("data-island=\"header\"", "data-island=\"cart\""),
    )
    .unwrap();
    let rs = layout_rs(page_rs(wired, ""));
    let at = rs
        .lines()
        .position(|l| l.starts_with("pub fn page()"))
        .unwrap()
        + 1;
    write(PAGE, &rs);
    let (json, stderr) = check();
    let all = format!("{json}\n{stderr}");
    assert!(
        json.contains("\"cargo_check\":false")
            && all.contains(same_name)
            && all.contains(&format!("src/pages/wired.rs:{at}:")),
        "a page and its layout with one name, PageBody::layout: {all}"
    );
    assert!(
        !all.contains("is not satisfied"),
        "a follow-on error\n{all}"
    );
    // The page itself put in the layout in the manifest. /w is taken out so that this is the only mistake
    let manifest = fs::read_to_string(dir.join("src/manifest.rs")).unwrap();
    let w = ".page(Page::at(\"/w\", wired::page()).until_deploy())";
    assert!(manifest.contains(w));
    let in_manifest = manifest.replace(
        w,
        ".page(Page::at(\"/w\", wired::load).layout(wired::in_layout).until_deploy())",
    );
    let at = in_manifest
        .lines()
        .position(|l| l.contains("wired::in_layout"))
        .unwrap()
        + 1;
    fs::write(dir.join("src/manifest.rs"), &in_manifest).unwrap();
    // wired.rs without its page(): the PageBody::layout above would be the first error
    let in_layout = "pub fn in_layout(m: hermet::PageMain<WiredView>) -> Layout { Layout::of(m.into_markup()) }\n";
    let without_page = |rs: String| {
        rs.lines()
            .filter(|l| !l.starts_with("pub fn page()"))
            .map(|l| format!("{l}\n"))
            .collect::<String>()
    };
    write(
        PAGE,
        &format!("{}{in_layout}", without_page(layout_rs(page_rs(wired, "")))),
    );
    let (json, stderr) = check();
    let all = format!("{json}\n{stderr}");
    assert!(
        json.contains("\"cargo_check\":false")
            && all.contains(same_name)
            && all.contains(&format!("src/manifest.rs:{at}:")),
        "a page and its layout with one name, Page::at(…).layout: {all}"
    );
    assert!(
        !all.contains("is not satisfied"),
        "a follow-on error\n{all}"
    );
    // With the layout's placeholder renamed, the same site compiles: the assertion is about the pair only
    fs::write(dir.join("src/components/layout.html"), LAYOUT).unwrap();
    write(
        PAGE,
        &format!("{}{in_layout}", without_page(page_rs(wired, ""))),
    );
    let (json, stderr) = check();
    assert!(
        json.contains("\"ok\":true") && json.contains("\"cargo_check\":true"),
        "the page in its layout in the manifest: {json}\n{stderr}"
    );
    fs::write(dir.join("src/manifest.rs"), &manifest).unwrap();
    // ... and with the mistakes gone the site compiles again
    write(PAGE, &page_rs(wired, ""));
    let (json, stderr) = check();
    assert!(json.contains("\"cargo_check\":true"), "{json}\n{stderr}");
    let _ = fs::remove_dir_all(&base);
}
