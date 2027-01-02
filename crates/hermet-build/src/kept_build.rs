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

use hermet_syntax::sha256;

use crate::{hex, json::Json};

/// The folder worker-build writes, relative to the site's.
const BUILD: &str = "build";
/// Files beside the Wasm that worker-build takes away when it did not write them.
const SIDECARS: &str = "index_bg.wasm.";

/// What decides the files of worker-build, apart from what Cargo read and wrote ([`compiled`]), and what the kept files
/// were made from. Read while Cargo runs: with the tools named in the environment it takes a few tenths of a second.
pub(crate) struct Inputs {
    /// One line for each
    text: String,
    /// Metadata stamps of the tool binaries hashed into `text`
    stamps: Vec<FileStamp>,
    /// What the kept files were made from, if `made-from` exists. Verified against `files` only on a key match
    kept: Option<String>,
}

/// What Cargo compiled for the site, together with metadata stamps of every file hashed into `text`.
pub(crate) struct Compiled {
    text: String,
    stamps: Vec<FileStamp>,
}

/// Metadata identifying a file's contents without re-reading it: if any field changes (or the file cannot be stat'd),
/// it may have been modified while worker-build ran.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: std::time::SystemTime,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(unix)]
    ctime: i64,
    #[cfg(unix)]
    ctime_nsec: i64,
}

impl Stamp {
    fn from_metadata(meta: &fs::Metadata) -> Option<Self> {
        let modified = meta.modified().ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Some(Self {
                len: meta.len(),
                modified,
                dev: meta.dev(),
                ino: meta.ino(),
                ctime: meta.ctime(),
                ctime_nsec: meta.ctime_nsec(),
            })
        }
        #[cfg(not(unix))]
        {
            Some(Self {
                len: meta.len(),
                modified,
            })
        }
    }

    fn of(path: &Path) -> Option<Self> {
        Self::from_metadata(&fs::metadata(path).ok()?)
    }
}

struct FileStamp {
    path: PathBuf,
    stamp: Stamp,
}

impl FileStamp {
    fn unchanged(&self) -> bool {
        Stamp::of(&self.path).as_ref() == Some(&self.stamp)
    }
}

/// Reads `path` and returns its bytes together with a metadata stamp verified before and after reading.
fn read_stamped(path: &Path) -> Option<(Vec<u8>, FileStamp)> {
    let mut file = fs::File::open(path).ok()?;
    let before = Stamp::from_metadata(&file.metadata().ok()?)?;
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut file, &mut bytes).ok()?;
    let after = Stamp::of(path)?;
    if before != after {
        return None;
    }
    Some((
        bytes,
        FileStamp {
            path: path.to_path_buf(),
            stamp: after,
        },
    ))
}

/// Where the files of a build are kept: for development and for a deploy apart, so that one does not take the place of
/// the other.
fn folder(root: &Path, worker_build: &Command) -> PathBuf {
    let development = worker_build.get_args().any(|a| a == "--dev");
    let name = if development { "dev" } else { "release" };
    root.join(".hermet/worker-build").join(name)
}

impl Inputs {
    /// `None` when they cannot be told.
    pub(crate) fn of(root: &Path, worker_build: &Command) -> Option<Inputs> {
        let (text, stamps) = Inputs::text(root, worker_build)?;
        let kept = fs::read_to_string(folder(root, worker_build).join("made-from")).ok();
        Some(Inputs { text, stamps, kept })
    }

