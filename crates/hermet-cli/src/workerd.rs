//! The `workerd` executable `hermet dev` runs (2026-11-29).
//!
//! `workerd` is Cloudflare's Workers runtime, one executable that needs neither Node.js nor Wrangler. `hermet dev` uses
//! exactly one version of it, the one its stand-ins (D1, KV) were checked against: the requests the runtime's bindings send
//! to them are not a published interface and may change with the runtime.
//!
//! - `HERMET_WORKERD_BIN` set: that executable is used as it is (offline machines, a CI cache, a copy already at hand).
//!   A version other than the pinned one is said, and used.
//! - Otherwise the pinned version is taken from the cache (`<cache>/hermet/workerd/<version>/workerd`), and on its first
//!   use downloaded: the package Cloudflare publishes for this OS and CPU on the npm registry (a `.tgz` holding the
//!   executable; nothing of npm or Node.js is run), checked against the SHA-256 written here before anything is unpacked,
//!   then unpacked with the system's `tar`. The executable itself is checked on each use. The request carries nothing about the site or the user.
//!
//! The SHA-256 values cover each registry archive and its executable. The Linux x86-64 executable is the one the
//! stand-ins were run on; the other four packages are pinned by hash and were not run.

use std::{
    fs,
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, Command},
    time::Duration,
};

/// The workerd version shipped with Wrangler 4.177.0.
pub(crate) const VERSION: &str = "1.20261217.1";

/// What `workerd --version` prints for [`VERSION`]
const VERSION_LINE: &str = "workerd 2026-12-17";

/// The environment variable that names an executable to use instead of the pinned download
pub(crate) const BIN_ENV: &str = "HERMET_WORKERD_BIN";

/// (OS, CPU) as `std::env::consts` names them, the package's platform name, and the SHA-256 of its `.tgz` and executable
const PACKAGES: [(&str, &str, &str, &str, &str); 5] = [
    (
        "linux",
        "x86_64",
        "linux-64",
        "dc141e1b0548178d7e4fdd01839d7b5114650033dc60646cabb14593b644521f",
        "2fd184b4c58d85c1379668be2e3bd8531ef4ea37a455cc1c56e293974618169e",
    ),
    (
        "linux",
        "aarch64",
        "linux-arm64",
        "ff03718c3249ec41f46d8d1fc094100f101f51b638c98bbd4a2ec02609140a1d",
        "a5147adf689685dc6ca12ad455610989727cf9d57841059e0de6ccd6aeb21cf6",
    ),
    (
        "macos",
        "x86_64",
        "darwin-64",
        "7332e1a56fd048b8a4aa9d635faec39d494c43d9831ea5526ef9af2ca5634ebc",
        "a5855ce4a4327a502585de92267c86744da5954c76cb128fd25f995e75e4923a",
    ),
    (
        "macos",
        "aarch64",
        "darwin-arm64",
        "6335e4e7591af23f61876d2a525cfca7025215d01117fe1a85267e63b04988e2",
        "351fb2286042ebdda9c69ea31d0257162acdc69f032c71602407f6205253b4e6",
    ),
    (
        "windows",
        "x86_64",
        "windows-64",
        "7c6d6e2942914d72ce08f5806ad39848c878666a76f67d0ba9ff5581b5045fbf",
        "1d35944ff4eea1432f0d733b854235ad3549bd32ab62647e0d060c543abe8623",
    ),
];

/// The package for an OS and CPU: (platform name, archive hash, executable hash)
pub(crate) fn package(os: &str, arch: &str) -> Option<(&'static str, &'static str, &'static str)> {
    PACKAGES
        .iter()
        .find(|(o, a, _, _, _)| *o == os && *a == arch)
        .map(|(_, _, name, sha, exe)| (*name, *sha, *exe))
}

/// Where the package is downloaded from
pub(crate) fn package_url(platform: &str) -> String {
    format!("https://registry.npmjs.org/@cloudflare/workerd-{platform}/-/workerd-{platform}-{VERSION}.tgz")
}

