//! Verify watched builds before replacing the running worker. Identical builds reuse the live record.
#![cfg(unix)]

use std::{
    fs,
    io::{Read, Write},
    net::TcpStream,
    process::{Command, Stdio},
    time::Duration,
};

mod dev_site;
mod free_port;
use dev_site::{setup_site, wait_for_log, wait_for_log_count, ChildGuard};
use free_port::free_port;

fn http_get(port: u16, path: &str) -> Option<(String, String)> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    stream
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .ok()?;
    let mut buf = String::new();
    stream.read_to_string(&mut buf).ok()?;
    let (head, body) = buf.split_once("\r\n\r\n")?;
    Some((
        head.lines().next().unwrap_or_default().to_string(),
        body.to_string(),
    ))
}

#[test]
fn unchanged_build_skips_check_and_rejected_manifest_keeps_the_live_process() {
    let (root, site, fake_workerd, path_env) = setup_site("watch");
    let spawn_log = root.0.join("spawns.log");
    let events_log = root.0.join("events.log");
    let dev_log = root.0.join("dev.log");
    let port = free_port();
    let log_out = fs::File::create(&dev_log).unwrap();
    let log_err = log_out.try_clone().unwrap();

    let mut cli = ChildGuard(Some(
        Command::new(env!("CARGO_BIN_EXE_hermet"))
            .args(["dev", "--port", &port.to_string()])
            .current_dir(&site)
            .env("PATH", &path_env)
            .env("HERMET_WORKERD_BIN", &fake_workerd)
            .env("FAKE_WORKERD_SPAWNS", &spawn_log)
            .env("FAKE_WORKERD_EVENTS", &events_log)
            .stdout(Stdio::from(log_out))
            .stderr(Stdio::from(log_err))
            .spawn()
            .unwrap(),
    ));

    // 1. Clean initial startup: standalone check before the serving process, valid development build record (version 3)
    let text = wait_for_log(
        &dev_log,
        cli.0.as_mut().unwrap(),
        "Watching ",
        Duration::from_secs(30),
    );
    assert!(text.contains("Manifest: complete"), "{text}");
    assert!(text.contains("Ready:"), "{text}");
    let spawns = fs::read_to_string(&spawn_log).unwrap_or_default();
    assert_eq!(
        spawns.lines().count(),
        2,
        "expected a check and a server on clean dev startup, got:\n{spawns}"
    );
    let events: Vec<String> = fs::read_to_string(&events_log)
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect();
    assert_eq!(
        events,
        ["check", "ready"],
        "expected a standalone check before /ready: {events:?}"
    );
    let record_file = site.join(".hermet/build-record.json");
    let record_text = fs::read_to_string(&record_file).unwrap();
    assert!(record_text.starts_with("{\"version\":3,"), "{record_text}");
    let (status, body) = http_get(port, "/").unwrap();
    assert!(
        status.contains("200") && body.contains("// v1"),
        "{status} {body}"
    );

    // A second CLI cannot reset this mode even while the first one is rebuilding.
    let state = site.join(".hermet/dev/default/state/saved");
    fs::write(&state, "keep").unwrap();
    let other = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["dev", "--fresh", "--no-build", "--port", &port.to_string()])
        .current_dir(&site)
        .env("HERMET_WORKERD_BIN", &fake_workerd)
        .output()
        .unwrap();
    assert!(!other.status.success());
    assert!(String::from_utf8_lossy(&other.stdout).contains("already running"));
    assert_eq!(fs::read_to_string(state).unwrap(), "keep");

    // 2. Unchanged watch rebuild (Launched::Same): edit src/lib.rs (does not change worker-build output)
    //    -> 0 additional workerd spawns, valid development build record (version 3) refreshed
    fs::write(site.join("src/lib.rs"), "// comment edit only\n").unwrap();
    let text = wait_for_log(
        &dev_log,
        cli.0.as_mut().unwrap(),
        "Built: the same as what is served now",
        Duration::from_secs(30),
    );
    assert_eq!(
        fs::read_to_string(&spawn_log)
            .unwrap_or_default()
            .lines()
            .count(),
        2,
        "unchanged rebuild must spawn 0 extra workerd:\n{text}"
    );
    let record_text = fs::read_to_string(&record_file).unwrap();
    assert!(
        record_text.starts_with("{\"version\":3,"),
        "build record must remain valid after Launched::Same: {record_text}"
    );

    // 3. Watch rebuild with panicking manifest: change src/version.txt to v2 and enable manifest-panics
    //    -> prints error [build.manifest], leaves NO build-record.json, keeps the original v1 server
    fs::write(site.join("manifest-panics"), "").unwrap();
    fs::write(site.join("src/version.txt"), "v2\n").unwrap();
    let text = wait_for_log(
        &dev_log,
        cli.0.as_mut().unwrap(),
        "The version from before is still served",
        Duration::from_secs(30),
    );
    assert!(
        text.contains("error [build.manifest]")
            && text.contains("page path /a has the same shape as /a"),
        "{text}"
    );
    assert_eq!(
        fs::read_to_string(&events_log)
            .unwrap()
            .lines()
            .filter(|line| *line == "ready")
            .count(),
        1,
        "a rejected build must never restart the live server"
    );
    assert!(!text.contains("at stack"), "{text}");
    assert_eq!(
        fs::read_to_string(&events_log)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["check", "ready", "check"]
    );
    assert!(
        !record_file.exists(),
        "build-record.json must not exist after manifest panic:\n{text}"
    );
    let current_worker =
        fs::read_to_string(site.join(".hermet/dev/default/worker/index.js")).unwrap();
    assert!(
        current_worker.contains("// v1"),
        "worker snapshot changed: {current_worker}"
    );
    let (status, body) = http_get(port, "/").unwrap();
    assert!(
        status.contains("200") && body.contains("// v1"),
        "original server should serve v1, got {status} {body}"
    );
    assert!(
        site.join(".hermet/dev/default/admin.json").is_file(),
        "admin.json should still exist"
    );
}

