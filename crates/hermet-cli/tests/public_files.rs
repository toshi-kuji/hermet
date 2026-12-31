//! The public files are those of the Worker that was built (Issue #495), by building a real site.
//!
//! The public directory (`.hermet/public`) is one folder for every kind of build, and Cargo keeps the result of the build
//! script for each kind. A build of another kind in between (other features, another mode, another `HERMET_FONT_CSS`,
//! cargo started directly) leaves its own files there: `hermet build` writes its files again, so the Worker and the folder
//! always agree. With the same files as the last build, whatever its kind, nothing is compiled again. A file that is lost
//! in another way stops the build with its name, and the build after it writes it again.
//!
//! What Cargo runs again depends on the times and paths of files, so this runs on Linux (ci.yml), macOS and Windows
//! (cli-os.yml). It starts programs directly, without a shell. It needs worker-build and the wasm32-unknown-unknown target:
//! only run when HERMET_DEPLOY_MOCK_TEST=1 is set, as in tests/deploy_rust.rs.

use std::{fs, path::Path, process::Command};

const HERMET: &str = env!("CARGO_BIN_EXE_hermet");

/// What Cargo prints when it compiles the site.
const COMPILING: &str = "Compiling kinds v";

/// The files under `dir`, by their paths from `base`.
fn list_files(base: &Path, dir: &Path, out: &mut Vec<String>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            list_files(base, &path, out);
        } else {
            out.push(
                path.strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
}

#[test]
fn the_public_files_are_those_of_the_worker_after_builds_of_other_kinds() {
    if std::env::var("HERMET_DEPLOY_MOCK_TEST").as_deref() != Ok("1") {
        eprintln!(
            "skipped: set HERMET_DEPLOY_MOCK_TEST=1 (needs worker-build and the wasm32 target)"
        );
        return;
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let base = std::env::temp_dir().join(format!("hermet-public-files-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let out = Command::new(HERMET)
        .args(["new", "kinds", "--hermet-path"])
        .arg(&repo)
        .current_dir(&base)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let site = base.join("kinds");
    // The versions this repository is tested with, so nothing is resolved anew
    fs::copy(repo.join("Cargo.lock"), site.join("Cargo.lock")).unwrap();
    let change = |file: &str, from: &str, to: &str| {
        let text = fs::read_to_string(site.join(file)).unwrap();
        assert_eq!(text.matches(from).count(), 1, "{file}: {from}");
        fs::write(site.join(file), text.replace(from, to)).unwrap();
    };
    // A page rendered on request, a Client Island and a font. The mode default puts the Client Island JS in one file,
    // with a feature; the mode plain, and a build without the feature, leave it in a file of its own
    // (the comments of the manifest name `.prerender()` too, before the page)
    let manifest = fs::read_to_string(site.join("src/manifest.rs")).unwrap();
    let (before, page) = manifest
        .split_once("Page::at(\"/\", home::load)")
        .expect("the home page");
    assert_eq!(page.matches(".prerender()").count(), 1, "{manifest}");
    let page = page.replace(".prerender()", ".until_deploy()");
    fs::write(
        site.join("src/manifest.rs"),
        format!("{before}Page::at(\"/\", home::load){page}"),
    )
    .unwrap();
    change("Cargo.toml", "[build-dependencies]", "[features]\nisland-bundle = [\"hermet-build/experimental-island-bundle\"]\n\n[build-dependencies]");
    change(
        "cloudflare.rs",
        "Site::new(default)\n",
        "Site::new(default).mode(\"plain\", plain)\n",
    );
    change(
        "cloudflare.rs",
        "Build::prerender())",
        "Build::worker_build().release().features([\"island-bundle\"]))",
    );
    let config = fs::read_to_string(site.join("cloudflare.rs")).unwrap();
    fs::write(site.join("cloudflare.rs"), config + "\nfn plain(_: &Ctx) -> Result<Config, ConfigError> {\n    Ok(Config::new().build(Build::worker_build().release()).worker(Worker::new(\"kinds-plain\").compatibility_date(\"2026-11-13\")))\n}\n").unwrap();
    fs::write(site.join("src/components/note.html"), "<x-note></x-note>\n<script type=\"module\">\ncustomElements.define(\"x-note\", class extends HTMLElement {});\n</script>\n").unwrap();
    fs::create_dir_all(site.join("static/fonts")).unwrap();
    fs::write(site.join("static/fonts/body.woff2"), "wOF2-the-font").unwrap();
    let css = fs::read_to_string(site.join("src/global.css")).unwrap();
    fs::write(site.join("src/global.css"), format!("@font-face {{ font-family: \"Body\"; src: url(\"fonts/body.woff2\") format(\"woff2\"); font-display: swap; }}\n{css}")).unwrap();

    // Runs a program in the site: its exit code and what it printed. `font` is the value of HERMET_FONT_CSS
    let start = |program: &str, args: &str, font: Option<&str>| {
        let mut command = Command::new(program);
        command
            .args(args.split(' '))
            .current_dir(&site)
            .env("CARGO_TARGET_DIR", repo.join("target"))
            .env_remove("HERMET_MODE")
            .env_remove("HERMET_FONT_CSS");
        // Whether the site was compiled is read from what Cargo prints, so the caller's settings must not hide or color it
        command
            .env("CARGO_TERM_COLOR", "never")
            .env_remove("CARGO_TERM_QUIET");
        if let Some(font) = font {
            command.env("HERMET_FONT_CSS", font);
        }
        let started = std::time::Instant::now();
        let out = command.output().unwrap();
        let output = String::from_utf8_lossy(&out.stdout).to_string()
            + &String::from_utf8_lossy(&out.stderr);
        let (name, font) = (
            if program == HERMET { "hermet" } else { program },
            font.map(|f| format!("HERMET_FONT_CSS={f} "))
                .unwrap_or_default(),
        );
        println!(
            "{font}{name} {args}: {} s, {}",
            started.elapsed().as_secs(),
            if output.contains(COMPILING) {
                "the site compiled"
            } else {
                "the site not compiled"
            }
        );
        (out.status.code(), output)
    };
    // Runs a command that must succeed; whether it compiled the site
    let run_with = |program: &str, args: &str, font: Option<&str>| {
        let (code, output) = start(program, args, font);
        assert_eq!(code, Some(0), "{args}: {output}");
        output.contains(COMPILING)
    };
    let run = |args: &str| run_with(HERMET, args, None);
    // The JS and CSS files in the public directory, without their hashes
    let files = || {
        let public = site.join(".hermet/public");
        let mut files = Vec::new();
        list_files(&public, &public, &mut files);
        files.retain(|f| f.ends_with(".js") || f.ends_with(".css"));
        files.sort();
        files
    };
    let kinds = |files: &[String]| {
        files
            .iter()
            .map(|f| f.split('.').next().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    // After `hermet build`: the kinds of files expected, each named by the Worker, and a build record
    let built_with = |font: Option<&str>, args: &str, expected: &[&str]| {
        let compiled = run_with(HERMET, args, font);
        let files = files();
        assert_eq!(kinds(&files), expected, "{args}");
        let wasm = fs::read(site.join("build/index_bg.wasm")).unwrap();
        for file in &files {
            assert!(
                wasm.windows(file.len()).any(|w| w == file.as_bytes()),
                "{args}: the Worker does not name {file}"
            );
        }
        assert!(site.join(".hermet/build-record.json").is_file(), "{args}");
        compiled
    };
    let built = |args: &str, expected: &[&str]| built_with(None, args, expected);
    let (one, own) = (&["assets/islands"][..], &["assets/note"][..]);

    // The same build twice compiles once; the check without the feature writes other files, and is not run again either
    assert!(built("build", one));
    assert!(!built("build", one));
    assert!(run("check --full"));
    assert_eq!(kinds(&files()), own);
    assert!(!run("check --full"));
    // Features: the build writes its own file again
    built("build", one);
    assert!(!built("build", one));
    // Modes, there and back
    built("build --mode plain", own);
    built("build", one);
    // A build of another kind that writes the same files leaves nothing to do
    built("build --mode plain", own);
    run("check --full");
    assert!(!built("build --mode plain", own));
    assert!(!run("check --full"));
    // cargo started directly
    built("build", one);
    run_with("cargo", "build --target wasm32-unknown-unknown", None);
    assert_eq!(kinds(&files()), own);
    built("build", one);
    // HERMET_FONT_CSS, set for the build and not for the check
    let font = &["assets/islands", "static/fonts"][..];
    built_with(Some("external"), "build", font);
    run("check --full");
    assert_eq!(kinds(&files()), own);
    built_with(Some("external"), "build", font);
    assert!(!built_with(Some("external"), "build", font));
    built("build", one);

    // A file lost in a way no build script sees: the build names it and writes no record, and the next one repairs it
    let lost = files().remove(0);
    fs::remove_file(site.join(".hermet/public").join(&lost)).unwrap();
    let (code, output) = start(HERMET, "build", None);
    assert!(code == Some(1) && output.contains(&format!("error [build.public_file] the built Worker names /{lost}, and the file is not in .hermet/public")), "{output}");
    assert!(!site.join(".hermet/build-record.json").exists(), "{output}");
    built("build", one);
    let _ = fs::remove_dir_all(&base);
}
