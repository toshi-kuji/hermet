// Copies deploy inputs from a separate download into a fresh site checkout.
//   node stage-deploy.mjs <download> [--fonts]   --fonts: also stage the law sample's WOFF2 files
// Run from the site's folder. Needs only Node.js (22 or later).
import { lstatSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";
import { parseArgs } from "node:util";

const refuse = (message) => {
  console.error(message);
  process.exit(1);
};
const is = (kind, file) => statSync(file, { throwIfNoEntry: false })?.[kind]() ?? false;
const isLink = (file) => lstatSync(file, { throwIfNoEntry: false })?.isSymbolicLink() ?? false;

// `name` is relative to the download, with / between its parts
function allowed(name, isDir, fonts) {
  if (["build", ".hermet", ".hermet/public"].includes(name)) return isDir;
  if (name.startsWith("build/") || name.startsWith(".hermet/public/")) return true;
  if (fonts) {
    if (["static", "static/fonts"].includes(name)) return isDir;
    if (path.posix.dirname(name) === "static/fonts" && path.posix.extname(name) === ".woff2") return !isDir;
  }
  return name === ".hermet/build-record.json" && !isDir;
}

// The folder must not be there yet. The files get the checkout's permissions, not the download's
function copyTree(from, to) {
  mkdirSync(path.dirname(to), { recursive: true });
  mkdirSync(to);
  for (const name of readdirSync(from)) {
    const source = path.join(from, name);
    if (is("isDirectory", source)) copyTree(source, path.join(to, name));
    else writeFileSync(path.join(to, name), readFileSync(source), { flag: "wx" });
  }
}

function stage(download, fonts) {
  // Check the whole download before copying. Keep the checkout's configuration
  // and never import a config runner alongside the public files and record.
  const validate = (folder) => {
    for (const entry of readdirSync(path.join(download, folder))) {
      const name = path.posix.join(folder, entry);
      const info = lstatSync(path.join(download, name));
      const isDir = info.isDirectory();
      const regular = info.isFile() && info.nlink === 1;
      if (!(isDir || regular) || !allowed(name, isDir, fonts)) {
        refuse(`Unexpected deploy artifact entry: ${JSON.stringify(name)}`);
      }
      if (isDir) validate(name);
    }
  };
  if (isLink(download) || !is("isDirectory", download)) refuse("Expected a deploy artifact directory");
  validate("");
  for (const required of ["build/index.js", ".hermet/build-record.json"]) {
    if (!is("isFile", path.join(download, required))) refuse(`Missing deploy artifact file: ${required}`);
  }

  // The site may have no public files. The CLI checks the record against the
  // actual Worker, public files and checkout configuration before uploading.
  const trees = ["build"];
  if (is("isDirectory", path.join(download, ".hermet/public"))) trees.push(".hermet/public");
  if (fonts) {
    if (isLink("static") || !is("isDirectory", path.join(download, "static/fonts"))) {
      refuse("Expected a static/fonts directory for the law sample");
    }
    trees.push("static/fonts");
  }

  mkdirSync(".hermet");
  for (const tree of trees) copyTree(path.join(download, tree), tree);
  writeFileSync(".hermet/build-record.json", readFileSync(path.join(download, ".hermet/build-record.json")));
}

const { values, positionals } = parseArgs({ allowPositionals: true, options: { fonts: { type: "boolean", default: false } } });
if (positionals.length !== 1) refuse("usage: stage-deploy.mjs <download> [--fonts]");
// Without a slash at the end, which would make a link to a folder look like the folder
stage(path.resolve(positionals[0]), values.fonts);
