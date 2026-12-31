//! Unix only (kills just the parent with SIGKILL and checks the lock held by the surviving child).
#![cfg(unix)]
//! When only the static generation process is killed and a build child process survives and keeps writing, the next run
//! does not restore the previous pages until that child exits (2026-11-23. lw2 item 6, added in review).
//!
//! 1. Run static generation in a process of its own (this test binary, started again to run [`generation_in_its_own_process`])
//!    on a site whose build waits for the test's signal (go), and SIGKILL only that process mid-build
//! 2. Run the next run (the generation function): while the child is alive, it waits for the lock and does not restore the previous pages
//! 3. Give the signal: the surviving child writes stale HTML and _headers and exits. Then the next run restores and fails.
//!    The previous HTML, _headers, and record (prerender-manifest) end up byte-for-byte identical to before the test

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};

use hermet_build::prerender::{generate_resolved, Failure, Options, Outcome};
use hermet_build::target::Resolved;

/// The variable that makes [`generation_in_its_own_process`] generate the site in that folder (otherwise it does nothing).
const SITE_VAR: &str = "HERMET_KILLED_TEST_SITE";

/// The resolved configuration of the test site (mode default, static generation).
fn resolved() -> Resolved {
    let text = r#"{"mode":"default","wrangler":{"name":"x","main":"build/index.js","compatibility_date":"2026-11-13","build":{"command":"hermet-prerender"}},"assets":{}}"#;
    Resolved::from_config_json(text, true).unwrap()
}

fn generate(site: &Path, opts: &Options) -> Result<Outcome, Vec<Failure>> {
    generate_resolved(site, opts, None, &resolved())
}

/// Static generation of the site in [`SITE_VAR`], as a process the test can kill. Does nothing when the variable is not set
/// (when the test binary runs its tests).
#[test]
fn generation_in_its_own_process() {
    let Ok(site) = std::env::var(SITE_VAR) else {
        return;
    };
    let quiet = |_: &str| {};
    let _ = generate(Path::new(&site), &Options { progress: &quiet });
}

type State = (Vec<(String, Vec<u8>)>, Option<Vec<u8>>);

/// Every file in .hermet/public (relative path -> bytes), plus the previous record
fn state(root: &Path) -> State {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let mut entries: Vec<_> = fs::read_dir(dir).unwrap().flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            if p.is_dir() {
                walk(base, &p, out);
            } else {
                out.push((
                    p.strip_prefix(base).unwrap().to_string_lossy().into_owned(),
                    fs::read(&p).unwrap(),
                ));
            }
        }
    }
    let public = root.join(".hermet/public");
    let mut files = Vec::new();
    if public.is_dir() {
        walk(&public, &public, &mut files);
    }
    (
        files,
        fs::read(root.join(".hermet/prerender-manifest")).ok(),
    )
}

fn write(p: &Path, text: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !ok() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// What the previous static generation left behind (one HTML file and its rule, JS and rule written by hermet-build, the record). The build waits for
/// the signal on the first run only, then writes stale HTML and _headers and fails. From the second run on, it fails immediately
fn site() -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("hermet-killed-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    // Wait for the signal for at most 60 seconds (so the child does not linger if the test fails midway)
    let build = "if [ ! -f first ]; then touch first started; i=0; while [ ! -f go ] && [ $i -lt 1200 ]; do sleep 0.05; i=$((i+1)); done; mkdir -p .hermet/public/guide/a; echo late > .hermet/public/guide/a/index.html; echo late > .hermet/public/_headers; touch wrote; fi; exit 3";
    write(&d.join("Cargo.toml"), &format!("[package]\nname = \"x\"\nversion = \"0.0.0\"\n[package.metadata.hermet.prerender]\nnative = \"x\"\nbuild = [\"sh\", \"-c\", {build:?}]\n"));
    write(&d.join("cloudflare.rs"), "");
    let public = d.join(".hermet/public");
    write(&public.join("assets/x.1f2e.js"), "x");
    write(
        &public.join("guide/a/index.html"),
        "<!doctype html><title>a</title><p>previous page</p>",
    );
    write(&public.join("_headers"), "/assets/*\n  Cache-Control: public, max-age=31536000, immutable\n/guide/a/\n  Content-Security-Policy: default-src 'none'\n");
    write(
        &d.join(".hermet/prerender-manifest"),
        "file\tguide/a/index.html\nrule\t/guide/a/\n",
    );
    d
}

/// On leaving the test (including on failure), write the signal so the surviving child exits
struct Go(PathBuf);

impl Drop for Go {
    fn drop(&mut self) {
        let _ = fs::write(self.0.join("go"), "");
    }
}

#[test]
fn a_surviving_build_keeps_the_lock_after_the_parent_is_killed() {
    let site = site();
    let _go = Go(site.clone());
    let before = state(&site);

    // 1. Generation in a process of its own. While the build waits for the signal, SIGKILL only that process (Child::kill sends SIGKILL)
    // Discard its output (so the surviving child does not keep holding the test's output pipes)
    let mut parent = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "generation_in_its_own_process",
            "--test-threads",
            "1",
        ])
        .env(SITE_VAR, &site)
        .current_dir(&site)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_for("the first build to start", || site.join("started").exists());
    parent.kill().unwrap();
    parent.wait().unwrap();
    assert!(
        site.join(".hermet/previous").is_dir(),
        "the first run's copy is still there (the parent stopped before restoring)"
    );

    // 2. The next run: the surviving child holds the lock, so it waits. It does not restore the previous pages yet
    let lines = Mutex::new(Vec::new());
    let done = AtomicBool::new(false);
    std::thread::scope(|s| {
        let second = s.spawn(|| {
            let note = |l: &str| lines.lock().unwrap().push(l.to_string());
            let result = generate(&site, &Options { progress: &note });
            done.store(true, Ordering::SeqCst);
            result
        });
        wait_for("the next run to wait for the lock", || {
            lines
                .lock()
                .unwrap()
                .iter()
                .any(|l| l.contains("Waiting for it to finish"))
        });
        std::thread::sleep(Duration::from_millis(1500));
        assert!(
            !done.load(Ordering::SeqCst),
            "the next run does not finish while the child is alive"
        );
        assert!(
            site.join(".hermet/previous").is_dir()
                && !site.join(".hermet/public/guide/a/index.html").exists(),
            "restoring does not start while the child is alive"
        );

        // 3. The signal: the surviving child writes stale HTML and _headers and exits. Then the next run restores
        fs::write(site.join("go"), "").unwrap();
        let result = second.join().unwrap();
        assert!(result.is_err(), "the next run's build fails");
    });
    assert!(
        site.join("wrote").exists(),
        "the surviving child wrote before exiting"
    );
    assert!(
        state(&site) == before,
        "the previous HTML, _headers, and record are byte-for-byte identical to before the test"
    );
    assert!(!site.join(".hermet/previous").exists());
    assert!(
        lines
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("was interrupted")),
        "restored from the first run's copy: {:?}",
        lines.lock().unwrap()
    );
    let _ = fs::remove_dir_all(&site);
}
