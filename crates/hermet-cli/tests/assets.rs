//! `assets/` and the deprecated `static/`, by building a real site (Issue #730).
//!
//! Which files `hermet::asset_url!` names is known to the compiler alone, so this compiles: the macro under an alias, in
//! another macro, in a function that is never called, and in code that only the render program of static generation has.
//! Then the site as one that has `static/`, with files of its own in a folder named `assets/`.
//!
//! It needs worker-build and the wasm32-unknown-unknown target: only run when HERMET_DEPLOY_MOCK_TEST=1 is set, as in
//! tests/deploy_rust.rs.

use std::{collections::BTreeSet, fs, path::Path, process::Command};

const HERMET: &str = env!("CARGO_BIN_EXE_hermet");

/// The page: `now` is rendered by the Worker, and `load` at build time.
const HOME: &str = r#"use hermet::{asset_url as picture, context, Result, Url};

macro_rules! icon {
    ($name:literal) => {
        hermet::asset_url!($name)
    };
}

pub struct HomeView {
    image: Url,
}
hermet::template!(HomeView, "pages/home.html");

#[allow(dead_code)]
fn never_called() -> Url {
    hermet::asset_url!("unused_fn.png")
}

#[cfg(not(target_arch = "wasm32"))]
fn font() -> Url {
    hermet::asset_url!("Title.WOFF2")
}

#[cfg(any())]
fn taken_out() -> Url {
    hermet::asset_url!("taken_out.png")
}

// hermet::asset_url!("comment.png")
pub async fn now(_: context::BundledPage) -> Result<Option<HomeView>> {
    Ok(Some(HomeView { image: icon!("img/worker.png") }))
}

pub async fn load(_: context::BundledPage) -> Result<Option<HomeView>> {
    #[cfg(not(target_arch = "wasm32"))]
    let (image, _) = (picture!("native.png"), font());
    #[cfg(target_arch = "wasm32")]
    let image = picture!("alias.png");
    Ok(Some(HomeView { image }))
}
"#;

/// The files served under `/static/`, without their hashes. The URL has the extension in lowercase.
fn served(site: &Path) -> BTreeSet<String> {
    fn list(base: &Path, dir: &Path, out: &mut BTreeSet<String>) {
        for entry in fs::read_dir(dir).into_iter().flatten() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                list(base, &path, out);
            } else {
                let rel = path.strip_prefix(base).unwrap().to_string_lossy();
                let parts: Vec<&str> = rel.split('.').collect();
                assert_eq!((parts.len(), parts[1].len()), (3, 16), "{rel}");
                out.insert(format!("{}.{}", parts[0], parts[2]).replace('\\', "/"));
            }
        }
    }
    let dir = site.join(".hermet/public/static");
    let mut out = BTreeSet::new();
    list(&dir, &dir, &mut out);
    out
}

fn names(all: &[&str]) -> BTreeSet<String> {
    all.iter().map(|name| name.to_string()).collect()
}

