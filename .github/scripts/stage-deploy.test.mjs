// Exercises the same staging command as the deploy jobs, without a token or network.
//   node --test .github/scripts/stage-deploy.test.mjs
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, linkSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, rmdirSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterEach, beforeEach, test } from "node:test";

const SCRIPT = path.join(import.meta.dirname, "stage-deploy.mjs");
let root, site, download;

beforeEach(() => {
  root = mkdtempSync(path.join(tmpdir(), "stage-deploy-"));
  site = path.join(root, "site");
  mkdirSync(site);
  writeFileSync(path.join(site, "cloudflare.rs"), "checkout");
  download = path.join(root, "download");
  add("build/index.js");
  add("build/snippets/a/inline0.js");
  add(".hermet/build-record.json");
});
afterEach(() => rmSync(root, { recursive: true, force: true }));

function add(name) {
  const file = path.join(download, name);
  mkdirSync(path.dirname(file), { recursive: true });
  writeFileSync(file, name);
  return file;
}

const run = (args) => {
  const result = spawnSync(process.execPath, [SCRIPT, download, ...args], { cwd: site, encoding: "utf8" });
  assert.equal(readFileSync(path.join(site, "cloudflare.rs"), "utf8"), "checkout");
  return result;
};

function staged(...args) {
  const result = run(args);
  assert.equal(result.status, 0, result.stderr);
  for (const name of readdirSync(download, { recursive: true })) {
    if (statSync(path.join(download, name)).isFile()) {
      assert.deepEqual(readFileSync(path.join(site, name)), readFileSync(path.join(download, name)), name);
    }
  }
}

// `message`: why it is refused, so that a script that stops for another reason does not pass
function refused(message, ...args) {
  const result = run(args);
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, message);
  assert.equal(existsSync(path.join(site, "build")), false);
}

test("public files", () => {
  add(".hermet/public/_headers");
  add(".hermet/public/guide/index.html");
  staged();
});

test("a Worker without public files", () => {
  staged();
  assert.equal(existsSync(path.join(site, ".hermet/public")), false);
});

test("the law sample's fonts, only when asked for", () => {
  add("assets/fonts/serif.woff2");
  refused(/Unexpected deploy artifact entry/);
  const extra = add("assets/fonts/notes.txt");
  refused(/Unexpected deploy artifact entry: "assets\/fonts\/notes.txt"/, "--fonts");
  rmSync(extra);
  staged("--fonts");
});

for (const name of ["cloudflare.rs", ".hermet/config-runner/state", "src/lib.rs"]) {
  test(`a file that is not a build output: ${name}`, () => {
    const extra = add(name);
    refused(/Unexpected deploy artifact entry/);
    rmSync(extra);
    if (path.dirname(extra) !== download) rmdirSync(path.dirname(extra));
    staged();
  });
}

test("links and special files", () => {
  const file = path.join(download, "build/extra");
  symlinkSync(site, file);
  refused(/Unexpected deploy artifact entry: "build\/extra"/);
  rmSync(file);
  linkSync(path.join(download, "build/index.js"), file);
  refused(/Unexpected deploy artifact entry/);
  rmSync(file);
  execFileSync("mkfifo", [file]);
  refused(/Unexpected deploy artifact entry: "build\/extra"/);
});

test("missing inputs", () => {
  for (const name of ["build/index.js", ".hermet/build-record.json"]) {
    rmSync(path.join(download, name));
    refused(/Missing deploy artifact file/);
    add(name);
  }
});

test("a checkout that already has build state", () => {
  mkdirSync(path.join(site, ".hermet"));
  refused(/EEXIST/);
});
