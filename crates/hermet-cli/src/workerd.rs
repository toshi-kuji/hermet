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
//!   then unpacked with the system's `tar`. The request carries nothing about the site or the user.
//!
//! The SHA-256 values were taken from the registry's files. The Linux x86-64 executable is the one the
//! stand-ins were run on; the other four packages are pinned by hash and were not run.

use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

/// The workerd version shipped with Wrangler 4.177.0.
pub(crate) const VERSION: &str = "1.20261217.1";

/// What `workerd --version` prints for [`VERSION`]
const VERSION_LINE: &str = "workerd 2026-12-17";

/// The environment variable that names an executable to use instead of the pinned download
pub(crate) const BIN_ENV: &str = "HERMET_WORKERD_BIN";

/// (OS, CPU) as `std::env::consts` names them, the package's platform name, and the SHA-256 of its `.tgz`
const PACKAGES: [(&str, &str, &str, &str); 5] = [
    ("linux", "x86_64", "linux-64", "dc141e1b0548178d7e4fdd01839d7b5114650033dc60646cabb14593b644521f"),
    ("linux", "aarch64", "linux-arm64", "ff03718c3249ec41f46d8d1fc094100f101f51b638c98bbd4a2ec02609140a1d"),
    ("macos", "x86_64", "darwin-64", "7332e1a56fd048b8a4aa9d635faec39d494c43d9831ea5526ef9af2ca5634ebc"),
    ("macos", "aarch64", "darwin-arm64", "6335e4e7591af23f61876d2a525cfca7025215d01117fe1a85267e63b04988e2"),
    ("windows", "x86_64", "windows-64", "7c6d6e2942914d72ce08f5806ad39848c878666a76f67d0ba9ff5581b5045fbf"),
];

