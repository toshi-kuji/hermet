//! `hermet dev [--mode <name>] [--port <n>] [--fresh] [--no-build] [--no-watch] [--watch <path>] [--allow-host <name>] [--access-email <address>] [--dir <site folder>]` (2026-11-29).
//!
//! While it runs, a change in the site folder is built and, when the build passes, served in place of the version from
//! before (`run`'s loop, `FileWatcher`, `launch`); `--no-watch` and `--no-build` turn that off.
//!
//! Runs a site on this machine with `workerd` alone: no Node.js, no Wrangler, nothing sent to Cloudflare.
//!
//! 1. The build is `hermet build`'s (same checks, same output), or with `--no-build` the build in place.
//! 2. `workerd` is the pinned one ([`crate::workerd`]).
//! 3. `.hermet/dev/<mode>/` gets the Worker's files, a workerd configuration (`config.capnp`) and small JavaScript
//!    stand-ins (`src/dev/*.js`) for what Cloudflare provides around a Worker:
//!    - public files (staged from `.hermet/public` at each start, hardlinking unchanged files from the currently served
//!      directory and copying only new or modified files so the next build cannot mutate served files in place), answered before the Worker as Static
//!      Assets does by default: `_redirects`, then the file for the URL (a page's `index.html` under its folder's URL),
//!      with the headers of `_headers` (`front.js`; compared with Wrangler's answers by `tests/front/run.sh`);
//!    - each D1 binding: a database in workerd's own SQLite (a Durable Object), kept in `.hermet/dev/<mode>/state`;
//!    - each KV binding: a namespace kept the same way;
//!    - each R2 binding: a bucket kept the same way (`r2.js`; compared with Wrangler's local R2 by `tests/r2/run.sh`);
//!    - the Shared Renderer's cache and purge: kept in memory, between the Gate and the Shared Renderer (`entry.js`). `wrangler dev`
//!      has neither; here a page is a MISS then a HIT, and `Purge` removes what it names;
//!    - with `--access-email`, Cloudflare Access for the pages, forms and APIs that name an application of it (`access.js`): a
//!      token for that person, signed with a key made in memory for the run, which the built Worker checks as it checks a
//!      real one. Without the option no one is let in, as where Access guards nothing.
//! 4. For each D1 binding with a folder `db/migrations/<BINDING>/`, the files not applied yet are applied, with the same
//!    names, order and history table (`hermet_d1_migrations`) as `hermet d1 migrate`. A file whose content changed after
//!    it was applied stops the command (`--fresh` starts again from empty storage).
//! 5. Secrets are not in `cloudflare.rs`: local values come from `.dev.vars` in the site folder (`NAME=value` lines).
//!
//! What the stand-ins are for: checking the site's own flow (which pages are cached under which tags, that a write purges
//! what it should, what the tables hold). What they are not: Cloudflare's cache, D1, KV or R2. Limits, timing, replication
//! and the purge rate limit are not here; those stay checked in production.
//!
//! `hermet dev d1 <BINDING> <SQL> | --file <file>`, `hermet dev kv <BINDING> get|put|delete|list`, `hermet dev r2 <BINDING>
//! get|put|delete|list`, `hermet dev cron` and `hermet dev queue <CONSUMER> '<JSON>'` ([`store`]) read and write the local D1, KV and R2 of a `hermet dev` that is running, run its scheduled job, and put a message into a queue it receives from, from another terminal. The running one leaves where its admin port is
//! (127.0.0.1, with a token) in `.hermet/dev/<mode>/admin.json`, for this user only (folder 0700, file 0600 on Unix):
//! written once the site is ready (after the migrations), removed when the run ends.
//!
//! Not in this version (the command stops and says so, before anything is built): public-file
//! options beyond the folder (the assets binding, `html_handling`, `not_found_handling`). A `.dev.vars` name that is
//! also a D1, KV or R2 binding stops it there too. Cron triggers are not fired on their schedule: `hermet dev cron`
//! runs the scheduled job once, through an entrypoint of `entry.js` that only the admin door is bound to. Pages are not rebuilt when a file
//! changes: stop, and start again.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    ffi::OsString,
    fs,
    hash::{BuildHasher, Hasher},
    net::TcpListener,
    path::{Component, Path, PathBuf},
    process::{Child, ExitCode},
    sync::mpsc,
    time::{Duration, Instant},
};

use hermet_build::{credentials, diag::json_string, target, PUBLIC_DIR};
use notify::{
    event::{EventKind, MetadataKind, ModifyKind},
    Config as NotifyConfig, Event as NotifyEvent, RecommendedWatcher, RecursiveMode, Watcher,
};

use crate::{
    assets, d1,
    deploy::{self, Built},
    json::Json,
    workerd, Args,
};

const ENTRY_JS: &str = include_str!("dev/entry.js");
const FRONT_JS: &str = include_str!("dev/front.js");
const ACCESS_JS: &str = include_str!("dev/access.js");
const D1_JS: &str = include_str!("dev/d1.js");
const KV_JS: &str = include_str!("dev/kv.js");
const R2_JS: &str = include_str!("dev/r2.js");
const ADMIN_JS: &str = include_str!("dev/admin.js");
const EMAIL_JS: &str = include_str!("dev/email.js");
const EMAIL_MESSAGE_JS: &str = include_str!("dev/email_message.js");
const RATELIMIT_JS: &str = include_str!("dev/ratelimit.js");
const QUEUE_JS: &str = include_str!("dev/queue.js");

/// The compatibility date of the stand-ins (the date their answers were compared with Wrangler's at; the pinned
/// workerd's own date is later)
const STAND_IN_DATE: &str = "2026-11-13";

/// Where local secret values are read from, in the site folder
const VARS_FILE: &str = ".dev.vars";

/// A string literal of a Cap'n Proto text file. Bytes outside printable ASCII are written as `\xNN` (the UTF-8 bytes).
pub(crate) fn capnp_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for b in s.bytes() {
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x20..=0x7e => out.push(b as char),
            _ => out.push_str(&format!("\\x{b:02x}")),
        }
    }
    out.push('"');
    out
}

/// `NAME=value` lines (`.dev.vars`). Blank lines and lines starting with `#` are skipped; `export ` before the name and
/// one pair of quotes around the value are dropped. A line of another shape is an error (a value silently lost would
/// show up as a missing secret much later).
pub(crate) fn parse_vars(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line).trim_start();
        let Some((name, value)) = line.split_once('=') else {
            return Err(format!("{VARS_FILE} line {}: expected NAME=value", i + 1));
        };
        let name = name.trim();
        if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(format!("{VARS_FILE} line {}: {name:?} is not a name (letters, digits and _, not starting with a digit)", i + 1));
        }
        let value = value.trim();
        let value = [('"', '"'), ('\'', '\'')].iter().find_map(|(a, b)| value.strip_prefix(*a)?.strip_suffix(*b)).unwrap_or(value);
        out.retain(|(n, _)| n != name);
        out.push((name.to_string(), value.to_string()));
    }
    Ok(out)
}

/// One rule of `_headers`: a path pattern and what it does to headers (`Some(value)` sets, `None` removes).
#[derive(Debug, PartialEq)]
pub(crate) struct HeaderRule {
    pattern: String,
    actions: Vec<(String, Option<String>)>,
}

/// Reads `_headers`: a path line (not indented), then indented `Name: value` lines (`! Name` removes a header set by an
/// earlier rule). Patterns are a path, with `*` for any run of characters and `:name` for one path segment (matched by
/// `front.js` against the request's path). A full URL, which Hermet's own `_headers` never has, is refused rather than
/// matched wrongly.
pub(crate) fn parse_headers(text: &str) -> Result<Vec<HeaderRule>, String> {
    let mut rules: Vec<HeaderRule> = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let at = format!("_headers line {}", i + 1);
        if !raw.starts_with([' ', '\t']) {
            if !line.starts_with('/') {
                return Err(format!("{at}: hermet dev reads path patterns only (not a full URL): {line}"));
            }
            rules.push(HeaderRule { pattern: line.to_string(), actions: Vec::new() });
            continue;
        }
        let rule = rules.last_mut().ok_or_else(|| format!("{at}: a header before any path"))?;
        if let Some(name) = line.strip_prefix('!') {
            rule.actions.push((name.trim().to_string(), None));
        } else {
            let (name, value) = line.split_once(':').ok_or_else(|| format!("{at}: expected Name: value"))?;
            rule.actions.push((name.trim().to_string(), Some(value.trim().to_string())));
        }
    }
    Ok(rules)
}

/// The rules as the `HEADERS` binding of `front.js`: `[{ "pattern": …, "actions": [[name, value | null], …] }]`.
pub(crate) fn headers_json(rules: &[HeaderRule]) -> String {
    let items: Vec<String> = rules
        .iter()
        .map(|rule| {
            let actions: Vec<String> = rule.actions.iter().map(|(name, value)| format!("[{},{}]", json_string(name), value.as_deref().map(json_string).unwrap_or_else(|| "null".to_string()))).collect();
            format!("{{\"pattern\":{},\"actions\":[{}]}}", json_string(&rule.pattern), actions.join(","))
        })
        .collect();
    format!("[{}]", items.join(","))
}

/// The public files as the `FILES` binding of `front.js`: `{ "<path>": { "type": … } }`.
pub(crate) fn files_json(entries: &[assets::Entry]) -> String {
    let items: Vec<String> = entries
        .iter()
        .map(|e| {
            let kind = assets::content_type(&e.path).map(|t| json_string(&t)).unwrap_or_else(|| "null".to_string());
            format!("{}:{{\"type\":{kind}}}", json_string(&e.path))
        })
        .collect();
    format!("{{{}}}", items.join(","))
}

/// What the workerd configuration is written from.
pub(crate) struct Plan {
    pub(crate) port: u16,
    pub(crate) admin_port: u16,
    pub(crate) token: String,
    pub(crate) compatibility_date: String,
    pub(crate) compatibility_flags: Vec<String>,
    /// The Worker's module names (under `worker/`)
    pub(crate) modules: Vec<String>,
    /// Text bindings (vars that are strings, then `.dev.vars`) and JSON bindings (other vars, as JSON text)
    pub(crate) text: Vec<(String, String)>,
    pub(crate) json: Vec<(String, String)>,
    pub(crate) d1: Vec<String>,
    pub(crate) kv: Vec<String>,
    pub(crate) r2: Vec<String>,
    /// The bindings that send email: the name, and the binding as the configuration writes it (JSON text, with its restrictions)
    pub(crate) email: Vec<(String, String)>,
    /// The Rate Limiting bindings: the name, and the binding as the configuration writes it (JSON text: namespace, limit, period)
    pub(crate) ratelimit: Vec<(String, String)>,
    /// The public folder as workerd is to open it, the `FILES` JSON and the `HEADERS` JSON; `None` without public files
    pub(crate) public: Option<(String, String, String)>,
    /// The text of `_redirects` among the public files ("" without one)
    pub(crate) redirects: String,
    /// Host names answered besides `localhost`, `127.0.0.1` and `[::1]` (`--allow-host`), as a request's URL has them
    pub(crate) hosts: Vec<String>,
    /// The person the stand-in for Cloudflare Access signs for (`--access-email`); `None`: there is no stand-in, and no one
    /// is let in
    pub(crate) access_email: Option<String>,
    /// The mode's cron triggers (`hermet dev cron` runs the scheduled job for one of them)
    pub(crate) crons: Vec<String>,
    /// The bindings that send to a queue: the binding's name and the queue's
    pub(crate) queues: Vec<(String, String)>,
    /// The queues the site receives from (`hermet dev queue` puts a message into one of them)
    pub(crate) consumers: Vec<(target::QueueConsumer, target::QueueConsumerSettings)>,
    /// The Durable Object classes the Worker exports: the class's name, and whether its storage is SQLite
    pub(crate) classes: Vec<(String, bool)>,
    /// The Durable Object bindings: the binding's name and the class's
    pub(crate) objects: Vec<(String, String)>,
}

/// The consumers as the `CONSUMERS` binding of `queue.js`: `{ "<queue>": { consumer, maxBatchSize, maxRetries,
/// deadLetterQueue, retryDelay } }`, with Cloudflare's defaults where the configuration gives none (10 messages, 3
/// retries, no wait before a retry). `retryDelay` is only said in the log: a retry is delivered again at once here.
pub(crate) fn consumers_json(consumers: &[(target::QueueConsumer, target::QueueConsumerSettings)]) -> String {
    let items: Vec<String> = consumers
        .iter()
        .map(|(c, more)| {
            format!(
                "{}:{{\"consumer\":{},\"maxBatchSize\":{},\"maxRetries\":{},\"deadLetterQueue\":{},\"retryDelay\":{}}}",
                json_string(&c.queue),
                json_string(&c.consumer),
                c.max_batch_size.unwrap_or(10),
                c.max_retries.unwrap_or(3),
                c.dead_letter_queue.as_deref().map(json_string).unwrap_or_else(|| "null".to_string()),
                more.retry_delay.unwrap_or(0)
            )
        })
        .collect();
    format!("{{{}}}", items.join(","))
}

/// The module name of the site's entry (`entry.js` imports the built main module from under `worker/`).
pub(crate) fn module_line(name: &str) -> Result<String, String> {
    let kind = if name.ends_with(".wasm") {
        "wasm"
    } else if name.ends_with(".js") || name.ends_with(".mjs") {
        "esModule"
    } else if name.ends_with(".bin") {
        "data"
    } else {
        return Err(format!("unsupported module type: {name}"));
    };
    let path = format!("worker/{name}");
    Ok(format!("    (name = {0}, {kind} = embed {0}),\n", capnp_string(&path)))
}

/// The workerd configuration (Cap'n Proto text). Every name and value goes through [`capnp_string`].
pub(crate) fn config(plan: &Plan) -> Result<String, String> {
    let q = capnp_string;
    let stand_in = |file: &str| format!("modules = [(name = {0}, esModule = embed {0})], compatibilityDate = {1}", q(file), q(STAND_IN_DATE));
    let mut services = String::new();
    let mut site_bindings = String::new();
    let crons = format!("[{}]", plan.crons.iter().map(|c| json_string(c)).collect::<Vec<_>>().join(","));
    let mut admin_bindings =
        format!("    (name = \"TOKEN\", text = {}),\n    (name = \"FRONT\", service = \"front\"),\n    (name = \"CRON\", service = (name = \"site\", entrypoint = \"HermetDevCron\")),\n    (name = \"CRONS\", json = {}),\n", q(&plan.token), q(&crons));
    let consumer_names = format!("[{}]", plan.consumers.iter().map(|(c, _)| json_string(&c.consumer)).collect::<Vec<_>>().join(","));
    admin_bindings.push_str(&format!("    (name = \"CONSUMERS\", json = {}),\n", q(&consumer_names)));
    // The Worker's version (Cloudflare's version metadata in production): one value for the run. The Gate names it in
    // what a response is cached under, and the cache stand-in is this run's own, so one deploy is what a run stands for
    site_bindings.push_str(&format!("    (name = {}, json = {}),\n", q(hermet_syntax::WORKER_VERSION_BINDING), q("{\"id\":\"hermet-dev\"}")));
    // What the Shared Renderer answers the check of the manifest with: here it is asked for the applications of Cloudflare
    // Access the site names (`HermetDevAccess` in entry.js)
    site_bindings.push_str(&format!("    (name = {}, text = \"hermet-dev\"),\n", q(hermet_syntax::MANIFEST_CHECK_BINDING)));
    for (name, value) in &plan.text {
        site_bindings.push_str(&format!("    (name = {}, text = {}),\n", q(name), q(value)));
    }
    for (name, value) in &plan.json {
        site_bindings.push_str(&format!("    (name = {}, json = {}),\n", q(name), q(value)));
    }
    for name in &plan.d1 {
        let service = format!("d1-{name}");
        services.push_str(&format!(
            "    (name = {0}, worker = ({1},\n      durableObjectNamespaces = [(className = \"Database\", uniqueKey = {0}, enableSql = true)], durableObjectStorage = (localDisk = \"state\"),\n      bindings = [(name = \"DATABASE\", durableObjectNamespace = \"Database\")])),\n",
            q(&service),
            stand_in("d1.js")
        ));
        site_bindings.push_str(&format!("    (name = {}, wrapped = (moduleName = \"cloudflare-internal:d1-api\", innerBindings = [(name = \"fetcher\", service = {})])),\n", q(name), q(&service)));
        admin_bindings.push_str(&format!("    (name = {}, service = {}),\n", q(&format!("D1_{name}")), q(&service)));
    }
    for name in &plan.kv {
        let service = format!("kv-{name}");
        services.push_str(&format!(
            "    (name = {0}, worker = ({1},\n      durableObjectNamespaces = [(className = \"Namespace\", uniqueKey = {0}, enableSql = true)], durableObjectStorage = (localDisk = \"state\"),\n      bindings = [(name = \"NAMESPACE\", durableObjectNamespace = \"Namespace\")])),\n",
            q(&service),
            stand_in("kv.js")
        ));
        site_bindings.push_str(&format!("    (name = {}, kvNamespace = {}),\n", q(name), q(&service)));
        admin_bindings.push_str(&format!("    (name = {}, service = {}),\n", q(&format!("KV_{name}")), q(&service)));
    }
    for name in &plan.r2 {
        let service = format!("r2-{name}");
        services.push_str(&format!(
            "    (name = {0}, worker = ({1},\n      durableObjectNamespaces = [(className = \"Bucket\", uniqueKey = {0}, enableSql = true)], durableObjectStorage = (localDisk = \"state\"),\n      bindings = [(name = \"BUCKET\", durableObjectNamespace = \"Bucket\")])),\n",
            q(&service),
            stand_in("r2.js")
        ));
        site_bindings.push_str(&format!("    (name = {}, r2Bucket = {}),\n", q(name), q(&service)));
        admin_bindings.push_str(&format!("    (name = {}, service = {}),\n", q(&format!("R2_{name}")), q(&service)));
    }
    // Email: the binding is the stand-in itself (a wrapped binding), which keeps each message as a file under mail/
    let mut extension_modules = String::new();
    if !plan.email.is_empty() {
        services.push_str("    (name = \"mail\", disk = (path = \"mail\", writable = true)),\n");
        extension_modules.push_str("    (name = \"hermet-dev:email\", internal = true, esModule = embed \"email.js\"),\n    (name = \"cloudflare-internal:email\", internal = true, esModule = embed \"email_message.js\"),\n");
    }
    // Rate Limiting: the binding is the stand-in itself too, which counts in memory
    if !plan.ratelimit.is_empty() {
        extension_modules.push_str("    (name = \"hermet-dev:ratelimit\", internal = true, esModule = embed \"ratelimit.js\"),\n");
    }
    for (name, rules) in &plan.ratelimit {
        site_bindings.push_str(&format!(
            "    (name = {0}, wrapped = (moduleName = \"hermet-dev:ratelimit\", innerBindings = [(name = \"NAME\", text = {0}), (name = \"RULES\", json = {1})])),\n",
            q(name),
            q(rules)
        ));
    }
    // Queues: one Worker holds every queue of the mode. A binding that sends is workerd's own queue binding, served by
    // that Worker (the props say which queue); the Worker delivers to the site through an entrypoint of entry.js
    if !plan.queues.is_empty() || !plan.consumers.is_empty() {
        services.push_str(&format!(
            "    (name = \"queues\", worker = ({},\n      bindings = [(name = \"SITE\", service = (name = \"site\", entrypoint = \"HermetDevQueue\")), (name = \"CONSUMERS\", json = {})])),\n",
            stand_in("queue.js"),
            q(&consumers_json(&plan.consumers))
        ));
        admin_bindings.push_str("    (name = \"QUEUES\", service = (name = \"queues\", props = (json = \"{\\\"admin\\\":true}\"))),\n");
    }
    for (name, queue) in &plan.queues {
        let props = format!("{{\"queue\":{}}}", json_string(queue));
        site_bindings.push_str(&format!("    (name = {}, queue = (name = \"queues\", props = (json = {}))),\n", q(name), q(&props)));
    }
    // Durable Objects: the classes are the site's own, exported by its Worker (entry.js passes every export on), so
    // the Worker itself holds their namespaces. Each class keeps its objects on the state disk under its own name
    let mut site_classes = String::new();
    if !plan.classes.is_empty() {
        let namespaces: Vec<String> = plan.classes.iter().map(|(class, sql)| format!("(className = {}, uniqueKey = {}, enableSql = {sql})", q(class), q(&format!("class-{class}")))).collect();
        site_classes = format!("  durableObjectNamespaces = [{}],\n  durableObjectStorage = (localDisk = \"state\"),\n", namespaces.join(", "));
    }
    for (name, class) in &plan.objects {
        site_bindings.push_str(&format!("    (name = {}, durableObjectNamespace = {}),\n", q(name), q(class)));
    }
    let extensions = if extension_modules.is_empty() { String::new() } else { format!("  extensions = [(modules = [\n{extension_modules}  ])],\n") };
    for (name, rules) in &plan.email {
        site_bindings.push_str(&format!(
            "    (name = {0}, wrapped = (moduleName = \"hermet-dev:email\", innerBindings = [(name = \"NAME\", text = {0}), (name = \"RULES\", json = {1}), (name = \"STORE\", service = \"mail\")])),\n",
            q(name),
            q(rules)
        ));
    }
    let mut front_bindings = format!("    (name = \"SITE\", service = \"site\"),\n    (name = \"TOKEN\", text = {}),\n", q(&plan.token));
    match &plan.public {
        Some((folder, files, headers)) => {
            // allowDotfiles: the disk service otherwise answers 404 under a folder whose name starts with . (/.well-known/security.txt
            // from the site's public/). front.js asks it only for files listed in FILES, so nothing else is reachable
            services.push_str(&format!("    (name = \"public\", disk = (path = {}, writable = false, allowDotfiles = true)),\n", q(folder)));
            front_bindings.push_str(&format!("    (name = \"PUBLIC\", service = \"public\"),\n    (name = \"FILES\", json = {}),\n    (name = \"HEADERS\", json = {}),\n", q(files), q(headers)));
        }
        None => front_bindings.push_str("    (name = \"FILES\", json = \"{}\"),\n    (name = \"HEADERS\", json = \"[]\"),\n"),
    }
    front_bindings.push_str(&format!("    (name = \"REDIRECTS\", text = {}),\n", q(&plan.redirects)));
    let hosts = format!("[{}]", plan.hosts.iter().map(|h| json_string(h)).collect::<Vec<_>>().join(","));
    front_bindings.push_str(&format!("    (name = \"HOSTS\", json = {}),\n", q(&hosts)));
    front_bindings.push_str("    (name = \"SITE_ACCESS\", service = (name = \"site\", entrypoint = \"HermetDevAccess\")),\n");
    // Cloudflare Access: the front adds the token, and what the site's Worker sends out goes through the same stand-in,
    // which answers for the team's keys. Without the option the Worker's requests go out as they are
    let mut site_outbound = "";
    if let Some(email) = &plan.access_email {
        services.push_str(&format!("    (name = \"access\", worker = ({},\n      bindings = [(name = \"EMAIL\", text = {})])),\n", stand_in("access.js"), q(email)));
        front_bindings.push_str("    (name = \"ACCESS\", service = (name = \"access\", entrypoint = \"Sign\")),\n");
        site_outbound = "  globalOutbound = \"access\",\n";
    }

    let mut modules = "    (name = \"entry.js\", esModule = embed \"entry.js\"),\n".to_string();
    for name in &plan.modules {
        modules.push_str(&module_line(name)?);
    }
    let flags: Vec<String> = plan.compatibility_flags.iter().map(|f| q(f)).collect();
    Ok(format!(
        "# Written by hermet dev. Do not edit: it is written again at every start.\n\
using Workerd = import \"/workerd/workerd.capnp\";\n\n\
const config :Workerd.Config = (\n  services = [\n    (name = \"front\", worker = .front),\n    (name = \"site\", worker = .site),\n    (name = \"admin\", worker = .admin),\n    (name = \"state\", disk = (path = \"state\", writable = true)),\n{services}  ],\n  sockets = [\n    (name = \"http\", address = {http}, http = (), service = \"front\"),\n    (name = \"admin\", address = {admin}, http = (), service = \"admin\"),\n  ],\n{extensions});\n\n\
const front :Workerd.Worker = (\n  {front},\n  bindings = [\n{front_bindings}  ],\n);\n\n\
const admin :Workerd.Worker = (\n  {admin_worker},\n  bindings = [\n{admin_bindings}  ],\n);\n\n\
const site :Workerd.Worker = (\n  modules = [\n{modules}  ],\n  compatibilityDate = {date},\n  compatibilityFlags = [{flags}],\n  bindings = [\n{site_bindings}  ],\n{site_outbound}{site_classes});\n",
        http = q(&format!("127.0.0.1:{}", plan.port)),
        admin = q(&format!("127.0.0.1:{}", plan.admin_port)),
        front = stand_in("front.js"),
        admin_worker = stand_in("admin.js"),
        date = q(&plan.compatibility_date),
        flags = flags.join(", "),
    ))
}

