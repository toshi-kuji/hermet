//! What worker-build wrote, kept for the next build (Issue #762).
//!
//! worker-build runs wasm-bindgen and wasm-opt each time, also when Cargo found nothing to compile: a change of Markdown
//! alone, or of the Rust of a page that is generated at build time, gives the same Wasm as before. When everything
//! worker-build makes its files from is the same as for the kept ones, those are put into `build/` again and worker-build
//! is not started.
//!
//! What they are made from ([`Inputs`]), each compared by its contents:
//! - the Wasm that Cargo compiled. What wasm-bindgen takes from the code is in it,
//!   except for the `package.json` of a crate that imports npm packages, which is compared too
//! - worker-build itself (the version of wasm-opt is fixed in it) and its arguments
//! - `Cargo.lock` (the version of wasm-bindgen is the one in it), and the `Cargo.toml` of the site and of the folders above
//!   it, up to the one with the lock file (the name of the package, the settings of the two tools)
//! - the environment variables the tools read, and a tool that one of them names in place of worker-build's own
//!
//! Anything that cannot be told (a file that cannot be read, a tool that is a script and can start anything) means that
//! worker-build is started as always. So does a kept file that is not as it was written.

use std::{
    collections::BTreeMap,
    ffi::OsString,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use hermet_syntax::{sha256, sha256_reader, Sha256};

use crate::{hex, json::Json};

/// The folder worker-build writes, relative to the site's.
const BUILD: &str = "build";
/// Files beside the Wasm that worker-build takes away when it did not write them.
const SIDECARS: &str = "index_bg.wasm.";

/// What decides the files of worker-build, apart from what Cargo read and wrote ([`compiled`]), and whether the kept ones are as they were written.
/// Read while Cargo runs: with the
/// tools named in the environment it takes a few tenths of a second.
pub(crate) struct Inputs {
    /// One line for each
    text: String,
    /// What the kept files were made from. `None`: there are none, or not as they were written
    kept: Option<String>,
}

/// Where the files of a build are kept: for development and for a deploy apart, so that one does not take the place of
/// the other.
fn folder(root: &Path, worker_build: &Command) -> PathBuf {
    let development = worker_build.get_args().any(|a| a == "--dev");
    let name = if development { "dev" } else { "release" };
    root.join(".hermet/worker-build").join(name)
}

/// Hashes an executable tool in 32 KiB chunks, returning `None` if the file cannot be read
/// or begins with `#!` (a script can start any other program, which this does not see).
fn hash_tool(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut file = fs::File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 32 * 1024];
    let mut prefix = [0u8; 2];
    let mut prefix_len = 0usize;
    loop {
        match file.read(&mut buf) {
            Ok(0) => return Some(hex(&hasher.finalize())),
            Ok(n) => {
                if prefix_len < 2 {
                    let take = n.min(2 - prefix_len);
                    prefix[prefix_len..prefix_len + take].copy_from_slice(&buf[..take]);
                    prefix_len += take;
                    if prefix_len == 2 && &prefix == b"#!" {
                        return None;
                    }
                }
                hasher.update(&buf[..n]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
}

impl Inputs {
    /// `None` when they cannot be told.
    pub(crate) fn of(root: &Path, worker_build: &Command) -> Option<Inputs> {
        let text = Inputs::text(root, worker_build)?;
        let kept = folder(root, worker_build);
        let read = |name: &str| fs::read_to_string(kept.join(name)).ok();
        let intact = read("files").is_some_and(|was| hashes(&kept.join(BUILD)).ok() == Some(was));
        let kept = read("made-from").filter(|_| intact);
        Some(Inputs { text, kept })
    }

    fn text(root: &Path, worker_build: &Command) -> Option<String> {
        let mut text = format!("hermet {}\n", env!("CARGO_PKG_VERSION"));
        for arg in worker_build.get_args() {
            let _ = writeln!(text, "argument {arg:?}");
        }
        let mut env: BTreeMap<OsString, OsString> = std::env::vars_os().collect();
        for (name, value) in worker_build.get_envs() {
            match value {
                Some(value) => env.insert(name.to_owned(), value.to_owned()),
                None => env.remove(name),
            };
        }
        let site = crate::cargo_folder(root);
        let path = env.get(path_name(&env));
        let program = executable(&site, worker_build.get_program(), path)?;
        let _ = writeln!(text, "worker-build {}", hash_tool(&program)?);
        for (name, value) in &env {
            let upper = name.to_string_lossy().to_uppercase();
            let read = ["WASM", "BINARYEN", "COREDUMP", "RUN_TO_COMPLETION"];
            if !read.iter().any(|start| upper.starts_with(start)) {
                continue;
            }
            let value_hash = hex(&sha256(value.as_encoded_bytes()));
            let _ = writeln!(text, "{name:?} {value_hash}");
            if upper.ends_with("_BIN") {
                let named = executable(&site, value, path)?;
                let _ = writeln!(text, "{name:?} is {}", hash_tool(&named)?);
            }
        }
        Some(text)
    }

    fn with(&self, compiled: &str) -> String {
        format!("{}{compiled}", self.text)
    }

    /// Puts the kept files into `build/` if they were made from `compiled` and the rest. `false`: worker-build is needed.
    pub(crate) fn put_back(&self, root: &Path, worker_build: &Command, compiled: &str) -> bool {
        self.kept.as_ref() == Some(&self.with(compiled))
            && !is_locked(root)
            && put(&folder(root, worker_build).join(BUILD), &root.join(BUILD)).is_ok()
    }

    /// Puts what worker-build wrote into the folder of [`fresh`] into `build/`, and keeps it. `false`: it is not in
    /// `build/`, and worker-build has to write there itself.
    ///
    /// `messages` is what Cargo printed ([`compiled`]), to look at its files again: a file saved while worker-build ran can
    /// have given it another Wasm than the one this build began with. Then, and when it cannot be kept, the next build
    /// starts worker-build.
    pub(crate) fn take(
        &self,
        root: &Path,
        worker_build: &Command,
        compiled: &str,
        messages: &[u8],
    ) -> bool {
        let kept = folder(root, worker_build);
        let new = kept.with_extension("new");
        let written = new.join(BUILD);
        let whole = ["index.js", "index_bg.wasm"]
            .iter()
            .all(|name| written.join(name).is_file())
            && !written.join(".tmp").exists();
        if !whole || is_locked(root) || put(&written, &root.join(BUILD)).is_err() {
            let _ = fs::remove_dir_all(&new);
            return false;
        }
        let (recorded, same) = std::thread::scope(|threads| {
            let text = threads.spawn(|| Inputs::text(root, worker_build));
            let now = threads.spawn(|| self::compiled(root, messages));
            let recorded = hashes(&written)
                .and_then(|files| fs::write(new.join("files"), files))
                .and_then(|()| fs::write(new.join("made-from"), self.with(compiled)));
            let same = now.join().expect("reading does not panic").as_deref() == Some(compiled)
                && text.join().expect("reading does not panic").as_ref() == Some(&self.text);
            (recorded, same)
        });
        let keep = || -> std::io::Result<()> {
            if kept.exists() {
                fs::remove_dir_all(&kept)?;
            }
            // Under its name only when everything is in it
            fs::rename(&new, &kept)
        };
        if recorded.is_err() || !same || keep().is_err() {
            let _ = fs::remove_dir_all(&new);
        }
        true
    }
}

/// An empty folder for worker-build to write into, relative to the site's: everything in it afterwards is worker-build's.
/// In `build/` that cannot be told, as a site can have files of its own there. `None`: worker-build has to write into
/// `build/` itself, because the folder cannot be made, or because of the lock there.
pub(crate) fn fresh(root: &Path, worker_build: &Command) -> Option<PathBuf> {
    if is_locked(root) {
        return None;
    }
    let new = folder(root, worker_build).with_extension("new");
    if new.exists() {
        fs::remove_dir_all(&new).ok()?;
    }
    let dir = new.join(BUILD);
    fs::create_dir_all(&dir).ok()?;
    dir.strip_prefix(root).ok().map(Path::to_path_buf)
}

/// Whether the lock of a worker-build is in `build/`: one that was started without Hermet is running, or was stopped half
/// way. That is for worker-build to tell.
fn is_locked(root: &Path) -> bool {
    root.join(BUILD).join(".tmp").exists()
}

/// Puts the files and folders that worker-build wrote (`from`) into `build`, as worker-build does when it ends: each takes
/// the place of the one with its name, the files it wrote earlier beside the Wasm go, and everything else stays. A folder
/// with the name of such a file is an error: worker-build, which then runs in `build/`
/// itself, stops there and says so.
fn put(from: &Path, build: &Path) -> std::io::Result<()> {
    fs::create_dir_all(build)?;
    for entry in fs::read_dir(build)? {
        let name = entry?.file_name();
        if name.to_string_lossy().starts_with(SIDECARS) && !from.join(&name).exists() {
            fs::remove_file(build.join(&name))?;
        }
    }
    for entry in fs::read_dir(from)? {
        let old = build.join(entry?.file_name());
        if fs::symlink_metadata(&old).is_ok() {
            remove(&old)?;
        }
    }
    copy(from, build)
}

/// What a finished `cargo build --message-format=json-render-diagnostics` (`messages`) compiled, or found compiled, for the
/// package in `root`, one line for each: the Wasm, the `package.json` beside a crate's `Cargo.toml` (wasm-bindgen reads the
/// npm packages of a crate from it, and only its path is in the Wasm), the `Cargo.toml` files and `Cargo.lock`.
pub(crate) fn compiled(root: &Path, messages: &[u8]) -> Option<String> {
    let file = |path: &Path| {
        fs::File::open(path)
            .and_then(sha256_reader)
            .ok()
            .map(|digest| hex(&digest))
    };
    let site = fs::canonicalize(root.join("Cargo.toml")).ok()?;
    let mut wasm = Vec::new();
    let mut packages = Vec::new();
    for line in std::str::from_utf8(messages).ok()?.lines() {
        // A build script or a macro can print lines of its own
        let Some(message) = Json::parse(line) else {
            continue;
        };
        if message.get("reason").and_then(Json::str) != Some("compiler-artifact") {
            continue;
        }
        let manifest = Path::new(message.get("manifest_path")?.str()?);
        let package = manifest.with_file_name("package.json");
        if package.exists() {
            packages.push(format!("{package:?} {}\n", file(&package)?));
        }
        if fs::canonicalize(manifest).ok()? == site {
            let files = message.get("filenames")?.list().iter();
            wasm.extend(
                files
                    .filter_map(Json::str)
                    .filter(|f| f.ends_with(".wasm"))
                    .map(PathBuf::from),
            );
        }
    }
    let [wasm] = wasm.as_slice() else {
        return None;
    };
    packages.sort();
    packages.dedup();
    let mut text = format!("Wasm {}\n{}", file(wasm)?, packages.concat());
    let folder = crate::cargo_folder(root);
    let locked = folder
        .ancestors()
        .find(|d| d.join("Cargo.lock").is_file())?;
    let _ = writeln!(text, "Cargo.lock {}", file(&locked.join("Cargo.lock"))?);
    for dir in folder.ancestors() {
        let manifest = dir.join("Cargo.toml");
        if manifest.is_file() {
            let _ = writeln!(text, "{manifest:?} {}", file(&manifest)?);
        }
        if dir == locked {
            break;
        }
    }
    Some(text)
}

/// The name `PATH` has in `env` (`Path` on Windows).
fn path_name(env: &BTreeMap<OsString, OsString>) -> &std::ffi::OsStr {
    env.keys()
        .find(|name| name.to_string_lossy().eq_ignore_ascii_case("PATH"))
        .map_or(std::ffi::OsStr::new("PATH"), |name| name)
}

/// The file a variable such as `WASM_OPT_BIN` names: a path from the site's folder, or a program on `PATH`.
fn executable(site: &Path, named: &std::ffi::OsStr, path: Option<&OsString>) -> Option<PathBuf> {
    let mut folders = vec![site.to_path_buf()];
    if Path::new(named).components().count() == 1 {
        folders = std::env::split_paths(path?).map(|d| site.join(d)).collect();
    }
    let exe = PathBuf::from(named).with_extension("exe");
    folders
        .iter()
        .flat_map(|d| [d.join(named), d.join(&exe)])
        .find(|file| {
            let Ok(found) = fs::metadata(file) else {
                return false;
            };
            #[cfg(unix)]
            if std::os::unix::fs::PermissionsExt::mode(&found.permissions()) & 0o111 == 0 {
                return false;
            }
            found.is_file()
        })
}

/// Every file under `dir`, one line each: its hash and its path.
fn hashes(dir: &Path) -> std::io::Result<String> {
    let mut lines = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder)? {
            let (path, kind) = entry.and_then(|e| Ok((e.path(), e.file_type()?)))?;
            if kind.is_dir() {
                folders.push(path);
            } else {
                let rel = path.strip_prefix(dir).unwrap_or(&path);
                let digest = sha256_reader(fs::File::open(&path)?)?;
                lines.push(format!("{} {rel:?}\n", hex(&digest)));
            }
        }
    }
    lines.sort();
    Ok(lines.concat())
}

fn remove(path: &Path) -> std::io::Result<()> {
    if fs::symlink_metadata(path)?.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// Copies everything in `from`. An error for a link.
fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let (path, name, kind) =
            entry.and_then(|e| Ok((e.path(), e.file_name(), e.file_type()?)))?;
        if kind.is_dir() {
            copy(&path, &to.join(name))?;
        } else if kind.is_file() {
            fs::copy(&path, to.join(name))?;
        } else {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::prerender::{run_worker_build, Options};

    /// A site, and stand-ins for the programs. `cargo` says it compiled `site.wasm`; `worker-build` counts its runs in
    /// `runs`, and writes a `build/` that has the Wasm and the value of a variable wasm-bindgen reads in it.
    struct Site(PathBuf);

    const WORKER_BUILD: &str = r#"use std::{env, fs};
fn main() {
    let runs = fs::read_to_string("runs").unwrap_or_default();
    fs::write("runs", runs + "x").unwrap();
    let args: Vec<String> = env::args().collect();
    let out = args.iter().position(|a| a == "--out-dir").map_or("build", |at| &args[at + 1]);
    fs::create_dir_all(format!("{out}/snippets/a")).unwrap();
    let value = env::var("WASM_BINDGEN_MULTI_VALUE").unwrap_or_default();
    fs::write(format!("{out}/index.js"), value + VERSION).unwrap();
    for file in ["site.wasm", "Cargo.toml"] { let _ = fs::rename(format!("saved/{file}"), file); }
    if fs::metadata("stops").is_ok() { std::process::exit(1); }
    for entry in fs::read_dir(out).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name().to_string_lossy().starts_with("index_bg.wasm.") {
            fs::remove_file(entry.path()).unwrap();
        }
    }
    fs::write(format!("{out}/snippets/a/inline.js"), "a").unwrap();
    fs::copy("site.wasm", format!("{out}/index_bg.wasm")).unwrap();
}
"#;

    fn executable_file(path: &Path, text: &str) {
        fs::write(path, text).unwrap();
        fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }

    impl Site {
        fn new(name: &str) -> Site {
            let dir =
                std::env::temp_dir().join(format!("hermet-kept-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("bin")).unwrap();
            let site = Site(dir);
            site.write("Cargo.toml", "[package]\nname = \"x\"\n");
            site.write("Cargo.lock", "version = 4\n");
            site.write("site.wasm", "one");
            let at = site.0.display();
            let message = format!(
                r#"{{"reason":"compiler-artifact","manifest_path":"{at}/Cargo.toml","filenames":["{at}/site.wasm"]}}"#
            );
            executable_file(
                &site.0.join("bin/rustc"),
                &format!("#!/bin/sh\necho {at}\n"),
            );
            executable_file(
                &site.0.join("bin/cargo"),
                &format!("#!/bin/sh\ntest ! -e broken && echo '{message}'\n"),
            );
            site.worker_build("1");
            site
        }

        fn write(&self, file: &str, text: &str) {
            fs::write(self.0.join(file), text).unwrap();
        }

        fn worker_build(&self, version: &str) {
            let source = WORKER_BUILD.replace("VERSION", &format!("{version:?}"));
            self.write("bin/worker-build.rs", &source);
            let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
            let compiled = Command::new(rustc)
                .args(["worker-build.rs", "-o", "worker-build"])
                .current_dir(self.0.join("bin"))
                .status();
            assert!(compiled.unwrap().success());
        }

        /// Builds the site. Whether worker-build was started, and whether the build ended well.
        fn build_with(&self, arg: &str, env: &[(&str, &str)]) -> (bool, bool) {
            let runs = || fs::read_to_string(self.0.join("runs")).unwrap_or_default();
            let before = runs();
            let mut c = Command::new(self.0.join("bin/worker-build"));
            let path = format!("{}:/usr/bin:/bin", self.0.join("bin").display());
            c.arg(arg).current_dir(&self.0).env("PATH", path);
            c.envs(env.iter().copied());
            let opts = Options { progress: &|_| {} };
            let status = run_worker_build(&self.0, c, None, "", &opts).unwrap();
            (runs() != before, status.success())
        }

        fn started(&self) -> bool {
            let (started, success) = self.build_with("--release", &[]);
            assert!(success);
            started
        }

        fn built(&self) -> String {
            hashes(&self.0.join(BUILD)).unwrap()
        }
    }

    impl Drop for Site {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn worker_build_is_started_when_something_it_reads_changed() {
        let site = Site::new("inputs");
        assert!(site.started());
        let first = site.built();
        assert!(!site.started());
        for (file, text) in [
            ("site.wasm", "two"),
            ("Cargo.lock", "version = 4\n\n"),
            ("package.json", "{}"),
            ("package.json", "{\"dependencies\":{}}"),
            ("Cargo.toml", "[package]\nname = \"y\"\n"),
        ] {
            site.write(file, text);
            assert!(site.started(), "{file}");
            assert!(!site.started(), "{file}");
        }
        assert_ne!(site.built(), first);
        // Another worker-build of the same path
        site.worker_build("2");
        assert!(site.started() && !site.started());
        // Development and release are kept apart
        assert_eq!(site.build_with("--dev", &[]), (true, true));
        assert_eq!(site.build_with("--dev", &[]), (false, true));
        assert!(!site.started());

        let multi = [("WASM_BINDGEN_MULTI_VALUE", "1")];
        assert_eq!(site.build_with("--release", &multi), (true, true));
        assert_eq!(site.build_with("--release", &multi), (false, true));
        assert!(site.started());
        // A variable none of the tools reads
        assert_eq!(
            site.build_with("--release", &[("EDITOR", "x")]),
            (false, true)
        );

        // A tool of the site's own: by its contents, from a path or from PATH. A script is not told from another
        let tool = site.0.join("bin/opt");
        executable_file(&tool, "a program");
        for named in [tool.to_str().unwrap(), "opt", "bin/opt"] {
            let own = [("WASM_OPT_BIN", named)];
            assert_eq!(site.build_with("--release", &own), (true, true), "{named}");
            assert_eq!(site.build_with("--release", &own), (false, true), "{named}");
            fs::write(&tool, format!("another program for {named}")).unwrap();
            assert_eq!(site.build_with("--release", &own), (true, true), "{named}");
        }
        for (named, text) in [("bin/opt", "#!/bin/sh\n"), ("not-there", "")] {
            fs::write(&tool, text).unwrap();
            let own = [("WASM_OPT_BIN", named)];
            assert_eq!(site.build_with("--release", &own), (true, true), "{named}");
            assert_eq!(site.build_with("--release", &own), (true, true), "{named}");
        }
    }

    #[test]
    fn kept_files_are_used_only_as_they_were_written() {
        let site = Site::new("intact");
        assert!(site.started());
        let (first, kept) = (site.built(), ".hermet/worker-build/release");
        // `build/` is made right again, and what others have there stays
        site.write("build/index.js", "broken");
        fs::remove_file(site.0.join("build/index_bg.wasm")).unwrap();
        site.write("build/index_bg.wasm.map", "of another build");
        site.write("build/notes.txt", "mine");
        assert!(!site.started());
        assert_eq!(
            fs::read_to_string(site.0.join("build/notes.txt")).unwrap(),
            "mine"
        );
        fs::remove_file(site.0.join("build/notes.txt")).unwrap();
        assert_eq!(site.built(), first);

        let changes: [&dyn Fn(&Path); 5] = [
            &|kept| fs::write(kept.join("build/index.js"), "changed").unwrap(),
            &|kept| fs::remove_file(kept.join("build/snippets/a/inline.js")).unwrap(),
            &|kept| fs::write(kept.join("build/more.js"), "").unwrap(),
            &|kept| fs::remove_file(kept.join("files")).unwrap(),
            &|kept| fs::remove_dir_all(kept).unwrap(),
        ];
        for (i, change) in changes.iter().enumerate() {
            change(&site.0.join(kept));
            assert!(site.started(), "{i}");
            assert_eq!(site.built(), first, "{i}");
            assert!(!site.started(), "{i}");
        }
        // A copy that was stopped half way is not taken, and is no obstacle
        fs::create_dir_all(site.0.join(".hermet/worker-build/release.new/build")).unwrap();
        site.write("site.wasm", "two");
        assert!(site.started() && !site.started());

        // The lock of a worker-build: for worker-build to wait for
        fs::create_dir_all(site.0.join("build/.tmp")).unwrap();
        assert!(site.started());
        fs::remove_dir_all(site.0.join("build/.tmp")).unwrap();

        // And again after it, from the kept files of the build before
        site.write("site.wasm", "one");
        assert!(site.started());
        site.write("site.wasm", "stopped");
        site.write("stops", "");
        assert_eq!(site.build_with("--release", &[]), (true, false));
        fs::remove_file(site.0.join("stops")).unwrap();
        site.write("site.wasm", "one");
        assert!(!site.started());

        // A file saved while worker-build runs: what it wrote is not what this build began with
        fs::create_dir_all(site.0.join("saved")).unwrap();
        for file in ["site.wasm", "Cargo.toml"] {
            let before = fs::read_to_string(site.0.join(file)).unwrap();
            site.write("site.wasm", &format!("before {file}"));
            let first = fs::read_to_string(site.0.join(file)).unwrap();
            site.write(&format!("saved/{file}"), &format!("{before}\n"));
            assert!(site.started(), "{file}");
            site.write(file, &first);
            assert!(site.started() && !site.started(), "{file}");
        }

        // A build that failed, in Cargo or in worker-build, is not kept
        site.write("site.wasm", "three");
        site.write("stops", "");
        assert_eq!(site.build_with("--release", &[]), (true, false));
        assert_eq!(site.build_with("--release", &[]), (true, false));
        fs::remove_file(site.0.join("stops")).unwrap();
        site.write("broken", "");
        assert_eq!(site.build_with("--release", &[]), (false, false));
        fs::remove_file(site.0.join("broken")).unwrap();
        assert!(site.started() && !site.started());
    }

    #[test]
    fn files_of_others_in_build_stay_as_they_are() {
        let site = Site::new("others");
        let read = |file: &str| fs::read_to_string(site.0.join(file)).unwrap();
        // Made just before the build, so its time says nothing about who wrote it
        fs::create_dir_all(site.0.join("build/user-files")).unwrap();
        site.write("build/user-files/note", "first");
        site.write("build/note", "first");
        assert!(site.started());
        assert!(!site
            .0
            .join(".hermet/worker-build/release/build/note")
            .exists());
        site.write("build/user-files/note", "second");
        site.write("build/user-files/another", "new");
        site.write("build/note", "second");
        // Once with the kept files, and once with worker-build
        for (wasm, started) in [("one", false), ("two", true)] {
            site.write("site.wasm", wasm);
            assert_eq!(site.started(), started);
            assert_eq!(read("build/index_bg.wasm"), wasm);
            assert_eq!(read("build/user-files/note"), "second");
            assert_eq!(read("build/user-files/another"), "new");
            assert_eq!(read("build/note"), "second");
        }

        // worker-build removes the files beside the Wasm that it did not write, and stops at a folder with such a name.
        // So does a build that begins with the kept files, and one that has none
        fs::create_dir_all(site.0.join("build/index_bg.wasm.notes")).unwrap();
        site.write("build/index_bg.wasm.notes/note", "mine");
        for wasm in ["two", "three"] {
            site.write("site.wasm", wasm);
            assert_eq!(site.build_with("--release", &[]), (true, false));
            assert_eq!(read("build/index_bg.wasm.notes/note"), "mine");
        }
        fs::remove_dir_all(site.0.join("build/index_bg.wasm.notes")).unwrap();
        assert!(site.started() && !site.started());
    }

    #[test]
    fn streaming_hashes_and_shebang_check_match_slice_sha256() {
        let dir = std::env::temp_dir().join(format!("hermet-kept-stream-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // Empty, 1-byte '#', and >32 KiB binary files all hash identically to sha256(&bytes)
        let large_bin: Vec<u8> = (0..(70 * 1024usize)).map(|i| (i % 251) as u8).collect();
        for (name, bytes) in [
            ("empty", b"".as_slice()),
            ("one-hash", b"#".as_slice()),
            ("large-bin", large_bin.as_slice()),
        ] {
            let path = dir.join(name);
            fs::write(&path, bytes).unwrap();
            assert_eq!(hash_tool(&path), Some(hex(&sha256(bytes))), "{name}");
        }

        // Exact 2-byte '#!' and >32 KiB '#!' scripts are both rejected
        let mut large_script = b"#!/bin/sh\n".to_vec();
        large_script.resize(70 * 1024, b'a');
        for (name, bytes) in [
            ("short-script", b"#!".as_slice()),
            ("large-script", large_script.as_slice()),
        ] {
            let path = dir.join(name);
            fs::write(&path, bytes).unwrap();
            assert_eq!(hash_tool(&path), None, "{name}");
        }

        // `hashes` produces the exact same sorted format as hashing each file's bytes
        let out_dir = dir.join("out");
        fs::create_dir_all(&out_dir).unwrap();
        fs::write(out_dir.join("large.wasm"), &large_bin).unwrap();
        fs::write(out_dir.join("small.js"), b"export default {};").unwrap();
        let expected = format!(
            "{} \"large.wasm\"\n{} \"small.js\"\n",
            hex(&sha256(&large_bin)),
            hex(&sha256(b"export default {};"))
        );
        let mut expected_lines: Vec<&str> = expected.lines().collect();
        expected_lines.sort();
        let expected_sorted = format!("{}\n", expected_lines.join("\n"));
        assert_eq!(hashes(&out_dir).unwrap(), expected_sorted);

        let _ = fs::remove_dir_all(&dir);
    }
}