/// The package for an OS and CPU: (platform name, SHA-256 of the `.tgz`)
pub(crate) fn package(os: &str, arch: &str) -> Option<(&'static str, &'static str)> {
    PACKAGES.iter().find(|(o, a, _, _)| *o == os && *a == arch).map(|(_, _, name, sha)| (*name, *sha))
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
    let out = hermet_build::credentials::command(bin).arg("--version").output().map_err(|e| format!("cannot run {} ({e})", bin.display()))?;
    if !out.status.success() {
        return Err(format!("{} --version failed ({})", bin.display(), out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The executable to run: the one `HERMET_WORKERD_BIN` names, else the pinned one from the cache (downloaded on first use).
pub(crate) fn binary() -> Result<PathBuf, String> {
    if let Some(given) = std::env::var_os(BIN_ENV).filter(|v| !v.is_empty()) {
        let bin = PathBuf::from(given);
        if !bin.is_file() {
            return Err(format!("{BIN_ENV} names {}, which is not a file", bin.display()));
        }
        let version = version_of(&bin)?;
        if version != VERSION_LINE {
            println!("workerd: {} says \"{version}\"; hermet dev was checked with \"{VERSION_LINE}\" ({VERSION}). Using it as {BIN_ENV} asks", bin.display());
        }
        return Ok(bin);
    }
    let (platform, sha256) = package(std::env::consts::OS, std::env::consts::ARCH).ok_or_else(|| {
        format!("there is no workerd package for this machine ({} {}). Set {BIN_ENV} to a workerd executable of version {VERSION}", std::env::consts::OS, std::env::consts::ARCH)
    })?;
    let root = cache_root(|name| std::env::var(name).ok(), cfg!(windows)).ok_or_else(|| format!("no cache folder (HOME is not set). Set XDG_CACHE_HOME, or {BIN_ENV} to a workerd executable"))?;
    let folder = root.join("hermet").join("workerd").join(VERSION);
    let bin = folder.join(file_name());
    if bin.is_file() {
        return Ok(bin);
    }
    download(&package_url(platform), sha256, &folder, &bin)?;
    Ok(bin)
}

// The largest pinned archive is about 49 MiB. Limit the stream even without Content-Length.
const MAX_PACKAGE_BYTES: u64 = 64 * 1024 * 1024;

fn read_package(input: impl std::io::Read, limit: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    input.take(limit + 1).read_to_end(&mut bytes).map_err(|e| format!("cannot read the workerd package ({e})"))?;
    if bytes.len() as u64 > limit {
        return Err(format!("the workerd package exceeds {limit} bytes"));
    }
    Ok(bytes)
}

/// Downloads the package at `url`, checks its SHA-256, unpacks the executable and moves it to `bin`.
fn download(url: &str, sha256: &str, folder: &Path, bin: &Path) -> Result<(), String> {
    println!("workerd {VERSION}: not in {} yet. Downloading {url} (once; about 45 MB)", folder.display());
    let mut builder = reqwest::blocking::Client::builder().timeout(Duration::from_secs(900)).user_agent("hermet-cli");
    if url.starts_with("http://127.0.0.1:") {
        // A test's local server is never reached through the proxy
        builder = builder.no_proxy();
    }
    let client = builder.build().map_err(|e| format!("failed to set up the HTTP client: {e}"))?;
    let hint = format!("To use a workerd already on this machine, set {BIN_ENV} to it");
    let response = client.get(url).send().map_err(|e| format!("downloading workerd failed ({}). {hint}", crate::api::chain(&e)))?;
    if !response.status().is_success() {
        return Err(format!("downloading workerd failed: {url} answered {}. {hint}", response.status().as_u16()));
    }
    let bytes = read_package(response, MAX_PACKAGE_BYTES).map_err(|e| format!("downloading workerd failed ({e}). {hint}"))?;
    let got = hermet_syntax::hex(&hermet_syntax::sha256(&bytes));
    if got != sha256 {
        return Err(format!("the downloaded workerd package is not the pinned one: its SHA-256 is {got}, expected {sha256}. Nothing was unpacked"));
    }
    // Unpack beside the final place, then move the executable in (a run that stops halfway leaves no half-written executable there)
    let work = folder.with_file_name(format!("{VERSION}.tmp-{}", std::process::id()));
    let result = unpack(&bytes, &work, bin);
    let _ = fs::remove_dir_all(&work);
    result?;
    println!("workerd {VERSION}: SHA-256 checked, kept at {}", bin.display());
    Ok(())
}

fn unpack(tgz: &[u8], work: &Path, bin: &Path) -> Result<(), String> {
    let io = |what: &str, e: std::io::Error| format!("{what} ({e})");
    fs::create_dir_all(work).map_err(|e| io(&format!("cannot create {}", work.display()), e))?;
    let archive = work.join("workerd.tgz");
    fs::write(&archive, tgz).map_err(|e| io(&format!("cannot write {}", archive.display()), e))?;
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
        return Err(format!("tar could not unpack {member} from the workerd package ({status})"));
    }
    let parent = bin.parent().ok_or("the cache path has no folder")?;
    fs::create_dir_all(parent).map_err(|e| io(&format!("cannot create {}", parent.display()), e))?;
    fs::rename(work.join(&member), bin).map_err(|e| io(&format!("cannot move workerd to {}", bin.display()), e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packages_by_platform() {
        assert_eq!(package("linux", "x86_64").map(|p| p.0), Some("linux-64"));
        assert_eq!(package("macos", "aarch64").map(|p| p.0), Some("darwin-arm64"));
        assert_eq!(package("windows", "x86_64").map(|p| p.0), Some("windows-64"));
        assert_eq!(package("windows", "aarch64"), None);
        assert_eq!(package("freebsd", "x86_64"), None);
        // Every hash is a SHA-256 in lowercase hex, and no two packages share one
        let mut seen = Vec::new();
        for (_, _, _, sha) in PACKAGES {
            assert!(sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)), "{sha}");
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
        assert_eq!(VERSION_LINE, format!("workerd {}-{}-{}", &date[..4], &date[4..6], &date[6..]));
    }

    /// A package whose SHA-256 is not the pinned one is refused before anything is unpacked or kept
    #[test]
    fn package_limit_reads_at_most_one_extra_byte() {
        assert_eq!(read_package(&b"abcd"[..], 4).unwrap(), b"abcd");
        let mut input = &b"abcdef"[..];
        assert!(read_package(&mut input, 4).unwrap_err().contains("exceeds"));
        assert_eq!(input, b"f");
    }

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
        let root = std::env::temp_dir().join(format!("hermet-workerd-test-{}-{port}", std::process::id()));
        let folder = root.join(VERSION);
        let bin = folder.join(file_name());
        let pinned = package("linux", "x86_64").unwrap().1;
        let why = download(&format!("http://127.0.0.1:{port}/workerd.tgz"), pinned, &folder, &bin).unwrap_err();
        server.join().unwrap();
        assert!(why.contains("not the pinned one") && why.contains(pinned) && why.contains("Nothing was unpacked"), "{why}");
        assert!(!root.exists(), "nothing is written for a refused package");
    }

    #[test]
    fn cache_folder() {
        let env = |pairs: &'static [(&'static str, &'static str)]| move |name: &str| pairs.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string());
        assert_eq!(cache_root(env(&[("XDG_CACHE_HOME", "/x"), ("HOME", "/h")]), false), Some(PathBuf::from("/x")));
        assert_eq!(cache_root(env(&[("XDG_CACHE_HOME", ""), ("HOME", "/h")]), false), Some(PathBuf::from("/h/.cache")));
        assert_eq!(cache_root(env(&[("LOCALAPPDATA", "C:\\l"), ("HOME", "/h")]), true), Some(PathBuf::from("C:\\l")));
        assert_eq!(cache_root(env(&[]), false), None);
    }
}