#[test]
fn only_what_the_site_names_is_published() {
    if std::env::var("HERMET_DEPLOY_MOCK_TEST").as_deref() != Ok("1") {
        eprintln!(
            "skipped: set HERMET_DEPLOY_MOCK_TEST=1 (needs worker-build and the wasm32 target)"
        );
        return;
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let base = std::env::temp_dir().join(format!("hermet-assets-site-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let out = Command::new(HERMET)
        .args(["new", "pictures", "--hermet-path"])
        .arg(&repo)
        .current_dir(&base)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let site = base.join("pictures");
    // The versions this repository is tested with, so nothing is resolved anew
    fs::copy(repo.join("Cargo.lock"), site.join("Cargo.lock")).unwrap();
    let put = |rel: &str, text: &str| {
        let path = site.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    let hermet = |args: &str| {
        let out = Command::new(HERMET)
            .args(args.split(' '))
            .current_dir(&site)
            .env("CARGO_TARGET_DIR", repo.join("target"))
            .env("CARGO_TERM_COLOR", "never")
            .env_remove("CARGO_TERM_QUIET")
            .env_remove("HERMET_MODE")
            .env_remove("HERMET_FONT_CSS")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string()
            + &String::from_utf8_lossy(&out.stderr);
        (out.status.code(), text)
    };
    let builds = || {
        let (code, text) = hermet("build");
        assert_eq!(code, Some(0), "{text}");
        text
    };
    // The first image of a page of the public directory, and the Worker's Wasm
    let home = || fs::read_to_string(site.join(".hermet/public/index.html")).unwrap();
    let wasm = || fs::read(site.join("build/index_bg.wasm")).unwrap();

    let manifest = fs::read_to_string(site.join("src/manifest.rs")).unwrap();
    let page = "        .page(\n            Page::at(\"/\", home::load)";
    assert_eq!(manifest.matches(page).count(), 1, "{manifest}");
    let now = "        .page(Page::at(\"/now\", home::now).layout(layout(\"now\")).cache(hermet::Cache::Ttl(60)).keep_across_deploys(1))\n";
    // The generated values in a static of the site's own, which takes a constant (the second review of #735)
    let (new, kept) = (
        "App::new(hermet::generated!())",
        "static SITE: &hermet::Generated = hermet::generated!();\n    App::new(SITE)",
    );
    assert_eq!(manifest.matches(new).count(), 1, "{manifest}");
    put(
        "src/manifest.rs",
        &manifest
            .replace(page, &format!("{now}{page}"))
            .replace(new, kept),
    );
    put("src/pages/home.rs", HOME);
    put(
        "src/pages/home.html",
        "<p class=\"back\"><img src=\"{image}\" alt=\"\"></p>\n<style>.back { background: url(\"css.png\"); }</style>\n",
    );
    for name in [
        "img/worker.png",
        "alias.png",
        "native.png",
        "css.png",
        "unused_fn.png",
        "taken_out.png",
        "comment.png",
        "private.png",
        "drawing.psd",
        "Not a name.png",
        "Title.WOFF2",
    ] {
        put(&format!("assets/{name}"), name);
    }

    // Built with no setting: the files the site names, the one of the render program too, and no other
    let named = names(&[
        "img/worker.png",
        "alias.png",
        "native.png",
        "css.png",
        "unused_fn.png",
        "Title.woff2",
    ]);
    let text = builds();
    assert_eq!(served(&site), named, "{text}");
    assert!(
        !text.contains("deprecated") && !text.contains("private.png"),
        "{text}"
    );
    assert!(home().contains("<img src=\"/static/native."), "{}", home());
    let before = wasm();
    // The policy: the Worker is told of the images it names, and the generated page also of the render program's font
    let kinds = |wasm: &[u8]| {
        let text = String::from_utf8_lossy(wasm).into_owned();
        let at = text.find(hermet_syntax::ASSETS_POLICY_MARK).unwrap();
        text[at + hermet_syntax::ASSETS_POLICY_MARK.len()..][..3].to_string()
    };
    assert_eq!(kinds(&before), "1 0");
    let headers = fs::read_to_string(site.join(".hermet/public/_headers")).unwrap();
    assert!(
        headers.contains("; img-src 'self'; font-src 'self'; "),
        "{headers}"
    );

    // Files nobody names: added and changed, they compile nothing and the Worker is the same, with its key of the kept HTML
    put("assets/private.png", "changed");
    put("assets/new.woff2", "new");
    let text = builds();
    assert!(!text.contains("Compiling pictures"), "{text}");
    assert_eq!((served(&site), wasm() == before), (named.clone(), true));

    // An image that asset_url! names: its file, and the key
    put("assets/img/worker.png", "changed");
    builds();
    assert_eq!(served(&site), named);
    let key = |wasm: &[u8]| {
        // The build script's key is in the section; the one the Worker uses was written over it in the data
        let text = String::from_utf8_lossy(wasm).into_owned();
        text.split("\nkey ")
            .skip(1)
            .map(|rest| rest[..32].to_string())
            .collect::<Vec<_>>()
    };
    let (old, new) = (key(&before), key(&wasm()));
    assert_eq!(
        old.last(),
        new.last(),
        "the build script's key: {old:?} {new:?}"
    );
    assert_ne!(
        old.first(),
        new.first(),
        "the Worker's key: {old:?} {new:?}"
    );

    // What is no longer named is no longer there
    put(
        "src/pages/home.rs",
        &HOME.replace("\"unused_fn.png\"", "\"css.png\""),
    );
    builds();
    let fewer = names(&[
        "img/worker.png",
        "alias.png",
        "native.png",
        "css.png",
        "Title.woff2",
    ]);
    assert_eq!(served(&site), fewer);

    // check --full lists what the Worker and the CSS do not name. The render program names native.png, so the list does not
    // say that its files are unused
    let (code, text) = hermet("check --full");
    assert_eq!(code, Some(0), "{text}");
    assert!(
        text.contains("do not take this for a list of unused files")
            && !text.contains("they are not published"),
        "{text}"
    );
    for name in [
        "native.png",
        "private.png",
        "drawing.psd",
        "Not a name.png",
        "new.woff2",
    ] {
        assert!(
            text.contains(&format!("  assets/{name}\n")),
            "{name}: {text}"
        );
    }
    assert!(!text.contains("  assets/alias.png\n"), "{text}");

    // A name without a file, and static/ beside assets/: the compiler's error says what to do
    put(
        "src/pages/home.rs",
        &HOME.replace("\"unused_fn.png\"", "\"none.png\""),
    );
    let (code, text) = hermet("build");
    assert!(
        code == Some(1) && text.contains("cannot read") && text.contains("none.png"),
        "{text}"
    );
    put("src/pages/home.rs", HOME);
    put(
        "src/pages/home.html",
        "<p><img src=\"{image}\" alt=\"\"></p>\n",
    );
    put("static/old.png", "old");
    put("static/also.png", "also");
    let (code, text) = hermet("build");
    assert!(
        code == Some(1)
            && text.contains("this site has a static/ folder, so Hermet serves that folder and does not use assets/"),
        "{text}"
    );

    // The site as an older one: static_url!, and a folder of its own named assets/. Every file of static/ is served, as
    // before, and none of assets/. The notice is there once, and does not say to rename the folder
    let older = "use hermet::{context, Result, Url};\n\npub struct HomeView {\n    image: Url,\n}\nhermet::template!(HomeView, \"pages/home.html\");\n\npub async fn now(_: context::BundledPage) -> Result<Option<HomeView>> {\n    load_it()\n}\n\npub async fn load(_: context::BundledPage) -> Result<Option<HomeView>> {\n    load_it()\n}\n\nfn load_it() -> Result<Option<HomeView>> {\n    Ok(Some(HomeView { image: hermet::static_url!(\"old.png\") }))\n}\n";
    put("src/pages/home.rs", older);
    let text = builds();
    assert_eq!(served(&site), names(&["old.png", "also.png"]));
    assert_eq!(text.matches("[static.deprecated]").count(), 1, "{text}");
    assert!(
        text.contains("will be removed in Hermet 1.0.0")
            && text.contains("already has an assets/ folder")
            && !text.contains("Rename static/ to assets/"),
        "{text}"
    );
    // The same files without that folder, and then the plain way to move
    fs::rename(site.join("assets"), site.join("own")).unwrap();
    let text = builds();
    assert_eq!(served(&site), names(&["old.png", "also.png"]));
    assert!(
        text.contains("Rename static/ to assets/ and replace static_url! with asset_url!."),
        "{text}"
    );
    // Moved that way: the named one, under the URL it had
    let url = home();
    fs::rename(site.join("static"), site.join("assets")).unwrap();
    put(
        "src/pages/home.rs",
        &older.replace("static_url!", "asset_url!"),
    );
    let text = builds();
    assert!(!text.contains("deprecated"), "{text}");
    assert_eq!((served(&site), home()), (names(&["old.png"]), url));
    let _ = fs::remove_dir_all(&base);
}
