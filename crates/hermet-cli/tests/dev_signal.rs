//! Unix integration test for `hermet dev --no-build` signal handling:
//! sends an actual `SIGTERM` to a running `hermet dev --no-build` process whose `workerd` child ignores `SIGTERM`,
//! and verifies that:
//! - `SIGTERM` is forwarded to the child exactly once (not duplicated on the next poll),
//! - `hermet dev` escalates to `SIGKILL` after its grace period and exits with status 0 within the timeout,
//! - the child process is gone, and
//! - `.hermet/dev/default/admin.json` has been removed.
#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

mod free_port;
use free_port::free_port;

extern "C" {
    fn kill(pid: std::os::raw::c_int, sig: std::os::raw::c_int) -> std::os::raw::c_int;
}

const SIGTERM: std::os::raw::c_int = 15;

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

#[test]
fn dev_no_build_escalates_to_sigkill_on_sigterm() {
    let root =
        TempDir(std::env::temp_dir().join(format!("hermet-dev-signal-{}", std::process::id())));
    let _ = fs::remove_dir_all(&root.0);
    let site = root.0.join("site");
    let tools = root.0.join("tools");
    fs::create_dir_all(site.join("src/pages")).unwrap();
    fs::create_dir_all(&tools).unwrap();

    // Minimal site configured in cloudflare.rs (same layout as tests/deploy_rust.rs)
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let dep = |name: &str| {
        format!(
            "{name} = {{ path = {:?} }}",
            crates.join(name).to_string_lossy()
        )
    };
    fs::write(
        site.join("Cargo.toml"),
        format!("[package]\nname = \"dev-signal-site\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[lib]\ncrate-type = [\"cdylib\"]\n\n[build-dependencies]\n{}\n{}\n\n[workspace]\n", dep("hermet-build"), dep("hermet-config")),
    )
    .unwrap();
    fs::write(site.join("build.rs"), "#[path = \"cloudflare.rs\"]\nmod site;\nfn main() {\n    hermet_build::run_site(&site::site());\n}\n").unwrap();
    fs::write(site.join("src/lib.rs"), "").unwrap();
    fs::write(site.join("src/pages/home.html"), "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>t</title>\n</head>\n<body>\n<p>ok</p>\n</body>\n</html>\n").unwrap();
    fs::write(
        site.join("cloudflare.rs"),
        "use hermet_config::*;\npub fn site() -> Site { Site::new(default) }\nfn default(_: &Ctx) -> Result<Config, ConfigError> {\n    Ok(Config::new().worker(Worker::new(\"dev-signal-site\").compatibility_date(\"2026-11-13\")))\n}\n",
    )
    .unwrap();

    // Stand-in for the Cargo that Hermet starts before worker-build: nothing to compile. Any other command is the real one's
    write_executable(
        &tools.join("cargo"),
        &format!(
            "#!/bin/sh\nif [ \"$1 $2\" = 'build --lib' ]; then exit 0; fi\nexec '{}' \"$@\"\n",
            env!("CARGO")
        ),
    );
    // Stand-in worker-build so `hermet build` creates build/index.js and .hermet/build-record.json without wasm32: the
    // Wasm file only says that the Worker answers the check of the manifest
    let worker_build = tools.join("worker-build");
    write_executable(
        &worker_build,
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'worker-build 0.9.0'; exit 0; fi\nmkdir -p build && printf 'import \"./index_bg.wasm\";\\nexport default {};\\n' > build/index.js\nprintf '\\000asm\\001\\000\\000\\000\\000\\027\\025hermet_manifest_check\\002' > build/index_bg.wasm\n",
    );
    // Stand-in workerd for the check of the manifest: it answers the check's path with the value of its configuration
    let check_workerd = tools.join("check-workerd");
    write_executable(
        &check_workerd,
        r#"#!/usr/bin/env node
const fs = require("node:fs");
const net = require("node:net");
const args = process.argv.slice(2);
if (args[0] === "--version") {
  console.log("workerd 2026-12-07");
  process.exit(0);
}
const value = fs.readFileSync("config.capnp", "utf8").match(/name = "HERMET_MANIFEST_CHECK", text = "([0-9a-f]+)"/)[1];
const fd = Number(args.find((arg) => arg.startsWith("--socket-fd=check=")).split("=")[2]);
const server = net.createServer((conn) => {
  let req = "";
  conn.on("data", (part) => {
    req += part;
    if (!req.includes("\r\n\r\n")) return;
    conn.end(`HTTP/1.1 200 OK\r\ncontent-length: ${value.length}\r\nconnection: close\r\n\r\n${value}`);
    server.close();
  });
});
server.listen({ fd });
"#,
    );
    let mut paths = vec![tools.clone()];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let path_env = std::env::join_paths(paths).unwrap();

    let build = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["build"])
        .current_dir(&site)
        .env("PATH", &path_env)
        .env("HERMET_WORKERD_BIN", &check_workerd)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "hermet build failed:\n{}\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    // Stand-in workerd that answers the admin door, records every SIGTERM it receives, and refuses to exit on SIGTERM
    let fake_workerd = tools.join("fake-workerd");
    let child_pid_file = root.0.join("child.pid");
    let sigterm_log = root.0.join("sigterms.log");
    write_executable(
        &fake_workerd,
        r#"#!/usr/bin/env node
const fs = require("node:fs");
const https = require("node:https");
const args = process.argv.slice(2);

if (args[0] === "--version") {
  console.log("workerd 2026-12-07");
  process.exit(0);
}

process.on("SIGTERM", () => fs.appendFileSync(process.env.FAKE_WORKERD_SIGTERM_LOG, "TERM\n"));
fs.writeFileSync(process.env.FAKE_WORKERD_PID_FILE, String(process.pid));

if (!/name = "admin", address = "127\.0\.0\.1:(\d+)"/.test(fs.readFileSync("config.capnp", "utf8"))) {
  console.error("admin port not found in config.capnp");
  process.exit(2);
}

const tls = { cert: fs.readFileSync("admin-cert.pem"), key: fs.readFileSync("admin-key.pem") };
const admin = https.createServer(tls, (req, res) => {
  req.resume();
  req.on("end", () => {
    const body = req.url === "/whoami" ? "hermet dev\n" : "{}";
    res.writeHead(200, { "content-type": "application/json", "content-length": body.length, connection: "close" }).end(body);
  });
});
// The admin socket is given open
admin.listen({ fd: Number(args.find((arg) => arg.startsWith("--socket-fd=admin=")).split("=")[2]) });
"#,
    );

    let port = free_port();
    let log_file = root.0.join("dev.log");
    let log_out = fs::File::create(&log_file).unwrap();
    let log_err = log_out.try_clone().unwrap();

    let mut cli = ChildGuard(Some(
        Command::new(env!("CARGO_BIN_EXE_hermet"))
            .args(["dev", "--no-build", "--port", &port.to_string()])
            .current_dir(&site)
            .env("HERMET_WORKERD_BIN", &fake_workerd)
            .env("FAKE_WORKERD_PID_FILE", &child_pid_file)
            .env("FAKE_WORKERD_SIGTERM_LOG", &sigterm_log)
            .stdout(Stdio::from(log_out))
            .stderr(Stdio::from(log_err))
            .spawn()
            .unwrap(),
    ));

    let admin_json = site.join(".hermet/dev/default/admin.json");
    let ready_deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < ready_deadline {
        if let Some(status) = cli.0.as_mut().unwrap().try_wait().unwrap() {
            let output = fs::read_to_string(&log_file).unwrap_or_default();
            panic!("hermet dev exited early ({status}):\n{output}");
        }
        let log_text = fs::read_to_string(&log_file).unwrap_or_default();
        if log_text.contains("Ready:") && admin_json.is_file() && child_pid_file.is_file() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        admin_json.is_file(),
        "admin.json was not created:\n{}",
        fs::read_to_string(&log_file).unwrap_or_default()
    );
    let child_pid: i32 = fs::read_to_string(&child_pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(child_pid > 0);

    // Send an actual SIGTERM to the running `hermet dev --no-build` process
    let cli_pid = cli.0.as_ref().unwrap().id() as std::os::raw::c_int;
    let began = Instant::now();
    // SAFETY: cli_pid is the child process we spawned and have not reaped yet
    assert_eq!(
        unsafe { kill(cli_pid, SIGTERM) },
        0,
        "failed to send SIGTERM to hermet dev"
    );

    let exit_status = loop {
        if let Some(status) = cli.0.as_mut().unwrap().try_wait().unwrap() {
            cli.0 = None;
            break status;
        }
        if began.elapsed() > Duration::from_secs(12) {
            let _ = unsafe { kill(child_pid, 9) };
            let output = fs::read_to_string(&log_file).unwrap_or_default();
            panic!("hermet dev did not exit within timeout after SIGTERM:\n{output}");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let elapsed = began.elapsed();

    // 1. CLI exits successfully within the timeout (after ~5s grace period)
    assert!(
        exit_status.success(),
        "hermet dev should exit with 0 on SIGTERM, got {exit_status}"
    );
    assert!(
        elapsed >= Duration::from_secs(4),
        "should give the child the grace period before SIGKILL, exited in {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_secs(10),
        "should escalate to SIGKILL promptly after grace, exited in {elapsed:?}"
    );

    // 2. Child process is gone
    let alive = unsafe { kill(child_pid, 0) } == 0;
    if alive {
        let _ = unsafe { kill(child_pid, 9) };
    }
    assert!(
        !alive,
        "fake workerd child (pid {child_pid}) should have been terminated"
    );

    // 3. admin.json has been removed
    assert!(
        !admin_json.exists(),
        "admin.json should be removed on shutdown"
    );

    // 4. SIGTERM was forwarded exactly once (not duplicated on the next poll)
    let sigterms = fs::read_to_string(&sigterm_log).unwrap_or_default();
    assert_eq!(
        sigterms.lines().count(),
        1,
        "expected exactly 1 SIGTERM forwarded to child, got: {sigterms:?}"
    );
}
