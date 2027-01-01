// Dependency allowlist (plan 3.3). Runs in CI.
//  1. External crates used directly by Hermet's crates must be on the allowlist below (normal and build dependencies; test-only dependencies are ignored)
//  2. Every crate that the Workers crate (hermet) pulls into the Wasm must also be in the set that worker (workers-rs) alone pulls in
//     (no extra crates in the Wasm). To catch transitive dependencies added through features, the whole set is compared, not just direct dependencies,
//     by name and version. Only normal dependencies are followed; proc-macro crates run on the build machine and never reach the Wasm, so they are not followed.
//     The baseline is a small project in a temporary directory that depends only on worker, resolved with the same Cargo.lock so the versions match.
//     Counting worker's dependencies inside the same workspace does not work: Cargo unifies features across every user,
//     so crates Hermet adds through features would show up on worker's side too (confirmed on 2026-11-18)
// Usage: node scripts/check-deps.mjs (reads cargo metadata)
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

// For each Hermet crate, the external crates it may use directly
const ALLOWED = {
  // pulldown-cmark, unicase (footnote labels) and toml are optional dependencies of the build machine alone (target cfg(not(target_arch = "wasm32"))): the
  // render program of static generation reads a folder of Markdown with them (App::markdown). The check of the Wasm below
  // reads the graph for wasm32, where they are not
  hermet: ["worker", "futures-util", "serde", "serde_json", "wasm-bindgen", "wasm-bindgen-futures", "url", "pulldown-cmark", "unicase", "toml"],
  "hermet-syntax": [],
  "hermet-macros": [],
  // The site's Cloudflare configuration as Rust (prototype; not used by hermet check yet). The design builds it natively on every check,
  // so it stays without external dependencies
  "hermet-config": [],
  // Runs only at build time (checks of wrangler.toml and Cargo.toml, normalizing form_redirects). Never goes into the Wasm.
  // oxc_* is used only when the experimental feature experimental-island-bundle is enabled (bundles Client Island JS into one file; plan 9.2)
  "hermet-build": ["toml", "url", "oxc_allocator", "oxc_parser", "oxc_semantic", "oxc_span"],
  // The CLI, which runs only on the local machine. Never goes into the Wasm. reqwest (blocking, multipart, rustls) is the HTTP and TLS for deploy and secret put.
  // blake3 (pure) names public files (the BLAKE3 of the content, same as Wrangler).
  // getrandom takes the bytes of a new session key from the operating system's random source (deploy and session-key add)
  // cap-std and cap-fs-ext let hermet new create files relative to open folders and refuse symbolic links.
  // aws-lc-rs streams SHA-256 for cached workerd binaries. The CLI already builds it through rustls.
  // rcgen creates each dev admin certificate. windows-sys restricts access to private files on Windows.
  // rpassword reads a deployment token from the controlling terminal with echo off.
  // jobserver is the one limit on the jobs of the two Cargos of a build. The CLI already builds it through aws-lc-rs.
  "hermet-cli": ["rpassword", "reqwest", "blake3", "getrandom", "cap-std", "cap-fs-ext", "aws-lc-rs", "rcgen", "windows-sys", "jobserver"],
};
// Crates excluded from the root workspace (they have their own Cargo.lock). They run only on the local machine and never go into the Wasm.
// In the same workspace, reqwest enabled more tokio features, and mio showed up in the check of hermet's Wasm (2026-11-21)
const SEPARATE = ["hermet-cli"];
const ROOT = "worker";

const root = path.join(import.meta.dirname, "..");
const metadata = (dir, locked) =>
  JSON.parse(execFileSync("cargo", ["metadata", "--format-version", "1", ...(locked ? ["--locked"] : []), "--filter-platform", "wasm32-unknown-unknown"], { cwd: dir, encoding: "utf8", maxBuffer: 1 << 28 }));

