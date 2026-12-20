"""Local-only fixture. The synthetic header is never a production credential."""

import signal
from tempfile import TemporaryDirectory
from pathlib import Path
from subprocess import Popen, run
import json
import os
import time
import http.client

os.chdir(Path(__file__).resolve().parent)
run(
    ["cargo", "build", "--release", "--target", "wasm32-unknown-unknown", "--locked"],
    check=True,
)
target = Path(os.environ.get("CARGO_TARGET_DIR", "target"))
run(
    [
        "wasm-bindgen",
        "--target",
        "web",
        "--out-dir",
        "out",
        target / "wasm32-unknown-unknown/release/access_probe.wasm",
    ],
    check=True,
)


def modules(first):
    files = [Path(first)]
    if first == "public.js":
        files.append(Path("bridge.js"))
    files += sorted(Path("out").rglob("*.js")) + [Path("out/access_probe_bg.wasm")]
    return ", ".join(
        f'(name = "{p}", {"wasm" if p.suffix == ".wasm" else "esModule"} = embed "{p}")'
        for p in files
    )


cfg = Path("probe.capnp")
cfg.write_text(f"""using Workerd = import "/workerd/workerd.capnp";
const config :Workerd.Config = (
 services = [
 (name = "admin", worker = (compatibilityDate = "2026-11-13",
 modules = [{modules("bridge.js")}],
 accessBlobHeader = "X-Local-Probe",
 accessBindingService = (name = "identity"),
 bindings = [(name = "OPERATIONS", service = (name = "public", entrypoint = "Operations"))])),
 (name = "identity", worker = (compatibilityDate = "2026-11-13",
 modules = [(name = "identity.js", esModule = embed "identity.js")])),
 (name = "public", worker = (compatibilityDate = "2026-11-13",
 modules = [{modules("public.js")}]))],
 sockets = [(name = "admin", address = "127.0.0.1:18565", http = (), service = "admin"),
 (name = "public", address = "127.0.0.1:18566", http = (), service = "public")]);
""")


def get(port, path, headers):
    c = http.client.HTTPConnection("127.0.0.1", port, timeout=4)
    try:
        c.request("GET", path, headers=headers)
        r = c.getresponse()
        return r.status, r.read().decode()
    finally:
        c.close()


proc = Popen(["workerd", "serve", "--experimental", cfg])
try:
    for _ in range(100):
        if proc.poll() is not None:
            raise RuntimeError("workerd exited")
        try:
            get(18566, "/", {})
            break
        except ConnectionRefusedError:
            time.sleep(0.05)
    email = {"email": "reader@example.invalid"}
    for name, blob, code in [
        ("missing", None, 403),
        ("wrong audience", dict(app_aud="wrong", jwt_claims=email), 403),
        ("audience alone", dict(app_aud="test-aud"), 403),
        ("no email", dict(app_aud="test-aud", jwt_claims={"name": "reader"}), 403),
        ("lookup failed", dict(app_aud="test-aud", jwt_claims={"fail": True}), 403),
        (
            "other user",
            dict(app_aud="test-aud", jwt_claims={"email": "other@example.invalid"}),
            403,
        ),
        ("allowed", dict(app_aud="test-aud", jwt_claims=email), 200),
    ]:
        headers = {} if blob is None else {"X-Local-Probe": json.dumps(blob)}
        headers["Cf-Access-Authenticated-User-Email"] = "reader@example.invalid"
        result = get(18565, "/", headers)
        print(name, result)
        if result != (code, "named-fetch" if code == 200 else "denied"):
            raise RuntimeError(name)
    for path in ["/", "/Operations", "/admin"]:
        result = get(18566, path, {})
        print("public", path, result)
        if result != (404, "public"):
            raise RuntimeError(path)
finally:
    proc.terminate()
    proc.wait()
    cfg.unlink()


def wrangler(configs, cases):
    port = 18567
    args = ["wrangler", "dev", "--local", "--ip", "127.0.0.1", "--port", str(port)]
    for cfg in configs:
        args.extend(["-c", cfg])
    proc = Popen(args, start_new_session=True)
    try:
        for _ in range(160):
            if proc.poll() is not None:
                raise RuntimeError("Wrangler exited")
            try:
                get(port, "/", {})
                break
            except ConnectionRefusedError:
                time.sleep(0.1)
        for path, expected in cases:
            result = get(port, path, {})
            print(path, result[0])
            if result != expected:
                raise RuntimeError((path, result[0], expected))
    finally:
        if proc.poll() is None:
            os.killpg(proc.pid, signal.SIGTERM)
        proc.wait()


wrangler(["admin.json", "public.json"], [("/", (200, "named-fetch"))])
with TemporaryDirectory(dir=".") as tmp:
    root = Path(tmp)
    assets = root / "static"
    assets.mkdir()
    for filename in ["private.html", "probe.txt"]:
        (assets / filename).write_text("fixture")
    config = root / "wrangler.json"
    for first in [False, True]:
        print("run_worker_first", first)
        config.write_text(
            json.dumps(
                dict(
                    name="assets-probe",
                    main="../bridge.js",
                    compatibility_date="2026-11-13",
                    assets=dict(directory="./static", run_worker_first=first),
                )
            )
        )
        expected = (403, "denied") if first else (200, "fixture")
        wrangler(
            [config],
            [
                ("/private", expected),
                ("/probe.txt", expected),
                ("/missing", (403, "denied")),
            ],
        )