/// The cache folder of this machine (see `cache_root`), from the environment of this process.
pub(crate) fn cache_folder() -> Option<PathBuf> {
    cache_root(|name| std::env::var(name).ok(), cfg!(windows))
}

/// The cache folder for downloads: `XDG_CACHE_HOME`, else `LOCALAPPDATA` on Windows, else `~/.cache`.
fn cache_root(var: impl Fn(&str) -> Option<String>, windows: bool) -> Option<PathBuf> {
    let set = |name: &str| var(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = set("XDG_CACHE_HOME") {
        return Some(dir);
    }
    if windows {
        return set("LOCALAPPDATA");
    }
    set("HOME").map(|home| home.join(".cache"))
}

fn file_name() -> &'static str {
    if cfg!(windows) {
        "workerd.exe"
    } else {
        "workerd"
    }
}

/// What `workerd --version` says, trimmed
fn version_of(bin: &Path) -> Result<String, String> {
    let out = hermet_build::credentials::command(bin)
        .arg("--version")
        .output()
        .map_err(|e| format!("cannot run {} ({e})", bin.display()))?;
    if !out.status.success() {
        return Err(format!(
            "{} --version failed ({})",
            bin.display(),
            out.status
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The executable to run: the one `HERMET_WORKERD_BIN` names, else the pinned one from the cache (downloaded on first use).
pub(crate) fn binary() -> Result<PathBuf, String> {
    if let Some(given) = std::env::var_os(BIN_ENV).filter(|v| !v.is_empty()) {
        let bin = PathBuf::from(given);
        if !bin.is_file() {
            return Err(format!(
                "{BIN_ENV} names {}, which is not a file",
                bin.display()
            ));
        }
        let version = version_of(&bin)?;
        if version != VERSION_LINE {
            println!("workerd: {} says \"{version}\"; hermet dev was checked with \"{VERSION_LINE}\" ({VERSION}). Using it as {BIN_ENV} asks", bin.display());
        }
        return Ok(bin);
    }
    let (platform, sha256, pinned) = package(std::env::consts::OS, std::env::consts::ARCH).ok_or_else(|| {
        format!("there is no workerd package for this machine ({} {}). Set {BIN_ENV} to a workerd executable of version {VERSION}", std::env::consts::OS, std::env::consts::ARCH)
    })?;
    let root = cache_root(|name| std::env::var(name).ok(), cfg!(windows)).ok_or_else(|| format!("no cache folder (HOME is not set). Set XDG_CACHE_HOME, or {BIN_ENV} to a workerd executable"))?;
    let bin = executable(&root);
    if !bin.is_file() {
        let folder = bin.parent().ok_or("the cache path has no folder")?;
        download(&package_url(platform), sha256, folder, &bin)?;
    }
    verify_executable(&bin, pinned)?;
    Ok(bin)
}

/// The workerd of one build, for both places that start it: the check of the manifest, and `hermet dev`. It is looked
/// for and checked once ([`binary`], the SHA-256 included), and the second place is given the same answer.
#[derive(Clone, Default)]
pub(crate) struct Checked(std::sync::Arc<std::sync::OnceLock<Result<PathBuf, String>>>);

impl Checked {
    /// Begins the check now, beside what the caller does next: reading the executable takes a tenth of a second or more.
    /// Only for the pinned one that is in the cache: a download, and what is said of another one, wait for
    /// [`Checked::binary`], where the output belongs.
    pub(crate) fn begin() -> Checked {
        let this = Checked::default();
        let given = std::env::var_os(BIN_ENV).is_some_and(|v| !v.is_empty());
        let cached = cache_folder().is_some_and(|root| executable(&root).is_file());
        if !given && cached {
            let beside = this.clone();
            std::thread::spawn(move || beside.binary().is_ok());
        }
        this
    }

    /// The executable to run. Waits for a check that has begun.
    pub(crate) fn binary(&self) -> Result<PathBuf, String> {
        self.0.get_or_init(binary).clone()
    }
}

/// Where the pinned executable is, in the cache folder `root`.
fn executable(root: &Path) -> PathBuf {
    root.join("hermet")
        .join("workerd")
        .join(VERSION)
        .join(file_name())
}

/// Starts workerd with `listener` as the socket its configuration calls `name`. On Unix workerd is given the open socket, so
/// that no other process can take the port in between. Elsewhere it is closed just before workerd starts, and workerd opens
/// the address its configuration has.
pub(crate) fn spawn_with_socket(
    command: &mut Command,
    name: &str,
    listener: TcpListener,
) -> std::io::Result<Child> {
    #[cfg(unix)]
    {
        use std::os::unix::{io::AsRawFd, process::CommandExt};
        extern "C" {
            fn fcntl(fd: std::os::raw::c_int, cmd: std::os::raw::c_int, ...)
                -> std::os::raw::c_int;
        }
        // The same number on Linux and macOS
        const F_SETFD: std::os::raw::c_int = 2;
        let fd = listener.as_raw_fd();
        command.arg(format!("--socket-fd={name}={fd}"));
        // SAFETY: runs in the child between fork and exec; fcntl(F_SETFD, 0) only clears close-on-exec on the child's copy
        // of the socket, so that workerd has it
        unsafe {
            command.pre_exec(move || {
                if fcntl(fd, F_SETFD, 0) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = command.spawn();
        // The child has its own copy; this one is closed, so that the socket goes away with workerd
        drop(listener);
        child
    }
    #[cfg(not(unix))]
    {
        let _ = name;
        drop(listener);
        command.spawn()
    }
}

// Read the cached executable in chunks. Keep the explicit HERMET_WORKERD_BIN override independent.
fn verify_executable(path: &Path, expected: &str) -> Result<(), String> {
    use std::io::Read;
    let error = |e| format!("cannot check {} ({e})", path.display());
    let mut file = fs::File::open(path).map_err(error)?;
    let mut hash = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA256);
    let mut buf = [0; 32768];
    loop {
        let n = file.read(&mut buf).map_err(error)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    if hermet_syntax::hex(hash.finish().as_ref()) != expected {
        return Err(format!(
            "{} is not the pinned workerd executable. Remove it to download a fresh copy",
            path.display()
        ));
    }
    Ok(())
}

// The largest pinned archive is about 49 MiB. Limit the stream even without Content-Length.
const MAX_PACKAGE_BYTES: u64 = 64 * 1024 * 1024;

fn stream_package(
    mut input: impl std::io::Read,
    mut output: impl std::io::Write,
    limit: u64,
) -> Result<[u8; 32], String> {
    let mut hasher = hermet_syntax::Sha256::new();
    let mut buf = [0u8; 32 * 1024];
    let mut total = 0u64;
    loop {
        let remaining = limit - total;
        let max_read = remaining.saturating_add(1).min(buf.len() as u64) as usize;
        let n = match input.read(&mut buf[..max_read]) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("cannot read the workerd package ({e})")),
        };
        total += n as u64;
        if total > limit {
            return Err(format!("the workerd package exceeds {limit} bytes"));
        }
        hasher.update(&buf[..n]);
        output
            .write_all(&buf[..n])
            .map_err(|e| format!("cannot write the workerd package ({e})"))?;
    }
    output
        .flush()
        .map_err(|e| format!("cannot write the workerd package ({e})"))?;
    Ok(hasher.finalize())
}

/// Downloads the package at `url`, checks its SHA-256, unpacks the executable and moves it to `bin`.
fn download(url: &str, sha256: &str, folder: &Path, bin: &Path) -> Result<(), String> {
    println!(
        "workerd {VERSION}: not in {} yet. Downloading {url} (once; about 45 MB)",
        folder.display()
    );
    let mut builder = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(900))
        .user_agent("hermet-cli");
    if url.starts_with("http://127.0.0.1:") {
        // A test's local server is never reached through the proxy
        builder = builder.no_proxy();
    }
    let client = builder
        .build()
        .map_err(|e| format!("failed to set up the HTTP client: {e}"))?;
    let hint = format!("To use a workerd already on this machine, set {BIN_ENV} to it");
    let response = client.get(url).send().map_err(|e| {
        format!(
            "downloading workerd failed ({}). {hint}",
            crate::api::chain(&e)
        )
    })?;
    if !response.status().is_success() {
        return Err(format!(
            "downloading workerd failed: {url} answered {}. {hint}",
            response.status().as_u16()
        ));
    }
    // Stream into a temporary folder beside the final place, verify the SHA-256 before unpacking,
    // then move the executable in (a run that stops halfway leaves no half-written executable there)
    let work = folder.with_file_name(format!("{VERSION}.tmp-{}", std::process::id()));
    let parent_existed = work.parent().is_some_and(Path::exists);
    let result = (|| -> Result<(), String> {
        let io = |what: &str, e: std::io::Error| format!("{what} ({e})");
        fs::create_dir_all(&work)
            .map_err(|e| io(&format!("cannot create {}", work.display()), e))?;
        let archive = work.join("workerd.tgz");
        let mut file = fs::File::create(&archive)
            .map_err(|e| io(&format!("cannot write {}", archive.display()), e))?;
        let digest = stream_package(response, &mut file, MAX_PACKAGE_BYTES)
            .map_err(|e| format!("downloading workerd failed ({e}). {hint}"))?;
        drop(file);
        let got = hermet_syntax::hex(&digest);
        if got != sha256 {
            return Err(format!("the downloaded workerd package is not the pinned one: its SHA-256 is {got}, expected {sha256}. Nothing was unpacked"));
        }
        unpack(&work, bin)
    })();
    let _ = fs::remove_dir_all(&work);
    if result.is_err() && !parent_existed {
        if let Some(parent) = work.parent() {
            let _ = fs::remove_dir(parent);
        }
    }
    result?;
    println!(
        "workerd {VERSION}: SHA-256 checked, kept at {}",
        bin.display()
    );
    Ok(())
}

fn unpack(work: &Path, bin: &Path) -> Result<(), String> {
    let io = |what: &str, e: std::io::Error| format!("{what} ({e})");
    let member = format!("package/bin/{}", file_name());
    // Like every program the CLI starts: without the Cloudflare credentials of this process's environment.
    // tar runs in the folder and is given names without a folder: GNU tar (the one a Git Bash PATH finds first on
    // Windows) reads C:\… as a host named C, and stopped with "Cannot connect to D: resolve failed" (2026-11-29)
    let status = hermet_build::credentials::command("tar")
        .current_dir(work)
        .arg("-xzf")
        .arg("workerd.tgz")
        .arg(&member)
        .status()
        .map_err(|e| format!("cannot run tar to unpack workerd ({e}). Unpack {member} from the package yourself and set {BIN_ENV} to it"))?;
    if !status.success() {
        return Err(format!(
            "tar could not unpack {member} from the workerd package ({status})"
        ));
    }
    let parent = bin.parent().ok_or("the cache path has no folder")?;
    fs::create_dir_all(parent)
        .map_err(|e| io(&format!("cannot create {}", parent.display()), e))?;
    fs::rename(work.join(&member), bin)
        .map_err(|e| io(&format!("cannot move workerd to {}", bin.display()), e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packages_by_platform() {
        assert_eq!(package("linux", "x86_64").map(|p| p.0), Some("linux-64"));
        assert_eq!(
            package("macos", "aarch64").map(|p| p.0),
            Some("darwin-arm64")
        );
        assert_eq!(
            package("windows", "x86_64").map(|p| p.0),
            Some("windows-64")
        );
        assert_eq!(package("windows", "aarch64"), None);
        assert_eq!(package("freebsd", "x86_64"), None);
        // Every hash is a SHA-256 in lowercase hex, and no two packages share one
        let mut seen = Vec::new();
        for sha in PACKAGES
            .into_iter()
            .flat_map(|(_, _, _, archive, exe)| [archive, exe])
        {
            assert!(
                sha.len() == 64
                    && sha
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                "{sha}"
            );
            assert!(!seen.contains(&sha));
            seen.push(sha);
        }
    }

    #[test]
    fn url_names_the_pinned_version() {
        assert_eq!(package_url("linux-64"), "https://registry.npmjs.org/@cloudflare/workerd-linux-64/-/workerd-linux-64-1.20261217.1.tgz");
    }

    /// The version line follows from the version number (`1.YYYYMMDD.N`)
    #[test]
    fn version_line_matches_the_version() {
        let date = VERSION.split('.').nth(1).unwrap();
        assert_eq!(
            VERSION_LINE,
            format!("workerd {}-{}-{}", &date[..4], &date[4..6], &date[6..])
        );
    }

    #[test]
    fn cached_executable_must_match_the_pin() {
        let root =
            std::env::temp_dir().join(format!("hermet-workerd-test-{}", getrandom::u64().unwrap()));
        fs::create_dir(&root).unwrap();
        let path = root.join(file_name());
        let bytes = vec![7u8; 32769];
        let expected = hermet_syntax::hex(&hermet_syntax::sha256(&bytes));
        fs::write(&path, &bytes).unwrap();
        verify_executable(&path, &expected).unwrap();
        fs::write(&path, &bytes[..32768]).unwrap();
        assert!(verify_executable(&path, &expected)
            .unwrap_err()
            .contains("not the pinned"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn package_limit_reads_at_most_one_extra_byte() {
        let mut out = Vec::new();
        let digest = stream_package(&b"abcd"[..], &mut out, 4).unwrap();
        assert_eq!(out, b"abcd");
        assert_eq!(digest, hermet_syntax::sha256(b"abcd"));

        let mut input = &b"abcdef"[..];
        let mut out = Vec::new();
        assert!(stream_package(&mut input, &mut out, 4)
            .unwrap_err()
            .contains("exceeds"));
        assert_eq!(input, b"f");
    }

    #[test]
    fn streamed_package_hash_matches_verify_executable() {
        let root = std::env::temp_dir().join(format!(
            "hermet-workerd-stream-{}",
            getrandom::u64().unwrap()
        ));
        fs::create_dir(&root).unwrap();
        let path = root.join(file_name());
        let bytes: Vec<u8> = (0..(70 * 1024usize)).map(|i| (i % 251) as u8).collect();
        let mut file = fs::File::create(&path).unwrap();
        let digest = stream_package(&bytes[..], &mut file, MAX_PACKAGE_BYTES).unwrap();
        drop(file);
        verify_executable(&path, &hermet_syntax::hex(&digest)).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    /// A package whose SHA-256 is not the pinned one is refused before anything is unpacked or kept
    #[test]
    fn a_package_with_another_hash_is_refused() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 12\r\nconnection: close\r\n\r\nnot a tgz...").unwrap();
        });
        let root =
            std::env::temp_dir().join(format!("hermet-workerd-test-{}-{port}", std::process::id()));
        let folder = root.join(VERSION);
        let bin = folder.join(file_name());
        let pinned = package("linux", "x86_64").unwrap().1;
        let why = download(
            &format!("http://127.0.0.1:{port}/workerd.tgz"),
            pinned,
            &folder,
            &bin,
        )
        .unwrap_err();
        server.join().unwrap();
        assert!(
            why.contains("not the pinned one")
                && why.contains(pinned)
                && why.contains("Nothing was unpacked"),
            "{why}"
        );
        assert!(!root.exists(), "nothing is written for a refused package");
    }

    #[test]
    fn cache_folder() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| v.to_string())
            }
        };
        assert_eq!(
            cache_root(env(&[("XDG_CACHE_HOME", "/x"), ("HOME", "/h")]), false),
            Some(PathBuf::from("/x"))
        );
        assert_eq!(
            cache_root(env(&[("XDG_CACHE_HOME", ""), ("HOME", "/h")]), false),
            Some(PathBuf::from("/h/.cache"))
        );
        assert_eq!(
            cache_root(env(&[("LOCALAPPDATA", "C:\\l"), ("HOME", "/h")]), true),
            Some(PathBuf::from("C:\\l"))
        );
        assert_eq!(cache_root(env(&[]), false), None);
    }
}