    fn text(root: &Path, worker_build: &Command) -> Option<(String, Vec<FileStamp>)> {
        #[cfg(test)]
        counters::inc_inputs_text(root);
        let mut stamps = Vec::new();
        // A script can start any other program, which this does not see
        let mut tool = |path: &Path| {
            let (bytes, stamp) = read_stamped(path).filter(|(b, _)| !b.starts_with(b"#!"))?;
            stamps.push(stamp);
            #[cfg(test)]
            counters::inc_file_hash(root);
            Some(hex(&sha256(&bytes)))
        };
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
        let _ = writeln!(text, "worker-build {}", tool(&program)?);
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
                let _ = writeln!(text, "{name:?} is {}", tool(&named)?);
            }
        }
        Some((text, stamps))
    }

    fn with(&self, compiled: &str) -> String {
        format!("{}{compiled}", self.text)
    }

    /// Puts the kept files into `build/` if they were made from `compiled` and the rest. `false`: worker-build is needed.
    pub(crate) fn put_back(
        &self,
        root: &Path,
        worker_build: &Command,
        compiled: &Compiled,
    ) -> bool {
        if self.kept.as_ref() != Some(&self.with(&compiled.text)) || is_locked(root) {
            return false;
        }
        let kept = folder(root, worker_build);
        let intact = fs::read_to_string(kept.join("files"))
            .ok()
            .is_some_and(|was| {
                #[cfg(test)]
                counters::inc_kept_hash(root);
                hashes(&kept.join(BUILD)).ok() == Some(was)
            });
        intact && put(&kept.join(BUILD), &root.join(BUILD)).is_ok()
    }

    /// Puts what worker-build wrote into the folder of [`fresh`] into `build/`, and keeps it. `false`: it is not in
    /// `build/`, and worker-build has to write there itself.
    ///
    /// Verifies recorded metadata stamps for all tracked inputs: a file saved while worker-build ran can have given it
    /// another input than the one this build began with. Then, and when it cannot be kept, the next build starts
    /// worker-build.
    pub(crate) fn take(&self, root: &Path, worker_build: &Command, compiled: &Compiled) -> bool {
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
        let same = self
            .stamps
            .iter()
            .chain(&compiled.stamps)
            .all(FileStamp::unchanged);
        let recorded = if same {
            hashes(&written)
                .and_then(|files| fs::write(new.join("files"), files))
                .and_then(|()| fs::write(new.join("made-from"), self.with(&compiled.text)))
        } else {
            Ok(())
        };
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
pub(crate) fn compiled(root: &Path, messages: &[u8]) -> Option<Compiled> {
    #[cfg(test)]
    counters::inc_compiled(root);
    let mut stamps = Vec::new();
    let mut file = |path: &Path| {
        let (bytes, stamp) = read_stamped(path)?;
        stamps.push(stamp);
        #[cfg(test)]
        counters::inc_file_hash(root);
        Some(hex(&sha256(&bytes)))
    };
    let site = fs::canonicalize(root.join("Cargo.toml")).ok()?;
    let mut wasm = Vec::new();
    let mut packages = Vec::new();
    for line in std::str::from_utf8(messages).ok()?.lines() {
        // A build script or a macro can print lines of its own; skip lines that cannot be compiler-artifact JSON
        let trimmed = line.trim_start();
        if !trimmed.starts_with('{') || !trimmed.contains("\"compiler-artifact\"") {
            continue;
        }
        let Some(message) = Json::parse(trimmed) else {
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
        let files = message.get("filenames")?.list();
        let has_wasm = files
            .iter()
            .filter_map(Json::str)
            .any(|f| f.ends_with(".wasm"));
        if has_wasm {
            #[cfg(test)]
            counters::inc_manifest_canonicalize(root);
            if fs::canonicalize(manifest).ok()? == site {
                wasm.extend(
                    files
                        .iter()
                        .filter_map(Json::str)
                        .filter(|f| f.ends_with(".wasm"))
                        .map(PathBuf::from),
                );
            }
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
    Some(Compiled { text, stamps })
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
                lines.push(format!("{} {rel:?}\n", hex(&sha256(&fs::read(&path)?))));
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

#[cfg(test)]
mod counters {
    use std::{
        collections::HashMap,
        path::{Path, PathBuf},
        sync::{Mutex, OnceLock},
    };

    #[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
    pub(super) struct Counts {
        pub(super) kept_hash_calls: usize,
        pub(super) inputs_text_calls: usize,
        pub(super) compiled_calls: usize,
        pub(super) manifest_canonicalize_calls: usize,
        pub(super) file_hash_calls: usize,
    }

    static BY_ROOT: OnceLock<Mutex<HashMap<PathBuf, Counts>>> = OnceLock::new();

    fn map() -> &'static Mutex<HashMap<PathBuf, Counts>> {
        BY_ROOT.get_or_init(|| Mutex::new(HashMap::new()))
    }

    pub(super) fn reset(root: &Path) {
        map()
            .lock()
            .unwrap()
            .insert(root.to_path_buf(), Counts::default());
    }

    pub(super) fn get(root: &Path) -> Counts {
        map().lock().unwrap().get(root).copied().unwrap_or_default()
    }

    pub(super) fn inc_kept_hash(root: &Path) {
        map()
            .lock()
            .unwrap()
            .entry(root.to_path_buf())
            .or_default()
            .kept_hash_calls += 1;
    }

    pub(super) fn inc_inputs_text(root: &Path) {
        map()
            .lock()
            .unwrap()
            .entry(root.to_path_buf())
            .or_default()
            .inputs_text_calls += 1;
    }

    pub(super) fn inc_compiled(root: &Path) {
        map()
            .lock()
            .unwrap()
            .entry(root.to_path_buf())
            .or_default()
            .compiled_calls += 1;
    }

    pub(super) fn inc_manifest_canonicalize(root: &Path) {
        map()
            .lock()
            .unwrap()
            .entry(root.to_path_buf())
            .or_default()
            .manifest_canonicalize_calls += 1;
    }

    pub(super) fn inc_file_hash(root: &Path) {
        map()
            .lock()
            .unwrap()
            .entry(root.to_path_buf())
            .or_default()
            .file_hash_calls += 1;
    }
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
    for file in ["site.wasm", "Cargo.toml", "Cargo.lock"] { let _ = fs::rename(format!("saved/{file}"), file); }
    if let Ok(bytes) = fs::read("saved/opt") { let _ = fs::write("bin/opt", bytes); let _ = fs::remove_file("saved/opt"); }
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
    fn cache_miss_skips_kept_hashing_and_redundant_passes() {
        let site = Site::new("counters");
        let opt_tool = site.0.join("bin/opt");
        executable_file(&opt_tool, "opt-binary");

        // Emit 200 non-Wasm dependency compiler-artifact lines, 50 non-artifact JSON lines,
        // and non-JSON lines alongside the site's single .wasm artifact.
        let deps_dir = site.0.join("deps");
        fs::create_dir_all(&deps_dir).unwrap();
        let mut cargo_lines = String::from("plain stdout line from build script\n");
        for i in 0..200 {
            let dep_dir = deps_dir.join(format!("dep_{i}"));
            fs::create_dir_all(&dep_dir).unwrap();
            let manifest = dep_dir.join("Cargo.toml");
            fs::write(&manifest, format!("[package]\nname = \"dep_{i}\"\n")).unwrap();
            let _ = writeln!(
                cargo_lines,
                r#"{{"reason":"compiler-artifact","package_id":"dep_{i} 0.1.0","manifest_path":"{}","filenames":["{}/libdep_{i}.rlib"]}}"#,
                manifest.display(),
                dep_dir.display()
            );
        }
        for i in 0..50 {
            let _ = writeln!(
                cargo_lines,
                r#"{{"reason":"build-script-executed","package_id":"dep_{i} 0.1.0","linked_libs":[]}}"#
            );
        }
        let at = site.0.display();
        let _ = writeln!(
            cargo_lines,
            r#"{{"reason":"compiler-artifact","manifest_path":"{at}/Cargo.toml","filenames":["{at}/site.wasm"]}}"#
        );
        site.write("cargo_messages.jsonl", &cargo_lines);
        executable_file(
            &site.0.join("bin/cargo"),
            &format!("#!/bin/sh\ncat '{at}/cargo_messages.jsonl'\n"),
        );

        let env = [("WASM_OPT_BIN", "opt")];
        // Prime the cache so kept outputs exist on disk
        assert_eq!(site.build_with("--release", &env), (true, true));

        // Cache hit: kept outputs are hashed once to verify integrity before restoring
        counters::reset(&site.0);
        assert_eq!(site.build_with("--release", &env), (false, true));
        let hit = counters::get(&site.0);
        assert_eq!(hit.kept_hash_calls, 1);
        assert_eq!(hit.inputs_text_calls, 1);
        assert_eq!(hit.compiled_calls, 1);
        assert!(hit.manifest_canonicalize_calls <= 1);

        // Cache miss with kept outputs present: zero kept-output hashing, single Inputs::text
        // and compiled passes, single per-file hash pass, and at most one manifest canonicalize
        site.write("site.wasm", "changed");
        counters::reset(&site.0);
        assert_eq!(site.build_with("--release", &env), (true, true));
        let miss = counters::get(&site.0);
        assert_eq!(miss.kept_hash_calls, 0);
        assert_eq!(miss.inputs_text_calls, 1);
        assert_eq!(miss.compiled_calls, 1);
        assert!(miss.manifest_canonicalize_calls <= 1);
        // 5 tracked input files: worker-build, opt, site.wasm, Cargo.lock, Cargo.toml
        assert_eq!(miss.file_hash_calls, 5);
    }

    #[test]
    fn concurrent_edits_invalidate_metadata_stamp_and_prevent_caching() {
        let site = Site::new("concurrent-stamps");
        let opt_tool = site.0.join("bin/opt");
        executable_file(&opt_tool, "opt-v1");
        let env = [("WASM_OPT_BIN", "opt")];
        assert_eq!(site.build_with("--release", &env), (true, true));
        assert_eq!(site.build_with("--release", &env), (false, true));

        fs::create_dir_all(site.0.join("saved")).unwrap();
        for (target, staged) in [
            ("site.wasm", "saved/site.wasm"),
            ("Cargo.toml", "saved/Cargo.toml"),
            ("Cargo.lock", "saved/Cargo.lock"),
            ("bin/opt", "saved/opt"),
        ] {
            // Force a cache miss so worker-build runs and applies the concurrent edit
            site.write("site.wasm", &format!("before-{target}"));
            let before = fs::read(site.0.join(target)).unwrap();
            let mut mutated = before.clone();
            mutated.extend_from_slice(b"\nconcurrent-edit");
            fs::write(site.0.join(staged), &mutated).unwrap();
            if target == "bin/opt" {
                fs::set_permissions(
                    site.0.join(staged),
                    std::os::unix::fs::PermissionsExt::from_mode(0o755),
                )
                .unwrap();
            }

            // Build runs worker-build, detects stamp mismatch in Inputs::take, and skips caching
            assert_eq!(site.build_with("--release", &env), (true, true), "{target}");

            // Restore the pre-build contents: if the previous build had been cached, this would hit
            fs::write(site.0.join(target), &before).unwrap();
            if target == "bin/opt" {
                fs::set_permissions(
                    site.0.join(target),
                    std::os::unix::fs::PermissionsExt::from_mode(0o755),
                )
                .unwrap();
            }
            assert_eq!(site.build_with("--release", &env), (true, true), "{target}");
            assert_eq!(
                site.build_with("--release", &env),
                (false, true),
                "{target}"
            );
        }
    }
}
