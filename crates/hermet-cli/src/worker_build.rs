//! The worker-build Hermet is verified with, kept by hermet itself (2026-11-29).
//!
//! A site's build runs `worker-build`. The one Hermet needs is not a release yet: it is a commit of workers-rs
//! ([`hermet_build::WORKER_BUILD_REV`]), and the worker-build of crates.io with the same version number does not emit the
//! Shared Renderer entrypoint. So that nobody has to install it by hand, a command that builds (`hermet build`, `hermet dev`,
//! `hermet deploy`) installs it once, with cargo, under the cache folder
//! (`<cache>/hermet/worker-build/<commit>/bin/worker-build`), and uses it from there.
//!
//! Order, when the build command says plain `worker-build`: one on `PATH` that passes the checks (version and where it
//! was installed from) is used as before; otherwise hermet's own. A build command that names a path is left alone.

use std::path::{Path, PathBuf};

use hermet_build::{credentials, diag::Diagnostic, WORKER_BUILD_REV};

const REPOSITORY: &str = "https://github.com/cloudflare/workers-rs";

/// Where hermet keeps its own worker-build: the root cargo installs into, and the executable under it.
fn place() -> Result<(PathBuf, PathBuf), String> {
    let cache = crate::workerd::cache_folder()
        .ok_or("no cache folder (HOME is not set). Set XDG_CACHE_HOME")?;
    let root = cache
        .join("hermet")
        .join("worker-build")
        .join(WORKER_BUILD_REV);
    let bin = root.join("bin").join(if cfg!(windows) {
        "worker-build.exe"
    } else {
        "worker-build"
    });
    Ok((root, bin))
}

/// hermet's own worker-build. With `install`, it is installed first when it is not there yet (cargo builds it: a few
/// minutes, once); without, `None` when it is not there.
pub(crate) fn own(install: bool) -> Result<Option<PathBuf>, String> {
    let (root, bin) = place()?;
    if bin.is_file() {
        return Ok(Some(bin));
    }
    if !install {
        return Ok(None);
    }
    println!("worker-build: installing the one Hermet is verified with (workers-rs {}) to {}. This happens once and takes a few minutes", &WORKER_BUILD_REV[..7], root.display());
    // Without Cloudflare credentials in its environment, like every build step
    let status = credentials::command("cargo")
        .args([
            "install",
            "--git",
            REPOSITORY,
            "--rev",
            WORKER_BUILD_REV,
            "worker-build",
            "--locked",
            "--root",
        ])
        .arg(&root)
        .status()
        .map_err(|e| hermet_build::cargo_start_problem("install worker-build", &e))?;
    if !status.success() || !bin.is_file() {
        return Err(format!(
            "installing worker-build failed ({status}). By hand: {}",
            hermet_build::WORKER_BUILD_INSTALL
        ));
    }
    Ok(Some(bin))
}

/// The worker-build a build that says `program` runs, verified: (problems and warnings, the executable to run).
/// `install`: whether hermet's own may be installed now (a command that builds), or only looked for (`check --deploy`).
pub(crate) fn verified(
    program: &str,
    dir: &Path,
    install: bool,
) -> (Vec<Diagnostic>, Option<PathBuf>) {
    let found = hermet_build::verify_worker_build(program, dir);
    // A path in the build command is the site's own choice; and one on PATH that may be run is used
    let plain = Path::new(program).components().count() == 1;
    if !plain || found.bin.is_some() {
        return (found.problems, found.bin);
    }
    match own(install) {
        Ok(Some(bin)) => {
            let own = hermet_build::verify_worker_build(&bin.to_string_lossy(), dir);
            (own.problems, own.bin)
        }
        // Not installed yet and not to be installed by this command: said, not an error (the build installs it)
        Ok(None) => (
            vec![Diagnostic::new("tool.worker_build_pending", "worker-build", "the worker-build Hermet is verified with is not installed yet: hermet build, hermet dev and hermet deploy install it on first use".to_string()).warning()],
            None,
        ),
        Err(why) => (vec![Diagnostic::new("tool.worker_build_missing", "worker-build", why).fix(hermet_build::WORKER_BUILD_INSTALL)], None),
    }
}