/// hermet dev builds for development, and a deploy does not take that build (Issue #565): not while its record matches
/// what is in place, and not until hermet build has made one to deploy. hermet dev --no-build takes both.
#[test]
fn a_development_build_is_served_and_not_deployed() {
    let (root, site, fake_workerd, path_env) = setup_site("development");
    let hermet = |args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_hermet"));
        // A closed port in place of Cloudflare's API: a deploy that got that far would say it could not connect
        command
            .args(args)
            .current_dir(&site)
            .env("PATH", &path_env)
            .env("HERMET_WORKERD_BIN", &fake_workerd);
        command
            .env("CLOUDFLARE_API_TOKEN", "test")
            .env("CLOUDFLARE_ACCOUNT_ID", "0123456789abcdef0123456789abcdef")
            .env("HERMET_TEST_API_BASE", "http://127.0.0.1:9");
        command
    };
    let served = |name: &str, args: &[&str]| {
        let log = root.0.join(name);
        let out = fs::File::create(&log).unwrap();
        let port = free_port().to_string();
        let mut cli = ChildGuard(Some(
            hermet(&[&["dev", "--port", &port], args].concat())
                .stderr(out.try_clone().unwrap())
                .stdout(out)
                .spawn()
                .unwrap(),
        ));
        let text = wait_for_log(
            &log,
            cli.0.as_mut().unwrap(),
            "  Storage:",
            Duration::from_secs(30),
        );
        let child = cli.0.as_mut().unwrap();
        assert!(Command::new("kill")
            .arg(child.id().to_string())
            .status()
            .unwrap()
            .success());
        assert!(child.wait().unwrap().success());
        text
    };
    let built_with = || {
        fs::read_to_string(site.join(".hermet/worker-build-args"))
            .unwrap()
            .lines()
            .last()
            .unwrap()
            .to_string()
    };
    let deploy = || {
        let out = hermet(&["deploy", "--no-build"]).output().unwrap();
        assert!(!out.status.success());
        String::from_utf8_lossy(&out.stdout).into_owned()
    };

    let text = served("dev.log", &["--no-watch"]);
    assert_eq!(built_with(), "--dev");
    assert!(
        text.contains("Development build: the Worker is not optimized"),
        "{text}"
    );
    let refused = deploy();
    assert!(
        refused.contains("a development build of hermet dev")
            && refused.contains("No Cloudflare API was called")
            && refused.contains("hermet build --mode default"),
        "{refused}"
    );
    // Serving it again does not make it one to deploy
    let text = served("dev-no-build.log", &["--no-build"]);
    assert!(
        text.contains("Development build: the Worker is not optimized"),
        "{text}"
    );
    assert!(deploy().contains("a development build of hermet dev"));

    let build = hermet(&["build"]).output().unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stdout)
    );
    assert_eq!(built_with(), "--release");
    let text = served("built.log", &["--no-build"]);
    assert!(!text.contains("Development build"), "{text}");
    let sent = deploy();
    assert!(
        !sent.contains("a development build") && !sent.contains("No Cloudflare API was called"),
        "{sent}"
    );
}