// All crates that go into the Wasm (name and version): follow only normal dependencies (dep_kinds kind is null), and not past proc-macro crates
const graph = (meta) => {
  const byId = new Map(meta.packages.map((p) => [p.id, p]));
  const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
  const isProcMacro = (id) => byId.get(id).targets.some((t) => t.kind.includes("proc-macro"));
  const closure = (rootId) => {
    const seen = new Set();
    const walk = (id) => {
      if (seen.has(id)) return;
      seen.add(id);
      if (isProcMacro(id)) return;
      for (const d of nodes.get(id).deps) if (d.dep_kinds.some((k) => k.kind === null)) walk(d.pkg);
    };
    walk(rootId);
    return [...seen].filter((id) => !isProcMacro(id));
  };
  const label = (id) => `${byId.get(id).name} ${byId.get(id).version}`;
  return { byId, closure, label };
};

const meta = metadata(root, true);
const { byId, closure, label } = graph(meta);
const workspace = new Set(meta.workspace_members);

let ng = 0;
const check = (name, ok, detail) => {
  console.log(`${ok ? "OK" : "NG"}  ${name}${ok || detail === undefined ? "" : ` (${JSON.stringify(detail)})`}`);
  if (!ok) ng++;
};

// Baseline: a temporary project that depends only on worker (same worker spec as the workspace, same Cargo.lock)
const spec = fs.readFileSync(path.join(root, "Cargo.toml"), "utf8").match(/^worker\s*=\s*(\{.*\}|".*")\s*$/m)?.[1];
const base = fs.mkdtempSync(path.join(os.tmpdir(), "hermet-deps-"));
let workerTree = new Set();
try {
  fs.mkdirSync(path.join(base, "src"));
  fs.writeFileSync(path.join(base, "src", "lib.rs"), "");
  fs.writeFileSync(path.join(base, "Cargo.toml"), `[package]\nname = "worker-only"\nversion = "0.0.0"\nedition = "2021"\n\n[dependencies]\nworker = ${spec}\n\n[workspace]\n`);
  fs.copyFileSync(path.join(root, "Cargo.lock"), path.join(base, "Cargo.lock"));
  const bm = metadata(base, false);
  const b = graph(bm);
  const id = bm.resolve.nodes.find((n) => b.byId.get(n.id).name === ROOT)?.id;
  workerTree = new Set(id ? b.closure(id).map(b.label) : []);
} finally {
  fs.rmSync(base, { recursive: true, force: true });
}
check(`read the crates that go into the Wasm when only worker is used (${workerTree.size}; worker spec: ${spec})`, workerTree.size > 1);

// Every workspace crate under crates/ is in ALLOWED (if a new crate is added but not listed, its dependencies go unchecked)
// Counted by folder name (so crates excluded from the workspace are caught too)
const crates = fs.readdirSync(path.join(root, "crates")).filter((d) => fs.existsSync(path.join(root, "crates", d, "Cargo.toml")));
const unlisted = crates.filter((c) => !(c in ALLOWED));
check(`every crate under crates/ (${crates.join(", ")}) is on the allowlist`, unlisted.length === 0, unlisted);

for (const [crate, allowed] of Object.entries(ALLOWED)) {
  // A crate in a separate workspace is read with its own Cargo.lock
  const own = SEPARATE.includes(crate) ? metadata(path.join(root, "crates", crate), true) : null;
  const pkg = own ? own.packages.find((p) => p.name === crate) : meta.packages.find((p) => p.name === crate && workspace.has(p.id));
  if (!pkg) {
    check(`${crate} is in the workspace`, false);
    continue;
  }
  // Test-only dependencies (kind dev) go into neither the Wasm nor the build, so they are ignored
  const external = pkg.dependencies.filter((d) => !d.path && d.kind !== "dev").map((d) => d.name);
  const extra = external.filter((d) => !allowed.includes(d));
  check(`${crate}'s external dependencies are on the allowlist (${external.join(", ") || "none"})`, extra.length === 0, extra);
  if (crate === "hermet") {
    const tree = closure(pkg.id).filter((id) => !workspace.has(id));
    const outside = tree.map(label).filter((l) => !workerTree.has(l));
    check(`every crate ${crate} pulls into the Wasm (${tree.length}) is also pulled in by worker alone`, outside.length === 0, outside);
  }
}
process.exit(ng ? 1 : 0);