/// `entry.js` for a built Worker whose main module is `main_module`.
fn entry_js(main_module: &str) -> String {
    ENTRY_JS.replace("__MAIN__", &format!("./worker/{main_module}")).replace("__MANIFEST_CHECK_PATH__", hermet_syntax::MANIFEST_CHECK_PATH).replace("__MANIFEST_CHECK_ACCESS_HEADER__", hermet_syntax::MANIFEST_CHECK_ACCESS_HEADER)
}

/// A token for the admin door, from the randomness the standard library seeds its hash maps with (no extra dependency).
fn token() -> String {
    (0..4u64)
        .map(|i| {
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u64(i);
            format!("{:016x}", h.finish())
        })
        .collect()
}

/// The names bound in the resolved configuration under `kind` (`d1_databases`, `kv_namespaces`, `r2_buckets`).
fn bound(me: &target::Resolved, kind: &str) -> Vec<String> {
    me.table.get(kind).and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|i| i.as_table()?.get("binding")?.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

/// The bindings that send email in the resolved configuration (`send_email`, where the name is under `name`): the name,
/// and the binding as written, as JSON text.
fn email_bound(me: &target::Resolved) -> Vec<(String, String)> {
    let list = me.table.get("send_email").and_then(|v| v.as_array());
    list.map(|a| a.iter().filter_map(|i| Some((i.as_table()?.get("name")?.as_str()?.to_string(), target::to_json(i)))).collect()).unwrap_or_default()
}

/// The Rate Limiting bindings in the resolved configuration (`ratelimits`, where the name is under `name`): the name,
/// and the binding as written, as JSON text.
fn ratelimit_bound(me: &target::Resolved) -> Vec<(String, String)> {
    let list = me.table.get("ratelimits").and_then(|v| v.as_array());
    list.map(|a| a.iter().filter_map(|i| Some((i.as_table()?.get("name")?.as_str()?.to_string(), target::to_json(i)))).collect()).unwrap_or_default()
}

/// The names `entry.js` exports itself, beside everything the site's Worker exports.
const DEV_EXPORTS: [&str; 3] = ["HermetDevAccess", "HermetDevCron", "HermetDevQueue"];

/// What `hermet dev` says about the site's WebSocket routes, from the state the mode writes (`Worker::websockets`).
/// `None` for a mode that says nothing of them.
fn websockets_line(state: Option<target::WebSockets>) -> Option<&'static str> {
    use target::WebSockets;
    Some(match state? {
        WebSockets::Enabled => "WebSocket routes: on. Hermet's two classes run in the local Worker, and what the rooms store is kept with the storage below",
        WebSockets::DisabledKeepData => "WebSocket routes: stopped in this mode (WebSockets::DisabledKeepData). Hermet's two classes run in the local Worker, and what the rooms stored stays with the storage below",
        WebSockets::DeleteData => "WebSocket routes: their data is deleted at a deploy (WebSockets::DeleteData). Not carried out here: what the rooms stored here stays on the disk until --fresh",
    })
}

/// What `hermet dev` says about the record of each user's revocations (`Worker::revocation_record`), in a mode
/// whose WebSocket routes do not have the record already. `None` where there is nothing to say.
fn revocation_record_line(websockets: Option<target::WebSockets>, record: Option<target::RevocationRecord>) -> Option<&'static str> {
    use target::RevocationRecord;
    if websockets.is_some_and(target::WebSockets::exports_classes) {
        return None;
    }
    Some(match record? {
        RevocationRecord::Enabled => "Record of revocations: on (RevocationRecord::Enabled). Hermet's class for it runs in the local Worker, and what it stores is kept with the storage below",
        RevocationRecord::DeleteData => "Record of revocations: deleted at a deploy (RevocationRecord::DeleteData). Not carried out here: what the record stored here stays on the disk until --fresh",
    })
}

/// What `hermet dev` cannot serve in this configuration (asked before anything is built), if anything.
/// `local_names`: the names of `.dev.vars`.
pub(crate) fn unsupported(me: &target::Resolved, mode: &str, local_names: &[&str]) -> Result<Option<String>, String> {
    // Public-file settings beyond the folder itself change which URLs the files answer; the front does not follow them
    if let Some(assets) = me.table.get("assets").and_then(|v| v.as_table()) {
        // Named as the site writes them: the binding is an env entry, the others are options of Worker::assets
        let extra: Vec<&str> = assets.keys().map(String::as_str).filter(|k| *k != "directory").map(|k| if k == "binding" { "the assets binding, bindings::assets()" } else { k }).collect();
        if !extra.is_empty() {
            return Ok(Some(format!("mode {mode} sets public-file options ({}) that hermet dev does not follow yet", extra.join(", "))));
        }
    }
    // A local secret named like a D1, KV, R2, email, Rate Limiting, queue or Durable Object binding would give the Worker two bindings of one name
    let storage: Vec<String> = bound(me, "d1_databases").into_iter().chain(bound(me, "kv_namespaces")).chain(bound(me, "r2_buckets")).chain(email_bound(me).into_iter().map(|(name, _)| name)).chain(ratelimit_bound(me).into_iter().map(|(name, _)| name)).chain(me.queue_producers().into_iter().map(|(name, _)| name)).chain(me.durable_object_bindings().into_iter().map(|(name, _)| name)).collect();
    if let Some(name) = local_names.iter().find(|n| storage.iter().any(|b| b == *n)) {
        return Ok(Some(format!("{VARS_FILE} sets {name}, which is the name of a D1, KV, R2, email, Rate Limiting, queue or Durable Object binding of mode {mode}; give the local value another name")));
    }
    // The local Worker's entry module exports two entry points of its own beside the site's exports; a class of the
    // same name would be hidden behind them
    if let Some(class) = me.durable_object_classes().into_iter().find(|c| DEV_EXPORTS.contains(&c.name.as_str())) {
        return Ok(Some(format!("mode {mode} declares the Durable Object class {}, a name hermet dev uses for an entry point of its own ({}); give the class another name", class.name, DEV_EXPORTS.join(", "))));
    }
    // The session keys are Hermet's own: hermet dev keeps a local one, and a value typed in would take its place
    if let Some(name) = local_names.iter().find(|n| n.starts_with(hermet_syntax::SESSION_KEY_PREFIX)) {
        return Ok(Some(format!("{VARS_FILE} sets {name}, which is the name of one of Hermet's session keys; hermet dev makes a local one of its own ({}), so take the line out", Path::new("state").join(SESSION_KEY_FILE).display())));
    }
    // The binding Hermet adds to every Worker (its version): a local value of that name would take its place
    if local_names.contains(&hermet_syntax::WORKER_VERSION_BINDING) {
        return Ok(Some(format!("{VARS_FILE} sets {}, which is the name of Hermet's own binding (the Worker reads its version from it); give the local value another name", hermet_syntax::WORKER_VERSION_BINDING)));
    }
    Ok(None)
}

/// How long a request that carries a file may take (a migration, an SQL file, an object): ten minutes.
const LONG_WAIT: Duration = Duration::from_secs(600);
/// How long a request that carries no file and is answered at once may take.
const SHORT_WAIT: Duration = Duration::from_secs(60);
/// How long `hermet dev cron` waits: the answer comes when the scheduled handler and what it handed to `waitUntil` have
/// ended, and a scheduled job may run for 15 minutes on Cloudflare.
const CRON_WAIT: Duration = Duration::from_secs(15 * 60);

/// The CLI's requests to the admin door.

struct Admin {
    client: reqwest::blocking::Client,
    base: String,
    token: String,
}

impl Admin {
    fn post(&self, path: &str, body: String) -> Result<(u16, String), String> {
        self.post_within(path, body, LONG_WAIT)
    }

    /// `post` that gives up after `wait`: for the requests that carry no file (is it up, the ready signal).
    fn post_within(&self, path: &str, body: String, wait: Duration) -> Result<(u16, String), String> {
        let response = self.client.post(format!("{}{path}", self.base)).timeout(wait).header("x-hermet-dev-token", &self.token).header("content-type", "application/json").body(body).send().map_err(|e| crate::api::chain(&e))?;
        let status = response.status().as_u16();
        Ok((status, response.text().map_err(|e| crate::api::chain(&e))?))
    }

    /// Runs one statement on the local database of `binding`; its rows.
    fn query(&self, binding: &str, sql: &str) -> Result<Vec<Json>, String> {
        let (status, text) = self.post(&format!("/d1/{binding}/query"), format!("[{{\"sql\":{}}}]", json_string(sql)))?;
        let json = Json::parse(&text).ok_or_else(|| format!("the local database answered {status}: {text}"))?;
        if let Some(error) = json.get("error").and_then(Json::str) {
            return Err(error.to_string());
        }
        Ok(json.list().first().and_then(|r| r.get("results")).map(|r| r.list().to_vec()).unwrap_or_default())
    }

    /// Applies one migration file and its record, together or not at all.
    fn apply(&self, binding: &str, m: &d1::Migration) -> Result<(), String> {
        let body = format!(
            "{{\"sql\":{},\"record\":{{\"sql\":{},\"params\":[{},{}]}}}}",
            json_string(&m.sql),
            json_string(&format!("INSERT INTO {} (name, sha256) VALUES (?1, ?2)", d1::HISTORY)),
            json_string(&m.name),
            json_string(&m.sha256)
        );
        let (status, text) = self.post(&format!("/d1/{binding}/apply"), body)?;
        match Json::parse(&text) {
            Some(json) if json.get("success") == Some(&Json::Bool(true)) => Ok(()),
            Some(json) => Err(json.get("error").and_then(Json::str).unwrap_or(&text).to_string()),
            None => Err(format!("the local database answered {status}: {text}")),
        }
    }
}

/// Applies the files of `folder` not applied yet to the local database of `binding`. Returns (applied now, applied before).
fn migrate(admin: &Admin, binding: &str, folder: &Path) -> Result<(usize, usize), String> {
    let files = d1::read_folder(folder)?;
    admin.query(binding, d1::CREATE_HISTORY)?;
    let recorded: Vec<(String, String)> = admin
        .query(binding, &format!("SELECT name, sha256 FROM {} ORDER BY name", d1::HISTORY))?
        .iter()
        .filter_map(|r| Some((r.get("name")?.str()?.to_string(), r.get("sha256")?.str()?.to_string())))
        .collect();
    let plan = d1::plan(files, &recorded)?;
    for m in &plan.pending {
        admin.apply(binding, m).map_err(|why| format!("{} was refused ({why}); it and the files after it were not applied", m.name))?;
    }
    Ok((plan.pending.len(), plan.applied.len()))
}

/// Starts workerd in `folder`. On Linux it is told to stop when this process ends (so that stopping `hermet dev` in any
/// way does not leave a server holding the port).
fn start(bin: &Path, folder: &Path) -> Result<Child, String> {
    let mut command = credentials::command(bin);
    command.args(["serve", "config.capnp"]).current_dir(folder);
    stop_with_parent(&mut command);
    let child = command.spawn().map_err(|e| format!("cannot start {} ({e})", bin.display()))?;
    #[cfg(unix)]
    stop_with_this_process(child.id());
    Ok(child)
}