#[test]
fn dev_no_build_skips_manifest_check() {
    let (root, site, fake_workerd, path_env) = setup_site("no-build");
    let build = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["build"])
        .current_dir(&site)
        .env("PATH", &path_env)
        .env("HERMET_WORKERD_BIN", &fake_workerd)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "hermet build failed:\n{}\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let spawn_log = root.0.join("spawns.log");
    let events_log = root.0.join("events.log");
    let dev_log = root.0.join("dev.log");
    let port = free_port();
    let log_out = fs::File::create(&dev_log).unwrap();
    let log_err = log_out.try_clone().unwrap();

    let mut cli = ChildGuard(Some(
        Command::new(env!("CARGO_BIN_EXE_hermet"))
            .args(["dev", "--no-build", "--port", &port.to_string()])
            .current_dir(&site)
            .env("PATH", &path_env)
            .env("HERMET_WORKERD_BIN", &fake_workerd)
            .env("FAKE_WORKERD_SPAWNS", &spawn_log)
            .env("FAKE_WORKERD_EVENTS", &events_log)
            .stdout(Stdio::from(log_out))
            .stderr(Stdio::from(log_err))
            .spawn()
            .unwrap(),
    ));

    let text = wait_for_log(
        &dev_log,
        cli.0.as_mut().unwrap(),
        "Ready:",
        Duration::from_secs(30),
    );
    assert!(!text.contains("Manifest: complete"), "{text}");
    let events: Vec<String> = fs::read_to_string(&events_log)
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect();
    assert_eq!(
        events,
        ["ready"],
        "--no-build must not call /manifest-check: {events:?}"
    );
    assert_eq!(fs::read_to_string(spawn_log).unwrap().lines().count(), 1);
}

