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
        r#"#!/usr/bin/env python3
import http.server, os, re, ssl, socket, socketserver, sys, threading, time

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
    if events_log:
        with open(events_log, "a") as f:
            f.write("check\n")
    if "fail-record-write" in open("worker/index.js").read():
        os.makedirs(os.path.join(site, ".hermet", "build-record.json"), exist_ok=True)
    value = re.search(r'name = "HERMET_MANIFEST_CHECK", text = "([0-9a-f]+)"', config).group(1)
    fd = int(check_fds[0].split("=")[2])
    conn, _ = socket.socket(fileno=fd).accept()
    req = b""
    while b"\r\n\r\n" not in req:
        req += conn.recv(4096)
    if os.path.exists(os.path.join(site, "manifest-panics")):
        print("panicked at src/manifest.rs:9:10:\npage path /a has the same shape as /a\n    at stack", file=sys.stderr, flush=True)
        conn.sendall(b"HTTP/1.1 500 Error\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
    else:
        conn.sendall(("HTTP/1.1 200 OK\r\ncontent-length: %d\r\nconnection: close\r\n\r\n%s" % (len(value), value)).encode())
    conn.close()
    time.sleep(600)
    sys.exit(0)

http_port = int(re.search(r'name = "http", address = "127\.0\.0\.1:(\d+)"', config).group(1))
admin_port = int(re.search(r'name = "admin", address = "127\.0\.0\.1:(\d+)"', config).group(1))
token = re.search(r'name = "TOKEN", text = "([^"]+)"', config).group(1)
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
        print("fake-workerd: POST", self.path, file=sys.stderr, flush=True)
        length = int(self.headers.get("Content-Length", "0"))
        if length:
            self.rfile.read(length)
        if self.headers.get("x-hermet-dev-token") != token:
            self.send_response(403)
            self.end_headers()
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

# HTTPServer calls getfqdn at bind time, once per port, before either can serve.
# These handlers use only the numeric loopback address. Keep port reuse for restarts.
class LoopbackServer(socketserver.TCPServer):
    allow_reuse_address = True

pub = LoopbackServer(("127.0.0.1", http_port), PublicHandler)
# The admin socket is given open, on the port of the configuration (hermet dev never releases that port)
adm = LoopbackServer(("127.0.0.1", admin_port), AdminHandler, bind_and_activate=False)
adm.socket.close()
adm.socket = socket.socket(fileno=int([a for a in sys.argv if a.startswith("--socket-fd=admin=")][0].split("=")[2]))
if adm.socket.getsockname() != ("127.0.0.1", admin_port):
    sys.exit("the admin socket is not on the port of the configuration")
# As workerd says it, with the port it was given when the configuration has 0
print(f"Listening on http://127.0.0.1:{pub.server_address[1]}\nListening on https://127.0.0.1:{admin_port}", file=sys.stderr, flush=True)
threading.Thread(target=pub.serve_forever, daemon=True).start()
tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
tls.load_cert_chain("admin-cert.pem", "admin-key.pem")
adm.socket = tls.wrap_socket(adm.socket, server_side=True)
adm.serve_forever()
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
