//! Unix only (the assembly steps are sh scripts).
#![cfg(unix)]
//! Calls the static generation core (`hermet_build::prerender::generate_resolved`) as a function, without going through the CLI
//! (pr-pipeline-lib. 2026-11-22). The same way the CLI calls it.
//!
//! Needs worker-build (no Node.js or Wrangler: the pages are rendered natively), so it runs only when HERMET_GENERATE_TEST=1.
//! Setting CARGO_TARGET_DIR to the workspace target makes the build faster.
//!
//! 1. Generate examples/prerender-worker (rendered by a [[bin]] of the site's own package): the function succeeds and reports the
//!    number and URLs of published HTML files
//! 2. The render step fails (a copy that names a package that does not exist): .hermet/public (previous HTML and _headers) and
//!    the record are byte-for-byte identical to before
//! 3. Assembly adds a <script> not covered by the CSP (in a copy of the sample): fails at the check step and reports the failing page's URL and the reason.
//!    .hermet/public and the record are byte-for-byte identical to after the previous success. The next success makes both HTML and _headers the new version
//!    (2026-11-23. lw2 item 6. Previously the previous HTML was deleted)
//! 3b. A page keeps the script of an element the assembly puts into it (a copy of examples/client-loading, whose chart script
//!    has for="x-chart"; Issue #75)
//! 4. Pass the site as a relative path (relative to the caller's working directory): for both the same-package form (with assembly) and the separate render package
//!    (a copy of examples/guide; assembly only checks that the page exists in HERMET_PRERENDER_OUT), render, assemble, and publish all succeed
//!    (2026-11-22, added in review. Previously the child processes' working directory was also the site, so the relative path was applied twice)
//! 5. Generate the natively rendered form (a copy of examples/guide) twice in a row: the second HTML has none of the first run's body, pages and rules
//!    generated only last time are removed, and files not in the record remain (moved from the Node regression tests. 2026-11-22)
//!
//! 5b. In the copy from 5, change an image in static/ and make only the render step fail: it goes back to the previous image, and a retry without the render
//!    failure rebuilds the public files with the new image (cargo does not skip the build script)
//!
//! 6. If a known-incompatible worker-build (installed from crates.io) is first on PATH, it stops before the build and the previous HTML and _headers remain
//!
//! The guide sample converts its content with fhl, so fhl is required (on PATH, or via the FHL environment variable)

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

use hermet_build::prerender::{Options, Step};

const URL: &str = "/notes/hello/";