#[test]
fn dev_watch_failed_record_write_recovers_and_next_rebuild_succeeds() {
    let (root, site, fake_workerd, path_env) = setup_site("fail-record");
    let dev_log = root.0.join("dev.log");
    let pid_log = root.0.join("pids.log");
    let port = free_port();
    let log_out = fs::File::create(&dev_log).unwrap();
    let log_err = log_out.try_clone().unwrap();

    let mut cli = ChildGuard(Some(
        Command::new(env!("CARGO_BIN_EXE_hermet"))
            .args(["dev", "--port", &port.to_string()])
            .current_dir(&site)
            .env("PATH", &path_env)
            .env("HERMET_WORKERD_BIN", &fake_workerd)
            .env("FAKE_WORKERD_PIDS", &pid_log)
            .stdout(Stdio::from(log_out))
            .stderr(Stdio::from(log_err))
            .spawn()
            .unwrap(),
    ));

    // 1. Initial v1 server is up
    wait_for_log(
        &dev_log,
        cli.0.as_mut().unwrap(),
        "Watching ",
        Duration::from_secs(30),
    );
    let (status, body) = http_get(port, "/").unwrap();
    assert!(
        status.contains("200") && body.contains("// v1"),
        "{status} {body}"
    );

    // The standalone check creates a blocking directory before the record is written.
    fs::write(site.join("src/version.txt"), "fail-record-write\n").unwrap();
    let text = wait_for_log(
        &dev_log,
        cli.0.as_mut().unwrap(),
        "The version from before is still served",
        Duration::from_secs(30),
    );
    assert!(
        text.contains("cannot write") && text.contains("build-record.json"),
        "{text}"
    );

    let pids = fs::read_to_string(&pid_log).unwrap_or_default();
    assert_eq!(
        pids.lines().count(),
        1,
        "no second serving process should have started: {pids}"
    );
    let current_worker =
        fs::read_to_string(site.join(".hermet/dev/default/worker/index.js")).unwrap();
    assert!(
        current_worker.contains("// v1"),
        "worker snapshot changed: {current_worker}"
    );
    let (status, body) = http_get(port, "/").unwrap();
    assert!(
        status.contains("200") && body.contains("// v1"),
        "old site should still answer v1: {status} {body}"
    );
    assert!(
        site.join(".hermet/dev/default/admin.json").is_file(),
        "admin.json should still exist"
    );

    // 3. Remove the blocking directory and trigger next watched rebuild -> succeeds and serves v3
    let record_file = site.join(".hermet/build-record.json");
    fs::remove_dir(&record_file).unwrap();
    fs::write(site.join("src/version.txt"), "v3\n").unwrap();
    wait_for_log_count(
        &dev_log,
        cli.0.as_mut().unwrap(),
        "Ready:",
        2,
        Duration::from_secs(30),
    );
    let (status, body) = http_get(port, "/").unwrap();
    assert!(
        status.contains("200") && body.contains("// v3"),
        "next rebuild should serve v3: {status} {body}"
    );
    let record_text = fs::read_to_string(&record_file).unwrap();
    assert!(record_text.starts_with("{\"version\":3,"), "{record_text}");
}

#[test]
fn watch_does_not_restart_old_code_after_a_migration_failure() {
    let (root, site, fake_workerd, path_env) = setup_site("migration");
    let config = site.join("cloudflare.rs");
    let source = fs::read_to_string(&config).unwrap().replace(
        ".compatibility_date(\"2026-11-13\")",
        ".compatibility_date(\"2026-11-13\").env(D1::binding(\"DB\"), bindings::d1().id(\"local-db\").name(\"test-db\"))",
    );
    fs::write(config, source).unwrap();
    let migrations = site.join("db/migrations/DB");
    fs::create_dir_all(&migrations).unwrap();
    let dev_log = root.0.join("dev.log");
    let port = free_port();
    let log = fs::File::create(&dev_log).unwrap();
    let mut cli = ChildGuard(Some(
        Command::new(env!("CARGO_BIN_EXE_hermet"))
            .args(["dev", "--port", &port.to_string()])
            .current_dir(&site)
            .env("PATH", &path_env)
            .env("HERMET_WORKERD_BIN", &fake_workerd)
            .stderr(Stdio::from(log.try_clone().unwrap()))
            .stdout(Stdio::from(log))
            .spawn()
            .unwrap(),
    ));
    let child = cli.0.as_mut().unwrap();
    let timeout = Duration::from_secs(30);
    wait_for_log(&dev_log, child, "Watching ", timeout);
    assert!(http_get(port, "/").unwrap().0.contains("200"));

    // The stand-in answers /apply without success. A preceding file could already have changed the schema.
    let file = migrations.join("0001_test.sql");
    fs::write(&file, "CREATE TABLE watch_test (id INTEGER);").unwrap();
    let text = wait_for_log(&dev_log, child, "Waiting for the next change", timeout);
    assert!(
        text.contains("0001_test.sql was refused") && text.contains("Nothing is served now"),
        "{text}"
    );
    assert!(http_get(port, "/").is_none());
    assert!(!site.join(".hermet/dev/default/admin.json").exists());

    fs::remove_file(file).unwrap();
    wait_for_log_count(&dev_log, child, "Ready:", 2, timeout);
    assert!(http_get(port, "/").unwrap().0.contains("200"));
}