/// On Linux, the process `command` starts is told to stop (SIGTERM) when this process ends, however it ends. Elsewhere
/// it does nothing.
pub(crate) fn stop_with_parent(command: &mut std::process::Command) {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        extern "C" {
            fn prctl(option: std::os::raw::c_int, ...) -> std::os::raw::c_int;
        }
        const PR_SET_PDEATHSIG: std::os::raw::c_int = 1;
        const SIGTERM: std::os::raw::c_ulong = 15;
        // SAFETY: runs in the child between fork and exec; prctl with PR_SET_PDEATHSIG takes one integer and only sets
        // which signal this child gets when its parent ends
        unsafe {
            command.pre_exec(|| {
                prctl(PR_SET_PDEATHSIG, SIGTERM);
                Ok(())
            });
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = command;
}

/// The workerd to pass a stop signal on to (0: none), and whether this process was told to stop.
#[cfg(unix)]
static CHILD: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
static STOPPING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The workerd whose id was kept for the stop signal has ended or is about to be waited for: its id is not used again.
/// Returns `true` on Unix if a child id was still registered (meaning the signal handler has not already sent it SIGTERM).
fn forget_child() -> bool {
    #[cfg(unix)]
    {
        CHILD.swap(0, std::sync::atomic::Ordering::SeqCst) > 0
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Whether this process was told to stop (Unix: SIGTERM, SIGHUP or SIGINT arrived).
fn stopping() -> bool {
    STOPPING.load(std::sync::atomic::Ordering::SeqCst)
}

/// On Unix: when this process is told to stop (SIGTERM, SIGHUP, or a SIGINT sent to it alone), workerd is told to stop
/// too, and this process ends when workerd has. Without it, `kill <hermet dev>` on macOS would leave workerd holding the
/// port (Linux also has the parent-death signal above, which covers a SIGKILL of this process; nothing covers that on
/// macOS, and nothing here covers Windows).
#[cfg(unix)]
fn stop_with_this_process(child: u32) {
    use std::sync::atomic::Ordering;
    extern "C" {
        fn signal(signum: std::os::raw::c_int, handler: extern "C" fn(std::os::raw::c_int)) -> usize;
        fn kill(pid: std::os::raw::c_int, sig: std::os::raw::c_int) -> std::os::raw::c_int;
    }
    const SIGHUP: std::os::raw::c_int = 1;
    const SIGINT: std::os::raw::c_int = 2;
    const SIGTERM: std::os::raw::c_int = 15;
    extern "C" fn forward(_: std::os::raw::c_int) {
        STOPPING.store(true, Ordering::SeqCst);
        let pid = CHILD.swap(0, Ordering::SeqCst);
        if pid > 0 {
            // SAFETY: kill is async-signal-safe; the pid is the child this process started and still waits for
            unsafe {
                kill(pid, SIGTERM);
            }
        }
    }
    CHILD.store(child as i32, Ordering::SeqCst);
    for sig in [SIGTERM, SIGHUP, SIGINT] {
        // SAFETY: installs a handler that only reads an atomic and calls kill
        unsafe {
            signal(sig, forward);
        }
    }
}

/// Where a running `hermet dev` says how to reach its admin door: `.hermet/dev/<mode>/admin.json`
const ADMIN_FILE: &str = "admin.json";

/// Where `hermet dev` keeps the mode's local session key: `.hermet/dev/<mode>/state/session-key`. It is beside the
/// local KV its sessions are stored in, so the two are emptied together (`--fresh`) and copied together. It is made
/// here and never sent anywhere: the keys of the deployed Workers are other keys, which this machine never holds.
const SESSION_KEY_FILE: &str = "session-key";

/// The mode's local session key: the one in the state folder, or a new one written there (for this user only) when
/// there is none or the file does not hold a key.
fn local_session_key(state: &Path) -> Result<String, String> {
    let file = state.join(SESSION_KEY_FILE);
    if let Some(key) = fs::read_to_string(&file).ok().map(|text| text.trim().to_string()).filter(|text| hermet_syntax::session_key_value_ok(text)) {
        return Ok(key);
    }
    let key = crate::deploy::new_session_key()?;
    write_private(&file, &key).map_err(|e| format!("cannot write {}: {e}", file.display()))?;
    Ok(key)
}

/// Writes a file only this user can read (0600 on Unix): `config.capnp` holds the token and the values of `.dev.vars`,
/// `admin.json` the token.
fn write_private(path: &Path, content: &str) -> std::io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        options.mode(0o600);
        // A file left by an earlier version may be readable by others: the mode above applies only when it is created
        if path.exists() {
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        }
    }
    use std::io::Write;
    options.open(path)?.write_all(content.as_bytes())
}

/// A KV key as one path segment: everything but unreserved characters as `%XX` of its UTF-8 bytes.
pub(crate) fn path_segment(key: &str) -> String {
    key.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// `hermet dev d1 <BINDING> "<SQL>" | --file <file>`, `hermet dev kv <BINDING> get|put|delete|list …`, `hermet dev r2 <BINDING>
/// get|put|delete|list …` and `hermet dev cron`: the local D1, KV and R2, and the scheduled job, of a
/// `hermet dev` that is running for the mode, through its admin door (`admin.json` says where it is). Nothing here
/// reaches Cloudflare, and no Cloudflare token is read.
fn store(kind: &str, args: &[String]) -> Result<ExitCode, String> {
    let usage = "usage: hermet dev d1 <BINDING> \"<SQL>\" | --file <file> [--mode <name>] [--dir <site folder>]\n       hermet dev r2 <BINDING> get <key> | put <key> --path <file> [--content-type <type>] | delete <key> | list [--prefix <p>]  [--mode <name>] [--dir <site folder>]\n       hermet dev kv <BINDING> get <key> | put <key> <value> [--ttl <seconds>] | put <key> --path <file> [--ttl <seconds>] | delete <key> | list [--prefix <p>]  [--mode <name>] [--dir <site folder>]\n       hermet dev cron [--cron \"<expression>\"] [--mode <name>] [--dir <site folder>]\n       hermet dev queue <CONSUMER> '<JSON>' [--mode <name>] [--dir <site folder>]";
    // Options, then the words. After a lone `--` every argument is a word, so SQL or a value may start with `--`
    let (mut ttl, mut prefix, mut cron, mut from_file, mut sql_file, mut content_type, mut options, mut words) = (None, None, None, None, None, None, Vec::new(), Vec::new());
    let mut it = Args::new(args);
    while let Some(arg) = it.next() {
        match arg {
            "--" => {
                while let Some(word) = it.next() {
                    words.push(word);
                }
            }
            "--ttl" => ttl = Some(it.value("--ttl")?.to_string()),
            "--prefix" => prefix = Some(it.value("--prefix")?.to_string()),
            "--cron" if kind == "cron" => {
                let expression = it.value("--cron")?.trim().to_string();
                if expression.is_empty() {
                    return Err("dev cron: --cron needs a cron expression (leave --cron out to run the mode's only cron trigger)".to_string());
                }
                cron = Some(expression);
            }
            "--path" if kind == "kv" || kind == "r2" => from_file = Some(PathBuf::from(it.value("--path")?)),
            "--file" if kind == "d1" => sql_file = Some(PathBuf::from(it.value("--file")?)),
            "--content-type" if kind == "r2" => content_type = Some(it.value("--content-type")?.to_string()),
            "--env" | "--mode" | "--dir" => {
                options.push(arg.to_string());
                options.push(it.value(arg)?.to_string());
            }
            other if other.starts_with("--") => return Err(format!("dev {kind}: unknown argument: {other} (put -- before SQL or a value that starts with --)")),
            other => words.push(other),
        }
    }
    let (env, dir, _) = deploy::common(&options, &format!("dev {kind}"))?;
    let mode = env.unwrap_or_else(|| "default".to_string());
    if kind == "cron" && !words.is_empty() {
        return Err("usage: hermet dev cron [--cron \"<expression>\"] [--mode <name>] [--dir <site folder>]".to_string());
    }
    if kind == "queue" {
        let queue_usage = "usage: hermet dev queue <CONSUMER> '<JSON>' [--mode <name>] [--dir <site folder>]";
        let [_, message] = words[..] else {
            return Err(queue_usage.to_string());
        };
        if Json::parse(message).is_none() {
            return Err(format!("dev queue: the message is not JSON: {message}\n{queue_usage}"));
        }
    }
    let binding = if kind == "cron" { "" } else { *words.first().ok_or(usage)? };
    // An option that the words do not take is refused, not passed over
    if ttl.is_some() && !(kind == "kv" && words.get(1) == Some(&"put")) {
        return Err(format!("dev {kind}: --ttl goes with kv put only"));
    }
    if from_file.is_some() && words.get(1) != Some(&"put") {
        return Err(format!("dev {kind}: --path goes with {kind} put only"));
    }
    if content_type.is_some() && words.get(1) != Some(&"put") {
        return Err("dev r2: --content-type goes with r2 put only".to_string());
    }
    if prefix.is_some() && !((kind == "kv" || kind == "r2") && words.get(1) == Some(&"list")) {
        return Err(format!("dev {kind}: --prefix goes with kv list and r2 list only"));
    }
    // A key that is empty, . or .. cannot be a KV key (Cloudflare refuses them too), and as a path it would name the list
    if kind == "kv" {
        if let [_, "get" | "put" | "delete", key, ..] = words[..] {
            if matches!(key, "" | "." | "..") {
                return Err(format!("dev kv: {key:?} cannot be a key"));
            }
        }
    }
    if kind != "cron" && (binding.is_empty() || !binding.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')) {
        return Err(format!("dev {kind}: {binding:?} is not a binding name"));
    }
    // What to send
    let (method, path, body) = match (kind, words.get(1..).unwrap_or_default()) {
        ("cron", _) => ("POST", "/cron".to_string(), Some(cron.clone().unwrap_or_default())),
        // The message is JSON already (checked above): it goes in as it was typed
        ("queue", [message]) => ("POST", "/queue".to_string(), Some(format!("{{\"consumer\":{},\"body\":{message}}}", json_string(binding)))),
        // One statement as a word, or a file of statements (--file): one of the two
        ("d1", [sql]) if sql_file.is_none() => ("POST", format!("/d1/{binding}/query"), Some(format!("[{{\"sql\":{}}}]", json_string(sql)))),
        ("d1", []) if sql_file.is_some() => ("POST", format!("/d1/{binding}/file"), Some(String::new())),
        // An R2 key goes in the query, so that / . and .. in it are only characters
        ("r2", ["get", key]) if !key.is_empty() => ("GET", format!("/r2/{binding}/object?key={}", path_segment(key)), None),
        ("r2", ["put", key]) if !key.is_empty() && from_file.is_some() => ("PUT", format!("/r2/{binding}/object?key={}", path_segment(key)), Some(String::new())),
        ("r2", ["delete", key]) if !key.is_empty() => ("DELETE", format!("/r2/{binding}/object?key={}", path_segment(key)), None),
        ("r2", ["list"]) => ("GET", format!("/r2/{binding}/list{}", prefix.as_deref().map(|p| format!("?prefix={}", path_segment(p))).unwrap_or_default()), None),
        ("kv", ["get", key]) => ("GET", format!("/kv/{binding}/{}", path_segment(key)), None),
        // The value is the word after the key, or the bytes of --path: one of the two
        ("kv", ["put", key, rest @ ..]) if rest.len() + usize::from(from_file.is_some()) == 1 => {
            let query = match &ttl {
                Some(t) if t.bytes().all(|b| b.is_ascii_digit()) && !t.is_empty() => format!("?expiration_ttl={t}"),
                Some(t) => return Err(format!("dev kv: --ttl {t} is not a number of seconds")),
                None => String::new(),
            };
            ("PUT", format!("/kv/{binding}/{}{query}", path_segment(key)), Some(rest.first().map(|v| v.to_string()).unwrap_or_default()))
        }
        ("kv", ["delete", key]) => ("DELETE", format!("/kv/{binding}/{}", path_segment(key)), None),
        ("kv", ["list"]) => ("GET", format!("/kv/{binding}/{}", prefix.as_deref().map(|p| format!("?prefix={}", path_segment(p))).unwrap_or_default()), None),
        _ => return Err(usage.to_string()),
    };
    // kv put <key> --path <file>: the file's bytes are the value (for a value that is not text). Read once every
    // argument has been checked
    let file_value = match from_file.as_ref().or(sql_file.as_ref()) {
        Some(path) => Some(fs::read(path).map_err(|e| format!("dev {kind}: cannot read {} ({e})", path.display()))?),
        None => None,
    };
    // Where the running hermet dev is
    let file = dir.join(".hermet").join("dev").join(&mode).join(ADMIN_FILE);
    let not_running = || format!("no hermet dev is running for mode {mode} in {} (start it with hermet dev{})", dir.display(), if mode == "default" { String::new() } else { format!(" --mode {mode}") });
    let Ok(text) = fs::read_to_string(&file) else {
        println!("Failed: {}", not_running());
        return Ok(ExitCode::from(1));
    };
    let json = Json::parse(&text).ok_or_else(|| format!("cannot read {}", file.display()))?;
    let port = json.get("port").and_then(|p| match p {
        Json::Int(n) if (1..=65535).contains(n) => Some(*n as u16),
        _ => None,
    });
    let (Some(port), Some(token)) = (port, json.get("token").and_then(Json::str)) else {
        return Err(format!("cannot read {}", file.display()));
    };
    // Ten minutes for what carries a file (an SQL file, an object, a value from a file): it can be large. Fifteen for
    // the scheduled job, which answers when it has ended. One minute for the rest (a statement, a key, a list)
    let carries_file = sql_file.is_some() || from_file.is_some() || (kind == "r2" && matches!(words.get(1), Some(&"get")));
    let client = reqwest::blocking::Client::builder().no_proxy().connect_timeout(Duration::from_secs(5)).timeout(if kind == "cron" || kind == "queue" { CRON_WAIT } else if carries_file { LONG_WAIT } else { SHORT_WAIT }).build().map_err(|e| format!("failed to set up the HTTP client: {e}"))?;
    let method = reqwest::Method::from_bytes(method.as_bytes()).map_err(|e| e.to_string())?;
    let mut request = client.request(method.clone(), format!("http://127.0.0.1:{port}{path}")).header("x-hermet-dev-token", token);
    if let Some(kind_of) = &content_type {
        request = request.header("x-object-content-type", kind_of);
    }
    if let Some(body) = body {
        request = request.body(file_value.unwrap_or_else(|| body.into_bytes()));
    }
    let response = match request.send() {
        Ok(r) => r,
        // admin.json was left by a hermet dev that is gone
        Err(e) if e.is_connect() => {
            println!("Failed: {}", not_running());
            return Ok(ExitCode::from(1));
        }
        Err(e) => return Err(crate::api::chain(&e)),
    };
    let status = response.status().as_u16();
    let bytes = response.bytes().map_err(|e| crate::api::chain(&e))?;
    let text = String::from_utf8_lossy(&bytes);
    let fail = |why: String| {
        println!("Failed: {why}");
        Ok(ExitCode::from(1))
    };
    match (kind, status) {
        (_, 403) => fail(not_running() + ": the one on that port is another run"),
        // The scheduled job ran, or the mode has no such cron trigger
        ("cron", 200) => {
            let json = Json::parse(&text);
            let field = |name: &str| json.as_ref().and_then(|j| j.get(name)).and_then(Json::str).unwrap_or("?").to_string();
            match field("outcome").as_str() {
                // The handler returned. A job that logs its own failure and returns (App::cron returning Err) is here too
                "ok" => {
                    println!("Done: the scheduled handler returned (cron {}). A failure the job reports itself is in the output of hermet dev", field("cron"));
                    Ok(ExitCode::SUCCESS)
                }
                "exception" => fail(format!("the scheduled handler threw (cron {}); the error is in the output of hermet dev", field("cron"))),
                "no scheduled handler" => fail("the site's Worker has no scheduled handler (#[event(scheduled)])".to_string()),
                other => fail(format!("the scheduled handler ended with {other} (cron {})", field("cron"))),
            }
        }
        ("cron", 400) | ("queue", 400) => fail(text.trim().to_string()),
        // The message was put in and is finished: handled, or given up on after the consumer's retries
        ("queue", 200) => {
            let json = Json::parse(&text);
            let field = |name: &str| json.as_ref().and_then(|j| j.get(name)).and_then(Json::str).unwrap_or("?").to_string();
            let deliveries = json.as_ref().and_then(|j| j.get("deliveries")).and_then(Json::number).map(|n| n as u64).unwrap_or(0);
            let times = if deliveries == 1 { "1 delivery".to_string() } else { format!("{deliveries} deliveries") };
            match field("end").as_str() {
                "done" => {
                    println!("Done: {binding} finished the message ({times}; queue {}, message {})", field("queue"), field("id"));
                    Ok(ExitCode::SUCCESS)
                }
                "dropped" => fail(format!("{binding} did not finish the message in {times}: dropped, the consumer has no dead letter queue (queue {}, message {}). Each try and its reason are in the output of hermet dev", field("queue"), field("id"))),
                other => fail(format!("{binding} did not finish the message in {times}: moved to the {other} (queue {}, message {}). Each try and its reason are in the output of hermet dev", field("queue"), field("id"))),
            }
        }
        ("d1", 404) | ("kv", 404) if method != reqwest::Method::GET || kind == "d1" => fail(format!("mode {mode} has no {} binding named {binding}", if kind == "d1" { "D1" } else { "KV" })),
        ("r2", 404) if text.trim() == "not found" => fail(format!("mode {mode} has no R2 binding named {binding}")),
        ("r2", 404) => fail("no such key".to_string()),
        // r2 get prints the object as stored; the list is JSON and ends with a newline
        ("r2", 200 | 204) => {
            use std::io::Write;
            std::io::stdout().write_all(&bytes).map_err(|e| e.to_string())?;
            if matches!(words.get(1..), Some(["list"])) {
                println!();
            }
            Ok(ExitCode::SUCCESS)
        }
        ("kv", 404) if text.trim() == "not found" => fail(format!("mode {mode} has no KV binding named {binding}")),
        ("kv", 404) => fail("no such key".to_string()),
        ("d1", 200) => match Json::parse(&text).as_ref().and_then(|j| j.get("error")).and_then(Json::str) {
            Some(error) => fail(error.to_string()),
            None => {
                println!("{}", text.trim_end());
                Ok(ExitCode::SUCCESS)
            }
        },
        ("kv", 200) => {
            use std::io::Write;
            // kv get prints the value as stored, byte for byte (what it prints can be put back unchanged); the list is
            // JSON and ends with a newline
            std::io::stdout().write_all(&bytes).map_err(|e| e.to_string())?;
            if matches!(words.get(1..), Some(["list"])) {
                println!();
            }
            Ok(ExitCode::SUCCESS)
        }
        _ => fail(format!("the local {kind} answered {status}: {}", text.trim())),
    }
}

/// The admin port of the hermet dev that `admin.json` names, if that run is still there: its door takes the token of
/// the file and says what it is. A file left by a run that was killed names a port nobody answers on, one that refuses
/// the token, or one that another program holds by now (whatever that program answers, it does not say `hermet dev`).
fn running(admin_file: &Path) -> Option<u16> {
    let json = Json::parse(&fs::read_to_string(admin_file).ok()?)?;
    let port = match json.get("port")? {
        Json::Int(n) if (1..=65535).contains(n) => *n as u16,
        _ => return None,
    };
    let token = json.get("token").and_then(Json::str)?;
    let client = reqwest::blocking::Client::builder().no_proxy().timeout(Duration::from_secs(5)).build().ok()?;
    let answer = client.post(format!("http://127.0.0.1:{port}/whoami")).header("x-hermet-dev-token", token).send().ok()?;
    (answer.status().as_u16() == 200 && answer.text().ok()?.trim() == "hermet dev").then_some(port)
}

/// `admin.json` of this run: removed when the run ends, whichever way it ends.
struct AdminFile(PathBuf);

impl Drop for AdminFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(crate) fn run(args: &[String]) -> Result<ExitCode, String> {
    if let Some((kind @ ("d1" | "kv" | "r2" | "cron" | "queue"), rest)) = args.split_first().map(|(a, rest)| (a.as_str(), rest)) {
        return store(kind, rest);
    }
    // Take out this command's own flags before deploy::common rejects them as unknown
    let (mut port, mut fresh, mut no_build, mut no_watch, mut watch, mut hosts, mut access_email, mut rest) = (8787u16, false, false, false, Vec::new(), Vec::new(), None, Vec::new());
    let mut it = Args::new(args);
    while let Some(arg) = it.next() {
        match arg {
            "--port" => {
                let value = it.value("--port")?;
                port = value.parse().ok().filter(|p| *p != 0).ok_or_else(|| format!("--port: {value} is not a port number"))?;
            }
            "--fresh" => fresh = true,
            "--no-build" => no_build = true,
            "--no-watch" => no_watch = true,
            "--watch" => watch.push(PathBuf::from(it.value("--watch")?)),
            "--allow-host" => hosts.push(allowed_host(it.value("--allow-host")?)?),
            "--access-email" => access_email = Some(email_address(it.value("--access-email")?)?),
            "--env" | "--mode" | "--dir" => {
                rest.push(arg.to_string());
                rest.push(it.value(arg)?.to_string());
            }
            other => rest.push(other.to_string()),
        }
    }
    let (env, dir, extra) = deploy::common(&rest, "dev")?;
    if let Some(extra) = extra.first() {
        return Err(format!("dev: unexpected argument: {extra}"));
    }
    let site = Site { env, dir, port, no_build, hosts, access_email };
    let watching = !(no_build || no_watch);
    // A --watch path that is not there is a mistake in the command, said before anything is built
    if let Some(missing) = watch.iter().find(|path| !path.exists()) {
        return Err(format!("dev: --watch {}: no such file or folder", missing.display()));
    }
    let mut roots = vec![site.dir.clone()];
    roots.extend(watch);
    // Started before the first build: a file saved while it runs is a change to build
    let mut watcher = if watching { Some(FileWatcher::start(&roots, &site.dir)) } else { None };
    let first_guard = watcher.as_mut().map(FileWatcher::before_build);
    let mut live: Option<Live> = None;
    let first = launch(&site, fresh, &mut live)?;
    if first == Launched::No {
        return Ok(ExitCode::from(1));
    }
    if let (Some(w), Some(guard)) = (watcher.as_mut(), first_guard) {
        w.after_first_build(guard);
    }
    // Told to stop (a signal, on Linux and macOS): that is how hermet dev is meant to end, so the status is 0 whichever
    // is seen first, the signal or workerd ending because of it. Otherwise workerd's own end decides
    let ended = |status: std::process::ExitStatus| Ok(if stopping() || status.success() { ExitCode::SUCCESS } else { ExitCode::from(1) });
    // Without watching: until workerd ends, or until this process is told to stop (SIGTERM, then SIGKILL after STOP_WAIT)
    if !watching {
        let Some(mut only) = live else { return Ok(ExitCode::from(1)) };
        return wait_until_stopped(&mut only.child, STOP_WAIT, stopping, forget_child);
    }
    let Some(mut watcher) = watcher else {
        return Ok(ExitCode::from(1));
    };
    // Watching: a change in the site folder (or under --watch) is built while the version from before is still served;
    // a build that passes takes its place, one that fails leaves it
    println!("  Watching {} for changes: a change is built, and a build that passes is served in place of this one (--no-watch turns this off)", roots.iter().map(|r| r.display().to_string()).collect::<Vec<_>>().join(", "));
    loop {
        if let Some(running) = live.as_mut() {
            if let Some(status) = running.child.try_wait().map_err(|e| format!("cannot watch workerd ({e})"))? {
                return ended(status);
            }
        }
        if stopping() {
            if let Some(running) = live.take() {
                running.stop();
            }
            return Ok(ExitCode::SUCCESS);
        }
        let Some(changed) = watcher.wait_changes(WATCH_POLL_TICK, stopping) else {
            continue;
        };
        if stopping() {
            continue;
        }
        println!();
        println!("Changed: {}{}. Building", changed.iter().take(5).map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "), if changed.len() > 5 { format!(" and {} more", changed.len() - 5) } else { String::new() });
        let guard = watcher.before_build();
        let outcome = match launch(&site, false, &mut live) {
            Ok(outcome) => outcome,
            Err(why) => {
                println!("Failed: {why}");
                Launched::No
            }
        };
        if stopping() {
            continue;
        }
        if outcome == Launched::No {
            println!("  {}. Waiting for the next change", if live.is_some() { "The version from before is still served" } else { "Nothing is served now" });
        }
        watcher.after_build(guard, outcome);
    }
}

/// What `hermet dev` was asked to serve.
struct Site {
    env: Option<String>,
    dir: PathBuf,
    port: u16,
    no_build: bool,
    /// `--allow-host`: names answered besides this machine's own
    hosts: Vec<String>,
    /// `--access-email`: the person the stand-in for Cloudflare Access signs for
    access_email: Option<String>,
}

/// The address given to `--access-email`: one address, as Cloudflare Access gives it to the site.
fn email_address(value: &str) -> Result<String, String> {
    let parts = value.split_once('@').filter(|(name, host)| !name.is_empty() && !host.is_empty() && !host.contains('@'));
    match parts {
        Some(_) if !value.contains(|c: char| c.is_whitespace() || c.is_control() || c == ',') => Ok(value.to_string()),
        _ => Err(format!("dev: --access-email {value}: give one email address (clerk@example.com)")),
    }
}

/// What `hermet dev` says about Cloudflare Access: `apps` is what the site names (`[{ team, aud }]`, from the front).
/// `None` for a site that names none, started without the option.
fn access_lines(apps: &[(String, String)], email: Option<&str>) -> Option<String> {
    let Some((team, _)) = apps.first() else {
        return email.map(|email| format!("Cloudflare Access: --access-email {email} changes nothing: no page, form or API here has cloudflare_access"));
    };
    let Some(email) = email else {
        return Some("Cloudflare Access: no one is let in, so pages, forms and APIs with cloudflare_access answer 403. To open them as someone: hermet dev --access-email <address>".to_string());
    };
    let others: std::collections::BTreeSet<&str> = apps.iter().map(|(team, _)| team.as_str()).filter(|other| other != team).collect();
    let others = if others.is_empty() { String::new() } else { format!(". Applications of another team ({}) answer 403 here", others.into_iter().collect::<Vec<_>>().join(", ")) };
    Some(format!("Cloudflare Access: a stand-in lets every request in as {email}, for the applications of the team {team} (no login, and no policy is looked at){others}"))
}

/// A name given to `--allow-host`, in the form a request's URL has it, which is what the front compares with: lower
/// case, an IPv6 address in brackets and in its short form (`[fd12:0:0:0:0:0:0:1]` is kept as `[fd12::1]`), an IPv4
/// address as four decimal numbers (`0x7f.1` is kept as `127.0.0.1`). Only a host name: a scheme, a port or a path is a
/// mistake in the command, said before anything is built.
fn allowed_host(value: &str) -> Result<String, String> {
    let name = value.to_ascii_lowercase();
    let bracketed = name.starts_with('[') && name.ends_with(']') && name.len() > 2 && name[1..name.len() - 1].chars().all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.');
    let plain = !name.is_empty() && !name.starts_with(['.', '-']) && !name.ends_with('-') && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    // The name is only a host by now; a URL made of it gives the host the way URLs write it (the URL standard's rules,
    // the same ones `URL.hostname` follows in the front)
    let host = if bracketed || plain { reqwest::Url::parse(&format!("http://{name}/")).ok().and_then(|url| url.host_str().map(str::to_string)) } else { None };
    host.ok_or_else(|| format!("dev: --allow-host {value}: give a host name only, without a scheme, a port or a path (dev.example.test; an IPv6 address in brackets)"))
}

/// A running workerd and the `admin.json` that points to it (removed when this is dropped).
struct Live {
    child: Child,
    #[allow(dead_code)]
    admin_file: AdminFile,
    /// What build this is (see `launch`): a rebuild with the same one does not restart workerd
    signature: u64,
    /// Relative path (without leading `/`) -> BLAKE3 hash of each file currently served in `.hermet/dev/<mode>/public`
    served_public: BTreeMap<String, String>,
}

/// How long a stopping workerd is given after SIGTERM before SIGKILL.
const STOP_WAIT: Duration = Duration::from_secs(5);

/// Waits up to `grace` for an already-signaled child to end, then escalates to SIGKILL.
fn wait_or_kill(child: &mut Child, grace: Duration) {
    if matches!(child.try_wait(), Ok(Some(_))) {
        return;
    }
    #[cfg(unix)]
    {
        let began = Instant::now();
        while began.elapsed() < grace {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    #[cfg(not(unix))]
    let _ = grace;
    let _ = child.kill();
    let _ = child.wait();
}

/// Tells a child to stop and waits until it has (on Unix SIGTERM first, and a kill if it has not ended within `grace`).
fn stop_child(child: &mut Child, grace: Duration) {
    if matches!(child.try_wait(), Ok(Some(_))) {
        return;
    }
    #[cfg(unix)]
    {
        extern "C" {
            fn kill(pid: std::os::raw::c_int, sig: std::os::raw::c_int) -> std::os::raw::c_int;
        }
        // SAFETY: the pid is a child this process started and has not waited for yet
        unsafe {
            kill(child.id() as std::os::raw::c_int, 15);
        }
    }
    wait_or_kill(child, grace);
}

/// Waits for `child` without watching: if it exits on its own, returns its status; if `is_stopping` becomes true,
/// waits up to `grace` and escalates to SIGKILL (sending SIGTERM first only if `send_term()` returns `true`, so a
/// signal already forwarded by the signal handler is not sent twice).
fn wait_until_stopped(child: &mut Child, grace: Duration, is_stopping: impl Fn() -> bool, send_term: impl Fn() -> bool) -> Result<ExitCode, String> {
    loop {
        if let Some(status) = child.try_wait().map_err(|e| format!("cannot wait for workerd ({e})"))? {
            forget_child();
            return Ok(if is_stopping() || status.success() { ExitCode::SUCCESS } else { ExitCode::from(1) });
        }
        if is_stopping() {
            if send_term() {
                stop_child(child, grace);
            } else {
                wait_or_kill(child, grace);
            }
            return Ok(ExitCode::SUCCESS);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

impl Live {
    /// Tells workerd to stop and waits until it has (on Unix SIGTERM first, and a kill if it has not ended in 5 seconds).
    fn stop(mut self) {
        if forget_child() {
            stop_child(&mut self.child, STOP_WAIT);
        } else {
            wait_or_kill(&mut self.child, STOP_WAIT);
        }
    }
}

/// The files under `roots` that a build may depend on, each with its time of change and its size. Left out: directly
/// under a root, what a build writes there (`.hermet`, `build`, `target`); at any depth, `node_modules`, every other
/// name that starts with a dot except `.dev.vars` and `.well-known` (a folder of `public/`), and the files editors leave while saving. A link to a folder is
/// followed (a folder already walked, by its real path, is not walked again: links may form a ring).
fn snapshot(roots: &[PathBuf]) -> BTreeMap<PathBuf, (Option<std::time::SystemTime>, u64)> {
    type Found = BTreeMap<PathBuf, (Option<std::time::SystemTime>, u64)>;
    fn walk(dir: &Path, top: bool, walked: &mut std::collections::BTreeSet<PathBuf>, found: &mut Found) {
        // The real path, so that a link back to a folder above ends here
        if !walked.insert(fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf())) {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !watched(&name) || (top && matches!(&*name, "build" | "target")) {
                continue;
            }
            // What the name leads to (a link is followed)
            let Ok(meta) = fs::metadata(entry.path()) else { continue };
            if meta.is_dir() {
                walk(&entry.path(), false, walked, found);
            } else if meta.is_file() {
                found.insert(entry.path(), (meta.modified().ok(), meta.len()));
            }
        }
    }
    let mut found = BTreeMap::new();
    let mut walked = std::collections::BTreeSet::new();
    for root in roots {
        match fs::metadata(root) {
            Ok(meta) if meta.is_file() => {
                found.insert(root.clone(), (meta.modified().ok(), meta.len()));
            }
            _ => walk(root, true, &mut walked, &mut found),
        }
    }
    found
}

/// The `Cargo.lock` a build of the site in `dir` is made with: the one of the site's Cargo workspace. That is the site
/// folder when its `Cargo.toml` has a `[workspace]` (as `hermet new` writes it) or no folder above it has one, and
/// otherwise the nearest folder above whose `Cargo.toml` has a `[workspace]`. Read from the files, without running
/// Cargo: the watcher asks after every build.
fn build_lock(dir: &Path) -> PathBuf {
    let dir = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let workspace = |folder: &Path| fs::read_to_string(folder.join("Cargo.toml")).is_ok_and(|text| text.lines().any(|line| line.trim() == "[workspace]"));
    let root = dir.ancestors().find(|folder| workspace(folder)).unwrap_or(&dir);
    root.join("Cargo.lock")
}

/// The `Cargo.lock` that a build wrote is not a change to build. Cargo writes the file for a site that has none (a new
/// site), and brings it in step when `Cargo.toml` changed (after `hermet update`, or a dependency added): the lock file
/// as it is after the build is the one that build was made with. So when `lock` (the site's own, [`build_lock`]) is new
/// or changed between the look before a build (`seen`) and the look after it (`after`), it is taken as seen. Without
/// this, the first `hermet dev` of a new site built twice.
///
/// Only that one file: a `Cargo.lock` elsewhere in what is watched (another workspace under the site folder, a
/// `--watch` path) is not one this build wrote, and a change to it during the build is built next, as for any file.
/// The site's lock file changed while nothing is being built is compared as any file too, and built (`cargo update`).
/// Changed by hand during a build, it is not told apart from Cargo's own writing, and waits for the next change.
fn lock_written_by_build(seen: &mut BTreeMap<PathBuf, (Option<std::time::SystemTime>, u64)>, after: &BTreeMap<PathBuf, (Option<std::time::SystemTime>, u64)>, lock: &Path) {
    for (path, state) in after {
        // Compared by the real path: a root may be spelled another way than the site folder (`.`, a link, --watch)
        if path.file_name().is_some_and(|name| name == "Cargo.lock") && seen.get(path) != Some(state) && fs::canonicalize(path).is_ok_and(|real| real == lock) {
            seen.insert(path.clone(), *state);
        }
    }
}

/// Whether a file or folder of this name is looked at by [`snapshot`] wherever it is (`build` and `target` are left out
/// only directly under a root: deeper, they are folders of the site like any other).
fn watched(name: &str) -> bool {
    // Dot names are left out, except the local secrets file and the folder of public/ that holds files such as security.txt
    if name == VARS_FILE || name == ".well-known" {
        return true;
    }
    !(name.starts_with('.') || matches!(name, "node_modules" | "4913") || name.ends_with('~') || name.ends_with(".swp") || name.ends_with(".swx") || name.ends_with(".tmp"))
}

/// The files that differ between two snapshots (added, removed, or changed).
fn changed_between(before: &BTreeMap<PathBuf, (Option<std::time::SystemTime>, u64)>, after: &BTreeMap<PathBuf, (Option<std::time::SystemTime>, u64)>) -> Vec<PathBuf> {
    let mut names: Vec<PathBuf> = after.iter().filter(|(path, what)| before.get(*path) != Some(what)).map(|(path, _)| path.clone()).collect();
    names.extend(before.keys().filter(|path| !after.contains_key(*path)).cloned());
    names
}

/// Bounded wait while idle in the OS watcher loop so signal handling and child-exit checks stay responsive.
const WATCH_POLL_TICK: Duration = Duration::from_millis(50);
/// Quiet-period debounce window for coalescing editor write bursts after an OS filesystem event.
const WATCH_DEBOUNCE: Duration = Duration::from_millis(75);
/// Window after a `Launched::Same` build during which delayed OS events still count toward the 3-build loop guard.
const SAME_BUILD_EVENT_WINDOW: Duration = Duration::from_millis(200);

/// Content fingerprint of a single file (byte length + BLAKE3 hash), used to tell whether `Cargo.lock`
/// is still in the state left by the last build without walking the project tree.
type FileFingerprint = (u64, [u8; 32]);

fn file_fingerprint(path: &Path) -> Option<FileFingerprint> {
    let bytes = fs::read(path).ok()?;
    let hash = blake3::hash(&bytes);
    Some((bytes.len() as u64, *hash.as_bytes()))
}

/// Maps a watched directory (canonical path) back to its logical path under a root,
/// and records whether it is a top-level root (where `build` and `target` are ignored)
/// or a single-file root (`--watch path/to/file`).
struct WatchMapping {
    canonical: PathBuf,
    logical: PathBuf,
    top: bool,
    /// When `Some`, only this exact file name inside `canonical` is watched (for single-file `--watch` roots).
    only_file: Option<OsString>,
}

/// Snapshot taken around a build to detect whether the build wrote `Cargo.lock`.
struct BuildGuard {
    lock_before: Option<FileFingerprint>,
}

/// Cross-platform OS filesystem watcher backed by `notify`, with cycle-safe symlink tracking,
/// path filtering matching [`watched`], quiet-period debouncing, and `Cargo.lock` self-write suppression.
struct OsWatcher {
    watcher: RecommendedWatcher,
    rx: mpsc::Receiver<notify::Result<NotifyEvent>>,
    mappings: Vec<WatchMapping>,
    watched_dirs: BTreeSet<PathBuf>,
    lock_path: PathBuf,
    suppressed_lock: Option<FileFingerprint>,
    pending: BTreeSet<PathBuf>,
    same_again: usize,
    last_same_finished: Option<Instant>,
    debounce: Duration,
}

impl OsWatcher {
    fn new(roots: &[PathBuf], site_dir: &Path) -> Result<Self, String> {
        Self::with_debounce(roots, site_dir, WATCH_DEBOUNCE)
    }

    fn with_debounce(roots: &[PathBuf], site_dir: &Path, debounce: Duration) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let watcher = RecommendedWatcher::new(tx, NotifyConfig::default()).map_err(|e| e.to_string())?;
        let mut this = Self {
            watcher,
            rx,
            mappings: Vec::new(),
            watched_dirs: BTreeSet::new(),
            lock_path: build_lock(site_dir),
            suppressed_lock: None,
            pending: BTreeSet::new(),
            same_again: 0,
            last_same_finished: None,
            debounce,
        };
        for root in roots {
            let meta = fs::metadata(root).map_err(|e| format!("{}: {e}", root.display()))?;
            if meta.is_file() {
                this.register_file_root(root)?;
            } else if meta.is_dir() {
                this.register_dir_root(root)?;
            }
        }
        Ok(this)
    }

    fn register_file_root(&mut self, root: &Path) -> Result<(), String> {
        let canonical_file = fs::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
        let Some(parent) = canonical_file.parent() else {
            return Err(format!("{}: no parent directory", root.display()));
        };
        let Some(file_name) = canonical_file.file_name() else {
            return Err(format!("{}: no file name", root.display()));
        };
        let logical_parent = root.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new(".")).to_path_buf();
        if self.watched_dirs.insert(parent.to_path_buf()) {
            self.watcher.watch(parent, RecursiveMode::NonRecursive).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        self.mappings.push(WatchMapping {
            canonical: parent.to_path_buf(),
            logical: logical_parent,
            top: false,
            only_file: Some(file_name.to_os_string()),
        });
        Ok(())
    }

    fn register_dir_root(&mut self, root: &Path) -> Result<(), String> {
        let canonical = fs::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
        self.mappings.push(WatchMapping {
            canonical: canonical.clone(),
            logical: root.to_path_buf(),
            top: true,
            only_file: None,
        });
        self.register_dir_tree(root, root, true, None)
    }

    /// Registers OS watches on `dir` and its watched subdirectories, following symlinked directories
    /// without cycles. On Linux (`inotify`), each watched directory is registered non-recursively so
    /// ignored directories like `target/`, `build/`, `.git/`, `.hermet/`, and `node_modules/` never
    /// consume watch descriptors. On macOS/Windows, roots and symlink targets are watched recursively.
    fn register_dir_tree(&mut self, dir: &Path, logical: &Path, top: bool, mut collect_files: Option<&mut BTreeSet<PathBuf>>) -> Result<(), String> {
        let canonical = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        if !self.watched_dirs.insert(canonical.clone()) {
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        let mode = RecursiveMode::NonRecursive;
        #[cfg(not(target_os = "linux"))]
        let mode = RecursiveMode::Recursive;
        self.watcher.watch(&canonical, mode).map_err(|e| format!("{}: {e}", canonical.display()))?;

        let Ok(entries) = fs::read_dir(dir) else { return Ok(()) };
        for entry in entries.flatten() {
            let name_os = entry.file_name();
            let name = name_os.to_string_lossy();
            if !watched(&name) || (top && matches!(&*name, "build" | "target")) {
                continue;
            }
            let entry_path = entry.path();
            let is_symlink = entry.file_type().is_ok_and(|t| t.is_symlink());
            let Ok(meta) = fs::metadata(&entry_path) else { continue };
            let child_logical = logical.join(&name_os);
            if meta.is_dir() {
                if is_symlink {
                    let target_canonical = fs::canonicalize(&entry_path).unwrap_or_else(|_| entry_path.clone());
                    self.mappings.push(WatchMapping {
                        canonical: target_canonical,
                        logical: child_logical.clone(),
                        top: false,
                        only_file: None,
                    });
                }
                #[cfg(target_os = "linux")]
                {
                    self.register_dir_tree(&entry_path, &child_logical, false, collect_files.as_deref_mut())?;
                }
                #[cfg(not(target_os = "linux"))]
                {
                    if is_symlink {
                        self.register_dir_tree(&entry_path, &child_logical, false, collect_files.as_deref_mut())?;
                    } else {
                        self.scan_symlinks(&entry_path, &child_logical, collect_files.as_deref_mut())?;
                    }
                }
            } else if meta.is_file() {
                if let Some(files) = collect_files.as_deref_mut() {
                    files.insert(child_logical);
                }
            }
        }
        Ok(())
    }

    #[cfg(not(target_os = "linux"))]
    fn scan_symlinks(&mut self, dir: &Path, logical: &Path, mut collect_files: Option<&mut BTreeSet<PathBuf>>) -> Result<(), String> {
        let canonical = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        if !self.watched_dirs.insert(canonical) {
            return Ok(());
        }
        let Ok(entries) = fs::read_dir(dir) else { return Ok(()) };
        for entry in entries.flatten() {
            let name_os = entry.file_name();
            let name = name_os.to_string_lossy();
            if !watched(&name) {
                continue;
            }
            let entry_path = entry.path();
            let is_symlink = entry.file_type().is_ok_and(|t| t.is_symlink());
            let Ok(meta) = fs::metadata(&entry_path) else { continue };
            let child_logical = logical.join(&name_os);
            if meta.is_dir() {
                if is_symlink {
                    let target_canonical = fs::canonicalize(&entry_path).unwrap_or_else(|_| entry_path.clone());
                    self.mappings.push(WatchMapping {
                        canonical: target_canonical,
                        logical: child_logical.clone(),
                        top: false,
                        only_file: None,
                    });
                    self.register_dir_tree(&entry_path, &child_logical, false, collect_files.as_deref_mut())?;
                } else {
                    self.scan_symlinks(&entry_path, &child_logical, collect_files.as_deref_mut())?;
                }
            } else if meta.is_file() {
                if let Some(files) = collect_files.as_deref_mut() {
                    files.insert(child_logical);
                }
            }
        }
        Ok(())
    }

    /// Maps an OS event path to its logical path if it passes the [`watched`] and top-level `build`/`target` rules.
    fn map_watched_path(&self, raw_path: &Path) -> Option<PathBuf> {
        // Resolve the path as much as possible (even if the file itself was just deleted, its parent may exist).
        let resolved = fs::canonicalize(raw_path)
            .ok()
            .or_else(|| {
                let parent = raw_path.parent()?;
                let name = raw_path.file_name()?;
                fs::canonicalize(parent).ok().map(|p| p.join(name))
            })
            .unwrap_or_else(|| raw_path.to_path_buf());

        let mut best: Option<(usize, PathBuf)> = None;
        for mapping in &self.mappings {
            let rel = match resolved.strip_prefix(&mapping.canonical).or_else(|_| raw_path.strip_prefix(&mapping.logical)) {
                Ok(rel) => rel,
                Err(_) => continue,
            };
            if let Some(only) = &mapping.only_file {
                let mut comps = rel.components();
                match (comps.next(), comps.next()) {
                    (Some(Component::Normal(name)), None) if name == only.as_os_str() => {
                        let depth = mapping.canonical.as_os_str().len() + 1;
                        if best.as_ref().is_none_or(|(d, _)| depth > *d) {
                            best = Some((depth, mapping.logical.join(rel)));
                        }
                    }
                    _ => {}
                }
                continue;
            }
            if rel.as_os_str().is_empty() {
                continue;
            }
            let mut ok = true;
            for (idx, comp) in rel.components().enumerate() {
                let Component::Normal(part) = comp else {
                    ok = false;
                    break;
                };
                let name = part.to_string_lossy();
                if !watched(&name) || (mapping.top && idx == 0 && matches!(&*name, "build" | "target")) {
                    ok = false;
                    break;
                }
            }
            if ok {
                let depth = mapping.canonical.as_os_str().len();
                if best.as_ref().is_none_or(|(d, _)| depth > *d) {
                    best = Some((depth, mapping.logical.join(rel)));
                }
            }
        }
        best.map(|(_, path)| path)
    }

    fn is_suppressed_lock(&mut self, path: &Path) -> bool {
        let Some(expected) = self.suppressed_lock else {
            return false;
        };
        if path.file_name().is_none_or(|name| name != "Cargo.lock") {
            return false;
        }
        let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if canonical != self.lock_path {
            return false;
        }
        if file_fingerprint(&self.lock_path) == Some(expected) {
            true
        } else {
            self.suppressed_lock = None;
            false
        }
    }

    fn handle_event(&mut self, event: NotifyEvent, out: &mut BTreeSet<PathBuf>) {
        if !is_relevant_event_kind(&event.kind) {
            return;
        }
        let is_create_or_rename = matches!(event.kind, EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_)));
        let is_non_rename_modify = matches!(event.kind, EventKind::Modify(kind) if !matches!(kind, ModifyKind::Name(_)));

        for path in event.paths {
            let Some(logical) = self.map_watched_path(&path) else {
                continue;
            };
            let is_dir = fs::metadata(&path).is_ok_and(|m| m.is_dir());
            if is_dir {
                if is_create_or_rename {
                    let is_symlink = fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink());
                    if is_symlink {
                        let target_canonical = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
                        self.mappings.push(WatchMapping {
                            canonical: target_canonical,
                            logical: logical.clone(),
                            top: false,
                            only_file: None,
                        });
                    }
                    let _ = self.register_dir_tree(&path, &logical, false, Some(out));
                } else if is_non_rename_modify {
                    // Ignore directory-only Modify events (for example, an ignored temp file touched inside a watched folder)
                    continue;
                }
                continue;
            }
            if self.is_suppressed_lock(&path) {
                continue;
            }
            out.insert(logical);
        }
    }

    fn drain_available(&mut self, out: &mut BTreeSet<PathBuf>) {
        while let Ok(res) = self.rx.try_recv() {
            if let Ok(event) = res {
                self.handle_event(event, out);
            }
        }
    }

    fn before_build(&self) -> BuildGuard {
        BuildGuard { lock_before: file_fingerprint(&self.lock_path) }
    }

    fn update_lock_suppression(&mut self, guard: BuildGuard) {
        let lock_after = file_fingerprint(&self.lock_path);
        if lock_after != guard.lock_before {
            self.suppressed_lock = lock_after;
        } else if lock_after.is_none() {
            self.suppressed_lock = None;
        }
    }

    fn after_first_build(&mut self, guard: BuildGuard) {
        self.update_lock_suppression(guard);
        let mut during = BTreeSet::new();
        self.drain_available(&mut during);
        self.pending.extend(during);
    }

    fn after_build(&mut self, guard: BuildGuard, outcome: Launched) {
        self.update_lock_suppression(guard);
        let mut during = BTreeSet::new();
        self.drain_available(&mut during);
        if outcome == Launched::Same {
            self.last_same_finished = Some(Instant::now());
            if !during.is_empty() {
                self.same_again += 1;
                if self.same_again >= 3 {
                    let wrote: Vec<PathBuf> = during.into_iter().collect();
                    println!(
                        "  {} changed during each of the last 3 builds, and each build was the same as what is served: not built again for that",
                        wrote.iter().take(5).map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
                    );
                    self.same_again = 0;
                    self.last_same_finished = None;
                    return;
                }
                self.pending.extend(during);
            }
        } else {
            self.same_again = 0;
            self.last_same_finished = None;
            self.pending.extend(during);
        }
    }

    fn wait_changes(&mut self, timeout: Duration, is_stopping: impl Fn() -> bool) -> Option<Vec<PathBuf>> {
        let mut changed = std::mem::take(&mut self.pending);
        if changed.is_empty() {
            let deadline = Instant::now() + timeout;
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() || is_stopping() {
                    return None;
                }
                match self.rx.recv_timeout(remaining) {
                    Ok(Ok(event)) => {
                        self.handle_event(event, &mut changed);
                        if !changed.is_empty() {
                            break;
                        }
                    }
                    Ok(Err(_)) => continue,
                    Err(mpsc::RecvTimeoutError::Timeout) | Err(mpsc::RecvTimeoutError::Disconnected) => return None,
                }
            }
            // If an event arrived right after a Launched::Same build (slight OS delivery delay), apply the 3-build loop guard
            if let Some(finished) = self.last_same_finished.take() {
                if finished.elapsed() <= SAME_BUILD_EVENT_WINDOW {
                    self.same_again += 1;
                    if self.same_again >= 3 {
                        let wrote: Vec<PathBuf> = changed.into_iter().collect();
                        println!(
                            "  {} changed during each of the last 3 builds, and each build was the same as what is served: not built again for that",
                            wrote.iter().take(5).map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
                        );
                        self.same_again = 0;
                        return None;
                    }
                } else {
                    self.same_again = 0;
                }
            }
        }
        // Debounce editor write bursts: wait until events go quiet for `self.debounce`
        let mut quiet_until = Instant::now() + self.debounce;
        while !is_stopping() {
            let remaining = quiet_until.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            match self.rx.recv_timeout(remaining.min(WATCH_POLL_TICK)) {
                Ok(Ok(event)) => {
                    let mut batch = BTreeSet::new();
                    self.handle_event(event, &mut batch);
                    if !batch.is_empty() {
                        changed.extend(batch);
                        quiet_until = Instant::now() + self.debounce;
                    }
                }
                Ok(Err(_)) => continue,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if Instant::now() >= quiet_until {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        if changed.is_empty() { None } else { Some(changed.into_iter().collect()) }
    }
}

fn is_relevant_event_kind(kind: &EventKind) -> bool {
    match kind {
        EventKind::Access(_) => false,
        EventKind::Create(_) | EventKind::Remove(_) | EventKind::Any | EventKind::Other => true,
        EventKind::Modify(ModifyKind::Metadata(MetadataKind::WriteTime | MetadataKind::Any | MetadataKind::Other)) => true,
        EventKind::Modify(ModifyKind::Metadata(_)) => false,
        EventKind::Modify(_) => true,
    }
}

/// Polling fallback used when OS filesystem watch initialization or registration fails.
struct PollWatcher {
    roots: Vec<PathBuf>,
    site_dir: PathBuf,
    seen: BTreeMap<PathBuf, (Option<std::time::SystemTime>, u64)>,
    same_again: usize,
}

impl PollWatcher {
    fn new(roots: &[PathBuf], site_dir: &Path) -> Self {
        Self {
            roots: roots.to_vec(),
            site_dir: site_dir.to_path_buf(),
            seen: snapshot(roots),
            same_again: 0,
        }
    }

    fn after_first_build(&mut self) {
        lock_written_by_build(&mut self.seen, &snapshot(&self.roots), &build_lock(&self.site_dir));
    }

    fn after_build(&mut self, outcome: Launched) {
        let after = snapshot(&self.roots);
        lock_written_by_build(&mut self.seen, &after, &build_lock(&self.site_dir));
        if after != self.seen && outcome == Launched::Same {
            self.same_again += 1;
            if self.same_again >= 3 {
                let wrote = changed_between(&self.seen, &after);
                println!(
                    "  {} changed during each of the last 3 builds, and each build was the same as what is served: not built again for that",
                    wrote.iter().take(5).map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
                );
                self.seen = after;
                self.same_again = 0;
            }
        } else {
            self.same_again = 0;
        }
    }

    fn wait_changes(&mut self, is_stopping: impl Fn() -> bool) -> Option<Vec<PathBuf>> {
        std::thread::sleep(Duration::from_millis(400));
        let mut now = snapshot(&self.roots);
        if now == self.seen {
            return None;
        }
        // Wait until an editor or a checkout has finished writing: two looks in a row that agree
        while !is_stopping() {
            std::thread::sleep(Duration::from_millis(200));
            let again = snapshot(&self.roots);
            if again == now {
                break;
            }
            now = again;
        }
        if is_stopping() {
            return None;
        }
        let changed = changed_between(&self.seen, &now);
        self.seen = now;
        Some(changed)
    }
}

enum FileWatcher {
    Os(OsWatcher),
    Poll(PollWatcher),
}

impl FileWatcher {
    fn start(roots: &[PathBuf], site_dir: &Path) -> Self {
        match OsWatcher::new(roots, site_dir) {
            Ok(os) => Self::Os(os),
            Err(err) => {
                println!("  Note: OS file watcher unavailable ({err}); falling back to polling");
                Self::Poll(PollWatcher::new(roots, site_dir))
            }
        }
    }

    fn before_build(&mut self) -> BuildGuard {
        match self {
            Self::Os(os) => os.before_build(),
            Self::Poll(_) => BuildGuard { lock_before: None },
        }
    }

    fn after_first_build(&mut self, guard: BuildGuard) {
        match self {
            Self::Os(os) => os.after_first_build(guard),
            Self::Poll(poll) => poll.after_first_build(),
        }
    }

    fn after_build(&mut self, guard: BuildGuard, outcome: Launched) {
        match self {
            Self::Os(os) => os.after_build(guard, outcome),
            Self::Poll(poll) => poll.after_build(outcome),
        }
    }

    fn wait_changes(&mut self, timeout: Duration, is_stopping: impl Fn() -> bool) -> Option<Vec<PathBuf>> {
        match self {
            Self::Os(os) => os.wait_changes(timeout, is_stopping),
            Self::Poll(poll) => poll.wait_changes(is_stopping),
        }
    }
}

/// Statistics from staging `.hermet/public` into `.hermet/dev/<mode>/public.next`.
#[derive(Debug, Default, PartialEq, Eq)]
struct StageStats {
    hardlinked: usize,
    copied: usize,
    bytes_copied: u64,
}

/// Stages public files into `staged` (`public.next`): unchanged files (matching BLAKE3 hash in `served_hashes`)
/// are hardlinked from the currently served `served` directory (`.hermet/dev/<mode>/public`) rather than copied,
/// falling back to `fs::copy` from `from` (`.hermet/public`) automatically if `hard_link` fails.
/// Never hardlinks from `from` (`.hermet/public`) so subsequent builds cannot mutate served files in place.
fn stage_public(from: &Path, served: &Path, staged: &Path, entries: &[(&str, &str)], served_hashes: &BTreeMap<String, String>) -> Result<StageStats, String> {
    stage_public_with(from, served, staged, entries, served_hashes, |src, dst| fs::hard_link(src, dst))
}

fn stage_public_with(
    from: &Path,
    served: &Path,
    staged: &Path,
    entries: &[(&str, &str)],
    served_hashes: &BTreeMap<String, String>,
    hard_link: impl Fn(&Path, &Path) -> std::io::Result<()>,
) -> Result<StageStats, String> {
    let io = |what: String| move |e: std::io::Error| format!("{what} ({e})");
    if staged.exists() {
        fs::remove_dir_all(staged).map_err(io(format!("cannot remove {}", staged.display())))?;
    }
    fs::create_dir_all(staged).map_err(io(format!("cannot create {}", staged.display())))?;
    let mut created_dirs: HashSet<PathBuf> = HashSet::new();
    created_dirs.insert(staged.to_path_buf());
    let mut stats = StageStats::default();
    for (path, hash) in entries {
        let to = staged.join(path);
        if let Some(parent) = to.parent() {
            if created_dirs.insert(parent.to_path_buf()) {
                fs::create_dir_all(parent).map_err(io(format!("cannot create the folder of {}", to.display())))?;
            }
        }
        if served_hashes.get(*path).map(String::as_str) == Some(*hash) && hard_link(&served.join(path), &to).is_ok() {
            stats.hardlinked += 1;
            continue;
        }
        let bytes = fs::copy(from.join(path), &to).map_err(io(format!("cannot copy {path} from {PUBLIC_DIR}")))?;
        stats.copied += 1;
        stats.bytes_copied += bytes;
    }
    Ok(stats)
}

/// How a [`launch`] ended.
#[derive(Clone, Copy, PartialEq)]
enum Launched {
    /// A new workerd serves the build
    New,
    /// The build is the one already served: nothing was restarted
    Same,
    /// It stopped, with its reason printed
    No,
}

/// One build and start: what `hermet dev` does once at start, and again for each change while watching. A version in `live` is served until the new build has passed; it is stopped
/// just before the new one starts, and `live` is the new one when this returns `Launched::New`.
fn launch(site: &Site, fresh: bool, live: &mut Option<Live>) -> Result<Launched, String> {
    let (env, dir, port, no_build) = (&site.env, &site.dir, site.port, site.no_build);
    // Local secret values are read first: a line that cannot be read stops before anything is built
    let vars_file = dir.join(VARS_FILE);
    let local = match fs::read_to_string(&vars_file) {
        Ok(found) => parse_vars(&found)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(format!("cannot read {} ({e})", vars_file.display())),
    };
    let local_names: Vec<&str> = local.iter().map(|(n, _)| n.as_str()).collect();
    let Some(Built { me, mode, modules, main_module, public }) = deploy::built_for_dev(&dir, env.as_deref(), no_build, |me, mode| unsupported(me, mode, &local_names))? else {
        return Ok(Launched::No);
    };
    const STOPPED: &str = "Nothing was started";
    // Told to stop while this was built (the build takes long, and the stop has already reached the workerd served
    // until now): nothing new is started
    if stopping() {
        return Ok(Launched::No);
    }
    // What this build is, for telling it from the one served now: the build record (configuration, Worker files,
    // public files), the local secret values, and the migration files
    let signature = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        let record = crate::record::Record::of(&mode, &me, &modules, public.as_ref().map(|(entries, headers, redirects)| (entries.as_slice(), headers.as_deref(), redirects.as_deref())));
        format!("{record:?}").hash(&mut hasher);
        local.hash(&mut hasher);
        for (file, _) in snapshot(&[dir.join("db").join("migrations")]) {
            file.hash(&mut hasher);
            fs::read(&file).unwrap_or_default().hash(&mut hasher);
        }
        hasher.finish()
    };
    if live.as_ref().is_some_and(|running| running.signature == signature) {
        println!("Built: the same as what is served now (nothing a visitor or the Worker sees changed). It keeps running");
        return Ok(Launched::Same);
    }

    // Bindings: vars from cloudflare.rs, then .dev.vars (a name in both takes the local value)
    let mut text: Vec<(String, String)> = Vec::new();
    let mut json: Vec<(String, String)> = Vec::new();
    if let Some(vars) = me.table.get("vars").and_then(|v| v.as_table()) {
        for (name, value) in vars {
            match value.as_str() {
                Some(s) => text.push((name.clone(), s.to_string())),
                None => json.push((name.clone(), target::to_json(value))),
            }
        }
    }
    for (name, value) in &local {
        text.retain(|(n, _)| n != name);
        json.retain(|(n, _)| n != name);
        text.push((name.clone(), value.clone()));
    }
    let (d1_names, kv_names, r2_names) = (bound(&me, "d1_databases"), bound(&me, "kv_namespaces"), bound(&me, "r2_buckets"));
    let email = email_bound(&me);
    let ratelimit = ratelimit_bound(&me);
    let (queues, consumers) = (me.queue_producers(), me.queue_consumer_settings());
    let (classes, objects) = (me.durable_object_classes(), me.durable_object_bindings());

    let bin = match workerd::binary() {
        Ok(bin) => bin,
        Err(why) => {
            println!("Failed: {why}. {STOPPED}");
            return Ok(Launched::No);
        }
    };

    // What can still be wrong with this build is found before the version served until now is stopped: a mistake in
    // _headers, say, leaves that one in place
    let io = |what: String| move |e: std::io::Error| format!("{what} ({e})");
    let redirects_text = public.as_ref().and_then(|(_, _, redirects)| redirects.clone());
    let crons: Vec<String> = me.crons()?;
    let public = match &public {
        Some((entries, headers, _)) => {
            let rules = parse_headers(headers.as_deref().unwrap_or(""))?;
            let absolute = crate::canonical(&dir.join(PUBLIC_DIR)).map_err(io(format!("cannot open {PUBLIC_DIR}")))?;
            let entry_hashes: Vec<(&str, &str)> = entries.iter().map(|e| (e.path.trim_start_matches('/'), e.hash.as_str())).collect();
            let served_map: BTreeMap<String, String> = entry_hashes.iter().map(|(p, h)| ((*p).to_string(), (*h).to_string())).collect();
            Some((absolute, entry_hashes, served_map, files_json(entries), headers_json(&rules)))
        }
        None => None,
    };
    // The folder workerd runs in
    let folder = dir.join(".hermet").join("dev").join(&mode);
    let served = folder.join("public");
    // The public files are served from a copy of this build's: the next build rewrites .hermet/public while this
    // version still answers (static generation takes its pages away first), and that must not show through. Unchanged
    // files are hardlinked from the currently served `public` directory into `public.next` (never from `.hermet/public`),
    // while new or modified files are copied from `.hermet/public`. The currently served directory is left untouched
    // until `stage` succeeds and its workerd has stopped.
    let staged = folder.join("public.next");
    let stage = |prev_hashes: &BTreeMap<String, String>| -> Result<(), String> {
        let Some((from, entry_hashes, _, _, _)) = &public else {
            if staged.exists() {
                fs::remove_dir_all(&staged).map_err(io(format!("cannot remove {}", staged.display())))?;
            }
            return Ok(());
        };
        stage_public(from, &served, &staged, entry_hashes, prev_hashes)?;
        Ok(())
    };
    // While a version is served, staging happens before that one is stopped: the time it takes is not time without
    // an answer, and a failure (a full disk, say) leaves that version in place. (At the first start staging happens
    // further down, once --fresh has emptied the folder.)
    if let Some(running) = live.as_ref() {
        stage(&running.served_public)?;
    }
    // A new build takes the place of the version served until now: that one is stopped first (same port, same storage)
    let replacing = live.is_some();
    if let Some(old) = live.take() {
        old.stop();
    }
    // The port must be free now: a server already on it would answer in this one's place
    if TcpListener::bind(("127.0.0.1", port)).is_err() {
        println!("Failed: port {port} on 127.0.0.1 is in use (another hermet dev?). Stop what holds it or pass --port. {STOPPED}");
        return Ok(Launched::No);
    }
    let admin_port = TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr()).map_err(|e| format!("cannot find a free local port ({e})"))?.port();

    // One hermet dev per mode: a second one would run in the same folder, on the same storage, and take away the
    // first one's admin.json (--fresh would empty the storage under it)
    if let Some(port) = running(&folder.join(ADMIN_FILE)) {
        println!("Failed: a hermet dev is already running for mode {mode} here (its admin port is {port}). Stop it first, or run the other one with another --mode. {STOPPED}");
        return Ok(Launched::No);
    }
    if fresh && folder.exists() {
        fs::remove_dir_all(&folder).map_err(io(format!("cannot remove {}", folder.display())))?;
    }
    let worker = folder.join("worker");
    if worker.exists() {
        fs::remove_dir_all(&worker).map_err(io(format!("cannot remove {}", worker.display())))?;
    }
    fs::create_dir_all(folder.join("state")).map_err(io(format!("cannot create {}", folder.display())))?;
    // The session key: the local one, as the Worker's first key (`.dev.vars` cannot name it; `unsupported` says so)
    text.push((hermet_syntax::session_key_name(1), local_session_key(&folder.join("state"))?));
    // Where the email stand-in keeps what the site sends (one folder per binding, made by the first message)
    if !email.is_empty() {
        fs::create_dir_all(folder.join("mail")).map_err(io(format!("cannot create {}", folder.join("mail").display())))?;
    }
    // The folder holds the token and local secret values: on Unix only this user may enter it
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).map_err(io(format!("cannot set the permissions of {}", folder.display())))?;
    }
    for (name, module) in &modules {
        let path = worker.join(name);
        fs::create_dir_all(path.parent().unwrap_or(&worker)).map_err(io(format!("cannot create the folder of {}", path.display())))?;
        fs::write(&path, &module.bytes).map_err(io(format!("cannot write {}", path.display())))?;
    }
    // The staged public files take the place of the ones from before, whose workerd has stopped
    if !replacing {
        stage(&BTreeMap::new())?;
    }
    if served.exists() {
        fs::remove_dir_all(&served).map_err(io(format!("cannot remove {}", served.display())))?;
    }
    let (served_public, public) = match public {
        Some((_, _, served_map, files, headers)) => {
            fs::rename(&staged, &served).map_err(io(format!("cannot move {} to {}", staged.display(), served.display())))?;
            let served = crate::canonical(&served).map_err(io(format!("cannot open {}", served.display())))?;
            (served_map, Some((served.to_string_lossy().into_owned(), files, headers)))
        }
        None => (BTreeMap::new(), None),
    };
    let files: [(&str, String); 11] =
        [("access.js", ACCESS_JS.to_string()), ("queue.js", QUEUE_JS.to_string()), ("ratelimit.js", RATELIMIT_JS.to_string()), ("email.js", EMAIL_JS.to_string()), ("email_message.js", EMAIL_MESSAGE_JS.to_string()), ("entry.js", entry_js(&main_module)), ("front.js", FRONT_JS.to_string()), ("d1.js", D1_JS.to_string()), ("kv.js", KV_JS.to_string()), ("r2.js", R2_JS.to_string()), ("admin.js", ADMIN_JS.to_string())];
    for (name, content) in &files {
        fs::write(folder.join(name), content).map_err(io(format!("cannot write {}", folder.join(name).display())))?;
    }
    let token = token();
    let plan = Plan {
        port,
        admin_port,
        token: token.clone(),
        compatibility_date: me.table.get("compatibility_date").and_then(|v| v.as_str()).ok_or("compatibility_date is not set")?.to_string(),
        compatibility_flags: me.table.get("compatibility_flags").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|f| f.as_str().map(str::to_string)).collect()).unwrap_or_default(),
        modules: modules.keys().cloned().collect(),
        text,
        json,
        d1: d1_names.clone(),
        kv: kv_names.clone(),
        r2: r2_names.clone(),
        email: email.clone(),
        ratelimit: ratelimit.clone(),
        public,
        redirects: redirects_text.clone().unwrap_or_default(),
        hosts: site.hosts.clone(),
        access_email: site.access_email.clone(),
        crons: crons.clone(),
        queues: queues.clone(),
        consumers: consumers.clone(),
        classes: classes.iter().filter_map(|c| match &c.state { target::ObjectClassState::Live { storage } => Some((c.name.clone(), storage == "sqlite")), _ => None }).collect(),
        objects: objects.clone(),
    };
    write_private(&folder.join("config.capnp"), &config(&plan)?).map_err(io(format!("cannot write {}", folder.join("config.capnp").display())))?;
    // For hermet dev d1, kv, r2 and cron: where this run's admin door is. One left by a run that was killed is
    // removed now; this run's is written once the site is ready, and removed however this run ends
    let admin_file = AdminFile(folder.join(ADMIN_FILE));
    let _ = fs::remove_file(&admin_file.0);
    let admin_text = format!("{{\"port\":{admin_port},\"token\":{},\"pid\":{}}}\n", json_string(&plan.token), std::process::id());

    let mut child = start(&bin, &folder)?;
    let admin = Admin {
        // The wait is set per request (post, post_within)
        client: reqwest::blocking::Client::builder().no_proxy().build().map_err(|e| format!("failed to set up the HTTP client: {e}"))?,
        base: format!("http://127.0.0.1:{admin_port}"),
        token,
    };
    let stop = |child: &mut Child, why: String| {
        // Before it is waited for: a stop signal must not be passed on to a process id that is no longer this one's
        forget_child();
        let _ = child.kill();
        let _ = child.wait();
        println!("Failed: {why}. The local server was stopped");
        Ok(Launched::No)
    };
    // Up when the admin door answers (any answer: this request names no database)
    let began = Instant::now();
    // Each try gives up after 2 seconds: a port that takes the connection and never answers must not outlast the 30
    while admin.post_within("/", String::new(), Duration::from_secs(2)).is_err() {
        if let Some(status) = child.try_wait().map_err(|e| format!("cannot watch workerd ({e})"))? {
            forget_child();
            println!("Failed: workerd stopped while starting ({status}); its message is above");
            return Ok(Launched::No);
        }
        if began.elapsed() > Duration::from_secs(30) {
            return stop(&mut child, "workerd did not answer within 30 seconds".to_string());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut lines: BTreeMap<&str, String> = BTreeMap::new();
    for binding in &d1_names {
        let from = dir.join("db").join("migrations").join(binding);
        let note = if from.is_dir() {
            match migrate(&admin, binding, &from) {
                Ok((now, before)) => format!("{now} migration file(s) applied now, {before} before"),
                Err(why) => return stop(&mut child, format!("migrating the local {binding} from {} ({why}). hermet dev --fresh starts again from empty storage", from.display())),
            }
        } else {
            format!("no folder db/migrations/{binding}: no tables were made")
        };
        lines.insert(binding, note);
    }
    // Until now the front answered 503: no request reached the site (or its cache stand-in) while the tables were made
    // What the front made of _redirects comes back with the answer
    let redirect_note: Option<Json> = match admin.post_within("/ready", String::new(), SHORT_WAIT) {
        Ok((200, text)) => Json::parse(&text),
        Ok((status, text)) => return stop(&mut child, format!("the local server did not take the ready signal ({status} {})", text.trim())),
        Err(why) => return stop(&mut child, format!("the local server did not take the ready signal ({why})")),
    };
    // Only now can hermet dev d1, kv, r2 and cron find this run: not while the tables were being made
    if let Err(e) = write_private(&admin_file.0, &admin_text) {
        return stop(&mut child, format!("cannot write {} ({e})", admin_file.0.display()));
    }
    println!("Ready: http://127.0.0.1:{port} (mode {mode}; local only, nothing is sent to Cloudflare; Ctrl-C stops it)");
    for binding in &d1_names {
        println!("  D1 {binding}: local ({})", lines[binding.as_str()]);
    }
    for binding in &kv_names {
        println!("  KV {binding}: local");
    }
    for binding in &r2_names {
        println!("  R2 {binding}: local");
    }
    for (binding, _) in &email {
        println!("  Email {binding}: not sent; each message is kept under {}", PathBuf::from(".hermet").join("dev").join(&mode).join("mail").join(binding).display());
    }
    for (binding, _) in &ratelimit {
        println!("  Rate Limiting {binding}: counted exactly here, in memory; Cloudflare counts approximately, and more calls than the limit can pass there");
    }
    for (binding, queue) in &queues {
        println!("  Queue {binding}: local ({queue}), kept in memory");
    }
    for (consumer, _) in &consumers {
        println!(
            "  Consumer {}: receives from {} here, without waiting (a batch starts at once, a retry is delivered again at once). Put a message in by hand with: hermet dev queue {} '<JSON>'",
            consumer.consumer, consumer.queue, consumer.consumer
        );
    }
    // The site's own classes. Hermet's two for WebSocket routes are said as the mode's state, below
    for (binding, class) in objects.iter().filter(|(_, class)| !target::is_websocket_class(class)) {
        println!("  Durable Object {binding}: local (the class {class}); its objects are kept with the storage below");
    }
    if let Some(line) = websockets_line(me.websockets) {
        println!("  {line}");
    }
    if let Some(line) = revocation_record_line(me.websockets, me.revocation_record()) {
        println!("  {line}");
    }
    // A rename or a deletion is Cloudflare's to carry out, at a deploy. Here the objects stay under the name they were made with
    for class in classes.iter().filter(|class| !target::is_websocket_class(&class.name)) {
        match &class.state {
            target::ObjectClassState::RenamedTo(to) => println!("  Durable Object class {} (renamed to {to}): not carried out here. Objects made here as {} stay under that name, and {to} starts without them", class.name, class.name),
            target::ObjectClassState::Deleted => println!("  Durable Object class {} (deleted): not carried out here. Objects made here as {} stay on the disk until --fresh", class.name, class.name),
            target::ObjectClassState::Live { .. } => {}
        }
    }
    if !local.is_empty() {
        println!("  {VARS_FILE}: {}", local.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(", "));
    }
    println!("  Storage: {} (--fresh empties it). The Shared Renderer's cache and purge are local stand-ins, kept in memory", PathBuf::from(".hermet").join("dev").join(&mode).join("state").display());
    if redirects_text.is_some() {
        let found = redirect_note.as_ref().and_then(|j| j.get("redirects"));
        let rules = found.and_then(|f| f.get("rules")).and_then(Json::number).map(|n| n as u64).unwrap_or(0);
        println!("  _redirects: {rules} rule(s), applied before public files and the site");
        for line in found.and_then(|f| f.get("invalid")).map(|i| i.list().to_vec()).unwrap_or_default() {
            println!("    left out: {}", line.str().unwrap_or_default());
        }
    }
    // _headers rules whose pattern cannot be made into a rule match nothing (as in Wrangler): said, not passed over
    for line in redirect_note.as_ref().and_then(|j| j.get("headers")).and_then(|h| h.get("invalid")).map(|i| i.list().to_vec()).unwrap_or_default() {
        println!("  _headers: left out: {}", line.str().unwrap_or_default());
    }
    let named: Vec<(String, String)> = redirect_note
        .as_ref()
        .and_then(|j| j.get("access"))
        .map(|list| list.list().iter().filter_map(|app| Some((app.get("team")?.str()?.to_string(), app.get("aud")?.str()?.to_string()))).collect())
        .unwrap_or_default();
    if let Some(line) = access_lines(&named, site.access_email.as_deref()) {
        println!("  {line}");
    }
    if !crons.is_empty() {
        println!("  Cron triggers are not fired on their schedule here. Run the scheduled job with: hermet dev cron{}", if crons.len() > 1 { " --cron \"<expression>\"" } else { "" });
    }
    *live = Some(Live { child, admin_file, signature, served_public });
    Ok(Launched::New)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watched_names() {
        for name in ["src", "static", "public", ".well-known", "Cargo.toml", "cloudflare.rs", "db", ".dev.vars", "content", "home.html", "build", "target"] {
            assert!(watched(name), "{name}");
        }
        for name in [".hermet", ".git", "node_modules", ".DS_Store", "home.html~", ".home.html.swp", "x.swp", "4913", "a.tmp"] {
            assert!(!watched(name), "{name}");
        }
    }

    /// The lock file a build writes or brings in step is not a change to build; another file saved during the build
    /// is, and so is a change to the lock file while nothing is built.
    #[test]
    fn the_lock_file_a_build_writes_is_not_a_change() {
        let root = std::env::temp_dir().join(format!("hermet-dev-lock-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("Cargo.toml"), "[package]\n\n[workspace]\n").unwrap();
        fs::write(root.join("src/lib.rs"), "").unwrap();
        assert_eq!(build_lock(&root), fs::canonicalize(&root).unwrap().join("Cargo.lock"));
        // A site without a lock file: the build writes it, and the owner saves a file meanwhile
        let mut seen = snapshot(&[root.clone()]);
        fs::write(root.join("Cargo.lock"), "version = 4\n").unwrap();
        fs::write(root.join("src/new.rs"), "").unwrap();
        let after = snapshot(&[root.clone()]);
        lock_written_by_build(&mut seen, &after, &build_lock(&root));
        assert_eq!(changed_between(&seen, &after), [root.join("src/new.rs")]);
        // A lock file that was there, brought in step by the build (another size): not a change either
        let mut seen = after;
        fs::write(root.join("Cargo.lock"), "version = 4\n# in step with Cargo.toml\n").unwrap();
        let after = snapshot(&[root.clone()]);
        lock_written_by_build(&mut seen, &after, &build_lock(&root));
        assert!(changed_between(&seen, &after).is_empty());
        // While nothing is built, the lock file changes (cargo update): the watcher compares it as any file
        fs::write(root.join("Cargo.lock"), "version = 4\n# updated\n").unwrap();
        assert_eq!(changed_between(&seen, &snapshot(&[root.clone()])), [root.join("Cargo.lock")]);
        // A lock file that is not the site's (another workspace under the site folder, or under a --watch path) was not
        // written by this build: changed during it, it stays a change to build
        let other = std::env::temp_dir().join(format!("hermet-dev-lock-other-{}", std::process::id()));
        let _ = fs::remove_dir_all(&other);
        fs::create_dir_all(&other).unwrap();
        fs::create_dir_all(root.join("tools")).unwrap();
        fs::write(root.join("tools/Cargo.toml"), "[package]\n\n[workspace]\n").unwrap();
        let roots = [root.clone(), other.clone()];
        let mut seen = snapshot(&roots);
        fs::write(root.join("tools/Cargo.lock"), "version = 4\n").unwrap();
        fs::write(other.join("Cargo.lock"), "version = 4\n").unwrap();
        let after = snapshot(&roots);
        lock_written_by_build(&mut seen, &after, &build_lock(&root));
        assert_eq!(changed_between(&seen, &after), [root.join("tools/Cargo.lock"), other.join("Cargo.lock")]);
        // A site that is a member of a workspace above it: the build's lock file is that workspace's, not one in the site
        fs::create_dir_all(root.join("sites/blog")).unwrap();
        fs::write(root.join("sites/blog/Cargo.toml"), "[package]\n").unwrap();
        assert_eq!(build_lock(&root.join("sites/blog")), fs::canonicalize(&root).unwrap().join("Cargo.lock"));
        let _ = fs::remove_dir_all(&other);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn snapshots() {
        let root = std::env::temp_dir().join(format!("hermet-watch-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = fs::remove_dir_all(&root);
        for dir in ["src/pages/build", "static/target", "src/node_modules", "target/debug", ".hermet/public", "build"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        for file in ["src/a.rs", "src/pages/build/index.html", "static/target/logo.svg", "src/node_modules/x.js", "Cargo.toml", ".dev.vars", "target/debug/x", ".hermet/public/index.html", "build/index.js", ".gitignore"] {
            fs::write(root.join(file), "1").unwrap();
        }
        let before = snapshot(&[root.clone()]);
        let names: Vec<String> = before.keys().map(|p| p.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/")).collect();
        // build and target are left out directly under the root only; node_modules and dot names everywhere
        assert_eq!(names, [".dev.vars", "Cargo.toml", "src/a.rs", "src/pages/build/index.html", "static/target/logo.svg"]);
        // A link to a folder is followed, and a link back up does not go round for ever
        #[cfg(unix)]
        {
            let outside = root.with_extension("outside");
            let _ = fs::remove_dir_all(&outside);
            fs::create_dir_all(&outside).unwrap();
            fs::write(outside.join("post.md"), "1").unwrap();
            std::os::unix::fs::symlink(&outside, root.join("content")).unwrap();
            std::os::unix::fs::symlink(&root, root.join("src/up")).unwrap();
            let linked = snapshot(&[root.clone()]);
            assert!(linked.contains_key(&root.join("content/post.md")));
            fs::write(outside.join("post.md"), "22").unwrap();
            assert_eq!(changed_between(&linked, &snapshot(&[root.clone()])), [root.join("content/post.md")]);
            fs::remove_file(root.join("content")).unwrap();
            fs::remove_file(root.join("src/up")).unwrap();
            fs::remove_dir_all(&outside).unwrap();
        }
        // What a build writes changes nothing; a longer file, a new file and a removed file do
        fs::write(root.join("build/index.js"), "22").unwrap();
        assert!(changed_between(&before, &snapshot(&[root.clone()])).is_empty());
        fs::write(root.join("src/a.rs"), "22").unwrap();
        fs::write(root.join("src/b.rs"), "1").unwrap();
        fs::remove_file(root.join("Cargo.toml")).unwrap();
        let mut changed: Vec<String> = changed_between(&before, &snapshot(&[root.clone()])).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        changed.sort();
        assert_eq!(changed, ["Cargo.toml", "a.rs", "b.rs"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn capnp_strings() {
        assert_eq!(capnp_string("plain 1"), "\"plain 1\"");
        assert_eq!(capnp_string("a\"b\\c"), "\"a\\\"b\\\\c\"");
        assert_eq!(capnp_string("line\nnext\té"), "\"line\\x0anext\\x09\\xc3\\xa9\"");
    }

    #[test]
    fn vars_file() {
        let got = parse_vars("# local values\nEDITOR_NAME=local-editor\n\nexport A = \"x y\"\nB='q'\nEDITOR_NAME=again=more\n").unwrap();
        assert_eq!(got, [("A".to_string(), "x y".to_string()), ("B".to_string(), "q".to_string()), ("EDITOR_NAME".to_string(), "again=more".to_string())]);
        assert!(parse_vars("JUST A LINE").unwrap_err().contains("line 1"));
        assert!(parse_vars("OK=1\n1BAD=2").unwrap_err().contains("line 2"));
        assert!(parse_vars("A-B=2").is_err());
    }

    #[test]
    fn headers_file() {
        let text = "/assets/*\n  Cache-Control: public, max-age=31536000, immutable\n  X-Content-Type-Options: nosniff\n# a comment\n/assets/a.js\n  cache-control: no-transform\n  ! X-Content-Type-Options\n/other\n  X-Other: 1\n";
        let rules = parse_headers(text).unwrap();
        assert_eq!(rules.len(), 3);
        assert_eq!(
            headers_json(&rules),
            r#"[{"pattern":"/assets/*","actions":[["Cache-Control","public, max-age=31536000, immutable"],["X-Content-Type-Options","nosniff"]]},{"pattern":"/assets/a.js","actions":[["cache-control","no-transform"],["X-Content-Type-Options",null]]},{"pattern":"/other","actions":[["X-Other","1"]]}]"#
        );
        assert!(parse_headers("  X: 1\n").unwrap_err().contains("before any path"));
        assert!(parse_headers("https://example.com/*\n  X: 1\n").is_err());
        // A :name placeholder is a pattern front.js matches (static generation writes /parent/:p/ past 100 rules)
        assert_eq!(parse_headers("/a/:id/\n  X: 1\n").unwrap().len(), 1);
        assert!(parse_headers("/a\n  no colon here\n").is_err());
    }

    /// Without `--access-email` nothing of the stand-in for Cloudflare Access runs: no signer, no way to it from the front,
    /// and the Worker's requests go out as they are. With it, the person is the one given.
    #[test]
    fn access_is_off_until_a_person_is_named() {
        let without = config(&plan()).unwrap();
        for word in ["access.js", "\"ACCESS\"", "\"Sign\"", "globalOutbound", "EMAIL"] {
            assert!(!without.contains(word), "{word}: {without}");
        }
        let with = config(&Plan { access_email: Some("clerk@example.com".to_string()), ..plan() }).unwrap();
        assert!(with.contains("(name = \"access\", worker = (modules = [(name = \"access.js\", esModule = embed \"access.js\")]"), "{with}");
        assert!(with.contains("bindings = [(name = \"EMAIL\", text = \"clerk@example.com\")]"), "{with}");
        assert!(with.contains("(name = \"ACCESS\", service = (name = \"access\", entrypoint = \"Sign\"))"), "{with}");
        // The site's Worker alone sends its requests through the stand-in
        assert_eq!(with.matches("globalOutbound = \"access\"").count(), 1);
        assert!(with.split("const site :Workerd.Worker").nth(1).unwrap().contains("globalOutbound = \"access\""), "{with}");
    }

    /// A deployed Worker is made of the build's files, and the stand-in is in none of them: no other command takes the
    /// option, and what the stand-in is made of is written by `hermet dev` alone.
    #[test]
    fn access_is_an_option_of_dev_alone() {
        let args = ["--access-email".to_string(), "clerk@example.com".to_string()];
        for command in ["build", "deploy", "check"] {
            assert!(!deploy::common(&args, command).is_ok_and(|(_, _, extra)| extra.is_empty()), "{command}");
        }
        assert!(!ACCESS_JS.contains("PRIVATE KEY") && !ACCESS_JS.contains("\"d\""), "no key is written in the stand-in");
        assert!(ACCESS_JS.contains("generateKey(") && ACCESS_JS.contains("hash: \"SHA-256\" }, false,"), "the key is made for the run, and cannot be exported");
        assert_eq!(email_address("clerk@example.com").unwrap(), "clerk@example.com");
        for wrong in ["", "clerk", "@example.com", "clerk@", "a@b@c", "a@b.example, c@d.example", "a b@c.example"] {
            assert!(email_address(wrong).unwrap_err().contains("--access-email"), "{wrong}");
        }
    }

    #[test]
    fn what_dev_says_of_access() {
        let apps = |teams: &[&str]| teams.iter().map(|team| (team.to_string(), "0".repeat(64))).collect::<Vec<_>>();
        assert_eq!(access_lines(&[], None), None);
        assert!(access_lines(&[], Some("clerk@example.com")).unwrap().contains("changes nothing"));
        assert!(access_lines(&apps(&["bookstore"]), None).unwrap().contains("no one is let in"));
        let one = access_lines(&apps(&["bookstore", "bookstore"]), Some("clerk@example.com")).unwrap();
        assert!(one.contains("as clerk@example.com, for the applications of the team bookstore") && !one.contains("another team"), "{one}");
        assert!(access_lines(&apps(&["bookstore", "elsewhere"]), Some("clerk@example.com")).unwrap().contains("another team (elsewhere) answer 403"));
    }

    #[test]
    fn files_binding() {
        let entries = [assets::Entry { path: "/assets/x.js".to_string(), hash: String::new(), size: 1 }, assets::Entry { path: "/data".to_string(), hash: String::new(), size: 1 }];
        assert_eq!(files_json(&entries), r#"{"/assets/x.js":{"type":"text/javascript; charset=utf-8"},"/data":{"type":null}}"#);
    }

    fn plan() -> Plan {
        Plan {
            port: 8787,
            admin_port: 40000,
            token: "t0".to_string(),
            compatibility_date: "2026-11-13".to_string(),
            compatibility_flags: vec!["nodejs_compat".to_string()],
            modules: vec!["index.js".to_string(), "index_bg.wasm".to_string(), "snippets/a/inline0.js".to_string()],
            text: vec![("GREETING".to_string(), "h\"i".to_string())],
            json: vec![("LIMITS".to_string(), "{\"max\":3}".to_string())],
            d1: vec!["DB".to_string()],
            kv: vec!["SESSIONS".to_string()],
            r2: vec!["AUDIO".to_string()],
            email: vec![("MAIL".to_string(), "{\"name\":\"MAIL\",\"destination_address\":\"owner@example.com\"}".to_string())],
            ratelimit: vec![("BRAKE".to_string(), "{\"name\":\"BRAKE\",\"namespace_id\":\"1001\",\"simple\":{\"limit\":30,\"period\":60}}".to_string())],
            public: Some(("/site/.hermet/public".to_string(), "{}".to_string(), "[]".to_string())),
            redirects: "/old /new 301\n".to_string(),
            access_email: None,
            hosts: vec!["dev.example.test".to_string()],
            crons: vec!["0 0 1 1 *".to_string()],
            queues: vec![("JOBS".to_string(), "my-\"jobs".to_string())],
            consumers: vec![
                (target::QueueConsumer { consumer: "NOTIFY".to_string(), queue: "my-\"jobs".to_string(), max_batch_size: Some(5), max_batch_timeout: Some(30), max_retries: Some(2), dead_letter_queue: Some("my-dead".to_string()) }, {
                    let mut more = target::QueueConsumerSettings::default();
                    more.max_concurrency = Some(1);
                    more.retry_delay = Some(60);
                    more
                }),
                (target::QueueConsumer { consumer: "GIVEN_UP".to_string(), queue: "my-dead".to_string(), max_batch_size: None, max_batch_timeout: None, max_retries: None, dead_letter_queue: None }, target::QueueConsumerSettings::default()),
            ],
            classes: vec![("Counter".to_string(), true), ("Legacy".to_string(), false)],
            objects: vec![("COUNTER".to_string(), "Counter".to_string())],
        }
    }

    #[test]
    fn allow_host_takes_a_host_name_only() {
        assert_eq!(allowed_host("Dev.Example.test").as_deref(), Ok("dev.example.test"));
        assert_eq!(allowed_host("192.168.1.20").as_deref(), Ok("192.168.1.20"));
        assert_eq!(allowed_host("[fe80::1]").as_deref(), Ok("[fe80::1]"));
        // An address is kept the way `URL.hostname` writes it, which is what the front compares with
        for (given, kept) in [
            ("[fd12:0:0:0:0:0:0:1]", "[fd12::1]"),
            ("[FD12:0000:0000:0000:0000:0000:0000:0001]", "[fd12::1]"),
            ("[0:0:0:0:0:0:0:1]", "[::1]"),
            ("[0:0:0:0:0:0:0:0]", "[::]"),
            ("[fd12:0:0:0:0:0:0:0]", "[fd12::]"),
            ("[1:0:0:2:0:0:0:3]", "[1:0:0:2::3]"),
            ("[1:0:0:2:3:0:0:4]", "[1::2:3:0:0:4]"),
            ("[1:0:2:3:4:5:6:7]", "[1:0:2:3:4:5:6:7]"),
            ("[::ffff:192.168.1.20]", "[::ffff:c0a8:114]"),
            // An IPv4 address too: a part that starts with 0 is octal, one that starts with 0x is hexadecimal, and the
            // last part fills what is left
            ("192.168.1.020", "192.168.1.16"),
            ("0x7f.1", "127.0.0.1"),
            ("127.1", "127.0.0.1"),
            ("2130706433", "127.0.0.1"),
            ("dev.example.test.", "dev.example.test."),
        ] {
            assert_eq!(allowed_host(given).as_deref(), Ok(kept), "{given}");
        }
        for wrong in ["", "http://dev.example.test", "dev.example.test:8787", "dev.example.test/", "fe80::1", "[]", "[:::]", "[fd12::1::2]", "[dev.example.test]", "1.2.3.4.5", "256.1.1.1", ".example", "a b", "*"] {
            assert!(allowed_host(wrong).unwrap_err().contains("--allow-host"), "{wrong}");
        }
    }

    #[test]
    fn configuration() {
        let text = config(&plan()).unwrap();
        // Both sockets are on 127.0.0.1 only; the site is reached through the front
        assert!(text.contains("(name = \"http\", address = \"127.0.0.1:8787\", http = (), service = \"front\")"));
        assert!(text.contains("(name = \"admin\", address = \"127.0.0.1:40000\", http = (), service = \"admin\")"));
        assert!(!text.contains("\"*:"));
        // The Worker's files, under worker/, by kind
        assert!(text.contains("(name = \"worker/index.js\", esModule = embed \"worker/index.js\")"));
        assert!(text.contains("(name = \"worker/index_bg.wasm\", wasm = embed \"worker/index_bg.wasm\")"));
        assert!(text.contains("(name = \"worker/snippets/a/inline0.js\", esModule = embed \"worker/snippets/a/inline0.js\")"));
        // The site's bindings
        assert!(text.contains("(name = \"GREETING\", text = \"h\\\"i\")"));
        assert!(text.contains("(name = \"LIMITS\", json = \"{\\\"max\\\":3}\")"));
        assert!(text.contains("(name = \"DB\", wrapped = (moduleName = \"cloudflare-internal:d1-api\", innerBindings = [(name = \"fetcher\", service = \"d1-DB\")]))"));
        assert!(text.contains("(name = \"SESSIONS\", kvNamespace = \"kv-SESSIONS\")"));
        assert!(text.contains("compatibilityFlags = [\"nodejs_compat\"]"));
        // The stand-ins keep their data on the state disk; the admin door has the token and the databases
        // (the three stand-ins, and the site's Worker for its own Durable Object classes)
        assert_eq!(text.matches("durableObjectStorage = (localDisk = \"state\")").count(), 4);
        assert!(text.contains("(name = \"TOKEN\", text = \"t0\")") && text.contains("(name = \"D1_DB\", service = \"d1-DB\")"));
        // The front holds requests until the CLI's ready signal, which reaches it through the admin door: both know the token
        assert_eq!(text.matches("(name = \"TOKEN\", text = \"t0\")").count(), 2);
        // The Worker's version, as a value of the run: the Gate names it in what each response is cached under
        assert!(text.contains("(name = \"HERMET_WORKER_VERSION\", json = \"{\\\"id\\\":\\\"hermet-dev\\\"}\")"), "{text}");
        assert!(text.contains("(name = \"FRONT\", service = \"front\")"));
        // The host names answered besides this machine's own (--allow-host) reach the front as JSON
        assert!(text.contains("(name = \"HOSTS\", json = \"[\\\"dev.example.test\\\"]\")"), "{text}");
        // The admin door reaches the KV stand-ins too (hermet dev kv)
        assert!(text.contains("(name = \"KV_SESSIONS\", service = \"kv-SESSIONS\")"));
        // R2: the binding goes to the stand-in, and the admin door reaches it too
        assert!(text.contains("(name = \"AUDIO\", r2Bucket = \"r2-AUDIO\")"));
        assert!(text.contains("(name = \"R2_AUDIO\", service = \"r2-AUDIO\")"));
        assert!(text.contains("(className = \"Bucket\", uniqueKey = \"r2-AUDIO\", enableSql = true)"));
        // Email: the binding is the stand-in module, which knows its name and restrictions and writes to the mail folder
        assert!(text.contains("(name = \"mail\", disk = (path = \"mail\", writable = true))"));
        assert!(text.contains("(name = \"hermet-dev:email\", internal = true, esModule = embed \"email.js\")"));
        // Rate Limiting: the stand-in module is the binding, and knows the binding's namespace, limit and period
        assert!(text.contains("(name = \"hermet-dev:ratelimit\", internal = true, esModule = embed \"ratelimit.js\")"));
        assert!(text.contains(
            "(name = \"BRAKE\", wrapped = (moduleName = \"hermet-dev:ratelimit\", innerBindings = [(name = \"NAME\", text = \"BRAKE\"), (name = \"RULES\", json = \"{\\\"name\\\":\\\"BRAKE\\\",\\\"namespace_id\\\":\\\"1001\\\",\\\"simple\\\":{\\\"limit\\\":30,\\\"period\\\":60}}\")]))"
        ), "{text}");
        assert!(text.contains(
            "(name = \"MAIL\", wrapped = (moduleName = \"hermet-dev:email\", innerBindings = [(name = \"NAME\", text = \"MAIL\"), (name = \"RULES\", json = \"{\\\"name\\\":\\\"MAIL\\\",\\\"destination_address\\\":\\\"owner@example.com\\\"}\"), (name = \"STORE\", service = \"mail\")]))"
        ));
        // hermet dev cron: the admin door alone reaches the entrypoint that runs the scheduled job, and knows the crons
        assert!(text.contains("(name = \"CRON\", service = (name = \"site\", entrypoint = \"HermetDevCron\"))"));
        assert!(text.contains("(name = \"CRONS\", json = \"[\\\"0 0 1 1 *\\\"]\")"));
        assert_eq!(text.matches("HermetDevCron").count(), 1);
        // Queues: one Worker holds them. It alone reaches the entrypoint that hands a batch to the site, and knows each
        // consumer's settings (Cloudflare's defaults where the configuration gives none); the site's binding that sends
        // is workerd's queue binding with the queue's name as props; the admin door knows the consumers' names and
        // reaches the Worker as the one that may put a message in (hermet dev queue)
        assert!(text.contains("(name = \"queues\", worker = (modules = [(name = \"queue.js\", esModule = embed \"queue.js\")]"), "{text}");
        assert!(text.contains("bindings = [(name = \"SITE\", service = (name = \"site\", entrypoint = \"HermetDevQueue\")), (name = \"CONSUMERS\", json = \"{\\\"my-\\\\\\\"jobs\\\":{\\\"consumer\\\":\\\"NOTIFY\\\",\\\"maxBatchSize\\\":5,\\\"maxRetries\\\":2,\\\"deadLetterQueue\\\":\\\"my-dead\\\",\\\"retryDelay\\\":60},\\\"my-dead\\\":{\\\"consumer\\\":\\\"GIVEN_UP\\\",\\\"maxBatchSize\\\":10,\\\"maxRetries\\\":3,\\\"deadLetterQueue\\\":null,\\\"retryDelay\\\":0}}\")]"), "{text}");
        assert_eq!(text.matches("HermetDevQueue").count(), 1);
        assert!(text.contains("(name = \"JOBS\", queue = (name = \"queues\", props = (json = \"{\\\"queue\\\":\\\"my-\\\\\\\"jobs\\\"}\")))"), "{text}");
        assert!(text.contains("(name = \"CONSUMERS\", json = \"[\\\"NOTIFY\\\",\\\"GIVEN_UP\\\"]\")"), "{text}");
        assert!(text.contains("(name = \"QUEUES\", service = (name = \"queues\", props = (json = \"{\\\"admin\\\":true}\")))"), "{text}");
        assert!(text.contains("(name = \"public\", disk = (path = \"/site/.hermet/public\", writable = false, allowDotfiles = true))"));
        // Durable Objects: the site's Worker holds the namespaces of its own classes, each on the state disk under
        // the class's name and with the storage the mode declares; a binding names the class
        let site = text.split("const site :Workerd.Worker").nth(1).unwrap();
        assert!(
            site.contains("  durableObjectNamespaces = [(className = \"Counter\", uniqueKey = \"class-Counter\", enableSql = true), (className = \"Legacy\", uniqueKey = \"class-Legacy\", enableSql = false)],\n  durableObjectStorage = (localDisk = \"state\"),\n);"),
            "{site}"
        );
        assert!(site.contains("    (name = \"COUNTER\", durableObjectNamespace = \"Counter\"),\n"), "{site}");
        // The token and the admin's databases are not among the site's bindings
        let site = text.split("const site :Workerd.Worker").nth(1).unwrap();
        assert!(!site.contains("TOKEN") && !site.contains("D1_DB") && !site.contains("KV_SESSIONS") && !site.contains("FILES"));
    }

    #[test]
    fn configuration_without_public_files_or_storage() {
        let text = config(&Plan { d1: Vec::new(), kv: Vec::new(), r2: Vec::new(), email: Vec::new(), ratelimit: Vec::new(), public: None, queues: Vec::new(), consumers: Vec::new(), classes: Vec::new(), objects: Vec::new(), ..plan() }).unwrap();
        assert!(!text.contains("extensions") && !text.contains("\"mail\""));
        // No class: the site's Worker is written as it was before Durable Objects
        assert!(!text.contains("durableObject") && text.ends_with("  bindings = [\n    (name = \"HERMET_WORKER_VERSION\", json = \"{\\\"id\\\":\\\"hermet-dev\\\"}\"),\n    (name = \"HERMET_MANIFEST_CHECK\", text = \"hermet-dev\"),\n    (name = \"GREETING\", text = \"h\\\"i\"),\n    (name = \"LIMITS\", json = \"{\\\"max\\\":3}\"),\n  ],\n);\n"), "{text}");
        // No queue: no Worker for them, and the admin door has no consumer to put a message for
        assert!(!text.contains("queue.js") && !text.contains("QUEUES") && !text.contains("HermetDevQueue") && text.contains("(name = \"CONSUMERS\", json = \"[]\")"), "{text}");
        // A site that only receives has the Worker and no binding; one that only sends has the binding, and its messages are kept
        let receives = config(&Plan { queues: Vec::new(), ..plan() }).unwrap();
        assert!(receives.contains("queue.js") && !receives.contains("queue = (name = \"queues\""), "{receives}");
        let sends = config(&Plan { consumers: Vec::new(), ..plan() }).unwrap();
        assert!(sends.contains("queue.js") && sends.contains("(name = \"JOBS\", queue = (name = \"queues\"") && sends.contains("(name = \"CONSUMERS\", json = \"{}\")"), "{sends}");
        assert!(!text.contains("name = \"public\"") && !text.contains("PUBLIC") && text.contains("(name = \"FILES\", json = \"{}\")"));
        assert!(!text.contains("d1-") && !text.contains("kv-"));
        // A .bin is a data module (the record of languages); a file of another type is not a module
        assert!(config(&Plan { modules: vec!["data.bin".to_string()], ..plan() }).unwrap().contains("(name = \"worker/data.bin\", data = embed \"worker/data.bin\")"));
        assert!(config(&Plan { modules: vec!["data.txt".to_string()], ..plan() }).unwrap_err().contains("data.txt"));
    }

    fn resolved(build: &str, extra: &str, assets: &str) -> target::Resolved {
        let text = format!(r#"{{"mode":"default","wrangler":{{"name":"x","main":"build/index.js","compatibility_date":"2026-11-13","build":{{"command":"{build}"}}{extra}}},"assets":{{{assets}}}}}"#);
        target::Resolved::from_config_json(&text, true).unwrap()
    }

    /// What hermet dev does not serve is said before anything is built
    #[test]
    fn unsupported_configurations() {
        const WORKER: &str = "worker-build --release";
        let said = |me: target::Resolved, names: &[&str]| unsupported(&me, "default", names).unwrap();
        assert_eq!(said(resolved(WORKER, "", ""), &[]), None);
        let storage = r#","d1_databases":[{"binding":"DB","database_id":"a"}],"kv_namespaces":[{"binding":"SESSIONS","id":"b"}]"#;
        assert_eq!(said(resolved(WORKER, storage, ""), &["EDITOR_NAME"]), None);
        // A local secret named like a storage binding
        for name in ["DB", "SESSIONS"] {
            let why = said(resolved(WORKER, storage, ""), &["OTHER", name]).unwrap();
            assert!(why.contains(&format!(".dev.vars sets {name}")), "{why}");
        }
        // R2 is served (2026-11-29); a local secret named like the bucket's binding still stops it
        assert_eq!(said(resolved(WORKER, r#","r2_buckets":[{"binding":"FILES","bucket_name":"f"}]"#, ""), &[]), None);
        assert!(said(resolved(WORKER, r#","r2_buckets":[{"binding":"FILES","bucket_name":"f"}]"#, ""), &["FILES"]).unwrap().contains(".dev.vars sets FILES"));
        // A queue binding is served; a local secret named like it stops the start. A consumer's name is not a binding
        let queues = r#","queues":{"producers":[{"binding":"JOBS","queue":"q"}],"consumers":[{"consumer":"NOTIFY","queue":"q"}]}"#;
        assert_eq!(said(resolved(WORKER, queues, ""), &["NOTIFY"]), None);
        assert!(said(resolved(WORKER, queues, ""), &["JOBS"]).unwrap().contains(".dev.vars sets JOBS, which is the name of a D1, KV, R2, email, Rate Limiting, queue or Durable Object binding"));
        // A Durable Object binding likewise; the class's name is not a binding. A class named like an entry point of
        // the local Worker's own stops the start
        let objects = |class: &str| format!(r#","durable_objects":{{"bindings":[{{"name":"COUNTER","class_name":"{class}"}}]}},"exports":{{"{class}":{{"type":"durable-object","storage":"sqlite"}}}}"#);
        assert_eq!(said(resolved(WORKER, &objects("Counter"), ""), &["Counter"]), None);
        assert!(said(resolved(WORKER, &objects("Counter"), ""), &["COUNTER"]).unwrap().contains(".dev.vars sets COUNTER"));
        assert!(said(resolved(WORKER, &objects("HermetDevQueue"), ""), &[]).unwrap().contains("declares the Durable Object class HermetDevQueue, a name hermet dev uses for an entry point of its own"));
        // Nor are the names of Hermet's session keys: hermet dev makes the local one
        for name in ["HERMET_SESSION_KEY_1", "HERMET_SESSION_KEY_12", "HERMET_SESSION_KEY_"] {
            let why = said(resolved(WORKER, "", ""), &["OTHER", name]).unwrap();
            assert!(why.contains(&format!(".dev.vars sets {name}, which is the name of one of Hermet's session keys")), "{why}");
        }
        // The name of the binding Hermet adds (the Worker's version) is not for a local value either
        assert!(said(resolved(WORKER, "", ""), &["HERMET_WORKER_VERSION"]).unwrap().contains(".dev.vars sets HERMET_WORKER_VERSION, which is the name of Hermet's own binding"));
        // Static generation is served (2026-11-29): its pages are public files
        assert_eq!(said(resolved("hermet-prerender", "", ""), &[]), None);
        // Public-file options the front does not follow
        for option in [r#""binding":"ASSETS""#, r#""html_handling":"none""#, r#""not_found_handling":"404-page""#] {
            let why = said(resolved(WORKER, "", option), &[]).unwrap();
            assert!(why.contains("public-file options"), "{option}: {why}");
        }
    }

    /// What `hermet dev d1` and `hermet dev kv` refuse before anything is sent (review of fefadda): a key that would
    /// turn into the list or another path, an option its words do not take, an option it does not know.
    #[test]
    fn store_refuses_before_sending() {
        let run = |kind: &str, args: &[&str]| store(kind, &args.iter().map(|a| a.to_string()).collect::<Vec<_>>()).err().unwrap_or_default();
        for key in ["", ".", ".."] {
            for verb in ["get", "delete"] {
                assert!(run("kv", &["SESSIONS", verb, key]).contains("cannot be a key"), "{verb} {key:?}");
            }
            assert!(run("kv", &["SESSIONS", "put", key, "v"]).contains("cannot be a key"), "put {key:?}");
        }
        assert!(run("kv", &["SESSIONS", "get", "k", "--ttl", "600"]).contains("--ttl goes with kv put only"));
        assert!(run("kv", &["SESSIONS", "list", "--ttl", "600"]).contains("--ttl goes with kv put only"));
        assert!(run("d1", &["DB", "SELECT 1", "--ttl", "600"]).contains("--ttl goes with kv put only"));
        assert!(run("kv", &["SESSIONS", "get", "k", "--prefix", "a"]).contains("--prefix goes with kv list and r2 list only"));
        assert!(run("d1", &["DB", "SELECT 1", "--prefix", "a"]).contains("--prefix goes with kv list and r2 list only"));
        assert!(run("d1", &["DB", "--x"]).contains("unknown argument: --x"));
        // cron takes no words, and only its own option; --path goes with kv put, as the value or instead of it
        assert!(run("cron", &["now"]).starts_with("usage: hermet dev cron"));
        assert!(run("cron", &["--ttl", "600"]).contains("--ttl goes with kv put only"));
        assert!(run("d1", &["DB", "SELECT 1", "--cron", "* * * * *"]).contains("unknown argument: --cron"));
        // queue takes the consumer's name and one message, which is JSON
        assert!(run("queue", &[]).starts_with("usage: hermet dev queue <CONSUMER> '<JSON>'"));
        assert!(run("queue", &["NOTIFY"]).starts_with("usage: hermet dev queue"));
        assert!(run("queue", &["NOTIFY", "{}", "{}"]).starts_with("usage: hermet dev queue"));
        assert!(run("queue", &["NOTIFY", "{post_id: 7}"]).starts_with("dev queue: the message is not JSON: {post_id: 7}\nusage: hermet dev queue"));
        assert!(run("queue", &["NOTIFY", "{}", "--ttl", "600"]).contains("--ttl goes with kv put only"));
        assert!(run("queue", &["NOTIFY", "{}", "--cron", "* * * * *"]).contains("unknown argument: --cron"));
        assert!(run("kv", &["SESSIONS", "get", "k", "--path", "Cargo.toml"]).contains("--path goes with kv put only"));
        assert!(run("kv", &["SESSIONS", "put", "k", "v", "--path", "Cargo.toml"]).starts_with("usage:"));
        assert!(run("kv", &["SESSIONS", "put", ".", "--path", "no-such-file"]).contains("cannot be a key"));
        assert!(run("kv", &["SESSIONS", "put", "k", "--ttl", "soon", "--path", "no-such-file"]).contains("is not a number of seconds"));
        // The file is read last: a wrong argument is reported before a file that is not there
        assert!(run("kv", &["SESSIONS", "put", "k", "v", "--path", "no-such-file"]).starts_with("usage:"));
        assert!(run("kv", &["SESSIONS", "put", "k", "--path", "no-such-file"]).contains("cannot read no-such-file"));
        // d1: a statement or --file, not both and not neither; r2: put takes its value from --path, and a key is never empty
        assert!(run("d1", &["DB", "SELECT 1", "--file", "no-such-file"]).starts_with("usage:"));
        assert!(run("d1", &["DB"]).starts_with("usage:"));
        assert!(run("d1", &["DB", "--file", "no-such-file"]).contains("dev d1: cannot read no-such-file"));
        assert!(run("kv", &["SESSIONS", "get", "k", "--file", "x"]).contains("unknown argument: --file"));
        assert!(run("r2", &["AUDIO", "put", "a/b.mp3"]).starts_with("usage:"));
        assert!(run("r2", &["AUDIO", "put", "a/b.mp3", "value"]).starts_with("usage:"));
        assert!(run("r2", &["AUDIO", "get", ""]).starts_with("usage:"));
        assert!(run("r2", &["AUDIO", "get", "k", "--path", "x"]).contains("--path goes with r2 put only"));
        assert!(run("r2", &["AUDIO", "list", "--content-type", "audio/mpeg"]).contains("--content-type goes with r2 put only"));
        assert!(run("r2", &["AUDIO", "put", "a/b.mp3", "--path", "no-such-file"]).contains("dev r2: cannot read no-such-file"));
        assert!(run("d1", &["DB", "SELECT 1", "--content-type", "x"]).contains("unknown argument: --content-type"));
        for empty in ["", "   "] {
            assert!(run("cron", &["--cron", empty]).contains("--cron needs a cron expression"), "{empty:?}");
        }
        // After --, a word may start with --: this gets as far as the words (two of them: not a d1 call)
        assert!(run("d1", &["DB", "--", "-- a comment", "extra"]).starts_with("usage:"));
    }

    /// Whether a hermet dev is running, from the `admin.json` it left (review of 03e2119): only a door that says it is
    /// hermet dev's counts. Another program that took the port of a run that was killed is not one, whatever it answers.
    #[test]
    fn only_a_door_that_says_hermet_dev_is_a_running_one() {
        use std::io::{Read, Write};
        let folder = std::env::temp_dir().join(format!("hermet-dev-running-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join(ADMIN_FILE);
        for (status, body, expected) in [("200 OK", "hermet dev\n", true), ("200 OK", "something else\n", false), ("404 Not Found", "not found\n", false), ("405 Method Not Allowed", "", false), ("403 Forbidden", "forbidden\n", false)] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf);
                stream.write_all(format!("HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes()).unwrap();
            });
            fs::write(&file, format!("{{\"port\":{port},\"token\":\"t\",\"pid\":1}}\n")).unwrap();
            assert_eq!(running(&file), expected.then_some(port), "{status} {body:?}");
            server.join().unwrap();
        }
        // Nobody on the port, a file that is not JSON, no file
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        fs::write(&file, format!("{{\"port\":{free},\"token\":\"t\"}}")).unwrap();
        assert_eq!(running(&file), None);
        fs::write(&file, "not json").unwrap();
        assert_eq!(running(&file), None);
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(running(&file), None);
    }

    #[test]
    fn kv_keys_as_path_segments() {
        assert_eq!(path_segment("session:abc-DEF_1.2~"), "session%3Aabc-DEF_1.2~");
        assert_eq!(path_segment("a/b ?#%é"), "a%2Fb%20%3F%23%25%C3%A9");
    }

    #[cfg(unix)]
    #[test]
    fn private_files_are_for_this_user_only() {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!("hermet-dev-private-{}", std::process::id()));
        // Also when the file was there before, readable by others
        fs::write(&path, "old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        write_private(&path, "new").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        fs::remove_file(&path).unwrap();
        write_private(&path, "made").unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        fs::remove_file(&path).unwrap();
    }

    /// The local session key is made once per state folder, kept for this user only, and made again when the file
    /// does not hold a key
    #[test]
    fn the_local_session_key_is_kept_in_the_state_folder() {
        let state = std::env::temp_dir().join(format!("hermet-dev-session-key-{}-{}", std::process::id(), token()));
        fs::create_dir_all(&state).unwrap();
        let first = local_session_key(&state).unwrap();
        assert!(hermet_syntax::session_key_value_ok(&first));
        assert_eq!(fs::read_to_string(state.join(SESSION_KEY_FILE)).unwrap(), first);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(state.join(SESSION_KEY_FILE)).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(local_session_key(&state).unwrap(), first);
        // A file that does not hold a key (cut short, or emptied): a new key takes its place
        fs::write(state.join(SESSION_KEY_FILE), &first[..20]).unwrap();
        let second = local_session_key(&state).unwrap();
        assert!(hermet_syntax::session_key_value_ok(&second) && second != first);
        assert_eq!(local_session_key(&state).unwrap(), second);
        // Another state folder (another mode, or after --fresh) has a key of its own
        let other = state.join("other");
        fs::create_dir_all(&other).unwrap();
        assert_ne!(local_session_key(&other).unwrap(), second);
        fs::remove_dir_all(&state).unwrap();
    }

    #[test]
    fn tokens_differ() {
        let (a, b) = (token(), token());
        assert!(a.len() == 64 && a != b);
    }

    /// entry.js names the main module once for the default import and once for the re-export
    #[test]
    fn entry_names_the_main_module() {
        assert_eq!(ENTRY_JS.matches("\"__MAIN__\"").count(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn wait_until_stopped_returns_child_exit_status() {
        let mut ok_child = std::process::Command::new("sh").args(["-c", "exit 0"]).spawn().unwrap();
        let ok = wait_until_stopped(&mut ok_child, Duration::from_millis(200), || false, || true).unwrap();
        assert_eq!(format!("{ok:?}"), format!("{:?}", ExitCode::SUCCESS));

        let mut fail_child = std::process::Command::new("sh").args(["-c", "exit 7"]).spawn().unwrap();
        let fail = wait_until_stopped(&mut fail_child, Duration::from_millis(200), || false, || true).unwrap();
        assert_eq!(format!("{fail:?}"), format!("{:?}", ExitCode::from(1)));
    }

    #[cfg(unix)]
    #[test]
    fn wait_until_stopped_exits_promptly_on_sigterm() {
        use std::{
            io::Read,
            process::{Command, Stdio},
            sync::{
                atomic::{AtomicBool, Ordering},
                Arc,
            },
        };
        let mut child = Command::new("sh").args(["-c", "printf ready; read _"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut buf = [0u8; 5];
        child.stdout.take().unwrap().read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"ready");

        let flag = Arc::new(AtomicBool::new(false));
        let trigger = Arc::clone(&flag);
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            trigger.store(true, Ordering::SeqCst);
        });

        let began = Instant::now();
        let code = wait_until_stopped(&mut child, Duration::from_secs(5), || flag.load(Ordering::SeqCst), || true).unwrap();
        handle.join().unwrap();
        assert_eq!(format!("{code:?}"), format!("{:?}", ExitCode::SUCCESS));
        assert!(began.elapsed() < Duration::from_secs(2), "should exit promptly on SIGTERM, took {:?}", began.elapsed());
        assert!(matches!(child.try_wait(), Ok(Some(_))));
    }

    #[cfg(unix)]
    #[test]
    fn wait_until_stopped_escalates_to_sigkill_when_sigterm_is_ignored() {
        use std::{
            io::Read,
            process::{Command, Stdio},
            sync::{
                atomic::{AtomicBool, Ordering},
                Arc,
            },
        };
        let mut child = Command::new("sh").args(["-c", "trap '' TERM; printf ready; read _"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut buf = [0u8; 5];
        child.stdout.take().unwrap().read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"ready");

        let flag = Arc::new(AtomicBool::new(false));
        let trigger = Arc::clone(&flag);
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            trigger.store(true, Ordering::SeqCst);
        });

        let grace = Duration::from_millis(200);
        let began = Instant::now();
        let code = wait_until_stopped(&mut child, grace, || flag.load(Ordering::SeqCst), || true).unwrap();
        handle.join().unwrap();
        assert_eq!(format!("{code:?}"), format!("{:?}", ExitCode::SUCCESS));
        assert!(began.elapsed() >= grace, "should wait at least the grace period before SIGKILL, took {:?}", began.elapsed());
        assert!(began.elapsed() < Duration::from_secs(2), "should escalate to SIGKILL promptly after grace, took {:?}", began.elapsed());
        assert!(matches!(child.try_wait(), Ok(Some(_))));
    }

    #[cfg(unix)]
    #[test]
    fn wait_until_stopped_skips_duplicate_sigterm_when_already_forwarded() {
        use std::{
            io::Read,
            process::{Command, Stdio},
        };
        let log = std::env::temp_dir().join(format!("hermet-dev-sigterm-count-{}", std::process::id()));
        let _ = fs::remove_file(&log);
        let script = format!("trap 'echo TERM >> {:?}' TERM; printf ready; while :; do sleep 1; done", log.to_string_lossy());
        let mut child = Command::new("sh").args(["-c", &script]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut buf = [0u8; 5];
        child.stdout.take().unwrap().read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"ready");

        let grace = Duration::from_millis(200);
        let began = Instant::now();
        let code = wait_until_stopped(&mut child, grace, || true, || false).unwrap();
        assert_eq!(format!("{code:?}"), format!("{:?}", ExitCode::SUCCESS));
        assert!(began.elapsed() >= grace, "should wait at least the grace period before SIGKILL, took {:?}", began.elapsed());
        assert!(matches!(child.try_wait(), Ok(Some(_))));
        let count = fs::read_to_string(&log).unwrap_or_default().lines().count();
        let _ = fs::remove_file(&log);
        assert_eq!(count, 0, "wait_or_kill must not send an extra SIGTERM when already forwarded");
    }

    /// Regression test: OS file watcher must detect watched files promptly within the debounce window
    /// and must never trigger rebuilds for ignored paths (`.git`, `target`, `build`, `node_modules`, `.hermet`, editor temp files).
    #[test]
    fn os_watcher_detects_watched_files_and_ignores_excluded_paths() {
        let root = std::env::temp_dir().join(format!("hermet-os-watch-{}-{}", std::process::id(), token()));
        let _ = fs::remove_dir_all(&root);
        for dir in ["src/pages/build", "static/target", "public/.well-known", ".git", "target/debug", "build", "node_modules/pkg", ".hermet/public"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        fs::write(root.join("src/lib.rs"), "pub fn a() {}\n").unwrap();
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"x\"\n\n[workspace]\n").unwrap();

        let mut watcher = OsWatcher::new(&[root.clone()], &root).unwrap();
        // Drain any initial noise
        let mut initial = BTreeSet::new();
        watcher.drain_available(&mut initial);

        // Ignored paths must never trigger a change
        for ignored in [".git/HEAD", "target/debug/out", "build/index.js", "node_modules/pkg/index.js", ".hermet/public/index.html", "src/home.html~", "src/.home.html.swp", "src/x.swx", "src/4913", "src/a.tmp"] {
            fs::write(root.join(ignored), "ignored").unwrap();
        }
        assert_eq!(watcher.wait_changes(Duration::from_millis(200), || false), None, "ignored paths must not trigger watch rebuilds");

        // Saving a watched file triggers promptly within the debounce window
        let began = Instant::now();
        fs::write(root.join("src/lib.rs"), "pub fn a() { let _ = 1; }\n").unwrap();
        let changed = watcher.wait_changes(Duration::from_secs(2), || false).expect("watched file edit should trigger change");
        let elapsed = began.elapsed();
        assert!(changed.iter().any(|p| p == &root.join("src/lib.rs")), "expected src/lib.rs in {changed:?}");
        assert!(elapsed < Duration::from_millis(500), "edit detection should complete within debounce window, took {elapsed:?}");

        // Nested build/target, .dev.vars, and .well-known are watched
        for watched_rel in ["src/pages/build/index.html", "static/target/logo.svg", ".dev.vars", "public/.well-known/security.txt"] {
            fs::write(root.join(watched_rel), "updated").unwrap();
            let got = watcher.wait_changes(Duration::from_secs(2), || false).unwrap_or_else(|| panic!("expected change for {watched_rel}"));
            assert!(got.iter().any(|p| p == &root.join(watched_rel)), "expected {watched_rel} in {got:?}");
        }

        // Newly created subdirectory and file inside it are detected
        fs::create_dir_all(root.join("src/fresh/sub")).unwrap();
        fs::write(root.join("src/fresh/sub/new.rs"), "pub fn b() {}\n").unwrap();
        let got = watcher.wait_changes(Duration::from_secs(2), || false).expect("new nested dir/file should trigger change");
        assert!(got.iter().any(|p| p == &root.join("src/fresh/sub/new.rs")), "expected src/fresh/sub/new.rs in {got:?}");

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn os_watcher_follows_symlinks_without_cycles() {
        let root = std::env::temp_dir().join(format!("hermet-os-symlink-{}-{}", std::process::id(), token()));
        let outside = root.with_extension("outside");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("post.md"), "v1").unwrap();
        std::os::unix::fs::symlink(&outside, root.join("content")).unwrap();
        std::os::unix::fs::symlink(&root, root.join("src/up")).unwrap();

        let mut watcher = OsWatcher::new(&[root.clone()], &root).unwrap();
        let mut initial = BTreeSet::new();
        watcher.drain_available(&mut initial);

        fs::write(outside.join("post.md"), "v2").unwrap();
        let got = watcher.wait_changes(Duration::from_secs(2), || false).expect("symlinked directory edit should trigger change");
        assert!(got.iter().any(|p| p == &root.join("content/post.md")), "expected logical symlink path in {got:?}");

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn os_watcher_suppresses_build_lock_but_detects_manual_and_other_locks() {
        let root = std::env::temp_dir().join(format!("hermet-os-lock-{}-{}", std::process::id(), token()));
        let other = std::env::temp_dir().join(format!("hermet-os-lock-other-{}-{}", std::process::id(), token()));
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&other);
        fs::create_dir_all(root.join("tools")).unwrap();
        fs::create_dir_all(&other).unwrap();
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"a\"\n\n[workspace]\n").unwrap();
        fs::write(root.join("tools/Cargo.toml"), "[package]\nname = \"t\"\n\n[workspace]\n").unwrap();

        let mut watcher = OsWatcher::new(&[root.clone(), other.clone()], &root).unwrap();

        // 1. First build writes Cargo.lock -> suppressed
        let guard = watcher.before_build();
        fs::write(root.join("Cargo.lock"), "version = 4\n").unwrap();
        std::thread::sleep(Duration::from_millis(50));
        watcher.after_first_build(guard);
        assert_eq!(watcher.wait_changes(Duration::from_millis(150), || false), None, "first build Cargo.lock write must be suppressed");

        // 2. Subsequent build updates Cargo.lock -> suppressed
        let guard = watcher.before_build();
        fs::write(root.join("Cargo.lock"), "version = 4\n# updated by build\n").unwrap();
        std::thread::sleep(Duration::from_millis(50));
        watcher.after_build(guard, Launched::New);
        assert_eq!(watcher.wait_changes(Duration::from_millis(150), || false), None, "build Cargo.lock update must be suppressed");

        // 3. Manual edit to Cargo.lock while idle -> triggers rebuild
        fs::write(root.join("Cargo.lock"), "version = 4\n# manual edit\n").unwrap();
        let got = watcher.wait_changes(Duration::from_secs(2), || false).expect("manual Cargo.lock edit must trigger rebuild");
        assert!(got.iter().any(|p| p == &root.join("Cargo.lock")), "expected Cargo.lock in {got:?}");

        // 4. Another workspace's Cargo.lock written during a build -> NOT suppressed
        let guard = watcher.before_build();
        fs::write(root.join("tools/Cargo.lock"), "version = 4\n").unwrap();
        fs::write(other.join("Cargo.lock"), "version = 4\n").unwrap();
        std::thread::sleep(Duration::from_millis(50));
        watcher.after_build(guard, Launched::New);
        let got = watcher.wait_changes(Duration::from_secs(2), || false).expect("other workspace Cargo.lock writes must trigger rebuild");
        assert!(got.iter().any(|p| p == &root.join("tools/Cargo.lock")), "expected tools/Cargo.lock in {got:?}");
        assert!(got.iter().any(|p| p == &other.join("Cargo.lock")), "expected other/Cargo.lock in {got:?}");

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&other);
    }

    #[test]
    fn os_watcher_three_same_builds_loop_guard() {
        let root = std::env::temp_dir().join(format!("hermet-os-loop-{}-{}", std::process::id(), token()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/gen.rs"), "0").unwrap();

        let mut watcher = OsWatcher::new(&[root.clone()], &root).unwrap();
        let mut initial = BTreeSet::new();
        watcher.drain_available(&mut initial);

        for i in 1..=3 {
            let guard = watcher.before_build();
            fs::write(root.join("src/gen.rs"), format!("{i}")).unwrap();
            std::thread::sleep(Duration::from_millis(50));
            watcher.after_build(guard, Launched::Same);
            if i < 3 {
                let got = watcher.wait_changes(Duration::from_secs(2), || false).expect("first two same-output builds still queue change");
                assert!(got.iter().any(|p| p == &root.join("src/gen.rs")));
            } else {
                assert_eq!(watcher.wait_changes(Duration::from_millis(150), || false), None, "third consecutive same-output build must suppress loop");
            }
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn file_watcher_falls_back_to_polling_when_os_watch_fails() {
        let missing = std::env::temp_dir().join(format!("hermet-missing-watch-{}-{}", std::process::id(), token()));
        let _ = fs::remove_dir_all(&missing);
        let watcher = FileWatcher::start(&[missing.clone()], &missing);
        assert!(matches!(watcher, FileWatcher::Poll(_)), "expected fallback to polling when OS watch registration fails");
    }

    /// Regression test: reloading with unchanged public assets must hardlink them from `served`
    /// into `public.next` (never from `.hermet/public`) and copy only new or modified files.
    #[test]
    fn stage_public_hardlinks_unchanged_and_copies_changed() {
        let root = std::env::temp_dir().join(format!("hermet-stage-hl-{}-{}", std::process::id(), token()));
        let _ = fs::remove_dir_all(&root);
        let from = root.join(".hermet/public");
        let served = root.join(".hermet/dev/default/public");
        let staged = root.join(".hermet/dev/default/public.next");
        fs::create_dir_all(from.join("assets")).unwrap();

        let mut entries_owned: Vec<(String, String)> = Vec::new();
        for i in 0..10 {
            let rel = format!("assets/file_{i}.js");
            let body = format!("console.log({i});\n");
            fs::write(from.join(&rel), &body).unwrap();
            let hash = assets::hash(body.as_bytes(), "js");
            entries_owned.push((rel, hash));
        }
        let entries_ref: Vec<(&str, &str)> = entries_owned.iter().map(|(p, h)| (p.as_str(), h.as_str())).collect();

        // First build: no served hashes yet -> all files copied
        let first_stats = stage_public(&from, &served, &staged, &entries_ref, &BTreeMap::new()).unwrap();
        assert_eq!(first_stats.hardlinked, 0);
        assert_eq!(first_stats.copied, 10);
        fs::rename(&staged, &served).unwrap();
        let served_hashes: BTreeMap<String, String> = entries_owned.iter().cloned().collect();

        // Second build: modify 1 file and add 1 new file (9 unchanged)
        let mod_body = "console.log('modified');\n";
        fs::write(from.join("assets/file_0.js"), mod_body).unwrap();
        entries_owned[0].1 = assets::hash(mod_body.as_bytes(), "js");
        let add_body = "console.log('added');\n";
        fs::write(from.join("assets/file_10.js"), add_body).unwrap();
        entries_owned.push(("assets/file_10.js".to_string(), assets::hash(add_body.as_bytes(), "js")));
        let entries_ref2: Vec<(&str, &str)> = entries_owned.iter().map(|(p, h)| (p.as_str(), h.as_str())).collect();

        let reload_stats = stage_public(&from, &served, &staged, &entries_ref2, &served_hashes).unwrap();
        assert_eq!(reload_stats.hardlinked, 9, "unchanged files must be hardlinked from served directory");
        assert_eq!(reload_stats.copied, 2, "only modified and added files should be copied");
        assert_eq!(reload_stats.bytes_copied, (mod_body.len() + add_body.len()) as u64);

        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            for i in 1..10 {
                let rel = format!("assets/file_{i}.js");
                let ino_from = fs::metadata(from.join(&rel)).unwrap().ino();
                let ino_served = fs::metadata(served.join(&rel)).unwrap().ino();
                let ino_staged = fs::metadata(staged.join(&rel)).unwrap().ino();
                assert_eq!(ino_staged, ino_served, "{rel} should share inode with served");
                assert_ne!(ino_staged, ino_from, "{rel} must never be hardlinked from .hermet/public");
            }
            let ino_mod_served = fs::metadata(served.join("assets/file_0.js")).unwrap().ino();
            let ino_mod_staged = fs::metadata(staged.join("assets/file_0.js")).unwrap().ino();
            let ino_mod_from = fs::metadata(from.join("assets/file_0.js")).unwrap().ino();
            assert_ne!(ino_mod_staged, ino_mod_served);
            assert_ne!(ino_mod_staged, ino_mod_from);
        }

        // Mutating .hermet/public in place after staging must not alter served or staged files
        fs::write(from.join("assets/file_1.js"), "CORRUPTED").unwrap();
        fs::write(from.join("assets/file_0.js"), "CORRUPTED").unwrap();
        assert_eq!(fs::read_to_string(served.join("assets/file_1.js")).unwrap(), "console.log(1);\n");
        assert_eq!(fs::read_to_string(staged.join("assets/file_1.js")).unwrap(), "console.log(1);\n");
        assert_eq!(fs::read_to_string(staged.join("assets/file_0.js")).unwrap(), mod_body);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn stage_public_falls_back_to_copy_when_hardlink_fails() {
        let root = std::env::temp_dir().join(format!("hermet-stage-fallback-{}-{}", std::process::id(), token()));
        let _ = fs::remove_dir_all(&root);
        let from = root.join(".hermet/public");
        let served = root.join(".hermet/dev/default/public");
        let staged = root.join(".hermet/dev/default/public.next");
        fs::create_dir_all(&from).unwrap();
        fs::create_dir_all(&served).unwrap();

        let body = "hello world\n";
        let hash = assets::hash(body.as_bytes(), "txt");
        fs::write(from.join("a.txt"), body).unwrap();
        fs::write(served.join("a.txt"), body).unwrap();
        let mut served_hashes = BTreeMap::new();
        served_hashes.insert("a.txt".to_string(), hash.clone());

        let stats = stage_public_with(&from, &served, &staged, &[("a.txt", hash.as_str())], &served_hashes, |_, _| Err(std::io::Error::other("simulated EXDEV"))).unwrap();
        assert_eq!(stats.hardlinked, 0);
        assert_eq!(stats.copied, 1);
        assert_eq!(stats.bytes_copied, body.len() as u64);
        assert_eq!(fs::read_to_string(staged.join("a.txt")).unwrap(), body);

        // Modifying .hermet/public after fallback copy must not alter staged or served files
        fs::write(from.join("a.txt"), "mutated in build").unwrap();
        assert_eq!(fs::read_to_string(staged.join("a.txt")).unwrap(), body);
        assert_eq!(fs::read_to_string(served.join("a.txt")).unwrap(), body);

        let _ = fs::remove_dir_all(&root);
    }

    /// Benchmark comparing polling vs OS file watcher and full-copy vs incremental hardlink staging
    /// on a fixture with 600 public files. Run with:
    /// `cargo test --locked --manifest-path crates/hermet-cli/Cargo.toml --bin hermet -- dev::tests::bench_dev_watcher_and_hardlink_staging --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_dev_watcher_and_hardlink_staging() {
        const NUM_PUBLIC_FILES: usize = 600;
        const FILE_BYTES: usize = 4096;

        let root = std::env::temp_dir().join(format!("hermet-dev-bench-{}-{}", std::process::id(), token()));
        let _ = fs::remove_dir_all(&root);
        let from = root.join(".hermet/public");
        let served = root.join(".hermet/dev/default/public");
        let staged = root.join(".hermet/dev/default/public.next");
        fs::create_dir_all(root.join("src/pages")).unwrap();
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"bench\"\n\n[workspace]\n").unwrap();
        fs::write(root.join("src/lib.rs"), "pub fn main() {}\n").unwrap();
        for i in 0..100 {
            fs::write(root.join(format!("src/pages/page_{i}.html")), format!("<h1>Page {i}</h1>\n")).unwrap();
        }

        // Populate 600 public files (4 KiB each = ~2.4 MiB)
        let mut entries_owned: Vec<(String, String)> = Vec::with_capacity(NUM_PUBLIC_FILES);
        for i in 0..NUM_PUBLIC_FILES {
            let dir = format!("assets/group_{}", i / 50);
            fs::create_dir_all(from.join(&dir)).unwrap();
            let rel = format!("{dir}/asset_{i}.js");
            let mut body = format!("// asset {i}\n");
            body.push_str(&"x".repeat(FILE_BYTES - body.len()));
            fs::write(from.join(&rel), &body).unwrap();
            let hash = assets::hash(body.as_bytes(), "js");
            entries_owned.push((rel, hash));
        }
        let entries_ref: Vec<(&str, &str)> = entries_owned.iter().map(|(p, h)| (p.as_str(), h.as_str())).collect();

        // 1. Idle work over 1 second: polling snapshot vs OS watcher
        let poll_start = Instant::now();
        let mut poll_walks = 0usize;
        let mut poll_entries_statted = 0usize;
        while poll_start.elapsed() < Duration::from_secs(1) {
            poll_entries_statted += snapshot(&[root.clone()]).len();
            poll_walks += 1;
            std::thread::sleep(Duration::from_millis(400));
        }

        let mut os_watcher = OsWatcher::new(&[root.clone()], &root).unwrap();
        let mut drain = BTreeSet::new();
        os_watcher.drain_available(&mut drain);
        let idle_start = Instant::now();
        let mut idle_ticks = 0usize;
        while idle_start.elapsed() < Duration::from_secs(1) {
            assert_eq!(os_watcher.wait_changes(WATCH_POLL_TICK, || false), None);
            idle_ticks += 1;
        }

        // 2. Edit detection latency: polling (400ms poll + 200ms settle) vs OS watcher
        let edit_t0 = Instant::now();
        fs::write(root.join("src/lib.rs"), "pub fn main() { /* edited */ }\n").unwrap();
        let got = os_watcher.wait_changes(Duration::from_secs(2), || false).expect("os watcher edit");
        let os_edit_latency = edit_t0.elapsed();
        assert!(got.iter().any(|p| p == &root.join("src/lib.rs")));

        // 3. Reload staging (600 files, 1 modified, 599 unchanged): full copy vs incremental hardlink
        let t_full = Instant::now();
        let full_stats = stage_public(&from, &served, &staged, &entries_ref, &BTreeMap::new()).unwrap();
        let full_elapsed = t_full.elapsed();
        fs::rename(&staged, &served).unwrap();
        let served_hashes: BTreeMap<String, String> = entries_owned.iter().cloned().collect();

        let mut mod_body = "// asset 0 modified\n".to_string();
        mod_body.push_str(&"y".repeat(FILE_BYTES - mod_body.len()));
        fs::write(from.join(&entries_owned[0].0), &mod_body).unwrap();
        entries_owned[0].1 = assets::hash(mod_body.as_bytes(), "js");
        let entries_ref2: Vec<(&str, &str)> = entries_owned.iter().map(|(p, h)| (p.as_str(), h.as_str())).collect();

        let t_inc = Instant::now();
        let inc_stats = stage_public(&from, &served, &staged, &entries_ref2, &served_hashes).unwrap();
        let inc_elapsed = t_inc.elapsed();

        println!("=== hermet dev watcher & hardlink staging benchmark ({NUM_PUBLIC_FILES} public files, {} KiB) ===", (NUM_PUBLIC_FILES * FILE_BYTES) / 1024);
        println!("Idle (1s):    polling={poll_walks} tree walks ({poll_entries_statted} file stats) | os_watcher=0 tree walks (0 file stats, {idle_ticks} bounded channel waits)");
        println!("Edit latency: polling=200-600ms (400ms poll + 200ms settle) | os_watcher={os_edit_latency:?} (debounce={WATCH_DEBOUNCE:?})");
        println!(
            "Staging:      full_copy={full_elapsed:?} (copied={}, hardlinked={}, bytes={}) | incremental={inc_elapsed:?} (copied={}, hardlinked={}, bytes={})",
            full_stats.copied, full_stats.hardlinked, full_stats.bytes_copied, inc_stats.copied, inc_stats.hardlinked, inc_stats.bytes_copied
        );

        assert_eq!(inc_stats.hardlinked, NUM_PUBLIC_FILES - 1);
        assert_eq!(inc_stats.copied, 1);
        assert_eq!(inc_stats.bytes_copied, FILE_BYTES as u64);

        let _ = fs::remove_dir_all(&root);
    }
}
