//! Build-time processing, called from a site's build.rs (plan chapters 11 and 14).
//!
//! Step 1 holds only what is needed to get one vertical slice working.
//! 1. Check wrangler.toml (Gate cache disabled, Shared Renderer cache enabled, compatibility_date)
//! 2. Check the roles given by HTML file names
//! 3. Extract the `<script>` from files under components/ into assets named with a hash of their contents
//! 4. Build a hash-only CSP from the SHA-256 of every `<style>` and asset
//! 5. Write the result to `$OUT_DIR/hermet_gen.rs` (read by `hermet::generated!()`)

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use hermet_syntax::{
    asset_name_ok, base64, check_comments, check_scripts, data_islands, hex, scope_file, sha256,
    site_css, static_kind, static_rel_ok, FixedKind, StaticKind,
};
use hermet_syntax::{fixed_kind, fixed_rel_ok};
// The rules of a Client Island's <script>, shared with every other reader of one
pub use hermet_syntax::client::check_script as check_client_script;
use hermet_syntax::client::{self, Later};
#[cfg(test)]
use hermet_syntax::client::{Loading, When};

pub mod assets;
pub mod credentials;
pub mod diag;
pub mod entry_point;
#[cfg(feature = "experimental-island-bundle")]
mod island_bundle;
pub mod json;
mod kept_build;
pub mod prerender;
pub mod service_worker;
pub mod target;
/// The TOML reader, for the CLI: the same one everywhere a `Cargo.toml` is read.
#[doc(hidden)]
pub use toml;

pub use diag::{Diagnostic, Severity};
/// The environment variable a build script takes the mode from (`HERMET_MODE`). The CLI sets it for the builds it starts.
pub use hermet_config::{CHECK_PREVIEW_ENV, MODE_ENV};

const PATCH_JS: &str = include_str!("../client/hermet-patch.js");

/// The file the configuration checks name inside hermet-build (never shown: [`rust_config_diagnostic`] turns it into
/// `cloudflare.rs`). The checks work on the Wrangler-shaped settings of one resolved mode.
const WRANGLER: &str = "wrangler.toml";

/// A diagnostic of the configuration checks, in the site's terms (`cloudflare.rs`).
///
/// The checks are written once, on the Wrangler-shaped settings of one resolved mode, and name an internal file. What they
/// report is said in the site's terms:
/// - the file is `cloudflare.rs`;
/// - a `wrangler.*` code becomes the `config.*` code of the same name (`deploy.*` codes are about the deploy, not the file,
///   and stay).
///
/// The text is not touched here: the checks build their messages in the site's terms.
///
/// Diagnostics about other files (templates, CSS, static files) pass through unchanged.
pub fn rust_config_diagnostic(mut d: Diagnostic) -> Diagnostic {
    if d.file != WRANGLER {
        return d;
    }
    d.file = CONFIG_RS.to_string();
    d.code = match d.code {
        "wrangler.unreadable" => "config.unreadable",
        "wrangler.assets_directory" => "config.assets_directory",
        "wrangler.assets_missing" => "config.assets_missing",
        "wrangler.assets_not_table" => "config.assets_not_table",
        "wrangler.assets_run_worker_first" => "config.assets_run_worker_first",
        "wrangler.bindings_shape" => "config.bindings_shape",
        "wrangler.binding_name_missing" => "config.binding_name_missing",
        "wrangler.binding_same_target" => "config.binding_same_target",
        "wrangler.binding_same_target_dev" => "config.binding_same_target_dev",
        "wrangler.cache_disabled" => "config.cache_disabled",
        "wrangler.gate_cache_enabled" => "config.gate_cache_enabled",
        "wrangler.shared_renderer_cache_disabled" => "config.shared_renderer_cache_disabled",
        "wrangler.cross_version_cache" => "config.cross_version_cache",
        "wrangler.version_binding" => "config.version_binding",
        "wrangler.compatibility_date_old" => "config.compatibility_date_old",
        "wrangler.compatibility_date_missing" => "config.compatibility_date_missing",
        "wrangler.disable_ctx_exports" => "config.disable_ctx_exports",
        other => other,
    };
    d
}

/// Says which mode a configuration diagnostic is in: the mode of the resolved environment it was found in (`default` has
/// no name). The checks see one environment's settings and cannot say.
fn in_mode(d: Diagnostic, env: &target::Resolved) -> Diagnostic {
    match &env.env {
        Some(mode) if d.file == WRANGLER => d.env(mode.clone()),
        _ => d,
    }
}

/// Creates one configuration diagnostic (see [`WRANGLER`]).
fn w(code: &'static str, key: impl Into<String>, message: impl Into<String>) -> Diagnostic {
    Diagnostic::new(code, WRANGLER, message).key(key)
}

/// Turns diagnostics into a list of messages.
fn texts(diagnostics: Vec<Diagnostic>) -> Vec<String> {
    diagnostics.iter().map(Diagnostic::config_text).collect()
}

/// Where a Worker site's Cloudflare configuration comes from.
#[derive(Clone, Copy)]
enum ConfigSource<'a> {
    /// One resolved environment from the site's Rust configuration: the text `hermet_config::Resolved::to_json` writes
    Resolved(&'a str),
    /// No configuration to check: the site's Rust configuration could not be evaluated (the caller reports that), or the
    /// package is not a Worker (native rendering). The checks of templates, CSS, static files and Client Island JS run all the same
    Unavailable,
}

/// The file a configuration diagnostic points at when the configuration is the site's Rust file.
pub const CONFIG_RS: &str = "cloudflare.rs";

/// Folder (relative to the site root) where a Worker build of a site configured in Rust writes the configuration of its
/// mode for Wrangler, as `<mode>.json`: the file to pass to Wrangler, since such a site has none of its own for Wrangler to
/// find (`npx wrangler dev --config .hermet/wrangler/dev.json`, run in the site folder). Static generation starts its local
/// Worker with the same file. Hermet itself never reads it back: every build and every command evaluates `cloudflare.rs`
/// again. A native build of the same package (a test, a generator binary) does not write it, as it does not write the
/// public directory. The files of other modes are left as they are (each is rewritten by the next build of its mode).
pub const WRANGLER_DIR: &str = ".hermet/wrangler";

/// Where the configuration for Wrangler of `mode` is written ([`WRANGLER_DIR`]).
pub fn wrangler_config_path(root: &Path, mode: &str) -> PathBuf {
    root.join(WRANGLER_DIR).join(format!("{mode}.json"))
}

/// The configuration for Wrangler of one resolved environment of a site configured in Rust: the text of
/// `.hermet/wrangler/<mode>.json`.
///
/// - The first line says where the file comes from (Wrangler reads `.json` files with comments).
/// - Wrangler reads `main`, the public directory and the watched paths relative to the file, so they are written relative
///   to `.hermet/wrangler/` (no path of this machine goes into the file).
/// - The build Wrangler runs (before it starts and when a watched path changes) is `hermet build --mode <mode>`: the mode
///   is in the command itself, so the rebuild is of this file's mode whatever `HERMET_MODE` the shell holds, and it rewrites
///   this same file. Wrangler runs it in the folder Wrangler was started in: the site folder.
pub fn wrangler_config(root: &Path, env: &target::Resolved) -> Result<String, String> {
    const UP: &str = "../../";
    let mode = env.env.as_deref().unwrap_or("default");
    let mut table = env.table.clone();
    let main = table
        .get("main")
        .and_then(|v| v.as_str())
        .ok_or("main is not set")?
        .to_string();
    table.insert(
        "main".to_string(),
        toml::Value::String(format!("{UP}{main}")),
    );
    if let Some(toml::Value::String(directory)) =
        table.get_mut("assets").and_then(|a| a.get_mut("directory"))
    {
        *directory = format!("{UP}{directory}");
    }
    // Two keys under `queues` are Hermet's own, and Wrangler has neither, so the file for Wrangler leaves them out:
    // the site's name for a queue it receives from (`consumer`, which the generated constants and hermet dev read),
    // and the queues a deploy removes the Worker from (`detached`)
    if let Some(queues) = table.get_mut("queues").and_then(|q| q.as_table_mut()) {
        queues.remove("detached");
        if let Some(toml::Value::Array(consumers)) = queues.get_mut("consumers") {
            for consumer in consumers.iter_mut().filter_map(|c| c.as_table_mut()) {
                consumer.remove("consumer");
            }
        }
    }
    // What a rebuild depends on: the sources, the public files, and the configuration and build settings themselves
    let watch: Vec<toml::Value> = [
        "src",
        "static",
        FIXED_DIR,
        CONFIG_RS,
        "build.rs",
        "Cargo.toml",
    ]
    .iter()
    .filter(|p| root.join(p).exists())
    .map(|p| toml::Value::String(format!("{UP}{p}")))
    .collect();
    let mut build = toml::Table::new();
    build.insert(
        "command".to_string(),
        toml::Value::String(format!("hermet build --mode {mode}")),
    );
    build.insert("watch_dir".to_string(), toml::Value::Array(watch));
    table.insert("build".to_string(), toml::Value::Table(build));
    Ok(format!("// Generated by Hermet from {CONFIG_RS} (mode {mode}). Do not edit this file: change {CONFIG_RS}.\n{}\n", target::to_json(&toml::Value::Table(table))))
}

/// The build script of a site configured in Rust (`cloudflare.rs`): `hermet_build::run_site(&site::site())`.
///
/// The mode comes from `HERMET_MODE` (`default` if unset), and only that mode's function is called. Cargo reruns the build
/// script when `HERMET_MODE` or a variable the configuration read through `ctx.require_env` changes
/// (`hermet_config::evaluate_in_build_script`); `cloudflare.rs` and the files it pulls in are sources of the build script itself.
/// The evaluated configuration is passed straight on as one resolved environment; no stored file is read.
pub fn run_site(site: &hermet_config::Site) {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    watch_sources(false);
    let resolved = hermet_config::evaluate_in_build_script(site)
        .unwrap_or_else(|e| panic!("hermet: {CONFIG_RS}: {}: {e}", e.code()));
    // The site's markdown! invocation can check the selected mode, even in a Wasm build
    // where the folder and render function are otherwise discarded.
    let prerender = resolved.build_command() == hermet_config::Build::prerender().command();
    println!(
        "cargo:rustc-env=HERMET_BUILD_PRERENDER={}",
        u8::from(prerender)
    );
    // For what the manifest renders before App::new (hermet::cached_app!), and for the site's tests
    if let Some(base) = resolved.base_path() {
        println!("cargo:rustc-env=HERMET_SITE_BASE_PATH={base}");
    }
    for line in hermet_classes_cfg(resolved.websockets(), resolved.revocation_record()) {
        println!("{line}");
    }
    let target_arch = std::env::var("CARGO_CFG_TARGET_ARCH").ok();
    build_site(&root, &out, &resolved, target_arch.as_deref())
        .unwrap_or_else(|problem| panic!("hermet: {problem}"));
}

/// The `cfg` under which the site's code has Hermet's two Durable Object classes for WebSocket routes
/// (`hermet::websocket_classes!(…)` writes them under it).
pub const WEBSOCKET_CLASSES_CFG: &str = "hermet_websocket_classes";

/// The `cfg` under which the site's code has the record's class alone (`hermet::websocket_classes!(…)` writes it
/// under this one too): a mode with `Worker::revocation_record` whose Worker does not export the rooms' class.
pub const REVOCATION_RECORD_CFG: &str = "hermet_revocation_record";

/// The lines a site's build script prints for a mode that says only a state of its WebSocket routes:
/// [`hermet_classes_cfg`] of that state and no setting for the record of revocations.
pub fn websocket_classes_cfg(state: Option<hermet_config::WebSockets>) -> Vec<String> {
    hermet_classes_cfg(state, None)
}

/// The lines a site's build script prints for [`WEBSOCKET_CLASSES_CFG`] and [`REVOCATION_RECORD_CFG`]: the names are
/// declared to the compiler in every build. The first is set in a mode whose Worker exports the two classes
/// (`WebSockets::Enabled`, `WebSockets::DisabledKeepData`); the second in a mode whose Worker exports the record
/// without the rooms (`RevocationRecord::Enabled` without those). In any other mode the site's code is compiled
/// without them: the Worker then exports no class of Hermet's and carries none of their code.
pub fn hermet_classes_cfg(
    websockets: Option<hermet_config::WebSockets>,
    revocation_record: Option<hermet_config::RevocationRecord>,
) -> Vec<String> {
    let mut lines = vec![
        format!("cargo:rustc-check-cfg=cfg({WEBSOCKET_CLASSES_CFG})"),
        format!("cargo:rustc-check-cfg=cfg({REVOCATION_RECORD_CFG})"),
    ];
    match hermet_config::hermet_classes(websockets, revocation_record) {
        [Some(true), _] => lines.push(format!("cargo:rustc-cfg={WEBSOCKET_CLASSES_CFG}")),
        [_, Some(true)] => lines.push(format!("cargo:rustc-cfg={REVOCATION_RECORD_CFG}")),
        _ => {}
    }
    lines
}

/// What [`run_site`] does once the mode is evaluated: checks the site, writes the generated code to `out`, and (in a Worker
/// build) writes the public files. Returns the resolved environment the checks ran on.
///
/// Whether the site has public files is decided here, from the site itself (files under `static/`, Client Island JS, a static
/// generation build), on every build: the resolved environment gets `assets.directory` exactly when it does. The caller does
/// not say, and the configuration cannot.
pub fn build_site(
    root: &Path,
    out: &Path,
    resolved: &hermet_config::Resolved,
    target_arch: Option<&str>,
) -> Result<target::Resolved, String> {
    let text = resolved.to_json();
    // `hermet check --full` on a site whose own checks found problems: it has listed them, and asks for the site's code to
    // be compiled all the same, so that what only the compiler finds comes in the same run. Nothing of a build is written
    if std::env::var(CHECK_ONLY_ENV).is_ok_and(|v| v == "1") {
        return check_only(root, out, &text);
    }
    let target = build(root, out, ConfigSource::Resolved(&text), target_arch)?
        .expect("a resolved configuration gives a resolved environment");
    // The configuration for Wrangler of this build's mode: only from a Worker build
    if writes_public(target_arch) {
        let file = wrangler_config_path(root, resolved.mode());
        let text = wrangler_config(root, &target)?;
        // Written only when it differs. Wrangler watches the file it was started with and rebuilds when it changes, and
        // that rebuild is this build: writing the same text again would start the next one, without end
        if fs::read_to_string(&file).ok().as_deref() != Some(text.as_str()) {
            fs::create_dir_all(file.parent().unwrap())
                .and_then(|_| fs::write(&file, text))
                .map_err(|e| format!("cannot write {}: {e}", file.display()))?;
        }
    }
    Ok(target)
}

/// The environment variable `hermet check --full` sets to `1` for its `cargo build` when the site's own checks found
/// problems. The build script then stops for nothing the command has already listed, and writes only what the site's code
/// needs to be compiled, to `OUT_DIR`: no public file and no configuration for Wrangler, so the pages and files of the
/// last build stay as they are. Only a check reads it: nothing made this way is a Worker. Cargo runs the build script
/// again when the value changes ([`watch_sources`]), so the build after it starts from the site as it is.
pub const CHECK_ONLY_ENV: &str = "HERMET_CHECK_ONLY";

/// What `hermet::generated!()` reads when the site's own checks found problems and only its code is checked.
const GENERATED_FOR_CHECK: &str = "::hermet::Generated { head: \"\", csp: \"\", form_redirects: &[], fixed_files: &[], public_origin: None, base_path: \"\", page_scripts: &[], files: &[], html_key: \"\", websocket_classes: None, page_styles: &[], lazy_head: None }";

/// The build script under [`CHECK_ONLY_ENV`]: writes `hermet_gen.rs` and the constants of the bindings, and nothing else.
/// The mode being compiled may have no problem itself (the command lists every mode, and the compiler takes one): then
/// the generated code is the site's. With problems, `hermet::generated!()` gets nothing in it. A site whose configuration
/// could not be read into an environment stops with its problems, as without the variable.
fn check_only(root: &Path, out: &Path, config: &str) -> Result<target::Resolved, String> {
    let mut resolved = None;
    let code = match try_generate_parts_into(
        root,
        Site::Worker,
        ConfigSource::Resolved(config),
        &mut resolved,
    ) {
        Ok(parts) => parts.code,
        Err(problems) if resolved.is_none() => return Err(problems_text(&problems)),
        Err(_) => GENERATED_FOR_CHECK.to_string(),
    };
    let target = resolved.expect("a resolved configuration gives a resolved environment");
    // Nothing is said of assets/: a check of this kind leaves the files of the last build as they are
    write_generated(out, &code, &[], "")?;
    fs::write(out.join(BINDINGS_RS), bindings_code(&target))
        .map_err(|e| format!("cannot write {BINDINGS_RS}: {e}"))?;
    Ok(target)
}

/// Where Cloudflare Web Analytics' script is served from: the one host `Config::web_analytics()` adds to `script-src`.
pub const WEB_ANALYTICS_SCRIPT_HOST: &str = "https://static.cloudflareinsights.com";

/// The three files in `$OUT_DIR` that `hermet::generated!()` reads: the generated code, the URLs of the JS and CSS files
/// this build writes to the public directory, one per line ([`hermet_syntax::PUBLIC_FILES_SECTION`]), and what is known
/// of `assets/` before the site is compiled ([`assets::section`]; empty on a site that does not use the folder).
fn write_generated(
    out: &Path,
    code: &str,
    public_files: &[&str],
    assets: &str,
) -> Result<(), String> {
    let list: String = public_files.iter().map(|url| format!("{url}\n")).collect();
    for (name, text) in [
        ("hermet_gen.rs", code),
        ("hermet_public_files", &list),
        ("hermet_assets", assets),
    ] {
        fs::write(out.join(name), text).map_err(|e| format!("cannot write {name}: {e}"))?;
    }
    Ok(())
}

/// The file in `$OUT_DIR` that `hermet::bindings!()` reads.
const BINDINGS_RS: &str = "hermet_bindings.rs";

/// The typed constants of a resolved environment's storage, email, Rate Limiting, queue, Durable Object and Workers AI bindings, as Rust source: one `pub const NAME: hermet::D1`
/// (`Kv`, `R2`, `Email`, `RateLimit`, `Queue<…>`, `DurableObject`, `Ai`) per binding, in name order. Only the name and the kind go in: what the binding connects to (the database,
/// the namespace, the bucket) is the mode's business and never reaches the site's code.
///
/// After them, one `pub const NAME: hermet::Consumer<…>` per queue the Worker receives from (`triggers::queue`). This one
/// holds the queue's name in the mode being built: a batch arrives under the queue's name and under no binding, so the
/// Worker finds the consumer by it.
///
/// The type of a queue's messages is not known here: it is written as the alias that `hermet::bindings!` makes for the
/// type the site gives the queue. One queue has one alias, whichever constants name it: the first binding that sends to
/// it, or its consumer where the site only receives. That is what gives the two ends the same type. A dead letter queue
/// is not tied to the queues whose messages it receives.
///
/// Binding names are checked when the configuration is evaluated (a letter or `_` first, then letters, digits and `_`, and
/// no name twice), so each is a Rust identifier here, with `r#` for the ones that are keywords, except five names that
/// cannot be one in any spelling (`_`, `self`, `Self`, `crate`, `super`): those get no constant and a comment instead.
pub fn bindings_code(env: &target::Resolved) -> String {
    let mut constants: Vec<(String, &str)> = Vec::new();
    // `send_email` and `ratelimits` keep the binding's name under `name` (Wrangler's shape)
    for (key, name_key, kind) in [
        ("d1_databases", "binding", "D1"),
        ("kv_namespaces", "binding", "Kv"),
        ("r2_buckets", "binding", "R2"),
        ("send_email", "name", "Email"),
        ("ratelimits", "name", "RateLimit"),
    ] {
        for item in env
            .table
            .get(key)
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
        {
            if let Some(name) = item.get(name_key).and_then(|v| v.as_str()) {
                constants.push((name.to_string(), kind));
            }
        }
    }
    let mut producers = env.queue_producers();
    producers.sort();
    constants.extend(
        producers
            .iter()
            .map(|(binding, _)| (binding.clone(), "Queue")),
    );
    // The site's own classes only: the two bindings of Hermet's classes for WebSocket routes are Hermet's to call
    constants.extend(
        env.durable_object_bindings()
            .into_iter()
            .filter(|(_, class)| !hermet_config::is_websocket_class(class))
            .map(|(binding, _)| (binding, "DurableObject")),
    );
    constants.extend(env.ai_binding().map(|binding| (binding, "Ai")));
    constants.extend(env.images_binding().map(|binding| (binding, "Images")));
    constants.extend(env.assets_binding().map(|binding| (binding, "Assets")));
    constants.sort();
    let mut code = String::from("// Generated by hermet-build from cloudflare.rs. Do not edit.\n");
    // The five names that cannot be an identifier even as r#… (`_` alone is not an identifier at all). The site's code
    // can still name such a binding with a plain string (a queue's with `Queue::binding`)
    let no_constant = |name: &str| ["_", "self", "Self", "crate", "super"].contains(&name);
    let sender_of = |queue: &str| {
        producers
            .iter()
            .find(|(binding, q)| q == queue && !no_constant(binding))
            .map(|(binding, _)| binding.as_str())
    };
    // On a line of its own: rustc shows that line when the site has not said the type, so what to write stands on it
    let message = |alias: &str, kind: &str| {
        format!(
            "\n    r#{alias} // from hermet::bindings! {{ {alias}: {kind}<crate::YourMessage> }}\n"
        )
    };
    for (name, kind) in constants {
        if no_constant(&name) {
            code.push_str(&format!("// The {kind} binding `{name}` has no constant: the name cannot be a Rust identifier.\n"));
            continue;
        }
        if kind == "Queue" {
            let queue = producers
                .iter()
                .find(|(binding, _)| *binding == name)
                .map_or("", |(_, queue)| queue);
            let alias = sender_of(queue).unwrap_or(&name);
            code.push_str(&format!(
                "/// The binding `{name}`, which sends to a queue.\n#[allow(non_upper_case_globals)]\npub const r#{name}: ::hermet::Queue<{}> = ::hermet::Queue::binding({name:?});\n",
                message(alias, "Queue")
            ));
            continue;
        }
        // A binding name need not be upper case (`my_db`); the constant keeps the name as it is written in cloudflare.rs
        code.push_str(&format!("/// The {kind} binding `{name}`.\n#[allow(non_upper_case_globals)]\npub const r#{name}: ::hermet::{kind} = ::hermet::{kind}::binding({name:?});\n"));
    }
    // The configuration refuses a consumer's name that cannot be an identifier, and one that is a binding's name too
    let mut consumers = env.queue_consumers();
    consumers.sort_by(|a, b| a.consumer.cmp(&b.consumer));
    for c in consumers {
        let (alias, kind) = sender_of(&c.queue)
            .map_or((c.consumer.as_str(), "Consumer"), |binding| {
                (binding, "Queue")
            });
        code.push_str(&format!(
            "/// The queue the Worker receives from as `{0}` (`{1}` in this mode).\n#[allow(non_upper_case_globals)]\npub const r#{0}: ::hermet::Consumer<{2}> = ::hermet::Consumer::of({0:?}, {1:?});\n",
            c.consumer,
            c.queue,
            message(alias, kind)
        ));
    }
    code
}

/// The body of the build scripts. `Err` is the message to stop the build with.
fn build(
    root: &Path,
    out: &Path,
    config: ConfigSource,
    target_arch: Option<&str>,
) -> Result<Option<target::Resolved>, String> {
    // Which of the two folders are there, looked at once, before their files are read (written down below: PUBLIC_BUILT_WITH)
    let folders = public_folders(root);
    // Check and generate only once (the code, static/public assets, font CSS, and Client Island JS served from Static Assets
    // come from the same result)
    let (parts, resolved) = try_generate_parts(root, Site::Worker, config)
        .map_err(|problems| problems_text(&problems))?;
    let font_css = parts.font_css.map(|css| (font_css_url(&css), css));
    let public_files: Vec<&str> = parts
        .island_js
        .iter()
        .map(|(url, _)| url)
        .chain(font_css.iter().map(|(url, _)| url))
        .map(String::as_str)
        .collect();
    write_generated(out, &parts.code, &public_files, &parts.assets)?;
    // The files of assets/ that the CSS names, one by one: the folder is not watched, so that a file nobody names
    // compiles nothing again. Cargo watches the ones asset_url! names by itself (include_bytes!)
    if !parts.assets.is_empty() {
        for file in &parts.statics {
            println!("cargo:rerun-if-changed={}/{}", assets::ASSETS_DIR, file.rel);
        }
    }
    // The typed constants of the storage bindings (read by `hermet::bindings!()`): from the Rust configuration. Without a
    // configuration the file is still there (so the macro never fails on a missing file), and empty
    let bindings = match (&config, &resolved) {
        (ConfigSource::Resolved(_), Some(env)) => bindings_code(env),
        _ => "// No configuration was evaluated: no binding constants are generated.\n".to_string(),
    };
    fs::write(out.join(BINDINGS_RS), bindings)
        .map_err(|e| format!("cannot write {BINDINGS_RS}: {e}"))?;
    // Write to the public directory (.hermet/public) only in a Worker (wasm32) build (2026-11-22, proposal 3 in learn-workers-rs's
    // findings notes). If the same package has a static generation executable or native cargo tests, this function also runs in those builds.
    // Previously it cleared and rewrote the public directory every time, so the pages just generated were deleted
    if !writes_public(target_arch) {
        return Ok(resolved);
    }
    watch_rebuild_stamp(root);
    let base_path = resolved.as_ref().map_or("", |env| env.base_path.as_str());
    let contents = public_contents(&parts.statics, &parts.fixed, &public_files, base_path);
    forget_public_contents(root)?;
    // Write the public files to .hermet/public/ (served by Static Assets): static/ under hashed names, public/ under their own names.
    // On a site with assets/, the files its CSS names. The ones its Rust names are known, and written, once it is compiled (assets::publish)
    write_static(root, &parts.statics, &parts.fixed, base_path).map_err(|e| {
        format!(
            "cannot write the {}/ and {FIXED_DIR}/ files: {e}",
            assets::folder(root)
        )
    })?;
    fs::write(root.join(PUBLIC_BUILT_WITH), &folders)
        .map_err(|e| format!("cannot write {PUBLIC_BUILT_WITH}: {e}"))?;
    write_base_path(root, base_path)
        .map_err(|e| format!("cannot write {PUBLIC_BASE_PATH}: {e}"))?;
    // If @font-face is configured to go in a separate file, write that too
    if let Some((url, css)) = font_css {
        let to = root.join(PUBLIC_DIR).join(url.trim_start_matches('/'));
        fs::create_dir_all(to.parent().unwrap())
            .and_then(|_| fs::write(&to, css))
            .map_err(|e| format!("cannot write the font CSS: {e}"))?;
        if parts.statics.is_empty() {
            return Err(format!(
                "a separate font CSS file requires fonts under {}/",
                assets::folder(root)
            ));
        }
    }
    // Write the Client Island JS so it is served from Static Assets (the default since 2026-11-21; plan 9.2).
    // (Not written in a native build, which already returned above)
    write_island_js(root, &parts.island_js, base_path)
        .map_err(|e| format!("cannot write the Client Island JS: {e}"))?;
    watch_public_contents(root, &contents)?;
    Ok(resolved)
}

/// Writes the Client Island JS (`/assets/<name>.<hash>.js`) to `.hermet/public/` and adds a `/assets/*` line to `_headers`
/// (one-year cache, nosniff). Static Assets serves it before the Gate (the Gate does not return JS; since 2026-11-21, plan 9.2).
/// The name contains a hash, so the URL changes when the contents change.
fn write_island_js(
    root: &Path,
    files: &[(String, String)],
    base_path: &str,
) -> std::io::Result<()> {
    if files.is_empty() {
        return Ok(());
    }
    let public = root.join(PUBLIC_DIR);
    for (path, body) in files {
        let to = public.join(path.trim_start_matches('/'));
        fs::create_dir_all(to.parent().unwrap())?;
        fs::write(to, body)?;
    }
    let headers = public.join("_headers");
    let mut text = fs::read_to_string(&headers).unwrap_or_default();
    // A rule names a URL as the browser asks for it
    text.push_str(base_path);
    text.push_str(prerender::ASSETS_RULE);
    fs::write(headers, text)
}

/// A public file (one file in `static/`, or one the site names in `assets/`). Plan 11.2.
#[derive(Debug, Clone)]
pub struct StaticFile {
    /// Path relative to the folder (`fonts/serif-1.woff2`)
    pub rel: String,
    /// Served path (`/static/fonts/serif-1.3fa9c1e20b7d4a55.woff2`)
    pub url: String,
    pub kind: StaticKind,
    pub bytes: Vec<u8>,
}

/// The site folder whose files are served under their own names (`public/favicon.ico` at `/favicon.ico`).
pub const FIXED_DIR: &str = "public";

/// How many files `public/` may hold. Each file other than SVG and XML takes one `_headers` rule, and Cloudflare reads 100 rules
/// (statically generated pages take rules from the same 100).
pub const FIXED_MAX_FILES: usize = 30;

/// A file served under its own name (one file in `public/`).
#[derive(Debug, Clone)]
pub struct FixedFile {
    /// Path relative to `public/` (`icons/app-192.png`)
    pub rel: String,
    /// Served path (`/icons/app-192.png`)
    pub url: String,
    pub kind: FixedKind,
    pub bytes: Vec<u8>,
}

/// How to install the worker-build Hermet has verified (from commit `123b3a7` of workers-rs PR #1079).
/// worker-build 0.9.0 from crates.io has the same version number but does not emit the named entry point (Shared Renderer).
pub const WORKER_BUILD_INSTALL: &str = "cargo install --git https://github.com/cloudflare/workers-rs --rev 123b3a7023db1cea8768c93561eb459d6f273bf0 worker-build --locked";

/// The worker-build commit Hermet has verified (workers-rs PR #1079).
pub const WORKER_BUILD_REV: &str = "123b3a7023db1cea8768c93561eb459d6f273bf0";

/// Where the worker-build that actually runs was installed from ([`worker_build_source`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerBuildSource {
    /// Installed from the commit Hermet has verified
    Verified,
    /// Known incompatible: installed from crates.io (same version number 0.9.0, but does not emit the Shared Renderer entry point)
    Incompatible(String),
    /// Cannot be determined (no record, the executable cannot be tied to a record, installed from another commit, etc.). The reason
    Unverified(String),
}

/// Detects a known-incompatible worker-build (2026-11-22; "pitfall" 4 in learn-workers-rs's findings notes).
/// worker-build 0.9.0 from crates.io has the same version number as the verified one but does not emit the Shared Renderer entry point, so the version number alone cannot tell them apart.
///
/// Looks at the first `worker-build` found on the same PATH as child processes (the one that actually runs) and the record cargo wrote when it installed
/// that executable (`<root>/.crates2.json`, next to the executable's folder `<root>/bin`). cargo writes executables installed with `cargo install` and
/// this record under the same root, so the install source is trusted only when the record is under the same root and lists that executable's name.
/// The built JS output is not read (an earlier version did, but that meant maintaining our own JS tokenizing and ES module resolution, so it was dropped).
pub fn worker_build_source() -> WorkerBuildSource {
    worker_build_check("worker-build", Path::new(".")).1
}

/// Resolves the first word of the build command (`worker-build`, or `/path/to/worker-build`) to the executable that will actually run, and looks up its install source.
/// Returns (absolute path of the executable to run, install source). The build runs this path (so what was checked is what runs.
/// 2026-11-22, fixed in review. Previously the install source was looked up on PATH by us while the OS chose what to run, so a non-executable file earlier
/// on PATH made us check a different file's install source). `cwd` is the base for resolving a command with a path.
pub fn worker_build_check(program: &str, cwd: &Path) -> (Option<PathBuf>, WorkerBuildSource) {
    match resolve_program(program, cwd) {
        Some(bin) => {
            let source = worker_build_source_at(&bin);
            (Some(bin), source)
        }
        None => (
            None,
            WorkerBuildSource::Unverified(format!(
                "{program} not found (check PATH and execute permission)"
            )),
        ),
    }
}

/// The worker-build version number Hermet has verified (the install source is checked too; [`verify_worker_build`]).
pub const WORKER_BUILD_VERSION: &str = "0.9.0";

/// Result of [`verify_worker_build`].
#[derive(Debug)]
pub struct WorkerBuildTool {
    /// Absolute path of the executable that may be run (only when there is no problem; warnings are allowed)
    pub bin: Option<PathBuf>,
    /// Problems and warnings (codes: tool.worker_build_missing, version, incompatible, unverified)
    pub problems: Vec<Diagnostic>,
}

/// Resolves the worker-build started by the build (`program` is the first word of the build command: `worker-build` or a path) to the executable that will
/// actually run, and checks that executable's version number (`--version`) and install source ([`worker_build_source_at`]). `cwd` is the working directory
/// of the build's child process (the site folder). `hermet check --deploy`, `hermet deploy`, and static generation ([`prerender::generate`])
/// all use this same function (2026-11-22, fixed in review. Previously the CLI checked the version of the worker-build on PATH, while static generation only
/// checked the install source of the executable the site named, so what was checked and what ran could differ).
pub fn verify_worker_build(program: &str, cwd: &Path) -> WorkerBuildTool {
    let problem = |code: &'static str, message: String| {
        Diagnostic::new(code, "worker-build", message).fix(WORKER_BUILD_INSTALL)
    };
    let (bin, source) = worker_build_check(program, cwd);
    let Some(bin) = bin else {
        return WorkerBuildTool {
            bin: None,
            problems: vec![problem(
                "tool.worker_build_missing",
                format!("{program} not found (check PATH and execute permission)"),
            )],
        };
    };
    let version = match credentials::command(&bin).arg("--version").output() {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).trim().to_string(),
        // Even if it seems to print a version, do not pass it when the exit code is a failure (2026-11-22, fixed in review)
        Ok(out) => {
            return WorkerBuildTool {
                bin: None,
                problems: vec![problem(
                    "tool.worker_build_version",
                    format!("{} --version failed ({})", bin.display(), out.status),
                )],
            }
        }
        Err(e) => {
            return WorkerBuildTool {
                bin: None,
                problems: vec![problem(
                    "tool.worker_build_missing",
                    format!("cannot start {}: {e}", bin.display()),
                )],
            }
        }
    };
    if !(version == WORKER_BUILD_VERSION || version.ends_with(&format!(" {WORKER_BUILD_VERSION}")))
    {
        return WorkerBuildTool {
            bin: None,
            problems: vec![problem(
                "tool.worker_build_version",
                format!(
                    "{} is version {version}. Hermet is verified with {WORKER_BUILD_VERSION}",
                    bin.display()
                ),
            )],
        };
    }
    match source {
        WorkerBuildSource::Verified => WorkerBuildTool {
            bin: Some(bin),
            problems: Vec::new(),
        },
        WorkerBuildSource::Incompatible(why) => WorkerBuildTool {
            bin: None,
            problems: vec![problem("tool.worker_build_incompatible", why)],
        },
        WorkerBuildSource::Unverified(why) => WorkerBuildTool {
            bin: Some(bin),
            problems: vec![problem(
                "tool.worker_build_unverified",
                format!("cannot verify where worker-build was installed from ({why})"),
            )
            .warning()],
        },
    }
}

/// Whether the first word of the build command is worker-build (`worker-build`, `/path/to/worker-build`, `worker-build.exe` on Windows).
pub fn is_worker_build(program: &str) -> bool {
    Path::new(program)
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| {
            n == "worker-build" || (cfg!(windows) && n.eq_ignore_ascii_case("worker-build.exe"))
        })
}

/// The body of [`worker_build_source`]. `bin` is the worker-build executable that will run.
pub fn worker_build_source_at(bin: &Path) -> WorkerBuildSource {
    let unverified =
        |why: String| WorkerBuildSource::Unverified(format!("{}: {why}", bin.display()));
    let bin = fs::canonicalize(bin).unwrap_or_else(|_| bin.to_path_buf());
    let Some(root) = bin
        .parent()
        .filter(|d| d.file_name().is_some_and(|n| n == "bin"))
        .and_then(Path::parent)
    else {
        return unverified("it is not in a cargo install location (<root>/bin), so it cannot be matched to an install record".to_string());
    };
    // Let cargo read its own record (cargo install --list --root <root>), but only when cargo's records (.crates.toml and .crates2.json)
    // already exist under that root. Given a root without records, cargo writes empty records (verified 2026-11-22), so this avoids
    // creating files elsewhere (/usr/local, etc.) when we only mean to look up the install source
    if !(root.join(".crates.toml").is_file() && root.join(".crates2.json").is_file()) {
        return unverified(format!("{} has no cargo install record (it does not seem to have been installed with cargo install)", root.display()));
    }
    let listed = credentials::command("cargo")
        .args(["install", "--list", "--root"])
        .arg(root)
        .output();
    let text = match listed {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).into_owned(),
        Ok(out) => {
            return unverified(format!(
                "cargo install --list failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ))
        }
        Err(e) => return unverified(cargo_start_problem("list what cargo installed", &e)),
    };
    let name = bin
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("worker-build")
        .trim_end_matches(".exe")
        .to_string();
    classify_install_list(&text, &name).unwrap_or_else(|why| unverified(why))
}

/// Finds the package that installed the executable `bin_name` in the output of `cargo install --list`, and classifies it by install source.
/// Output format: a line `<package> v<version>[ (<source>)]:` followed by indented executable names. Packages installed from crates.io have no source.
fn classify_install_list(text: &str, bin_name: &str) -> Result<WorkerBuildSource, String> {
    let mut owner: Option<&str> = None;
    let mut current: Option<&str> = None;
    for line in text.lines() {
        if line.starts_with(char::is_whitespace) {
            if line.trim().trim_end_matches(".exe") == bin_name && current.is_some() {
                if owner.is_some() {
                    return Err(
                        "the install record lists several executables with the same name"
                            .to_string(),
                    );
                }
                owner = current;
            }
        } else if !line.trim().is_empty() {
            current = Some(line.trim().trim_end_matches(':'));
        }
    }
    let Some(head) = owner else {
        return Err("the cargo install record does not list this executable".to_string());
    };
    if !head.starts_with("worker-build ") {
        return Err(format!(
            "it is an executable named worker-build from a different package ({head})"
        ));
    }
    Ok(match head.split_once(" (") {
        None => WorkerBuildSource::Incompatible(format!(
            "this worker-build was installed from crates.io ({head}). Hermet is verified with the one installed from workers-rs commit {} (0.9.0 on crates.io has the same version number but does not emit the Shared Renderer entrypoint)",
            &WORKER_BUILD_REV[..7]
        )),
        Some((_, source)) if is_verified_source(source.trim_end_matches(')')) => WorkerBuildSource::Verified,
        Some(_) => return Err(format!("it was not installed from the commit Hermet is verified with ({}) ({head})", &WORKER_BUILD_REV[..7])),
    })
}

/// Whether a cargo install --list source is the one Hermet has verified (commit WORKER_BUILD_REV of the workers-rs repository).
/// The URL is compared up to the end of the repository name and the commit up to a delimiter (so `workers-rs-fork` and `rev=123b3a7…x` do not pass).
fn is_verified_source(source: &str) -> bool {
    let (url, rest) = source.split_at(source.find(['?', '#']).unwrap_or(source.len()));
    if !matches!(
        url,
        "https://github.com/cloudflare/workers-rs" | "https://github.com/cloudflare/workers-rs.git"
    ) {
        return false;
    }
    let query = rest
        .strip_prefix('?')
        .map(|q| q.split('#').next().unwrap_or(""))
        .unwrap_or("");
    query
        .split('&')
        .any(|kv| kv == format!("rev={WORKER_BUILD_REV}"))
}

/// Finds an executable by the same rules the OS uses to start a program. With a path (containing `/`), that path relative to `cwd`; otherwise
/// PATH from the front. On Unix, only regular files with execute permission (the OS skips files without permission and runs the next one).
/// `.exe` is appended only on Windows. `cwd` is the working directory of the child process being started: relative directories in PATH (an empty entry
/// means "the current directory") are also resolved against it (2026-11-22, fixed in review. Previously it could not find what the child process would run).
pub fn resolve_program(program: &str, cwd: &Path) -> Option<PathBuf> {
    resolve_program_in(program, cwd, std::env::var_os("PATH"))
}

fn resolve_program_in(
    program: &str,
    cwd: &Path,
    path: Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    if program.contains('/') || (cfg!(windows) && program.contains('\\')) {
        let p = cwd.join(program);
        return is_executable(&p).then(|| std::path::absolute(&p).unwrap_or(p));
    }
    let path = path?;
    std::env::split_paths(&path)
        .map(|d| if d.is_absolute() { d } else { cwd.join(d) })
        .flat_map(|d| {
            let mut v = vec![d.join(program)];
            if cfg!(windows) && Path::new(program).extension().is_none() {
                v.push(d.join(format!("{program}.exe")));
            }
            v
        })
        .find(|p| is_executable(p))
        .map(|p| std::path::absolute(&p).unwrap_or(p))
}

fn is_executable(p: &Path) -> bool {
    let Ok(m) = fs::metadata(p) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        m.is_file() && m.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        m.is_file()
    }
}

/// Directory served by Static Assets (relative to the site root). Must match `[assets] directory` in wrangler.toml.
pub const PUBLIC_DIR: &str = ".hermet/public";

/// Formats the serving path of a static file from its already-computed SHA-256 digest (exact format of `hermet_syntax::static_url`).
fn static_url_from_hash(rel: &str, hash: &[u8; 32]) -> String {
    let (stem, ext) = rel.rsplit_once('.').unwrap_or((rel, ""));
    format!(
        "/static/{stem}.{}.{}",
        &hex(hash)[..16],
        ext.to_ascii_lowercase()
    )
}

/// Why a file cannot be served from `static/` or `assets/` (`folder`), by its path in the folder. `None` if it can.
fn static_problem(folder: &str, rel: &str) -> Option<String> {
    if !static_rel_ok(rel) {
        return Some(format!("{folder}/{rel}: names may contain only alphanumeric characters, -, _, and ., and must not start with ."));
    }
    if static_kind(rel).is_none() {
        return Some(format!("{folder}/{rel}: only images (png, jpg, webp, avif, gif, ico, svg) and fonts (woff2, woff) are allowed (nothing that could act as a document on the same site, such as HTML; for SVG, Hermet adds a dedicated CSP)"));
    }
    // The SVG rule (/*.svg) is case-sensitive, so it does not match .SVG
    if rel.to_ascii_lowercase().ends_with(".svg") && !rel.ends_with(".svg") {
        return Some(format!("{folder}/{rel}: use a lowercase .svg extension (otherwise the CSP rule for SVG does not match)"));
    }
    None
}

fn collect_static_with_hashes(root: &Path) -> Result<Vec<(StaticFile, [u8; 32])>, String> {
    #[cfg(test)]
    build_counters::inc_static_read_pass();
    let dir = root.join("static");
    let mut problems = Vec::new();
    let paths = collect_folder(&dir, "static", &mut problems)?;
    let mut files = Vec::new();
    for path in paths {
        let rel = path
            .strip_prefix(&dir)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if let Some(problem) = static_problem("static", &rel) {
            problems.push(problem);
            continue;
        }
        let (kind, _) = static_kind(&rel).expect("checked by static_problem");
        let bytes = fs::read(&path).map_err(|e| format!("cannot read static/{rel}: {e}"))?;
        let hash = sha256(&bytes);
        #[cfg(test)]
        build_counters::inc_static_sha256();
        files.push((
            StaticFile {
                url: static_url_from_hash(&rel, &hash),
                rel,
                kind,
                bytes,
            },
            hash,
        ));
    }
    if !problems.is_empty() {
        return Err(problems.join("\n"));
    }
    Ok(files)
}

/// Reads `static/`. Only images and fonts, served without authentication, may be placed there (`static_kind`). Other kinds or disallowed names are errors.
/// Empty if there is no `static/`.
///
/// Symbolic links are rejected, both `static/` itself and anything inside it (2026-11-19, fixed after review feedback).
/// Following links could serve files outside `static/` (such as members-only images) as public files without authentication.
/// This keeps "only what is actually placed in `static/` is public" from being broken by how files are laid out.
pub fn collect_static(root: &Path) -> Result<Vec<StaticFile>, String> {
    Ok(collect_static_with_hashes(root)?
        .into_iter()
        .map(|(file, _)| file)
        .collect())
}

/// Reads `public/`: files served under their own names, without authentication (`public/favicon.ico` at `/favicon.ico`).
/// Empty if there is no `public/`.
///
/// - Kinds: images, a web app manifest, plain text and XML ([`fixed_kind`]). Nothing that the browser would open as a page or run
///   (HTML, JS, CSS), and no file without an extension, so `_headers` and `_redirects` cannot be placed from here
/// - Names as in `static/`, and the first folder may be `.well-known`. Not under the folders Hermet writes (`assets`, `static`, `__hermet`)
/// - No symbolic links, as in `static/` (a link could serve a file from outside the folder)
/// - At most [`FIXED_MAX_FILES`] files
pub fn collect_fixed(root: &Path) -> Result<Vec<FixedFile>, String> {
    #[cfg(test)]
    build_counters::inc_public_read_pass();
    let dir = root.join(FIXED_DIR);
    let mut problems = Vec::new();
    let paths = collect_folder(&dir, FIXED_DIR, &mut problems)?;
    let mut files = Vec::new();
    for path in paths {
        let rel = path
            .strip_prefix(&dir)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if !fixed_rel_ok(&rel) {
            problems.push(format!("{FIXED_DIR}/{rel}: names may contain only alphanumeric characters, -, _, and ., must not start with . (except the folder .well-known), must not be under assets/, static/ or __hermet/ (Hermet writes there), and must not start with _worker.js (the upload of public files stops on it)"));
            continue;
        }
        let Some(kind) = fixed_kind(&rel) else {
            problems.push(format!("{FIXED_DIR}/{rel}: only images (png, jpg, jpeg, webp, avif, gif, ico, svg), a web app manifest (webmanifest), text (txt) and XML (xml) are allowed, with a lowercase extension (nothing a browser opens as a page or runs, such as HTML, JS or CSS; fonts go in assets/)"));
            continue;
        };
        let bytes = fs::read(&path).map_err(|e| format!("cannot read {FIXED_DIR}/{rel}: {e}"))?;
        // A .txt is served as text/plain; charset=utf-8 (fixed_rule), so it must be UTF-8: in another encoding
        // (Shift_JIS, Windows-1252) every reader would be told the wrong one
        if kind == FixedKind::Text {
            if let Err(e) = std::str::from_utf8(&bytes) {
                problems.push(format!("{FIXED_DIR}/{rel}: the file is not UTF-8 (the first byte that is not is at offset {}). It is served as text/plain; charset=utf-8, so save it as UTF-8", e.valid_up_to()));
                continue;
            }
        }
        files.push(FixedFile {
            url: format!("/{rel}"),
            rel,
            kind,
            bytes,
        });
    }
    if files.len() > FIXED_MAX_FILES {
        problems.push(format!("{FIXED_DIR}/: {} files, and at most {FIXED_MAX_FILES} are allowed (each takes a _headers rule, of which Cloudflare reads 100). Files that need no fixed URL go in assets/", files.len()));
    }
    if !problems.is_empty() {
        return Err(problems.join("\n"));
    }
    Ok(files)
}

/// The regular files under the site folder `dir` (called `label` in messages), sorted, without following links. Empty if there is no such folder.
/// The folder itself being a symbolic link stops; links and other non-files inside are added to `problems`.
fn collect_folder(
    dir: &Path,
    label: &str,
    problems: &mut Vec<String>,
) -> Result<Vec<PathBuf>, String> {
    match fs::symlink_metadata(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("cannot read {label}/: {e}")),
        Ok(m) if m.file_type().is_symlink() => {
            return Err(format!("{label}/ is a symbolic link. Put public files in {label}/ itself (the link target would be served without authentication)"))
        }
        Ok(m) if !m.is_dir() => return Ok(Vec::new()),
        Ok(_) => {}
    }
    let mut paths = Vec::new();
    collect_all(dir, dir, label, &mut paths, problems).map_err(|e| e.to_string())?;
    paths.sort();
    Ok(paths)
}

/// Collects the regular files in a folder of public files without following links. Symbolic links, and anything that is neither a file nor a folder, are returned as problems.
fn collect_all(
    base: &Path,
    dir: &Path,
    label: &str,
    out: &mut Vec<PathBuf>,
    problems: &mut Vec<String>,
) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        // DirEntry::file_type does not follow links
        let kind = entry.file_type()?;
        let rel = path
            .strip_prefix(base)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        if kind.is_symlink() {
            problems.push(format!("{label}/{rel}: symbolic links are not allowed. Put the file itself in {label}/ (the link target would be served without authentication)"));
        } else if kind.is_dir() {
            collect_all(base, &path, label, out, problems)?;
        } else if kind.is_file() {
            out.push(path);
        } else {
            problems.push(format!("{label}/{rel}: not a regular file"));
        }
    }
    Ok(())
}

/// Writes the public files to `.hermet/public/`. Removes the previous contents first (so deleted files are not left behind and served).
/// Static Assets does not go through the Gate, so the headers are set in `_headers`:
/// - `static/` files (`files`): a one-year cache because the names contain a hash, plus nosniff
/// - `public/` files (`fixed`): written under their own names. No cache line (the name does not change with the content, so the
///   browser asks again each time; Static Assets answers with an ETag). nosniff, by one rule per file
/// - SVG and XML, from either folder: the SVG rule and the XML rule (a CSP and nosniff), one rule each for any number of files
pub fn write_static(
    root: &Path,
    files: &[StaticFile],
    fixed: &[FixedFile],
    base_path: &str,
) -> std::io::Result<()> {
    let public = root.join(PUBLIC_DIR);
    if public.exists() {
        fs::remove_dir_all(&public)?;
    }
    if files.is_empty() && fixed.is_empty() {
        return Ok(());
    }
    let mut headers = String::new();
    for f in files {
        let to = public.join(f.url.trim_start_matches('/'));
        fs::create_dir_all(to.parent().unwrap())?;
        fs::write(to, &f.bytes)?;
    }
    if !files.is_empty() {
        headers.push_str(base_path);
        headers.push_str(assets::HEADERS_RULE);
    }
    for f in fixed {
        let to = public.join(&f.rel);
        fs::create_dir_all(to.parent().unwrap())?;
        fs::write(to, &f.bytes)?;
        // SVG and XML get nosniff from their own rule below
        if !f.rel.ends_with(".svg") && f.kind != FixedKind::Xml {
            headers.push_str(base_path);
            headers.push_str(&fixed_rule(f));
        }
    }
    // If there are SVGs, add the SVG rule (CSP). The same rule as for SVGs placed by static generation (2026-11-23)
    if files
        .iter()
        .any(|f| f.rel.to_ascii_lowercase().ends_with(".svg"))
        || fixed.iter().any(|f| f.rel.ends_with(".svg"))
    {
        headers.push_str(&hermet_syntax::prerender::svg_rule());
    }
    if fixed.iter().any(|f| f.kind == FixedKind::Xml) {
        headers.push_str(&hermet_syntax::prerender::xml_rule());
    }
    fs::write(public.join("_headers"), headers)
}

/// The `_headers` rule of one `public/` file other than SVG and XML: nosniff, and for plain text the type with its charset.
/// Static Assets answers a `.txt` as `text/plain`, without a charset, whatever type the upload names. Plain text cannot
/// name its encoding inside the file, so a reader that does not assume UTF-8 would show text outside ASCII wrongly.
/// The type is the one `hermet deploy` uploads the file with and `hermet dev` answers.
fn fixed_rule(f: &FixedFile) -> String {
    let content_type = if f.kind == FixedKind::Text {
        "  Content-Type: text/plain; charset=utf-8\n"
    } else {
        ""
    };
    format!(
        "{}\n{content_type}  X-Content-Type-Options: nosniff\n",
        f.url
    )
}

/// What to say when cargo could not be started. When the program is not there, the message says so and how to get it;
/// the operating system's own words ("No such file or directory") do not name what is missing.
pub fn cargo_start_problem(doing: &str, e: &std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::NotFound {
        format!("cargo was not found, so hermet cannot {doing}. Install Rust with rustup (https://rustup.rs ; it installs cargo), open a new terminal, and run this again")
    } else {
        format!("cannot start cargo to {doing}: {e}")
    }
}

/// Checks the public directory settings (`assets`) of one resolved mode. If there are public files, a setting that serves
/// `.hermet/public` is required. `run_worker_first` is not allowed (with it, requests for files reach the Gate and get a 404).
pub fn check_wrangler_assets(toml: &str, has_static: bool) -> Vec<String> {
    texts(diagnose_wrangler_assets(toml, has_static))
}

/// The same check as [`check_wrangler_assets`], returned as diagnostics.
pub fn diagnose_wrangler_assets(toml: &str, has_static: bool) -> Vec<Diagnostic> {
    // Read structurally as TOML. [assets], assets = { … }, assets.directory = …, and "assets"."directory" = … all give the same value
    // (2026-11-20, fixed in review. Previously lines were compared as strings, unreadable forms were treated as "not set",
    // and a site with an empty static/ passed with a setting that served a different folder)
    per_env(toml, |table| check_assets_table(table, has_static))
}

fn check_assets_table(table: &toml::Table, has_static: bool) -> Vec<Diagnostic> {
    let assets = table.get("assets");
    let mut problems = Vec::new();
    match assets.and_then(|a| a.get("directory")) {
        Some(toml::Value::String(d)) if d == PUBLIC_DIR => {}
        // If a directory to serve is set, stop when it is not where Hermet writes, even if static/ is empty (2026-11-20, fixed in review.
        // Previously it was checked only when static/ had files, so for an empty site another folder's contents could be served without authentication, bypassing the Gate)
        Some(other) => problems.push(w("wrangler.assets_directory", "assets.directory", format!("[assets] directory is {}. Put public files in assets/ or public/ and set directory to \"{PUBLIC_DIR}\" (any other folder would be served without authentication)", other))),
        None if has_static => problems.push(w("wrangler.assets_missing", "assets.directory", format!("the site has public files, but the configuration does not serve {PUBLIC_DIR}"))),
        None => {}
    }
    if assets.is_some_and(|a| !a.is_table()) {
        problems.push(w(
            "wrangler.assets_not_table",
            "assets",
            "[assets] must be a table".to_string(),
        ));
    }
    if assets.and_then(|a| a.get("run_worker_first")).is_some() {
        problems.push(w("wrangler.assets_run_worker_first", "assets.run_worker_first", "run_worker_first is not allowed in [assets] (requests for public files would reach the Gate and return 404)".to_string()));
    }
    problems
}

/// Reads the settings of one resolved mode (as TOML text) and runs `check` on them.
fn per_env(toml: &str, check: impl Fn(&toml::Table) -> Vec<Diagnostic>) -> Vec<Diagnostic> {
    match parse_toml(toml, WRANGLER) {
        Ok(table) => check(&table),
        Err(e) => vec![Diagnostic::new("wrangler.unreadable", WRANGLER, e)],
    }
}

/// Whether Static Assets also answers URLs that have no static file (`assets.not_found_handling` other than `none`).
/// If so, `_headers` may also apply to URLs the Worker should answer, so static generation does not merge rules into folder wildcards.
/// Unreadable settings are also treated as answering.
pub(crate) fn assets_answer_unknown_paths(settings: &str) -> bool {
    let Ok(table) = parse_toml(settings, WRANGLER) else {
        return true;
    };
    table
        .get("assets")
        .and_then(|a| a.get("not_found_handling"))
        .is_some_and(|v| v.as_str() != Some("none"))
}

/// Checks that no two bindings in the same environment point to the same storage (2026-11-21). Hermet decides protections by binding **name**
/// (shared data, the session KV, the Webhook secret), so registering the same storage under another name would let the other name
/// bypass the protection. Roles (which one is shared data) live in the manifest, which the build does not see, so every alias is stopped regardless of role.
/// Only overlaps that can be determined from the settings are stopped (a D1 pair of an ID-only binding and a name-only binding cannot be determined).
///
/// Compared separately for each way of running (verified in wrangler 4.162.0's cli.js):
/// - Production (wrangler deploy): KV by `id`, R2 by (`jurisdiction`, `bucket_name`), D1 by ID if both have `database_id`,
///   otherwise by `database_name` if both set it
/// - Local development (wrangler dev): `preview_*` if present, otherwise the production values. Locally simulated bindings and those that connect
///   to the real thing with `remote = true` are compared separately. Local KV and D1 fall back to the binding name when there is no value; local R2
///   uses the bucket name (or the binding name if none) and ignores `jurisdiction` (wrangler's r2BucketEntry)
/// - Explicit IDs and bucket names are lowercased. Binding names used as a fallback are compared with their original spelling
pub fn check_wrangler_bindings(toml: &str) -> Vec<String> {
    texts(diagnose_wrangler_bindings(toml))
}

/// The same check as [`check_wrangler_bindings`], returned as diagnostics.
pub fn diagnose_wrangler_bindings(toml: &str) -> Vec<Diagnostic> {
    diagnose_bindings(toml)
}

fn diagnose_bindings(toml: &str) -> Vec<Diagnostic> {
    per_env(toml, check_bindings_table)
}

/// The values compared for one binding.
struct BindingKeys {
    name: String,
    /// Value compared for production (rule name, value). D1 uses `prod_d1`
    prod: Option<(&'static str, String)>,
    prod_d1: (Option<String>, Option<String>),
    /// Value compared for local development (remote or not, rule name, value)
    dev: Option<(bool, &'static str, String)>,
}

fn check_bindings_table(table: &toml::Table) -> Vec<Diagnostic> {
    let mut problems = Vec::new();
    for kind in ["d1_databases", "kv_namespaces", "r2_buckets"] {
        let these = format!("the {kind} bindings");
        let Some(list) = table.get(kind) else {
            continue;
        };
        let Some(list) = list.as_array() else {
            problems.push(w(
                "wrangler.bindings_shape",
                kind,
                format!("{kind} must be written as an array of tables, [[{kind}]]"),
            ));
            continue;
        };
        let mut keys = Vec::new();
        for item in list {
            let Some(t) = item.as_table() else {
                problems.push(w(
                    "wrangler.bindings_shape",
                    kind,
                    format!("{kind} must be written as an array of tables, [[{kind}]]"),
                ));
                continue;
            };
            let Some(name) = t.get("binding").and_then(|v| v.as_str()) else {
                problems.push(w(
                    "wrangler.binding_name_missing",
                    kind,
                    format!("{these} has no binding (name)"),
                ));
                continue;
            };
            let s = |k: &str| t.get(k).and_then(|v| v.as_str()).map(str::to_string);
            let id = |k: &str| s(k).map(|v| v.to_ascii_lowercase());
            let remote = t.get("remote").and_then(|v| v.as_bool()) == Some(true);
            let mut k = BindingKeys {
                name: name.to_string(),
                prod: None,
                prod_d1: (None, None),
                dev: None,
            };
            match kind {
                "kv_namespaces" => {
                    k.prod = id("id").map(|v| ("id", v));
                    k.dev = match id("preview_id").or_else(|| id("id")) {
                        Some(v) => Some((remote, "preview_id ?? id", v)),
                        None if !remote => Some((false, "the binding name", name.to_string())),
                        None => None,
                    };
                }
                "d1_databases" => {
                    k.prod_d1 = (id("database_id"), s("database_name"));
                    k.dev = match id("preview_database_id").or_else(|| id("database_id")) {
                        Some(v) => Some((remote, "preview_database_id ?? database_id", v)),
                        None if !remote => Some((false, "the binding name", name.to_string())),
                        None => None,
                    };
                }
                _ => {
                    let bucket = id("bucket_name");
                    let jurisdiction = id("jurisdiction").unwrap_or_default();
                    k.prod = bucket.clone().map(|b| {
                        (
                            "jurisdiction and bucket_name",
                            format!("{jurisdiction}/{b}"),
                        )
                    });
                    let dev_bucket = id("preview_bucket_name").or(bucket);
                    k.dev = match (remote, dev_bucket) {
                        (true, Some(b)) => Some((
                            true,
                            "jurisdiction and preview_bucket_name ?? bucket_name",
                            format!("{jurisdiction}/{b}"),
                        )),
                        (true, None) => None,
                        (false, Some(b)) => Some((
                            false,
                            "preview_bucket_name ?? bucket_name (local mode ignores jurisdiction)",
                            b,
                        )),
                        (false, None) => Some((false, "the binding name", name.to_string())),
                    };
                }
            }
            keys.push(k);
        }
        let why = "Hermet keys its protections (shared data, sessions, webhook secrets) by binding name, so an alias would bypass them. Keep only one";
        for (i, a) in keys.iter().enumerate() {
            for b in &keys[i + 1..] {
                let prod = match kind {
                    "d1_databases" => match (&a.prod_d1, &b.prod_d1) {
                        ((Some(x), _), (Some(y), _)) => {
                            (x == y).then(|| ("database_id", x.clone()))
                        }
                        ((_, Some(x)), (_, Some(y))) => {
                            (x == y).then(|| ("database_name", x.clone()))
                        }
                        _ => None,
                    },
                    _ => match (&a.prod, &b.prod) {
                        (Some((rule, x)), Some((_, y))) if x == y => Some((*rule, x.clone())),
                        _ => None,
                    },
                };
                if let Some((rule, v)) = prod {
                    problems.push(w("wrangler.binding_same_target", format!("{kind}[{}]", b.name), format!("{these} {} and {} point to the same storage in production ({rule} = {v}). {why}", a.name, b.name)));
                    continue;
                }
                if let (Some((ra, rule, x)), Some((rb, _, y))) = (&a.dev, &b.dev) {
                    if ra == rb && x == y {
                        let how = if *ra {
                            "local development (wrangler dev with remote = true, connected to the real storage)"
                        } else {
                            "local development (wrangler dev, simulated locally)"
                        };
                        problems.push(w("wrangler.binding_same_target_dev", format!("{kind}[{}]", b.name), format!("{these} {} and {} use the same storage in {how} ({rule} = {x}). {why}", a.name, b.name)));
                    }
                }
            }
        }
    }
    problems
}

/// Parses TOML. If it cannot be read, returns a message prefixed with the file name.
fn parse_toml(text: &str, file: &str) -> Result<toml::Table, String> {
    text.parse::<toml::Table>().map_err(|e| {
        format!(
            "cannot parse {file} as TOML: {}",
            e.to_string().lines().next().unwrap_or_default()
        )
    })
}

/// Walks a table by a sequence of keys.
fn lookup<'a>(table: &'a toml::Table, path: &[&str]) -> Option<&'a toml::Value> {
    let (first, rest) = path.split_first()?;
    rest.iter().try_fold(table.get(*first)?, |v, k| v.get(*k))
}

/// What is checked and generated.
#[derive(Clone, Copy, PartialEq)]
enum Site {
    /// A Worker site (configured in cloudflare.rs; runs a Gate and a Shared Renderer)
    Worker,
    /// A package that renders static generation pages natively at build time ([`run_static`]). Not a Worker: no configuration
    Static,
}

/// Called from the build.rs of a package that renders static generation pages natively (a program on the local machine, not Wasm) at build time
/// (plan 5.8; examples/guide/render is such a package).
/// With the same checks as [`run_site`], builds `{hermet:head}` and the CSP from the templates and CSS and writes them to `$OUT_DIR/hermet_gen.rs`.
/// It is not a Worker, so it has no Cloudflare configuration and does not write to `.hermet/public`.
///
/// Client Island JS and the modules of `src/modules/` have no public folder to go to here, so they are written into `hermet_gen.rs`
/// (`Generated::files`) and the render program writes them with its pages (`hermet::write_prerendered`; Issue #125).
///
/// Current limitation (not yet supported on the generator side): public files in `static/`, and the ones the CSS names in `assets/`, have nowhere to be written,
/// so they stop the build. Server Island placeholders (`data-island`) do not work in generated pages (no Gate runs), so they stop the build.
pub fn run_static() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    watch_sources(true);
    let (parts, _) = try_generate_parts(&root, Site::Static, ConfigSource::Unavailable)
        .unwrap_or_else(|problems| panic!("hermet: {}", problems_text(&problems)));
    write_generated(&out, &parts.code, &[], "").unwrap_or_else(|e| panic!("hermet: {e}"));
}

/// The site folders whose files are all served without going through the Worker. `assets/` is not one: only the files the
/// site names are served ([`assets`]).
const PUBLIC_FOLDERS: [&str; 2] = ["static", FIXED_DIR];

/// Tells cargo when to rerun the build script (shared by [`run_site`] and [`run_static`]).
///
/// Cargo reruns a build script every time a path it was told to watch is missing, so watching `static/` and `public/` in a
/// site that has neither recompiled the site crate on every build (about 4 seconds for the smallest site measured). Until
/// 2026-11-30 both were watched always, to notice a folder created later.
///
/// `always` false (a site, [`run_site`]): a folder is watched when it is there, and a folder created or removed later is
/// noticed through [`FOLDERS_ENV`]. The commands that start a build pass in it the folders that are there
/// ([`public_folders`]), and cargo runs the build script again when the value changes. Cargo keeps the value for each kind
/// of build (target, profile) by itself, so the Worker build, a native build of the same package and a check in another
/// profile each notice. A folder the variable names is watched even if it is gone by now (removed between the command's
/// look and this one): a missing watched path has the next build run this again.
/// A build started with cargo directly has no variable, so there a folder created with no other change is picked up at
/// the next change cargo does see; and going from one way of building to the other reruns the build script once.
///
/// `always` true (a render package of its own, [`run_static`]): both are watched whether they are there or not. Such a
/// package may not have either folder, and one put there must stop the next build, whoever starts it. It reruns its
/// build script on every build, as before.
fn watch_sources(always: bool) {
    if always {
        println!(
            "cargo:rerun-if-env-changed={}",
            hermet_syntax::base_path::BASE_PATH_ENV
        );
    }
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-env-changed=HERMET_FONT_CSS");
    println!("cargo:rerun-if-env-changed={FOLDERS_ENV}");
    println!("cargo:rerun-if-env-changed={CHECK_ONLY_ENV}");
    let named = std::env::var(FOLDERS_ENV).unwrap_or_default();
    // The build script runs in the package's folder
    for folder in PUBLIC_FOLDERS {
        if always || fs::symlink_metadata(folder).is_ok() || named.split(',').any(|n| n == folder) {
            println!("cargo:rerun-if-changed={folder}");
        }
    }
}

/// The environment variable in which a command that starts a build of a site (`hermet build`, `hermet dev`,
/// `hermet deploy`, `hermet check --full`, static generation) passes which of `static/` and `public/` are in the site
/// folder: [`public_folders`]. The build script has cargo run it again when the value changes ([`watch_sources`]).
pub const FOLDERS_ENV: &str = "HERMET_PUBLIC_FOLDERS";

/// The environment variable that says whether an error of a Rust program carries a stack backtrace: the standard
/// library reads it before `RUST_BACKTRACE`, and `anyhow`, which worker-build reports its errors with, follows it.
/// A panic's backtrace is not governed by it (that one is `RUST_BACKTRACE` alone).
pub const LIB_BACKTRACE_ENV: &str = "RUST_LIB_BACKTRACE";

/// What the build command (worker-build) is started with so that its errors come without a stack backtrace: `(RUST_LIB_BACKTRACE, "0")`,
/// or `None` when the caller's environment sets that variable itself, which is then left as it is.
///
/// When the site does not compile, the error is the compiler's, printed above; worker-build then ends with an error of
/// its own ("Compiling your crate to WebAssembly failed"). With `RUST_BACKTRACE` set in the environment, that error
/// carried about ten lines of worker-build's own call stack, which say nothing about the site and stand between the
/// reader and the compiler's lines (2026-12-02). They are off unless asked for: `RUST_LIB_BACKTRACE=1 hermet build`
/// shows them. The variable reaches what worker-build starts (cargo, the site's build script), where it turns off the
/// same kind of backtrace and no other: a build script that panics still prints its backtrace under `RUST_BACKTRACE`.
/// Given to the command of the build step: worker-build, or the command a site names in its place for static generation
/// (`[package.metadata.hermet.prerender] build`). Not to the site's render program, whose errors are the site's own.
pub fn tool_backtrace_off() -> Option<(&'static str, &'static str)> {
    backtrace_off_unless_set(std::env::var_os(LIB_BACKTRACE_ENV).as_deref())
}

fn backtrace_off_unless_set(set: Option<&std::ffi::OsStr>) -> Option<(&'static str, &'static str)> {
    set.is_none().then_some((LIB_BACKTRACE_ENV, "0"))
}

/// The environment variable Cargo reads in place of `debug` in the manifest's `[profile.dev]`.
pub const DEV_DEBUG_ENV: &str = "CARGO_PROFILE_DEV_DEBUG";

/// The folder a Cargo started in `root` sees itself in, whose configuration and the ones above it it reads. On Unix the
/// system gives it without symbolic links: for a site reached through one, the folders above are the real folder's.
pub fn cargo_folder(root: &Path) -> PathBuf {
    let real = if cfg!(unix) {
        fs::canonicalize(root)
    } else {
        std::path::absolute(root)
    };
    real.unwrap_or_else(|_| root.to_path_buf())
}

/// Cargo's home (`CARGO_HOME`, or `.cargo` in the home folder): where its configuration for every project is. `folder`:
/// where Cargo is started ([`cargo_folder`]), which a relative `CARGO_HOME` starts from.
pub fn cargo_home(folder: &Path) -> Option<PathBuf> {
    cargo_home_in(folder, |name| std::env::var_os(name))
}

fn cargo_home_in(
    folder: &Path,
    var: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    let set = |name: &str| var(name).filter(|v| !v.is_empty());
    set("CARGO_HOME").map(|home| folder.join(home)).or_else(|| {
        set(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(|home| folder.join(home).join(".cargo"))
    })
}

/// What `hermet dev` starts Cargo with so that a build for development has no debug information:
/// `(CARGO_PROFILE_DEV_DEBUG, "0")`. Writing it, and for the Wasm taking it out again, was a good part of the time from a
/// saved file to the finished build (Issue #686), and a browser or `workerd` shows none of it. The file and line of a
/// panic's message do not come from it; the lines of a backtrace of the render program do.
///
/// `None` when the site says itself what it wants, which is then left as it is: the variable is set, or `debug` is in
/// `[profile.dev]` of a `Cargo.toml` (the site's or one above it: Cargo reads the workspace's) or of Cargo's configuration.
/// A file that cannot be read as TOML, and a configuration that includes others, count as saying it: the variable would
/// take their place unseen.
pub fn development_debug_off(root: &Path) -> Option<(&'static str, &'static str)> {
    (std::env::var_os(DEV_DEBUG_ENV).is_none() && !names_dev_debug(&CargoSettings::of(root)))
        .then_some((DEV_DEBUG_ENV, "0"))
}

/// Where a site's settings for Cargo can be. The tests make one of their own, so that the settings of the developer who
/// runs them do not count.
pub(crate) struct CargoSettings {
    /// The site folder and every folder above it ([`cargo_folder`])
    pub(crate) folders: Vec<PathBuf>,
    pub(crate) home: Option<PathBuf>,
    /// [`DEV_OPT_LEVEL_ENV`] is set
    pub(crate) opt_level_env: bool,
    /// The value of [`JOBS_ENV`]
    pub(crate) jobs_env: Option<String>,
}

impl CargoSettings {
    pub(crate) fn of(root: &Path) -> CargoSettings {
        let root = cargo_folder(root);
        CargoSettings {
            folders: root.ancestors().map(Path::to_path_buf).collect(),
            home: cargo_home(&root),
            opt_level_env: std::env::var_os(DEV_OPT_LEVEL_ENV).is_some(),
            jobs_env: std::env::var_os(JOBS_ENV).map(|v| v.to_string_lossy().into_owned()),
        }
    }
}

fn names_dev_debug(settings: &CargoSettings) -> bool {
    dev_profiles(settings).is_none_or(|all| all.iter().any(|dev| dev.contains_key("debug")))
}

/// The `[profile.dev]` of each file Cargo may take one from: the `Cargo.toml` and the configuration of the site and of
/// every folder above it, and the configuration in Cargo's home. `None` when what one of them says cannot be told: it
/// cannot be read as TOML, or it is a configuration that includes others.
fn dev_profiles(settings: &CargoSettings) -> Option<Vec<toml::Table>> {
    let configs = |dir: PathBuf| [dir.join("config.toml"), dir.join("config")];
    let files = settings
        .folders
        .iter()
        .flat_map(|dir| {
            let [a, b] = configs(dir.join(".cargo"));
            [dir.join("Cargo.toml"), a, b]
        })
        .chain(settings.home.clone().map(configs).into_iter().flatten());
    let mut profiles = Vec::new();
    for file in files {
        match fs::read_to_string(&file) {
            Ok(text) => {
                let all = text.parse::<toml::Table>().ok()?;
                if all.contains_key("include") && !file.ends_with("Cargo.toml") {
                    return None;
                }
                let dev = all.get("profile").and_then(|p| p.get("dev"));
                profiles.extend(dev.and_then(|dev| dev.as_table()).cloned());
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound || file.is_dir() => {}
            Err(_) => return None,
        }
    }
    Some(profiles)
}

/// The environment variable Cargo reads in place of `jobs` in the `[build]` of its configuration.
const JOBS_ENV: &str = "CARGO_BUILD_JOBS";

/// How many jobs Cargo runs at the same time for the site in `root`: [`JOBS_ENV`], then `build.jobs` of the
/// configuration nearest to the site, then the number of CPUs. `None` when that cannot be told: the setting is not one
/// Cargo takes, or a configuration cannot be read as TOML or includes others.
pub fn cargo_jobs(root: &Path) -> Option<usize> {
    let cpus = std::thread::available_parallelism().ok()?.get();
    jobs_set(&CargoSettings::of(root), cpus)
}

fn jobs_set(settings: &CargoSettings, cpus: usize) -> Option<usize> {
    // As Cargo counts: a negative number leaves that many CPUs free
    let number = |n: i64| match n {
        0 => None,
        1.. => usize::try_from(n).ok(),
        _ => Some(cpus.saturating_sub(n.unsigned_abs() as usize).max(1)),
    };
    if let Some(set) = &settings.jobs_env {
        return match set.as_str() {
            "default" => Some(cpus),
            n => number(n.parse().ok()?),
        };
    }
    let folders = settings.folders.iter().map(|dir| dir.join(".cargo"));
    for dir in folders.chain(settings.home.clone()) {
        // Of the two names, Cargo takes the one without the extension when both are there
        for file in [dir.join("config"), dir.join("config.toml")] {
            let text = match fs::read_to_string(&file) {
                Ok(text) => text,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound || file.is_dir() => continue,
                Err(_) => return None,
            };
            let all = text.parse::<toml::Table>().ok()?;
            match all.get("build").and_then(|build| build.get("jobs")) {
                Some(toml::Value::Integer(n)) => return number(*n),
                Some(toml::Value::String(s)) if s == "default" => return Some(cpus),
                Some(_) => return None,
                None if all.contains_key("include") => return None,
                None => break,
            }
        }
    }
    Some(cpus)
}

/// The environment variable Cargo reads in place of `opt-level` in the manifest's `[profile.dev]`.
pub const DEV_OPT_LEVEL_ENV: &str = "CARGO_PROFILE_DEV_OPT_LEVEL";

/// The libraries `hermet dev` has optimized in the render program: the two that most of the time of rendering goes into
/// (Issue #749). `pulldown-cmark` is there only with Hermet's `markdown` feature; Cargo passes over the setting without it.
const RENDER_OPTIMIZED: [&str; 2] = ["hermet-syntax", "pulldown-cmark"];

/// The arguments `hermet dev` gives the `cargo run` of the render program so that the libraries of [`RENDER_OPTIMIZED`]
/// are optimized (`opt-level = 1`): the pages of a site with many of them are then rendered in about half the time. The
/// site's own code is compiled as before, and so is the Worker, whose build is not given them.
///
/// Arguments come before every other setting of Cargo's, so nothing is given in place of what the site says itself. All
/// of it is left to the site when it names an `opt-level` for everything (`[profile.dev]`, its `package."*"`, or
/// [`DEV_OPT_LEVEL_ENV`]) or when what it says cannot be told ([`dev_profiles`]); one library, when `[profile.dev.package]`
/// has an entry for it, whatever the entry sets (Cargo stops at two entries for one package).
pub(crate) fn development_render_optimized(settings: &CargoSettings) -> Vec<String> {
    render_optimized(settings)
        .iter()
        .flat_map(|name| {
            [
                "--config".to_string(),
                format!("profile.dev.package.{name}.opt-level=1"),
            ]
        })
        .collect()
}

fn render_optimized(settings: &CargoSettings) -> Vec<&'static str> {
    if settings.opt_level_env {
        return Vec::new();
    }
    let Some(profiles) = dev_profiles(settings) else {
        return Vec::new();
    };
    let packages = || {
        profiles
            .iter()
            .filter_map(|dev| dev.get("package")?.as_table())
            .flatten()
    };
    let for_everything = profiles.iter().any(|dev| dev.contains_key("opt-level"))
        || packages().any(|(spec, set)| spec == "*" && set.get("opt-level").is_some());
    if for_everything {
        return Vec::new();
    }
    // The name is a word of its own in every form of a package ID specification: `name`, `name@1.2`, `name:1.2`,
    // `https://…/name`, `https://…#name@1.2`
    let names = |spec: &str, name: &str| {
        spec.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
            .any(|word| word == name)
    };
    RENDER_OPTIMIZED
        .into_iter()
        .filter(|name| !packages().any(|(spec, _)| names(spec, name)))
        .collect()
}

/// Which of `static/` and `public/` are in the site folder now, as the value of [`FOLDERS_ENV`]: the names that are
/// there, joined with `,` (`static,public`), empty when neither is. `assets` is one more name when the site uses that
/// folder ([`assets::in_use`]): the build script is not told to watch it, and has to run again when it starts to be used.
/// Always set by the commands, also when empty: cargo tells an empty value from no variable.
pub fn public_folders(root: &Path) -> String {
    PUBLIC_FOLDERS
        .iter()
        .filter(|f| fs::symlink_metadata(root.join(f)).is_ok())
        .copied()
        .chain(assets::in_use(root).then_some(assets::ASSETS_DIR))
        .collect::<Vec<_>>()
        .join(",")
}

/// Where a build that wrote the public directory writes down which of `static/` and `public/` it wrote it with (path
/// relative to the site folder; the value of [`public_folders`]).
///
/// `.hermet/public` is one folder for every kind of build, while cargo keeps [`FOLDERS_ENV`] for each kind. So a build of
/// another profile can write a file there that the release build never hears of (2026-11-30, found in review): `public/`
/// is created, `hermet check --full` (dev profile) writes its file, `public/` is removed, and the release build is started
/// with the same value as its last run, so its build script is skipped and the file stays, and is deployed.
/// [`rebuild_if_public_is_stale`] closes this with what was written here.
pub const PUBLIC_BUILT_WITH: &str = ".hermet/public-folders";

/// Called by the commands before they start a build of the site: if the public directory was last written with other
/// folders than the site has now ([`PUBLIC_BUILT_WITH`]), has the build scripts run again by setting the time of
/// [`REBUILD_STAMP`], which the Worker build of every profile watches. `true` if it did. With nothing written down (no
/// build wrote the public directory yet) nothing is done.
pub fn rebuild_if_public_is_stale(root: &Path) -> std::io::Result<bool> {
    let Ok(built_with) = fs::read_to_string(root.join(PUBLIC_BUILT_WITH)) else {
        return Ok(false);
    };
    if built_with == public_folders(root) {
        return Ok(false);
    }
    request_rebuild(root)?;
    Ok(true)
}

/// The folder that says what the public directory was last written with: one empty file, whose name is a hash of the files
/// ([`public_contents`]; path relative to the site folder).
///
/// `.hermet/public` is one folder for every kind of build, while cargo keeps the result of the build script for each kind:
/// each profile, and each set of features. A build of another kind can write other files there (the Client Island JS in
/// one file or in several, by feature; the font CSS, by `HERMET_FONT_CSS`), and cargo, which sees no change in the first
/// kind, would skip its build script and leave them for its Worker (Issue #495). So each build script watches the file
/// with its own name here. When another kind has written other files, that file is gone, and cargo runs the build script
/// again. When it has written the same files, the name is the same and nothing runs again.
pub const PUBLIC_CONTENTS: &str = ".hermet/public-contents";

/// The name in [`PUBLIC_CONTENTS`] of what a build writes to the public directory. The URLs of the files in `static/` and
/// of the JS and CSS have the hash of the contents in them; those of the files in `public/` do not.
fn public_contents(
    statics: &[StaticFile],
    fixed: &[FixedFile],
    js_and_css: &[&str],
    base_path: &str,
) -> String {
    let mut lines: Vec<String> = statics
        .iter()
        .map(|f| f.url.clone())
        .chain(js_and_css.iter().map(|url| url.to_string()))
        .collect();
    lines.extend(
        fixed
            .iter()
            .map(|f| format!("{} {}", f.url, hex(&sha256(&f.bytes)))),
    );
    // The rules of _headers have it
    lines.extend((!base_path.is_empty()).then(|| format!("base path {base_path}")));
    hex(&sha256(lines.join("\n").as_bytes()))[..32].to_string()
}

/// Where a build that wrote the public directory writes down the base path of the site, when it has one (path relative to the
/// site folder): `hermet check-public` looks at the directory alone, and reads no configuration.
pub const PUBLIC_BASE_PATH: &str = ".hermet/public-base-path";

fn write_base_path(root: &Path, base_path: &str) -> std::io::Result<()> {
    let file = root.join(PUBLIC_BASE_PATH);
    if !base_path.is_empty() {
        return fs::write(file, base_path);
    }
    match fs::remove_file(file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Empties [`PUBLIC_CONTENTS`]: until a build has written every file, the public directory is no build's.
fn forget_public_contents(root: &Path) -> Result<(), String> {
    match fs::remove_dir_all(root.join(PUBLIC_CONTENTS)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("cannot empty {PUBLIC_CONTENTS}: {e}"))
        }
        _ => Ok(()),
    }
}

/// Writes down what the public directory has now, and has cargo watch it ([`PUBLIC_CONTENTS`]). The time of the file is
/// 1970, for the reason [`watch_rebuild_stamp`] gives.
fn watch_public_contents(root: &Path, contents: &str) -> Result<(), String> {
    let file = root.join(PUBLIC_CONTENTS).join(contents);
    let made = fs::create_dir_all(root.join(PUBLIC_CONTENTS))
        .and_then(|_| fs::File::create(&file))
        .and_then(|f| f.set_modified(std::time::UNIX_EPOCH));
    made.map_err(|e| format!("cannot create {}: {e}", file.display()))?;
    println!("cargo:rerun-if-changed={}", file.display());
    Ok(())
}

/// Has the next Worker build run its build script again: sets the time of [`REBUILD_STAMP`] to now.
pub fn request_rebuild(root: &Path) -> std::io::Result<()> {
    let stamp = root.join(REBUILD_STAMP);
    fs::create_dir_all(stamp.parent().unwrap())?;
    fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&stamp)?
        .set_modified(std::time::SystemTime::now())
}

/// Marker that forces the public directory to be rebuilt (path relative to the site folder). When static generation restores `.hermet/public` after a failed run,
/// it sets this file's time to now. The Worker build's build script watches it, so on the next build cargo always reruns it and
/// rewrites the public files (images in static/, Client Island JS, _headers) from the current sources (2026-11-23, added in review. Previously,
/// on a retry after restoring, cargo skipped the build script and generation succeeded with the restored old image).
pub const REBUILD_STAMP: &str = ".hermet/rebuild-stamp";

/// Has cargo watch [`REBUILD_STAMP`]. If it does not exist, creates it with its time set to 1970 (cargo compares against the time the build script started,
/// so creating it with the current time would rerun the build script again on the next build).
fn watch_rebuild_stamp(root: &Path) {
    let stamp = root.join(REBUILD_STAMP);
    if !stamp.exists() {
        let made = fs::create_dir_all(stamp.parent().unwrap())
            .and_then(|_| fs::File::create(&stamp))
            .and_then(|f| f.set_modified(std::time::UNIX_EPOCH));
        made.unwrap_or_else(|e| panic!("hermet: cannot create {}: {e}", stamp.display()));
    }
    println!("cargo:rerun-if-changed={}", stamp.display());
}

/// Whether this build writes to the public directory (`.hermet/public`). Only Worker builds (wasm32). Native builds (the static generation executable,
/// `cargo test`) do not write. `target_arch` is `CARGO_CFG_TARGET_ARCH`, which cargo passes to build scripts (treated as a Worker build if absent).
pub fn writes_public(target_arch: Option<&str>) -> bool {
    target_arch.is_none_or(|arch| arch == "wasm32")
}

/// Message for stopping the build. One line for a single problem, a bulleted list for several.
pub fn problems_text(problems: &[Diagnostic]) -> String {
    match problems {
        [one] => one.text(),
        many => format!(
            "{} problems\n- {}",
            many.len(),
            many.iter()
                .map(Diagnostic::text)
                .collect::<Vec<_>>()
                .join("\n- ")
        ),
    }
}

/// The checks of a site configured in Rust, for `hermet check` (no Rust compilation of the site): `config` is one resolved
/// environment (what the config runner printed for the chosen mode), or `None` when the configuration could not be
/// evaluated: the caller reports that, and everything that does not need the configuration is still checked.
///
/// Returns every problem, and the resolved environment the checks ran on (with the public directory added if the site has
/// public files), for the deploy checks. It is returned even when there are problems elsewhere in the site.
pub fn diagnose_site(
    root: &Path,
    config: Option<&str>,
) -> (Vec<Diagnostic>, Option<target::Resolved>) {
    let source = match config {
        Some(text) => ConfigSource::Resolved(text),
        None => ConfigSource::Unavailable,
    };
    let mut resolved = None;
    let problems = try_generate_parts_into(root, Site::Worker, source, &mut resolved)
        .err()
        .unwrap_or_default();
    (problems, resolved)
}

/// The checks of one resolved environment that look only at the configuration (the cache settings, the compatibility date
/// and flags, two bindings on one storage, the vars), for a mode other than the one the whole site is checked with:
/// `hermet check` evaluates every mode, and a mistake in any of them must be reported, as every environment of a
/// wrangler.toml is checked. `config` is what the config runner printed for that mode. Diagnostics are in the Rust
/// configuration's terms and carry that mode's name ([`rust_config_diagnostic`]).
pub fn diagnose_config(config: &str) -> Vec<Diagnostic> {
    match target::Resolved::from_config_json(config, false) {
        Err(e) => vec![Diagnostic::new("config.unreadable", CONFIG_RS, e)],
        Ok(env) => {
            let toml = env.table.to_string();
            diagnose_wrangler(&toml)
                .into_iter()
                .chain(diagnose_bindings(&toml))
                .map(|d| rust_config_diagnostic(in_mode(d, &env)))
                .collect()
        }
    }
}

/// Warnings for a site with a base path: a `fetch("/…")` with the path written out, in the JS of a Client Island or a module of
/// `src/modules/`. A browser sends it to the site at the root of the host. Only a warning: that can be what is wanted.
pub fn diagnose_raw_fetches(root: &Path, base_path: &str) -> Vec<Diagnostic> {
    let mut files = Vec::new();
    // What cannot be read is a problem of the checks of the site, not of this one
    let _ = collect_ext(&root.join("src/components"), "html", &mut files);
    let _ = collect_ext(&root.join(MODULES_DIR), "js", &mut files);
    files.sort();
    let mut found = Vec::new();
    for file in &files {
        let Ok(text) = fs::read_to_string(file) else {
            continue;
        };
        let parts = match file.extension().is_some_and(|kind| kind == "js") {
            true => vec![text.clone()],
            false => hermet_syntax::extract_scripts_mapped(&text).scripts,
        };
        let rel = file.strip_prefix(root).unwrap_or(file);
        for js in parts {
            let before = text
                .find(js.as_str())
                .map_or(0, |at| text[..at].matches('\n').count());
            for (line, path) in hermet_syntax::js::raw_fetches(&js) {
                found.push(
                    Diagnostic::new(
                        "base_path.fetch",
                        rel.to_string_lossy().replace('\\', "/"),
                        format!("fetch(\"{path}\") goes to {path} at the root of the host, not to this site, which is under {base_path}/"),
                    )
                    .line(before + line)
                    .fix("Write the path in hermet.siteUrl(\"…\") (nothing to import), or the full URL if the request is for the other site")
                    .warning(),
                );
            }
        }
    }
    found
}

/// Turns problems that come back grouped over several lines (`static/…: message`, `src/…:line: message`) into one diagnostic per line.
fn split_problems(code: &'static str, file: &str, joined: &str) -> Vec<Diagnostic> {
    joined
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| Diagnostic::new(code, file, l))
        .collect()
}

/// Intermediate outputs produced by [`try_generate_parts_into`] so [`build`] can write all generated files and static assets
/// without re-reading `static/`, `public/`, HTML templates, or `Cargo.toml`.
struct GeneratedParts {
    code: String,
    /// What the build knows of `assets/` before the site is compiled ([`assets::section`])
    assets: String,
    island_js: Vec<(String, String)>,
    statics: Vec<StaticFile>,
    fixed: Vec<FixedFile>,
    font_css: Option<String>,
}

/// Checks and generation for a build or `hermet check`: problems found are collected and returned instead of stopping at
/// the first (Hermet CLI design doc, "check design"). Returns the generated parts and the resolved environment, when the
/// configuration is the site's Rust file.
fn try_generate_parts(
    root: &Path,
    site: Site,
    config: ConfigSource,
) -> Result<(GeneratedParts, Option<target::Resolved>), Vec<Diagnostic>> {
    let mut resolved = None;
    let parts = try_generate_parts_into(root, site, config, &mut resolved)?;
    Ok((parts, resolved))
}

/// [`try_generate_parts`], with the resolved environment written to `resolved_out` as soon as it is known, so a caller gets
/// it even when the site has problems elsewhere.
fn try_generate_parts_into(
    root: &Path,
    site: Site,
    config: ConfigSource,
    resolved_out: &mut Option<target::Resolved>,
) -> Result<GeneratedParts, Vec<Diagnostic>> {
    let rel = |file: &Path| {
        file.strip_prefix(root)
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/")
    };
    let mut problems: Vec<Diagnostic> = Vec::new();
    // Read and parse Cargo.toml once for all [package.metadata.hermet] settings in this build
    let manifest = SiteManifest::load(root);
    // Config::web_analytics() of the mode being built; off when there is no configuration to read
    let mut web_analytics = false;
    // Config::public_origin(…) of the mode being built; none when there is no configuration to read
    let mut public_origin: Option<String> = None;
    // Config::base_path(…) of the mode being built: read before the JS and the CSS, which have URLs of the site in them. A
    // render package of its own reads no configuration, and the build of the site tells it (hermet_syntax::base_path)
    let base_path = match (config, site) {
        (ConfigSource::Resolved(text), Site::Worker) => {
            // What cannot be read is reported below, with the other problems of the configuration
            target::Resolved::from_config_json(text, false)
                .map(|env| env.base_path)
                .unwrap_or_default()
        }
        _ if site == Site::Static => {
            let given = std::env::var(hermet_syntax::base_path::BASE_PATH_ENV).unwrap_or_default();
            if let Err(why) = hermet_syntax::base_path::check(&given) {
                problems.push(Diagnostic::new(
                    "config.base_path",
                    hermet_syntax::base_path::BASE_PATH_ENV,
                    why,
                ));
            }
            given
        }
        _ => String::new(),
    };
    // A URL of a file Hermet serves, as the pages name it
    let public = |path: &str| format!("{base_path}{path}");
    // The JS of a file with hermet.siteUrl defined, if it calls it
    let with_site_url = |js: &str, what: &str| {
        hermet_syntax::js::with_site_url(js, &base_path)
            .map(|js| js.into_owned())
            .map_err(|why| format!("{what}{why}"))
    };
    // Which of Hermet's two classes the mode's Worker exports: the rooms and the record (Worker::websockets,
    // Worker::revocation_record)
    let mut hermet_classes = [None, None];
    // Config::service_worker(…) of the mode being built; none when there is no configuration to read
    let mut service_worker: Option<target::ServiceWorker> = None;
    // The font_css value is checked up front regardless of whether global.css exists (2026-11-20, fixed in review. Previously it was checked only when global.css
    // existed, so a typo passed on sites without one and stopped only once global.css was added)
    let font_css = match font_css_mode_from(&manifest) {
        Ok(mode) => mode,
        Err(e) => {
            problems.push(
                Diagnostic::new("site.font_css", "Cargo.toml", e)
                    .key("package.metadata.hermet.font_css"),
            );
            FontCss::Inline
        }
    };

    // Where the site's CSS goes: checked up front too, with or without CSS
    let css_mode = match css_mode_from(&manifest) {
        Ok(mode) => mode,
        Err(e) => {
            problems.push(
                Diagnostic::new("site.css", "Cargo.toml", e).key("package.metadata.hermet.css"),
            );
            SiteCssMode::Inline
        }
    };
    let css_file = css_mode != SiteCssMode::Inline;

    // Every file of static/; of assets/, the ones the CSS names, which are read with the templates below
    let uses_static = assets::folder(root) == assets::STATIC_DIR;
    let (mut statics, mut static_hashes): (Vec<StaticFile>, Vec<[u8; 32]>) =
        match collect_static_with_hashes(root) {
            Ok(found) => found.into_iter().unzip(),
            Err(e) => {
                problems.extend(split_problems("static.invalid", "static", &e));
                (Vec::new(), Vec::new())
            }
        };
    let fixed = collect_fixed(root).unwrap_or_else(|e| {
        problems.extend(split_problems("public.invalid", FIXED_DIR, &e));
        Vec::new()
    });
    if site == Site::Static && !fixed.is_empty() {
        problems.push(Diagnostic::new("static_site.public_files", FIXED_DIR, "a natively rendered static generation package does not serve files under public/ (put them in the Worker site's public/)"));
    }
    // Templates are created only by hermet::template!. A hand-written impl Template could produce HTML that bypasses escaping, so it stops (plan 10.3)
    let mut rust_files = Vec::new();
    // Unreadable folders and files are returned as diagnostics instead of stopping
    let unreadable = |file: &Path, e: &dyn std::fmt::Display| {
        Diagnostic::new("site.unreadable", rel(file), format!("cannot read: {e}"))
    };
    if let Err(e) = collect_ext(&root.join("src"), "rs", &mut rust_files) {
        problems.push(Diagnostic::new("site.unreadable", "src", e));
        return Err(problems);
    }
    let mut names_assets = false;
    for file in &rust_files {
        match fs::read_to_string(file) {
            Ok(src) => {
                names_assets |= assets::has_macro(&src);
                if let Some(problem) = check_rust_source(&src) {
                    problems.push(Diagnostic::new(
                        "rust.hand_written_template",
                        rel(file),
                        problem,
                    ));
                }
                problems.extend(entry_point::problem(rel(file), &src));
            }
            Err(e) => problems.push(unreadable(file, &e)),
        }
    }

    let mut files = Vec::new();
    if let Err(e) = collect_html(&root.join("src"), &mut files) {
        problems.push(Diagnostic::new("site.unreadable", "src", e));
        return Err(problems);
    }
    files.sort();

    let mut assets = Vec::new();
    // Experiment (experimental-island-bundle): collect the Client Island JS in file order, to be bundled into one later
    #[cfg(feature = "experimental-island-bundle")]
    let mut bundled: Vec<(String, String)> = Vec::new();
    // Whether there is at least one Server Island placeholder (data-island). Sites without one do not get hermet-patch (plan 8.1, principle 5)
    let mut has_placeholders = false;
    // The site's ES modules (src/modules/; Issue #53), read first: whether the site has any decides one check below
    let module_files = collect_modules(root);
    let site_has_modules = !matches!(&module_files, Ok(found) if found.is_empty());
    // The Client Island <script>s read so far (hermet_syntax::client): the names their asset URLs use, and the element
    // names they declare (for="x-…"). The same name twice, or the same element twice, is an error
    let mut client_scripts = client::Scripts::new(site_has_modules);
    // Client Island JS that is not loaded with the page (load="hover", load="visible", load="media …"): the elements, when
    // it is loaded, and the JS
    #[cfg_attr(feature = "experimental-island-bundle", allow(unused_mut))]
    let mut later: Vec<Later> = Vec::new();
    // Client Island JS that is loaded only on the pages that have its element (for="x-…" without load): the elements, and
    // the URL of the JS (which is in `assets`, as every Client Island's loaded with the page)
    #[cfg_attr(feature = "experimental-island-bundle", allow(unused_mut))]
    let mut for_elements: Vec<(Vec<String>, String)> = Vec::new();
    // Every template as it is written (the path under src/ and the hash of the file), for `html_key`
    let mut template_hashes: Vec<(String, [u8; 32])> = Vec::new();
    // Extracted templates reused by collect_site_css_from so src/ is not re-walked and HTML files are not re-read
    let mut extracted_templates: Vec<(String, hermet_syntax::Extracted)> =
        Vec::with_capacity(files.len());
    for file in &files {
        let name = file
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        // The folder gives the role (2026-11-25, D11): src/pages/ holds pages and their parts, src/components/ everything else
        // (shared parts, the layout, Server Islands, client JS). Compared on the path relative to src/
        let in_src = file
            .strip_prefix(root.join("src"))
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        let in_pages = in_src.starts_with("pages/");
        let in_components = in_src.starts_with("components/");
        // The names used before the folders gave the role. Stopped even under pages/ and components/, with the new name
        // The role suffixes used before the folders gave the role. Stopped even under the two folders. No name to rename to is
        // worked out (2026-11-26): two old files can become one (a Server Island's .server.html and its .client.html), and the
        // folder depends on what the file holds, so the site decides
        if let Some(old) = [".page.html", ".server.html", ".client.html"]
            .iter()
            .find(|s| name.ends_with(*s))
        {
            problems.push(Diagnostic::new("html.unknown_role", rel(file), format!("{old} names are no longer used: the folder gives the role. Put the HTML under src/pages/ (pages and their parts; no <script>) or src/components/ (everything else, including any <script>), with a plain .html name")));
            continue;
        }
        if !in_pages && !in_components {
            problems.push(Diagnostic::new("html.unknown_role", rel(file), "HTML must be under src/pages/ (pages and their parts) or src/components/ (everything else: shared parts, the layout, Server Islands, client JS). Move this file to one of them"));
            continue;
        }
        let src = match fs::read_to_string(file) {
            Ok(src) => src,
            Err(e) => {
                problems.push(unreadable(file, &e));
                continue;
            }
        };
        template_hashes.push((in_src.clone(), sha256(src.as_bytes())));
        if let Err(e) = check_comments(&src) {
            problems
                .push(Diagnostic::new("html.comment", rel(file), e.msg.to_string()).line(e.line));
            continue;
        }
        // How <script> and <style> are written (/>, no closing tag, <script> inside <template>). Also checks files under components/ that are not templates
        if let Err(e) = check_scripts(&src) {
            problems.push(
                Diagnostic::new("html.script_or_style", rel(file), e.msg.to_string()).line(e.line),
            );
            continue;
        }
        // data-island can only be written lowercase, double-quoted, with no insertion (the template parser checks), so it can be counted from the source
        has_placeholders |= !data_islands(&src).is_empty();
        #[cfg(test)]
        build_counters::inc_html_parse();
        extracted_templates.push((in_src, hermet_syntax::extract_scripts_mapped(&src)));
        let extracted = &extracted_templates.last().unwrap().1;
        let scripts = &extracted.scripts;
        if in_components {
            // The rules of a Client Island's <script>: one per file, the check of its JS, its name, for and load
            let (stem, script, loading) = match client_scripts.read(&rel(file), &name, extracted) {
                Ok(Some(read)) => (read.stem, read.body, read.loading),
                Ok(None) => continue,
                Err(problem) => {
                    problems.push(Diagnostic::new(problem.code, rel(file), problem.message));
                    continue;
                }
            };
            let script = match with_site_url(script, "the <script>, ") {
                Ok(script) => script,
                Err(problem) => {
                    problems.push(Diagnostic::new("html.site_url", rel(file), problem));
                    continue;
                }
            };
            let script = script.as_str();
            if let Some(when) = loading.when {
                // One bundle is one file: no part of it can load later
                #[cfg(feature = "experimental-island-bundle")]
                problems.push(Diagnostic::new("html.client_load", rel(file), format!("load=\"{}\" cannot be used when Client Island JS is bundled (experimental-island-bundle): the bundle is one file, loaded with the page", when.written())));
                #[cfg(not(feature = "experimental-island-bundle"))]
                {
                    let asset = asset(&stem, script, Kind::Module);
                    later.push(Later {
                        elements: loading.elements,
                        when,
                        path: asset.path,
                        integrity: asset.integrity,
                        body: asset.body,
                    });
                }
                continue;
            }
            // for="x-…" alone: loaded with the page, on the pages that have the element
            if !loading.elements.is_empty() {
                #[cfg(feature = "experimental-island-bundle")]
                {
                    problems.push(Diagnostic::new("html.client_load", rel(file), "for=\"…\" cannot be used when Client Island JS is bundled (experimental-island-bundle): the bundle is one file, loaded with every page"));
                    continue;
                }
                #[cfg(not(feature = "experimental-island-bundle"))]
                for_elements.push((loading.elements, asset(&stem, script, Kind::Module).path));
            }
            #[cfg(feature = "experimental-island-bundle")]
            {
                if let Err(problem) = island_bundle::check_island(script) {
                    problems.push(Diagnostic::new("html.client_bundle", rel(file), problem));
                    continue;
                }
                bundled.push((stem, script.to_string()));
            }
            #[cfg(not(feature = "experimental-island-bundle"))]
            assets.push(asset(&stem, script, Kind::Module));
        } else if !scripts.is_empty() {
            problems.push(Diagnostic::new("html.script_outside_client", rel(file), "<script> is not allowed in a file under src/pages/. Put the JS in a file under src/components/ (a custom element), and use that element in the page"));
        }
    }

    // The site's ES modules (src/modules/<name>.js; Issue #53): served like Client Island JS, never put in <head> as a
    // <script>. A Client Island loads one with import("<name>"); the import map below names its URL and its integrity
    let mut modules: Vec<(String, AssetOut)> = Vec::new();
    match module_files {
        Ok(found) => {
            for m in found {
                if let Some(first) = client_scripts.file_named(&m.name) {
                    problems.push(Diagnostic::new("module.name_taken", m.rel.clone(), format!("{first} has a <script>, and both would be served as /assets/{}.<hash>.js. Rename one of the files", m.name)));
                    continue;
                }
                if let Some(found) = hermet_syntax::js::static_imports(&m.body).first() {
                    problems.push(
                        Diagnostic::new(
                            "module.static_import",
                            m.rel.clone(),
                            client::static_import_problem(found, "a module"),
                        )
                        .line(found.line),
                    );
                    continue;
                }
                let body = match with_site_url(&m.body, "") {
                    Ok(body) => body,
                    Err(problem) => {
                        problems.push(Diagnostic::new("module.site_url", m.rel.clone(), problem));
                        continue;
                    }
                };
                let out = asset(&m.name, &body, Kind::Module);
                modules.push((m.name, out));
            }
        }
        Err(found) => problems.extend(found),
    }

    let mut pre_scoped = None;
    let mut pre_global_css = None;
    if !uses_static {
        let scoped = scope_extracted_templates(&extracted_templates);
        let global_css = read_global_css(root);
        match assets::named_in_css(
            root,
            scoped.scoped.iter().map(|(_, s)| s.css.as_str()),
            global_css.as_ref().ok().and_then(|g| g.as_deref()),
        ) {
            Ok(found) => {
                static_hashes = found.iter().map(|f| sha256(&f.bytes)).collect();
                statics = found;
            }
            Err(e) => problems.extend(split_problems("assets.invalid", assets::ASSETS_DIR, &e)),
        }
        pre_scoped = Some(scoped);
        pre_global_css = Some(global_css);
    }
    if site == Site::Static && !statics.is_empty() {
        let folder = assets::folder(root);
        problems.push(Diagnostic::new("static_site.static_files", folder, format!("a natively rendered static generation package does not support public files under {folder}/ yet (put them in the Worker site's {folder}/)")));
    }

    let carries_files = site == Site::Static;
    if site == Site::Static {
        if has_placeholders {
            problems.push(Diagnostic::new("static_site.server_island", "src", "a Server Island placeholder (data-island) is present. Generated pages are served by Static Assets and the Gate does not run, so Server Islands cannot be used"));
        }
    }

    #[cfg(feature = "experimental-island-bundle")]
    if !bundled.is_empty() && problems.is_empty() {
        match island_bundle::bundle(&bundled) {
            Ok(one) => assets.push(asset(island_bundle::BUNDLE_STEM, &one, Kind::Module)),
            Err(problem) => problems.push(Diagnostic::new("html.client_bundle", "src", problem)),
        }
    }

    // Client Island JS is not put into the Gate's Wasm; it is served from Static Assets (the build writes it to .hermet/public/;
    // the default since 2026-11-21, plan 9.2). Its presence decides, with static/ and static generation, whether the
    // resolved configuration serves the public directory (below)
    #[cfg(feature = "experimental-island-bundle")]
    let has_client_js = !bundled.is_empty() || !modules.is_empty();
    #[cfg(not(feature = "experimental-island-bundle"))]
    let has_client_js =
        assets.iter().any(|a| a.kind == Kind::Module) || !modules.is_empty() || !later.is_empty();

    // Whether the configuration serves the public directory has to be known before the site is compiled, so for asset_url!
    // the text of the source says it. A site where no asset_url! is compiled in the end serves an empty directory
    names_assets &= assets::in_use(root);
    let mut serves = !statics.is_empty() || !fixed.is_empty() || names_assets || has_client_js;

    // The Rust configuration: one resolved environment. Whether the site has public files is known only here (static/ files,
    // Client Island JS, or a static generation build), so the public directory is added here, and then the configuration
    // checks run on this one environment
    if let (ConfigSource::Resolved(text), Site::Worker) = (config, site) {
        let config_problem = |e: String| Diagnostic::new("config.unreadable", CONFIG_RS, e);
        match target::Resolved::from_config_json(text, false) {
            Err(e) => problems.push(config_problem(e)),
            Ok(plain) => {
                let prerender = matches!(
                    target::build_command(&plain.table),
                    Ok(target::Build::Prerender)
                );
                // Static generation renders with a program of the site's: it must be named (no Worker is started to render)
                if prerender {
                    match prerender::config_from(&manifest) {
                        Ok(c) if c.native.is_none() => problems.push(Diagnostic::new("site.prerender_native_missing", "Cargo.toml", prerender::native_missing()).key("package.metadata.hermet.prerender.native").fix("[package.metadata.hermet.prerender]\nnative = \"<package that renders the pages>\"")),
                        Ok(_) => {}
                        Err(e) => problems.push(Diagnostic::new("site.prerender", "Cargo.toml", e).key("package.metadata.hermet.prerender")),
                    }
                }
                let has_files = !statics.is_empty() || !fixed.is_empty() || names_assets;
                let public_files = has_files || has_client_js || prerender;
                serves = public_files;
                match target::Resolved::from_config_json(text, public_files) {
                    Err(e) => problems.push(config_problem(e)),
                    Ok(env) => {
                        let toml = env.table.to_string();
                        let found = diagnose_wrangler(&toml)
                            .into_iter()
                            .chain(diagnose_wrangler_assets(&toml, has_files))
                            .chain(diagnose_bindings(&toml));
                        // The checks name an internal file; the configuration is the Rust file
                        problems.extend(found.map(|d| rust_config_diagnostic(in_mode(d, &env))));
                        web_analytics = env.web_analytics;
                        public_origin = env.public_origin.clone();
                        hermet_classes = env.hermet_classes();
                        service_worker = env.service_worker.clone();
                        *resolved_out = Some(env);
                    }
                }
            }
        }
    }

    // JS that moves Island fragments into their placeholders. Not needed, so not included, on sites without placeholders.
    // With no JS at all, head() is empty, {hermet:head} is not required, and the CSP script-src is 'none'
    if has_placeholders {
        assets.insert(
            0,
            asset("hermet-patch", &normalize_newlines(PATCH_JS), Kind::Inline),
        );
    }
    // CSS (plan 11.1, D39): Light DOM <style> and global.css are combined into one CSS for the site and emitted as one <style> in {hermet:head}
    // (decided 2026-11-18. As an external file, rendering waits for one round trip to fetch the CSS on a first visit. In V12, FCP went from 216 to 372 ms).
    // <style> inside Declarative Shadow DOM stays in the HTML. style-src lists the hashes of the emitted CSS and of the remaining <style>
    // Audio and video only when the site declares them (media in [package.metadata.hermet] in Cargo.toml)
    let media_src = media_sources_from(&manifest).unwrap_or_else(|e| {
        problems.push(
            Diagnostic::new("site.media", "Cargo.toml", e).key("package.metadata.hermet.media"),
        );
        Vec::new()
    });
    // The web app manifest and images the site places at fixed URLs (icons, etc.). Only when the site declares them (2026-11-22)
    let manifest_src = self_only_from(&manifest, "manifest").unwrap_or_else(|e| {
        problems.push(
            Diagnostic::new("site.manifest", "Cargo.toml", e)
                .key("package.metadata.hermet.manifest"),
        );
        false
    });
    let images_src = self_only_from(&manifest, "images").unwrap_or_else(|e| {
        problems.push(
            Diagnostic::new("site.images", "Cargo.toml", e).key("package.metadata.hermet.images"),
        );
        false
    });
    // Allowed external destinations after a form submission (form_redirects in [package.metadata.hermet] in Cargo.toml).
    // The same normalized list is used for the CSP form-action and for the runtime check (form_redirects in Generated)
    let form_redirects = form_redirect_origins_from(&manifest).unwrap_or_else(|e| {
        problems.push(
            Diagnostic::new("site.form_redirects", "Cargo.toml", e)
                .key("package.metadata.hermet.form_redirects"),
        );
        Vec::new()
    });
    // If any source is unreadable, do not go on to collecting CSS (which reads the same files again), so the same problem is not returned twice
    if problems.iter().any(|d| d.code == "site.unreadable") {
        return Err(problems);
    }
    let site = match collect_site_css_from(
        root,
        &extracted_templates,
        pre_scoped,
        pre_global_css,
        &statics,
        font_css != FontCss::Inline,
        css_mode,
        &base_path,
    ) {
        Ok(site) => site,
        Err(e) => {
            problems.extend(split_problems("css.invalid", "src", &e));
            return Err(problems);
        }
    };
    // Problems from the checks so far are returned together. From here on, build the output for a site without problems
    if !problems.is_empty() {
        return Err(problems);
    }
    // Order: hermet-patch (inline <script>), the CSS <style>, the Client Island JS.
    // When the CSS was an external <link>, putting the inline <script> after it kept the HTML from being parsed further until the CSS loaded
    // (V12, 2026-11-18). Now that it is a <style>, hermet-patch still comes first
    // The HTML parser converts CRLF and lone CR inside <style> and <script> to LF before comparing with the CSP hash.
    // So the same LF-normalized string is used for both the output and the hash (2026-11-18, fixed after review feedback.
    // With global.css saved with CRLF, the hash did not match and the whole site's CSS was refused by the CSP)
    let mut scoped_style_meta: Vec<(Vec<String>, String, String)> = Vec::new();
    let mut has_site_css = false;
    if css_mode == SiteCssMode::Split {
        if let Some(split) = &site.split {
            let base_css = normalize_newlines(&split.base);
            assert!(
                !base_css.to_ascii_lowercase().contains("</style"),
                "hermet: CSS containing the text </style cannot be written inside <style>"
            );
            let mut style_assets = Vec::with_capacity(1 + split.scoped.len());
            style_assets.push(asset("site", &base_css, Kind::Style));
            for entry in &split.scoped {
                let css = normalize_newlines(&entry.css);
                assert!(
                    !css.to_ascii_lowercase().contains("</style"),
                    "hermet: CSS containing the text </style cannot be written inside <style>"
                );
                let out = asset(&scoped_style_stem(&entry.rel), &css, Kind::Style);
                if !entry.classes.is_empty() {
                    scoped_style_meta.push((
                        entry.classes.clone(),
                        out.path.clone(),
                        out.integrity.clone(),
                    ));
                }
                style_assets.push(out);
            }
            has_site_css = !style_assets.is_empty();
            let at = usize::from(assets.first().is_some_and(|a| a.kind == Kind::Inline));
            assets.splice(at..at, style_assets);
        }
    } else if let Some(css) = &site.css {
        // Inline (D39) and external modes keep a single stylesheet (one <style> with one CSP hash, or one /assets/site.<hash>.css file).
        let css = normalize_newlines(css);
        assert!(
            !css.to_ascii_lowercase().contains("</style"),
            "hermet: CSS containing the text </style cannot be written inside <style>"
        );
        has_site_css = true;
        let at = usize::from(assets.first().is_some_and(|a| a.kind == Kind::Inline));
        assets.insert(at, asset("site", &css, Kind::Style));
    }
    // <style> kept inside Shadow DOM is emitted as written in the template, but the browser normalizes to LF before comparing, so the hash of the LF-normalized contents is listed
    // The site's CSS in files of their own (css = "external") is allowed by 'self', below, not by hashes
    let hashes: BTreeSet<String> = assets
        .iter()
        .filter(|a| a.kind == Kind::Style && !css_file)
        .map(|a| a.body.clone())
        .chain(site.inline_styles.iter().map(|s| normalize_newlines(s)))
        .map(|s| base64(&sha256(s.as_bytes())))
        .collect();
    let style_src: Vec<String> = hashes.iter().map(|h| format!("'sha256-{h}'")).collect();
    let mut head = String::new();
    let mut script_src = Vec::new();
    // When @font-face is in a separate file, load it under a hashed name and add 'self' to style-src
    // (external stylesheets cannot be allowed by hash. static/ cannot hold CSS, so these build-generated files are the only same-site CSS)
    let font_link = site
        .font_css
        .as_deref()
        .map(|css| public(&font_css_url(css)));
    let mut style_src = style_src;
    if font_link.is_some() || (css_file && has_site_css) {
        style_src.insert(0, "'self'".to_string());
    }
    // The import map (Issue #53), for a site with modules: the name a Client Island imports, the URL it is served at, and
    // the file's integrity. With the integrity there, import("<name>") passes the hash-only policy in every browser (the
    // file's hash is in script-src too). It is written before the first module script: a browser reads no import map after
    // a module has started to load. A site without modules gets none, and the <head> it got before
    //
    // Client Island JS that is loaded later (load="hover", "visible", "media …") is in the import map too, by its integrity
    // alone: the loader below loads it by its URL with import(), which passes the policy the same way. The loader is a
    // small inline script, allowed by its hash, written after the import map; a site without load gets none
    let import_map = (!modules.is_empty() || !later.is_empty()).then(|| {
        let urls: Vec<String> = modules.iter().map(|(_, m)| public(&m.path)).collect();
        let named: Vec<hermet_syntax::BuiltModule> = modules
            .iter()
            .zip(&urls)
            .map(|((name, m), path)| hermet_syntax::BuiltModule {
                name,
                path,
                integrity: &m.integrity,
            })
            .collect();
        client::import_map(&named, &later, &base_path)
    });
    let loader = (!later.is_empty()).then(|| client::loader(&later, &base_path));
    let import_map_tag = import_map
        .as_ref()
        .map(|map| format!("<script type=\"importmap\">{map}</script>"));
    let loader_tag = loader.as_ref().map(|loader| {
        assert!(
            !loader.contains("</"),
            "the loader containing </ cannot be written directly inside <script>"
        );
        format!("<script>{loader}</script>")
    });
    // Whether the head carries any script: JS loaded with the page, or the import map (and the loader) of modules and of Client Island JS loaded later
    let has_js = assets.iter().any(|a| a.kind != Kind::Style) || import_map.is_some();
    let mut import_map_written = false;
    let mut write_import_map = |head: &mut String, script_src: &mut Vec<String>| {
        if let (Some(map), Some(map_tag), false) =
            (&import_map, &import_map_tag, import_map_written)
        {
            head.push_str(map_tag);
            script_src.push(format!("'sha256-{}'", base64(&sha256(map.as_bytes()))));
            script_src.extend(
                modules
                    .iter()
                    .map(|(_, m)| &m.integrity)
                    .chain(later.iter().map(|l| &l.integrity))
                    .map(|integrity| format!("'sha256-{integrity}'")),
            );
            if let (Some(loader), Some(tag)) = (&loader, &loader_tag) {
                head.push_str(tag);
                script_src.push(format!("'sha256-{}'", base64(&sha256(loader.as_bytes()))));
            }
            import_map_written = true;
        }
    };
    let mut font_link_written = false;
    for a in &assets {
        if a.kind == Kind::Module {
            write_import_map(&mut head, &mut script_src);
        }
        match a.kind {
            // style-src allows it by the hash of these contents
            Kind::Style => {
                if !font_link_written {
                    font_link_written = true;
                    if let Some(url) = &font_link {
                        // Even with deferred, on a site where Hermet emits no JS (script-src is 'none'), load it normally without adding a script
                        if font_css == FontCss::Deferred && has_js {
                            let loader = font_css_loader(url);
                            head.push_str(&format!("<link rel=\"preload\" as=\"style\" href=\"{url}\"><script>{loader}</script><noscript><link rel=\"stylesheet\" href=\"{url}\"></noscript>"));
                            script_src
                                .push(format!("'sha256-{}'", base64(&sha256(loader.as_bytes()))));
                        } else {
                            head.push_str(&format!("<link rel=\"stylesheet\" href=\"{url}\">"));
                        }
                    }
                }
                if css_file {
                    // css = "external": hashed stylesheets with SRI integrity; policy allows them with 'self'
                    head.push_str(&hermet_syntax::stylesheet_link(
                        &public(&a.path),
                        &a.integrity,
                    ));
                } else {
                    head.push_str(&format!("<style>{}</style>", a.body))
                }
            }
            Kind::Module => {
                // The one form of a Client Island's <script> (hermet-syntax): the Shared Renderer finds it in the head by it
                head.push_str(&hermet_syntax::module_script(
                    &public(&a.path),
                    &a.integrity,
                ));
                script_src.push(format!("'sha256-{}'", a.integrity));
            }
            Kind::Inline => {
                // hermet-patch is not a module, so it is defined before the streamed fragments (plan 8.1).
                // As an external file, rendering would stop during the round trip to fetch it, so it is written directly in <head> (V12; the CSP allows it by the same hash)
                assert!(
                    !a.body.contains("</"),
                    "hermet-patch containing </ cannot be written directly inside <script>"
                );
                head.push_str(&format!("<script>{}</script>", a.body));
                script_src.push(format!("'sha256-{}'", a.integrity));
            }
        }
    }
    // A site whose modules no Client Island of its own loads yet (or whose Client Island JS is one bundle, written above)
    write_import_map(&mut head, &mut script_src);
    // A site with a Service Worker (Config::service_worker; Issue #39): every page the Worker renders registers it, with
    // the same inline script as the generated pages (static generation adds it to the ones that do not have it), allowed
    // by its hash. Registering needs two more things from the policy, below: worker-src 'self', and one Trusted Types
    // policy in place of 'none' (register() takes a TrustedScriptURL; the policy passes /sw.js and nothing else)
    let registers = match &service_worker {
        Some(target::ServiceWorker::Scope(scope)) => {
            head.push_str(&format!(
                "<script>{}</script>",
                service_worker::registration_script(scope, &base_path)
            ));
            script_src.push(service_worker::registration_hash(scope, &base_path));
            true
        }
        Some(target::ServiceWorker::Removed) | None => false,
    };
    let or_none = |v: &[String]| {
        if v.is_empty() {
            "'none'".to_string()
        } else {
            v.join(" ")
        }
    };
    // If the public files include images, allow img-src, and if they include fonts, font-src, for the same site only (plan 11.2).
    // img-src is also added when the site declares images in Cargo.toml (icons placed at fixed URLs, etc.)
    // Of assets/, the images and fonts the CSS names are known here, and the ones asset_url! names are added once the site is compiled (assets::publish)
    let mut media = String::new();
    // Images and a web app manifest in public/ are allowed the same way (the build sees them, so no declaration is needed)
    let static_images = statics.iter().any(|f| f.kind == StaticKind::Image);
    let static_fonts = statics.iter().any(|f| f.kind == StaticKind::Font);
    // The images of an image route (ImageRoute) are this site's own, and only a mode with the Images binding has one
    let resizes = resolved_out
        .as_ref()
        .is_some_and(|env| env.images_binding().is_some());
    if images_src || static_images || resizes || fixed.iter().any(|f| f.kind == FixedKind::Image) {
        media.push_str("; img-src 'self'");
    }
    if static_fonts {
        media.push_str("; font-src 'self'");
    }
    if !media_src.is_empty() {
        media.push_str(&format!("; media-src {}", media_src.join(" ")));
    }
    if manifest_src || fixed.iter().any(|f| f.kind == FixedKind::Manifest) {
        media.push_str("; manifest-src 'self'");
    }
    let form_action = std::iter::once("'self'")
        .chain(form_redirects.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ");
    // Cloudflare Web Analytics, when the mode asks for it (Config::web_analytics()): on a proxied domain Cloudflare adds
    // <script type="module" src="https://static.cloudflareinsights.com/beacon.min.js/…"> to the HTML on its way out, after
    // this policy was written, so no hash can name it; the one host is named. The script reports to /cdn-cgi/rum on the
    // page's own host, which connect-src 'self' already allows (seen on hermet.build, 2026-11-30)
    if web_analytics {
        script_src.push(WEB_ANALYTICS_SCRIPT_HOST.to_string());
    }
    let csp = format!(
        // connect-src 'self': lets Client Islands call their own site's API with fetch() (plan chapter 12)
        // require-trusted-types-for 'script': the browser rejects assigning strings to innerHTML and similar sinks (D36)
        // trusted-types 'none': also closes the loophole of the site's JS creating its own policy to pass strings through
        "default-src 'none'; script-src {}; style-src {}; connect-src 'self'{media}; base-uri 'none'; form-action {form_action}; frame-ancestors 'none'; require-trusted-types-for 'script'; trusted-types {}",
        or_none(&script_src),
        or_none(&style_src),
        if registers { format!("{}; worker-src 'self'", service_worker::TRUSTED_TYPES_POLICY) } else { "'none'".to_string() }
    );
    if let Err(problem) = check_csp_size(&csp) {
        return Err(vec![Diagnostic::new("csp.too_large", "src", problem)]);
    }

    // The URLs of the files in public/: the manifest stops a route written at one of them (Static Assets answers first)
    // /sw.js of a site that declares a Service Worker (or its removal) is one more: static generation writes that file
    let fixed_files: Vec<&str> = fixed
        .iter()
        .map(|f| f.url.as_str())
        .chain(
            service_worker
                .is_some()
                .then_some(service_worker::SCRIPT_URL),
        )
        .collect();
    // The Client Island JS a page gets only when it has the element (for="x-…"): the Shared Renderer takes the others out of the
    // page's head, and the Gate sends one ahead of a Server Island's fragment that needs it. The policy does not change
    // with the page: it allows every script of the site, as before
    let page_scripts: Vec<String> = for_elements
        .iter()
        .filter_map(|(elements, path)| assets.iter().find(|a| a.path == *path).map(|a| format!("::hermet::ElementScript {{ elements: &{elements:?}, src: {:?}, integrity: {:?} }}", public(&a.path), a.integrity)))
        .collect();
    // Per-template scoped stylesheets (external mode): the Shared Renderer (or static generation after assemble) drops unused ones from
    // {hermet:head}, and the Gate prepends any needed by a streamed Server Island fragment. The shared base stylesheet is never listed here.
    let page_styles: Vec<String> = scoped_style_meta
        .iter()
        .map(|(classes, path, integrity)| {
            let tag = hermet_syntax::stylesheet_link(&public(path), integrity);
            format!("::hermet::PageStyle {{ classes: &{classes:?}, tag: {tag:?} }}")
        })
        .collect();
    // Site-wide lazy-island head metadata: when a page has no lazy custom element, no data-island placeholder, and
    // no retained <script type="module">, the Shared Renderer (or static generation after assemble) drops the inline
    // loader, and also drops the import map when the site has no src/modules/ entries. The site-wide CSP is unchanged.
    let lazy_head = if let Some(loader_tag) = &loader_tag {
        let lazy_elements: Vec<&str> = later
            .iter()
            .flat_map(|l| l.elements.iter().map(String::as_str))
            .collect();
        let prunable_map = if modules.is_empty() {
            import_map_tag
                .as_deref()
                .map(|t| format!("Some({t:?})"))
                .unwrap_or_else(|| "None".to_string())
        } else {
            "None".to_string()
        };
        format!(
            "Some(::hermet::LazyHead {{ elements: &{lazy_elements:?}, loader_tag: {loader_tag:?}, prunable_import_map_tag: {prunable_map} }})"
        )
    } else {
        "None".to_string()
    };
    // Only Client Island JS is served (hermet-patch and CSS are written directly in <head>). It is not put into the Gate's Wasm;
    // it is served from Static Assets (run writes it to .hermet/public/; the [assets] setting was checked above)
    // With css = "external" the site's CSS is one more file (/assets/site.<hash>.css)
    let files: Vec<(String, String)> = assets
        .iter()
        .filter(|a| a.kind == Kind::Module || (css_file && a.kind == Kind::Style))
        .map(|a| (&a.path, &a.body))
        .chain(later.iter().map(|l| (&l.path, &l.body)))
        .chain(modules.iter().map(|(_, m)| (&m.path, &m.body)))
        .map(|(path, body)| (path.clone(), body.clone()))
        .collect();
    // A render package of its own has no public folder to write them to (it is built for the build machine, and does
    // not know the site's folder): its render program carries them and writes them with the pages (Issue #125)
    let carried: Vec<String> = if carries_files {
        files
            .iter()
            .map(|(path, body)| format!("({path:?}, {body:?})"))
            .collect()
    } else {
        Vec::new()
    };
    // What the HTML of a page depends on outside the page's own Rust (see `html_key`): the files the site serves are the
    // ones in static/ (the URL has the hash of the contents), in public/, and the JS and CSS written to /assets/. Of
    // assets/, the ones the CSS names; the ones asset_url! names are added to the key once the site is compiled (assets::publish)
    let served = statics
        .iter()
        .zip(static_hashes.iter())
        .map(|(f, hash)| (f.url.clone(), *hash))
        .chain(fixed.iter().map(|f| (f.url.clone(), sha256(&f.bytes))))
        .chain(
            files
                .iter()
                .map(|(path, body)| (path.clone(), sha256(body.as_bytes()))),
        )
        .collect();
    let html_key = html_key(
        &head,
        &csp,
        public_origin.as_deref(),
        &base_path,
        served,
        template_hashes,
    );
    let code = format!(
        "::hermet::Generated {{ head: {head:?}, csp: {csp:?}, form_redirects: &{form_redirects:?}, fixed_files: &{fixed_files:?}, public_origin: {public_origin:?}, base_path: {base_path:?}, page_scripts: &[{}], files: &[{}], html_key: {html_key:?}, websocket_classes: {}, page_styles: &[{}], lazy_head: {lazy_head} }}",
        page_scripts.join(", "),
        carried.join(", "),
        // The reference is what puts the code that tells the record into the Worker: written only where the classes
        // are. A Worker with the record alone gets the revocation's part of it, and nothing of the routes'
        match hermet_classes {
            [Some(true), _] => "Some(&::hermet::WEBSOCKET_CLASSES)",
            [_, Some(true)] => "Some(&::hermet::REVOCATION_RECORD)",
            _ => "None",
        },
        page_styles.join(", "),
    );
    let assets = if assets::in_use(root) {
        assets::section(&statics, &csp, serves, &html_key)
    } else {
        String::new()
    };
    Ok(GeneratedParts {
        code,
        assets,
        island_js: files,
        statics,
        fixed,
        font_css: site.font_css,
    })
}

/// One value for everything a page's HTML depends on outside the page's own Rust: the first 128 bits of the SHA-256 (32
/// hex characters) of
/// - what Hermet writes at `{hermet:head}` (the inline CSS and JS, the tags of the JS and CSS files),
/// - the Content-Security-Policy the Gate sends with the page,
/// - the site's public origin (the page's `rel="canonical"` is written with it), and its base path (every URL of the site in
///   the page is),
/// - every file the site serves, as (URL, hash of the contents): `static/` (of `assets/`, the files the site names; a file
///   nobody names is not in the value), `public/`, and the JS and CSS in `/assets/`,
/// - every template under `src/`, as (path, hash of the file),
/// - the version of Hermet, whose Gate finishes the HTML the Shared Renderer returned. It is the release number of this crate
///   (`CARGO_PKG_VERSION`), not a commit: a site that names Hermet by a path, a branch or a commit can build with two
///   different Hermets under one number, and they give the same value here. The site raises the page's version then.
///
/// A page that chose to be kept across deploys (`Page::keep_across_deploys`) is cached under this value. Two builds with
/// the same value serve the same files under the same policy from the same templates, so the HTML one of them rendered
/// names nothing the other does not serve; a build that changes any of them has another value, and renders the page
/// again. It is one value for the site: which page uses which file is not followed, so a change to CSS that a page does
/// not use ends its entry too. What it does not see is the site's Rust, and what a dependency writes: for those the page
/// carries a version of its own, which the site raises.
fn html_key(
    head: &str,
    csp: &str,
    public_origin: Option<&str>,
    base_path: &str,
    mut served: Vec<(String, [u8; 32])>,
    mut templates: Vec<(String, [u8; 32])>,
) -> String {
    served.sort();
    templates.sort();
    // One line per part, each value a hash or a quoted text, so that no part can be read as another
    let mut text = format!(
        "hermet {}\nhead {}\ncsp {}\norigin {:?}\n",
        env!("CARGO_PKG_VERSION"),
        hex(&sha256(head.as_bytes())),
        hex(&sha256(csp.as_bytes())),
        public_origin
    );
    // Only for a site that has one: the pages kept by a site without stay
    if !base_path.is_empty() {
        text.push_str(&format!("base path {base_path:?}\n"));
    }
    for (kind, list) in [("file", &served), ("template", &templates)] {
        for (name, hash) in list {
            text.push_str(&format!("{kind} {name:?} {}\n", hex(hash)));
        }
    }
    hex(&sha256(text.as_bytes())[..16])
}

/// Where a site's ES modules are, relative to the site's folder (Issue #53).
const MODULES_DIR: &str = "src/modules";

/// One file of `src/modules/`.
struct ModuleFile {
    /// The name a Client Island imports it by, and the name part of its URL (`/assets/<name>.<hash>.js`): the file name without `.js`
    name: String,
    /// The path relative to the site's folder (`src/modules/chart.js`)
    rel: String,
    body: String,
}

/// The site's modules: every file directly in `src/modules/`, in the order of their names. A site without the folder has none.
///
/// A module is one `.js` file, an ES module with nothing to import statically: a library's single-file build, or code two
/// Client Islands share. The folder holds nothing else, so a file the build would leave out is reported and not skipped
/// (a `chart.mjs` there would be imported by a name the import map does not have, and fail only in the browser).
fn collect_modules(root: &Path) -> Result<Vec<ModuleFile>, Vec<Diagnostic>> {
    let dir = root.join(MODULES_DIR);
    let unreadable = |e: std::io::Error| {
        vec![Diagnostic::new(
            "site.unreadable",
            MODULES_DIR,
            format!("cannot read: {e}"),
        )]
    };
    // The folder and what is in it are looked at as they are, not through a link (as in static/ and public/): every file
    // here is served to everyone, and a link could name a file outside the site's folder
    match fs::symlink_metadata(&dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(unreadable(e)),
        Ok(m) if m.file_type().is_symlink() => {
            return Err(vec![Diagnostic::new("module.invalid", MODULES_DIR, "src/modules/ is a symbolic link. Put the modules in src/modules/ itself (the link's target would be served to everyone)")]);
        }
        Ok(_) => {}
    }
    let mut entries: Vec<(PathBuf, fs::FileType)> = Vec::new();
    for entry in fs::read_dir(&dir).map_err(unreadable)? {
        let entry = entry.map_err(unreadable)?;
        // DirEntry::file_type does not follow links
        entries.push((entry.path(), entry.file_type().map_err(unreadable)?));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut found = Vec::new();
    let mut problems = Vec::new();
    for (path, kind) in entries {
        let file_name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let rel = format!("{MODULES_DIR}/{file_name}");
        // Hidden entries (.DS_Store, .gitkeep) are not modules and are never served: an OS or an editor puts them there, not the site
        if file_name.starts_with('.') {
            continue;
        }
        if kind.is_symlink() {
            problems.push(Diagnostic::new("module.invalid", rel, "symbolic links are not allowed. Put the file itself in src/modules/ (the link's target would be served to everyone)"));
            continue;
        }
        let name = match file_name.strip_suffix(".js") {
            Some(name) if kind.is_file() => name.to_string(),
            _ => {
                problems.push(Diagnostic::new("module.invalid", rel, "src/modules/ holds only .js files, each one ES module, directly in the folder (no subfolders, no other kinds of file)"));
                continue;
            }
        };
        if !asset_name_ok(&name) {
            problems.push(Diagnostic::new("module.invalid", rel, "the name is what a Client Island imports the module by, and part of its URL: use only lowercase letters, digits, - and _ before .js"));
            continue;
        }
        match fs::read_to_string(&path) {
            Ok(body) => found.push(ModuleFile { name, rel, body }),
            Err(e) => problems.push(Diagnostic::new(
                "module.invalid",
                rel,
                format!("cannot read as UTF-8 text: {e}"),
            )),
        }
    }
    if problems.is_empty() {
        Ok(found)
    } else {
        Err(problems)
    }
}

/// The site's CSS (plan 11.1, D39).
#[derive(Debug)]
pub struct SiteCss {
    /// The combined CSS (with `@layer`). `None` if there is neither a Light DOM `<style>` nor `global.css`
    pub css: Option<String>,
    /// The site's CSS split into the shared base stylesheet (`@layer` order + `global.css`) and per-template scoped stylesheets.
    pub split: Option<hermet_syntax::css::SplitSiteCss>,
    /// Contents of the `<style>` kept in the HTML (inside Declarative Shadow DOM). Covered by CSP hashes
    pub inline_styles: Vec<String>,
    /// Its contents when `@font-face` alone goes into a separate file (`HERMET_FONT_CSS=external`).
    /// Served as `/static/fonts.<hash>.css` with a hash of the contents and loaded with `<link rel="stylesheet">` (the comparison in plan 11.2)
    pub font_css: Option<String>,
}

/// Where `@font-face` goes. Set with `font_css` in `[package.metadata.hermet]` in the site's Cargo.toml (default `"inline"`; plan 11.2).
/// For comparisons, the `HERMET_FONT_CSS` environment variable takes precedence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontCss {
    /// In the `<style>` of every HTML response
    Inline,
    /// In a separate file loaded with `<link rel="stylesheet">` (rendering waits for it)
    External,
    /// In a separate file loaded without blocking rendering: `<link rel="preload" as="style">` starts the fetch, and a small
    /// script allowed by hash adds `<link rel="stylesheet">` (a stylesheet added by a script does not block rendering).
    /// A `<link>` inside `<noscript>` covers the no-JS case. Fonts use `font-display: swap`, so text is drawn in
    /// a system font until they arrive (2026-11-20, added to reduce the first-load delay of the external file)
    Deferred,
}

/// Parsed `Cargo.toml` for a single build, so `[package.metadata.hermet]` settings are read and parsed once.
pub(crate) struct SiteManifest {
    parsed: Result<Option<toml::Table>, String>,
}

impl SiteManifest {
    pub(crate) fn load(root: &Path) -> Self {
        #[cfg(test)]
        build_counters::inc_manifest_parse();
        let parsed = match fs::read_to_string(root.join("Cargo.toml")) {
            Ok(text) => parse_toml(&text, "Cargo.toml").map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("cannot read Cargo.toml: {e}")),
        };
        Self { parsed }
    }

    pub(crate) fn setting(&self, key: &str) -> Result<Option<&toml::Value>, String> {
        match &self.parsed {
            Ok(Some(table)) => Ok(lookup(table, &["package", "metadata", "hermet", key])),
            Ok(None) => Ok(None),
            Err(e) => Err(e.clone()),
        }
    }
}

/// An unknown value stops the build (a misspelling used to silently become inline. 2026-11-20, fixed in review).
pub fn font_css_mode(root: &Path) -> Result<FontCss, String> {
    font_css_mode_from(&SiteManifest::load(root))
}

fn font_css_mode_from(manifest: &SiteManifest) -> Result<FontCss, String> {
    // When empty, treat it as unset and defer to Cargo.toml (when "site" is chosen in CI)
    let env = std::env::var("HERMET_FONT_CSS")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let (v, from) = match env {
        Some(v) => (Some(v), "the HERMET_FONT_CSS environment variable"),
        None => {
            let from = "[package.metadata.hermet] font_css in Cargo.toml";
            match manifest.setting("font_css")? {
                None => (None, from),
                Some(toml::Value::String(v)) => (Some(v.clone()), from),
                Some(other) => return Err(format!("{from} must be a string: {other}")),
            }
        }
    };
    match v.as_deref() {
        None | Some("inline") => Ok(FontCss::Inline),
        Some("external") => Ok(FontCss::External),
        Some("deferred") => Ok(FontCss::Deferred),
        Some(other) => Err(format!(
            "{from} must be \"inline\", \"external\", or \"deferred\": {other}"
        )),
    }
}

/// How the site's CSS is emitted (`[package.metadata.hermet] css` in Cargo.toml; default `"inline"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteCssMode {
    /// Default: one `<style>` in every page (single CSP hash, zero extra requests).
    Inline,
    /// One content-hashed file (`/assets/site.<hash>.css`) that every page links to (Issue #127).
    External,
    /// Opt-in: shared base file (`/assets/site.<hash>.css` with `@layer` order, `global.css`, and `@keyframes`)
    /// plus per-template `/assets/style-<slug>.<hash>.css` pruned per page and injected for Server Islands.
    Split,
}

/// Reads `[package.metadata.hermet] css` from the site's Cargo.toml (`"inline"`, `"external"`, or `"split"`).
/// An unknown value stops the build.
pub fn css_mode(root: &Path) -> Result<SiteCssMode, String> {
    css_mode_from(&SiteManifest::load(root))
}

fn css_mode_from(manifest: &SiteManifest) -> Result<SiteCssMode, String> {
    let from = "[package.metadata.hermet] css in Cargo.toml";
    match manifest.setting("css")? {
        None => Ok(SiteCssMode::Inline),
        Some(toml::Value::String(v)) if v == "inline" => Ok(SiteCssMode::Inline),
        Some(toml::Value::String(v)) if v == "external" => Ok(SiteCssMode::External),
        Some(toml::Value::String(v)) if v == "split" => Ok(SiteCssMode::Split),
        Some(toml::Value::String(v)) => Err(format!(
            "{from} must be \"inline\", \"external\", or \"split\": {v}"
        )),
        Some(other) => Err(format!("{from} must be a string: {other}")),
    }
}

/// Whether the site's CSS goes into external file(s) (`css = "external"` or `css = "split"`)
/// instead of a `<style>` in every page.
pub fn css_external(root: &Path) -> Result<bool, String> {
    Ok(css_mode(root)? != SiteCssMode::Inline)
}

/// Whether `@font-face` goes in a separate file (`external` or `deferred`).
pub fn font_css_external(root: &Path) -> Result<bool, String> {
    Ok(font_css_mode(root)? != FontCss::Inline)
}

/// The script written directly in `<head>` with `deferred` that adds the font CSS. The CSP allows it by the hash of these contents.
pub fn font_css_loader(url: &str) -> String {
    format!("(function(){{var l=document.createElement(\"link\");l.rel=\"stylesheet\";l.href=\"{url}\";document.head.appendChild(l)}})()")
}

/// Sources audio and video may be loaded from (CSP `media-src`). Declared with `media = ["self", "blob"]` in `[package.metadata.hermet]` in the site's Cargo.toml
/// (Houbun's request R3a; 2026-11-19; plan 11.2). If not set, it is empty and no `media-src` is added (`default-src 'none'` stays, so nothing can play).
/// Only `"self"` (same-site URLs) and `"blob"` (`blob:` URLs created by the page's JS) are allowed.
/// Only the page's own JS can create `blob:` URLs, and script-src is hash-only with Trusted Types, so injected code has no way to create one.
/// Once stage 3 of D32 can return audio from same-site URLs, `blob` can be removed.
pub fn media_sources(root: &Path) -> Result<Vec<&'static str>, String> {
    media_sources_from(&SiteManifest::load(root))
}

fn media_sources_from(manifest: &SiteManifest) -> Result<Vec<&'static str>, String> {
    const USAGE: &str = "[package.metadata.hermet] media in Cargo.toml must be an array of strings (for example media = [\"self\", \"blob\"])";
    let items = match manifest.setting("media")? {
        None => return Ok(Vec::new()),
        Some(toml::Value::Array(items)) => items,
        Some(other) => return Err(format!("{USAGE}: {other}")),
    };
    let (mut own, mut blob) = (false, false);
    for item in items {
        match item.as_str() {
            Some("self") => own = true,
            Some("blob") => blob = true,
            _ => return Err(format!("[package.metadata.hermet] media in Cargo.toml accepts only \"self\" and \"blob\": {item}")),
        }
    }
    Ok([(own, "'self'"), (blob, "blob:")]
        .into_iter()
        .filter(|(on, _)| *on)
        .map(|(_, s)| s)
        .collect())
}

/// Reads declarations that allow the same site only (`manifest = ["self"]`, `images = ["self"]` in `[package.metadata.hermet]`). True if declared.
/// Only `["self"]` or `[]` (same as not declared) is allowed (2026-11-22; a reduced form of proposal 8 in learn-workers-rs's findings notes).
///
/// - `manifest`: adds `manifest-src 'self'` to the CSP, to load the web app manifest (`<link rel="manifest">`)
/// - `images`: adds `img-src 'self'` to the CSP, to load images the site places at fixed URLs (`/favicon.png`, `/icons/…`)
///   (images in `static/` get it without a declaration)
///
/// Placing the files and writing the `<link>` remain the site's job. Hermet only handles the CSP. Pages the Worker renders and
/// static generation pages get the same CSP (previously the site fixed the static generation pages' `_headers` by hand, and Worker pages could not get it).
pub fn self_only(root: &Path, key: &str) -> Result<bool, String> {
    self_only_from(&SiteManifest::load(root), key)
}

fn self_only_from(manifest: &SiteManifest, key: &str) -> Result<bool, String> {
    let usage = format!(
        "[package.metadata.hermet] {key} in Cargo.toml must be [\"self\"] (same site only)"
    );
    let items = match manifest.setting(key)? {
        None => return Ok(false),
        Some(toml::Value::Array(items)) => items,
        Some(other) => return Err(format!("{usage}: {other}")),
    };
    for item in items {
        if item.as_str() != Some("self") {
            return Err(format!("{usage}. Only \"self\" is allowed: {item}"));
        }
    }
    Ok(!items.is_empty())
}

/// External sites the browser may be sent to after a form submission (CSP `form-action`). Declared with
/// `form_redirects = ["https://pay.example.com"]` in `[package.metadata.hermet]` in the site's Cargo.toml (2026-11-20).
/// CSP `form-action` also applies to redirect targets after a form submission, so with only `'self'`,
/// the browser blocks the 303 from `Redirect::external` (verified in Chromium).
///
/// Only HTTPS origins (`https://` plus a host name, and a port if needed) are allowed. Paths, queries, `#`, `*`, user names, and IP addresses are refused.
/// Parsed with the same `url` crate as at runtime and returned in its origin form (lowercase, no default port, internationalized domains as `xn--`).
/// At runtime, the origin taken the same way from the destination URL is compared with this list as a string.
pub fn form_redirect_origins(root: &Path) -> Result<Vec<String>, String> {
    form_redirect_origins_from(&SiteManifest::load(root))
}

fn form_redirect_origins_from(manifest: &SiteManifest) -> Result<Vec<String>, String> {
    const USAGE: &str = "[package.metadata.hermet] form_redirects in Cargo.toml must be an array of strings (for example form_redirects = [\"https://pay.example.com\"])";
    let items = match manifest.setting("form_redirects")? {
        None => return Ok(Vec::new()),
        Some(toml::Value::Array(items)) => items,
        Some(other) => return Err(format!("{USAGE}: {other}")),
    };
    let mut origins = Vec::new();
    for item in items {
        let text = item.as_str().ok_or_else(|| format!("{USAGE}: {item}"))?;
        let origin = normalize_form_origin(text).map_err(|why| format!("{text:?} in [package.metadata.hermet] form_redirects in Cargo.toml is not allowed ({why})"))?;
        if !origins.contains(&origin) {
            origins.push(origin);
        }
    }
    Ok(origins)
}

/// Normalizes one `form_redirects` entry into an origin. Parsed with the same `url` crate as at runtime (hermet's `form_redirect_check`) and
/// put into the `origin().ascii_serialization()` form (2026-11-20, switched from hand-written normalization after an external review. Previously a hexadecimal
/// IPv4 (`0x7f.0x1`) passed the build, became `127.0.0.1` at runtime, and the check returned 500).
fn normalize_form_origin(text: &str) -> Result<String, &'static str> {
    if text.chars().any(|c| c.is_control() || c.is_whitespace()) || text.contains('\\') {
        return Err("whitespace, control characters, and \\ are not allowed");
    }
    // Check the path on the input before parsing. The URL parser folds /checkout/.. into /, so checking only the parsed result would let a setting with a path through
    let rest = text
        .get(..8)
        .filter(|s| s.eq_ignore_ascii_case("https://"))
        .map(|_| &text[8..])
        .ok_or("only origins starting with https:// are allowed")?;
    let after_host = rest.find(['/', '?', '#']).map_or("", |at| &rest[at..]);
    if !after_host.is_empty() && after_host != "/" {
        return Err("paths, queries, and # are not allowed. Write only the origin (https:// and the host name)");
    }
    let url = url::Url::parse(text).map_err(|_| "not a valid URL")?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("user names are not allowed");
    }
    match url.host() {
        Some(url::Host::Domain(host)) => {
            // The URL standard allows * and the like in host names, so only DNS name forms (lowercase letters, digits, -) are allowed. Internationalized domains are already in xn-- form
            let label_ok = |l: &str| {
                !l.is_empty()
                    && l.len() <= 63
                    && !l.starts_with('-')
                    && !l.ends_with('-')
                    && l.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            };
            if !host.split('.').all(label_ok) {
                return Err("the host name may contain only alphanumeric characters, -, and . (* is not allowed)");
            }
        }
        Some(_) => return Err("IP addresses are not allowed. Use a host name"),
        None => return Err("missing host name"),
    }
    if url.port() == Some(0) {
        return Err("the port must be a number from 1 to 65535");
    }
    Ok(url.origin().ascii_serialization())
}

/// Served path of `@font-face` in a separate file.
pub fn font_css_url(css: &str) -> String {
    format!("/static/fonts.{}.css", &hex(&sha256(css.as_bytes()))[..16])
}

/// Collects CSS from the HTML in `src/` and combines it into one. If `src/global.css` exists, it goes into the first layer.
/// Unreadable CSS and name collisions are errors with the file and line.
/// The macro runs the same `scope_file` on the same files, so the class names converted here match the class names in the rendered HTML.
pub fn collect_site_css(root: &Path) -> Result<SiteCss, String> {
    let mut files = Vec::new();
    collect_html(&root.join("src"), &mut files)?;
    files.sort();
    let mut extracted_templates = Vec::with_capacity(files.len());
    for file in &files {
        let rel = file
            .strip_prefix(root.join("src"))
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        let src = fs::read_to_string(file).map_err(|e| format!("cannot read {rel}: {e}"))?;
        // Removing <script> shifts lines up, so line numbers in errors are mapped back to the original file
        #[cfg(test)]
        build_counters::inc_html_parse();
        extracted_templates.push((rel, hermet_syntax::extract_scripts_mapped(&src)));
    }
    collect_site_css_with(root, &extracted_templates, None, None, None, None, None, "")
}

struct ScopedTemplates {
    scoped: Vec<(String, hermet_syntax::css::Scoped)>,
    inline_styles: Vec<String>,
    problems: Vec<String>,
}

fn scope_extracted_templates(
    extracted_templates: &[(String, hermet_syntax::Extracted)],
) -> ScopedTemplates {
    let mut scoped = Vec::with_capacity(extracted_templates.len());
    let mut inline_styles = Vec::new();
    let mut problems = Vec::new();
    for (rel, extracted) in extracted_templates {
        #[cfg(test)]
        build_counters::inc_scope_file();
        match scope_file(rel, &extracted.html) {
            Ok(s) => {
                inline_styles.extend(s.inline_styles.iter().cloned());
                scoped.push((rel.clone(), s));
            }
            Err(e) => problems.push(format!(
                "{rel}:{}: {}",
                extracted.original_line(e.line),
                e.msg
            )),
        }
    }
    ScopedTemplates {
        scoped,
        inline_styles,
        problems,
    }
}

fn read_global_css(root: &Path) -> Result<Option<String>, String> {
    let global_path = root.join("src").join("global.css");
    #[cfg(test)]
    build_counters::inc_global_css_read();
    match fs::read_to_string(&global_path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", global_path.display())),
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_site_css_from(
    root: &Path,
    extracted_templates: &[(String, hermet_syntax::Extracted)],
    scoped_in: Option<ScopedTemplates>,
    global_css_in: Option<Result<Option<String>, String>>,
    statics: &[StaticFile],
    font_css_external: bool,
    css_mode: SiteCssMode,
    base_path: &str,
) -> Result<SiteCss, String> {
    collect_site_css_with(
        root,
        extracted_templates,
        scoped_in,
        global_css_in,
        Some(statics),
        Some(font_css_external),
        Some(css_mode),
        base_path,
    )
}

#[allow(clippy::too_many_arguments)]
fn collect_site_css_with(
    root: &Path,
    extracted_templates: &[(String, hermet_syntax::Extracted)],
    scoped_in: Option<ScopedTemplates>,
    mut global_css_in: Option<Result<Option<String>, String>>,
    statics_in: Option<&[StaticFile]>,
    font_css_external_in: Option<bool>,
    css_mode_in: Option<SiteCssMode>,
    base_path: &str,
) -> Result<SiteCss, String> {
    #[cfg(test)]
    build_counters::inc_css_collect_pass();
    let ScopedTemplates {
        mut scoped,
        inline_styles,
        problems,
    } = scoped_in.unwrap_or_else(|| scope_extracted_templates(extracted_templates));
    if !problems.is_empty() {
        return Err(problems.join("\n"));
    }
    // url("…") names a file in static/ or assets/ by its path relative to the folder: a font inside @font-face (global.css), an image
    // anywhere else. Rewrite it to the served path (plan 11.2; images since 2026-12-07). The CSP allows the images of the
    // same site when a file is named here
    let folder = assets::folder(root);
    let loaded_statics;
    let statics: &[StaticFile] = match statics_in {
        Some(s) => s,
        None => {
            let global_css_res = global_css_in.get_or_insert_with(|| read_global_css(root));
            if !matches!(global_css_res, Ok(None))
                || scoped.iter().any(|(_, s)| assets::has_css_url(&s.css))
            {
                loaded_statics = if folder == assets::STATIC_DIR {
                    collect_static(root)?
                } else {
                    assets::named_in_css(
                        root,
                        scoped.iter().map(|(_, s)| s.css.as_str()),
                        global_css_res.as_ref().ok().and_then(|g| g.as_deref()),
                    )?
                };
                &loaded_statics
            } else {
                &[]
            }
        }
    };
    let resolve = |p: &str, font: bool| {
        let kind = if font {
            StaticKind::Font
        } else {
            StaticKind::Image
        };
        statics
            .iter()
            .find(|f| f.rel == p && f.kind == kind)
            .map(|f| format!("{base_path}{}", f.url))
    };
    // Where every file a url() names is served, once it is rewritten
    let served = format!("{base_path}/static/");
    for (rel, s) in &mut scoped {
        if assets::has_css_url(&s.css) {
            // The line is one of the collected CSS, not of the file: leave it out
            s.css =
                hermet_syntax::css::rewrite_static_urls(&s.css, folder, &resolve).map_err(|e| {
                    format!(
                        "{rel}: {}",
                        e.split_once(": ").map_or(e.as_str(), |(_, msg)| msg)
                    )
                })?;
        }
    }
    // global.css is optional. Skip it only when it does not exist (NotFound); any other read failure (not UTF-8, read error) stops the build
    // (2026-11-18, fixed after review feedback. Previously everything was treated as "missing", so a build could ship with the reset and shared classes silently gone)
    let global = match global_css_in.unwrap_or_else(|| read_global_css(root))? {
        Some(text) => Some(
            hermet_syntax::css::rewrite_static_urls(&text, folder, &resolve)
                .map_err(|e| format!("global.css: {e}"))?,
        ),
        None => None,
    };
    // Even on a site with only Declarative Shadow DOM <style>, return the hashes of the kept <style> (the CSP needs them)
    // If @font-face is set to go in a separate file, extract it from global.css (ordinary styles stay inline as in 11.1)
    let (font_css, global) = match global {
        Some(g) => {
            let external = match font_css_external_in {
                Some(v) => v,
                None => font_css_external(root)?,
            };
            if external {
                // Run the same checks as for inline on the whole global.css before splitting (2026-11-19, fixed after review feedback.
                // Previously only the remainder after splitting was checked by site_css, so an unclosed ( inside @font-face passed only when external)
                hermet_syntax::css::check_global(&g, base_path)
                    .map_err(|e| format!("global.css: {e}"))?;
                let (fonts, rest) = hermet_syntax::css::split_font_faces(&g);
                let fonts = hermet_syntax::css::minify(&normalize_newlines(&fonts));
                (Some(fonts).filter(|f| !f.is_empty()), Some(rest))
            } else {
                (None, Some(g))
            }
        }
        None => (None, None),
    };
    if global.is_none() && scoped.iter().all(|(_, s)| s.css.is_empty()) {
        return Ok(SiteCss {
            css: None,
            split: None,
            inline_styles,
            font_css,
        });
    }
    let css_mode = match css_mode_in {
        Some(mode) => mode,
        None => css_mode(root)?,
    };
    if css_mode == SiteCssMode::Split {
        let split = hermet_syntax::css::split_site_css(&scoped, global.as_deref(), base_path)?;
        // Nothing leaves the build with a url() that is not a served file
        for piece in
            std::iter::once(split.base.as_str()).chain(split.scoped.iter().map(|s| s.css.as_str()))
        {
            if let Some(u) = hermet_syntax::css::static_urls(piece)?
                .into_iter()
                .find(|u| !u.path.starts_with(&served))
            {
                return Err(format!("url({:?}) is not a file in {folder}/", u.path));
            }
        }
        Ok(SiteCss {
            css: None,
            split: Some(split),
            inline_styles,
            font_css,
        })
    } else {
        let css = site_css(&scoped, global.as_deref(), base_path)?;
        // Nothing leaves the build with a url() that is not a served file
        if let Some(u) = hermet_syntax::css::static_urls(&css)?
            .into_iter()
            .find(|u| !u.path.starts_with(&served))
        {
            return Err(format!("url({:?}) is not a file in {folder}/", u.path));
        }
        Ok(SiteCss {
            css: Some(css),
            split: None,
            inline_styles,
            font_css,
        })
    }
}

#[cfg(test)]
mod build_counters {
    use std::cell::Cell;

    #[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
    pub struct Counts {
        pub manifest_parses: usize,
        pub static_read_passes: usize,
        pub public_read_passes: usize,
        pub static_sha256_hashes: usize,
        pub html_parses: usize,
        pub css_collect_passes: usize,
        pub scope_file_calls: usize,
        pub global_css_reads: usize,
    }

    thread_local! {
        static MANIFEST_PARSES: Cell<usize> = const { Cell::new(0) };
        static STATIC_READ_PASSES: Cell<usize> = const { Cell::new(0) };
        static PUBLIC_READ_PASSES: Cell<usize> = const { Cell::new(0) };
        static STATIC_SHA256_HASHES: Cell<usize> = const { Cell::new(0) };
        static HTML_PARSES: Cell<usize> = const { Cell::new(0) };
        static CSS_COLLECT_PASSES: Cell<usize> = const { Cell::new(0) };
        static SCOPE_FILE_CALLS: Cell<usize> = const { Cell::new(0) };
        static GLOBAL_CSS_READS: Cell<usize> = const { Cell::new(0) };
    }

    pub fn reset() {
        MANIFEST_PARSES.with(|c| c.set(0));
        STATIC_READ_PASSES.with(|c| c.set(0));
        PUBLIC_READ_PASSES.with(|c| c.set(0));
        STATIC_SHA256_HASHES.with(|c| c.set(0));
        HTML_PARSES.with(|c| c.set(0));
        CSS_COLLECT_PASSES.with(|c| c.set(0));
        SCOPE_FILE_CALLS.with(|c| c.set(0));
        GLOBAL_CSS_READS.with(|c| c.set(0));
    }

    pub fn snapshot() -> Counts {
        Counts {
            manifest_parses: MANIFEST_PARSES.with(|c| c.get()),
            static_read_passes: STATIC_READ_PASSES.with(|c| c.get()),
            public_read_passes: PUBLIC_READ_PASSES.with(|c| c.get()),
            static_sha256_hashes: STATIC_SHA256_HASHES.with(|c| c.get()),
            html_parses: HTML_PARSES.with(|c| c.get()),
            css_collect_passes: CSS_COLLECT_PASSES.with(|c| c.get()),
            scope_file_calls: SCOPE_FILE_CALLS.with(|c| c.get()),
            global_css_reads: GLOBAL_CSS_READS.with(|c| c.get()),
        }
    }

    pub fn inc_manifest_parse() {
        MANIFEST_PARSES.with(|c| c.set(c.get() + 1));
    }

    pub fn inc_static_read_pass() {
        STATIC_READ_PASSES.with(|c| c.set(c.get() + 1));
    }

    pub fn inc_public_read_pass() {
        PUBLIC_READ_PASSES.with(|c| c.set(c.get() + 1));
    }

    pub fn inc_static_sha256() {
        STATIC_SHA256_HASHES.with(|c| c.set(c.get() + 1));
    }

    pub fn inc_html_parse() {
        HTML_PARSES.with(|c| c.set(c.get() + 1));
    }

    pub fn inc_css_collect_pass() {
        CSS_COLLECT_PASSES.with(|c| c.set(c.get() + 1));
    }

    pub fn inc_scope_file() {
        SCOPE_FILE_CALLS.with(|c| c.set(c.get() + 1));
    }

    pub fn inc_global_css_read() {
        GLOBAL_CSS_READS.with(|c| c.set(c.get() + 1));
    }
}

struct AssetOut {
    path: String,
    body: String,
    integrity: String,
    kind: Kind,
}

/// Normalizes line breaks to LF (CRLF and lone CR). The same replacement the HTML parser applies to the contents of <style> and <script>.
fn normalize_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// Asset kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Client Island JS (a module, served at a hashed URL)
    Module,
    /// hermet-patch (written directly in <head>; not served)
    Inline,
    /// The site's CSS (written directly in <head> as a <style>; not served)
    Style,
}

fn scoped_style_stem(rel: &str) -> String {
    let stem = rel.strip_suffix(".html").unwrap_or(rel);
    let slug: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    format!("style-{slug}")
}

fn asset(stem: &str, body: &str, kind: Kind) -> AssetOut {
    let digest = sha256(body.as_bytes());
    let ext = if kind == Kind::Style { "css" } else { "js" };
    AssetOut {
        path: format!("/assets/{stem}.{}.{ext}", &hex(&digest)[..16]),
        body: body.to_string(),
        integrity: base64(&digest),
        kind,
    }
}

fn collect_html(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    collect_ext(dir, "html", out)
}

/// Collects files with a matching extension under a folder. An unreadable folder is returned as an error instead of panicking
/// (so `hermet check --format json` can return it as a diagnostic. 2026-11-21, fixed in review).
fn collect_ext(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let unreadable = |e: std::io::Error| format!("cannot read {}: {e}", dir.display());
    for entry in fs::read_dir(dir).map_err(unreadable)? {
        let path = entry.map_err(unreadable)?.path();
        if path.is_dir() {
            collect_ext(&path, ext, out)?;
        } else if path.extension().is_some_and(|e| e == ext) {
            out.push(path);
        }
    }
    Ok(())
}

/// Size limit of the CSP header (bytes). Plan D26.
///
/// There is one CSP for the whole site (hashes of every `<style>` and `<script>` in the site), attached to every page.
/// Which page renders which template is decided inside Rust functions and cannot be known at build time.
/// One hash is about 55 bytes, so 8 KB fits about 140. If it goes over, consider combining component `<style>` blocks, etc.
pub const CSP_LIMIT: usize = hermet_syntax::CSP_LIMIT;

/// Checks that the CSP header does not exceed the limit.
pub fn check_csp_size(csp: &str) -> Result<(), String> {
    if csp.len() > CSP_LIMIT {
        return Err(format!(
            "the CSP header is {} bytes, over the limit of {CSP_LIMIT} bytes ({} hashes). Merge <style> elements to reduce the number of hashes",
            csp.len(),
            csp.matches("'sha256-").count()
        ));
    }
    Ok(())
}

/// Checks that the site's Rust code has no hand-written `impl Template` or `__hermet_render` (plan 10.3).
/// It does not stop deliberate workarounds such as renaming to hide it. It stops accidents and straightforward code.
pub fn check_rust_source(src: &str) -> Option<String> {
    // Drop line comments and collapse whitespace
    let code: String = src
        .lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join(" ");
    let code = code.split_whitespace().collect::<Vec<_>>().join(" ");
    if code.contains("__hermet_render") {
        return Some("only hermet::template! may write __hermet_render".into());
    }
    // DocumentTemplate (a whole document, which a page may return as it is) is the macro's to implement too: a hand-written
    // one would let a fragment be registered without the site's layout
    for (name, problem) in [
        ("Template", "impl Template must not be written by hand. Create templates with hermet::template!"),
        ("DocumentTemplate", "impl DocumentTemplate must not be written by hand. hermet::template! implements it for a template that is a whole HTML document"),
        ("EmbeddableTemplate", "impl EmbeddableTemplate must not be written by hand. hermet::template! implements it for a template without Server Island placeholders (data-island)"),
    ] {
        let needle = format!("{name} for ");
        let mut from = 0;
        while let Some(at) = code[from..].find(&needle) {
            let at = from + at;
            // If the preceding statement (delimited by ; { }) contains impl, it is a hand-written impl
            let stmt_start = code[..at].rfind([';', '{', '}']).map_or(0, |i| i + 1);
            let stmt = &code[stmt_start..at];
            let before_ok = at == 0 || !code[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_');
            if before_ok && stmt.split_whitespace().any(|w| w == "impl" || w.starts_with("impl<")) {
                return Some(problem.into());
            }
            from = at + 1;
        }
    }
    None
}

/// Checks wrangler.toml (plan 5.3). Returns problems as messages. Empty means no problems.
/// If there are `[env.X]` sections, checks the settings actually in effect for each environment ([`effective_envs`]).
pub fn check_wrangler(toml: &str) -> Vec<String> {
    texts(diagnose_wrangler(toml))
}

/// The same check as [`check_wrangler`], returned as diagnostics.
pub fn diagnose_wrangler(toml: &str) -> Vec<Diagnostic> {
    // Read structurally as TOML. Boolean items look only at TOML booleans (true / false). The string "true" is not a boolean
    per_env(toml, check_wrangler_table)
}

fn check_wrangler_table(table: &toml::Table) -> Vec<Diagnostic> {
    let flag = |path: &[&str]| lookup(table, path).and_then(|v| v.as_bool());
    let mut problems = Vec::new();
    if flag(&["cache", "enabled"]) != Some(true) {
        problems.push(w(
            "wrangler.cache_disabled",
            "cache.enabled",
            "[cache] enabled = true is missing".to_string(),
        ));
    }
    if flag(&["exports", "default", "cache", "enabled"]) != Some(false) {
        problems.push(w(
            "wrangler.gate_cache_enabled",
            "exports.default.cache.enabled",
            "the Gate cache is not disabled ([exports.default.cache] enabled = false)".to_string(),
        ));
    }
    if flag(&["exports", "SharedRenderer", "cache", "enabled"]) != Some(true) {
        problems.push(w("wrangler.shared_renderer_cache_disabled", "exports.SharedRenderer.cache.enabled", "the Shared Renderer cache is not enabled ([exports.SharedRenderer.cache] enabled = true)".to_string()));
    }
    // The cache is shared by the Worker's versions, and the Gate names the version (or, for a page kept across deploys,
    // what the page was made of) in the props it calls the Shared Renderer with. The two go together: without the binding the
    // Gate has no version to name, and it answers 500 and caches nothing
    if flag(&["cache", "cross_version_cache"]) != Some(true) {
        problems.push(w(
            "wrangler.cross_version_cache",
            "cache.cross_version_cache",
            "[cache] cross_version_cache = true is missing".to_string(),
        ));
    }
    if lookup(table, &["version_metadata", "binding"]).and_then(|v| v.as_str())
        != Some(hermet_config::WORKER_VERSION_BINDING)
    {
        problems.push(w("wrangler.version_binding", "version_metadata.binding", format!("the binding of the Worker's version is missing ([version_metadata] binding = \"{}\")", hermet_config::WORKER_VERSION_BINDING)));
    }
    match lookup(table, &["compatibility_date"]).map(|v| {
        v.as_str()
            .map(str::to_string)
            .unwrap_or_else(|| v.to_string())
    }) {
        // The date from which ctx.exports is enabled by default. YYYY-MM-DD, so it can be compared as a string
        Some(date) if date.as_str() >= "2025-11-17" => {}
        Some(date) => problems.push(w(
            "wrangler.compatibility_date_old",
            "compatibility_date",
            format!("compatibility_date is too old ({date}). Use 2025-11-17 or later"),
        )),
        None => problems.push(w(
            "wrangler.compatibility_date_missing",
            "compatibility_date",
            "compatibility_date is missing".to_string(),
        )),
    }
    // Even with a recent date, the compatibility flag disable_ctx_exports removes ctx.exports, and the Gate can no longer call the Shared Renderer
    // (2026-11-20, added after an external review. Verified that workerd has this flag)
    let flags = lookup(table, &["compatibility_flags"]).and_then(|v| v.as_array());
    if flags.is_some_and(|f| f.iter().any(|v| v.as_str() == Some("disable_ctx_exports"))) {
        problems.push(w("wrangler.disable_ctx_exports", "compatibility_flags", "disable_ctx_exports in compatibility_flags is not allowed (the Gate calls the Shared Renderer through ctx.exports)".to_string()));
    }
    problems
}

#[cfg(test)]
pub(crate) mod tests {
    /// A missing cargo is named, with what to install; any other failure keeps the system's words
    #[test]
    fn a_missing_cargo_is_said_as_such() {
        let missing = std::io::Error::from(std::io::ErrorKind::NotFound);
        let said = super::cargo_start_problem("evaluate cloudflare.rs", &missing);
        assert!(
            said.starts_with("cargo was not found, so hermet cannot evaluate cloudflare.rs.")
                && said.contains("https://rustup.rs"),
            "{said}"
        );
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert!(super::cargo_start_problem("install worker-build", &denied)
            .starts_with("cannot start cargo to install worker-build: "));
    }

    /// worker-build is started with its errors' stack backtrace off, unless the caller's environment says what it wants
    #[test]
    fn the_tools_backtrace_is_off_unless_the_environment_sets_it() {
        use std::ffi::OsStr;
        assert_eq!(
            super::backtrace_off_unless_set(None),
            Some(("RUST_LIB_BACKTRACE", "0"))
        );
        // Set by the caller, to any value: left as it is ("1" to see the backtrace, "0", or empty)
        for set in ["1", "0", "full", ""] {
            assert_eq!(
                super::backtrace_off_unless_set(Some(OsStr::new(set))),
                None,
                "{set:?}"
            );
        }
    }

    /// A build for development has no debug information, unless a file that Cargo reads says what the site wants
    #[test]
    fn a_debug_setting_of_the_site_is_left_as_it_is() {
        let top = std::env::temp_dir().join(format!("hermet-dev-debug-{}", std::process::id()));
        let (site, home) = (top.join("work/site"), top.join("home"));
        std::fs::create_dir_all(&site).unwrap();
        let settings = test_cargo_settings(&site, &top, &home);
        let named = || super::names_dev_debug(&settings);
        std::fs::write(
            site.join("Cargo.toml"),
            "[profile.release]\ndebug = true\n[profile.dev]\nopt-level = 1\n",
        )
        .unwrap();
        assert!(!named());
        for (file, text, expected) in [
            ("work/site/Cargo.toml", "[profile.dev]\ndebug = 1\n", true),
            ("work/site/Cargo.toml", "profile.dev.debug = false\n", true),
            ("work/site/Cargo.toml", "not TOML", true),
            // The workspace the site is a member of
            ("work/Cargo.toml", "[profile.dev]\ndebug = true\n", true),
            ("work/Cargo.toml", "[workspace]\n", false),
            (
                "work/site/.cargo/config.toml",
                "[profile.dev]\ndebug = 2\n",
                true,
            ),
            (".cargo/config", "[profile.dev]\ndebug = 2\n", true),
            (".cargo/config.toml", "include = [\"x.toml\"]\n", true),
            ("home/config.toml", "[profile.dev]\ndebug = 2\n", true),
            ("home/config.toml", "[net]\noffline = false\n", false),
        ] {
            let path = top.join(file);
            let before = std::fs::read(&path).ok();
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            assert_eq!(named(), expected, "{file}: {text}");
            match before {
                Some(before) => std::fs::write(&path, before).unwrap(),
                None => std::fs::remove_file(&path).unwrap(),
            }
            assert!(!named());
        }
        std::fs::remove_dir_all(&top).unwrap();
    }

    /// The settings in the folders from `site` up to `top`, and in `home`: none of the machine the tests run on.
    pub(crate) fn test_cargo_settings(
        site: &Path,
        top: &Path,
        home: &Path,
    ) -> super::CargoSettings {
        super::CargoSettings {
            folders: site
                .ancestors()
                .take_while(|dir| dir.starts_with(top))
                .map(Path::to_path_buf)
                .collect(),
            home: Some(home.to_path_buf()),
            opt_level_env: false,
            jobs_env: None,
        }
    }

    /// The number of jobs is the one Cargo takes: the variable, the nearest configuration, Cargo's home, the CPUs (Issue #758).
    #[test]
    fn the_number_of_jobs_is_the_one_cargo_takes() {
        let top = std::env::temp_dir().join(format!("hermet-jobs-{}", std::process::id()));
        let (site, home) = (top.join("work/site"), top.join("home"));
        for dir in [&site.join(".cargo"), &top.join("work/.cargo"), &home] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let mut settings = test_cargo_settings(&site, &top, &home);
        assert_eq!(super::jobs_set(&settings, 8), Some(8));
        // From the farthest to the nearest: each comes before the ones above it here
        for (file, text, expected) in [
            (home.join("config.toml"), "[build]\njobs = 5\n", Some(5)),
            (
                top.join("work/.cargo/config.toml"),
                "build.jobs = -2\n",
                Some(6),
            ),
            (
                top.join("work/.cargo/config.toml"),
                "build.jobs = -20\n",
                Some(1),
            ),
            (
                site.join(".cargo/config.toml"),
                "[net]\noffline = true\n",
                Some(1),
            ),
            (
                site.join(".cargo/config.toml"),
                "include = [\"x.toml\"]\n",
                None,
            ),
            (site.join(".cargo/config.toml"), "[build\n", None),
            (site.join(".cargo/config.toml"), "build.jobs = 0\n", None),
            (
                site.join(".cargo/config.toml"),
                "build.jobs = \"all\"\n",
                None,
            ),
            (
                site.join(".cargo/config.toml"),
                "build.jobs = \"default\"\n",
                Some(8),
            ),
            (site.join(".cargo/config"), "build.jobs = 3\n", Some(3)),
        ] {
            std::fs::write(&file, text).unwrap();
            assert_eq!(super::jobs_set(&settings, 8), expected, "{file:?}: {text}");
        }
        for (value, expected) in [
            ("1", Some(1)),
            ("-3", Some(5)),
            ("default", Some(8)),
            ("0", None),
            ("", None),
            ("many", None),
        ] {
            settings.jobs_env = Some(value.to_string());
            assert_eq!(super::jobs_set(&settings, 8), expected, "{value}");
        }
        std::fs::remove_dir_all(&top).unwrap();
    }

    /// The settings are looked for where a Cargo started in the site looks: above the real folder of a site reached
    /// through a symbolic link, and in a relative `CARGO_HOME` from the site. Cargo itself says which folder it is in.
    #[test]
    fn the_settings_are_read_where_cargo_reads_them() {
        let top = std::env::temp_dir().join(format!("hermet-cargo-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let real = top.join("real/site");
        std::fs::create_dir_all(real.join("src")).unwrap();
        std::fs::write(real.join("src/lib.rs"), "").unwrap();
        std::fs::write(
            real.join("Cargo.toml"),
            "[package]\nname = \"x\"\nversion = \"0.0.0\"\n[workspace]\n",
        )
        .unwrap();
        #[cfg(unix)]
        let site = {
            std::fs::create_dir_all(top.join("links")).unwrap();
            std::os::unix::fs::symlink(&real, top.join("links/site")).unwrap();
            top.join("links/site")
        };
        #[cfg(not(unix))]
        let site = real.clone();
        let located = std::process::Command::new(env!("CARGO"))
            .args(["locate-project", "--message-format", "plain"])
            .current_dir(&site)
            .output()
            .unwrap();
        assert!(located.status.success(), "{located:?}");
        let manifest = String::from_utf8(located.stdout).unwrap();
        let folder = super::cargo_folder(&site);
        assert_eq!(folder.join("Cargo.toml"), Path::new(manifest.trim_end()));

        std::fs::create_dir_all(top.join("real/.cargo")).unwrap();
        std::fs::write(top.join("real/.cargo/config.toml"), "build.jobs = 1\n").unwrap();
        // Its folders are the ones the function finds; the environment of the tests does not count
        let settings = super::CargoSettings {
            jobs_env: None,
            ..super::CargoSettings::of(&site)
        };
        assert_eq!(super::jobs_set(&settings, 8), Some(1));

        let home = |value: &'static str| {
            super::cargo_home_in(&folder, |name| (name == "CARGO_HOME").then(|| value.into()))
        };
        assert_eq!(home("own-home"), Some(folder.join("own-home")));
        assert_eq!(home(""), None);
        let elsewhere = top.join("elsewhere");
        assert_eq!(
            super::cargo_home_in(&folder, |name| (name == "CARGO_HOME")
                .then(|| elsewhere.clone().into_os_string())),
            Some(elsewhere)
        );
        std::fs::remove_dir_all(&top).unwrap();
    }

    /// `hermet dev` optimizes two libraries of the render program, and not in place of what the site says (Issue #749).
    #[test]
    fn an_optimization_setting_of_the_site_is_left_as_it_is() {
        let top = std::env::temp_dir().join(format!("hermet-dev-opt-{}", std::process::id()));
        let (site, home) = (top.join("work/site"), top.join("home"));
        std::fs::create_dir_all(&site).unwrap();
        let settings = test_cargo_settings(&site, &top, &home);
        let given = || super::render_optimized(&settings);
        let (both, syntax, markdown) = (
            &super::RENDER_OPTIMIZED[..],
            &["hermet-syntax"][..],
            &["pulldown-cmark"][..],
        );
        std::fs::write(
            site.join("Cargo.toml"),
            "[profile.release]\nopt-level = \"s\"\n[profile.dev]\ndebug = 1\n",
        )
        .unwrap();
        assert_eq!(given(), both);
        for (file, text, expected) in [
            (
                "work/site/Cargo.toml",
                "[profile.dev]\nopt-level = 0\n",
                &[][..],
            ),
            (
                "work/site/Cargo.toml",
                "[profile.dev.package.\"*\"]\nopt-level = 2\n",
                &[],
            ),
            (
                "work/site/Cargo.toml",
                "[profile.dev.package.\"*\"]\ndebug-assertions = false\n",
                both,
            ),
            (
                "work/site/Cargo.toml",
                "[profile.dev.package.hermet-syntax]\nopt-level = 3\n",
                markdown,
            ),
            // Cargo stops at two entries for one package, whatever they set
            (
                "work/site/Cargo.toml",
                "[profile.dev.package.\"pulldown-cmark@0.13.6\"]\ndebug-assertions = false\n",
                syntax,
            ),
            (
                "work/site/Cargo.toml",
                "[profile.dev.package.\"https://github.com/toshi-kuji/hermet#hermet-syntax\"]\nopt-level = 0\n",
                markdown,
            ),
            (
                "work/site/Cargo.toml",
                "[profile.dev.package.pulldown-cmark-to-cmark]\nopt-level = 3\n",
                both,
            ),
            (
                "work/site/Cargo.toml",
                "[profile.dev.build-override]\nopt-level = 3\n",
                both,
            ),
            ("work/site/Cargo.toml", "not TOML", &[]),
            // The workspace the site is a member of
            (
                "work/Cargo.toml",
                "[profile.dev]\nopt-level = 1\n",
                &[],
            ),
            (
                "work/site/.cargo/config.toml",
                "profile.dev.package.pulldown-cmark.opt-level = 2\n",
                syntax,
            ),
            (".cargo/config", "[profile.dev]\nopt-level = 1\n", &[]),
            (".cargo/config.toml", "include = [\"x.toml\"]\n", &[]),
            (
                "home/config.toml",
                "[profile.dev.package.\"*\"]\nopt-level = 1\n",
                &[],
            ),
            ("home/config.toml", "[net]\noffline = false\n", both),
        ] {
            let path = top.join(file);
            let before = std::fs::read(&path).ok();
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            assert_eq!(given(), expected, "{file}: {text}");
            match before {
                Some(before) => std::fs::write(&path, before).unwrap(),
                None => std::fs::remove_file(&path).unwrap(),
            }
            assert_eq!(given(), both);
        }
        let with_env = super::CargoSettings {
            opt_level_env: true,
            ..settings
        };
        assert_eq!(super::render_optimized(&with_env), [""; 0]);
        std::fs::remove_dir_all(&top).unwrap();
    }

    /// A test site's configuration: mode default of a cloudflare.rs with a Worker name and a compatibility date, evaluated
    /// as a build evaluates it
    pub(crate) fn test_config() -> String {
        fn default(
            _: &hermet_config::Ctx,
        ) -> Result<hermet_config::Config, hermet_config::ConfigError> {
            Ok(hermet_config::Config::new()
                .worker(hermet_config::Worker::new("x").compatibility_date("2026-11-13")))
        }
        hermet_config::evaluate(
            &hermet_config::Ctx::with_env("default", []),
            &hermet_config::Site::new(default),
        )
        .unwrap()
        .to_json()
    }

    /// The checks and the generated code of a Worker site at `root` (configured with [`test_config`]). Panics on problems.
    fn generate(root: &Path) -> String {
        generate_parts(root).0
    }

    /// [`generate`] and the Client Island JS served from Static Assets.
    fn generate_parts(root: &Path) -> (String, Vec<(String, String)>) {
        let config = test_config();
        try_generate_parts(root, Site::Worker, ConfigSource::Resolved(&config))
            .map(|(parts, _)| (parts.code, parts.island_js))
            .unwrap_or_else(|problems| panic!("hermet: {}", problems_text(&problems)))
    }

    /// Every problem of a Worker site at `root` (configured with [`test_config`]).
    fn diagnose(root: &Path) -> Vec<Diagnostic> {
        let config = test_config();
        try_generate_parts(root, Site::Worker, ConfigSource::Resolved(&config))
            .err()
            .unwrap_or_default()
    }

    /// A natively rendering static generation package (run_static): no configuration needed. Server Island placeholders and
    /// things that cannot be written out yet (Client Island JS, files in static/) stop the build
    #[test]
    fn static_site_needs_no_wrangler_and_refuses_what_it_cannot_serve() {
        let d = std::env::temp_dir().join(format!("hermet-static-site-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let put = |rel: &str, text: &str| {
            let p = d.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        let codes = |site| {
            try_generate_parts(&d, site, ConfigSource::Unavailable)
                .err()
                .unwrap_or_default()
                .into_iter()
                .map(|x| x.code)
                .collect::<Vec<_>>()
        };
        put("Cargo.toml", "[package]\nname = \"x\"\n");
        put("src/global.css", "body{margin:0}");
        put(
            "src/pages/A.html",
            "<!doctype html><html><head>{hermet:head}</head><body><p>{x}</p></body></html>",
        );
        // head and the CSP are built without a configuration
        let (parts, _) = try_generate_parts(&d, Site::Static, ConfigSource::Unavailable).unwrap();
        assert!(
            parts.code.contains("style-src 'sha256-") && parts.island_js.is_empty(),
            "{}",
            parts.code
        );
        // Server Island placeholder
        put("src/pages/B.html", "<div data-island=\"cart\"></div>");
        assert_eq!(codes(Site::Static), ["static_site.server_island"]);
        fs::remove_file(d.join("src/pages/B.html")).unwrap();
        // Client Island JS and a module: the package has no public folder, so they go into the generated code, and the
        // render program writes them with its pages (Issue #125). A Worker site's code carries none: its build writes them
        const COUNTER: &str = "customElements.define('x-counter', class extends HTMLElement {});";
        put(
            "src/components/Counter.html",
            &format!("<script>{COUNTER}</script>"),
        );
        put("src/modules/words.js", "export const words = [];");
        let (
            GeneratedParts {
                code,
                island_js: js,
                ..
            },
            _,
        ) = try_generate_parts(&d, Site::Static, ConfigSource::Unavailable).unwrap();
        // The Client Island's JS: the component's <script>, or with the bundle the one file of every Client Island
        let (counter, counter_js) = js[0].clone();
        #[cfg(not(feature = "experimental-island-bundle"))]
        assert_eq!(
            (counter.as_str(), counter_js.as_str()),
            (
                format!(
                    "/assets/counter.{}.js",
                    &hex(&sha256(COUNTER.as_bytes()))[..16]
                )
                .as_str(),
                COUNTER
            )
        );
        #[cfg(feature = "experimental-island-bundle")]
        assert!(
            counter.starts_with("/assets/islands.") && counter_js.contains(COUNTER),
            "{js:?}"
        );
        let words = format!(
            "/assets/words.{}.js",
            &hex(&sha256(b"export const words = [];"))[..16]
        );
        assert_eq!(
            js.iter().map(|(path, _)| path.as_str()).collect::<Vec<_>>(),
            [counter.as_str(), words.as_str()]
        );
        assert!(code.contains(&format!("files: &[({counter:?}, {counter_js:?}), ({words:?}, \"export const words = [];\")], html_key: ")), "{code}");
        assert!(code.contains(&format!("<script type=\\\"importmap\\\">{{\\\"imports\\\":{{\\\"words\\\":\\\"{words}\\\"}}")) && code.contains(&format!("<script type=\\\"module\\\" src=\\\"{counter}\\\"")), "{code}");
        fs::remove_file(d.join("src/components/Counter.html")).unwrap();
        fs::remove_dir_all(d.join("src/modules")).unwrap();
        // Public files in static/ (cannot be written out yet)
        put("static/img/dot.png", "png");
        assert_eq!(codes(Site::Static), ["static_site.static_files"]);
        fs::remove_dir_all(d.join("static")).unwrap();
        // Files in public/ (served by the Worker site)
        put("public/robots.txt", "User-agent: *\n");
        assert_eq!(codes(Site::Static), ["static_site.public_files"]);
        let _ = fs::remove_dir_all(&d);
    }

    /// The folder gives a file's role (2026-11-25, D11): HTML is under src/pages/ or src/components/, with a plain .html
    /// name. <script> is taken from components/ only, and its asset name must be one file's
    #[test]
    fn the_folder_gives_the_role_of_an_html_file() {
        let d = std::env::temp_dir().join(format!("hermet-folder-roles-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let put = |rel: &str, text: &str| {
            let p = d.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        let remove = |rel: &str| fs::remove_file(d.join(rel)).unwrap();
        let problems = || {
            try_generate_parts(&d, Site::Static, ConfigSource::Unavailable)
                .err()
                .unwrap_or_default()
                .into_iter()
                .map(|x| (x.code, x.file, x.message))
                .collect::<Vec<_>>()
        };
        const PAGE: &str =
            "<!doctype html><html><head>{hermet:head}</head><body><p>{x}</p></body></html>";
        const SCRIPT: &str =
            "<script>customElements.define('x-cart', class extends HTMLElement {});</script>";
        put("Cargo.toml", "[package]\nname = \"x\"\n");
        put("src/global.css", "body{margin:0}");
        put("src/pages/product.html", PAGE);
        // A page and a component may share a name: pages/cart.html and components/cart.html are different things.
        // A name with capitals is allowed too (snake_case is the convention, not a rule)
        put("src/pages/cart.html", "<p>{x}</p>");
        put("src/components/cart.html", "<p>{x}</p>");
        put("src/components/Badge.html", "<span>{x}</span>");
        assert_eq!(problems(), []);

        // Outside the two folders: stopped, saying where HTML goes
        put("src/islands/cart.html", "<p>{x}</p>");
        let found = problems();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(
            (found[0].0, found[0].1.as_str()),
            ("html.unknown_role", "src/islands/cart.html")
        );
        assert!(
            found[0].2.contains("src/pages/") && found[0].2.contains("src/components/"),
            "{found:?}"
        );
        remove("src/islands/cart.html");

        // An old role suffix is stopped even under the new folders, wherever it is. The message says where HTML goes; it
        // works out no name to rename to (the old shop's Cart.server.html and Cart.client.html both became cart.html, with
        // the HTML and the <script> merged into one file)
        for old in [
            "src/pages/Product.page.html",
            "src/pages/admin/Buy.client.html",
            "src/components/Home.page.html",
            "src/components/Cart.server.html",
            "src/components/Cart.client.html",
            "src/islands/shop/Buy.client.html",
            "src/Home.page.html",
        ] {
            put(old, "<p>{x}</p>");
            let found = problems();
            assert_eq!(found.len(), 1, "{old}: {found:?}");
            assert_eq!(
                (found[0].0, found[0].1.as_str()),
                ("html.unknown_role", old)
            );
            assert!(
                found[0].2.contains("names are no longer used")
                    && found[0].2.contains("src/pages/")
                    && found[0].2.contains("src/components/"),
                "{old}: {found:?}"
            );
            assert!(
                !found[0].2.contains("Rename this file to"),
                "{old}: {found:?}"
            );
            remove(old);
        }

        // <script> in a page: stopped, pointing at components/
        put("src/pages/buy.html", SCRIPT);
        let found = problems();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(
            (found[0].0, found[0].1.as_str()),
            ("html.script_outside_client", "src/pages/buy.html")
        );
        assert!(found[0].2.contains("src/components/"), "{found:?}");
        remove("src/pages/buy.html");

        // <script> in a component is taken out as an asset
        put(
            "src/components/cart.html",
            &format!("<x-cart><p>{{x}}</p></x-cart>{SCRIPT}"),
        );
        let (GeneratedParts { island_js: js, .. }, _) =
            try_generate_parts(&d, Site::Static, ConfigSource::Unavailable).unwrap();
        let name = if cfg!(feature = "experimental-island-bundle") {
            "/assets/islands."
        } else {
            "/assets/cart."
        };
        assert!(
            js.len() == 1
                && js[0].0.starts_with(name)
                && js[0]
                    .1
                    .contains("customElements.define('x-cart', class extends HTMLElement {});"),
            "{js:?}"
        );
        put("src/components/cart.html", "<p>{x}</p>");

        // Two components whose <script> would get the same asset name: stopped, naming both files
        put("src/components/shop/cart.html", SCRIPT);
        put("src/components/admin/Cart.html", SCRIPT);
        let found = problems();
        let taken: Vec<_> = found
            .iter()
            .filter(|p| p.0 == "html.client_name_taken")
            .collect();
        assert_eq!(taken.len(), 1, "{found:?}");
        assert!(
            taken[0].2.contains("src/components/shop/cart.html")
                && taken[0].2.contains("src/components/admin/Cart.html")
                && taken[0].2.contains("/assets/cart."),
            "{found:?}"
        );
        // Without a <script> in one of them, the same name is fine
        put("src/components/admin/Cart.html", "<p>{x}</p>");
        assert!(problems().iter().all(|p| p.0 != "html.client_name_taken"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn csp_size_limit() {
        let one = "'sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=' ";
        assert!(super::check_csp_size(&one.repeat(100)).is_ok());
        let err = super::check_csp_size(&one.repeat(200)).unwrap_err();
        assert!(err.contains("200 hashes"), "{err}");
    }

    #[test]
    fn hand_written_templates_are_refused() {
        assert!(super::check_rust_source(
            "hermet::template!(View, \"pages/A.html\");\nimpl PageView for View {}"
        )
        .is_none());
        assert!(super::check_rust_source("// do not write impl Template for X").is_none());
        assert!(super::check_rust_source("impl MyTemplate for X {}").is_none());
        for bad in [
            "impl hermet::Template for Raw { fn x() {} }",
            "impl ::hermet::Template\n    for Raw {}",
            "use hermet::Template;\nimpl Template for Raw {}",
            "impl<T> hermet::Template for Wrap<T> {}",
            "fn f(v: &V) { v.__hermet_render(&mut s) }",
        ] {
            assert!(super::check_rust_source(bad).is_some(), "{bad}");
        }
        // DocumentTemplate (a whole document) is the macro's to implement too. Using it as a bound is fine
        assert!(
            super::check_rust_source("fn close<V: hermet::DocumentTemplate>(v: V) {}").is_none()
        );
        assert!(super::check_rust_source("impl MyDocumentTemplate for X {}").is_none());
        for bad in [
            "impl hermet::DocumentTemplate for ProductView {}",
            "use hermet::DocumentTemplate;\nimpl DocumentTemplate\n    for Fragment {}",
            "impl<T> ::hermet::DocumentTemplate for Wrap<T> {}",
        ] {
            let problem = super::check_rust_source(bad).unwrap_or_else(|| panic!("{bad}"));
            assert!(problem.contains("DocumentTemplate"), "{bad}: {problem}");
        }
        // EmbeddableTemplate (a template without data-island, which Markup::of and Markup::each may embed) is the macro's too: a
        // hand-written one would embed a page's view and lose its Islands. Using it as a bound is fine
        assert!(super::check_rust_source(
            "fn row<T: hermet::EmbeddableTemplate>(t: &T) -> Markup { Markup::of(t) }"
        )
        .is_none());
        for bad in [
            "impl hermet::EmbeddableTemplate for ProductView {}",
            "use hermet::EmbeddableTemplate;\nimpl EmbeddableTemplate\n    for View {}",
        ] {
            let problem = super::check_rust_source(bad).unwrap_or_else(|| panic!("{bad}"));
            assert!(problem.contains("EmbeddableTemplate"), "{bad}: {problem}");
        }
    }

    use super::*;

    /// The JS of a Client Island that is loaded later, as the build makes it from the file's name and its `<script>`.
    #[cfg_attr(feature = "experimental-island-bundle", allow(dead_code))]
    fn later_js(elements: &[&str], when: When, stem: &str, body: &str) -> Later {
        let asset = asset(stem, body, Kind::Module);
        Later {
            elements: elements.iter().map(|e| e.to_string()).collect(),
            when,
            path: asset.path,
            integrity: asset.integrity,
            body: asset.body,
        }
    }

    const GOOD: &str = r#"
name = "x"
compatibility_date = "2026-11-13" # comment
[cache]
enabled = true
cross_version_cache = true
[exports.default]
type = "worker"
  [exports.default.cache]
  enabled = false
[exports.SharedRenderer]
type = "worker"
  [exports.SharedRenderer.cache]
  enabled = true
[version_metadata]
binding = "HERMET_WORKER_VERSION"
"#;

    #[test]
    fn accepts_plan_config() {
        assert_eq!(check_wrangler(GOOD), Vec::<String>::new());
        // The configuration writes the binding under the name the runtime reads it by
        assert_eq!(
            hermet_config::WORKER_VERSION_BINDING,
            hermet_syntax::WORKER_VERSION_BINDING
        );
        assert_eq!(
            hermet_config::SESSION_KEY_PREFIX,
            hermet_syntax::SESSION_KEY_PREFIX
        );
        // The same for the binding to the rooms of the WebSocket routes, and for what both of Hermet's bindings begin with
        assert_eq!(
            hermet_config::WEBSOCKET_OBJECTS[0].0,
            hermet_syntax::WEBSOCKET_ROOM_BINDING
        );
        assert_eq!(
            hermet_config::WEBSOCKET_OBJECTS[1].0,
            hermet_syntax::WEBSOCKET_REGISTRY_BINDING
        );
        assert!(hermet_config::WEBSOCKET_OBJECTS
            .iter()
            .all(|(binding, _)| binding.starts_with(hermet_syntax::WEBSOCKET_BINDING_PREFIX)));
        // The variable of the routes' state, and the word that says they are on: written by the one, read by the other
        assert_eq!(
            hermet_config::WEBSOCKET_STATE_BINDING,
            hermet_syntax::WEBSOCKET_STATE_BINDING
        );
        assert!(hermet_syntax::WEBSOCKET_STATE_BINDING
            .starts_with(hermet_syntax::WEBSOCKET_BINDING_PREFIX));
        assert_eq!(
            hermet_config::WebSockets::Enabled.as_str(),
            hermet_syntax::WEBSOCKET_STATE_ENABLED
        );
    }

    #[test]
    fn finds_each_problem() {
        let gate_cached = GOOD.replace("enabled = false", "enabled = true");
        assert_eq!(check_wrangler(&gate_cached).len(), 1);
        let old = GOOD.replace("2026-11-13", "2025-09-23");
        assert!(check_wrangler(&old)[0].contains("too old"));
        let no_shared_renderer =
            GOOD.replace("[exports.SharedRenderer.cache]", "[exports.Other.cache]");
        assert!(check_wrangler(&no_shared_renderer)[0].contains("SharedRenderer"));
        assert_eq!(check_wrangler("").len(), 6);
        // The shared cache and the binding of the Worker's version: each is needed, in its exact form
        for (changed, said) in [
            (
                GOOD.replace("cross_version_cache = true\n", ""),
                "cross_version_cache = true is missing",
            ),
            (
                GOOD.replace("cross_version_cache = true", "cross_version_cache = false"),
                "cross_version_cache = true is missing",
            ),
            (
                GOOD.replace(
                    "cross_version_cache = true",
                    "cross_version_cache = \"true\"",
                ),
                "cross_version_cache = true is missing",
            ),
            (
                GOOD.replace(
                    "[version_metadata]\nbinding = \"HERMET_WORKER_VERSION\"\n",
                    "",
                ),
                "the binding of the Worker's version is missing",
            ),
            (
                GOOD.replace("HERMET_WORKER_VERSION", "VERSION"),
                "the binding of the Worker's version is missing",
            ),
        ] {
            assert_ne!(changed, GOOD, "not replaced");
            let problems = check_wrangler(&changed);
            assert!(
                problems.len() == 1 && problems[0].contains(said),
                "{problems:?}"
            );
        }
        // Boolean items refuse quoted values (TOML strings), single or double quotes
        for quoted in ["'true'", "\"true\""] {
            let s = GOOD.replacen(
                "[cache]\nenabled = true",
                &format!("[cache]\nenabled = {quoted}"),
                1,
            );
            assert_ne!(s, GOOD, "not replaced");
            assert!(
                check_wrangler(&s)
                    .iter()
                    .any(|p| p.contains("[cache] enabled = true")),
                "{quoted}"
            );
        }
        let s = GOOD.replace("enabled = false", "enabled = 'false'");
        assert!(
            check_wrangler(&s).iter().any(|p| p.contains("Gate")),
            "Gate enabled = 'false'"
        );
        // String items are read regardless of the quote style
        let single = GOOD.replace(
            "compatibility_date = \"2026-11-13\"",
            "compatibility_date = '2026-11-13'",
        );
        assert_ne!(single, GOOD, "not replaced");
        assert_eq!(check_wrangler(&single), Vec::<String>::new());
    }

    /// Stop when two bindings in the same environment point to the same storage (2026-11-21, review feedback)
    #[test]
    fn duplicate_bindings_are_refused() {
        let check = |extra: &str| check_wrangler_bindings(&format!("{GOOD}{extra}"));
        let none = |extra: &str| assert_eq!(check(extra), Vec::<String>::new(), "{extra}");
        let one = |extra: &str, want: &[&str]| {
            let p = check(extra);
            assert!(
                p.len() == 1 && want.iter().all(|w| p[0].contains(w)),
                "{extra}\n{p:?}"
            );
        };
        // Production: D1 by ID, KV by id, R2 by (jurisdiction, bucket). Explicit IDs and bucket names are lowercased
        one("[[d1_databases]]\nbinding = \"LAWS\"\ndatabase_id = \"AAAA-1\"\n[[d1_databases]]\nbinding = \"LAWS2\"\ndatabase_id = \"aaaa-1\"\n", &["LAWS and LAWS2", "in production", "database_id = aaaa-1"]);
        one("[[kv_namespaces]]\nbinding = \"SESSIONS\"\nid = \"abc\"\n[[kv_namespaces]]\nbinding = \"OTHER\"\nid = \"ABC\"\n", &["SESSIONS and OTHER", "in production"]);
        one("[[r2_buckets]]\nbinding = \"A\"\nbucket_name = \"audio\"\n[[r2_buckets]]\nbinding = \"B\"\nbucket_name = \"audio\"\n", &["A and B", "in production"]);
        none("[[d1_databases]]\nbinding = \"A\"\ndatabase_id = \"1\"\n[[d1_databases]]\nbinding = \"B\"\ndatabase_id = \"2\"\n");
        // D1: if both have an ID, compare only IDs (same name but different IDs are different). Without IDs, compare names
        none("[[d1_databases]]\nbinding = \"A\"\ndatabase_id = \"1\"\ndatabase_name = \"laws\"\n[[d1_databases]]\nbinding = \"B\"\ndatabase_id = \"2\"\ndatabase_name = \"laws\"\n");
        one("[[d1_databases]]\nbinding = \"A\"\ndatabase_id = \"1\"\ndatabase_name = \"laws\"\n[[d1_databases]]\nbinding = \"B\"\ndatabase_name = \"laws\"\n", &["A and B", "in production", "database_name = laws"]);
        // Two entries with neither an ID nor the same name: in production they overlap by name, locally they differ by binding name (the two rules do not mix)
        one("[[d1_databases]]\nbinding = \"A\"\ndatabase_name = \"laws\"\n[[d1_databases]]\nbinding = \"B\"\ndatabase_name = \"laws\"\n", &["in production", "database_name = laws"]);
        // An ID-only and name-only pair cannot be determined from the settings, so it does not stop
        none("[[d1_databases]]\nbinding = \"A\"\ndatabase_id = \"1\"\n[[d1_databases]]\nbinding = \"B\"\ndatabase_name = \"laws\"\n");
        // preview: an omitted preview is the production value. A->P and P (omitted) both become P in local development
        one("[[kv_namespaces]]\nbinding = \"SESSIONS\"\nid = \"a\"\npreview_id = \"p\"\n[[kv_namespaces]]\nbinding = \"OTHER\"\nid = \"p\"\n", &["SESSIONS and OTHER", "simulated locally", "= p"]);
        // Production A, B and preview B, A are distinct in either mode, so they pass
        none("[[kv_namespaces]]\nbinding = \"X\"\nid = \"a\"\npreview_id = \"b\"\n[[kv_namespaces]]\nbinding = \"Y\"\nid = \"b\"\npreview_id = \"a\"\n");
        // The same binding's id and preview_id being equal is legitimate
        none("[[kv_namespaces]]\nbinding = \"X\"\nid = \"a\"\npreview_id = \"a\"\n");
        // Same for D1 preview
        one("[[d1_databases]]\nbinding = \"A\"\ndatabase_id = \"1\"\npreview_database_id = \"9\"\n[[d1_databases]]\nbinding = \"B\"\ndatabase_id = \"9\"\n", &["A and B", "simulated locally"]);
        // R2: in production, different jurisdictions are different. Local simulation ignores jurisdiction, so they overlap
        one("[[r2_buckets]]\nbinding = \"A\"\nbucket_name = \"audio\"\n[[r2_buckets]]\nbinding = \"B\"\nbucket_name = \"audio\"\njurisdiction = \"eu\"\n", &["A and B", "simulated locally"]);
        // If one is local and the other remote = true, they are not the same local bucket even with the same name
        none("[[r2_buckets]]\nbinding = \"A\"\nbucket_name = \"audio\"\n[[r2_buckets]]\nbinding = \"B\"\nbucket_name = \"audio\"\njurisdiction = \"eu\"\nremote = true\n");
        // If both are remote = true, compare as real buckets (jurisdiction included)
        none("[[r2_buckets]]\nbinding = \"A\"\nbucket_name = \"x\"\npreview_bucket_name = \"p\"\nremote = true\n[[r2_buckets]]\nbinding = \"B\"\nbucket_name = \"y\"\npreview_bucket_name = \"p\"\njurisdiction = \"eu\"\nremote = true\n");
        one("[[r2_buckets]]\nbinding = \"A\"\nbucket_name = \"x\"\npreview_bucket_name = \"p\"\nremote = true\n[[r2_buckets]]\nbinding = \"B\"\nbucket_name = \"y\"\npreview_bucket_name = \"p\"\nremote = true\n", &["A and B", "remote = true"]);
        // Binding names used as a fallback keep their original spelling (DATA and data are different local storage)
        none("[[kv_namespaces]]\nbinding = \"DATA\"\n[[kv_namespaces]]\nbinding = \"data\"\n");
        // Type errors
        assert!(
            check_wrangler_bindings(&format!("d1_databases = 1\n{GOOD}"))[0]
                .contains("d1_databases must be")
        );
        assert!(check("[[kv_namespaces]]\nid = \"a\"\n")[0].contains("binding"));
    }

    #[test]
    fn asset_path_carries_content_hash() {
        let a = asset("counter", "abc", Kind::Module);
        assert_eq!(a.path, "/assets/counter.ba7816bf8f01cfea.js");
        assert_eq!(a.integrity, "ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0=");
    }

    /// Builds a small site in a temporary directory and inspects the code generate() returns
    /// Only Worker (wasm32) builds write to the public directory. Native builds do not (2026-11-22)
    #[test]
    fn only_worker_builds_write_public() {
        assert!(writes_public(Some("wasm32")));
        assert!(writes_public(None));
        for arch in ["x86_64", "aarch64"] {
            assert!(!writes_public(Some(arch)), "{arch}");
        }
    }

    /// Files served under their own names (public/): kinds, names, what is written, the _headers rules, the CSP and Generated
    #[test]
    fn fixed_files_in_public() {
        let root = std::env::temp_dir().join(format!("hermet-fixed-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src/pages")).unwrap();
        fs::write(
            root.join("src/pages/A.html"),
            "<!doctype html><html><head><title>a</title></head><body><p>x</p></body></html>",
        )
        .unwrap();
        // No public/: nothing changes
        assert!(collect_fixed(&root).unwrap().is_empty());
        let code = generate(&root);
        assert!(
            code.contains("fixed_files: &[]")
                && !code.contains("img-src")
                && !code.contains("manifest-src"),
            "{code}"
        );
        write_static(&root, &[], &[], "").unwrap();
        assert!(!root.join(PUBLIC_DIR).exists());

        fs::create_dir_all(root.join("public/.well-known")).unwrap();
        fs::write(root.join("public/robots.txt"), "User-agent: *\n").unwrap();
        fs::write(
            root.join("public/.well-known/security.txt"),
            "Contact: mailto:security@example.com\n",
        )
        .unwrap();
        // Text only: no img-src, no manifest-src; the URLs go into Generated (sorted by path)
        let code = generate(&root);
        assert!(
            code.contains("fixed_files: &[\"/.well-known/security.txt\", \"/robots.txt\"]")
                && !code.contains("img-src")
                && !code.contains("manifest-src"),
            "{code}"
        );
        fs::create_dir_all(root.join("public/icons")).unwrap();
        fs::write(root.join("public/favicon.ico"), b"ico").unwrap();
        fs::write(root.join("public/icons/app-192.png"), b"png").unwrap();
        fs::write(root.join("public/app.webmanifest"), "{}").unwrap();
        let code = generate(&root);
        assert!(
            code.contains("; img-src 'self'") && code.contains("; manifest-src 'self'"),
            "{code}"
        );
        let fixed = collect_fixed(&root).unwrap();
        assert_eq!(
            fixed.iter().map(|f| f.url.as_str()).collect::<Vec<_>>(),
            [
                "/.well-known/security.txt",
                "/app.webmanifest",
                "/favicon.ico",
                "/icons/app-192.png",
                "/robots.txt"
            ]
        );
        // The configuration must serve the public directory, as for static/
        assert!(!check_wrangler_assets(GOOD, !fixed.is_empty()).is_empty());

        // A .txt that is not UTF-8 stops, with its path: it would be served as UTF-8. UTF-8 with text outside ASCII passes
        fs::write(root.join("public/notes.txt"), [b'a', b'b', 0x83, 0x65]).unwrap();
        let why = collect_fixed(&root).unwrap_err();
        assert_eq!(why, "public/notes.txt: the file is not UTF-8 (the first byte that is not is at offset 2). It is served as text/plain; charset=utf-8, so save it as UTF-8");
        fs::write(root.join("public/notes.txt"), "テキスト\n").unwrap();
        assert!(collect_fixed(&root)
            .unwrap()
            .iter()
            .any(|f| f.url == "/notes.txt"));
        fs::remove_file(root.join("public/notes.txt")).unwrap();

        // Written under their own names; one nosniff rule per file, no cache line, no SVG or XML rule
        write_static(&root, &[], &fixed, "").unwrap();
        let public = root.join(PUBLIC_DIR);
        for f in &fixed {
            assert_eq!(fs::read(public.join(&f.rel)).unwrap(), f.bytes, "{}", f.rel);
        }
        let headers = fs::read_to_string(public.join("_headers")).unwrap();
        // A .txt also names its type with the charset (Static Assets answers text/plain without one otherwise)
        let rule = |f: &FixedFile| {
            format!(
                "{}\n{}  X-Content-Type-Options: nosniff\n",
                f.url,
                if f.rel.ends_with(".txt") {
                    "  Content-Type: text/plain; charset=utf-8\n"
                } else {
                    ""
                }
            )
        };
        assert_eq!(headers, fixed.iter().map(rule).collect::<String>());
        assert!(headers.contains("/robots.txt\n  Content-Type: text/plain; charset=utf-8\n  X-Content-Type-Options: nosniff\n") && headers.contains("/favicon.ico\n  X-Content-Type-Options: nosniff\n"));
        assert!(hermet_syntax::prerender::headers_problems(&headers).is_empty());

        // SVG and XML: one rule for each kind, shared with static/, and no rule of their own
        fs::create_dir_all(root.join("static/img")).unwrap();
        fs::write(
            root.join("static/img/mark.svg"),
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        )
        .unwrap();
        fs::write(
            root.join("public/favicon.svg"),
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        )
        .unwrap();
        fs::write(root.join("public/sitemap.xml"), b"<urlset/>").unwrap();
        let (statics, fixed) = (
            collect_static(&root).unwrap(),
            collect_fixed(&root).unwrap(),
        );
        write_static(&root, &statics, &fixed, "").unwrap();
        let headers = fs::read_to_string(public.join("_headers")).unwrap();
        assert_eq!(
            (
                headers.matches("/*.svg").count(),
                headers.matches("/*.xml").count(),
                headers.matches("immutable").count()
            ),
            (1, 1, 1),
            "{headers}"
        );
        assert!(
            !headers.contains("/favicon.svg\n") && !headers.contains("/sitemap.xml\n"),
            "{headers}"
        );
        assert_eq!(
            hermet_syntax::prerender::svg_problem("/favicon.svg", &headers),
            None
        );
        assert_eq!(
            hermet_syntax::prerender::svg_problem(&statics[0].url, &headers),
            None
        );
        assert_eq!(
            hermet_syntax::prerender::xml_problem("/sitemap.xml", &headers),
            None
        );
        assert!(
            public.join("favicon.svg").is_file()
                && public
                    .join(statics[0].url.trim_start_matches('/'))
                    .is_file()
        );
        // A file removed from public/ is not left in the public directory
        fs::remove_file(root.join("public/sitemap.xml")).unwrap();
        write_static(&root, &statics, &collect_fixed(&root).unwrap(), "").unwrap();
        assert!(
            !public.join("sitemap.xml").exists()
                && !fs::read_to_string(public.join("_headers"))
                    .unwrap()
                    .contains("/*.xml")
        );

        // Refused: pages and code, the rule files of Static Assets, fonts, uppercase extensions, hidden names, folders Hermet writes
        for bad in [
            "index.html",
            "sw.js",
            "site.css",
            "data.json",
            "_headers",
            "_redirects",
            "font.woff2",
            "LOGO.PNG",
            "a.SVG",
            ".hidden.txt",
            "a b.png",
        ] {
            fs::write(root.join("public").join(bad), b"x").unwrap();
            let err = collect_fixed(&root).unwrap_err();
            assert!(err.contains(&format!("public/{bad}: ")), "{bad}: {err}");
            assert!(
                try_generate_parts(&root, Site::Worker, ConfigSource::Unavailable)
                    .err()
                    .unwrap_or_default()
                    .iter()
                    .any(|d| d.code == "public.invalid"),
                "{bad}"
            );
            fs::remove_file(root.join("public").join(bad)).unwrap();
        }
        for dir in ["assets", "static", "__hermet", ".git", "_worker.js"] {
            fs::create_dir_all(root.join("public").join(dir)).unwrap();
            fs::write(root.join("public").join(dir).join("a.png"), b"x").unwrap();
            assert!(
                collect_fixed(&root)
                    .unwrap_err()
                    .contains(&format!("public/{dir}/a.png: ")),
                "{dir}"
            );
            fs::remove_dir_all(root.join("public").join(dir)).unwrap();
        }
        // Symbolic links, inside and public/ itself
        #[cfg(unix)]
        {
            let outside = root.join("private");
            fs::create_dir_all(&outside).unwrap();
            fs::write(outside.join("secret.png"), b"SECRET").unwrap();
            std::os::unix::fs::symlink(outside.join("secret.png"), root.join("public/linked.png"))
                .unwrap();
            let err = collect_fixed(&root).unwrap_err();
            assert!(
                err.contains("symbolic link") && err.contains("public/linked.png"),
                "{err}"
            );
            fs::remove_file(root.join("public/linked.png")).unwrap();
            let real = root.join("public-real");
            fs::rename(root.join("public"), &real).unwrap();
            std::os::unix::fs::symlink(&real, root.join("public")).unwrap();
            assert!(collect_fixed(&root)
                .unwrap_err()
                .contains("public/ is a symbolic link"));
            fs::remove_file(root.join("public")).unwrap();
            fs::rename(&real, root.join("public")).unwrap();
        }
        // Too many files
        let before = collect_fixed(&root).unwrap().len();
        for n in 0..=(FIXED_MAX_FILES - before) {
            fs::write(root.join("public").join(format!("n{n}.png")), b"x").unwrap();
        }
        assert!(collect_fixed(&root).unwrap_err().contains(&format!(
            "{} files, and at most {FIXED_MAX_FILES}",
            FIXED_MAX_FILES + 1
        )));
        let _ = fs::remove_dir_all(&root);
    }

    /// The public directory written with other folders than the site has now (by a build of another profile) asks every profile for its build script
    #[test]
    fn a_public_directory_built_with_other_folders_asks_for_a_rebuild() {
        let root = std::env::temp_dir().join(format!("hermet-stale-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join(".hermet")).unwrap();
        let stamp = root.join(REBUILD_STAMP);
        // Nothing written down: nothing is done
        assert!(!rebuild_if_public_is_stale(&root).unwrap() && !stamp.exists());
        // public/ was there when a build wrote the public directory, and is gone now
        fs::write(root.join(PUBLIC_BUILT_WITH), "public").unwrap();
        assert!(rebuild_if_public_is_stale(&root).unwrap());
        assert!(
            stamp
                .metadata()
                .unwrap()
                .modified()
                .unwrap()
                .elapsed()
                .unwrap()
                < std::time::Duration::from_secs(60)
        );
        fs::remove_file(&stamp).unwrap();
        // The same folders: nothing is touched
        for (make, value) in [("", ""), ("public", "public"), ("static", "static,public")] {
            if !make.is_empty() {
                fs::create_dir_all(root.join(make)).unwrap();
            }
            fs::write(root.join(PUBLIC_BUILT_WITH), value).unwrap();
            assert!(
                !rebuild_if_public_is_stale(&root).unwrap() && !stamp.exists(),
                "{value:?}"
            );
        }
        // A folder that was not there when it was written
        fs::write(root.join(PUBLIC_BUILT_WITH), "static").unwrap();
        assert!(rebuild_if_public_is_stale(&root).unwrap() && stamp.exists());
        let _ = fs::remove_dir_all(&root);
    }

    /// The value the commands pass to a build: the folders of public files that are there, in a fixed order
    #[test]
    fn public_folders_names_what_is_there() {
        let root = std::env::temp_dir().join(format!("hermet-folders-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        assert_eq!(public_folders(&root), "");
        fs::create_dir_all(root.join("public")).unwrap();
        assert_eq!(public_folders(&root), "public");
        fs::create_dir_all(root.join("static")).unwrap();
        assert_eq!(public_folders(&root), "static,public");
        fs::remove_dir_all(root.join("public")).unwrap();
        assert_eq!(public_folders(&root), "static");
        // Other folders, and files inside, do not change the value
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("static/a.png"), b"x").unwrap();
        assert_eq!(public_folders(&root), "static");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn static_files_fonts_and_images() {
        // Public files: images and fonts only. Written under hashed names, and img-src and font-src are added to the CSP for the same site only (plan 11.2)
        let root = std::env::temp_dir().join(format!("hermet-static-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src/pages")).unwrap();
        fs::create_dir_all(root.join("static/fonts")).unwrap();
        fs::create_dir_all(root.join("static/img")).unwrap();
        fs::write(
            root.join("src/pages/A.html"),
            "<!doctype html><html><head><title>a</title></head><body><p>x</p></body></html>",
        )
        .unwrap();
        fs::write(root.join("src/global.css"), "@font-face { font-family: S; src: url(\"fonts/s.woff2\") format(\"woff2\"); }\nbody { font-family: S; }").unwrap();
        fs::write(root.join("static/fonts/s.woff2"), b"font").unwrap();
        fs::write(root.join("static/img/logo.png"), b"png").unwrap();
        let assets = format!("{GOOD}\n[assets]\ndirectory = \"{PUBLIC_DIR}\"\n");
        let files = collect_static(&root).unwrap();
        assert_eq!(files.len(), 2);
        let font = files.iter().find(|f| f.rel == "fonts/s.woff2").unwrap();
        assert!(
            font.url.starts_with("/static/fonts/s.")
                && font.url.ends_with(".woff2")
                && font.url.len() == "/static/fonts/s..woff2".len() + 16,
            "{}",
            font.url
        );
        let code = generate(&root);
        assert!(
            code.contains("img-src 'self'") && code.contains("font-src 'self'"),
            "{code}"
        );
        assert!(
            code.contains(&font.url),
            "url() in global.css is rewritten to the served path: {code}"
        );
        write_static(&root, &files, &[], "").unwrap();
        assert!(root
            .join(PUBLIC_DIR)
            .join(font.url.trim_start_matches('/'))
            .is_file());
        assert!(fs::read_to_string(root.join(PUBLIC_DIR).join("_headers"))
            .unwrap()
            .contains("immutable"));
        // Stop without [assets]. run_worker_first also stops
        assert!(!check_wrangler_assets(GOOD, true).is_empty());
        assert!(check_wrangler_assets(GOOD, false).is_empty());
        // Even with an empty static/, a setting that serves another folder stops (in table form or one-line form, with either quote style)
        for other in [
            "[assets]\ndirectory = \"./private\"\n",
            "[assets]\ndirectory = 'dist'\n",
        ] {
            let p = check_wrangler_assets(&format!("{GOOD}{other}"), false);
            assert!(
                p.iter()
                    .any(|m| m.contains("served without authentication")),
                "{other}: {p:?}"
            );
        }
        // One-line form, dotted keys, quoted keys (written at the very top, before any table)
        for other in [
            "assets = { directory = \"public\" }\n",
            "assets = { binding = \"A\", directory = './x' }\n",
            "assets.directory = \"public\"\n",
            "\"assets\".\"directory\" = 'public'\n",
            "assets.directory = 1\n",
        ] {
            let p = check_wrangler_assets(&format!("{other}{GOOD}"), false);
            assert!(
                p.iter()
                    .any(|m| m.contains("served without authentication")),
                "{other}: {p:?}"
            );
        }
        assert!(check_wrangler_assets(
            &format!("assets = {{ directory = \".hermet/public\" }}\n{GOOD}"),
            false
        )
        .is_empty());
        assert!(check_wrangler_assets(
            &format!("{GOOD}[assets]\ndirectory = \".hermet/public\"\n"),
            false
        )
        .is_empty());
        for other in [
            "[\"assets\"]\n\"directory\" = \"private\"\n",
            "[ assets ]\ndirectory = \"\"\"private\"\"\"\n",
        ] {
            let p = check_wrangler_assets(&format!("{GOOD}{other}"), false);
            assert!(
                p.iter()
                    .any(|m| m.contains("served without authentication")),
                "{other}: {p:?}"
            );
        }
        assert!(check_wrangler_assets(
            &format!("assets.directory = \".hermet/public\"\n{GOOD}"),
            true
        )
        .is_empty());
        assert!(
            check_wrangler_assets(&format!("assets.run_worker_first = true\n{GOOD}"), false)
                .iter()
                .any(|m| m.contains("run_worker_first"))
        );
        // Anything that cannot be read as TOML does not pass
        assert!(check_wrangler_assets("[assets\ndirectory = \"x\"", false)[0].contains("as TOML"));
        assert!(
            !check_wrangler_assets(&format!("{assets}run_worker_first = true\n"), true).is_empty()
        );
        // SVG can be placed (since 2026-11-23). Placing one adds the SVG rule (CSP and nosniff) to _headers. Without SVGs, it is not added
        assert!(!fs::read_to_string(root.join(PUBLIC_DIR).join("_headers"))
            .unwrap()
            .contains("/*.svg"));
        fs::write(
            root.join("static/img/mark.svg"),
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        )
        .unwrap();
        let with_svg = collect_static(&root).unwrap();
        write_static(&root, &with_svg, &[], "").unwrap();
        let headers = fs::read_to_string(root.join(PUBLIC_DIR).join("_headers")).unwrap();
        let svg = with_svg.iter().find(|f| f.rel == "img/mark.svg").unwrap();
        assert!(
            svg.kind == StaticKind::Image && svg.url.ends_with(".svg"),
            "{}",
            svg.url
        );
        assert_eq!(
            hermet_syntax::prerender::svg_problem(&svg.url, &headers),
            None,
            "{headers}"
        );
        assert_eq!(headers.matches("/*.svg").count(), 1);
        fs::remove_file(root.join("static/img/mark.svg")).unwrap();
        // Disallowed kinds (HTML), an uppercase .SVG (the SVG rule would not match), and names starting with . stop
        for bad in ["img/x.SVG", "page.html", "img/.hidden.png", "a b.png"] {
            fs::write(root.join("static").join(bad), b"x").unwrap();
            assert!(collect_static(&root).is_err(), "{bad}");
            fs::remove_file(root.join("static").join(bad)).unwrap();
        }
        // Symbolic links (to a folder or file outside static/) stop. Their contents are not collected (2026-11-19, review feedback)
        #[cfg(unix)]
        {
            let outside = root.join("private");
            fs::create_dir_all(&outside).unwrap();
            fs::write(outside.join("secret.png"), b"SECRET").unwrap();
            for (link, target) in [
                ("static/members", outside.clone()),
                ("static/img/linked.png", outside.join("secret.png")),
            ] {
                std::os::unix::fs::symlink(&target, root.join(link)).unwrap();
                let err = collect_static(&root).unwrap_err();
                assert!(
                    err.contains("symbolic link") && err.contains(link),
                    "{link}: {err}"
                );
                fs::remove_file(root.join(link)).unwrap();
            }
            // static/ itself is a link
            let real = root.join("static-real");
            fs::rename(root.join("static"), &real).unwrap();
            std::os::unix::fs::symlink(&real, root.join("static")).unwrap();
            assert!(collect_static(&root)
                .unwrap_err()
                .contains("static/ is a symbolic link"));
            fs::remove_file(root.join("static")).unwrap();
            fs::rename(&real, root.join("static")).unwrap();
            assert_eq!(collect_static(&root).unwrap().len(), 2);
        }
        // A font in url() that is not in static/ stops
        fs::write(
            root.join("src/global.css"),
            "@font-face { font-family: S; src: url(\"fonts/none.woff2\"); }",
        )
        .unwrap();
        assert!(collect_site_css(&root).unwrap_err().contains("none.woff2"));
        // An image in url(): in a file's CSS and in global.css, rewritten to the served path of the file in static/ (2026-12-07)
        let logo = files.iter().find(|f| f.rel == "img/logo.png").unwrap();
        let page = |css: &str| {
            format!("<!doctype html><html><head><title>a</title></head><body><p class=\"x\">x</p><style>{css}</style></body></html>")
        };
        fs::write(
            root.join("src/pages/A.html"),
            page(".x { background: url(\"img/logo.png\") repeat; }"),
        )
        .unwrap();
        fs::write(root.join("src/global.css"), "body { background-image: url('img/logo.png'); }\n@font-face { font-family: S; src: url(\"fonts/s.woff2\"); }").unwrap();
        let css = collect_site_css(&root).unwrap().css.unwrap();
        assert_eq!(
            css.matches(&format!("url(\"{}\")", logo.url)).count(),
            2,
            "{css}"
        );
        assert!(
            css.contains(&format!("url(\"{}\")", font.url)) && !css.contains("img/logo.png"),
            "{css}"
        );
        assert!(generate(&root).contains("img-src 'self'"));
        // Without global.css too
        fs::remove_file(root.join("src/global.css")).unwrap();
        assert!(collect_site_css(&root)
            .unwrap()
            .css
            .unwrap()
            .contains(&logo.url));
        // An image that is not in static/, a font where an image goes, an image where a font goes: each stops, with the file
        for (file, css, names) in [
            (
                "src/pages/A.html",
                page(".x { background: url(\"img/none.png\"); }"),
                "pages/A.html: the image in url(\"img/none.png\")",
            ),
            (
                "src/pages/A.html",
                page(".x { background: url(\"https://other.example/a.png\"); }"),
                "pages/A.html:",
            ),
            (
                "src/global.css",
                "body { background: url(\"fonts/s.woff2\"); }".to_string(),
                "global.css: line 1: the image in url(\"fonts/s.woff2\")",
            ),
            (
                "src/global.css",
                "@font-face { font-family: S; src: url(\"img/logo.png\"); }".to_string(),
                "global.css: line 1: the font in url(\"img/logo.png\")",
            ),
            (
                "src/global.css",
                "body { background: url(\"https://other.example/a.png\"); }".to_string(),
                "global.css: line 1: the image in url(",
            ),
        ] {
            fs::write(root.join("src/pages/A.html"), page(".x { color: red; }")).unwrap();
            let _ = fs::remove_file(root.join("src/global.css"));
            fs::write(root.join(file), css).unwrap();
            let e = collect_site_css(&root).unwrap_err();
            assert!(e.contains(names), "{names}: {e}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    /// Known-incompatible worker-build ("pitfall" 4 in learn-workers-rs): detected by the install source in cargo install --list
    #[test]
    fn worker_build_source_from_install_list() {
        let git = format!("hermet-prerender v0.0.0 (/repo/crates/hermet-build):\n    hermet-prerender\nworker-build v0.9.0 (https://github.com/cloudflare/workers-rs?rev={WORKER_BUILD_REV}#123b3a70):\n    worker-build\n    worker-codegen\n");
        assert_eq!(
            classify_install_list(&git, "worker-build"),
            Ok(WorkerBuildSource::Verified)
        );
        let crates = "worker-build v0.9.0:\n    worker-build\n    worker-codegen\n";
        assert!(
            matches!(classify_install_list(crates, "worker-build"), Ok(WorkerBuildSource::Incompatible(why)) if why.contains("crates.io"))
        );
        // Another commit, another package, not in the record: cannot be determined (warning)
        let other = "worker-build v0.9.0 (https://github.com/cloudflare/workers-rs?rev=0000000#0000000):\n    worker-build\n";
        assert!(classify_install_list(other, "worker-build")
            .unwrap_err()
            .contains("123b3a7"));
        assert!(
            classify_install_list("something v1.0.0:\n    worker-build\n", "worker-build")
                .unwrap_err()
                .contains("different package")
        );
        assert!(
            classify_install_list("ripgrep v14.0.0:\n    rg\n", "worker-build")
                .unwrap_err()
                .contains("does not list")
        );
        // The source URL and commit are compared up to the end / a delimiter
        for (head, ok) in [
            (format!("worker-build v0.9.0 (https://github.com/cloudflare/workers-rs.git?rev={WORKER_BUILD_REV}#123b3a70)"), true),
            (format!("worker-build v0.9.0 (https://github.com/cloudflare/workers-rs-fork?rev={WORKER_BUILD_REV}#123b3a70)"), false),
            (format!("worker-build v0.9.0 (https://github.com/cloudflare/workers-rs?rev={WORKER_BUILD_REV}x#123b3a70)"), false),
            (format!("worker-build v0.9.0 (https://github.com/cloudflare/workers-rs?branch=main&rev={WORKER_BUILD_REV}#123b3a70)"), true),
        ] {
            let got = classify_install_list(&format!("{head}:\n    worker-build\n"), "worker-build");
            assert_eq!(got == Ok(WorkerBuildSource::Verified), ok, "{head}: {got:?}");
        }
        assert!(
            is_worker_build("worker-build")
                && is_worker_build("/home/u/.cargo/bin/worker-build")
                && !is_worker_build("hermet-prerender")
        );
        // An executable that is not where cargo install puts it (<root>/bin)
        let dir = std::env::temp_dir().join(format!("hermet-wb-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("worker-build"), "").unwrap();
        assert!(
            matches!(worker_build_source_at(&dir.join("worker-build")), WorkerBuildSource::Unverified(why) if why.contains("<root>/bin"))
        );
        // Even in <root>/bin, cargo is not called without cargo's records (cargo would write empty records, creating files elsewhere)
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::write(dir.join("bin/worker-build"), "").unwrap();
        assert!(
            matches!(worker_build_source_at(&dir.join("bin/worker-build")), WorkerBuildSource::Unverified(why) if why.contains("no cargo install record"))
        );
        assert!(!dir.join(".crates.toml").exists() && !dir.join(".crates2.json").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    /// The version and install source are checked on the executable the build runs (including a path the site names) (review: in static generation, a different
    /// version of worker-build named by the site could run with only a warning and no version check)
    #[cfg(unix)]
    #[test]
    fn verify_worker_build_checks_the_given_program() {
        use std::os::unix::fs::PermissionsExt;
        let site = std::env::temp_dir().join(format!("hermet-verify-wb-{}", std::process::id()));
        let _ = fs::remove_dir_all(&site);
        let root = site.join("tools");
        fs::create_dir_all(root.join("bin")).unwrap();
        let key = format!("worker-build 0.9.0 (git+https://github.com/cloudflare/workers-rs?rev={WORKER_BUILD_REV}#{WORKER_BUILD_REV})");
        fs::write(
            root.join(".crates.toml"),
            format!("[v1]\n\"{key}\" = [\"worker-build\"]\n"),
        )
        .unwrap();
        fs::write(root.join(".crates2.json"), format!(r#"{{"installs":{{"{key}":{{"version_req":null,"bins":["worker-build"],"features":[],"all_features":false,"no_default_features":false,"profile":"release","target":"x86_64-unknown-linux-gnu","rustc":"rustc"}}}}}}"#)).unwrap();
        let bin = root.join("bin/worker-build");
        let fake = |version: &str| {
            fs::write(&bin, format!("#!/bin/sh\necho 'worker-build {version}'\n")).unwrap();
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        };
        // Even if the install source is the verified commit, a different version number stops (also checked for a path the site names)
        fake("0.8.0");
        let tool = verify_worker_build("./tools/bin/worker-build", &site);
        assert!(
            tool.bin.is_none()
                && tool
                    .problems
                    .iter()
                    .any(|d| d.code == "tool.worker_build_version"),
            "{:?}",
            tool.problems
        );
        fake("0.9.0");
        let tool = verify_worker_build("./tools/bin/worker-build", &site);
        assert_eq!(
            tool.bin.as_deref(),
            Some(
                std::path::absolute(site.join("./tools/bin/worker-build"))
                    .unwrap()
                    .as_path()
            ),
            "{:?}",
            tool.problems
        );
        assert!(tool.problems.is_empty(), "{:?}", tool.problems);
        // Even if it prints the expected version, a failing exit code does not pass
        fs::write(&bin, "#!/bin/sh\necho 'worker-build 0.9.0'\nexit 1\n").unwrap();
        let tool = verify_worker_build("./tools/bin/worker-build", &site);
        assert!(
            tool.bin.is_none()
                && tool
                    .problems
                    .iter()
                    .any(|d| d.code == "tool.worker_build_version"
                        && d.message.contains("--version failed")),
            "{:?}",
            tool.problems
        );
        // Not found
        let tool = verify_worker_build("./tools/bin/none", &site);
        assert!(tool.bin.is_none() && tool.problems[0].code == "tool.worker_build_missing");
        let _ = fs::remove_dir_all(&site);
    }

    /// Like the OS, the executable is searched for from the front of PATH among files with execute permission (review: it looked at the install source of a non-executable file)
    #[cfg(unix)]
    #[test]
    fn resolve_program_skips_files_without_exec_permission() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("hermet-resolve-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        for (d, mode) in [("a", 0o644), ("b", 0o755)] {
            fs::create_dir_all(base.join(d)).unwrap();
            let f = base.join(d).join("hermet-test-prog");
            fs::write(&f, "#!/bin/sh\n").unwrap();
            fs::set_permissions(&f, fs::Permissions::from_mode(mode)).unwrap();
        }
        fs::write(base.join("a/hermet-test-prog.exe"), "").unwrap();
        // Both the form given with a path and the form found on PATH (this process's PATH is not changed, because other tests start child processes at the same time)
        assert_eq!(resolve_program("a/hermet-test-prog", &base), None);
        assert_eq!(
            resolve_program("b/hermet-test-prog", &base),
            Some(base.join("b/hermet-test-prog"))
        );
        let path = std::env::join_paths([base.join("a"), base.join("b")]).unwrap();
        assert_eq!(
            resolve_program_in("hermet-test-prog", &base, Some(path)),
            Some(base.join("b/hermet-test-prog"))
        );
        // Relative directories in PATH are resolved against the child process's working directory (cwd)
        let rel = std::env::join_paths(["a", "b"]).unwrap();
        assert_eq!(
            resolve_program_in("hermet-test-prog", &base, Some(rel)),
            Some(base.join("b/hermet-test-prog"))
        );
        assert_eq!(
            resolve_program_in(
                "hermet-test-prog",
                Path::new("/"),
                Some(std::env::join_paths(["a", "b"]).unwrap())
            ),
            None
        );
        let _ = fs::remove_dir_all(&base);
    }

    /// Manifest and icons (learn-workers-rs proposal 8): manifest-src and img-src are added only for sites that declare them. Disallowed values stop
    #[test]
    fn manifest_and_images_only_when_declared() {
        let root = std::env::temp_dir().join(format!("hermet-manifest-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src/pages")).unwrap();
        fs::write(
            root.join("src/pages/A.html"),
            "<!doctype html><html><head><title>a</title></head><body><p>x</p></body></html>",
        )
        .unwrap();
        let cargo = |meta: &str| {
            fs::write(
                root.join("Cargo.toml"),
                format!("[package]\nname = \"x\"\n\n[package.metadata.hermet]\n{meta}\n"),
            )
            .unwrap()
        };
        cargo("font_css = \"inline\"");
        let code = generate(&root);
        assert!(
            !code.contains("manifest-src") && !code.contains("img-src"),
            "{code}"
        );
        cargo("manifest = [\"self\"]\nimages = [\"self\"]");
        let code = generate(&root);
        assert!(
            code.contains("; img-src 'self';") && code.contains("; manifest-src 'self';"),
            "{code}"
        );
        assert_eq!(code.matches("img-src").count(), 1, "{code}");
        cargo("manifest = [\"self\"]");
        let code = generate(&root);
        assert!(
            code.contains("manifest-src 'self'") && !code.contains("img-src"),
            "{code}"
        );
        cargo("images = []\nmanifest = []");
        let code = generate(&root);
        assert!(
            !code.contains("manifest-src") && !code.contains("img-src"),
            "{code}"
        );
        for bad in [
            "manifest = [\"*\"]",
            "manifest = \"self\"",
            "images = [\"https://cdn.example\"]",
            "images = [\"data\"]",
            "manifest = true",
        ] {
            cargo(bad);
            let key = bad.split(' ').next().unwrap();
            assert!(self_only(&root, key).is_err(), "{bad}");
            assert!(
                diagnose(&root)
                    .iter()
                    .any(|d| d.code == format!("site.{key}")),
                "{bad}"
            );
        }
        let _ = fs::remove_dir_all(&root);
    }

    /// Config::service_worker(): the Worker's pages register the Service Worker (one inline script, allowed by its hash),
    /// the policy has the one Trusted Types policy and worker-src 'self', and no route can be written at /sw.js.
    /// ServiceWorker::removed() keeps /sw.js for the build and leaves the pages as a site without one has them.
    #[test]
    fn a_service_worker_is_registered_by_the_pages_the_worker_renders() {
        use hermet_config::{Build, Config, ConfigError, Ctx, ServiceWorker, Worker};
        fn config(declared: Option<ServiceWorker>) -> String {
            thread_local! { static DECLARED: std::cell::RefCell<Option<ServiceWorker>> = const { std::cell::RefCell::new(None) }; }
            fn mode(_: &Ctx) -> Result<Config, ConfigError> {
                let config = Config::new()
                    .build(Build::prerender())
                    .worker(Worker::new("x").compatibility_date("2026-11-13"));
                Ok(match DECLARED.with(|d| d.borrow().clone()) {
                    Some(service_worker) => config.service_worker(service_worker),
                    None => config,
                })
            }
            DECLARED.with(|d| *d.borrow_mut() = declared);
            hermet_config::evaluate(
                &Ctx::with_env("default", []),
                &hermet_config::Site::new(mode),
            )
            .unwrap()
            .to_json()
        }
        let root =
            std::env::temp_dir().join(format!("hermet-service-worker-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src/pages")).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"x\"\n[package.metadata.hermet.prerender]\nnative = \"x\"\n",
        )
        .unwrap();
        fs::write(root.join("src/pages/A.html"), "<!doctype html><html><head><title>a</title>{hermet:head}</head><body><p>x</p></body></html>").unwrap();
        let code = |declared: Option<ServiceWorker>| {
            try_generate_parts(
                &root,
                Site::Worker,
                ConfigSource::Resolved(&config(declared)),
            )
            .unwrap_or_else(|p| panic!("{p:?}"))
            .0
            .code
        };
        let without = code(None);
        assert!(
            without.contains("script-src 'none';")
                && without.contains("trusted-types 'none'\"")
                && !without.contains("worker-src")
                && !without.contains("/sw.js"),
            "{without}"
        );

        let with = code(Some(ServiceWorker::scope("/guide/")));
        let script = service_worker::registration_script("/guide/", "");
        assert!(
            with.contains(&format!("<script>{script}</script>").replace('"', "\\\"")),
            "{with}"
        );
        assert!(
            with.contains(&format!(
                "script-src {};",
                service_worker::registration_hash("/guide/", "")
            )),
            "{with}"
        );
        assert!(
            with.contains(
                "require-trusted-types-for 'script'; trusted-types hermet-sw; worker-src 'self'\""
            ),
            "{with}"
        );
        assert!(with.contains("fixed_files: &[\"/sw.js\"]"), "{with}");

        let removed = code(Some(ServiceWorker::removed()));
        assert!(
            removed.contains("script-src 'none';")
                && removed.contains("trusted-types 'none'\"")
                && !removed.contains("serviceWorker"),
            "{removed}"
        );
        assert!(removed.contains("fixed_files: &[\"/sw.js\"]"), "{removed}");
    }

    /// The images of an image route are the site's own: its mode's policy lets them in without a declaration in Cargo.toml
    #[test]
    fn the_images_binding_allows_the_sites_images() {
        fn site(resizes: bool) -> String {
            fn worker() -> hermet_config::Worker {
                hermet_config::Worker::new("x").compatibility_date("2026-11-13")
            }
            fn off(
                _: &hermet_config::Ctx,
            ) -> Result<hermet_config::Config, hermet_config::ConfigError> {
                Ok(hermet_config::Config::new().worker(worker()))
            }
            fn on(
                _: &hermet_config::Ctx,
            ) -> Result<hermet_config::Config, hermet_config::ConfigError> {
                Ok(hermet_config::Config::new().worker(worker().env(
                    hermet_config::Images::binding("IMAGES"),
                    hermet_config::bindings::images(),
                )))
            }
            let site = hermet_config::Site::new(if resizes { on } else { off });
            hermet_config::evaluate(&hermet_config::Ctx::with_env("default", []), &site)
                .unwrap()
                .to_json()
        }
        let root = std::env::temp_dir().join(format!("hermet-images-csp-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src/pages")).unwrap();
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        fs::write(
            root.join("src/pages/A.html"),
            "<!doctype html><html><head><title>a</title></head><body><p>x</p></body></html>",
        )
        .unwrap();
        for resizes in [false, true] {
            let code =
                try_generate_parts(&root, Site::Worker, ConfigSource::Resolved(&site(resizes)))
                    .unwrap_or_else(|p| panic!("{p:?}"))
                    .0
                    .code;
            assert_eq!(code.contains("img-src 'self'"), resizes, "{code}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    /// Config::web_analytics(): the one host of Cloudflare Web Analytics' script joins script-src, and nothing else changes.
    /// Without it the policy names no host at all.
    #[test]
    fn web_analytics_adds_its_one_host_to_script_src() {
        fn config(on: bool) -> String {
            fn off(
                _: &hermet_config::Ctx,
            ) -> Result<hermet_config::Config, hermet_config::ConfigError> {
                Ok(hermet_config::Config::new()
                    .worker(hermet_config::Worker::new("x").compatibility_date("2026-11-13")))
            }
            fn with(
                _: &hermet_config::Ctx,
            ) -> Result<hermet_config::Config, hermet_config::ConfigError> {
                Ok(hermet_config::Config::new()
                    .web_analytics()
                    .worker(hermet_config::Worker::new("x").compatibility_date("2026-11-13")))
            }
            let site = hermet_config::Site::new(if on { with } else { off });
            hermet_config::evaluate(&hermet_config::Ctx::with_env("default", []), &site)
                .unwrap()
                .to_json()
        }
        let csp = |root: &Path, on: bool| {
            let (GeneratedParts { code, .. }, resolved) =
                try_generate_parts(root, Site::Worker, ConfigSource::Resolved(&config(on)))
                    .unwrap_or_else(|p| panic!("{p:?}"));
            assert_eq!(resolved.unwrap().web_analytics, on);
            let from = code.find("default-src").unwrap();
            code[from..from + code[from..].find("trusted-types 'none'").unwrap()].to_string()
        };
        let root =
            std::env::temp_dir().join(format!("hermet-web-analytics-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src/pages")).unwrap();
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        // A site without any JS of its own: script-src is 'none', or the host alone
        fs::write(
            root.join("src/pages/A.html"),
            "<!doctype html><html><head><title>a</title></head><body><p>x</p></body></html>",
        )
        .unwrap();
        assert!(
            csp(&root, false).contains("script-src 'none';"),
            "{}",
            csp(&root, false)
        );
        assert!(
            csp(&root, true).contains(&format!("script-src {WEB_ANALYTICS_SCRIPT_HOST};")),
            "{}",
            csp(&root, true)
        );
        // A site with JS: the host comes after the hashes
        fs::write(root.join("src/pages/A.html"), "<!doctype html><html><head><title>a</title>{hermet:head}</head><body><div data-island=\"cart\"></div></body></html>").unwrap();
        let (off, on) = (csp(&root, false), csp(&root, true));
        assert!(
            off.contains("script-src 'sha256-") && !off.contains("https://"),
            "{off}"
        );
        assert!(
            on.contains(&format!(" {WEB_ANALYTICS_SCRIPT_HOST}; style-src")),
            "{on}"
        );
        // Only script-src differs: what the script reports goes to the page's own host (connect-src 'self')
        assert_eq!(
            on.replace(&format!(" {WEB_ANALYTICS_SCRIPT_HOST}"), ""),
            off
        );
        assert!(
            on.contains("connect-src 'self'") && on.contains("require-trusted-types-for 'script'"),
            "{on}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// Audio and video (Houbun R3a): media-src is added only for sites that declare it. A value that is not allowed
    /// (any host, `data`, a string in place of the list) stops the build.
    #[test]
    fn media_src_only_when_declared() {
        let root = std::env::temp_dir().join(format!("hermet-media-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src/pages")).unwrap();
        fs::write(
            root.join("src/pages/A.html"),
            "<!doctype html><html><head><title>a</title></head><body><p>x</p></body></html>",
        )
        .unwrap();
        let cargo = |meta: &str| {
            fs::write(root.join("Cargo.toml"), format!("[package]\nname = \"x\"\n\n[package.metadata.hermet]\n{meta}\n\n[dependencies]\nmedia = \"1\"\n")).unwrap()
        };
        // Not added if not set (the same name under [dependencies] is not read)
        cargo("font_css = \"inline\"");
        assert!(media_sources(&root).unwrap().is_empty());
        assert!(!generate(&root).contains("media-src"));
        cargo("media = [\"self\", \"blob\"]  # read-aloud");
        assert_eq!(media_sources(&root).unwrap(), vec!["'self'", "blob:"]);
        assert!(generate(&root).contains("; media-src 'self' blob:;"));
        cargo("media = [\"blob\"]");
        assert!(generate(&root).contains("; media-src blob:;"));
        cargo("media = [\"self\"]");
        assert!(generate(&root).contains("; media-src 'self';"));
        cargo("media = []");
        assert!(!generate(&root).contains("media-src"));
        for bad in [
            "media = [\"*\"]",
            "media = [\"https://cdn.example\"]",
            "media = [\"data\"]",
            "media = \"self\"",
        ] {
            cargo(bad);
            assert!(media_sources(&root).is_err(), "{bad}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    /// External form redirects (form_redirects): the same normalized list goes into the CSP form-action and into Generated
    #[test]
    fn form_redirects_go_to_csp_and_generated() {
        let root = std::env::temp_dir().join(format!("hermet-formredir-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src/pages")).unwrap();
        fs::write(
            root.join("src/pages/A.html"),
            "<!doctype html><html><head><title>a</title></head><body><p>x</p></body></html>",
        )
        .unwrap();
        let cargo = |meta: &str| {
            fs::write(
                root.join("Cargo.toml"),
                format!("[package]\nname = \"x\"\n\n[package.metadata.hermet]\n{meta}\n"),
            )
            .unwrap()
        };
        // If not set, only 'self'
        cargo("font_css = \"inline\"");
        let code = generate(&root);
        assert!(
            code.contains("; form-action 'self';") && code.contains("form_redirects: &[]"),
            "{code}"
        );
        // Uppercase, :443, and a trailing / are normalized. Duplicates become one
        cargo("form_redirects = [\"https://Pay.Example.com:443/\", \"https://pay.example.com\", \"https://auth.example.com:8443\"]");
        assert_eq!(
            form_redirect_origins(&root).unwrap(),
            vec!["https://pay.example.com", "https://auth.example.com:8443"]
        );
        let code = generate(&root);
        assert!(
            code.contains(
                "; form-action 'self' https://pay.example.com https://auth.example.com:8443;"
            ),
            "{code}"
        );
        assert!(
            code.contains(
                "form_redirects: &[\"https://pay.example.com\", \"https://auth.example.com:8443\"]"
            ),
            "{code}"
        );
        // Internationalized (Japanese) domains become xn-- form, and an uppercase https:// is read too. The CSP gets the same form
        cargo("form_redirects = [\"HTTPS://支払い.example\"]");
        assert_eq!(
            form_redirect_origins(&root).unwrap(),
            vec!["https://xn--n8j502mt1b.example"]
        );
        assert!(generate(&root).contains("; form-action 'self' https://xn--n8j502mt1b.example;"));
        for bad in [
            "form_redirects = \"https://pay.example.com\"",
            "form_redirects = [1]",
            "form_redirects = [\"http://pay.example.com\"]",
            "form_redirects = [\"pay.example.com\"]",
            "form_redirects = [\"https://pay.example.com/checkout\"]",
            "form_redirects = [\"https://pay.example.com?x=1\"]",
            "form_redirects = [\"https://pay.example.com#x\"]",
            "form_redirects = [\"https://*.example.com\"]",
            "form_redirects = [\"https://user@pay.example.com\"]",
            "form_redirects = [\"https://\"]",
            "form_redirects = [\"https://pay..example.com\"]",
            "form_redirects = [\"https://pay.example.com:0\"]",
            "form_redirects = [\"https://pay.example.com:99999\"]",
            "form_redirects = [\"https://127.0.0.1\"]",
            "form_redirects = [\"https://0x7f.0x1\"]",
            "form_redirects = [\"https://pay.0x1\"]",
            "form_redirects = [\"https://[::1]\"]",
            "form_redirects = [\"https://pay.example.com/checkout/..\"]",
            "form_redirects = [\"https://pay.example.com/./\"]",
            "form_redirects = [\"https://pay.example.com\\\\x\"]",
            "form_redirects = [\"https://pay.example.com.\"]",
            "form_redirects = [\"https://pay example.com\"]",
            "form_redirects = [\"'self'\"]",
        ] {
            cargo(bad);
            assert!(form_redirect_origins(&root).is_err(), "{bad}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    /// Even with @font-face moved out, it passes the same checks as inline (2026-11-19, review feedback)
    #[test]
    fn external_font_css_is_checked_like_inline() {
        let root = std::env::temp_dir().join(format!("hermet-fontcheck-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src/pages")).unwrap();
        fs::create_dir_all(root.join("static/fonts")).unwrap();
        fs::write(root.join("static/fonts/s.woff2"), b"f").unwrap();
        let good = "@font-face { font-family: S; src: url(\"fonts/s.woff2\") format(\"woff2\"); }\nbody { font-family: S; }\n";
        let bad = "@font-face { font-family: S; src: url(\"fonts/s.woff2\") format(\"woff2\"; }\nbody { font-family: S; }\n";
        // The deferred script is written directly in <head>, so it must not contain </ (the URL is only the hashed name the build creates)
        let loader = font_css_loader("/static/fonts.0123456789abcdef.css");
        assert!(
            !loader.contains("</") && loader.contains("\"/static/fonts.0123456789abcdef.css\""),
            "{loader}"
        );
        for mode in ["inline", "external", "deferred"] {
            fs::write(
                root.join("Cargo.toml"),
                format!(
                    "[package]\nname = \"x\"\n[package.metadata.hermet]\nfont_css = \"{mode}\"\n"
                ),
            )
            .unwrap();
            fs::write(root.join("src/global.css"), bad).unwrap();
            let err = collect_site_css(&root).unwrap_err();
            assert!(
                err.contains("global.css") && err.contains("line 1"),
                "{mode}: {err}"
            );
            fs::write(root.join("src/global.css"), good).unwrap();
            let ok = collect_site_css(&root).unwrap();
            assert_eq!(ok.font_css.is_some(), mode != "inline", "{mode}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    /// css = "external" (Issue #127): the site's CSS is one file, /assets/site.<hash>.css, that every page links to;
    /// css = "split" (opt-in): shared base (/assets/site.<hash>.css) + per-template scoped files pruned per page;
    /// the policy allows external files with 'self' in place of the hash. Default and "inline" keep one <style>.
    #[test]
    fn the_sites_css_goes_into_one_file_when_asked() {
        let root = std::env::temp_dir().join(format!("hermet-css-file-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let put = |rel: &str, text: &str| {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        let cargo = |setting: &str| {
            put(
                "Cargo.toml",
                &format!("[package]\nname = \"x\"\n[package.metadata.hermet]\n{setting}\n"),
            )
        };
        put("src/global.css", "body{margin:0}\r\n");
        put("src/pages/A.html", "<!doctype html><html><head>{hermet:head}</head><body><p class=\"a\">x</p></body></html><style>@keyframes pop{to{opacity:1}}.a{color:red}</style>");
        put("src/components/menu.html", "<x-menu><template shadowrootmode=\"open\"><style>:host{display:block}</style><slot></slot></template></x-menu>");
        let parts =
            |site: Site| try_generate_parts(&root, site, ConfigSource::Unavailable).unwrap();
        cargo("");
        let (
            GeneratedParts {
                code: inline,
                island_js: no_files,
                ..
            },
            _,
        ) = parts(Site::Worker);
        assert!(
            inline.contains("<style>")
                && !inline.contains("rel=\\\"stylesheet\\\"")
                && !inline.contains("style-src 'self'")
                && no_files.is_empty(),
            "{inline}"
        );
        assert!(
            inline.contains("page_styles: &[]"),
            "inline does not populate page_styles: {inline}"
        );
        cargo("css = \"inline\"");
        assert_eq!(parts(Site::Worker).0.code, inline);

        // css = "external": one content-hashed file /assets/site.<hash>.css, page_styles stays empty
        cargo("css = \"external\"");
        let (
            GeneratedParts {
                code: ext_code,
                island_js: ext_files,
                ..
            },
            _,
        ) = parts(Site::Worker);
        let ext_css = normalize_newlines(&collect_site_css(&root).unwrap().css.unwrap());
        let (ext_path, ext_integrity) = (
            format!(
                "/assets/site.{}.css",
                &hex(&sha256(ext_css.as_bytes()))[..16]
            ),
            base64(&sha256(ext_css.as_bytes())),
        );
        assert_eq!(ext_files, [(ext_path.clone(), ext_css.clone())]);
        assert!(
            inline.contains(&format!("head: {:?}", format!("<style>{ext_css}</style>"))),
            "the same CSS as inline: {inline}"
        );
        assert!(ext_code.contains(&format!("head: \"<link rel=\\\"stylesheet\\\" href=\\\"{ext_path}\\\" integrity=\\\"sha256-{ext_integrity}\\\">\"")), "{ext_code}");
        assert!(
            ext_code.contains("page_styles: &[]"),
            "external keeps single file with empty page_styles: {ext_code}"
        );
        let shadow = base64(&sha256(b":host{display:block}"));
        assert!(
            ext_code.contains(&format!("style-src 'self' 'sha256-{shadow}';")),
            "{ext_code}"
        );
        assert!(
            inline.contains(&format!("'sha256-{ext_integrity}'"))
                && !ext_code.contains(&format!("'sha256-{ext_integrity}'")),
            "{ext_code}"
        );
        assert!(ext_code.contains("files: &[], html_key: "), "{ext_code}");
        let (
            GeneratedParts {
                code: ext_carried, ..
            },
            _,
        ) = parts(Site::Static);
        assert!(
            ext_carried.contains(&format!(
                "files: &[({ext_path:?}, {ext_css:?})], html_key: "
            )),
            "{ext_carried}"
        );

        // css = "split": shared base (/assets/site.<hash>.css, with @keyframes) + per-template scoped CSS (/assets/style-pages-a.<hash>.css)
        cargo("css = \"split\"");
        let (
            GeneratedParts {
                code,
                island_js: files,
                ..
            },
            _,
        ) = parts(Site::Worker);
        let split = collect_site_css(&root).unwrap().split.unwrap();
        let base_css = normalize_newlines(&split.base);
        let scoped_css = normalize_newlines(&split.scoped[0].css);
        assert!(
            base_css.contains("@keyframes pop{"),
            "@keyframes stays in base sheet: {base_css}"
        );
        assert!(
            !scoped_css.contains("@keyframes"),
            "scoped sheet does not carry @keyframes: {scoped_css}"
        );
        let (base_path, base_integrity) = (
            format!(
                "/assets/site.{}.css",
                &hex(&sha256(base_css.as_bytes()))[..16]
            ),
            base64(&sha256(base_css.as_bytes())),
        );
        let (scoped_path, scoped_integrity) = (
            format!(
                "/assets/style-pages-a.{}.css",
                &hex(&sha256(scoped_css.as_bytes()))[..16]
            ),
            base64(&sha256(scoped_css.as_bytes())),
        );
        assert_eq!(
            files,
            [
                (base_path.clone(), base_css.clone()),
                (scoped_path.clone(), scoped_css.clone())
            ]
        );
        let expected_head = format!(
            "<link rel=\"stylesheet\" href=\"{base_path}\" integrity=\"sha256-{base_integrity}\"><link rel=\"stylesheet\" href=\"{scoped_path}\" integrity=\"sha256-{scoped_integrity}\">"
        );
        assert!(code.contains(&format!("head: {expected_head:?}")), "{code}");
        assert!(
            code.contains("page_styles: &[::hermet::PageStyle { classes: &[\"a_"),
            "{code}"
        );
        assert!(!code.contains(&format!("page_styles: &[::hermet::PageStyle {{ classes: &[], tag: \"<link rel=\\\"stylesheet\\\" href=\\\"{base_path}")), "{code}");
        // Editing the template's scoped rule leaves the shared base stylesheet hash unchanged
        put("src/pages/A.html", "<!doctype html><html><head>{hermet:head}</head><body><p class=\"a\">x</p></body></html><style>@keyframes pop{to{opacity:1}}.a{color:blue}</style>");
        let (
            GeneratedParts {
                island_js: edited_files,
                ..
            },
            _,
        ) = parts(Site::Worker);
        assert_eq!(
            edited_files[0],
            (base_path.clone(), base_css.clone()),
            "base stylesheet hash must not change on component/page style edit"
        );
        assert_ne!(
            edited_files[1].0, scoped_path,
            "edited template stylesheet hash must update"
        );
        put("src/pages/A.html", "<!doctype html><html><head>{hermet:head}</head><body><p class=\"a\">x</p></body></html><style>@keyframes pop{to{opacity:1}}.a{color:red}</style>");
        assert!(
            code.contains(&format!("style-src 'self' 'sha256-{shadow}';")),
            "{code}"
        );
        assert!(code.contains("files: &[], html_key: "), "{code}");
        let (GeneratedParts { code: carried, .. }, _) = parts(Site::Static);
        assert!(carried.contains(&format!("files: &[({base_path:?}, {base_css:?}), ({scoped_path:?}, {scoped_css:?})], html_key: ")), "{carried}");

        // An unknown value stops the build, with or without CSS
        cargo("css = \"file\"");
        let codes = |site: Site| {
            try_generate_parts(&root, site, ConfigSource::Unavailable)
                .err()
                .unwrap_or_default()
                .into_iter()
                .map(|d| (d.code, d.message))
                .collect::<Vec<_>>()
        };
        let found = codes(Site::Worker);
        assert!(
            found.len() == 1
                && found[0].0 == "site.css"
                && found[0]
                    .1
                    .contains("must be \"inline\", \"external\", or \"split\": file"),
            "{found:?}"
        );
        cargo("css = true");
        assert!(codes(Site::Static)[0].1.contains("must be a string"));
        // A site without CSS: nothing to link, and no 'self'
        for mode in ["external", "split"] {
            cargo(&format!("css = \"{mode}\""));
            let _ = fs::remove_file(root.join("src/global.css"));
            put(
                "src/pages/A.html",
                "<!doctype html><html><head>{hermet:head}</head><body><p>x</p></body></html>",
            );
            let _ = fs::remove_file(root.join("src/components/menu.html"));
            let (
                GeneratedParts {
                    code: none,
                    island_js: files,
                    ..
                },
                _,
            ) = parts(Site::Worker);
            assert!(
                none.contains("head: \"\"")
                    && none.contains("style-src 'none'")
                    && files.is_empty(),
                "{mode}: {none}"
            );
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn separated_font_css_is_minified() {
        let root = std::env::temp_dir().join(format!("hermet-font-minify-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(root.join("static/fonts")).unwrap();
        fs::write(root.join("static/fonts/a.woff2"), b"woff2").unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"x\"\n[package.metadata.hermet]\nfont_css = \"external\"\n",
        )
        .unwrap();
        fs::write(
            root.join("src/global.css"),
            "/* font comment */\n@font-face {\n  font-family: \"A\";\n  src: url(\"fonts/a.woff2\") format(\"woff2\");\n}\nbody {\n  margin: 0;\n}\n",
        )
        .unwrap();
        let site = collect_site_css(&root).unwrap();
        let font_css = site.font_css.expect("separated font CSS");
        assert!(!font_css.contains("/*"), "{font_css}");
        assert!(!font_css.contains('\n'), "{font_css}");
        assert!(
            font_css.starts_with("@font-face{font-family:\"A\";src:url(\"/static/fonts/a."),
            "{font_css}"
        );
        assert!(font_css.ends_with("format(\"woff2\")}"), "{font_css}");
        let _ = fs::remove_dir_all(&root);
    }

    /// A site's modules (src/modules/, Issue #53): each is served, and named in an import map with its integrity; the
    /// policy allows the map and each module by hash. No module is put in <head> as a <script>
    #[test]
    fn modules_are_served_and_named_in_an_import_map() {
        let root = std::env::temp_dir().join(format!("hermet-modules-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let put = |rel: &str, text: &str| {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        let chart = "export default function chart() {}\n";
        let part = "customElements.define(\"x-part\", class extends HTMLElement { async connectedCallback() { const { default: chart } = await import(\"chart\"); chart(); } });\n";
        put("Cargo.toml", "[package]\nname = \"x\"\n");
        put(
            "src/pages/A.html",
            "<!doctype html><html><head>{hermet:head}</head><body><x-part></x-part></body></html>",
        );
        put(
            "src/components/part.html",
            &format!("<script type=\"module\">{part}</script>"),
        );
        // Without the folder: no import map, and the head a site got before
        let before = generate(&root);
        assert!(!before.contains("importmap"), "{before}");
        put("src/modules/chart.js", chart);
        put(
            "src/modules/date-format.js",
            "export const format = (d) => String(d);\n",
        );
        let (code, files) = generate_parts(&root);
        let digest = |body: &str| {
            (
                hex(&sha256(body.as_bytes()))[..16].to_string(),
                base64(&sha256(body.as_bytes())),
            )
        };
        let (chart_hash, chart_integrity) = digest(chart);
        let (part_hash, part_integrity) = digest(part);
        let chart_url = format!("/assets/chart.{chart_hash}.js");
        // Served: the Client Island's JS and both modules
        let served: Vec<&str> = files.iter().map(|(path, _)| path.as_str()).collect();
        assert_eq!(served.len(), 3, "{served:?}");
        assert!(
            served.contains(&chart_url.as_str())
                && served.iter().any(|p| p.starts_with("/assets/date-format.")),
            "{served:?}"
        );
        assert_eq!(
            files.iter().find(|(path, _)| *path == chart_url).unwrap().1,
            chart
        );
        // The import map: names in the order of the files, each URL with its integrity. It comes before the module script
        let map = format!("{{\"imports\":{{\"chart\":\"{chart_url}\",\"date-format\":\"");
        let escaped = |text: &str| format!("{text:?}").trim_matches('"').to_string();
        assert!(
            code.contains(&escaped(&format!("<script type=\"importmap\">{map}"))),
            "{code}"
        );
        assert!(
            code.contains(&escaped(&format!(
                "\"integrity\":{{\"{chart_url}\":\"sha256-{chart_integrity}\","
            ))),
            "{code}"
        );
        // (with experimental-island-bundle the Client Islands' JS is one file, /assets/islands.<hash>.js)
        let (map_at, part_at) = (
            code.find("importmap").unwrap(),
            code.find("type=\\\"module\\\" src=").unwrap(),
        );
        assert!(map_at < part_at, "{code}");
        assert_eq!(
            served.contains(&format!("/assets/part.{part_hash}.js").as_str()),
            cfg!(not(feature = "experimental-island-bundle")),
            "{served:?}"
        );
        // No <script src> for a module: it loads when a Client Island imports it
        assert!(
            !code.contains(&escaped(&format!("src=\"{chart_url}\""))),
            "{code}"
        );
        // The policy: the Client Island, the import map and each module, by hash and nothing else
        let csp = code
            .split("csp: \"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        let script_src = csp
            .split("script-src ")
            .nth(1)
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        assert_eq!(script_src.matches("'sha256-").count(), 4, "{script_src}");
        assert!(
            script_src.contains(&format!("'sha256-{chart_integrity}'")),
            "{script_src}"
        );
        assert_eq!(
            script_src.contains(&format!("'sha256-{part_integrity}'")),
            cfg!(not(feature = "experimental-island-bundle")),
            "{script_src}"
        );
        assert!(
            !script_src.contains("'self'") && !script_src.contains("strict-dynamic"),
            "{script_src}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// Generated::lazy_head records lazy element names, the exact inline loader tag, and marks the import map
    /// prunable only when src/modules/ is empty, without changing the site-wide hash-only CSP.
    #[cfg(not(feature = "experimental-island-bundle"))]
    #[test]
    fn lazy_head_metadata_reflects_deferred_islands_and_modules() {
        let root =
            std::env::temp_dir().join(format!("hermet-lazy-head-meta-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let put = |rel: &str, text: &str| {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        let stage = "customElements.define(\"x-stage\", class extends HTMLElement {});\n";
        put("Cargo.toml", "[package]\nname = \"x\"\n");
        put("src/pages/A.html", "<!doctype html><html><head>{hermet:head}</head><body><x-stage></x-stage></body></html>");
        // Without load="...": lazy_head is None
        let no_lazy = generate(&root);
        assert!(no_lazy.contains("lazy_head: None"), "{no_lazy}");

        // With load="visible" and no src/modules/: prunable_import_map_tag is Some(<script type="importmap">...)
        put(
            "src/components/stage.html",
            &format!("<script type=\"module\" for=\"x-stage\" load=\"visible\">{stage}</script>"),
        );
        let without_modules = generate(&root);
        assert!(without_modules.contains("lazy_head: Some(::hermet::LazyHead { elements: &[\"x-stage\"], loader_tag: \"<script>"), "{without_modules}");
        assert!(
            without_modules
                .contains("prunable_import_map_tag: Some(\"<script type=\\\"importmap\\\">"),
            "{without_modules}"
        );

        // With src/modules/helper.js: prunable_import_map_tag is None (eager islands may import("helper"))
        put("src/modules/helper.js", "export const ok = 1;\n");
        let with_modules = generate(&root);
        assert!(with_modules.contains("lazy_head: Some(::hermet::LazyHead { elements: &[\"x-stage\"], loader_tag: \"<script>"), "{with_modules}");
        assert!(
            with_modules.contains("prunable_import_map_tag: None })"),
            "{with_modules}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// load="hover" (Issue #53): the Client Island's JS is served and allowed by the policy, but is no <script> of the
    /// page. The import map has its integrity, and an inline loader, allowed by its hash, imports it by its URL
    #[cfg(not(feature = "experimental-island-bundle"))]
    #[test]
    fn hover_loaded_client_js_is_in_the_import_map_and_the_loader() {
        let root = std::env::temp_dir().join(format!("hermet-hover-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let put = |rel: &str, text: &str| {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        let menu = "customElements.define(\"x-menu\", class extends HTMLElement {});\n";
        let now = "customElements.define(\"x-now\", class extends HTMLElement {});\n";
        put("Cargo.toml", "[package]\nname = \"x\"\n");
        put("src/pages/A.html", "<!doctype html><html><head>{hermet:head}</head><body><x-menu></x-menu><x-now></x-now></body></html>");
        put(
            "src/components/now.html",
            &format!("<script type=\"module\">{now}</script>"),
        );
        // Without load="hover": no import map and no loader
        let before = generate(&root);
        assert!(
            !before.contains("importmap") && !before.contains("pointerover"),
            "{before}"
        );
        put(
            "src/components/menu.html",
            &format!(
                "<script type=\"module\" for=\"x-menu x-menu-item\" load=\"hover\">{menu}</script>"
            ),
        );
        let (code, files) = generate_parts(&root);
        let digest = |body: &str| {
            (
                hex(&sha256(body.as_bytes()))[..16].to_string(),
                base64(&sha256(body.as_bytes())),
            )
        };
        let (menu_hash, menu_integrity) = digest(menu);
        let menu_url = format!("/assets/menu.{menu_hash}.js");
        let escaped = |text: &str| format!("{text:?}").trim_matches('"').to_string();
        // Served, and not a <script> of the page; the other Client Island still is
        assert!(
            files
                .iter()
                .any(|(path, body)| *path == menu_url && body == menu),
            "{files:?}"
        );
        assert!(
            !code.contains(&escaped(&format!("src=\"{menu_url}\"")))
                && code.contains("src=\\\"/assets/now."),
            "{code}"
        );
        // The import map: no name to import it by, only its integrity
        assert!(code.contains(&escaped(&format!("<script type=\"importmap\">{{\"imports\":{{}},\"integrity\":{{\"{menu_url}\":\"sha256-{menu_integrity}\"}}}}</script>"))), "{code}");
        // The loader, right after the import map and before the module scripts, with each element and the URL
        let loader = client::loader(
            &[later_js(
                &["x-menu", "x-menu-item"],
                When::Hover,
                "menu",
                menu,
            )],
            "",
        );
        assert!(
            loader.contains(&format!(
                "const h=new Map([[\"x-menu\",\"{menu_url}\"],[\"x-menu-item\",\"{menu_url}\"]])"
            )),
            "{loader}"
        );
        // A site with load="hover" alone gets the part of the loader that listens, and not the part that reads the document
        assert!(
            !loader.contains("IntersectionObserver")
                && !loader.contains("MutationObserver")
                && !loader.contains("matchMedia"),
            "{loader}"
        );
        let (map_at, loader_at, module_at) = (
            code.find("importmap").unwrap(),
            code.find("pointerover").unwrap(),
            code.find("type=\\\"module\\\" src=").unwrap(),
        );
        assert!(map_at < loader_at && loader_at < module_at, "{code}");
        // The policy: the Client Island loaded with the page, the import map, the hover JS and the loader, by hash
        let csp = code
            .split("csp: \"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        let script_src = csp
            .split("script-src ")
            .nth(1)
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        assert_eq!(script_src.matches("'sha256-").count(), 4, "{script_src}");
        for hash in [menu_integrity, base64(&sha256(loader.as_bytes()))] {
            assert!(
                script_src.contains(&format!("'sha256-{hash}'")),
                "{script_src}"
            );
        }
        assert!(
            !script_src.contains("'self'") && !script_src.contains("strict-dynamic"),
            "{script_src}"
        );
        // load="visible" and load="media …": served and in the import map the same way; the loader names each element
        // under its own way of loading, with the media query of each
        let seen = "customElements.define(\"x-seen\", class extends HTMLElement {});\n";
        let narrow = "customElements.define(\"x-narrow\", class extends HTMLElement {});\n";
        put(
            "src/components/seen.html",
            &format!("<script type=\"module\" for=\"x-seen\" load=\"visible\">{seen}</script>"),
        );
        put("src/components/narrow.html", &format!("<script type=\"module\" for=\"x-narrow x-narrow-item\" load=\"media  (width  &lt;= 600px)\">{narrow}</script>"));
        let problems = diagnose(&root);
        assert!(
            problems.len() == 1
                && problems[0].code == "html.client_load"
                && problems[0].message.contains("'&'"),
            "{problems:?}"
        );
        put("src/components/narrow.html", &format!("<script type=\"module\" for=\"x-narrow x-narrow-item\" load=\"media  (width  <= 600px)\">{narrow}</script>"));
        let (code, files) = generate_parts(&root);
        let (seen_url, narrow_url) = (
            format!("/assets/seen.{}.js", digest(seen).0),
            format!("/assets/narrow.{}.js", digest(narrow).0),
        );
        for (url, body) in [(&seen_url, seen), (&narrow_url, narrow)] {
            assert!(
                files.iter().any(|(path, text)| path == url && text == body),
                "{files:?}"
            );
            assert!(
                !code.contains(&escaped(&format!("src=\"{url}\""))),
                "{code}"
            );
            assert!(
                code.contains(&escaped(&format!(
                    "\"{url}\":\"sha256-{}\"",
                    digest(body).1
                ))),
                "{code}"
            );
        }
        for part in [
            format!("const h=new Map([[\"x-menu\",\"{menu_url}\"],[\"x-menu-item\",\"{menu_url}\"]])"),
            format!("const v=new Map([[\"x-seen\",\"{seen_url}\"]]),q=new Map([[\"x-narrow\",\"{narrow_url}\"],[\"x-narrow-item\",\"{narrow_url}\"]]),Q={{\"x-narrow\":\"(width \\x3c= 600px)\",\"x-narrow-item\":\"(width \\x3c= 600px)\"}}"),
            "rootMargin:\"200px\"".to_string(),
            "document.readyState===\"loading\"".to_string(),
            "requestAnimationFrame".to_string(),
            "cancelAnimationFrame".to_string(),
            "new WeakSet".to_string(),
            "io.unobserve(n)".to_string(),
            "removeEventListener(\"change\"".to_string(),
            "[data-island]".to_string(),
            "script[type=\"module\"]".to_string(),
        ] {
            assert!(code.contains(&escaped(&part)), "{part}\n{code}");
        }
        // A visible/media-only loader (without hover) still builds a valid querySelector without referencing `h`, and contains no `</` or `<!--`
        let vis_only = client::loader(&[later_js(&["x-seen"], When::Visible, "seen", seen)], "");
        assert!(
            vis_only.contains("'[data-island],script[type=\"module\"]'")
                && !vis_only.contains("h.keys()"),
            "{vis_only}"
        );
        assert!(
            !vis_only.contains("</") && !vis_only.contains("<!--"),
            "{vis_only}"
        );
        // The loader replaces no function of the page (it does not wrap attachShadow to be told of new shadow roots)
        assert!(
            !code.contains("attachShadow") && !code.contains(".prototype"),
            "{code}"
        );
        let csp = code
            .split("csp: \"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        let script_src = csp
            .split("script-src ")
            .nth(1)
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        // The four above (the loader's hash is another now), and the two files
        assert_eq!(script_src.matches("'sha256-").count(), 6, "{script_src}");
        let _ = fs::remove_dir_all(&root);
    }

    /// `html_key` (Issue #165): one value for what a page's HTML depends on outside the page's own Rust. It is the same
    /// for two builds of the same site and for a build that changes only Rust, and another when a template, a `<style>`,
    /// a Client Island's JS, a file in `static/` or in `public/`, or the public origin changes.
    #[test]
    fn html_key_follows_what_a_pages_html_depends_on() {
        let root = std::env::temp_dir().join(format!("hermet-html-key-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let put = |rel: &str, text: &str| {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        let key = |code: &str| {
            code.split("html_key: \"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .unwrap()
                .to_string()
        };
        put("Cargo.toml", "[package]\nname = \"x\"\n");
        put("src/lib.rs", "pub fn a() {}\n");
        put("src/pages/A.html", "<!doctype html><html><head>{hermet:head}</head><body><p>a</p><x-now></x-now></body></html>");
        put("src/components/now.html", "<script type=\"module\">customElements.define(\"x-now\", class extends HTMLElement {});\n</script>");
        put("src/global.css", "p { color: black }\n");
        put(
            "static/logo.svg",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>",
        );
        put("public/robots.txt", "User-agent: *\n");
        let first = key(&generate(&root));
        assert!(
            first.len() == 32 && first.bytes().all(|b| b.is_ascii_hexdigit()),
            "{first}"
        );
        assert_eq!(key(&generate(&root)), first, "the same site, built again");
        // Rust alone: the value stays (the page's own version is what the site raises for that)
        put("src/lib.rs", "pub fn a() { let _ = 1; }\n");
        assert_eq!(key(&generate(&root)), first, "a change to Rust alone");
        // Each of these gives another value, and going back gives the first one again
        for (file, before, after) in [
            ("src/pages/A.html", "<!doctype html><html><head>{hermet:head}</head><body><p>a</p><x-now></x-now></body></html>", "<!doctype html><html><head>{hermet:head}</head><body><p>b</p><x-now></x-now></body></html>"),
            ("src/components/now.html", "<script type=\"module\">customElements.define(\"x-now\", class extends HTMLElement {});\n</script>", "<script type=\"module\">customElements.define(\"x-now\", class extends HTMLElement { connectedCallback() {} });\n</script>"),
            ("src/global.css", "p { color: black }\n", "p { color: navy }\n"),
            ("static/logo.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>", "<svg xmlns=\"http://www.w3.org/2000/svg\"><path d=\"M0 0\"/></svg>"),
            ("public/robots.txt", "User-agent: *\n", "User-agent: *\nDisallow: /x\n"),
        ] {
            put(file, after);
            assert_ne!(key(&generate(&root)), first, "{file} changed");
            put(file, before);
            assert_eq!(key(&generate(&root)), first, "{file} as it was");
        }
        // One more file served, with nothing else changed
        put("public/humans.txt", "x\n");
        assert_ne!(key(&generate(&root)), first, "a file added to public/");
        fs::remove_file(root.join("public/humans.txt")).unwrap();
        // The parts are told apart: the same text as the head or as the policy gives two values, and so do a file and a template of one name
        let hash = sha256(b"x");
        assert_ne!(
            html_key("a", "b", None, "", Vec::new(), Vec::new()),
            html_key("b", "a", None, "", Vec::new(), Vec::new())
        );
        assert_ne!(
            html_key("", "", None, "", vec![("a".into(), hash)], Vec::new()),
            html_key("", "", None, "", Vec::new(), vec![("a".into(), hash)])
        );
        assert_ne!(
            html_key("", "", None, "", Vec::new(), Vec::new()),
            html_key(
                "",
                "",
                Some("https://example.com"),
                "",
                Vec::new(),
                Vec::new()
            )
        );
        // The order the files were found in does not matter
        assert_eq!(
            html_key(
                "",
                "",
                None,
                "",
                vec![("a".into(), hash), ("b".into(), hash)],
                Vec::new()
            ),
            html_key(
                "",
                "",
                None,
                "",
                vec![("b".into(), hash), ("a".into(), hash)],
                Vec::new()
            )
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// for="x-…" without load (Issue #53): the JS is in the head and the policy as every Client Island's, and Generated
    /// lists it with its elements, for the Shared Renderer and the Gate to match against a page's HTML
    #[cfg(not(feature = "experimental-island-bundle"))]
    #[test]
    fn client_js_for_an_element_is_listed_in_generated() {
        let root = std::env::temp_dir().join(format!("hermet-for-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let put = |rel: &str, text: &str| {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        let chart = "customElements.define(\"x-chart\", class extends HTMLElement {});\n";
        put("Cargo.toml", "[package]\nname = \"x\"\n");
        put("src/pages/A.html", "<!doctype html><html><head>{hermet:head}</head><body><x-chart></x-chart><x-now></x-now></body></html>");
        put("src/components/now.html", "<script type=\"module\">customElements.define(\"x-now\", class extends HTMLElement {});\n</script>");
        put(
            "src/components/chart.html",
            &format!("<script type=\"module\">{chart}</script>"),
        );
        // Without for: nothing listed, and the head and policy a site got before
        let before = generate(&root);
        assert!(
            before.contains("page_scripts: &[], files: &[], html_key: "),
            "{before}"
        );
        put(
            "src/components/chart.html",
            &format!("<script type=\"module\" for=\"x-chart x-chart-legend\">{chart}</script>"),
        );
        let code = generate(&root);
        let (hash, integrity) = (
            hex(&sha256(chart.as_bytes()))[..16].to_string(),
            base64(&sha256(chart.as_bytes())),
        );
        let listed = format!("page_scripts: &[::hermet::ElementScript {{ elements: &[\"x-chart\", \"x-chart-legend\"], src: \"/assets/chart.{hash}.js\", integrity: \"{integrity}\" }}], files: &[], html_key: ");
        assert!(code.contains(&listed), "{code}");
        // The head and the policy are the ones from before: every page may get the script, so the policy allows it on all
        let upto = |code: &str| code.split(", page_scripts: ").next().unwrap().to_string();
        assert_eq!(upto(&code), upto(&before));
        // The <script> in the head is the form the Shared Renderer looks for
        let tag = hermet_syntax::ElementScript {
            elements: &["x-chart"],
            src: &format!("/assets/chart.{hash}.js"),
            integrity: &integrity,
        }
        .head_tag();
        assert!(
            code.contains(&format!("{tag:?}").trim_matches('"').to_string()),
            "{code}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// What a Client Island's <script> may declare: load="hover" with for="…" naming custom elements, each by one <script>
    #[test]
    fn client_loading_declarations_are_checked() {
        let attrs = |pairs: &[(&str, Option<&str>)]| {
            pairs
                .iter()
                .map(|(n, v)| (n.to_string(), v.map(str::to_string)))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            client::loading(&attrs(&[("type", Some("module"))])),
            Ok(Loading::default())
        );
        assert_eq!(
            client::loading(&attrs(&[
                ("type", Some("module")),
                ("for", Some("x-menu  x-menu-item")),
                ("load", Some("hover"))
            ])),
            Ok(Loading {
                elements: vec!["x-menu".into(), "x-menu-item".into()],
                when: Some(When::Hover)
            })
        );
        assert_eq!(
            client::loading(&attrs(&[
                ("for", Some("x-map")),
                ("load", Some(" visible "))
            ])),
            Ok(Loading {
                elements: vec!["x-map".into()],
                when: Some(When::Visible)
            })
        );
        // The media query, with each run of whitespace as one space
        for (written, query) in [
            ("media (max-width: 600px)", "(max-width: 600px)"),
            (
                "media\n  (prefers-reduced-motion:\tno-preference)",
                "(prefers-reduced-motion: no-preference)",
            ),
            (
                "media screen and (min-width: 40em), print",
                "screen and (min-width: 40em), print",
            ),
            (
                "media (400px <= width <= 700px)",
                "(400px <= width <= 700px)",
            ),
            (
                "media not all and (min-aspect-ratio: 16/9)",
                "not all and (min-aspect-ratio: 16/9)",
            ),
            ("media print", "print"),
        ] {
            assert_eq!(
                client::loading(&attrs(&[("for", Some("x-menu")), ("load", Some(written))])),
                Ok(Loading {
                    elements: vec!["x-menu".into()],
                    when: Some(When::Media(query.into()))
                }),
                "{written}"
            );
        }
        // for alone: loaded with the page, on the pages that have the element
        assert_eq!(
            client::loading(&attrs(&[("for", Some("x-menu"))])),
            Ok(Loading {
                elements: vec!["x-menu".into()],
                when: None
            })
        );
        for bad in [
            attrs(&[("load", Some("hover"))]),
            attrs(&[("load", Some("hover")), ("for", Some(""))]),
            attrs(&[("load", Some("hover")), ("for", None)]),
            attrs(&[("load", Some("idle")), ("for", Some("x-menu"))]),
            attrs(&[("load", Some("Visible")), ("for", Some("x-menu"))]),
            attrs(&[("load", Some("visible 400px")), ("for", Some("x-menu"))]),
            attrs(&[("load", Some("visible"))]),
            attrs(&[("load", Some("media (max-width: 600px)"))]),
            // A media query: there is one, in the characters of one, with brackets that match
            attrs(&[("load", Some("media")), ("for", Some("x-menu"))]),
            attrs(&[("load", Some("media  ")), ("for", Some("x-menu"))]),
            attrs(&[
                ("load", Some("media(max-width: 600px)")),
                ("for", Some("x-menu")),
            ]),
            attrs(&[("load", Some("mediaprint")), ("for", Some("x-menu"))]),
            attrs(&[
                ("load", Some("media (max-width: 600px")),
                ("for", Some("x-menu")),
            ]),
            attrs(&[
                ("load", Some("media max-width: 600px)")),
                ("for", Some("x-menu")),
            ]),
            attrs(&[
                ("load", Some("media )max-width: 600px(")),
                ("for", Some("x-menu")),
            ]),
            attrs(&[
                ("load", Some("media (width &lt; 600px)")),
                ("for", Some("x-menu")),
            ]),
            attrs(&[
                ("load", Some("media (max-width: 600px);alert(1)")),
                ("for", Some("x-menu")),
            ]),
            attrs(&[("load", Some("media \"print\"")), ("for", Some("x-menu"))]),
            attrs(&[
                ("load", Some("media (max-width: 600px)\\")),
                ("for", Some("x-menu")),
            ]),
            attrs(&[
                ("load", Some("media （max-width: 600px）")),
                ("for", Some("x-menu")),
            ]),
            attrs(&[("load", None), ("for", Some("x-menu"))]),
            attrs(&[("for", Some(""))]),
            attrs(&[("for", None)]),
            attrs(&[("for", Some("menu"))]),
            attrs(&[("load", Some("hover")), ("for", Some("menu"))]),
            attrs(&[("load", Some("hover")), ("for", Some("X-Menu"))]),
            attrs(&[("load", Some("hover")), ("for", Some("x-menu,x-item"))]),
            attrs(&[("load", Some("hover")), ("for", Some("x-menu x-menu"))]),
            attrs(&[("load", Some("hover")), ("for", Some("-menu"))]),
            attrs(&[("load", Some("hover")), ("for", Some("x-"))]),
            attrs(&[("load", Some("hover")), ("for", Some("x-menu\"]"))]),
            // Written twice: a browser would keep the first and drop the second
            attrs(&[("for", Some("x-menu")), ("for", Some("x-item"))]),
            attrs(&[("for", Some("x-menu")), ("for", Some("x-menu"))]),
            attrs(&[
                ("for", Some("x-menu")),
                ("load", Some("hover")),
                ("load", Some("hover")),
            ]),
            attrs(&[
                ("for", Some("x-menu")),
                ("load", None),
                ("load", Some("hover")),
            ]),
        ] {
            assert!(client::loading(&bad).is_err(), "{bad:?}");
        }
        // The same element named by two files
        let root = std::env::temp_dir().join(format!("hermet-hover-bad-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let put = |rel: &str, text: &str| {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        put("Cargo.toml", "[package]\nname = \"x\"\n");
        put(
            "src/pages/A.html",
            "<!doctype html><html><head>{hermet:head}</head><body><x-menu></x-menu></body></html>",
        );
        put(
            "src/components/menu.html",
            "<script type=\"module\" for=\"x-menu\" load=\"hover\">a();</script>",
        );
        put(
            "src/components/other.html",
            "<script type=\"module\" for=\"x-menu\" load=\"visible\">b();</script>",
        );
        let found: Vec<_> = diagnose(&root)
            .into_iter()
            .map(|d| (d.code, d.file))
            .collect();
        // With the bundle, load itself is refused, in both files
        if cfg!(feature = "experimental-island-bundle") {
            assert!(
                !found.is_empty() && found.iter().all(|(code, _)| *code == "html.client_load"),
                "{found:?}"
            );
        } else {
            assert_eq!(
                found,
                [("html.client_load", "src/components/other.html".to_string())]
            );
        }
        let _ = fs::remove_dir_all(&root);
    }

    /// What src/modules/ refuses: a file that is not a .js file directly in it, a name that cannot be imported, the name
    /// of a Client Island's file, and a static import (in a module, and in a Client Island's <script>)
    #[test]
    fn modules_and_static_imports_are_checked() {
        let root = std::env::temp_dir().join(format!("hermet-modules-bad-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let put = |rel: &str, text: &str| {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        let found = || {
            diagnose(&root)
                .into_iter()
                .map(|d| (d.code, d.file, d.line))
                .collect::<Vec<_>>()
        };
        put("Cargo.toml", "[package]\nname = \"x\"\n");
        put(
            "src/pages/A.html",
            "<!doctype html><html><head>{hermet:head}</head><body><x-part></x-part></body></html>",
        );
        put(
            "src/components/part.html",
            "<script type=\"module\">await import(\"chart\");</script>",
        );
        put("src/modules/chart.js", "export default 1;\n");
        assert_eq!(found(), []);
        // Hidden entries are left alone: a file, a folder, and one whose name ends in .js (it is not a module either)
        for rel in [
            "src/modules/.DS_Store",
            "src/modules/.gitkeep",
            "src/modules/.cache/a.js",
            "src/modules/.hidden.js",
        ] {
            put(rel, "x");
        }
        assert_eq!(found(), []);
        assert_eq!(
            collect_modules(&root)
                .unwrap()
                .iter()
                .map(|m| m.name.as_str())
                .collect::<Vec<_>>(),
            ["chart"]
        );
        for (rel, text) in [
            ("src/modules/chart.mjs", "export default 1;"),
            ("src/modules/README.md", "x"),
            ("src/modules/vendor/a.js", "export default 1;"),
            ("src/modules/Chart.js", "export default 1;"),
            ("src/modules/a.b.js", "export default 1;"),
        ] {
            put(rel, text);
            let top = rel.split('/').take(3).collect::<Vec<_>>().join("/");
            assert_eq!(found(), [("module.invalid", top.clone(), None)], "{rel}");
            let _ = fs::remove_file(root.join(rel));
            let _ = fs::remove_dir_all(root.join("src/modules/vendor"));
        }
        // A symbolic link is not followed: not a link to a file (inside the folder or outside the site), and not the folder itself
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            put(
                "outside.js",
                "export default \"not a file of the site's modules\";\n",
            );
            symlink(root.join("outside.js"), root.join("src/modules/secret.js")).unwrap();
            assert_eq!(
                found(),
                [("module.invalid", "src/modules/secret.js".to_string(), None)]
            );
            assert!(
                diagnose(&root)[0]
                    .message
                    .starts_with("symbolic links are not allowed"),
                "{}",
                diagnose(&root)[0].message
            );
            fs::remove_file(root.join("src/modules/secret.js")).unwrap();
            symlink("chart.js", root.join("src/modules/again.js")).unwrap();
            assert_eq!(
                found(),
                [("module.invalid", "src/modules/again.js".to_string(), None)]
            );
            fs::remove_file(root.join("src/modules/again.js")).unwrap();
            fs::rename(root.join("src/modules"), root.join("elsewhere")).unwrap();
            symlink(root.join("elsewhere"), root.join("src/modules")).unwrap();
            assert_eq!(
                found(),
                [("module.invalid", "src/modules".to_string(), None)]
            );
            assert!(
                diagnose(&root)[0]
                    .message
                    .starts_with("src/modules/ is a symbolic link"),
                "{}",
                diagnose(&root)[0].message
            );
            fs::remove_file(root.join("src/modules")).unwrap();
            fs::rename(root.join("elsewhere"), root.join("src/modules")).unwrap();
            fs::remove_file(root.join("outside.js")).unwrap();
            assert_eq!(found(), []);
        }
        // The name a Client Island's JS is served under
        put("src/modules/part.js", "export default 1;\n");
        assert_eq!(
            found(),
            [("module.name_taken", "src/modules/part.js".to_string(), None)]
        );
        fs::remove_file(root.join("src/modules/part.js")).unwrap();
        // A static import in a module, with its line; a dynamic import of another module is how it is written
        put(
            "src/modules/table.js",
            "// a table\nimport chart from \"chart\";\nexport default chart;\n",
        );
        assert_eq!(
            found(),
            [(
                "module.static_import",
                "src/modules/table.js".to_string(),
                Some(2)
            )]
        );
        put(
            "src/modules/table.js",
            "export default async () => (await import(\"chart\")).default;\n",
        );
        assert_eq!(found(), []);
        // A static import in a Client Island's <script>
        put(
            "src/components/part.html",
            "<script type=\"module\">\nimport chart from \"chart\";\nchart();</script>",
        );
        let problems = diagnose(&root);
        assert_eq!(
            problems.iter().map(|d| d.code).collect::<Vec<_>>(),
            ["html.client_import"]
        );
        assert!(
            problems[0]
                .message
                .starts_with("line 2 of the <script>: import is a static import")
                && problems[0].message.contains("await import("),
            "{}",
            problems[0].message
        );
        // Code that only looks like one is not stopped: a regular expression, a string, a property
        put("src/components/part.html", "<script type=\"module\">\nif (ready) /import chart/.test(label);\nconst result = await /import \"x\"/.test(label);\nconst s = 'import x from \"x\"'; o.import\n(\"x\");</script>");
        put("src/modules/table.js", "export const looksLike = (s) => /^import .* from \"/.test(s) || s === `import \"x\"`;\n");
        assert_eq!(found(), []);
        // A regular expression that starts a statement after a line break ended `break` (from the review of PR #64)
        put("src/components/part.html", "<script type=\"module\">\nwhile (ready) {\n  break\n  /;import \"chart\"/.test(label);\n}</script>");
        assert_eq!(found(), []);
        // A natively rendered static generation package is checked the same way, and carries its modules
        put("src/components/part.html", "<p>x</p>");
        let (GeneratedParts { code, .. }, _) =
            try_generate_parts(&root, Site::Static, ConfigSource::Unavailable).unwrap();
        assert!(
            code.contains("files: &[(\"/assets/") && code.contains("/assets/table."),
            "{code}"
        );
        put("src/modules/bad.js", "import \"table\";\n");
        let codes: Vec<_> = try_generate_parts(&root, Site::Static, ConfigSource::Unavailable)
            .err()
            .unwrap_or_default()
            .into_iter()
            .map(|d| d.code)
            .collect();
        assert_eq!(codes, ["module.static_import"]);
        fs::remove_file(root.join("src/modules/bad.js")).unwrap();
        // A site without modules: the check of Client Island <script>s is not run. A static import there loads nothing in
        // any browser, as before modules existed (with the bundle, the parser refuses import declarations, as it did)
        fs::remove_dir_all(root.join("src/modules")).unwrap();
        put(
            "src/components/part.html",
            "<script type=\"module\">\nimport chart from \"/static/chart.js\";\nchart();</script>",
        );
        let codes: Vec<_> = diagnose(&root).into_iter().map(|d| d.code).collect();
        if cfg!(feature = "experimental-island-bundle") {
            assert_eq!(codes, ["html.client_bundle"]);
        } else {
            assert_eq!(codes, [] as [&str; 0]);
        }
        // An empty src/modules/ is a site without modules
        fs::create_dir_all(root.join("src/modules")).unwrap();
        assert!(!diagnose(&root)
            .iter()
            .any(|d| d.code == "html.client_import"));
        let _ = fs::remove_dir_all(&root);
    }

    fn generate_site(name: &str, files: &[(&str, &str)]) -> String {
        let root = std::env::temp_dir().join(format!("hermet-build-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src/pages")).unwrap();
        // Client Island JS is served from Static Assets, so [assets] is required
        for (path, body) in files {
            let p = root.join("src").join(path);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, body).unwrap();
        }
        let code = generate(&root);
        let _ = fs::remove_dir_all(&root);
        code
    }

    #[test]
    fn collects_site_css() {
        let root = std::env::temp_dir().join(format!("hermet-css-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (path, body) in [
            ("src/global.css", "body{margin:0}"),
            ("src/components/Layout.html", "<style>.frame{max-width:40em}</style><div class=\"frame\">{hermet:head}</div>"),
            ("src/components/Counter.html", "<x-c><template shadowrootmode=\"open\"><style>:host{display:block}</style></template></x-c><script>customElements.define(\"x-c\", class extends HTMLElement {});</script>"),
            ("src/pages/List.html", "<style>.grid{display:grid}</style><ul class=\"grid\"></ul>"),
        ] {
            let p = root.join(path);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, body).unwrap();
        }
        let site = collect_site_css(&root).unwrap();
        let css = site.css.unwrap();
        assert!(css.contains("@layer global {\nbody{margin:0}"), "{css}");
        assert!(
            css.contains(&format!(
                ".{}{{max-width:40em}}",
                hermet_syntax::local_class_name("components/Layout.html", "frame")
            )),
            "{css}"
        );
        assert!(
            css.contains(&format!(
                ".{}{{display:grid}}",
                hermet_syntax::local_class_name("pages/List.html", "grid")
            )),
            "{css}"
        );
        assert_eq!(site.inline_styles, vec![":host{display:block}".to_string()]);
        // Unreadable CSS stops, with the file and line
        fs::write(
            root.join("src/pages/List.html"),
            "<style>\nul{a:b}</style><ul></ul>",
        )
        .unwrap();
        let e = collect_site_css(&root).unwrap_err();
        assert!(e.starts_with("pages/List.html:2:"), "{e}");
        // With neither a Light DOM <style> nor global.css, the CSS is None. The contents of Declarative Shadow DOM <style> are still returned
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src/pages")).unwrap();
        fs::write(
            root.join("src/pages/A.html"),
            "<x-c><template shadowrootmode=\"open\"><style>b{c:d}</style></template></x-c>",
        )
        .unwrap();
        let site = collect_site_css(&root).unwrap();
        assert!(site.css.is_none());
        assert_eq!(site.inline_styles, vec!["b{c:d}".to_string()]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn site_css_is_one_inline_style() {
        // In inline mode (D39), the site's CSS goes into a single <style> block in {hermet:head}.
        // style-src lists its hash and the Shadow DOM <style> hash ('self' is not used). It is not among the served assets.
        let code = generate_site(
            "inline-css",
            &[
                ("global.css", "body{margin:0}"),
                ("pages/List.html", "<!doctype html><html><head>{hermet:head}</head><body><style>.grid{display:grid}</style><ul class=\"grid\"></ul><x-c><template shadowrootmode=\"open\"><style>:host{display:block}</style></template></x-c></body></html>"),
            ],
        );
        let css_hash = |c: &str| format!("'sha256-{}'", base64(&sha256(c.as_bytes())));
        let head = code
            .split("head: \"")
            .nth(1)
            .unwrap()
            .split("\", csp:")
            .next()
            .unwrap();
        assert_eq!(head.matches("<style>").count(), 1, "{head}");
        assert!(
            head.contains("@layer global, layout, components, pages;"),
            "{head}"
        );
        assert!(!head.contains("<link"), "{head}");
        assert!(!code.contains("text/css"), "CSS is not served: {code}");
        let style_src = code
            .split("style-src ")
            .nth(1)
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        assert!(!style_src.contains("'self'"), "{style_src}");
        assert_eq!(
            style_src.split(' ').count(),
            2,
            "the site's CSS and the <style> inside Shadow DOM: {style_src}"
        );
        assert!(
            code.contains(&css_hash(":host{display:block}")),
            "the hash of the <style> inside Shadow DOM is kept too: {code}"
        );
        let css = head
            .split("<style>")
            .nth(1)
            .unwrap()
            .split("</style>")
            .next()
            .unwrap()
            .replace("\\n", "\n")
            .replace("\\\"", "\"");
        assert!(
            code.contains(&css_hash(&css)),
            "hash of the emitted CSS: {code}"
        );
        assert!(
            code.contains("page_styles: &[]"),
            "inline mode does not split into page_styles: {code}"
        );
    }

    #[test]
    fn crlf_is_normalized_before_hashing() {
        // The HTML parser converts CRLF and lone CR inside <style> to LF before comparing with the CSP hash.
        // The build also uses the same LF-normalized string for both the output and the hash (2026-11-18, fixed after review feedback)
        let code = generate_site(
            "crlf",
            &[
                ("global.css", "body{margin:0}\r\na{color:red}\r\n"),
                ("pages/A.html", "<!doctype html><html><head>{hermet:head}</head><body><style>\r\n.x{a:b}\r\n</style><p class=\"x\"></p><x-c><template shadowrootmode=\"open\"><style>\r\n:host{display:block}\r</style></template></x-c></body></html>"),
            ],
        );
        let head = code
            .split("head: \"")
            .nth(1)
            .unwrap()
            .split("\", csp:")
            .next()
            .unwrap();
        assert!(
            !head.contains("\\r"),
            "no CR remains in the emitted CSS: {head}"
        );
        let css = head
            .split("<style>")
            .nth(1)
            .unwrap()
            .split("</style>")
            .next()
            .unwrap()
            .replace("\\n", "\n")
            .replace("\\\"", "\"");
        let hash = |c: &str| format!("'sha256-{}'", base64(&sha256(c.as_bytes())));
        assert!(
            code.contains(&hash(&css)),
            "hash of the emitted CSS (LF): {code}"
        );
        // <style> kept inside Shadow DOM is emitted as written in the HTML, but the browser normalizes to LF before comparing, so the hash of the LF-normalized contents is listed
        assert!(
            code.contains(&hash("\n:host{display:block}\n")),
            "hash of the <style> inside Shadow DOM (LF-normalized): {code}"
        );
    }

    #[test]
    fn unreadable_global_css_stops_the_build() {
        let root = std::env::temp_dir().join(format!("hermet-badglobal-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src/pages")).unwrap();
        fs::write(root.join("src/pages/A.html"), "<p>x</p>").unwrap();
        // global.css that is not UTF-8 (Hiragana "a" in Shift_JIS)
        fs::write(root.join("src/global.css"), [0x82u8, 0xa0, b'{', b'}']).unwrap();
        let e = collect_site_css(&root).unwrap_err();
        assert!(e.contains("global.css"), "{e}");
        // If it is just missing, it can be omitted
        fs::remove_file(root.join("src/global.css")).unwrap();
        assert!(collect_site_css(&root).unwrap().css.is_none());
        let _ = fs::remove_dir_all(&root);
    }

    /// Places files by path from the site root and runs generate (Cargo.toml and static/ can be placed too).
    fn generate_root(name: &str, files: &[(&str, &[u8])]) -> String {
        let root =
            std::env::temp_dir().join(format!("hermet-build-root-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src/pages")).unwrap();
        // A site with files in static/ needs [assets]
        for (path, body) in files {
            let p = root.join(path);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, body).unwrap();
        }
        let code = generate(&root);
        let _ = fs::remove_dir_all(&root);
        code
    }

    #[test]
    fn deferred_font_css_head_and_csp() {
        // 2026-11-20, added in review: the deferred branches in generate (a site with JS and a site without)
        let font: &[(&str, &[u8])] = &[
            ("Cargo.toml", b"[package]\nname = \"x\"\n[package.metadata.hermet]\nfont_css = \"deferred\"\n"),
            ("static/fonts/a.woff2", b"wOF2"),
            ("src/global.css", b"@font-face { font-family: \"S\"; font-display: swap; src: url(\"fonts/a.woff2\") format(\"woff2\"); }\nbody{margin:0}"),
        ];
        // A site with JS (an Island placeholder): preload, the script, noscript. The script's hash in script-src
        let mut with_js = font.to_vec();
        with_js.push(("src/pages/A.html", b"<!doctype html><html><head>{hermet:head}</head><body><div data-island=\"x\"></div></body></html>"));
        let code = generate_root("deferred-js", &with_js);
        let url = code
            .split("/static/fonts.")
            .nth(1)
            .and_then(|r| r.split(".css").next())
            .map(|h| format!("/static/fonts.{h}.css"))
            .expect("URL of the font CSS");
        let loader = font_css_loader(&url);
        assert!(
            code.contains(&format!(
                "<link rel=\\\"preload\\\" as=\\\"style\\\" href=\\\"{url}\\\">"
            )),
            "{code}"
        );
        assert!(
            code.contains("<noscript><link rel=\\\"stylesheet\\\""),
            "{code}"
        );
        assert!(
            code.contains(&format!("'sha256-{}'", base64(&sha256(loader.as_bytes())))),
            "{code}"
        );
        assert!(code.contains("style-src 'self'"), "{code}");
        // A site whose only JS is loaded later (one Client Island with load, nothing loaded with the page): the head has the import map
        // and the loader, so the font CSS is deferred the same way. (With experimental-island-bundle there is no load: the bundle is one file)
        if cfg!(not(feature = "experimental-island-bundle")) {
            let mut later_only = font.to_vec();
            later_only.push(("src/pages/C.html", b"<!doctype html><html><head>{hermet:head}</head><body><x-menu></x-menu></body></html>"));
            later_only.push(("src/components/menu.html", b"<button>Menu</button>\n<script type=\"module\" for=\"x-menu\" load=\"hover\">customElements.define(\"x-menu\", class extends HTMLElement {});</script>"));
            let code = generate_root("deferred-later", &later_only);
            assert!(code.contains("<script type=\\\"importmap\\\">"), "{code}");
            assert!(
                code.contains("<link rel=\\\"preload\\\" as=\\\"style\\\" href=\\\"/static/fonts.")
                    && code.contains("<noscript><link rel=\\\"stylesheet\\\""),
                "{code}"
            );
        }
        // The same for a site whose only JS is a module in src/modules/ (the head has its import map)
        let mut module_only = font.to_vec();
        module_only.push((
            "src/pages/B.html",
            b"<!doctype html><html><head>{hermet:head}</head><body><p>{x}</p></body></html>",
        ));
        module_only.push(("src/modules/chart.js", b"export default 1;\n"));
        let code = generate_root("deferred-module", &module_only);
        assert!(
            code.contains("<script type=\\\"importmap\\\">")
                && code.contains("<link rel=\\\"preload\\\" as=\\\"style\\\""),
            "{code}"
        );
        // A site without JS: no script added, a plain <link>. script-src stays 'none'
        let mut no_js = font.to_vec();
        no_js.push((
            "src/pages/B.html",
            b"<!doctype html><html><head>{hermet:head}</head><body><p>{x}</p></body></html>",
        ));
        let code = generate_root("deferred-nojs", &no_js);
        assert!(
            code.contains("<link rel=\\\"stylesheet\\\" href=\\\"/static/fonts."),
            "{code}"
        );
        assert!(
            !code.contains("preload") && !code.contains("noscript"),
            "{code}"
        );
        assert!(code.contains("script-src 'none'"), "{code}");
    }

    #[test]
    #[should_panic(expected = "font_css in Cargo.toml must be")]
    fn unknown_font_css_is_refused_without_global_css() {
        // Even on a site without global.css, a misspelling stops the build
        generate_root("fontmode-noglobal", &[
            ("Cargo.toml", b"[package]\nname = \"x\"\n[package.metadata.hermet]\nfont_css = \"deffered\"\n"),
            ("src/pages/A.html", b"<!doctype html><html><head><title>a</title></head><body><p>{x}</p></body></html>"),
        ]);
    }

    #[test]
    fn unknown_font_css_is_refused() {
        let root = std::env::temp_dir().join(format!("hermet-fontmode-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        for (v, want) in [
            ("inline", Some(FontCss::Inline)),
            ("external", Some(FontCss::External)),
            ("deferred", Some(FontCss::Deferred)),
            ("deffered", None),
            ("External", None),
        ] {
            fs::write(
                root.join("Cargo.toml"),
                format!("[package]\nname = \"x\"\n[package.metadata.hermet]\nfont_css = \"{v}\"\n"),
            )
            .unwrap();
            match (font_css_mode(&root), want) {
                (Ok(m), Some(w)) => assert_eq!(m, w, "{v}"),
                (Err(e), None) => assert!(e.contains("font_css") && e.contains(v), "{e}"),
                (got, _) => panic!("{v}: {got:?}"),
            }
        }
        // Single quotes (TOML literal strings) give the same value
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"x\"\n[package.metadata.hermet]\nfont_css = 'deferred'\nmedia = ['self', \"blob\"]\n").unwrap();
        assert_eq!(font_css_mode(&root), Ok(FontCss::Deferred));
        assert_eq!(media_sources(&root), Ok(vec!["'self'", "blob:"]));
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        assert_eq!(
            font_css_mode(&root),
            Ok(FontCss::Inline),
            "inline if not set"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn hermet_patch_only_with_placeholders() {
        // A site with neither placeholders nor Client Islands: head() is empty, no JS is served, and the CSP script-src is 'none'
        let plain = generate_site(
            "plain",
            &[(
                "pages/About.html",
                "<!doctype html><html><head><title>a</title></head><body><p>{x}</p></body></html>",
            )],
        );
        assert!(plain.contains("head: \"\""), "{plain}");
        assert!(plain.contains("script-src 'none'"), "{plain}");
        // With a placeholder, hermet-patch is written directly in <head>
        let islands = generate_site("islands", &[("pages/Cart.html", "<!doctype html><html><head>{hermet:head}</head><body><div data-island=\"cart\"></div></body></html>")]);
        assert!(islands.contains("hermet-patch"), "{islands}");
        assert!(!islands.contains("script-src 'none'"), "{islands}");
        // A site with only Client Islands: only the module JS, no hermet-patch
        let client = generate_site(
            "client",
            &[
                ("pages/Login.html", "<!doctype html><html><head>{hermet:head}</head><body><x-next></x-next></body></html>"),
                ("components/Next.html", "<script>customElements.define(\"x-next\", class extends HTMLElement {});</script>"),
            ],
        );
        assert!(!client.contains("hermet-patch"), "{client}");
        assert!(client.contains("type=\\\"module\\\""), "{client}");
    }

    /// A site under a base path ([`hermet_syntax::base_path`]): every URL in the head has it once, the files are the same ones, the HTML cache
    /// gets another key, and `hermet.siteUrl` gives the paths of the site. Without one, nothing has it.
    #[test]
    fn a_base_path_is_in_the_urls_and_not_in_the_files() {
        let root = std::env::temp_dir().join(format!("hermet-base-path-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let put = |rel: &str, text: &str| {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        put(
            "Cargo.toml",
            "[package]\nname = \"x\"\n\n[package.metadata.hermet]\nfont_css = \"external\"\n",
        );
        put("src/pages/A.html", "<!doctype html><html><head>{hermet:head}</head><body><x-a></x-a><a href=\"/about\">a</a></body></html>");
        put(
            "src/global.css",
            "@font-face { font-family: x; src: url(\"x.woff2\"); }\nbody { margin: 0 }\n",
        );
        put("static/x.woff2", "font");
        put(
            "src/modules/chart.js",
            "export default () => fetch(hermet.siteUrl(\"/api/chart\"));\n",
        );
        put("src/components/a.html", "<script>\n// fetch(\"/no\")\ncustomElements.define(\"x-a\", class extends HTMLElement {\n  async connectedCallback() { (await import(\"chart\")).default(); fetch(\"/api/a\"); }\n});\n</script>");
        let make = |base: &str| {
            let config = match base {
                "" => test_config(),
                base => test_config()
                    .replacen(
                        "\"assets\":{",
                        &format!("\"assets\":{{\"base_path\":\"{base}\""),
                        1,
                    )
                    .replacen(
                        "{\"mode\"",
                        &format!("{{\"base_path\":\"{base}\",\"mode\""),
                        1,
                    ),
            };
            let (parts, me) =
                try_generate_parts(&root, Site::Worker, ConfigSource::Resolved(&config))
                    .unwrap_or_else(|problems| panic!("{}", problems_text(&problems)));
            (parts, me.unwrap())
        };
        let (plain, _) = make("");
        let (parts, me) = make("/blog");
        assert_eq!(me.base_path, "/blog");
        // The same files at the same places, and only the module that calls hermet.siteUrl has another content for the path
        assert!(parts
            .island_js
            .iter()
            .all(|(path, _)| path.starts_with("/assets/")));
        let of = |parts: &GeneratedParts, name: &str| {
            parts
                .island_js
                .iter()
                .find(|(path, _)| path.contains(name))
                .cloned()
                .unwrap()
        };
        let (chart, at_root) = (of(&parts, "/chart."), of(&plain, "/chart."));
        assert_ne!(chart.0, at_root.0);
        assert!(
            chart.1.contains("\"/blog\"") && !at_root.1.contains("blog"),
            "{}",
            chart.1
        );
        // Every URL of a file in the head has the base path once
        let head = |code: &str| code.split("csp: \"").next().unwrap().to_string();
        let (with, without) = (head(&parts.code), head(&plain.code));
        assert!(with.contains(&format!("/blog{}", chart.0)), "{with}");
        for folder in ["/assets/", "/static/"] {
            let all = with.matches(folder).count();
            assert!(
                all > 0 && all == without.matches(folder).count(),
                "{folder} {with}"
            );
            assert_eq!(
                with.matches(&format!("/blog{folder}")).count(),
                all,
                "{folder} {with}"
            );
        }
        assert!(!with.contains("/blog/blog") && !plain.code.contains("/blog"));
        assert!(
            plain.code.contains("base_path: \"\"") && parts.code.contains("base_path: \"/blog\"")
        );
        let key = |code: &str| code.split("html_key: ").nth(1).unwrap()[..40].to_string();
        assert_ne!(key(&plain.code), key(&parts.code));
        // Two base paths are two keys, and the same one gives the same build
        assert_ne!(key(&make("/products/blog").0.code), key(&parts.code));
        assert_eq!(make("/blog").0.code, parts.code);
        // A request with the path written out is said, at its line, and the one in a comment is not
        let said: Vec<(String, Option<usize>)> = diagnose_raw_fetches(&root, "/blog")
            .into_iter()
            .inspect(|d| assert_eq!((d.severity, d.code), (Severity::Warning, "base_path.fetch")))
            .map(|d| (d.file.clone(), d.line))
            .collect();
        assert_eq!(said, [("src/components/a.html".to_string(), Some(4))]);
        // A name of its own that hides hermet stops the build
        put(
            "src/modules/chart.js",
            "const hermet = {};\nexport default () => hermet.siteUrl(\"/x\");\n",
        );
        let config = test_config();
        let problems = try_generate_parts(&root, Site::Worker, ConfigSource::Resolved(&config))
            .err()
            .unwrap();
        assert_eq!(
            problems.iter().map(|d| d.code).collect::<Vec<_>>(),
            ["module.site_url"]
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// Client Island JS is not put into the Gate's assets; it is returned as output to be written to Static Assets (the default since 2026-11-21).
    /// The URL and integrity match the <script> in head. The resolved configuration then serves .hermet/public
    #[test]
    fn island_js_goes_to_static_assets() {
        let files = [
            (
                "pages/Login.html",
                "<!doctype html><html><head>{hermet:head}</head><body><x-a></x-a></body></html>",
            ),
            (
                "components/A.html",
                "<script>customElements.define(\"x-a\", class extends HTMLElement {});</script>",
            ),
        ];
        let root = std::env::temp_dir().join(format!("hermet-static-js-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (path, body) in files {
            let p = root.join("src").join(path);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, body).unwrap();
        }
        let (code, js) = generate_parts(&root);
        assert!(!code.contains("assets: &"), "{code}");
        assert_eq!(js.len(), 1);
        let (path, body) = &js[0];
        assert!(
            path.starts_with("/assets/") && path.ends_with(".js"),
            "{path}"
        );
        assert!(code.contains(&format!("src=\\\"{path}\\\"")), "{code}");
        let integrity = super::base64(&super::sha256(body.as_bytes()));
        assert!(
            code.contains(&format!("integrity=\\\"sha256-{integrity}\\\"")),
            "{code}"
        );
        let config = test_config();
        let (_, resolved) =
            try_generate_parts(&root, Site::Worker, ConfigSource::Resolved(&config)).unwrap();
        assert_eq!(
            resolved
                .unwrap()
                .table
                .get("assets")
                .and_then(|a| a.get("directory"))
                .and_then(|d| d.as_str()),
            Some(super::PUBLIC_DIR)
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// Experiment (experimental-island-bundle): even with two Client Islands, one JS file is served, with one <script> in <head> and one CSP hash
    #[cfg(feature = "experimental-island-bundle")]
    #[test]
    fn islands_are_bundled_into_one_module() {
        let code = generate_site(
            "bundle",
            &[
                ("pages/Login.html", "<!doctype html><html><head>{hermet:head}</head><body><x-a></x-a><x-b></x-b></body></html>"),
                ("components/A.html", "<script>const n = 1; customElements.define(\"x-a\", class extends HTMLElement {});</script>"),
                ("components/B.html", "<script>const n = 2; customElements.define(\"x-b\", class extends HTMLElement {});</script>"),
            ],
        );
        assert_eq!(
            code.matches("<script type=\\\"module\\\"").count(),
            1,
            "{code}"
        );
        // The JS is not in the Gate's assets (it stays in the <script> in head)
        assert!(!code.contains("assets: &"), "{code}");
        assert!(code.contains("/assets/islands."), "{code}");

        assert_eq!(
            code.matches("'sha256-").count() - code.matches("style-src 'sha256-").count(),
            1,
            "{code}"
        );
    }

    /// A Worker `build()` parses Cargo.toml once, reads static/ and public/ once, hashes each static file once,
    /// parses each HTML template once, and collects site CSS once while producing identical outputs.
    #[test]
    fn build_reuses_manifest_assets_and_css_in_a_single_pass() {
        let root = std::env::temp_dir().join(format!("hermet-single-pass-{}", std::process::id()));
        let out = root.join("out");
        let _ = fs::remove_dir_all(&root);
        let put = |rel: &str, bytes: &[u8]| {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, bytes).unwrap();
        };

        put(
            "Cargo.toml",
            b"[package]\nname = \"single-pass\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[package.metadata.hermet]\nfont_css = \"external\"\nmedia = [\"self\", \"blob\"]\nmanifest = [\"self\"]\nimages = [\"self\"]\nform_redirects = [\"https://pay.example.com\"]\n",
        );
        put("src/lib.rs", b"");
        put("static/fonts/body.woff2", b"wOF2-body-font-bytes");
        put("static/img/hero.png", b"\x89PNG\r\n\x1a\nhero-image");
        put(
            "static/img/icon.svg",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>",
        );
        put("public/favicon.ico", b"ico-bytes");
        put("public/robots.txt", b"User-agent: *\nAllow: /\n");
        put(
            "src/global.css",
            b"@font-face { font-family: \"Body\"; src: url(\"fonts/body.woff2\") format(\"woff2\"); font-display: swap; }\nbody { margin: 0; background: url(\"img/hero.png\"); }\n",
        );
        put(
            "src/pages/home.html",
            b"<!doctype html><html><head>{hermet:head}</head><body><style>.banner { background: url(\"img/hero.png\"); }</style><div class=\"banner\">hi</div></body></html>",
        );
        put(
            "src/components/card.html",
            b"<style>.card { padding: 8px; }</style><x-card><template shadowrootmode=\"open\"><style>:host { display: block; }</style></template><div class=\"card\">ok</div></x-card>",
        );
        put(
            "src/components/counter.html",
            b"<style>.cnt { color: blue; }</style><x-counter class=\"cnt\"></x-counter><script>customElements.define(\"x-counter\", class extends HTMLElement {});</script>",
        );
        #[cfg(not(feature = "experimental-island-bundle"))]
        put(
            "src/components/hover_box.html",
            b"<style>.hbox { border: 1px solid black; }</style><x-hbox class=\"hbox\"></x-hbox><script type=\"module\" for=\"x-hbox\" load=\"hover\">customElements.define(\"x-hbox\", class extends HTMLElement {});</script>",
        );
        fs::create_dir_all(&out).unwrap();

        let expected_templates = if cfg!(feature = "experimental-island-bundle") {
            3
        } else {
            4
        };
        let config = test_config();

        build_counters::reset();
        let resolved = build(&root, &out, ConfigSource::Resolved(&config), Some("wasm32"))
            .unwrap()
            .expect("resolved env");
        let counts = build_counters::snapshot();
        assert_eq!(
            counts,
            build_counters::Counts {
                manifest_parses: 1,
                static_read_passes: 1,
                public_read_passes: 1,
                static_sha256_hashes: 3,
                html_parses: expected_templates,
                css_collect_passes: 1,
                scope_file_calls: expected_templates,
                global_css_reads: 1,
            },
            "expected a single pass per resource during Worker build"
        );

        let gen = fs::read_to_string(out.join("hermet_gen.rs")).unwrap();
        let bindings = fs::read_to_string(out.join(BINDINGS_RS)).unwrap();
        assert_eq!(bindings, bindings_code(&resolved));

        // Verify static URLs match hermet_syntax::static_url and files are written to .hermet/public/
        let statics = collect_static(&root).unwrap();
        assert_eq!(statics.len(), 3);
        for f in &statics {
            assert_eq!(f.url, hermet_syntax::static_url(&f.rel, &f.bytes));
            let written =
                fs::read(root.join(PUBLIC_DIR).join(f.url.trim_start_matches('/'))).unwrap();
            assert_eq!(written, f.bytes);
        }
        // Verify public/ files and PUBLIC_BUILT_WITH
        assert_eq!(
            fs::read_to_string(root.join(PUBLIC_BUILT_WITH)).unwrap(),
            "static,public"
        );
        assert_eq!(
            fs::read(root.join(PUBLIC_DIR).join("favicon.ico")).unwrap(),
            b"ico-bytes"
        );
        assert_eq!(
            fs::read(root.join(PUBLIC_DIR).join("robots.txt")).unwrap(),
            b"User-agent: *\nAllow: /\n"
        );

        // Verify separated font CSS matches collect_site_css and is written under its hashed URL
        let site_css = collect_site_css(&root).unwrap();
        let font_css = site_css.font_css.expect("external font CSS");
        let font_url = font_css_url(&font_css);
        assert_eq!(
            fs::read_to_string(root.join(PUBLIC_DIR).join(font_url.trim_start_matches('/')))
                .unwrap(),
            font_css
        );
        assert!(
            gen.contains(&format!(
                "<link rel=\\\"stylesheet\\\" href=\\\"{font_url}\\\">"
            )),
            "{gen}"
        );

        // Verify CSP, scoped CSS (including load="hover" component), _headers, and html_key
        assert!(gen.contains("style-src 'self'"), "{gen}");
        assert!(gen.contains("img-src 'self'"), "{gen}");
        assert!(gen.contains("font-src 'self'"), "{gen}");
        assert!(gen.contains("media-src 'self' blob:"), "{gen}");
        assert!(gen.contains("manifest-src 'self'"), "{gen}");
        assert!(
            gen.contains("form-action 'self' https://pay.example.com"),
            "{gen}"
        );
        #[cfg(not(feature = "experimental-island-bundle"))]
        assert!(
            gen.contains(&hermet_syntax::local_class_name(
                "components/hover_box.html",
                "hbox"
            )),
            "CSS of load=\"hover\" component must be preserved: {gen}"
        );

        let headers = fs::read_to_string(root.join(PUBLIC_DIR).join("_headers")).unwrap();
        assert!(
            headers.contains("/static/*")
                && headers.contains("/assets/*")
                && headers.contains("/robots.txt"),
            "{headers}"
        );
        let html_key_val = gen
            .split("html_key: \"")
            .nth(1)
            .and_then(|s| s.split('"').next())
            .expect("html_key in hermet_gen.rs");
        assert_eq!(html_key_val.len(), 32, "{html_key_val}");

        let _ = fs::remove_dir_all(&root);
    }

    /// Edge cases for single-pass reuse: invalid Cargo.toml preserves all site.* diagnostic codes; invalid static/ skips
    /// re-reading static/ while still reporting independent CSS syntax errors; empty static/ with external font CSS fails;
    /// native builds validate without writing .hermet/public/.
    #[test]
    fn build_edge_cases_for_manifest_static_font_css_and_native() {
        let root =
            std::env::temp_dir().join(format!("hermet-single-pass-edges-{}", std::process::id()));
        let out = root.join("out");
        let _ = fs::remove_dir_all(&root);
        let put = |rel: &str, bytes: &[u8]| {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, bytes).unwrap();
        };

        // 1. Invalid Cargo.toml: parsed once, preserving every site.* diagnostic code including site.prerender
        put("Cargo.toml", b"[package\nname = ");
        put("src/pages/home.html", b"<p>ok</p>");
        let prerender_cfg = {
            fn cfg(
                _: &hermet_config::Ctx,
            ) -> Result<hermet_config::Config, hermet_config::ConfigError> {
                Ok(hermet_config::Config::new()
                    .build(hermet_config::Build::prerender())
                    .worker(hermet_config::Worker::new("x").compatibility_date("2026-11-13")))
            }
            hermet_config::evaluate(
                &hermet_config::Ctx::with_env("default", []),
                &hermet_config::Site::new(cfg),
            )
            .unwrap()
            .to_json()
        };
        build_counters::reset();
        let problems =
            try_generate_parts(&root, Site::Worker, ConfigSource::Resolved(&prerender_cfg))
                .err()
                .unwrap_or_default();
        assert_eq!(build_counters::snapshot().manifest_parses, 1);
        let codes: BTreeSet<&str> = problems.iter().map(|d| d.code).collect();
        for expected in [
            "site.font_css",
            "site.css",
            "site.prerender",
            "site.media",
            "site.manifest",
            "site.images",
            "site.form_redirects",
        ] {
            assert!(codes.contains(expected), "missing {expected} in {codes:?}");
        }

        // 2. Invalid static/ + independent CSS syntax error: static/ is read once and both diagnostics are reported
        let _ = fs::remove_dir_all(&root);
        put("Cargo.toml", b"[package]\nname = \"x\"\n");
        put("static/not-allowed.html", b"<p>bad</p>");
        put("src/global.css", b"body { color: red; }\n");
        put(
            "src/pages/home.html",
            b"<style>div { color: red; }</style><div>ok</div>",
        );
        build_counters::reset();
        let problems = try_generate_parts(&root, Site::Worker, ConfigSource::Unavailable)
            .err()
            .unwrap_or_default();
        assert_eq!(build_counters::snapshot().static_read_passes, 1);
        let codes: BTreeSet<&str> = problems.iter().map(|d| d.code).collect();
        assert!(
            codes.contains("static.invalid") && codes.contains("css.invalid"),
            "{codes:?}"
        );

        // 3. Separate font CSS with empty static/: build returns the expected error
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&out).unwrap();
        put(
            "Cargo.toml",
            b"[package]\nname = \"x\"\n[package.metadata.hermet]\nfont_css = \"external\"\n",
        );
        put(
            "src/global.css",
            b"@font-face { font-family: \"Local\"; src: local(\"Arial\"); }\nbody { margin: 0; }\n",
        );
        put(
            "src/pages/home.html",
            b"<!doctype html><html><head>{hermet:head}</head><body><p>hi</p></body></html>",
        );
        let config = test_config();
        let err = build(&root, &out, ConfigSource::Resolved(&config), Some("wasm32")).unwrap_err();
        assert_eq!(err, "a separate font CSS file requires fonts under assets/");

        // 4. Native build (!writes_public): validates in a single pass and returns Ok without writing .hermet/public/
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&out).unwrap();
        put("Cargo.toml", b"[package]\nname = \"x\"\n");
        put("static/img/logo.png", b"\x89PNG\r\n\x1a\nlogo");
        put("public/robots.txt", b"User-agent: *\n");
        put("src/pages/home.html", b"<p>hi</p>");
        build_counters::reset();
        let resolved = build(&root, &out, ConfigSource::Resolved(&config), Some("x86_64")).unwrap();
        assert!(resolved.is_some());
        assert!(out.join("hermet_gen.rs").exists());
        assert!(out.join(BINDINGS_RS).exists());
        assert!(!root.join(PUBLIC_DIR).exists());
        let counts = build_counters::snapshot();
        assert_eq!(
            (
                counts.manifest_parses,
                counts.static_read_passes,
                counts.public_read_passes,
                counts.static_sha256_hashes,
                counts.html_parses,
                counts.css_collect_passes,
                counts.scope_file_calls,
                counts.global_css_reads,
            ),
            (1, 1, 1, 1, 1, 1, 1, 1)
        );

        let _ = fs::remove_dir_all(&root);
    }

    /// Regression test: default `assets/` builds and `collect_site_css` scope each template once and read
    /// `src/global.css` once, including when templates contain CSS `url()` / `URL()` references.
    #[test]
    fn assets_build_and_collect_site_css_scope_templates_and_read_global_css_once() {
        let root =
            std::env::temp_dir().join(format!("hermet-assets-single-scope-{}", std::process::id()));
        let out = root.join("out");
        let _ = fs::remove_dir_all(&root);
        let put = |rel: &str, bytes: &[u8]| {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, bytes).unwrap();
        };

        put("Cargo.toml", b"[package]\nname = \"x\"\n");
        put("assets/img/hero.png", b"\x89PNG\r\n\x1a\nhero-bytes");
        put("assets/img/icon.png", b"\x89PNG\r\n\x1a\nicon-bytes");
        put("assets/img/unused.png", b"\x89PNG\r\n\x1a\nunused-bytes");
        put("assets/fonts/body.woff2", b"wOF2body-font-bytes");
        put(
            "src/global.css",
            b"@font-face { font-family: \"Body\"; src: url(\"fonts/body.woff2\") format(\"woff2\"); font-display: swap; }\nbody { margin: 0; background: url(\"img/hero.png\"); }\n",
        );
        put(
            "src/pages/home.html",
            b"<!doctype html><html><head>{hermet:head}</head><body><style>.banner { background: url(\"img/hero.png\"); }</style><div class=\"banner\">hi</div></body></html>",
        );
        put(
            "src/components/badge.html",
            b"<style>.badge { background: URL(\"img/icon.png\"); }</style><span class=\"badge\">new</span>",
        );
        put(
            "src/components/plain.html",
            b"<style>.plain { color: navy; }</style><p class=\"plain\">plain</p>",
        );
        fs::create_dir_all(&out).unwrap();

        let expected_templates = 3;
        let config = test_config();

        // 1. Worker build on default assets/ site
        build_counters::reset();
        let resolved = build(&root, &out, ConfigSource::Resolved(&config), Some("wasm32"))
            .unwrap()
            .expect("resolved env");
        assert_eq!(
            resolved.table.get("name").and_then(|v| v.as_str()),
            Some("x")
        );
        let counts = build_counters::snapshot();
        assert_eq!(
            (
                counts.html_parses,
                counts.css_collect_passes,
                counts.scope_file_calls,
                counts.global_css_reads,
            ),
            (expected_templates, 1, expected_templates, 1),
            "expected each template to be scoped once and src/global.css read once during assets/ build"
        );

        let hero_url = hermet_syntax::static_url("img/hero.png", b"\x89PNG\r\n\x1a\nhero-bytes");
        let icon_url = hermet_syntax::static_url("img/icon.png", b"\x89PNG\r\n\x1a\nicon-bytes");
        let font_url = hermet_syntax::static_url("fonts/body.woff2", b"wOF2body-font-bytes");
        let gen = fs::read_to_string(out.join("hermet_gen.rs")).unwrap();
        assert!(gen.contains(&hero_url), "{gen}");
        assert!(gen.contains(&icon_url), "{gen}");
        assert!(gen.contains(&font_url), "{gen}");

        // 2. Direct collect_site_css call on the same assets/ site
        build_counters::reset();
        let site_css = collect_site_css(&root).unwrap();
        let counts = build_counters::snapshot();
        assert_eq!(
            (
                counts.html_parses,
                counts.css_collect_passes,
                counts.scope_file_calls,
                counts.global_css_reads,
            ),
            (expected_templates, 1, expected_templates, 1),
            "expected each template to be scoped once and src/global.css read once during collect_site_css"
        );
        let css = site_css.css.expect("site CSS");
        assert!(css.contains(&hero_url), "{css}");
        assert!(css.contains(&icon_url), "{css}");
        assert!(css.contains(&font_url), "{css}");

        let _ = fs::remove_dir_all(&root);
    }

    /// Edge cases for pre-scoped CSS and `src/global.css` reuse:
    /// - A failing `scope_file` is ignored by `assets::named_in_css` and reported in `collect_site_css_from` after `assets.invalid`.
    /// - Non-UTF-8 `src/global.css` is ignored by `assets::named_in_css` and reported in `collect_site_css_with`, reading it once.
    /// - `site.unreadable` returns early before CSS collection, and `uses_static` sites skip pre-scoping so `site.unreadable`
    ///   exits with zero `scope_file` calls and zero `src/global.css` reads.
    #[test]
    fn assets_css_reuse_preserves_error_order_and_unreadable_short_circuit() {
        let root =
            std::env::temp_dir().join(format!("hermet-assets-reuse-edges-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let put = |rel: &str, bytes: &[u8]| {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, bytes).unwrap();
        };

        // 1. Failing template scope_file + invalid asset in global.css: both reported in order, scoped once and read once
        put("Cargo.toml", b"[package]\nname = \"x\"\n");
        put("assets/img/a.png", b"\x89PNG\r\n\x1a\na");
        put("assets/work.psd", b"not-an-image");
        put("src/global.css", b"p { background: url(\"work.psd\"); }\n");
        put(
            "src/pages/good.html",
            b"<style>.ok { background: url(\"img/a.png\"); }</style><div class=\"ok\">ok</div>",
        );
        put(
            "src/pages/bad.html",
            b"<style>div { color: red; }</style><div>bad</div>",
        );
        build_counters::reset();
        let problems = try_generate_parts(&root, Site::Worker, ConfigSource::Unavailable)
            .err()
            .unwrap_or_default();
        let counts = build_counters::snapshot();
        assert_eq!((counts.scope_file_calls, counts.global_css_reads), (2, 1));
        let codes: Vec<&str> = problems.iter().map(|d| d.code).collect();
        let assets_idx = codes
            .iter()
            .position(|&c| c == "assets.invalid")
            .unwrap_or_else(|| panic!("missing assets.invalid in {problems:?}"));
        let css_idx = codes
            .iter()
            .position(|&c| c == "css.invalid")
            .unwrap_or_else(|| panic!("missing css.invalid in {problems:?}"));
        assert!(
            assets_idx < css_idx,
            "expected assets.invalid before css.invalid, got {codes:?}"
        );

        // 2. Non-UTF-8 src/global.css: read once in both try_generate_parts and collect_site_css
        let _ = fs::remove_dir_all(&root);
        put("Cargo.toml", b"[package]\nname = \"x\"\n");
        put("assets/img/a.png", b"\x89PNG\r\n\x1a\na");
        put("src/global.css", &[0x82u8, 0xa0, b'{', b'}']);
        put(
            "src/pages/home.html",
            b"<style>.a { background: url(\"img/a.png\"); }</style><div class=\"a\">ok</div>",
        );
        build_counters::reset();
        let problems = try_generate_parts(&root, Site::Worker, ConfigSource::Unavailable)
            .err()
            .unwrap_or_default();
        let counts = build_counters::snapshot();
        assert_eq!((counts.scope_file_calls, counts.global_css_reads), (1, 1));
        assert!(
            problems
                .iter()
                .any(|d| d.code == "css.invalid" && d.message.contains("global.css")),
            "{problems:?}"
        );

        build_counters::reset();
        let err = collect_site_css(&root).unwrap_err();
        let counts = build_counters::snapshot();
        assert_eq!((counts.scope_file_calls, counts.global_css_reads), (1, 1));
        assert!(err.contains("global.css"), "{err}");

        // 3. site.unreadable on a !uses_static site returns early without reporting scope_file or global.css errors
        put("src/pages/unreadable.html", &[0xffu8, 0xfe]);
        build_counters::reset();
        let problems = try_generate_parts(&root, Site::Worker, ConfigSource::Unavailable)
            .err()
            .unwrap_or_default();
        assert!(
            problems.iter().any(|d| d.code == "site.unreadable"),
            "{problems:?}"
        );
        assert!(
            !problems.iter().any(|d| d.code == "css.invalid"),
            "site.unreadable should return before CSS errors: {problems:?}"
        );

        // 4. uses_static site with site.unreadable skips pre-scoping and exits with 0 scope_file calls and 0 global.css reads
        put("static/img/a.png", b"\x89PNG\r\n\x1a\na");
        build_counters::reset();
        let problems = try_generate_parts(&root, Site::Worker, ConfigSource::Unavailable)
            .err()
            .unwrap_or_default();
        let counts = build_counters::snapshot();
        assert!(
            problems.iter().any(|d| d.code == "site.unreadable"),
            "{problems:?}"
        );
        assert_eq!(
            (counts.scope_file_calls, counts.global_css_reads),
            (0, 0),
            "uses_static site should exit on site.unreadable without scoping templates or reading global.css"
        );

        let _ = fs::remove_dir_all(&root);
    }
}
