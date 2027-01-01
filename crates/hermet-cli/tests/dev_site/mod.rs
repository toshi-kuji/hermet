//! A small site and stand-ins for worker-build and workerd, for the tests that run `hermet dev` (`dev_manifest_check.rs`,
//! `dev_exec.rs`).

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Child,
    time::{Duration, Instant},
};

pub struct TempDir(pub PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub struct ChildGuard(pub Option<Child>);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub fn write_executable(path: &Path, content: &str) {
    fs::write(path, content).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

pub fn setup_site(tag: &str) -> (TempDir, PathBuf, PathBuf, std::ffi::OsString) {
    let root =
        TempDir(std::env::temp_dir().join(format!("hermet-dev-mc-{tag}-{}", std::process::id())));
    let _ = fs::remove_dir_all(&root.0);
    let site = root.0.join("site");
    let tools = root.0.join("tools");
    fs::create_dir_all(site.join("src/pages")).unwrap();
    fs::create_dir_all(&tools).unwrap();

    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let dep = |name: &str| {
        format!(
            "{name} = {{ path = {:?} }}",
            crates.join(name).to_string_lossy()
        )
    };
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

    // Stand-in for the Cargo that Hermet starts before worker-build: nothing to compile. Any other command is the real one's
    write_executable(
        &tools.join("cargo"),
        &format!(
            "#!/bin/sh\nif [ \"$1 $2\" = 'build --lib' ]; then exit 0; fi\nexec '{}' \"$@\"\n",
            env!("CARGO")
        ),
    );
    // Stand-in worker-build: emits build/index.js embedding the content of src/version.txt (so editing src/lib.rs
    // alone produces an identical build output, while editing src/version.txt changes the Worker output).
    let worker_build = tools.join("worker-build");
    write_executable(
        &worker_build,
        "#!/bin/sh
if [ \"$1\" = \"--version\" ]; then echo 'worker-build 0.9.0'; exit 0; fi
ver=$(cat src/version.txt)
if [ \"$ver\" = fail-build ]; then echo 'stand-in worker-build: told to fail'; exit 1; fi
mkdir -p build .hermet
echo \"$*\" >> .hermet/worker-build-args
printf 'import \"./index_bg.wasm\";\\nexport default {}; // %s\\n' \"$ver\" > build/index.js
printf '\\000asm\\001\\000\\000\\000\\000\\027\\025hermet_manifest_check\\002' > build/index_bg.wasm
",
    );

    // Stand-in workerd: logs every spawn and every admin request, serves the public HTTP port with the version marker
    // from worker/index.js once /ready has been called (503 before /ready), and supports standalone --socket-fd=check=.
    let fake_workerd = tools.join("fake-workerd");
    write_executable(
        &fake_workerd,
        r#"#!/usr/bin/env node
const fs = require("node:fs");
const http = require("node:http");
const https = require("node:https");
const net = require("node:net");
const path = require("node:path");

const args = process.argv.slice(2);
if (args[0] === "--version") {
  console.log("workerd 2026-12-07");
  process.exit(0);
}

const append = (file, line) => file && fs.appendFileSync(file, line + "\n");
const { FAKE_WORKERD_SPAWNS, FAKE_WORKERD_EVENTS, FAKE_WORKERD_PIDS } = process.env;
append(FAKE_WORKERD_SPAWNS, "spawn");

const config = fs.readFileSync("config.capnp", "utf8");
const workerJs = fs.readFileSync("worker/index.js", "utf8");
const site = path.join("..", "..", "..");
const fdOf = (name) => {
  const arg = args.find((arg) => arg.startsWith(`--socket-fd=${name}=`));
  return arg && Number(arg.split("=")[2]);
};

if (fdOf("check") !== undefined) check();
else serve();

// Answers one request, and stays until it is stopped, as workerd does
function check() {
  append(FAKE_WORKERD_EVENTS, "check");
  if (workerJs.includes("fail-record-write")) fs.mkdirSync(path.join(site, ".hermet", "build-record.json"), { recursive: true });
  const value = config.match(/name = "HERMET_MANIFEST_CHECK", text = "([0-9a-f]+)"/)[1];
  const server = net.createServer((conn) => {
    let req = "";
    conn.on("data", (part) => {
      req += part;
      if (!req.includes("\r\n\r\n")) return;
      if (fs.existsSync(path.join(site, "manifest-panics"))) {
        console.error("panicked at src/manifest.rs:9:10:\npage path /a has the same shape as /a\n    at stack");
        conn.end("HTTP/1.1 500 Error\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
      } else {
        conn.end(`HTTP/1.1 200 OK\r\ncontent-length: ${value.length}\r\nconnection: close\r\n\r\n${value}`);
      }
    });
  });
  server.listen({ fd: fdOf("check") });
}

function serve() {
  const portOf = (name) => Number(config.match(new RegExp(`name = "${name}", address = "127\\.0\\.0\\.1:(\\d+)"`))[1]);
  const adminPort = portOf("admin");
  const token = config.match(/name = "TOKEN", text = "([^"]+)"/)[1];
  let ready = false;

  append(FAKE_WORKERD_PIDS, `${process.pid} ${workerJs.trim().split("\n").at(-1)}`);
  if (workerJs.includes("// fail-startup")) {
    console.error("simulated workerd startup failure");
    process.exit(2);
  }

  const answer = (res, status, body) => res.writeHead(status, { "content-length": Buffer.byteLength(body), connection: "close" }).end(body);
  const pub = http.createServer((req, res) => {
    if (req.method !== "GET") answer(res, 501, "");
    else if (ready) answer(res, 200, workerJs);
    else answer(res, 503, "starting");
  });
  const tls = { cert: fs.readFileSync("admin-cert.pem"), key: fs.readFileSync("admin-key.pem") };
  const admin = https.createServer(tls, (req, res) => {
    if (req.method !== "POST") return answer(res, 501, "");
    console.error("fake-workerd: POST", req.url);
    req.resume();
    req.on("end", () => {
      if (req.headers["x-hermet-dev-token"] !== token) return answer(res, 403, "");
      if (req.url === "/ready") {
        append(FAKE_WORKERD_EVENTS, "ready");
        ready = true;
      }
      answer(res, 200, req.url === "/whoami" ? "hermet dev\n" : "{}");
    });
  });

  pub.listen(portOf("http"), "127.0.0.1", () => {
    // The admin socket is given open, on the port of the configuration (hermet dev never releases that port)
    admin.listen({ fd: fdOf("admin") }, () => {
      const { address, port } = admin.address();
      if (address !== "127.0.0.1" || port !== adminPort) {
        console.error("the admin socket is not on the port of the configuration");
        process.exit(1);
      }
      // As workerd says it, with the port it was given when the configuration has 0
      console.error(`Listening on http://127.0.0.1:${pub.address().port}\nListening on https://127.0.0.1:${adminPort}`);
    });
  });
}
"#,
    );

    let mut paths = vec![tools.clone()];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let path_env = std::env::join_paths(paths).unwrap();
    (root, site, fake_workerd, path_env)
}

pub fn wait_for_log(log_file: &Path, child: &mut Child, needle: &str, timeout: Duration) -> String {
    wait_for_log_count(log_file, child, needle, 1, timeout)
}

pub fn wait_for_log_count(
    log_file: &Path,
    child: &mut Child,
    needle: &str,
    count: usize,
    timeout: Duration,
) -> String {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().unwrap() {
            let text = fs::read_to_string(log_file).unwrap_or_default();
            panic!(
                "hermet dev exited early ({status}) while waiting for {count}x {needle:?}:\n{text}"
            );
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
