//! Unix integration and regression tests for in-dev `workerd` manifest verification and build `Record` reuse:
//! - Clean `hermet dev` spawns `workerd` once (not twice), never creates `.hermet/manifest-check`, calls
//!   `POST /manifest-check` with `x-hermet-dev-token` before `POST /ready`, and writes a valid version 2 build record.
//! - Watch-mode unchanged rebuild (`Launched::Same`) spawns `workerd` zero additional times and leaves a valid v2
//!   `.hermet/build-record.json`.
//! - Watch-mode rebuild with a panicking manifest prints `error [build.manifest]`, leaves no `.hermet/build-record.json`,
//!   and restores the previous `worker` snapshot and working dev server.
//! - `hermet dev --no-build` verifies the existing build record and starts `workerd` without calling `/manifest-check`
//!   or wiring `MANIFEST_CHECK` on `admin`.
#![cfg(unix)]

use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Option<Child>);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn write_executable(path: &Path, content: &str) {
    fs::write(path, content).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn http_get(port: u16, path: &str) -> Option<(String, String)> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").as_bytes()).ok()?;
    let mut buf = String::new();
    stream.read_to_string(&mut buf).ok()?;
    let (head, body) = buf.split_once("\r\n\r\n")?;
    Some((head.lines().next().unwrap_or_default().to_string(), body.to_string()))
}

