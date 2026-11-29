// Checks, by compiling for wasm32, that GetDeps (what Hermet passes to GET handlers) cannot call session operations or purge.
// GetDeps lives in the part that runs only on Workers (runtime), so an ordinary compile_fail doctest (native) cannot check this.
//
//  - Compiles: GetDeps's bindings(), shared(), cookie(), login_url(). Deps's sessions() and purge() (control: they do exist)
//  - Fails: GetDeps's sessions() and purge() (each separately), and dereferencing to Deps (it has no Deref)
//
// Usage: node scripts/check-get-deps.cjs (needs the wasm32-unknown-unknown target)
const { spawnSync } = require("child_process");
const fs = require("fs"), os = require("os"), path = require("path");

const repo = path.resolve(__dirname, "..");
const dir = fs.mkdtempSync(path.join(os.tmpdir(), "hermet-get-deps-"));
let failed = 0;
// Wrap from right after creation (so a failure during setup does not leave the temporary folder behind)
try {
fs.mkdirSync(path.join(dir, "src"));
fs.writeFileSync(path.join(dir, "Cargo.toml"), `[package]
name = "get-deps-check"
version = "0.0.0"
edition = "2021"
publish = false

[lib]
path = "src/lib.rs"

[dependencies]
hermet = { path = ${JSON.stringify(path.join(repo, "crates/hermet"))} }

[workspace]
`);
// Resolve with the same dependency versions
fs.copyFileSync(path.join(repo, "Cargo.lock"), path.join(dir, "Cargo.lock"));

const cases = [
  { name: "GetDeps read features are usable", ok: true, code: `
pub async fn f(d: hermet::GetDeps) {
    let _ = d.bindings();
    let _ = d.shared();
    let _ = d.cookie("cart");
    let _ = d.login_url();
}` },
  { name: "control: sessions() and purge() can be called on Deps", ok: true, code: `
pub async fn f(d: hermet::Deps) {
    let _ = d.sessions().end().await;
    let _ = d.purge(&[]).await;
}` },
  { name: "sessions() cannot be called on GetDeps", ok: false, want: "no method named `sessions`", code: `
pub async fn f(d: hermet::GetDeps) {
    let _ = d.sessions();
}` },
  { name: "purge() cannot be called on GetDeps", ok: false, want: "no method named `purge`", code: `
pub async fn f(d: hermet::GetDeps) {
    let _ = d.purge(&[]).await;
}` },
  { name: "GetDeps has no dereference to Deps", ok: false, want: "cannot be dereferenced", code: `
pub fn f(d: &hermet::GetDeps) {
    let _: &hermet::Deps = &**d;
}` },
];

const target = path.join(repo, "target");
for (const c of cases) {
  fs.writeFileSync(path.join(dir, "src/lib.rs"), c.code.trim() + "\n");
  const r = spawnSync("cargo", ["check", "--quiet", "--target", "wasm32-unknown-unknown", "--manifest-path", path.join(dir, "Cargo.toml")], {
    encoding: "utf8",
    env: { ...process.env, CARGO_TARGET_DIR: target },
  });
  const out = (r.stdout || "") + (r.stderr || "");
  // A failing case passes only when it fails for the expected reason (failing for another reason proves nothing about the type guard)
  const pass = c.ok ? r.status === 0 : r.status !== 0 && out.includes(c.want);
  if (!pass) failed++;
  console.log(`${pass ? "OK  " : "NG  "} ${c.name}${pass ? "" : "\n" + out.split("\n").filter((l) => /error/.test(l)).slice(0, 5).join("\n")}`);
}
} finally {
  // Do not leave the temporary folder behind, even if an exception is thrown midway
  fs.rmSync(dir, { recursive: true, force: true });
}
process.exit(failed ? 1 : 0);