fn enabled() -> bool {
    std::env::var("HERMET_GENERATE_TEST").as_deref() == Ok("1")
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn page_html(root: &Path) -> PathBuf {
    root.join(".hermet/public")
        .join(URL.trim_matches('/'))
        .join("index.html")
}

/// Every file in .hermet/public (relative path -> bytes), plus the previous record (.hermet/prerender-manifest). For byte-for-byte comparison
type State = (Vec<(String, Vec<u8>)>, Option<Vec<u8>>);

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

fn headers(root: &Path) -> String {
    fs::read_to_string(root.join(".hermet/public/_headers")).unwrap_or_default()
}

#[path = "../../../examples/client-loading/cloudflare.rs"]
mod client_loading;
#[path = "../../../examples/guide/cloudflare.rs"]
mod guide;
/// The samples' configurations, as the Rust they are.
#[path = "../../../examples/prerender-worker/cloudflare.rs"]
mod prerender_worker;

/// Generates `root`, a sample or a copy of one (the copy's folder name ends with the sample's name and a process id).
/// Through [`generate_resolved`], with the mode `default` of that sample's own `cloudflare.rs` evaluated here, as a caller
/// (the CLI) does.
fn generate_site(
    root: &Path,
    opts: &Options,
) -> Result<hermet_build::prerender::Outcome, Vec<hermet_build::prerender::Failure>> {
    let name = std::path::absolute(root)
        .unwrap()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let site = if name == "guide" || name.contains("-guide-") {
        guide::site()
    } else if name == "prerender-worker" || name.contains("-prerender-worker-") {
        prerender_worker::site()
    } else if name.contains("-client-loading-") {
        client_loading::site()
    } else {
        panic!("no configuration known for {name}");
    };
    // What the folder holds is that sample's cloudflare.rs (the copy is not a different configuration)
    let sample = if name.contains("guide") {
        "guide"
    } else if name.contains("client-loading") {
        "client-loading"
    } else {
        "prerender-worker"
    };
    assert_eq!(
        fs::read_to_string(root.join("cloudflare.rs")).unwrap(),
        fs::read_to_string(repo().join("examples").join(sample).join("cloudflare.rs")).unwrap()
    );
    let evaluated =
        hermet_config::evaluate(&hermet_config::Ctx::with_env("default", []), &site).unwrap();
    // A static generation site has public files
    let resolved =
        hermet_build::target::Resolved::from_config_json(&evaluated.to_json(), true).unwrap();
    hermet_build::prerender::generate_resolved(root, opts, None, &resolved)
}

/// Copies a sample into a temporary directory and makes it its own workspace (to change the assembly without touching the original sample).
/// `sample` is the name under examples. `render` is the natively rendering package (made a member of the copy's workspace)
/// `base` is the parent of the copy (for the relative-path check, under target in the same tree as the working directory)
fn copy_sample(
    base: &Path,
    sample: &str,
    tag: &str,
    assemble: &str,
    render: Option<&str>,
) -> PathBuf {
    let repo = repo();
    let from = repo.join("examples").join(sample);
    let dir = base.join(format!(
        "hermet-generate-{tag}-{sample}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    // content is the Markdown body of examples/guide
    for f in [
        "build.rs",
        "cloudflare.rs",
        "src",
        "static",
        "public",
        "content",
    ]
    .into_iter()
    .chain(render)
    {
        if from.join(f).exists() {
            copy(&from.join(f), &dir.join(f));
        }
    }
    fs::copy(repo.join("Cargo.lock"), dir.join("Cargo.lock")).unwrap();
    let root_toml = fs::read_to_string(repo.join("Cargo.toml")).unwrap();
    let worker = root_toml
        .lines()
        .find(|l| l.starts_with("worker = "))
        .unwrap()
        .to_string();
    let crates = repo.join("crates").to_string_lossy().to_string();
    let mut toml = fs::read_to_string(from.join("Cargo.toml"))
        .unwrap()
        .replace("path = \"../../crates/", &format!("path = \"{crates}/"))
        .replace("worker = { workspace = true }", &worker);
    // Replace the assembly setting (if the sample has an assemble line, replace it; if only the table exists, add it at the top of the table; otherwise add the whole table)
    let table = "[package.metadata.hermet.prerender]\n";
    match toml
        .lines()
        .find(|l| l.starts_with("assemble = "))
        .map(str::to_string)
    {
        Some(line) => toml = toml.replace(&line, &format!("assemble = {assemble}")),
        None if toml.contains(table) => {
            toml = toml.replace(table, &format!("{table}assemble = {assemble}\n"))
        }
        None => toml.push_str(&format!("\n{table}assemble = {assemble}\n")),
    }
    let members = render
        .map(|r| format!("members = [\"{r}\"]\n"))
        .unwrap_or_default();
    toml.push_str(&format!("\n[workspace]\n{members}\n"));
    toml.push_str(&root_toml[root_toml.find("[profile.release]").unwrap()..]);
    fs::write(dir.join("Cargo.toml"), toml).unwrap();
    if let Some(r) = render {
        let p = dir.join(r).join("Cargo.toml");
        fs::write(
            &p,
            fs::read_to_string(&p)
                .unwrap()
                .replace("path = \"../../../crates/", &format!("path = \"{crates}/")),
        )
        .unwrap();
    }
    dir
}

/// Relative path from the current working directory (under cargo test, this package's folder) to `to`
fn relative(to: &Path) -> PathBuf {
    let here = std::env::current_dir().unwrap();
    let common = here
        .components()
        .zip(to.components())
        .take_while(|(a, b)| a == b)
        .count();
    let mut rel = PathBuf::new();
    for _ in here.components().skip(common) {
        rel.push("..");
    }
    for c in to.components().skip(common) {
        rel.push(c);
    }
    assert!(
        rel.is_relative() && rel.canonicalize().unwrap() == to.canonicalize().unwrap(),
        "{rel:?}"
    );
    // A relative path that climbs up to / still stops at / even with extra .., so it may point to the same place by accident (not a real check)
    let ups = rel
        .components()
        .filter(|c| matches!(c, std::path::Component::ParentDir))
        .count();
    assert!(ups < here.components().count() - 1, "relative path {rel:?} climbs up to / (put the copy in the same tree as the working directory)");
    rel
}

fn copy(from: &Path, to: &Path) {
    if from.is_dir() {
        fs::create_dir_all(to).unwrap();
        for e in fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            copy(&e.path(), &to.join(e.file_name()));
        }
    } else {
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(from, to).unwrap();
    }
}

#[test]
fn generate_is_callable_as_a_library() {
    if !enabled() {
        eprintln!("runs only when HERMET_GENERATE_TEST=1 (needs worker-build)");
        return;
    }
    let sample = repo().join("examples/prerender-worker");

    // 1. Success: the number and URLs of published HTML files are reported
    // The caller receives progress messages (and decides whether to show them)
    let lines = Mutex::new(Vec::new());
    let collect = |l: &str| lines.lock().unwrap().push(l.to_string());
    let quiet = |_: &str| {};
    let outcome = generate_site(&sample, &Options { progress: &collect })
        .unwrap_or_else(|f| panic!("generation failed: {f:?}"));
    // The sample has the note (a path from the list), /about (the page's own path), /framed (a page in a layout),
    // /built (a load that exists only at build time), and /plain and /terms (each an HTML file alone); /on-request is
    // rendered by the Worker, so it is not among them
    let generated = [
        URL,
        "/about",
        "/framed",
        "/built",
        "/plain",
        "/terms",
        hermet_syntax::prerender::XML_RULE_URL,
    ]
    .map(str::to_string)
    .to_vec();
    assert_eq!(
        (outcome.report.html, outcome.report.rule_urls.clone()),
        (6, generated),
        "{outcome:?}"
    );
    // The sample declares its public origin, so sitemap.xml is generated too, and with it the header rule for XML
    assert!(
        fs::read_to_string(sample.join(".hermet/public/sitemap.xml"))
            .unwrap()
            .contains(&format!("<loc>https://prerender-worker.example{URL}</loc>"))
    );
    assert!(fs::read_to_string(page_html(&sample))
        .unwrap()
        .contains("HERMET_PRERENDER_WORKER_BODY"));
    assert!(
        lines
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.starts_with("5-6. checks passed")),
        "progress reaches the caller: {:?}",
        lines.lock().unwrap()
    );
    // The Client Island's JS is served from the public directory, and the page's CSP allows it
    let page = fs::read_to_string(page_html(&sample)).unwrap();
    let js = page
        .split("src=\"")
        .nth(1)
        .and_then(|r| r.split('"').next())
        .expect("the page loads the Client Island's JS");
    assert!(
        js.starts_with("/assets/greet.")
            && sample
                .join(".hermet/public")
                .join(js.trim_start_matches('/'))
                .is_file(),
        "{js}"
    );
    let integrity = page
        .split("integrity=\"")
        .nth(1)
        .and_then(|r| r.split('"').next())
        .unwrap();
    assert!(
        headers(&sample).contains(&format!("script-src '{integrity}'")),
        "{}",
        headers(&sample)
    );

    // 2. The render step fails: no new output is published. The previous HTML, _headers, and record are byte-for-byte identical
    let copy = copy_sample(
        &std::env::temp_dir(),
        "prerender-worker",
        "render-fails",
        r#"["true"]"#,
        None,
    );
    generate_site(&copy, &Options { progress: &quiet })
        .unwrap_or_else(|f| panic!("first run: {f:?}"));
    let before = state(&copy);
    assert!(page_html(&copy).is_file() && headers(&copy).contains(URL));
    let toml = fs::read_to_string(copy.join("Cargo.toml")).unwrap();
    fs::write(
        copy.join("Cargo.toml"),
        toml.replace(
            "native = \"hermet-prerender-worker\"",
            "native = \"no-such-render\"",
        ),
    )
    .unwrap();
    let failures = generate_site(&copy, &Options { progress: &quiet }).unwrap_err();
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert_eq!(
        (failures[0].step, failures[0].url.as_deref()),
        (Step::Render, None),
        "{failures:?}"
    );
    assert!(
        failures[0].message.contains("no-such-render"),
        "{failures:?}"
    );
    assert!(
        state(&copy) == before,
        "the previous HTML, _headers, and record are byte-for-byte identical to before"
    );
    assert!(
        !copy.join(".hermet/previous").exists(),
        "no copy is left behind"
    );
    let _ = fs::remove_dir_all(&copy);

    // 3. Assembly adds a <script> not covered by the CSP: the check step reports that page's URL and the reason.
    //    The assembly is switched by files in the site folder: with mark, it appends that text to the page and writes /mark.txt and its rule
    //    (so both HTML and _headers change each run). With bad, it appends a <script> not covered by the CSP
    let assemble = r#"["sh", "-c", "o=\"$HERMET_PRERENDER_OUT\"; if [ -f mark ]; then m=$(cat mark); printf '<p>%s</p>' \"$m\" >> \"$o/notes/hello/index.html\"; printf '%s' \"$m\" > \"$o/mark.txt\"; printf '/mark.txt\\n  X-Mark: %s\\n' \"$m\" >> \"$o/_headers\"; fi; if [ -f bad ]; then printf '<script>alert(1)</script>' >> \"$o/notes/hello/index.html\"; fi"]"#;
    let copy = copy_sample(
        &std::env::temp_dir(),
        "prerender-worker",
        "bad-script",
        assemble,
        None,
    );
    let run = || generate_site(&copy, &Options { progress: &quiet });
    fs::write(copy.join("mark"), "hermet-m1").unwrap();
    run().unwrap_or_else(|f| panic!("run 1: {f:?}"));
    let first = state(&copy);
    assert!(
        fs::read_to_string(page_html(&copy))
            .unwrap()
            .contains("<p>hermet-m1</p>")
            && headers(&copy).contains("X-Mark: hermet-m1"),
        "{}",
        headers(&copy)
    );
    fs::write(copy.join("bad"), "").unwrap();
    let failures = run().unwrap_err();
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert_eq!(
        (failures[0].step, failures[0].url.as_deref()),
        (Step::Check, Some(URL)),
        "{failures:?}"
    );
    assert!(
        failures[0].message.starts_with(&format!(
            "{URL}: the content of <script> is not covered by a hash in the CSP script-src"
        )),
        "{failures:?}"
    );
    assert!(state(&copy) == first, "a run that fails the check publishes nothing; the previous HTML, _headers, and record stay byte-for-byte identical");
    fs::remove_file(copy.join("bad")).unwrap();
    fs::write(copy.join("mark"), "hermet-m2").unwrap();
    run().unwrap_or_else(|f| panic!("run 3: {f:?}"));
    let (html, rules) = (
        fs::read_to_string(page_html(&copy)).unwrap(),
        headers(&copy),
    );
    assert!(
        html.contains("<p>hermet-m2</p>") && !html.contains("hermet-m1"),
        "a successful run makes the HTML the new version"
    );
    assert!(
        rules.contains("X-Mark: hermet-m2") && !rules.contains("hermet-m1"),
        "a successful run makes _headers the new version too: {rules}"
    );
    assert_eq!(
        rules.lines().filter(|l| *l == URL).count(),
        1,
        "the page's rules are not duplicated"
    );
    assert!(
        !copy.join(".hermet/previous").exists(),
        "no copy is left behind"
    );
    let _ = fs::remove_dir_all(&copy);

    // 3b. A page keeps the script of an element the assembly puts into it (Issue #75). examples/client-loading: the chart's
    //     <script> has for="x-chart"; /generated/chart/ has the element, /generated/plain/ does not. With `chart` in the
    //     site folder, the assembly puts an <x-chart> into the plain page
    let assemble = r#"["sh", "-c", "if [ -f chart ]; then f=\"$HERMET_PRERENDER_OUT/generated/plain/index.html\"; sed 's#</main>#<x-chart data-x=\"1\" data-y=\"2\"></x-chart></main>#' \"$f\" > \"$f.new\" && mv \"$f.new\" \"$f\"; fi"]"#;
    let copy = copy_sample(
        &std::env::temp_dir(),
        "client-loading",
        "for-assemble",
        assemble,
        None,
    );
    let generated = |name: &str| {
        fs::read_to_string(
            copy.join(".hermet/public/generated")
                .join(name)
                .join("index.html"),
        )
        .unwrap()
    };
    let has_chart_script =
        |html: &str| html.contains("<script type=\"module\" src=\"/assets/chart.");
    generate_site(&copy, &Options { progress: &quiet })
        .unwrap_or_else(|f| panic!("client-loading: {f:?}"));
    assert!(
        has_chart_script(&generated("chart")) && !has_chart_script(&generated("plain")),
        "without the element the plain page has no chart script"
    );
    fs::write(copy.join("chart"), "").unwrap();
    generate_site(&copy, &Options { progress: &quiet })
        .unwrap_or_else(|f| panic!("client-loading, with the element put in: {f:?}"));
    let plain = generated("plain");
    assert!(
        plain.contains("<x-chart data-x=\"1\"") && has_chart_script(&plain),
        "the page has the element and its script: {plain}"
    );
    assert!(has_chart_script(&generated("chart")));
    let _ = fs::remove_dir_all(&copy);

    // 4. Pass the site as a relative path. The assembly only checks that the page exists in HERMET_PRERENDER_OUT (the temporary directory the generator passes)
    //    (it fails otherwise). Both the same-package form and the separate render package
    let check_out = |page: &str| {
        format!(r#"["sh", "-c", "test -f \"$HERMET_PRERENDER_OUT/{page}/index.html\""]"#)
    };
    //    The guide sample has 4 content pages and 1 table-of-contents page
    for (sample, page, render, pages) in [
        ("prerender-worker", "notes/hello", None, 6),
        (
            "guide",
            "guide/part3-handlers/3-6-connect-tcp",
            Some("render"),
            5,
        ),
    ] {
        let copy = copy_sample(
            Path::new(env!("CARGO_TARGET_TMPDIR")),
            sample,
            "relative",
            &check_out(page),
            render,
        );
        let rel = relative(&copy);
        let outcome = generate_site(&rel, &Options { progress: &quiet })
            .unwrap_or_else(|f| panic!("{sample} (relative path {rel:?}): {f:?}"));
        assert_eq!(outcome.report.html, pages, "{sample}");
        assert!(copy.join(".hermet/public").join(page).join("index.html").is_file(), "{sample}: passed as a relative path, it still publishes to that site's public directory");
        assert!(!copy.join(&rel).exists() || copy.join(&rel).canonicalize().unwrap() != copy.join(&rel), "{sample}: does not create a folder inside the site with the relative path applied twice");
        let _ = fs::remove_dir_all(&copy);
    }

    // 5. Generate twice in a row (natively rendered; a copy of examples/guide). Moved on 2026-11-22 from the Node regression tests (A1 and B in
    //    examples/guide's prerender-regressions.cjs).
    //    Put a different marker in the body on the first and second runs, and delete one page before the second. The render package reads the
    //    Markdown body, so the site crate's build script does not run (hermet-build does not clear .hermet/public; the condition for bug B).
    //    The copy gets an image in static/ (to check that static/ files and their rules remain as well; the original Node test also
    //    checked a site with static/)
    //    - A1: the second HTML has only the second run's marker; the first run's marker does not remain
    //    - B: pages and rules generated only last time are removed, and this run's pages and rules exist. static/ files and their rules, and files not in the record, remain.
    //      Rules for the same URL are not duplicated
    let copy = copy_sample(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        "guide",
        "twice",
        r#"["true"]"#,
        Some("render"),
    );
    fs::create_dir_all(copy.join("static/img")).unwrap();
    fs::write(copy.join("static/img/dot.png"), b"png").unwrap();
    let guide = |p: &str| copy.join("content/guide/part3-handlers").join(p);
    let html_of = |p: &str| {
        copy.join(".hermet/public/guide/part3-handlers")
            .join(p)
            .join("index.html")
    };
    let original = fs::read_to_string(guide("3-6-connect-tcp.md")).unwrap();
    let stamp = std::process::id();
    let mut previous = String::new();
    for round in 1..=2 {
        let mark = format!("hermet-mark-{round}-{stamp}");
        fs::write(
            guide("3-6-connect-tcp.md"),
            format!("{original}\n\n{mark}\n"),
        )
        .unwrap();
        if round == 2 {
            fs::remove_file(guide("3-8-rpc-entrypoint.md")).unwrap();
            fs::write(copy.join(".hermet/public/not-recorded.txt"), "x").unwrap();
        }
        let outcome = generate_site(&copy, &Options { progress: &quiet })
            .unwrap_or_else(|f| panic!("run {round}: {f:?}"));
        let html = fs::read_to_string(html_of("3-6-connect-tcp")).unwrap();
        let rules = headers(&copy);
        assert!(
            html.contains(&mark),
            "run {round}: the HTML has that run's marker"
        );
        if round == 1 {
            assert_eq!(outcome.report.html, 5);
            assert!(
                html_of("3-8-rpc-entrypoint").is_file()
                    && rules.contains("/guide/part3-handlers/3-8-rpc-entrypoint/\n")
            );
        } else {
            assert_eq!(outcome.report.html, 4);
            assert!(
                !html.contains(&previous),
                "the second HTML does not contain the first run's marker"
            );
            assert!(
                !html_of("3-8-rpc-entrypoint").exists(),
                "a page generated only last time is removed"
            );
            assert!(
                !rules.contains("/guide/part3-handlers/3-8-rpc-entrypoint/"),
                "the rules of a page generated only last time are removed"
            );
            assert!(
                copy.join(".hermet/public/not-recorded.txt").is_file(),
                "a file not in the record remains (the build script did not run)"
            );
            // static/ files are placed under hashed names (dot.<hash>.png)
            let dot = fs::read_dir(copy.join(".hermet/public/static/img"))
                .map(|d| {
                    d.flatten()
                        .any(|e| e.file_name().to_string_lossy().starts_with("dot."))
                })
                .unwrap_or(false);
            assert!(
                dot && rules.lines().any(|l| l == "/static/*"),
                "static/ files and their rules remain: {rules}"
            );
            assert_eq!(rules.lines().filter(|l| *l == "/guide/part3-handlers/3-6-connect-tcp/").count(), 1, "rules for the same URL are not duplicated (100 rules or fewer, so they are not merged)");
            assert_eq!(
                rules.lines().filter(|l| *l == "/sw.js").count(),
                1,
                "the /sw.js rule the site adds is not duplicated either"
            );
        }
        previous = mark;
    }

    // 5b. Change the image in static/ and make only the render step after a successful build fail: .hermet/public goes back to the previous image. Retrying
    //     without the render failure rebuilds the public files with the new image (2026-11-23, added in review. Previously, on retry,
    //     cargo skipped the build script and generation succeeded with the restored old image)
    let dots = || -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(copy.join(".hermet/public/static/img"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("dot."))
            .collect();
        v.sort();
        v
    };
    let old_dots = dots();
    fs::write(copy.join("static/img/dot.png"), format!("png-{stamp}")).unwrap();
    let before = state(&copy);
    let saved_fhl = std::env::var_os("FHL");
    std::env::set_var("FHL", "false");
    let failed = generate_site(&copy, &Options { progress: &quiet });
    match &saved_fhl {
        Some(v) => std::env::set_var("FHL", v),
        None => std::env::remove_var("FHL"),
    }
    let failures = failed.expect_err("fhl fails, so it stops at the render step");
    assert!(matches!(failures[0].step, Step::Render), "{failures:?}");
    assert!(
        state(&copy) == before && dots() == old_dots,
        "back to the previous image, HTML, _headers, and record"
    );
    generate_site(&copy, &Options { progress: &quiet }).unwrap_or_else(|f| panic!("retry: {f:?}"));
    let new_dots = dots();
    assert!(
        new_dots.len() == 1 && new_dots != old_dots,
        "the retry gives the changed image a new name: {old_dots:?} -> {new_dots:?}"
    );
    let _ = fs::remove_dir_all(&copy);

    // 5c. A site whose own package renders natively: public/ with an image created between two runs, with no change to the sources
    //     (2026-11-30, added in review). Both build scripts of the package must run again, the Worker's (it writes the file) and the
    //     native renderer's (its CSP goes into the page's _headers rule): generation passes the folders that are there to each build
    //     it starts. Removed again, the file and the directive are gone
    let copy = copy_sample(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        "prerender-worker",
        "folder",
        r#"["true"]"#,
        None,
    );
    let page_rule = |root: &Path| {
        headers(root)
            .split("\n/")
            .find(|rule| rule.trim_start_matches('/').starts_with("notes/hello"))
            .map(str::to_string)
            .unwrap_or_default()
    };
    generate_site(&copy, &Options { progress: &quiet })
        .unwrap_or_else(|f| panic!("before public/: {f:?}"));
    assert!(
        page_rule(&copy).contains("content-security-policy")
            && !page_rule(&copy).contains("img-src"),
        "{}",
        headers(&copy)
    );
    fs::create_dir_all(copy.join("public")).unwrap();
    fs::write(copy.join("public/icon.png"), b"png").unwrap();
    generate_site(&copy, &Options { progress: &quiet })
        .unwrap_or_else(|f| panic!("with public/: {f:?}"));
    assert!(
        copy.join(".hermet/public/icon.png").is_file(),
        "the Worker build wrote the file"
    );
    assert!(
        page_rule(&copy).contains("img-src 'self'"),
        "the native build's CSP allows the image: {}",
        headers(&copy)
    );
    fs::remove_dir_all(copy.join("public")).unwrap();
    generate_site(&copy, &Options { progress: &quiet })
        .unwrap_or_else(|f| panic!("public/ removed: {f:?}"));
    assert!(
        !copy.join(".hermet/public/icon.png").exists() && !page_rule(&copy).contains("img-src"),
        "{}",
        headers(&copy)
    );
    let _ = fs::remove_dir_all(&copy);

    // Leave the sample in a successful state (other checks use it next)
    generate_site(&sample, &Options { progress: &quiet }).unwrap();

    // 6. A known-incompatible worker-build (installed from crates.io) is first on PATH: it stops before the build, and the previous HTML and _headers
    //    remain with the same contents (2026-11-22, added in review. Previously it cleaned up the previous output before stopping).
    //    Create a fake root (<root>/bin/worker-build and cargo's install record <root>/.crates.toml) so cargo reports the crates.io version.
    //    This test file has only one test function, so changing PATH does not affect other tests
    let before = (fs::read(page_html(&sample)).unwrap(), headers(&sample));
    let fake = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("hermet-fake-worker-build-{}", std::process::id()));
    let _ = fs::remove_dir_all(&fake);
    fs::create_dir_all(fake.join("bin")).unwrap();
    // Report version 0.9.0, the same as the real crates.io version (the version cannot tell them apart; check that it stops on the install source)
    fs::write(
        fake.join("bin/worker-build"),
        "#!/bin/sh\necho 'worker-build 0.9.0'\n",
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            fake.join("bin/worker-build"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    }
    fs::write(fake.join(".crates.toml"), "[v1]\n\"worker-build 0.9.0 (registry+https://github.com/rust-lang/crates.io-index)\" = [\"worker-build\"]\n").unwrap();
    fs::write(fake.join(".crates2.json"), r#"{"installs":{"worker-build 0.9.0 (registry+https://github.com/rust-lang/crates.io-index)":{"version_req":null,"bins":["worker-build"],"features":[],"all_features":false,"no_default_features":false,"profile":"release","target":"x86_64-unknown-linux-gnu","rustc":"rustc"}}}"#).unwrap();
    let saved = std::env::var_os("PATH").unwrap_or_default();
    std::env::set_var(
        "PATH",
        std::env::join_paths(
            std::iter::once(fake.join("bin")).chain(std::env::split_paths(&saved)),
        )
        .unwrap(),
    );
    let result = generate_site(&sample, &Options { progress: &quiet });
    std::env::set_var("PATH", &saved);
    let failures = result.expect_err("stops with the crates.io worker-build");
    assert!(
        matches!(failures[0].step, Step::Build)
            && failures[0].message.contains("installed from crates.io"),
        "{failures:?}"
    );
    assert_eq!(
        (fs::read(page_html(&sample)).unwrap(), headers(&sample)),
        before,
        "the previous HTML and _headers remain with the same contents"
    );
    let _ = fs::remove_dir_all(&fake);
}