fn setup_site(tag: &str) -> (TempDir, PathBuf, PathBuf, std::ffi::OsString) {
    let root = TempDir(std::env::temp_dir().join(format!("hermet-dev-mc-{tag}-{}", std::process::id())));
    let _ = fs::remove_dir_all(&root.0);
    let site = root.0.join("site");
    let tools = root.0.join("tools");
    fs::create_dir_all(site.join("src/pages")).unwrap();
    fs::create_dir_all(&tools).unwrap();

    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let dep = |name: &str| format!("{name} = {{ path = {:?} }}", crates.join(name).to_string_lossy());
    fs::write(
        site.join("Cargo.toml"),
        format!(
            "[package]\nname = \"dev-mc-site\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[lib]\ncrate-type = [\"cdylib\"]\n\n[build-dependencies]\n{}\n{}\n\n[workspace]\n",
            dep("hermet-build"),
            dep("hermet-config")
        ),
    )
    .unwrap();
    fs::write(site.join("build.rs"), "#[path = \"cloudflare.rs\"]\nmod site;\nfn main() {\n    hermet_build::run_site(&site::site());\n}\n").unwrap();
    fs::write(site.join("src/lib.rs"), "// v1\n").unwrap();
    fs::write(site.join("src/version.txt"), "v1\n").unwrap();
    fs::write(site.join("src/pages/home.html"), "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>t</title>\n</head>\n<body>\n<p>ok</p>\n</body>\n</html>\n").unwrap();
    fs::write(
        site.join("cloudflare.rs"),
        "use hermet_config::*;\npub fn site() -> Site { Site::new(default) }\nfn default(_: &Ctx) -> Result<Config, ConfigError> {\n    Ok(Config::new().worker(Worker::new(\"dev-mc-site\").compatibility_date(\"2026-11-13\")))\n}\n",
    )
    .unwrap();

    // Stand-in worker-build: emits build/index.js embedding the content of src/version.txt (so editing src/lib.rs
    // alone produces an identical build output, while editing src/version.txt changes the Worker output).
    let worker_build = tools.join("worker-build");
    write_executable(
        &worker_build,
        "#!/bin/sh
if [ \"$1\" = \"--version\" ]; then echo 'worker-build 0.9.0'; exit 0; fi
ver=$(cat src/version.txt)
mkdir -p build
printf 'import \"./index_bg.wasm\";\\nexport default {}; // %s\\n' \"$ver\" > build/index.js
printf '\\000asm\\001\\000\\000\\000\\000\\027\\025hermet_manifest_check\\002' > build/index_bg.wasm
",
    );

    // Stand-in workerd: logs every spawn and every admin request, serves the public HTTP port with the version marker
    // from worker/index.js once /ready has been called (503 before /ready), and supports standalone --socket-fd=check=.
    let fake_workerd = tools.join("fake-workerd");
    write_executable(
        &fake_workerd,
        r#"#!/usr/bin/env python3
import http.server, os, re, socket, sys, threading, time

if sys.argv[1:] == ["--version"]:
    print("workerd 2026-12-07")
    sys.exit(0)

spawn_log = os.environ.get("FAKE_WORKERD_SPAWNS")
events_log = os.environ.get("FAKE_WORKERD_EVENTS")
if spawn_log:
    with open(spawn_log, "a") as f:
        f.write("spawn\n")

config = open("config.capnp").read()
site = os.path.join("..", "..", "..")

check_fds = [a for a in sys.argv if a.startswith("--socket-fd=check=")]
if check_fds:
    value = re.search(r'name = "HERMET_MANIFEST_CHECK", text = "([0-9a-f]+)"', config).group(1)
    fd = int(check_fds[0].split("=")[2])
    conn, _ = socket.socket(fileno=fd).accept()
    req = b""
    while b"\r\n\r\n" not in req:
        req += conn.recv(4096)
    conn.sendall(("HTTP/1.1 200 OK\r\ncontent-length: %d\r\nconnection: close\r\n\r\n%s" % (len(value), value)).encode())
    conn.close()
    time.sleep(600)
    sys.exit(0)

http_port = int(re.search(r'name = "http", address = "127\.0\.0\.1:(\d+)"', config).group(1))
admin_port = int(re.search(r'name = "admin", address = "127\.0\.0\.1:(\d+)"', config).group(1))
token = re.search(r'name = "TOKEN", text = "([^"]+)"', config).group(1)
mc_match = re.search(r'name = "HERMET_MANIFEST_CHECK", text = "([^"]+)"', config)
mc_value = mc_match.group(1) if mc_match else ""
has_mc_binding = 'name = "MANIFEST_CHECK"' in config
worker_js = open(os.path.join("worker", "index.js")).read()
ready = False

pid_log = os.environ.get("FAKE_WORKERD_PIDS")
if pid_log:
    with open(pid_log, "a") as f:
        f.write("%d %s\n" % (os.getpid(), worker_js.strip().splitlines()[-1]))

if "// fail-startup" in worker_js:
    print("simulated workerd startup failure", file=sys.stderr, flush=True)
    sys.exit(2)

def log_event(evt):
    if events_log:
        with open(events_log, "a") as f:
            f.write(evt + "\n")

class PublicHandler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if not ready:
            body = b"starting"
            self.send_response(503)
        else:
            body = worker_js.encode()
            self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, *args):
        pass

class AdminHandler(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        global ready
        length = int(self.headers.get("Content-Length", "0"))
        if length:
            self.rfile.read(length)
        if self.headers.get("x-hermet-dev-token") != token:
            self.send_response(403)
            self.end_headers()
            return
        if self.path == "/manifest-check":
            log_event("manifest-check")
            if not has_mc_binding:
                self.send_response(404)
                self.end_headers()
                return
            if os.path.exists(os.path.join(site, "manifest-panics")):
                print("panicked at src/manifest.rs:9:10:\npage path /a has the same shape as /a\n    at stack", file=sys.stderr, flush=True)
                body = b"Internal Server Error"
                self.send_response(500)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
                return
            if "// fail-record-write" in worker_js:
                os.makedirs(os.path.join(site, ".hermet", "build-record.json"), exist_ok=True)
            body = mc_value.encode()
            self.send_response(200)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        if self.path == "/ready":
            log_event("ready")
            ready = True
            body = b"{}"
            self.send_response(200)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        body = b"hermet dev\n" if self.path == "/whoami" else b"{}"
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, *args):
        pass

http.server.HTTPServer.allow_reuse_address = True
pub = http.server.HTTPServer(("127.0.0.1", http_port), PublicHandler)
adm = http.server.HTTPServer(("127.0.0.1", admin_port), AdminHandler)
threading.Thread(target=pub.serve_forever, daemon=True).start()
adm.serve_forever()
"#,
    );

    let mut paths = vec![tools.clone()];
    paths.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
    let path_env = std::env::join_paths(paths).unwrap();
    (root, site, fake_workerd, path_env)
}

fn wait_for_log(log_file: &Path, child: &mut Child, needle: &str, timeout: Duration) -> String {
    wait_for_log_count(log_file, child, needle, 1, timeout)
}

fn wait_for_log_count(log_file: &Path, child: &mut Child, needle: &str, count: usize, timeout: Duration) -> String {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().unwrap() {
            let text = fs::read_to_string(log_file).unwrap_or_default();
            panic!("hermet dev exited early ({status}) while waiting for {count}x {needle:?}:\n{text}");
        }
        let text = fs::read_to_string(log_file).unwrap_or_default();
        if text.matches(needle).count() >= count {
            return text;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let text = fs::read_to_string(log_file).unwrap_or_default();
    panic!("timed out waiting for {count}x {needle:?}:\n{text}");
}

#[test]
fn dev_single_spawn_unchanged_rebuild_and_panic_rollback() {
    let (root, site, fake_workerd, path_env) = setup_site("watch");
    let spawn_log = root.0.join("spawns.log");
    let events_log = root.0.join("events.log");
    let dev_log = root.0.join("dev.log");
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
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

    // 1. Clean initial startup: exactly 1 workerd spawn, /manifest-check before /ready, valid v2 build record
    let text = wait_for_log(&dev_log, cli.0.as_mut().unwrap(), "Watching ", Duration::from_secs(30));
    assert!(text.contains("Manifest: complete"), "{text}");
    assert!(text.contains("Ready:"), "{text}");
    assert!(!site.join(".hermet/manifest-check").exists());
    let spawns = fs::read_to_string(&spawn_log).unwrap_or_default();
    assert_eq!(spawns.lines().count(), 1, "expected single workerd spawn on clean dev startup, got:\n{spawns}");
    let events: Vec<String> = fs::read_to_string(&events_log).unwrap_or_default().lines().map(String::from).collect();
    assert_eq!(events, ["manifest-check", "ready"], "expected /manifest-check before /ready: {events:?}");
    let record_file = site.join(".hermet/build-record.json");
    let record_text = fs::read_to_string(&record_file).unwrap();
    assert!(record_text.starts_with("{\"version\":2,"), "{record_text}");
    let (status, body) = http_get(port, "/").unwrap();
    assert!(status.contains("200") && body.contains("// v1"), "{status} {body}");

    // 2. Unchanged watch rebuild (Launched::Same): edit src/lib.rs (does not change worker-build output)
    //    -> 0 additional workerd spawns, valid v2 build record refreshed
    fs::write(site.join("src/lib.rs"), "// comment edit only\n").unwrap();
    let text = wait_for_log(&dev_log, cli.0.as_mut().unwrap(), "Built: the same as what is served now", Duration::from_secs(30));
    assert_eq!(fs::read_to_string(&spawn_log).unwrap_or_default().lines().count(), 1, "unchanged rebuild must spawn 0 extra workerd:\n{text}");
    let record_text = fs::read_to_string(&record_file).unwrap();
    assert!(record_text.starts_with("{\"version\":2,"), "build record must remain valid v2 after Launched::Same: {record_text}");

    // 3. Watch rebuild with panicking manifest: change src/version.txt to v2 and enable manifest-panics
    //    -> prints error [build.manifest], leaves NO build-record.json, restores previous v1 server
    fs::write(site.join("manifest-panics"), "").unwrap();
    fs::write(site.join("src/version.txt"), "v2\n").unwrap();
    let text = wait_for_log(&dev_log, cli.0.as_mut().unwrap(), "The version from before is still served", Duration::from_secs(30));
    assert!(text.contains("error [build.manifest]") && text.contains("page path /a has the same shape as /a"), "{text}");
    assert!(!record_file.exists(), "build-record.json must not exist after manifest panic:\n{text}");
    let restored_worker = fs::read_to_string(site.join(".hermet/dev/default/worker/index.js")).unwrap();
    assert!(restored_worker.contains("// v1"), "worker snapshot was not restored: {restored_worker}");
    let (status, body) = http_get(port, "/").unwrap();
    assert!(status.contains("200") && body.contains("// v1"), "restored server should serve v1, got {status} {body}");
    assert!(site.join(".hermet/dev/default/admin.json").is_file(), "admin.json should be restored");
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
    assert!(build.status.success(), "hermet build failed:\n{}\n{}", String::from_utf8_lossy(&build.stdout), String::from_utf8_lossy(&build.stderr));

    let spawn_log = root.0.join("spawns.log");
    let events_log = root.0.join("events.log");
    let dev_log = root.0.join("dev.log");
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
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

    let text = wait_for_log(&dev_log, cli.0.as_mut().unwrap(), "Ready:", Duration::from_secs(30));
    assert!(!text.contains("Manifest: complete"), "{text}");
    let events: Vec<String> = fs::read_to_string(&events_log).unwrap_or_default().lines().map(String::from).collect();
    assert_eq!(events, ["ready"], "--no-build must not call /manifest-check: {events:?}");
    let config = fs::read_to_string(site.join(".hermet/dev/default/config.capnp")).unwrap();
    assert!(!config.contains("name = \"MANIFEST_CHECK\""), "{config}");
}

#[test]
fn dev_watch_failed_startup_recovers_and_next_rebuild_succeeds() {
    let (root, site, fake_workerd, path_env) = setup_site("fail-startup");
    let dev_log = root.0.join("dev.log");
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let log_out = fs::File::create(&dev_log).unwrap();
    let log_err = log_out.try_clone().unwrap();

    let mut cli = ChildGuard(Some(
        Command::new(env!("CARGO_BIN_EXE_hermet"))
            .args(["dev", "--port", &port.to_string()])
            .current_dir(&site)
            .env("PATH", &path_env)
            .env("HERMET_WORKERD_BIN", &fake_workerd)
            .stdout(Stdio::from(log_out))
            .stderr(Stdio::from(log_err))
            .spawn()
            .unwrap(),
    ));

    // 1. Initial v1 server is up
    wait_for_log(&dev_log, cli.0.as_mut().unwrap(), "Watching ", Duration::from_secs(30));
    let (status, body) = http_get(port, "/").unwrap();
    assert!(status.contains("200") && body.contains("// v1"), "{status} {body}");

    // 2. Watched rebuild whose new workerd fails immediately on startup -> restores v1
    fs::write(site.join("src/version.txt"), "fail-startup\n").unwrap();
    let text = wait_for_log(&dev_log, cli.0.as_mut().unwrap(), "The version from before is still served", Duration::from_secs(30));
    assert!(text.contains("workerd stopped while starting"), "{text}");
    let restored_worker = fs::read_to_string(site.join(".hermet/dev/default/worker/index.js")).unwrap();
    assert!(restored_worker.contains("// v1"), "worker snapshot was not restored: {restored_worker}");
    let (status, body) = http_get(port, "/").unwrap();
    assert!(status.contains("200") && body.contains("// v1"), "old site should still answer v1: {status} {body}");
    assert!(site.join(".hermet/dev/default/admin.json").is_file(), "admin.json should be restored");

    // 3. Next watched rebuild succeeds and serves v3 with a valid v2 build record
    fs::write(site.join("src/version.txt"), "v3\n").unwrap();
    wait_for_log_count(&dev_log, cli.0.as_mut().unwrap(), "Ready:", 2, Duration::from_secs(30));
    let (status, body) = http_get(port, "/").unwrap();
    assert!(status.contains("200") && body.contains("// v3"), "next rebuild should serve v3: {status} {body}");
    let record_text = fs::read_to_string(site.join(".hermet/build-record.json")).unwrap();
    assert!(record_text.starts_with("{\"version\":2,"), "{record_text}");
}

#[test]
fn dev_watch_failed_record_write_recovers_and_next_rebuild_succeeds() {
    let (root, site, fake_workerd, path_env) = setup_site("fail-record");
    let dev_log = root.0.join("dev.log");
    let pid_log = root.0.join("pids.log");
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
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
    wait_for_log(&dev_log, cli.0.as_mut().unwrap(), "Watching ", Duration::from_secs(30));
    let (status, body) = http_get(port, "/").unwrap();
    assert!(status.contains("200") && body.contains("// v1"), "{status} {body}");

    // 2. Watched rebuild where /manifest-check passes but record.write(&dir) fails (build-record.json is a directory)
    //    -> new child is stopped and waited for, v1 is restored and still answers
    fs::write(site.join("src/version.txt"), "fail-record-write\n").unwrap();
    let text = wait_for_log(&dev_log, cli.0.as_mut().unwrap(), "The version from before is still served", Duration::from_secs(30));
    assert!(text.contains("cannot write") && text.contains("build-record.json"), "{text}");

    let pids = fs::read_to_string(&pid_log).unwrap_or_default();
    let failed_pid: i32 = pids
        .lines()
        .find(|line| line.contains("// fail-record-write"))
        .and_then(|line| line.split_whitespace().next())
        .and_then(|p| p.parse().ok())
        .unwrap_or_else(|| panic!("expected PID of failed workerd in:\n{pids}"));
    extern "C" {
        fn kill(pid: std::os::raw::c_int, sig: std::os::raw::c_int) -> std::os::raw::c_int;
    }
    // SAFETY: signal 0 only checks whether the process still exists
    assert_ne!(unsafe { kill(failed_pid, 0) }, 0, "new workerd (pid {failed_pid}) must be stopped and reaped after record.write failure");

    let restored_worker = fs::read_to_string(site.join(".hermet/dev/default/worker/index.js")).unwrap();
    assert!(restored_worker.contains("// v1"), "worker snapshot was not restored: {restored_worker}");
    let (status, body) = http_get(port, "/").unwrap();
    assert!(status.contains("200") && body.contains("// v1"), "old site should still answer v1: {status} {body}");
    assert!(site.join(".hermet/dev/default/admin.json").is_file(), "admin.json should be restored");

    // 3. Remove the blocking directory and trigger next watched rebuild -> succeeds and serves v3
    let record_file = site.join(".hermet/build-record.json");
    fs::remove_dir(&record_file).unwrap();
    fs::write(site.join("src/version.txt"), "v3\n").unwrap();
    wait_for_log_count(&dev_log, cli.0.as_mut().unwrap(), "Ready:", 2, Duration::from_secs(30));
    let (status, body) = http_get(port, "/").unwrap();
    assert!(status.contains("200") && body.contains("// v3"), "next rebuild should serve v3: {status} {body}");
    let record_text = fs::read_to_string(&record_file).unwrap();
    assert!(record_text.starts_with("{\"version\":2,"), "{record_text}");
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
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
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
    assert!(text.contains("0001_test.sql was refused") && text.contains("Nothing is served now"), "{text}");
    assert!(http_get(port, "/").is_none());
    assert!(!site.join(".hermet/dev/default/admin.json").exists());

    fs::remove_file(file).unwrap();
    wait_for_log_count(&dev_log, child, "Ready:", 2, timeout);
    assert!(http_get(port, "/").unwrap().0.contains("200"));
}
