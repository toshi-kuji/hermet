//! `hermet dev [--mode <name>] [--port <n>] [--fresh] [--no-build] [--no-watch] [--watch <path>] [--allow-host <name>] [--access-email <address>] [--dir <site folder>]` (2026-11-29).
//!
//! While it runs, a change in the site folder is built and, when the build passes, served in place of the version from
//! before (`run`'s loop, `snapshot`, `launch`), and the page open in the browser loads again (`front.js`); `--no-watch`
//! and `--no-build` turn that off.
//!
//! Runs a site on this machine with `workerd` alone: no Node.js, no Wrangler, nothing sent to Cloudflare.
//!
//! 1. The build is `hermet build`'s (same checks, same steps) without the optimization (`worker-build --dev`; a build
//!    command the site names itself is run as it is), or with `--no-build` the build in place.
//! 2. `workerd` is the pinned one ([`crate::workerd`]).
//! 3. `.hermet/dev/<mode>/` gets the Worker's files, a workerd configuration (`config.capnp`) and small JavaScript
//!    stand-ins (`src/dev/*.js`) for what Cloudflare provides around a Worker:
//!    - public files (a copy of `.hermet/public` made at each start, the pages of static generation included; the next
//!      build rewrites the folder while this version still answers), answered before the Worker as Static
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
//! get|put|delete|list`, `hermet dev cron`, `hermet dev queue <CONSUMER> '<JSON>'` and `hermet dev email <file> --from <address> --to <address>` ([`store`]) read and write the local D1, KV and R2 of a `hermet dev` that is running, run its scheduled job, put a message into a queue it receives from, and hand it an incoming email, from another terminal. The running one leaves where its admin port is
//! (HTTPS on 127.0.0.1, with a per-run certificate and token) in `.hermet/dev/<mode>/admin.json`, for this user only (folder 0700, file 0600 on Unix):
//! written once the site is ready (after the migrations), removed when the run ends.
//!
//! `hermet dev exec [options] -- <command>` ([`exec`]) starts the site the same way, without watching files, runs the command
//! once the site answers, stops the site, and ends with the command's exit status.
//!
//! Not in this version (the command stops and says so, before anything is built): public-file
//! options beyond the folder (`html_handling`, `not_found_handling`). A `.dev.vars` name that is
//! also a D1, KV or R2 binding stops it there too. Cron triggers are not fired on their schedule: `hermet dev cron`
//! runs the scheduled job once, through an entrypoint of `entry.js` that only the admin door is bound to.

use std::{
    collections::BTreeMap,
    fs,
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, ExitCode},
    time::{Duration, Instant},
};

use hermet_build::{credentials, diag::json_string, target, PUBLIC_DIR};

use crate::{
    assets, d1,
    deploy::{self, Built},
    json::Json,
    workerd, Args,
};

mod admin;
mod ai;
mod exec;
mod private;
use admin::AdminFile;
use private::write_private;

const ENTRY_JS: &str = include_str!("dev/entry.js");
const FRONT_JS: &str = include_str!("dev/front.js");
const ACCESS_JS: &str = include_str!("dev/access.js");
const D1_JS: &str = include_str!("dev/d1.js");
const KV_JS: &str = include_str!("dev/kv.js");
const R2_JS: &str = include_str!("dev/r2.js");
const ADMIN_JS: &str = include_str!("dev/admin.js");
const EMAIL_JS: &str = include_str!("dev/email.js");
pub(crate) const EMAIL_MESSAGE_JS: &str = include_str!("dev/email_message.js");
const INCOMING_EMAIL_JS: &str = include_str!("dev/incoming_email.js");
const RATELIMIT_JS: &str = include_str!("dev/ratelimit.js");
const QUEUE_JS: &str = include_str!("dev/queue.js");
const AI_JS: &str = include_str!("dev/ai.js");
const IMAGES_JS: &str = include_str!("dev/images.js");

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
        if name.is_empty()
            || name.starts_with(|c: char| c.is_ascii_digit())
            || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return Err(format!("{VARS_FILE} line {}: {name:?} is not a name (letters, digits and _, not starting with a digit)", i + 1));
        }
        let value = value.trim();
        let value = [('"', '"'), ('\'', '\'')]
            .iter()
            .find_map(|(a, b)| value.strip_prefix(*a)?.strip_suffix(*b))
            .unwrap_or(value);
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
                return Err(format!(
                    "{at}: hermet dev reads path patterns only (not a full URL): {line}"
                ));
            }
            rules.push(HeaderRule {
                pattern: line.to_string(),
                actions: Vec::new(),
            });
            continue;
        }
        let rule = rules
            .last_mut()
            .ok_or_else(|| format!("{at}: a header before any path"))?;
        if let Some(name) = line.strip_prefix('!') {
            rule.actions.push((name.trim().to_string(), None));
        } else {
            let (name, value) = line
                .split_once(':')
                .ok_or_else(|| format!("{at}: expected Name: value"))?;
            rule.actions
                .push((name.trim().to_string(), Some(value.trim().to_string())));
        }
    }
    Ok(rules)
}

/// The rules as the `HEADERS` binding of `front.js`: `[{ "pattern": …, "actions": [[name, value | null], …] }]`.
pub(crate) fn headers_json(rules: &[HeaderRule]) -> String {
    let items: Vec<String> = rules
        .iter()
        .map(|rule| {
            let actions: Vec<String> = rule
                .actions
                .iter()
                .map(|(name, value)| {
                    format!(
                        "[{},{}]",
                        json_string(name),
                        value
                            .as_deref()
                            .map(json_string)
                            .unwrap_or_else(|| "null".to_string())
                    )
                })
                .collect();
            format!(
                "{{\"pattern\":{},\"actions\":[{}]}}",
                json_string(&rule.pattern),
                actions.join(",")
            )
        })
        .collect();
    format!("[{}]", items.join(","))
}

/// The public files as the `FILES` binding of `front.js`: `{ "<path>": { "type": … } }`.
pub(crate) fn files_json(entries: &[assets::Entry]) -> String {
    let items: Vec<String> = entries
        .iter()
        .map(|e| {
            let kind = assets::content_type(&e.path)
                .map(|t| json_string(&t))
                .unwrap_or_else(|| "null".to_string());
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
    /// The Workers AI binding: its name, the answers (the site's `dev/ai.json`, as JSON text), and the files they name, in
    /// the order of the copies under `ai/`
    pub(crate) ai: Option<(String, String, Vec<String>)>,
    /// The Cloudflare Images binding: its name. And, for Hermet's own tests, the folder whose file `error` has the number of
    /// the error to answer with (`HERMET_TEST_IMAGES`)
    pub(crate) images: Option<(String, Option<String>)>,
    /// The name of the binding that reads the public files
    pub(crate) assets: Option<String>,
    /// The public folder as workerd is to open it, the `FILES` JSON and the `HEADERS` JSON; `None` without public files
    pub(crate) public: Option<(String, String, String)>,
    /// The base path of the site ("" at the root)
    pub(crate) base_path: String,
    /// The text of `_redirects` among the public files ("" without one)
    pub(crate) redirects: String,
    /// Host names answered besides `localhost`, `127.0.0.1` and `[::1]` (`--allow-host`), as a request's URL has them
    pub(crate) hosts: Vec<String>,
    /// The person the stand-in for Cloudflare Access signs for (`--access-email`); `None`: there is no stand-in, and no one
    /// is let in
    pub(crate) access_email: Option<String>,
    /// Whether a change of the site's files is built and takes this workerd's place (`front.js`: the open page loads
    /// again by itself, and the connections that stay open are closed)
    pub(crate) watch: bool,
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
pub(crate) fn consumers_json(
    consumers: &[(target::QueueConsumer, target::QueueConsumerSettings)],
) -> String {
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
    Ok(format!(
        "    (name = {0}, {kind} = embed {0}),\n",
        capnp_string(&path)
    ))
}

/// The workerd configuration (Cap'n Proto text). Every name and value goes through [`capnp_string`].
pub(crate) fn config(plan: &Plan) -> Result<String, String> {
    let q = capnp_string;
    let stand_in = |file: &str| {
        format!(
            "modules = [(name = {0}, esModule = embed {0})], compatibilityDate = {1}",
            q(file),
            q(STAND_IN_DATE)
        )
    };
    let mut services = String::new();
    let mut site_bindings = String::new();
    let crons = format!(
        "[{}]",
        plan.crons
            .iter()
            .map(|c| json_string(c))
            .collect::<Vec<_>>()
            .join(",")
    );
    let mut admin_bindings =
        format!("    (name = \"TOKEN\", text = {}),\n    (name = \"FRONT\", service = \"front\"),\n    (name = \"CRON\", service = (name = \"site\", entrypoint = \"HermetDevCron\")),\n    (name = \"CRONS\", json = {}),\n    (name = \"INCOMING\", service = (name = \"site\", entrypoint = \"HermetDevEmail\")),\n", q(&plan.token), q(&crons));
    let consumer_names = format!(
        "[{}]",
        plan.consumers
            .iter()
            .map(|(c, _)| json_string(&c.consumer))
            .collect::<Vec<_>>()
            .join(",")
    );
    admin_bindings.push_str(&format!(
        "    (name = \"CONSUMERS\", json = {}),\n",
        q(&consumer_names)
    ));
    // The Worker's version (Cloudflare's version metadata in production): one value for the run. The Gate names it in
    // what a response is cached under, and the cache stand-in is this run's own, so one deploy is what a run stands for
    site_bindings.push_str(&format!(
        "    (name = {}, json = {}),\n",
        q(hermet_syntax::WORKER_VERSION_BINDING),
        q("{\"id\":\"hermet-dev\"}")
    ));
    // What the Shared Renderer answers the check of the manifest with: here it is asked for the applications of Cloudflare
    // Access the site names (`HermetDevAccess` in entry.js)
    site_bindings.push_str(&format!(
        "    (name = {}, text = \"hermet-dev\"),\n",
        q(hermet_syntax::MANIFEST_CHECK_BINDING)
    ));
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
        admin_bindings.push_str(&format!(
            "    (name = {}, service = {}),\n",
            q(&format!("D1_{name}")),
            q(&service)
        ));
    }
    for name in &plan.kv {
        let service = format!("kv-{name}");
        services.push_str(&format!(
            "    (name = {0}, worker = ({1},\n      durableObjectNamespaces = [(className = \"Namespace\", uniqueKey = {0}, enableSql = true)], durableObjectStorage = (localDisk = \"state\"),\n      bindings = [(name = \"NAMESPACE\", durableObjectNamespace = \"Namespace\")])),\n",
            q(&service),
            stand_in("kv.js")
        ));
        site_bindings.push_str(&format!(
            "    (name = {}, kvNamespace = {}),\n",
            q(name),
            q(&service)
        ));
        admin_bindings.push_str(&format!(
            "    (name = {}, service = {}),\n",
            q(&format!("KV_{name}")),
            q(&service)
        ));
    }
    for name in &plan.r2 {
        let service = format!("r2-{name}");
        services.push_str(&format!(
            "    (name = {0}, worker = ({1},\n      durableObjectNamespaces = [(className = \"Bucket\", uniqueKey = {0}, enableSql = true)], durableObjectStorage = (localDisk = \"state\"),\n      bindings = [(name = \"BUCKET\", durableObjectNamespace = \"Bucket\")])),\n",
            q(&service),
            stand_in("r2.js")
        ));
        site_bindings.push_str(&format!(
            "    (name = {}, r2Bucket = {}),\n",
            q(name),
            q(&service)
        ));
        admin_bindings.push_str(&format!(
            "    (name = {}, service = {}),\n",
            q(&format!("R2_{name}")),
            q(&service)
        ));
    }
    // Email: the binding is the stand-in itself (a wrapped binding), which keeps each message as a file under mail/
    // EmailMessage of cloudflare:email is always there: a site's code can name it without a binding that sends (the
    // reply to an incoming email)
    let mut extension_modules = "    (name = \"cloudflare-internal:email\", internal = true, esModule = embed \"email_message.js\"),\n".to_string();
    if !plan.email.is_empty() {
        services.push_str("    (name = \"mail\", disk = (path = \"mail\", writable = true)),\n");
        extension_modules.push_str(
            "    (name = \"hermet-dev:email\", internal = true, esModule = embed \"email.js\"),\n",
        );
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
        site_bindings.push_str(&format!(
            "    (name = {}, queue = (name = \"queues\", props = (json = {}))),\n",
            q(name),
            q(&props)
        ));
    }
    // Workers AI: the binding is workerd's own, as on Cloudflare, and the requests it makes go to a Worker that answers
    // from the site's dev/ai.json. That Worker calls nothing
    if let Some((name, answers, files)) = &plan.ai {
        let files: String = files
            .iter()
            .enumerate()
            .map(|(i, file)| {
                format!(
                    ", (name = {}, data = embed {})",
                    q(&format!("FILE {file}")),
                    q(&format!("ai/{i}"))
                )
            })
            .collect();
        services.push_str(&format!("    (name = \"ai\", worker = ({},\n      bindings = [(name = \"ANSWERS\", json = {}){files}])),\n", stand_in("ai.js"), q(answers)));
        site_bindings.push_str(&format!("    (name = {}, wrapped = (moduleName = \"cloudflare-internal:ai-api\", innerBindings = [(name = \"fetcher\", service = \"ai\")])),\n", q(name)));
    }
    // Cloudflare Images: the binding is workerd's own, and what it sends out goes to a Worker that gives the original back
    if let Some((name, errors)) = &plan.images {
        let errors = errors.as_ref().map_or(String::new(), |folder| {
            services.push_str(&format!(
                "    (name = \"images-error\", disk = {}),\n",
                q(folder)
            ));
            ",\n      bindings = [(name = \"ERROR\", service = \"images-error\")]".to_string()
        });
        services.push_str(&format!(
            "    (name = \"images\", worker = ({}{errors})),\n",
            stand_in("images.js")
        ));
        site_bindings.push_str(&format!("    (name = {}, wrapped = (moduleName = \"cloudflare-internal:images-api\", innerBindings = [(name = \"fetcher\", service = \"images\")])),\n", q(name)));
    }
    // The public files, as the Worker reads them: what answers a browser for them, without the site behind it
    if let Some(name) = &plan.assets {
        site_bindings.push_str(&format!(
            "    (name = {}, service = (name = \"front\", entrypoint = \"Assets\")),\n",
            q(name)
        ));
    }
    // Durable Objects: the classes are the site's own, exported by its Worker (entry.js passes every export on), so
    // the Worker itself holds their namespaces. Each class keeps its objects on the state disk under its own name
    let mut site_classes = String::new();
    if !plan.classes.is_empty() {
        let namespaces: Vec<String> = plan
            .classes
            .iter()
            .map(|(class, sql)| {
                format!(
                    "(className = {}, uniqueKey = {}, enableSql = {sql})",
                    q(class),
                    q(&format!("class-{class}"))
                )
            })
            .collect();
        site_classes = format!("  durableObjectNamespaces = [{}],\n  durableObjectStorage = (localDisk = \"state\"),\n", namespaces.join(", "));
    }
    for (name, class) in &plan.objects {
        site_bindings.push_str(&format!(
            "    (name = {}, durableObjectNamespace = {}),\n",
            q(name),
            q(class)
        ));
    }
    let extensions = format!("  extensions = [(modules = [\n{extension_modules}  ])],\n");
    for (name, rules) in &plan.email {
        site_bindings.push_str(&format!(
            "    (name = {0}, wrapped = (moduleName = \"hermet-dev:email\", innerBindings = [(name = \"NAME\", text = {0}), (name = \"RULES\", json = {1}), (name = \"STORE\", service = \"mail\")])),\n",
            q(name),
            q(rules)
        ));
    }
    let mut front_bindings = format!(
        "    (name = \"SITE\", service = \"site\"),\n    (name = \"TOKEN\", text = {}),\n",
        q(&plan.token)
    );
    match &plan.public {
        Some((folder, files, headers)) => {
            // allowDotfiles: the disk service otherwise answers 404 under a folder whose name starts with . (/.well-known/security.txt
            // from the site's public/). front.js asks it only for files listed in FILES, so nothing else is reachable
            services.push_str(&format!("    (name = \"public\", disk = (path = {}, writable = false, allowDotfiles = true)),\n", q(folder)));
            front_bindings.push_str(&format!("    (name = \"PUBLIC\", service = \"public\"),\n    (name = \"FILES\", json = {}),\n    (name = \"HEADERS\", json = {}),\n", q(files), q(headers)));
        }
        None => front_bindings.push_str(
            "    (name = \"FILES\", json = \"{}\"),\n    (name = \"HEADERS\", json = \"[]\"),\n",
        ),
    }
    front_bindings.push_str(&format!(
        "    (name = \"REDIRECTS\", text = {}),\n",
        q(&plan.redirects)
    ));
    if !plan.base_path.is_empty() {
        front_bindings.push_str(&format!(
            "    (name = \"BASE_PATH\", text = {}),\n",
            q(&plan.base_path)
        ));
    }
    if plan.watch {
        front_bindings.push_str("    (name = \"WATCH\", text = \"on\"),\n");
    }
    let hosts = format!(
        "[{}]",
        plan.hosts
            .iter()
            .map(|h| json_string(h))
            .collect::<Vec<_>>()
            .join(",")
    );
    front_bindings.push_str(&format!("    (name = \"HOSTS\", json = {}),\n", q(&hosts)));
    front_bindings.push_str("    (name = \"SITE_ACCESS\", service = (name = \"site\", entrypoint = \"HermetDevAccess\")),\n");
    // Cloudflare Access: the front adds the token, and what the site's Worker sends out goes through the same stand-in,
    // which answers for the team's keys. Without the option the Worker's requests go out as they are
    let mut site_outbound = "";
    if let Some(email) = &plan.access_email {
        services.push_str(&format!("    (name = \"access\", worker = ({},\n      bindings = [(name = \"EMAIL\", text = {})])),\n", stand_in("access.js"), q(email)));
        front_bindings.push_str(
            "    (name = \"ACCESS\", service = (name = \"access\", entrypoint = \"Sign\")),\n",
        );
        site_outbound = "  globalOutbound = \"access\",\n";
    }

    let mut modules = "    (name = \"entry.js\", esModule = embed \"entry.js\"),\n    (name = \"incoming_email.js\", esModule = embed \"incoming_email.js\"),\n".to_string();
    for name in &plan.modules {
        modules.push_str(&module_line(name)?);
    }
    let flags: Vec<String> = plan.compatibility_flags.iter().map(|f| q(f)).collect();
    Ok(format!(
        "# Written by hermet dev. Do not edit: it is written again at every start.\n\
using Workerd = import \"/workerd/workerd.capnp\";\n\n\
const config :Workerd.Config = (\n  services = [\n    (name = \"front\", worker = .front),\n    (name = \"site\", worker = .site),\n    (name = \"admin\", worker = .admin),\n    (name = \"state\", disk = (path = \"state\", writable = true)),\n{services}  ],\n  sockets = [\n    (name = \"http\", address = {http}, http = (), service = \"front\"),\n    (name = \"admin\", address = {admin}, https = (tlsOptions = (keypair = (privateKey = embed \"admin-key.pem\", certificateChain = embed \"admin-cert.pem\"))), service = \"admin\"),\n  ],\n{extensions});\n\n\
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
    ENTRY_JS
        .replace("__MAIN__", &format!("./worker/{main_module}"))
        .replace(
            "__MANIFEST_CHECK_PATH__",
            hermet_syntax::MANIFEST_CHECK_PATH,
        )
        .replace(
            "__MANIFEST_CHECK_ACCESS_HEADER__",
            hermet_syntax::MANIFEST_CHECK_ACCESS_HEADER,
        )
}

/// A new token for each launch, including each watch restart.
fn token() -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(std::io::Error::other)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// The names bound in the resolved configuration under `kind` (`d1_databases`, `kv_namespaces`, `r2_buckets`).
fn bound(me: &target::Resolved, kind: &str) -> Vec<String> {
    me.table
        .get(kind)
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|i| i.as_table()?.get("binding")?.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// The bindings that send email in the resolved configuration (`send_email`, where the name is under `name`): the name,
/// and the binding as written, as JSON text.
fn email_bound(me: &target::Resolved) -> Vec<(String, String)> {
    let list = me.table.get("send_email").and_then(|v| v.as_array());
    list.map(|a| {
        a.iter()
            .filter_map(|i| {
                Some((
                    i.as_table()?.get("name")?.as_str()?.to_string(),
                    target::to_json(i),
                ))
            })
            .collect()
    })
    .unwrap_or_default()
}

/// The Rate Limiting bindings in the resolved configuration (`ratelimits`, where the name is under `name`): the name,
/// and the binding as written, as JSON text.
fn ratelimit_bound(me: &target::Resolved) -> Vec<(String, String)> {
    let list = me.table.get("ratelimits").and_then(|v| v.as_array());
    list.map(|a| {
        a.iter()
            .filter_map(|i| {
                Some((
                    i.as_table()?.get("name")?.as_str()?.to_string(),
                    target::to_json(i),
                ))
            })
            .collect()
    })
    .unwrap_or_default()
}

/// The names `entry.js` exports itself, beside everything the site's Worker exports.
const DEV_EXPORTS: [&str; 4] = [
    "HermetDevAccess",
    "HermetDevCron",
    "HermetDevQueue",
    "HermetDevEmail",
];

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
fn revocation_record_line(
    websockets: Option<target::WebSockets>,
    record: Option<target::RevocationRecord>,
) -> Option<&'static str> {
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
pub(crate) fn unsupported(
    me: &target::Resolved,
    mode: &str,
    local_names: &[&str],
) -> Result<Option<String>, String> {
    // Public-file settings beyond the folder itself change which URLs the files answer; the front does not follow them
    if let Some(assets) = me.table.get("assets").and_then(|v| v.as_table()) {
        let extra: Vec<&str> = assets
            .keys()
            .map(String::as_str)
            .filter(|k| !matches!(*k, "directory" | "base_path" | "binding"))
            .collect();
        if !extra.is_empty() {
            return Ok(Some(format!(
                "mode {mode} sets public-file options ({}) that hermet dev does not follow yet",
                extra.join(", ")
            )));
        }
    }
    // A local secret named like a D1, KV, R2, email, Rate Limiting, queue, Durable Object, Workers AI, Images or Static Assets binding would give the Worker two bindings of one name
    let storage: Vec<String> = bound(me, "d1_databases")
        .into_iter()
        .chain(bound(me, "kv_namespaces"))
        .chain(bound(me, "r2_buckets"))
        .chain(email_bound(me).into_iter().map(|(name, _)| name))
        .chain(ratelimit_bound(me).into_iter().map(|(name, _)| name))
        .chain(me.queue_producers().into_iter().map(|(name, _)| name))
        .chain(
            me.durable_object_bindings()
                .into_iter()
                .map(|(name, _)| name),
        )
        .chain(me.ai_binding())
        .chain(me.images_binding())
        .chain(me.assets_binding())
        .collect();
    if let Some(name) = local_names.iter().find(|n| storage.iter().any(|b| b == *n)) {
        return Ok(Some(format!("{VARS_FILE} sets {name}, which is the name of a D1, KV, R2, email, Rate Limiting, queue, Durable Object or Workers AI binding of mode {mode}; give the local value another name")));
    }
    // The local Worker's entry module exports entry points of its own beside the site's exports; a class of the
    // same name would be hidden behind them
    if let Some(class) = me
        .durable_object_classes()
        .into_iter()
        .find(|c| DEV_EXPORTS.contains(&c.name.as_str()))
    {
        return Ok(Some(format!("mode {mode} declares the Durable Object class {}, a name hermet dev uses for an entry point of its own ({}); give the class another name", class.name, DEV_EXPORTS.join(", "))));
    }
    // The session keys are Hermet's own: hermet dev keeps a local one, and a value typed in would take its place
    if let Some(name) = local_names
        .iter()
        .find(|n| n.starts_with(hermet_syntax::SESSION_KEY_PREFIX))
    {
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

/// The largest message Cloudflare's Email Routing takes.
const INCOMING_EMAIL_MAX: usize = 25 * 1024 * 1024;

/// The envelope of `hermet dev email <file> --from <address> --to <address>`: who sends the message and which address
/// it came to. An empty sender is one that servers use, for a notice that a message could not be delivered.
fn envelope<'a>(
    words: &[&str],
    from: Option<&'a str>,
    to: Option<&'a str>,
) -> Result<(&'a str, &'a str), String> {
    let ([_], Some(from), Some(to)) = (words, from, to) else {
        return Err("usage: hermet dev email <file> --from <address> --to <address> [--mode <name>] [--dir <site folder>]".to_string());
    };
    if !(from.is_empty() || one_address(from)) {
        return Err(format!(
            "dev email: --from {from}: give one email address (visitor@example.com)"
        ));
    }
    if !one_address(to) {
        return Err(format!(
            "dev email: --to {to}: give one email address (inbox@example.com)"
        ));
    }
    Ok((from, to))
}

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
    fn post_within(
        &self,
        path: &str,
        body: String,
        wait: Duration,
    ) -> Result<(u16, String), String> {
        let response = self
            .request(reqwest::Method::POST, path, wait)
            .header("content-type", "application/json")
            .body(body)
            .send()
            .map_err(|e| crate::api::chain(&e))?;
        let status = response.status().as_u16();
        Ok((status, response.text().map_err(|e| crate::api::chain(&e))?))
    }

    /// Runs one statement on the local database of `binding`; its rows.
    fn query(&self, binding: &str, sql: &str) -> Result<Vec<Json>, String> {
        let (status, text) = self.post(
            &format!("/d1/{binding}/query"),
            format!("[{{\"sql\":{}}}]", json_string(sql)),
        )?;
        let json = Json::parse(&text)
            .ok_or_else(|| format!("the local database answered {status}: {text}"))?;
        if let Some(error) = json.get("error").and_then(Json::str) {
            return Err(error.to_string());
        }
        Ok(json
            .list()
            .first()
            .and_then(|r| r.get("results"))
            .map(|r| r.list().to_vec())
            .unwrap_or_default())
    }

    /// Applies one migration file and its record, together or not at all.
    fn apply(&self, binding: &str, m: &d1::Migration) -> Result<(), String> {
        let body = format!(
            "{{\"sql\":{},\"record\":{{\"sql\":{},\"params\":[{},{}]}}}}",
            json_string(&m.sql),
            json_string(&format!(
                "INSERT INTO {} (name, sha256) VALUES (?1, ?2)",
                d1::HISTORY
            )),
            json_string(&m.name),
            json_string(&m.sha256)
        );
        let (status, text) = self.post(&format!("/d1/{binding}/apply"), body)?;
        match Json::parse(&text) {
            Some(json) if json.get("success") == Some(&Json::Bool(true)) => Ok(()),
            Some(json) => Err(json
                .get("error")
                .and_then(Json::str)
                .unwrap_or(&text)
                .to_string()),
            None => Err(format!("the local database answered {status}: {text}")),
        }
    }
}

/// Applies the files of `folder` not applied yet to the local database of `binding`. Returns (applied now, applied before).
fn migrate(admin: &Admin, binding: &str, folder: &Path) -> Result<(usize, usize), String> {
    let files = d1::read_folder(folder)?;
    admin.query(binding, d1::CREATE_HISTORY)?;
    let recorded: Vec<(String, String)> = admin
        .query(
            binding,
            &format!("SELECT name, sha256 FROM {} ORDER BY name", d1::HISTORY),
        )?
        .iter()
        .filter_map(|r| {
            Some((
                r.get("name")?.str()?.to_string(),
                r.get("sha256")?.str()?.to_string(),
            ))
        })
        .collect();
    let plan = d1::plan(files, &recorded)?;
    for m in &plan.pending {
        admin.apply(binding, m).map_err(|why| {
            format!(
                "{} was refused ({why}); it and the files after it were not applied",
                m.name
            )
        })?;
    }
    Ok((plan.pending.len(), plan.applied.len()))
}

/// Starts workerd in `folder`. On Linux it is told to stop when this process ends (so that stopping `hermet dev` in any
/// way does not leave a server holding the port).
/// `admin` is its admin socket. Its output goes to `log`, when there is one.
fn start(
    bin: &Path,
    folder: &Path,
    admin: TcpListener,
    log: Option<&Path>,
) -> Result<Child, String> {
    let mut command = credentials::command(bin);
    command.args(["serve", "config.capnp"]).current_dir(folder);
    if let Some(log) = log {
        let open = || -> std::io::Result<_> {
            write_private(log, "")?;
            let file = fs::OpenOptions::new().append(true).open(log)?;
            Ok((file.try_clone()?, file))
        };
        let (out, err) = open().map_err(|e| format!("cannot write {} ({e})", log.display()))?;
        command.stdout(out).stderr(err);
    }
    stop_with_parent(&mut command);
    let child = workerd::spawn_with_socket(&mut command, "admin", admin)
        .map_err(|e| format!("cannot start {} ({e})", bin.display()))?;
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
/// The signal that told this process to stop (0: none).
static STOP_SIGNAL: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// The number of the signal that told this process to stop (0: none).
fn stop_signal() -> i32 {
    STOP_SIGNAL.load(std::sync::atomic::Ordering::SeqCst)
}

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
        fn signal(
            signum: std::os::raw::c_int,
            handler: extern "C" fn(std::os::raw::c_int),
        ) -> usize;
        fn kill(pid: std::os::raw::c_int, sig: std::os::raw::c_int) -> std::os::raw::c_int;
    }
    const SIGHUP: std::os::raw::c_int = 1;
    const SIGINT: std::os::raw::c_int = 2;
    const SIGTERM: std::os::raw::c_int = 15;
    extern "C" fn forward(signum: std::os::raw::c_int) {
        STOP_SIGNAL.store(signum, Ordering::SeqCst);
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

// Leave .hermet and .hermet/dev with their usual permissions. Restrict each mode and
// its storage before making the session key or starting workerd.
fn prepare_storage(folder: &Path, email: bool) -> std::io::Result<()> {
    if let Some(parent) = folder.parent() {
        fs::create_dir_all(parent)?;
    }
    private_dir(folder)?;
    private_dir(&folder.join("state"))?;
    let mail = folder.join("mail");
    // A previous run may have saved messages for a binding the site no longer uses.
    // A dangling link still needs a diagnostic even though try_exists follows it.
    if email || (cfg!(unix) && (mail.is_symlink() || mail.try_exists()?)) {
        private_dir(&mail)?;
    }
    Ok(())
}

#[cfg(unix)]
fn private_dir(path: &Path) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};

    match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => return Ok(()),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let meta = fs::symlink_metadata(path)?;
    if meta.is_symlink() {
        // The target may also be used outside Hermet. Never change its permissions.
        let target = fs::metadata(path).map_err(|e| {
            Error::new(
                e.kind(),
                format!("cannot follow {} to its directory: {e}", path.display()),
            )
        })?;
        if !target.is_dir() {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                format!("{} must link to a directory", path.display()),
            ));
        }
        if target.mode() & 0o077 != 0 {
            return Err(Error::new(ErrorKind::PermissionDenied, format!(
                "{} links to a directory with permissions for group or others. If the directory is dedicated to Hermet, run chmod 700 on it. If it is shared, point the link to a separate private directory instead.",
                path.display()
            )));
        }
        return Ok(());
    }
    if !meta.is_dir() {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            format!("expected a directory at {}", path.display()),
        ));
    }
    // Repair an older directory through its handle only if it is still the one we checked.
    let dir = fs::File::open(path)?;
    let opened = dir.metadata()?;
    if (meta.dev(), meta.ino()) != (opened.dev(), opened.ino()) {
        return Err(Error::other(format!(
            "directory changed while opening {}",
            path.display()
        )));
    }
    dir.set_permissions(fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn private_dir(path: &Path) -> std::io::Result<()> {
    fs::create_dir_all(path)
}

/// The mode's local session key: the one in the state folder, or a new one written there (for this user only) when
/// there is none or the file does not hold a key.
fn local_session_key(state: &Path) -> Result<String, String> {
    let file = state.join(SESSION_KEY_FILE);
    if let Some(key) = fs::read_to_string(&file)
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|text| hermet_syntax::session_key_value_ok(text))
    {
        return Ok(key);
    }
    let key = crate::deploy::new_session_key()?;
    write_private(&file, &key).map_err(|e| format!("cannot write {}: {e}", file.display()))?;
    Ok(key)
}

/// A KV key as one path segment: everything but unreserved characters as `%XX` of its UTF-8 bytes.
pub(crate) fn path_segment(key: &str) -> String {
    key.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// `hermet dev d1 <BINDING> "<SQL>" | --file <file>`, `hermet dev kv <BINDING> get|put|delete|list …`, `hermet dev r2 <BINDING>
/// get|put|delete|list …`, `hermet dev cron`, `hermet dev queue …` and `hermet dev email <file> --from <address> --to
/// <address>`: the local D1, KV and R2, the scheduled job, the consumers and the handler of incoming email of a
/// `hermet dev` that is running for the mode, through its admin door (`admin.json` says where it is). Nothing here
/// reaches Cloudflare, and no Cloudflare token is read.
fn store(kind: &str, args: &[String]) -> Result<ExitCode, String> {
    let usage = "usage: hermet dev d1 <BINDING> \"<SQL>\" | --file <file> [--mode <name>] [--dir <site folder>]\n       hermet dev r2 <BINDING> get <key> | put <key> --path <file> [--content-type <type>] | delete <key> | list [--prefix <p>]  [--mode <name>] [--dir <site folder>]\n       hermet dev kv <BINDING> get <key> | put <key> <value> [--ttl <seconds>] | put <key> --path <file> [--ttl <seconds>] | delete <key> | list [--prefix <p>]  [--mode <name>] [--dir <site folder>]\n       hermet dev cron [--cron \"<expression>\"] [--mode <name>] [--dir <site folder>]\n       hermet dev queue <CONSUMER> '<JSON>' [--mode <name>] [--dir <site folder>]\n       hermet dev email <file> --from <address> --to <address> [--mode <name>] [--dir <site folder>]";
    // Options, then the words. After a lone `--` every argument is a word, so SQL or a value may start with `--`
    let (
        mut ttl,
        mut prefix,
        mut cron,
        mut from_file,
        mut sql_file,
        mut content_type,
        mut sender,
        mut recipient,
        mut options,
        mut words,
    ) = (
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        Vec::new(),
        Vec::new(),
    );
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
            "--from" if kind == "email" => sender = Some(it.value("--from")?.to_string()),
            "--to" if kind == "email" => recipient = Some(it.value("--to")?.to_string()),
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
        let queue_usage =
            "usage: hermet dev queue <CONSUMER> '<JSON>' [--mode <name>] [--dir <site folder>]";
        let [_, message] = words[..] else {
            return Err(queue_usage.to_string());
        };
        if Json::parse(message).is_none() {
            return Err(format!(
                "dev queue: the message is not JSON: {message}\n{queue_usage}"
            ));
        }
    }
    // The message is a file, and both addresses of the envelope are given: neither is read from the message's headers,
    // which can say something else
    let envelope = if kind == "email" {
        Some(envelope(&words, sender.as_deref(), recipient.as_deref())?)
    } else {
        None
    };
    let binding = if matches!(kind, "cron" | "email") {
        ""
    } else {
        *words.first().ok_or(usage)?
    };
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
        return Err(format!(
            "dev {kind}: --prefix goes with kv list and r2 list only"
        ));
    }
    // A key that is empty, . or .. cannot be a KV key (Cloudflare refuses them too), and as a path it would name the list
    if kind == "kv" {
        if let [_, "get" | "put" | "delete", key, ..] = words[..] {
            if matches!(key, "" | "." | "..") {
                return Err(format!("dev kv: {key:?} cannot be a key"));
            }
        }
    }
    if !matches!(kind, "cron" | "email")
        && (binding.is_empty()
            || !binding
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_'))
    {
        return Err(format!("dev {kind}: {binding:?} is not a binding name"));
    }
    // What to send
    let (method, path, body) = match (kind, words.get(1..).unwrap_or_default()) {
        ("cron", _) => (
            "POST",
            "/cron".to_string(),
            Some(cron.clone().unwrap_or_default()),
        ),
        ("email", _) => {
            let (from, to) = envelope.unwrap_or_default();
            from_file = words.first().map(PathBuf::from);
            (
                "POST",
                format!("/email?from={}&to={}", path_segment(from), path_segment(to)),
                Some(String::new()),
            )
        }
        // The message is JSON already (checked above): it goes in as it was typed
        ("queue", [message]) => (
            "POST",
            "/queue".to_string(),
            Some(format!(
                "{{\"consumer\":{},\"body\":{message}}}",
                json_string(binding)
            )),
        ),
        // One statement as a word, or a file of statements (--file): one of the two
        ("d1", [sql]) if sql_file.is_none() => (
            "POST",
            format!("/d1/{binding}/query"),
            Some(format!("[{{\"sql\":{}}}]", json_string(sql))),
        ),
        ("d1", []) if sql_file.is_some() => {
            ("POST", format!("/d1/{binding}/file"), Some(String::new()))
        }
        // An R2 key goes in the query, so that / . and .. in it are only characters
        ("r2", ["get", key]) if !key.is_empty() => (
            "GET",
            format!("/r2/{binding}/object?key={}", path_segment(key)),
            None,
        ),
        ("r2", ["put", key]) if !key.is_empty() && from_file.is_some() => (
            "PUT",
            format!("/r2/{binding}/object?key={}", path_segment(key)),
            Some(String::new()),
        ),
        ("r2", ["delete", key]) if !key.is_empty() => (
            "DELETE",
            format!("/r2/{binding}/object?key={}", path_segment(key)),
            None,
        ),
        ("r2", ["list"]) => (
            "GET",
            format!(
                "/r2/{binding}/list{}",
                prefix
                    .as_deref()
                    .map(|p| format!("?prefix={}", path_segment(p)))
                    .unwrap_or_default()
            ),
            None,
        ),
        ("kv", ["get", key]) => ("GET", format!("/kv/{binding}/{}", path_segment(key)), None),
        // The value is the word after the key, or the bytes of --path: one of the two
        ("kv", ["put", key, rest @ ..]) if rest.len() + usize::from(from_file.is_some()) == 1 => {
            let query = match &ttl {
                Some(t) if t.bytes().all(|b| b.is_ascii_digit()) && !t.is_empty() => {
                    format!("?expiration_ttl={t}")
                }
                Some(t) => return Err(format!("dev kv: --ttl {t} is not a number of seconds")),
                None => String::new(),
            };
            (
                "PUT",
                format!("/kv/{binding}/{}{query}", path_segment(key)),
                Some(rest.first().map(|v| v.to_string()).unwrap_or_default()),
            )
        }
        ("kv", ["delete", key]) => (
            "DELETE",
            format!("/kv/{binding}/{}", path_segment(key)),
            None,
        ),
        ("kv", ["list"]) => (
            "GET",
            format!(
                "/kv/{binding}/{}",
                prefix
                    .as_deref()
                    .map(|p| format!("?prefix={}", path_segment(p)))
                    .unwrap_or_default()
            ),
            None,
        ),
        _ => return Err(usage.to_string()),
    };
    // kv put <key> --path <file>: the file's bytes are the value (for a value that is not text). Read once every
    // argument has been checked
    let file_value = match from_file.as_ref().or(sql_file.as_ref()) {
        Some(path) => Some(
            fs::read(path)
                .map_err(|e| format!("dev {kind}: cannot read {} ({e})", path.display()))?,
        ),
        None => None,
    };
    // Cloudflare refuses such a message before the Worker sees it
    if kind == "email"
        && file_value
            .as_ref()
            .is_some_and(|bytes| bytes.len() > INCOMING_EMAIL_MAX)
    {
        return Err("dev email: the message is larger than 25 MiB, the most Cloudflare's Email Routing takes".to_string());
    }
    // Where the running hermet dev is
    let file = dir.join(".hermet").join("dev").join(&mode).join(ADMIN_FILE);
    let not_running = || {
        format!(
            "no hermet dev is running for mode {mode} in {} (start it with hermet dev{})",
            dir.display(),
            if mode == "default" {
                String::new()
            } else {
                format!(" --mode {mode}")
            }
        )
    };
    let Ok(text) = fs::read_to_string(&file) else {
        println!("Failed: {}", not_running());
        return Ok(ExitCode::from(1));
    };
    let admin = Admin::read(&text)?;
    // Ten minutes for what carries a file (an SQL file, an object, a value from a file): it can be large. Fifteen for
    // the scheduled job, which answers when it has ended. One minute for the rest (a statement, a key, a list)
    let carries_file = sql_file.is_some()
        || from_file.is_some()
        || (kind == "r2" && matches!(words.get(1), Some(&"get")));
    let wait = if matches!(kind, "cron" | "queue" | "email") {
        CRON_WAIT
    } else if carries_file {
        LONG_WAIT
    } else {
        SHORT_WAIT
    };
    let method = reqwest::Method::from_bytes(method.as_bytes()).map_err(|e| e.to_string())?;
    let mut request = admin.request(method.clone(), &path, wait);
    if let Some(kind_of) = &content_type {
        request = request.header("x-object-content-type", kind_of);
    }
    if let Some(body) = body {
        request = request.body(file_value.unwrap_or_else(|| body.into_bytes()));
    }
    let response = match request.send() {
        Ok(r) => r,
        // A stopped server or a different TLS identity. Never try plaintext.
        Err(e) if e.is_connect() => {
            println!("Failed: {} or its certificate changed. Stop and restart hermet dev for mode {mode}", not_running());
            return Ok(ExitCode::from(1));
        }
        Err(e) => return Err(crate::api::chain(&e)),
    };
    let status = response.status().as_u16();
    let bytes = response.bytes().map_err(|e| crate::api::chain(&e))?;
    let text = String::from_utf8_lossy(&bytes);
    let fail = |why: String| {
        println!("Failed: {}", hermet_syntax::display_text(&why));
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
        ("email", 200) => {
            let json = Json::parse(&text).ok_or_else(|| format!("the local email answered: {}", text.trim()))?;
            let (from, to) = envelope.unwrap_or_default();
            for address in json.get("forwarded").map(Json::list).unwrap_or_default().iter().filter_map(Json::str) {
                println!("Forwarded to {} (not sent)", hermet_syntax::display_text(address));
            }
            if let Some(reply) = json.get("reply").filter(|reply| **reply != Json::Null) {
                let field = |name: &str| reply.get(name).and_then(Json::str).unwrap_or("?");
                println!("Reply from {} to {} (not sent):", hermet_syntax::display_text(field("from")), hermet_syntax::display_text(field("to")));
                for line in field("raw").lines() {
                    println!("  {}", hermet_syntax::display_text(line));
                }
            }
            match (json.get("outcome").and_then(Json::str), json.get("rejected").and_then(Json::str)) {
                (Some("ok"), None) => {
                    println!("Done: the site accepted the message (from {}, to {to})", if from.is_empty() { "nobody" } else { from });
                    Ok(ExitCode::SUCCESS)
                }
                (Some("ok"), Some(why)) => fail(format!("the site rejected the message for good: {why}")),
                (Some("exception"), _) => fail("the site did not accept the message for now (a temporary failure: the sender's server may send it again). The error is in the output of hermet dev".to_string()),
                (Some("no email handler"), _) => fail("the site's Worker has no handler of incoming email (#[event(email)], which calls hermet::incoming_email)".to_string()),
                (other, _) => fail(format!("the handler of incoming email ended with {}", other.unwrap_or("?"))),
            }
        }
        // The handler stopped without an answer: a panic of the site's code
        ("email", 500) => fail("the site's handler stopped without an answer, so the message was not accepted (Cloudflare counts that as a failure too). The error is in the output of hermet dev".to_string()),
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

pub(crate) fn run(args: &[String]) -> Result<ExitCode, String> {
    if let Some(("exec", rest)) = args.split_first().map(|(a, rest)| (a.as_str(), rest)) {
        return exec::run(rest);
    }
    if let Some((kind @ ("d1" | "kv" | "r2" | "cron" | "queue" | "email"), rest)) =
        args.split_first().map(|(a, rest)| (a.as_str(), rest))
    {
        return store(kind, rest);
    }
    let Asked {
        mut site,
        port,
        fresh,
        no_watch,
        watch,
    } = options(args, "dev")?;
    site.port = port.unwrap_or(8787);
    site.watch = !(site.no_build || no_watch);
    let watching = site.watch;
    // A --watch path that is not there is a mistake in the command, said before anything is built
    if let Some(missing) = watch.iter().find(|path| !path.exists()) {
        return Err(format!(
            "dev: --watch {}: no such file or folder",
            missing.display()
        ));
    }
    let Some(_lock) = lock(&site) else {
        return Ok(ExitCode::from(1));
    };
    let mut roots = vec![site.dir.clone()];
    roots.extend(watch);
    // Looked at before the first build: a file saved while it runs is a change to build
    let mut seen = if watching {
        snapshot(&roots)
    } else {
        BTreeMap::new()
    };
    let mut live: Option<Live> = None;
    let first = launch(&site, fresh, &mut live, || false)?;
    if first == Launched::No {
        return Ok(ExitCode::from(1));
    }
    if watching {
        lock_written_by_build(&mut seen, &snapshot(&roots), &build_lock(&site.dir));
    }
    // Told to stop (a signal, on Linux and macOS): that is how hermet dev is meant to end, so the status is 0 whichever
    // is seen first, the signal or workerd ending because of it. Otherwise workerd's own end decides
    let ended = |status: std::process::ExitStatus| {
        Ok(if stopping() || status.success() {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(1)
        })
    };
    // Without watching: until workerd ends, or until this process is told to stop (SIGTERM, then SIGKILL after STOP_WAIT)
    if !watching {
        let Some(mut only) = live else {
            return Ok(ExitCode::from(1));
        };
        return wait_until_stopped(&mut only.child, STOP_WAIT, stopping, forget_child);
    }
    // Watching: a change in the site folder (or under --watch) is built while the version from before is still served;
    // a build that passes takes its place, one that fails leaves it
    println!("  Watching {} for changes: a change is built, and a build that passes is served in place of this one (--no-watch turns this off)", roots.iter().map(|r| r.display().to_string()).collect::<Vec<_>>().join(", "));
    // Builds in a row during which watched files changed and whose output was the one already served. A file saved
    // during a build is built next; a build that writes into what is watched would go on like that for ever, so after
    // three such builds what changed is taken as seen. Nothing a visitor would see is lost: the output was the same
    let mut same_again = 0;
    let mut look_again = LOOK_EVERY;
    // Builds in a row that passed and were not served, because files had changed again meanwhile
    let mut passed_over = 0;
    loop {
        if let Some(running) = live.as_mut() {
            if let Some(status) = running
                .child
                .try_wait()
                .map_err(|e| format!("cannot watch workerd ({e})"))?
            {
                return ended(status);
            }
        }
        if stopping() {
            if let Some(running) = live.take() {
                running.stop();
            }
            return Ok(ExitCode::SUCCESS);
        }
        std::thread::sleep(look_again);
        let looked = Instant::now();
        let mut now = snapshot(&roots);
        // In a folder with very many files a look takes longer: then there are fewer, so that looking stays a small part
        look_again = LOOK_EVERY.max(looked.elapsed() * 10);
        // (after a build that was not served there is always one more: what had changed can be back as it was by now)
        if now == seen && passed_over == 0 {
            continue;
        }
        // Wait until an editor or a checkout has finished writing: two looks in a row that agree
        // (told to stop meanwhile: files that keep changing must not hold that back)
        while !stopping() {
            std::thread::sleep(SETTLED_AFTER);
            let again = snapshot(&roots);
            if again == now {
                break;
            }
            now = again;
        }
        if stopping() {
            continue;
        }
        let changed = changed_between(&seen, &now);
        println!();
        if changed.is_empty() {
            println!(
                "Building again: the files are as they were for the build that was not served"
            );
        } else {
            println!(
                "Changed: {}{}. Building",
                changed
                    .iter()
                    .take(5)
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", "),
                if changed.len() > 5 {
                    format!(" and {} more", changed.len() - 5)
                } else {
                    String::new()
                }
            );
        }
        seen = now;
        // A build that passes while files have changed again is of files that are no longer there: the next one has them,
        // and the open page would load twice. At most two in a row are passed over, so that files that keep changing
        // (or a build that writes into what is watched) do not keep every new build from being served
        let changed_again = || {
            let after = snapshot(&roots);
            let mut before = seen.clone();
            lock_written_by_build(&mut before, &after, &build_lock(&site.dir));
            passed_over < PASSED_OVER_AT_MOST && after != before
        };
        let outcome = match launch(&site, false, &mut live, changed_again) {
            Ok(outcome) => outcome,
            Err(why) => {
                println!("Failed: {why}");
                Launched::No
            }
        };
        if stopping() {
            continue;
        }
        if outcome == Launched::PassedOver {
            passed_over += 1;
            println!(
                "Built, and files changed again meanwhile: not served. The next build has them"
            );
        } else {
            passed_over = 0;
        }
        if outcome == Launched::No {
            println!(
                "  {}. Waiting for the next change",
                if live.is_some() {
                    "The version from before is still served"
                } else {
                    "Nothing is served now"
                }
            );
        }
        let after = snapshot(&roots);
        lock_written_by_build(&mut seen, &after, &build_lock(&site.dir));
        if after != seen && outcome == Launched::Same {
            same_again += 1;
            if same_again >= 3 {
                let wrote = changed_between(&seen, &after);
                println!("  {} changed during each of the last 3 builds, and each build was the same as what is served: not built again for that", wrote.iter().take(5).map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "));
                seen = after;
                same_again = 0;
            }
        } else {
            same_again = 0;
        }
    }
}

/// The arguments of `hermet dev` and of `hermet dev exec`, before the command's own defaults.
struct Asked {
    site: Site,
    port: Option<u16>,
    fresh: bool,
    no_watch: bool,
    watch: Vec<PathBuf>,
}

/// Reads the options of `command` (`dev`, `dev exec`). The site's port is left at 0: the command sets it.
fn options(args: &[String], command: &str) -> Result<Asked, String> {
    // Take out this command's own flags before deploy::common rejects them as unknown
    let (
        mut port,
        mut fresh,
        mut no_build,
        mut no_watch,
        mut watch,
        mut hosts,
        mut access_email,
        mut rest,
    ) = (
        None,
        false,
        false,
        false,
        Vec::new(),
        Vec::new(),
        None,
        Vec::new(),
    );
    let mut it = Args::new(args);
    while let Some(arg) = it.next() {
        match arg {
            "--port" => {
                let value = it.value("--port")?;
                port = Some(
                    value
                        .parse()
                        .ok()
                        .filter(|p| *p != 0)
                        .ok_or_else(|| format!("--port: {value} is not a port number"))?,
                );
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
    let (env, dir, extra) = deploy::common(&rest, command)?;
    if let Some(extra) = extra.first() {
        return Err(format!("{command}: unexpected argument: {extra}"));
    }
    Ok(Asked {
        site: Site {
            env,
            dir,
            port: 0,
            to_log: false,
            no_build,
            hosts,
            access_email,
            watch: false,
        },
        port,
        fresh,
        no_watch,
        watch,
    })
}

/// Holds the site's mode for this run. `None` when another one has it (the reason is printed).
fn lock(site: &Site) -> Option<fs::File> {
    admin::lock_mode(&site.dir, site.env.as_deref().unwrap_or("default"))
        .map_err(|why| {
            println!(
                "Failed: {}. Nothing was started",
                hermet_syntax::display_text(&why)
            )
        })
        .ok()
}

/// What `hermet dev` was asked to serve.
struct Site {
    env: Option<String>,
    dir: PathBuf,
    /// 0: one the operating system gives as workerd starts to listen (`hermet dev exec`; read from the log, so with `to_log`)
    port: u16,
    /// workerd's output goes to [`exec::LOG_FILE`] in the mode's folder, not to this process's output
    to_log: bool,
    no_build: bool,
    /// `--allow-host`: names answered besides this machine's own
    hosts: Vec<String>,
    /// `--access-email`: the person the stand-in for Cloudflare Access signs for
    access_email: Option<String>,
    /// Changes are built and served while it runs (`hermet dev` without `--no-watch` and `--no-build`)
    watch: bool,
}

/// The address given to `--access-email`: one address, as Cloudflare Access gives it to the site.
fn email_address(value: &str) -> Result<String, String> {
    if !one_address(value) {
        return Err(format!(
            "dev: --access-email {value}: give one email address (clerk@example.com)"
        ));
    }
    Ok(value.to_string())
}

/// Whether `value` is one email address: something before one `@` and something after it, with no space and no comma.
fn one_address(value: &str) -> bool {
    let parts = value
        .split_once('@')
        .filter(|(name, host)| !name.is_empty() && !host.is_empty() && !host.contains('@'));
    parts.is_some() && !value.contains(|c: char| c.is_whitespace() || c.is_control() || c == ',')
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
    let others: std::collections::BTreeSet<&str> = apps
        .iter()
        .map(|(team, _)| team.as_str())
        .filter(|other| other != team)
        .collect();
    let others = if others.is_empty() {
        String::new()
    } else {
        format!(
            ". Applications of another team ({}) answer 403 here",
            others.into_iter().collect::<Vec<_>>().join(", ")
        )
    };
    Some(format!("Cloudflare Access: a stand-in lets every request in as {email}, for the applications of the team {team} (no login, and no policy is looked at){others}"))
}

/// A name given to `--allow-host`, in the form a request's URL has it, which is what the front compares with: lower
/// case, an IPv6 address in brackets and in its short form (`[fd12:0:0:0:0:0:0:1]` is kept as `[fd12::1]`), an IPv4
/// address as four decimal numbers (`0x7f.1` is kept as `127.0.0.1`). Only a host name: a scheme, a port or a path is a
/// mistake in the command, said before anything is built.
fn allowed_host(value: &str) -> Result<String, String> {
    let name = value.to_ascii_lowercase();
    let bracketed = name.starts_with('[')
        && name.ends_with(']')
        && name.len() > 2
        && name[1..name.len() - 1]
            .chars()
            .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.');
    let plain = !name.is_empty()
        && !name.starts_with(['.', '-'])
        && !name.ends_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    // The name is only a host by now; a URL made of it gives the host the way URLs write it (the URL standard's rules,
    // the same ones `URL.hostname` follows in the front)
    let host = if bracketed || plain {
        reqwest::Url::parse(&format!("http://{name}/"))
            .ok()
            .and_then(|url| url.host_str().map(str::to_string))
    } else {
        None
    };
    host.ok_or_else(|| format!("dev: --allow-host {value}: give a host name only, without a scheme, a port or a path (dev.example.test; an IPv6 address in brackets)"))
}

/// A running workerd and the `admin.json` that points to it (removed when this is dropped).
struct Live {
    child: Child,
    port: u16,
    /// The base path of the site ("" at the root)
    base_path: String,
    #[allow(dead_code)]
    admin_file: AdminFile,
    /// The way to the one that runs, to say that another takes its place
    admin: Admin,
    record: (crate::record::Record, crate::record::Facts),
    /// Local variables and migration files, which are outside the build record.
    signature: u64,
}

/// How often the watched files are looked at.
const LOOK_EVERY: Duration = Duration::from_millis(100);

/// How long the files have to stay as they are before a change is built.
const SETTLED_AFTER: Duration = Duration::from_millis(50);

/// How many builds in a row are not served because files changed again while they ran.
const PASSED_OVER_AT_MOST: u32 = 2;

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
fn wait_until_stopped(
    child: &mut Child,
    grace: Duration,
    is_stopping: impl Fn() -> bool,
    send_term: impl Fn() -> bool,
) -> Result<ExitCode, String> {
    loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|e| format!("cannot wait for workerd ({e})"))?
        {
            forget_child();
            return Ok(if is_stopping() || status.success() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            });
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
    fn walk(
        dir: &Path,
        top: bool,
        walked: &mut std::collections::BTreeSet<PathBuf>,
        found: &mut Found,
    ) {
        // The real path, so that a link back to a folder above ends here
        if !walked.insert(fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf())) {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !watched(&name) || (top && matches!(&*name, "build" | "target")) {
                continue;
            }
            // What the name leads to (a link is followed)
            let Ok(meta) = fs::metadata(entry.path()) else {
                continue;
            };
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
    let workspace = |folder: &Path| {
        fs::read_to_string(folder.join("Cargo.toml"))
            .is_ok_and(|text| text.lines().any(|line| line.trim() == "[workspace]"))
    };
    let root = dir
        .ancestors()
        .find(|folder| workspace(folder))
        .unwrap_or(&dir);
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
fn lock_written_by_build(
    seen: &mut BTreeMap<PathBuf, (Option<std::time::SystemTime>, u64)>,
    after: &BTreeMap<PathBuf, (Option<std::time::SystemTime>, u64)>,
    lock: &Path,
) {
    for (path, state) in after {
        // Compared by the real path: a root may be spelled another way than the site folder (`.`, a link, --watch)
        if path.file_name().is_some_and(|name| name == "Cargo.lock")
            && seen.get(path) != Some(state)
            && fs::canonicalize(path).is_ok_and(|real| real == lock)
        {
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
    !(name.starts_with('.')
        || matches!(name, "node_modules" | "4913")
        || name.ends_with('~')
        || name.ends_with(".swp")
        || name.ends_with(".swx")
        || name.ends_with(".tmp"))
}

/// The files that differ between two snapshots (added, removed, or changed).
fn changed_between(
    before: &BTreeMap<PathBuf, (Option<std::time::SystemTime>, u64)>,
    after: &BTreeMap<PathBuf, (Option<std::time::SystemTime>, u64)>,
) -> Vec<PathBuf> {
    let mut names: Vec<PathBuf> = after
        .iter()
        .filter(|(path, what)| before.get(*path) != Some(what))
        .map(|(path, _)| path.clone())
        .collect();
    names.extend(
        before
            .keys()
            .filter(|path| !after.contains_key(*path))
            .cloned(),
    );
    names
}

/// How a [`launch`] ended.
#[derive(Clone, Copy, PartialEq)]
enum Launched {
    /// A new workerd serves the build
    New,
    /// The build is the one already served: nothing was restarted
    Same,
    /// The build passed, and it was not served: files changed again while it ran
    PassedOver,
    /// It stopped, with its reason printed
    No,
}

/// One build and start: what `hermet dev` does once at start, and again for each change while watching. A version in `live` is served until the new build has passed; it is stopped
/// just before the new one starts, and `live` is the new one when this returns `Launched::New`. `changed_again` is asked
/// before that, once the build has passed: whether a later build is to be served in this one's place.
fn launch(
    site: &Site,
    fresh: bool,
    live: &mut Option<Live>,
    changed_again: impl Fn() -> bool,
) -> Result<Launched, String> {
    let (env, dir, port, no_build) = (&site.env, &site.dir, site.port, site.no_build);
    let workerd = workerd::Checked::begin();
    // Local secret values are read first: a line that cannot be read stops before anything is built
    let vars_file = dir.join(VARS_FILE);
    let local = match fs::read_to_string(&vars_file) {
        Ok(found) => parse_vars(&found)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(format!("cannot read {} ({e})", vars_file.display())),
    };
    let local_names: Vec<&str> = local.iter().map(|(n, _)| n.as_str()).collect();
    let Some(Built {
        me,
        mode,
        modules,
        main_module,
        public,
        record,
    }) = deploy::built_for_dev(
        &dir,
        env.as_deref(),
        no_build,
        live.as_ref().map(|run| &run.record),
        &workerd,
        |me, mode| unsupported(me, mode, &local_names),
    )?
    else {
        return Ok(Launched::No);
    };
    const STOPPED: &str = "Nothing was started";
    // Told to stop while this was built (the build takes long, and the stop has already reached the workerd served
    // until now): nothing new is started
    if stopping() {
        return Ok(Launched::No);
    }
    // What a call to Workers AI is answered with. Read only where the mode has the binding; a file that cannot be used
    // leaves the version served until now in place
    let images = me.images_binding();
    let ai = match me.ai_binding() {
        Some(binding) => Some((binding, ai::read(dir)?)),
        None => None,
    };
    // What this build is, for telling it from the one served now: the build record (configuration, Worker files,
    // public files), the local secret values, the answers for Workers AI, and the migration files
    let signature = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        local.hash(&mut hasher);
        ai.hash(&mut hasher);
        for (file, _) in snapshot(&[dir.join("db").join("migrations")]) {
            file.hash(&mut hasher);
            fs::read(&file).unwrap_or_default().hash(&mut hasher);
        }
        hasher.finish()
    };
    if live
        .as_ref()
        .is_some_and(|running| running.record == record && running.signature == signature)
    {
        println!("Built: the same as what is served now (nothing a visitor or the Worker sees changed). It keeps running");
        return Ok(Launched::Same);
    }
    if live.is_some() && changed_again() {
        return Ok(Launched::PassedOver);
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
    let (d1_names, kv_names, r2_names) = (
        bound(&me, "d1_databases"),
        bound(&me, "kv_namespaces"),
        bound(&me, "r2_buckets"),
    );
    let email = email_bound(&me);
    let receives_email = deploy::receives_email(&modules)?;
    let ratelimit = ratelimit_bound(&me);
    let (queues, consumers) = (me.queue_producers(), me.queue_consumer_settings());
    let (classes, objects) = (me.durable_object_classes(), me.durable_object_bindings());

    let bin = match workerd.binary() {
        Ok(bin) => bin,
        Err(why) => {
            println!("Failed: {why}. {STOPPED}");
            return Ok(Launched::No);
        }
    };

    // What can still be wrong with this build is found before the version served until now is stopped: a mistake in
    // _headers, say, leaves that one in place
    let io = |what: String| move |e: std::io::Error| format!("{what} ({e})");
    let redirects_text = public
        .as_ref()
        .and_then(|(_, _, redirects)| redirects.clone());
    let crons: Vec<String> = me.crons()?;
    let public = match &public {
        Some((entries, headers, _)) => {
            let rules = parse_headers(headers.as_deref().unwrap_or(""))?;
            let absolute = crate::canonical(&dir.join(PUBLIC_DIR))
                .map_err(io(format!("cannot open {PUBLIC_DIR}")))?;
            let paths: Vec<&str> = entries
                .iter()
                .map(|e| e.path.trim_start_matches('/'))
                .collect();
            Some((absolute, paths, files_json(entries), headers_json(&rules)))
        }
        None => None,
    };
    // The folder workerd runs in
    let folder = dir.join(".hermet").join("dev").join(&mode);
    // The public files are served from a copy of this build's: the next build rewrites .hermet/public while this
    // version still answers (static generation takes its pages away first), and that must not show through. The copy
    // is made beside the one served now, which is left as it is until its workerd has stopped
    let staged = folder.join("public.next");
    let stage = || -> Result<(), String> {
        if staged.exists() {
            fs::remove_dir_all(&staged)
                .map_err(io(format!("cannot remove {}", staged.display())))?;
        }
        let Some((from, paths, _, _)) = &public else {
            return Ok(());
        };
        fs::create_dir_all(&staged).map_err(io(format!("cannot create {}", staged.display())))?;
        for path in paths {
            let to = staged.join(path);
            fs::create_dir_all(to.parent().unwrap_or(&staged))
                .map_err(io(format!("cannot create the folder of {}", to.display())))?;
            fs::copy(from.join(path), &to)
                .map_err(io(format!("cannot copy {path} from {PUBLIC_DIR}")))?;
        }
        Ok(())
    };
    // While a version is served, the copy is made before that one is stopped: the time it takes is not time without
    // an answer, and a copy that fails (a full disk, say) leaves that version in place. (At the first start the copy
    // is made further down, once --fresh has emptied the folder.)
    if live.is_some() {
        stage()?;
    }
    // A new build takes the place of the version served until now: that one is stopped first (same port, same storage)
    let replacing = live.is_some();
    if let Some(old) = live.take() {
        // Its open pages and WebSockets first (front.js): workerd waits for every connection when it stops, so one that
        // no one ends would take all of STOP_WAIT. A request being answered has that time to finish. Without an answer
        // here it is stopped all the same
        let _ = old
            .admin
            .post_within("/closing", String::new(), Duration::from_secs(1));
        old.stop();
    }
    // The port must be free now: a server already on it would answer in this one's place
    if port != 0 && TcpListener::bind(("127.0.0.1", port)).is_err() {
        println!("Failed: port {port} on 127.0.0.1 is in use (another hermet dev?). Stop what holds it or pass --port. {STOPPED}");
        return Ok(Launched::No);
    }

    admin::check_previous(&folder.join(ADMIN_FILE))?;
    // Kept open until workerd has it: a port released in between could go to another process. Opened after the check above,
    // which takes a listener on the port the previous run left for that run
    let (admin_listener, admin_port) =
        admin::listen(port).map_err(|e| format!("cannot open a local port ({e})"))?;
    if fresh && folder.exists() {
        fs::remove_dir_all(&folder).map_err(io(format!("cannot remove {}", folder.display())))?;
    }
    prepare_storage(&folder, !email.is_empty()).map_err(io(format!(
        "cannot prepare storage in {}",
        folder.display()
    )))?;
    let worker = folder.join("worker");
    if worker.exists() {
        fs::remove_dir_all(&worker).map_err(io(format!("cannot remove {}", worker.display())))?;
    }
    // The session key: the local one, as the Worker's first key (`.dev.vars` cannot name it; `unsupported` says so)
    text.push((
        hermet_syntax::session_key_name(1),
        local_session_key(&folder.join("state"))?,
    ));
    for (name, module) in &modules {
        let path = worker.join(name);
        fs::create_dir_all(path.parent().unwrap_or(&worker)).map_err(io(format!(
            "cannot create the folder of {}",
            path.display()
        )))?;
        fs::write(&path, &module.bytes).map_err(io(format!("cannot write {}", path.display())))?;
    }
    // The copy of the public files takes the place of the one from before, whose workerd has stopped
    if !replacing {
        stage()?;
    }
    let served = folder.join("public");
    if served.exists() {
        fs::remove_dir_all(&served).map_err(io(format!("cannot remove {}", served.display())))?;
    }
    let public = match public {
        Some((_, _, files, headers)) => {
            fs::rename(&staged, &served).map_err(io(format!(
                "cannot move {} to {}",
                staged.display(),
                served.display()
            )))?;
            let served = crate::canonical(&served)
                .map_err(io(format!("cannot open {}", served.display())))?;
            Some((served.to_string_lossy().into_owned(), files, headers))
        }
        None => None,
    };
    let files: [(&str, String); 14] = [
        ("access.js", ACCESS_JS.to_string()),
        ("queue.js", QUEUE_JS.to_string()),
        ("ai.js", AI_JS.to_string()),
        ("images.js", IMAGES_JS.to_string()),
        ("ratelimit.js", RATELIMIT_JS.to_string()),
        ("email.js", EMAIL_JS.to_string()),
        ("email_message.js", EMAIL_MESSAGE_JS.to_string()),
        ("incoming_email.js", INCOMING_EMAIL_JS.to_string()),
        ("entry.js", entry_js(&main_module)),
        ("front.js", FRONT_JS.to_string()),
        ("d1.js", D1_JS.to_string()),
        ("kv.js", KV_JS.to_string()),
        ("r2.js", R2_JS.to_string()),
        ("admin.js", ADMIN_JS.to_string()),
    ];
    for (name, content) in &files {
        fs::write(folder.join(name), content)
            .map_err(io(format!("cannot write {}", folder.join(name).display())))?;
    }
    // The files dev/ai.json names, copied under numbers
    let ai_files = folder.join("ai");
    if ai_files.exists() {
        fs::remove_dir_all(&ai_files)
            .map_err(io(format!("cannot remove {}", ai_files.display())))?;
    }
    for (i, (_, bytes)) in ai
        .iter()
        .flat_map(|(_, answers)| answers)
        .flat_map(|answers| &answers.files)
        .enumerate()
    {
        fs::create_dir_all(&ai_files)
            .map_err(io(format!("cannot create {}", ai_files.display())))?;
        fs::write(ai_files.join(i.to_string()), bytes).map_err(io(format!(
            "cannot write a file under {}",
            ai_files.display()
        )))?;
    }
    let token = token().map_err(io("cannot create the local admin token".to_string()))?;
    let plan = Plan {
        port,
        admin_port,
        token,
        compatibility_date: me
            .table
            .get("compatibility_date")
            .and_then(|v| v.as_str())
            .ok_or("compatibility_date is not set")?
            .to_string(),
        compatibility_flags: me
            .table
            .get("compatibility_flags")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|f| f.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        modules: modules.keys().cloned().collect(),
        text,
        json,
        d1: d1_names.clone(),
        kv: kv_names.clone(),
        r2: r2_names.clone(),
        email: email.clone(),
        ratelimit: ratelimit.clone(),
        ai: ai.as_ref().map(|(binding, answers)| match answers {
            Some(answers) => (
                binding.clone(),
                answers.json.clone(),
                answers.files.iter().map(|(name, _)| name.clone()).collect(),
            ),
            None => (binding.clone(), "{}".to_string(), Vec::new()),
        }),
        images: images
            .clone()
            .map(|binding| (binding, std::env::var("HERMET_TEST_IMAGES").ok())),
        assets: me.assets_binding(),
        public,
        base_path: me.base_path.clone(),
        redirects: redirects_text.clone().unwrap_or_default(),
        hosts: site.hosts.clone(),
        access_email: site.access_email.clone(),
        watch: site.watch,
        crons: crons.clone(),
        queues: queues.clone(),
        consumers: consumers.clone(),
        classes: classes
            .iter()
            .filter_map(|c| match &c.state {
                target::ObjectClassState::Live { storage } => {
                    Some((c.name.clone(), storage == "sqlite"))
                }
                _ => None,
            })
            .collect(),
        objects: objects.clone(),
    };
    write_private(&folder.join("config.capnp"), &config(&plan)?).map_err(io(format!(
        "cannot write {}",
        folder.join("config.capnp").display()
    )))?;
    let (startup_files, admin, admin_text) =
        admin::StartupFiles::prepare(&folder, admin_port, &plan.token)?;
    let log = site.to_log.then(|| folder.join(exec::LOG_FILE));
    let mut child = start(&bin, &folder, admin_listener, log.as_deref())?;
    let stop = |child: &mut Child, why: String| {
        // Before it is waited for: a stop signal must not be passed on to a process id that is no longer this one's
        forget_child();
        let _ = child.kill();
        let _ = child.wait();
        println!(
            "Failed: {}. The local server was stopped",
            hermet_syntax::display_text(&why)
        );
        Ok(Launched::No)
    };
    // Only proceed after this launch answers over its own authenticated connection.
    let began = Instant::now();
    // Each try gives up after 2 seconds: a port that takes the connection and never answers must not outlast the 30
    while !matches!(admin.post_within("/whoami", String::new(), Duration::from_secs(2)), Ok((200, body)) if body.trim() == "hermet dev")
    {
        if let Some(status) = child
            .try_wait()
            .map_err(|e| format!("cannot watch workerd ({e})"))?
        {
            forget_child();
            println!(
                "Failed: workerd stopped while starting ({status}); its message is {}",
                if log.is_some() { "below" } else { "above" }
            );
            return Ok(Launched::No);
        }
        if began.elapsed() > Duration::from_secs(30) {
            return stop(
                &mut child,
                "workerd did not answer within 30 seconds".to_string(),
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // The port workerd was given when it began to listen. It answers on its other socket already
    let port = match &log {
        Some(log) if port == 0 => loop {
            if let Some(port) = fs::read_to_string(log)
                .ok()
                .and_then(|text| exec::port_in(&text))
            {
                break port;
            }
            if began.elapsed() > Duration::from_secs(30) {
                return stop(
                    &mut child,
                    "workerd did not say which port it listens on".to_string(),
                );
            }
            std::thread::sleep(Duration::from_millis(20));
        },
        _ => port,
    };
    if let Err(e) = startup_files.finish() {
        return stop(
            &mut child,
            format!("cannot remove the local TLS files ({e})"),
        );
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
        Ok((status, text)) => {
            return stop(
                &mut child,
                format!(
                    "the local server did not take the ready signal ({status} {})",
                    text.trim()
                ),
            )
        }
        Err(why) => {
            return stop(
                &mut child,
                format!("the local server did not take the ready signal ({why})"),
            )
        }
    };
    // Only now can hermet dev d1, kv, r2 and cron find this run: not while the tables were being made
    let admin_file = match AdminFile::publish(folder.join(ADMIN_FILE), admin_text) {
        Ok(file) => file,
        Err(why) => return stop(&mut child, why),
    };
    let at = match me.base_path.as_str() {
        "" => String::new(),
        base => format!("{base}/"),
    };
    println!("Ready: http://127.0.0.1:{port}{at} (mode {mode}; local only, nothing is sent to Cloudflare; Ctrl-C stops it)");
    if record.1.development {
        println!("  Development build: the Worker is not optimized, and it is not deployed. To run the one a deploy sends: hermet build{0}, then hermet dev --no-build{0}", env.as_deref().map(|m| format!(" --mode {m}")).unwrap_or_default());
    }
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
        println!(
            "  Email {binding}: not sent; each message is kept under {}",
            PathBuf::from(".hermet")
                .join("dev")
                .join(&mode)
                .join("mail")
                .join(binding)
                .display()
        );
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
    if receives_email {
        println!("  Incoming email: nothing arrives here by itself. Hand a message to the site by hand with: hermet dev email <file> --from <address> --to <address>");
    }
    if let Some((binding, answers)) = &ai {
        match answers {
            Some(answers) if !answers.models.is_empty() => println!("  Workers AI {binding}: no model is called; {} answers for {}", ai::FILE, answers.models.join(", ")),
            Some(_) => println!("  Workers AI {binding}: no model is called, and {} has no answer yet, so every call fails", ai::FILE),
            None => println!("  Workers AI {binding}: no model is called, and every call fails until {} says what to answer", ai::FILE),
        }
    }
    if let Some(binding) = &images {
        println!("  Images {binding}: nothing is resized; an image route sends the original as it is, at every width");
    }
    // The site's own classes. Hermet's two for WebSocket routes are said as the mode's state, below
    for (binding, class) in objects
        .iter()
        .filter(|(_, class)| !target::is_websocket_class(class))
    {
        println!("  Durable Object {binding}: local (the class {class}); its objects are kept with the storage below");
    }
    if let Some(line) = websockets_line(me.websockets) {
        println!("  {line}");
    }
    if let Some(line) = revocation_record_line(me.websockets, me.revocation_record()) {
        println!("  {line}");
    }
    // A rename or a deletion is Cloudflare's to carry out, at a deploy. Here the objects stay under the name they were made with
    for class in classes
        .iter()
        .filter(|class| !target::is_websocket_class(&class.name))
    {
        match &class.state {
            target::ObjectClassState::RenamedTo(to) => println!("  Durable Object class {} (renamed to {to}): not carried out here. Objects made here as {} stay under that name, and {to} starts without them", class.name, class.name),
            target::ObjectClassState::Deleted => println!("  Durable Object class {} (deleted): not carried out here. Objects made here as {} stay on the disk until --fresh", class.name, class.name),
            target::ObjectClassState::Live { .. } => {}
        }
    }
    if !local.is_empty() {
        println!(
            "  {VARS_FILE}: {}",
            local
                .iter()
                .map(|(n, _)| n.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    println!("  Storage: {} (--fresh empties it). The Shared Renderer's cache and purge are local stand-ins, kept in memory", PathBuf::from(".hermet").join("dev").join(&mode).join("state").display());
    if redirects_text.is_some() {
        let found = redirect_note.as_ref().and_then(|j| j.get("redirects"));
        let rules = found
            .and_then(|f| f.get("rules"))
            .and_then(Json::number)
            .map(|n| n as u64)
            .unwrap_or(0);
        println!("  _redirects: {rules} rule(s), applied before public files and the site");
        for line in found
            .and_then(|f| f.get("invalid"))
            .map(|i| i.list().to_vec())
            .unwrap_or_default()
        {
            println!("    left out: {}", line.str().unwrap_or_default());
        }
    }
    // _headers rules whose pattern cannot be made into a rule match nothing (as in Wrangler): said, not passed over
    for line in redirect_note
        .as_ref()
        .and_then(|j| j.get("headers"))
        .and_then(|h| h.get("invalid"))
        .map(|i| i.list().to_vec())
        .unwrap_or_default()
    {
        println!("  _headers: left out: {}", line.str().unwrap_or_default());
    }
    let named: Vec<(String, String)> = redirect_note
        .as_ref()
        .and_then(|j| j.get("access"))
        .map(|list| {
            list.list()
                .iter()
                .filter_map(|app| {
                    Some((
                        app.get("team")?.str()?.to_string(),
                        app.get("aud")?.str()?.to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    if let Some(line) = access_lines(&named, site.access_email.as_deref()) {
        println!("  {line}");
    }
    if !crons.is_empty() {
        println!("  Cron triggers are not fired on their schedule here. Run the scheduled job with: hermet dev cron{}", if crons.len() > 1 { " --cron \"<expression>\"" } else { "" });
    }
    *live = Some(Live {
        child,
        port,
        base_path: me.base_path.clone(),
        admin_file,
        admin,
        record,
        signature,
    });
    Ok(Launched::New)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watched_names() {
        for name in [
            "src",
            "static",
            "public",
            ".well-known",
            "Cargo.toml",
            "cloudflare.rs",
            "db",
            ".dev.vars",
            "content",
            "home.html",
            "build",
            "target",
        ] {
            assert!(watched(name), "{name}");
        }
        for name in [
            ".hermet",
            ".git",
            "node_modules",
            ".DS_Store",
            "home.html~",
            ".home.html.swp",
            "x.swp",
            "4913",
            "a.tmp",
        ] {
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
        assert_eq!(
            build_lock(&root),
            fs::canonicalize(&root).unwrap().join("Cargo.lock")
        );
        // A site without a lock file: the build writes it, and the owner saves a file meanwhile
        let mut seen = snapshot(&[root.clone()]);
        fs::write(root.join("Cargo.lock"), "version = 4\n").unwrap();
        fs::write(root.join("src/new.rs"), "").unwrap();
        let after = snapshot(&[root.clone()]);
        lock_written_by_build(&mut seen, &after, &build_lock(&root));
        assert_eq!(changed_between(&seen, &after), [root.join("src/new.rs")]);
        // A lock file that was there, brought in step by the build (another size): not a change either
        let mut seen = after;
        fs::write(
            root.join("Cargo.lock"),
            "version = 4\n# in step with Cargo.toml\n",
        )
        .unwrap();
        let after = snapshot(&[root.clone()]);
        lock_written_by_build(&mut seen, &after, &build_lock(&root));
        assert!(changed_between(&seen, &after).is_empty());
        // While nothing is built, the lock file changes (cargo update): the watcher compares it as any file
        fs::write(root.join("Cargo.lock"), "version = 4\n# updated\n").unwrap();
        assert_eq!(
            changed_between(&seen, &snapshot(&[root.clone()])),
            [root.join("Cargo.lock")]
        );
        // A lock file that is not the site's (another workspace under the site folder, or under a --watch path) was not
        // written by this build: changed during it, it stays a change to build
        let other =
            std::env::temp_dir().join(format!("hermet-dev-lock-other-{}", std::process::id()));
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
        assert_eq!(
            changed_between(&seen, &after),
            [root.join("tools/Cargo.lock"), other.join("Cargo.lock")]
        );
        // A site that is a member of a workspace above it: the build's lock file is that workspace's, not one in the site
        fs::create_dir_all(root.join("sites/blog")).unwrap();
        fs::write(root.join("sites/blog/Cargo.toml"), "[package]\n").unwrap();
        assert_eq!(
            build_lock(&root.join("sites/blog")),
            fs::canonicalize(&root).unwrap().join("Cargo.lock")
        );
        let _ = fs::remove_dir_all(&other);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn snapshots() {
        let root = std::env::temp_dir().join(format!(
            "hermet-watch-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&root);
        for dir in [
            "src/pages/build",
            "static/target",
            "src/node_modules",
            "target/debug",
            ".hermet/public",
            "build",
        ] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        for file in [
            "src/a.rs",
            "src/pages/build/index.html",
            "static/target/logo.svg",
            "src/node_modules/x.js",
            "Cargo.toml",
            ".dev.vars",
            "target/debug/x",
            ".hermet/public/index.html",
            "build/index.js",
            ".gitignore",
        ] {
            fs::write(root.join(file), "1").unwrap();
        }
        let before = snapshot(&[root.clone()]);
        let names: Vec<String> = before
            .keys()
            .map(|p| {
                p.strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        // build and target are left out directly under the root only; node_modules and dot names everywhere
        assert_eq!(
            names,
            [
                ".dev.vars",
                "Cargo.toml",
                "src/a.rs",
                "src/pages/build/index.html",
                "static/target/logo.svg"
            ]
        );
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
            assert_eq!(
                changed_between(&linked, &snapshot(&[root.clone()])),
                [root.join("content/post.md")]
            );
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
        let mut changed: Vec<String> = changed_between(&before, &snapshot(&[root.clone()]))
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        changed.sort();
        assert_eq!(changed, ["Cargo.toml", "a.rs", "b.rs"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn capnp_strings() {
        assert_eq!(capnp_string("plain 1"), "\"plain 1\"");
        assert_eq!(capnp_string("a\"b\\c"), "\"a\\\"b\\\\c\"");
        assert_eq!(
            capnp_string("line\nnext\té"),
            "\"line\\x0anext\\x09\\xc3\\xa9\""
        );
    }

    #[test]
    fn vars_file() {
        let got = parse_vars("# local values\nEDITOR_NAME=local-editor\n\nexport A = \"x y\"\nB='q'\nEDITOR_NAME=again=more\n").unwrap();
        assert_eq!(
            got,
            [
                ("A".to_string(), "x y".to_string()),
                ("B".to_string(), "q".to_string()),
                ("EDITOR_NAME".to_string(), "again=more".to_string())
            ]
        );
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
        assert!(parse_headers("  X: 1\n")
            .unwrap_err()
            .contains("before any path"));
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
        for word in [
            "access.js",
            "\"ACCESS\"",
            "\"Sign\"",
            "globalOutbound",
            "EMAIL",
        ] {
            assert!(!without.contains(word), "{word}: {without}");
        }
        let with = config(&Plan {
            access_email: Some("clerk@example.com".to_string()),
            ..plan()
        })
        .unwrap();
        assert!(with.contains("(name = \"access\", worker = (modules = [(name = \"access.js\", esModule = embed \"access.js\")]"), "{with}");
        assert!(
            with.contains("bindings = [(name = \"EMAIL\", text = \"clerk@example.com\")]"),
            "{with}"
        );
        assert!(
            with.contains(
                "(name = \"ACCESS\", service = (name = \"access\", entrypoint = \"Sign\"))"
            ),
            "{with}"
        );
        // The site's Worker alone sends its requests through the stand-in
        assert_eq!(with.matches("globalOutbound = \"access\"").count(), 1);
        assert!(
            with.split("const site :Workerd.Worker")
                .nth(1)
                .unwrap()
                .contains("globalOutbound = \"access\""),
            "{with}"
        );
    }

    /// A deployed Worker is made of the build's files, and the stand-in is in none of them: no other command takes the
    /// option, and what the stand-in is made of is written by `hermet dev` alone.
    #[test]
    fn access_is_an_option_of_dev_alone() {
        let args = [
            "--access-email".to_string(),
            "clerk@example.com".to_string(),
        ];
        for command in ["build", "deploy", "check"] {
            assert!(
                !deploy::common(&args, command).is_ok_and(|(_, _, extra)| extra.is_empty()),
                "{command}"
            );
        }
        assert!(
            !ACCESS_JS.contains("PRIVATE KEY") && !ACCESS_JS.contains("\"d\""),
            "no key is written in the stand-in"
        );
        assert!(
            ACCESS_JS.contains("generateKey(") && ACCESS_JS.contains("hash: \"SHA-256\" }, false,"),
            "the key is made for the run, and cannot be exported"
        );
        assert_eq!(
            email_address("clerk@example.com").unwrap(),
            "clerk@example.com"
        );
        for wrong in [
            "",
            "clerk",
            "@example.com",
            "clerk@",
            "a@b@c",
            "a@b.example, c@d.example",
            "a b@c.example",
        ] {
            assert!(
                email_address(wrong).unwrap_err().contains("--access-email"),
                "{wrong}"
            );
        }
    }

    #[test]
    fn what_dev_says_of_access() {
        let apps = |teams: &[&str]| {
            teams
                .iter()
                .map(|team| (team.to_string(), "0".repeat(64)))
                .collect::<Vec<_>>()
        };
        assert_eq!(access_lines(&[], None), None);
        assert!(access_lines(&[], Some("clerk@example.com"))
            .unwrap()
            .contains("changes nothing"));
        assert!(access_lines(&apps(&["bookstore"]), None)
            .unwrap()
            .contains("no one is let in"));
        let one = access_lines(
            &apps(&["bookstore", "bookstore"]),
            Some("clerk@example.com"),
        )
        .unwrap();
        assert!(
            one.contains("as clerk@example.com, for the applications of the team bookstore")
                && !one.contains("another team"),
            "{one}"
        );
        assert!(access_lines(
            &apps(&["bookstore", "elsewhere"]),
            Some("clerk@example.com")
        )
        .unwrap()
        .contains("another team (elsewhere) answer 403"));
    }

    #[test]
    fn files_binding() {
        let entries = [
            assets::Entry {
                path: "/assets/x.js".to_string(),
                hash: String::new(),
                size: 1,
            },
            assets::Entry {
                path: "/data".to_string(),
                hash: String::new(),
                size: 1,
            },
        ];
        assert_eq!(
            files_json(&entries),
            r#"{"/assets/x.js":{"type":"text/javascript; charset=utf-8"},"/data":{"type":null}}"#
        );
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
            ai: Some(("AI".to_string(), "{\"@cf/a\":[{\"file\":\"cat.png\"}]}".to_string(), vec!["cat.png".to_string()])),
            images: Some(("IMAGES".to_string(), None)),
            assets: Some("ASSETS".to_string()),
            public: Some(("/site/.hermet/public".to_string(), "{}".to_string(), "[]".to_string())),
            base_path: String::new(),
            redirects: "/old /new 301\n".to_string(),
            access_email: None,
            watch: false,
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
        assert_eq!(
            allowed_host("Dev.Example.test").as_deref(),
            Ok("dev.example.test")
        );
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
        for wrong in [
            "",
            "http://dev.example.test",
            "dev.example.test:8787",
            "dev.example.test/",
            "fe80::1",
            "[]",
            "[:::]",
            "[fd12::1::2]",
            "[dev.example.test]",
            "1.2.3.4.5",
            "256.1.1.1",
            ".example",
            "a b",
            "*",
        ] {
            assert!(
                allowed_host(wrong).unwrap_err().contains("--allow-host"),
                "{wrong}"
            );
        }
    }

    #[test]
    fn configuration() {
        let text = config(&plan()).unwrap();
        // Both sockets are on 127.0.0.1 only; the site is reached through the front
        assert!(text.contains(
            "(name = \"http\", address = \"127.0.0.1:8787\", http = (), service = \"front\")"
        ));
        assert!(text.contains("(name = \"admin\", address = \"127.0.0.1:40000\", https = (tlsOptions = (keypair = (privateKey = embed \"admin-key.pem\", certificateChain = embed \"admin-cert.pem\"))), service = \"admin\")"));
        assert!(!text.contains("\"*:"));
        // The Worker's files, under worker/, by kind
        assert!(text.contains("(name = \"worker/index.js\", esModule = embed \"worker/index.js\")"));
        assert!(text
            .contains("(name = \"worker/index_bg.wasm\", wasm = embed \"worker/index_bg.wasm\")"));
        assert!(text.contains("(name = \"worker/snippets/a/inline0.js\", esModule = embed \"worker/snippets/a/inline0.js\")"));
        // The site's bindings
        assert!(text.contains("(name = \"GREETING\", text = \"h\\\"i\")"));
        assert!(text.contains("(name = \"LIMITS\", json = \"{\\\"max\\\":3}\")"));
        assert!(text.contains("(name = \"DB\", wrapped = (moduleName = \"cloudflare-internal:d1-api\", innerBindings = [(name = \"fetcher\", service = \"d1-DB\")]))"));
        assert!(text.contains("(name = \"SESSIONS\", kvNamespace = \"kv-SESSIONS\")"));
        assert!(text.contains("compatibilityFlags = [\"nodejs_compat\"]"));
        // The stand-ins keep their data on the state disk; the admin door has the token and the databases
        // (the three stand-ins, and the site's Worker for its own Durable Object classes)
        assert_eq!(
            text.matches("durableObjectStorage = (localDisk = \"state\")")
                .count(),
            4
        );
        assert!(
            text.contains("(name = \"TOKEN\", text = \"t0\")")
                && text.contains("(name = \"D1_DB\", service = \"d1-DB\")")
        );
        // The front holds requests until the CLI's ready signal, which reaches it through the admin door: both know the token
        assert_eq!(text.matches("(name = \"TOKEN\", text = \"t0\")").count(), 2);
        // The Worker's version, as a value of the run: the Gate names it in what each response is cached under
        assert!(
            text.contains(
                "(name = \"HERMET_WORKER_VERSION\", json = \"{\\\"id\\\":\\\"hermet-dev\\\"}\")"
            ),
            "{text}"
        );
        assert!(text.contains("(name = \"FRONT\", service = \"front\")"));
        // hermet dev email: the admin door alone reaches the entrypoint that hands the site a message
        assert!(text.contains(
            "(name = \"INCOMING\", service = (name = \"site\", entrypoint = \"HermetDevEmail\"))"
        ));
        assert_eq!(text.matches("HermetDevEmail").count(), 1);
        // The host names answered besides this machine's own (--allow-host) reach the front as JSON
        assert!(
            text.contains("(name = \"HOSTS\", json = \"[\\\"dev.example.test\\\"]\")"),
            "{text}"
        );
        // The admin door reaches the KV stand-ins too (hermet dev kv)
        assert!(text.contains("(name = \"KV_SESSIONS\", service = \"kv-SESSIONS\")"));
        // R2: the binding goes to the stand-in, and the admin door reaches it too
        assert!(text.contains("(name = \"AUDIO\", r2Bucket = \"r2-AUDIO\")"));
        assert!(text.contains("(name = \"R2_AUDIO\", service = \"r2-AUDIO\")"));
        assert!(
            text.contains("(className = \"Bucket\", uniqueKey = \"r2-AUDIO\", enableSql = true)")
        );
        // Email: the binding is the stand-in module, which knows its name and restrictions and writes to the mail folder
        assert!(text.contains("(name = \"mail\", disk = (path = \"mail\", writable = true))"));
        assert!(text.contains(
            "(name = \"hermet-dev:email\", internal = true, esModule = embed \"email.js\")"
        ));
        // Rate Limiting: the stand-in module is the binding, and knows the binding's namespace, limit and period
        assert!(text.contains(
            "(name = \"hermet-dev:ratelimit\", internal = true, esModule = embed \"ratelimit.js\")"
        ));
        assert!(text.contains(
            "(name = \"BRAKE\", wrapped = (moduleName = \"hermet-dev:ratelimit\", innerBindings = [(name = \"NAME\", text = \"BRAKE\"), (name = \"RULES\", json = \"{\\\"name\\\":\\\"BRAKE\\\",\\\"namespace_id\\\":\\\"1001\\\",\\\"simple\\\":{\\\"limit\\\":30,\\\"period\\\":60}}\")]))"
        ), "{text}");
        assert!(text.contains(
            "(name = \"MAIL\", wrapped = (moduleName = \"hermet-dev:email\", innerBindings = [(name = \"NAME\", text = \"MAIL\"), (name = \"RULES\", json = \"{\\\"name\\\":\\\"MAIL\\\",\\\"destination_address\\\":\\\"owner@example.com\\\"}\"), (name = \"STORE\", service = \"mail\")]))"
        ));
        // Workers AI: the binding is workerd's own, and its requests go to the stand-in alone, which has the answers and
        // the files they name and no way out
        assert!(text.contains("(name = \"AI\", wrapped = (moduleName = \"cloudflare-internal:ai-api\", innerBindings = [(name = \"fetcher\", service = \"ai\")]))"), "{text}");
        assert!(text.contains("(name = \"IMAGES\", wrapped = (moduleName = \"cloudflare-internal:images-api\", innerBindings = [(name = \"fetcher\", service = \"images\")]))"), "{text}");
        assert!(
            text.contains(
                "(name = \"ASSETS\", service = (name = \"front\", entrypoint = \"Assets\"))"
            ),
            "{text}"
        );
        assert!(text.contains("bindings = [(name = \"ANSWERS\", json = \"{\\\"@cf/a\\\":[{\\\"file\\\":\\\"cat.png\\\"}]}\"), (name = \"FILE cat.png\", data = embed \"ai/0\")]"), "{text}");
        // hermet dev cron: the admin door alone reaches the entrypoint that runs the scheduled job, and knows the crons
        assert!(text.contains(
            "(name = \"CRON\", service = (name = \"site\", entrypoint = \"HermetDevCron\"))"
        ));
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
        assert!(
            text.contains("(name = \"CONSUMERS\", json = \"[\\\"NOTIFY\\\",\\\"GIVEN_UP\\\"]\")"),
            "{text}"
        );
        assert!(text.contains("(name = \"QUEUES\", service = (name = \"queues\", props = (json = \"{\\\"admin\\\":true}\")))"), "{text}");
        assert!(text.contains("(name = \"public\", disk = (path = \"/site/.hermet/public\", writable = false, allowDotfiles = true))"));
        // Durable Objects: the site's Worker holds the namespaces of its own classes, each on the state disk under
        // the class's name and with the storage the mode declares; a binding names the class
        let site = text.split("const site :Workerd.Worker").nth(1).unwrap();
        assert!(
            site.contains("  durableObjectNamespaces = [(className = \"Counter\", uniqueKey = \"class-Counter\", enableSql = true), (className = \"Legacy\", uniqueKey = \"class-Legacy\", enableSql = false)],\n  durableObjectStorage = (localDisk = \"state\"),\n);"),
            "{site}"
        );
        assert!(
            site.contains("    (name = \"COUNTER\", durableObjectNamespace = \"Counter\"),\n"),
            "{site}"
        );
        // The token and the admin's databases are not among the site's bindings
        let site = text.split("const site :Workerd.Worker").nth(1).unwrap();
        assert!(
            !site.contains("TOKEN")
                && !site.contains("D1_DB")
                && !site.contains("KV_SESSIONS")
                && !site.contains("FILES")
        );
    }

    #[test]
    fn configuration_without_public_files_or_storage() {
        let text = config(&Plan {
            d1: Vec::new(),
            kv: Vec::new(),
            r2: Vec::new(),
            email: Vec::new(),
            ratelimit: Vec::new(),
            ai: None,
            images: None,
            assets: None,
            public: None,
            queues: Vec::new(),
            consumers: Vec::new(),
            classes: Vec::new(),
            objects: Vec::new(),
            ..plan()
        })
        .unwrap();
        // EmailMessage is there without a binding that sends: a Worker that replies to an incoming email imports it
        assert!(text.contains("  extensions = [(modules = [\n    (name = \"cloudflare-internal:email\", internal = true, esModule = embed \"email_message.js\"),\n  ])],\n") && !text.contains("\"mail\"") && !text.contains("ai.js"), "{text}");
        // No class: the site's Worker is written as it was before Durable Objects
        assert!(!text.contains("durableObject") && text.ends_with("  bindings = [\n    (name = \"HERMET_WORKER_VERSION\", json = \"{\\\"id\\\":\\\"hermet-dev\\\"}\"),\n    (name = \"HERMET_MANIFEST_CHECK\", text = \"hermet-dev\"),\n    (name = \"GREETING\", text = \"h\\\"i\"),\n    (name = \"LIMITS\", json = \"{\\\"max\\\":3}\"),\n  ],\n);\n"), "{text}");
        // No queue: no Worker for them, and the admin door has no consumer to put a message for
        assert!(
            !text.contains("queue.js")
                && !text.contains("QUEUES")
                && !text.contains("HermetDevQueue")
                && text.contains("(name = \"CONSUMERS\", json = \"[]\")"),
            "{text}"
        );
        // A site that only receives has the Worker and no binding; one that only sends has the binding, and its messages are kept
        let receives = config(&Plan {
            queues: Vec::new(),
            ..plan()
        })
        .unwrap();
        assert!(
            receives.contains("queue.js") && !receives.contains("queue = (name = \"queues\""),
            "{receives}"
        );
        let sends = config(&Plan {
            consumers: Vec::new(),
            ..plan()
        })
        .unwrap();
        assert!(
            sends.contains("queue.js")
                && sends.contains("(name = \"JOBS\", queue = (name = \"queues\"")
                && sends.contains("(name = \"CONSUMERS\", json = \"{}\")"),
            "{sends}"
        );
        assert!(
            !text.contains("name = \"public\"")
                && !text.contains("PUBLIC")
                && text.contains("(name = \"FILES\", json = \"{}\")")
        );
        assert!(!text.contains("d1-") && !text.contains("kv-"));
        // A .bin is a data module (the record of languages); a file of another type is not a module
        assert!(config(&Plan {
            modules: vec!["data.bin".to_string()],
            ..plan()
        })
        .unwrap()
        .contains("(name = \"worker/data.bin\", data = embed \"worker/data.bin\")"));
        assert!(config(&Plan {
            modules: vec!["data.txt".to_string()],
            ..plan()
        })
        .unwrap_err()
        .contains("data.txt"));
    }

    fn resolved(build: &str, extra: &str, assets: &str) -> target::Resolved {
        let text = format!(
            r#"{{"mode":"default","wrangler":{{"name":"x","main":"build/index.js","compatibility_date":"2026-11-13","build":{{"command":"{build}"}}{extra}}},"assets":{{{assets}}}}}"#
        );
        target::Resolved::from_config_json(&text, true).unwrap()
    }

    /// What hermet dev does not serve is said before anything is built
    #[test]
    fn unsupported_configurations() {
        const WORKER: &str = "worker-build --release";
        let said =
            |me: target::Resolved, names: &[&str]| unsupported(&me, "default", names).unwrap();
        assert_eq!(said(resolved(WORKER, "", ""), &[]), None);
        let storage = r#","d1_databases":[{"binding":"DB","database_id":"a"}],"kv_namespaces":[{"binding":"SESSIONS","id":"b"}]"#;
        assert_eq!(said(resolved(WORKER, storage, ""), &["EDITOR_NAME"]), None);
        // A local secret named like a storage binding
        for name in ["DB", "SESSIONS"] {
            let why = said(resolved(WORKER, storage, ""), &["OTHER", name]).unwrap();
            assert!(why.contains(&format!(".dev.vars sets {name}")), "{why}");
        }
        // R2 is served (2026-11-29); a local secret named like the bucket's binding still stops it
        assert_eq!(
            said(
                resolved(
                    WORKER,
                    r#","r2_buckets":[{"binding":"FILES","bucket_name":"f"}]"#,
                    ""
                ),
                &[]
            ),
            None
        );
        assert!(said(
            resolved(
                WORKER,
                r#","r2_buckets":[{"binding":"FILES","bucket_name":"f"}]"#,
                ""
            ),
            &["FILES"]
        )
        .unwrap()
        .contains(".dev.vars sets FILES"));
        // A queue binding is served; a local secret named like it stops the start. A consumer's name is not a binding
        let queues = r#","queues":{"producers":[{"binding":"JOBS","queue":"q"}],"consumers":[{"consumer":"NOTIFY","queue":"q"}]}"#;
        assert_eq!(said(resolved(WORKER, queues, ""), &["NOTIFY"]), None);
        assert!(said(resolved(WORKER, queues, ""), &["JOBS"]).unwrap().contains(".dev.vars sets JOBS, which is the name of a D1, KV, R2, email, Rate Limiting, queue, Durable Object or Workers AI binding"));
        assert!(
            said(resolved(WORKER, r#","ai":{"binding":"AI"}"#, ""), &["AI"])
                .unwrap()
                .contains(".dev.vars sets AI")
        );
        // A Durable Object binding likewise; the class's name is not a binding. A class named like an entry point of
        // the local Worker's own stops the start
        let objects = |class: &str| {
            format!(
                r#","durable_objects":{{"bindings":[{{"name":"COUNTER","class_name":"{class}"}}]}},"exports":{{"{class}":{{"type":"durable-object","storage":"sqlite"}}}}"#
            )
        };
        assert_eq!(
            said(resolved(WORKER, &objects("Counter"), ""), &["Counter"]),
            None
        );
        assert!(
            said(resolved(WORKER, &objects("Counter"), ""), &["COUNTER"])
                .unwrap()
                .contains(".dev.vars sets COUNTER")
        );
        assert!(said(resolved(WORKER, &objects("HermetDevQueue"), ""), &[]).unwrap().contains("declares the Durable Object class HermetDevQueue, a name hermet dev uses for an entry point of its own"));
        // Nor are the names of Hermet's session keys: hermet dev makes the local one
        for name in [
            "HERMET_SESSION_KEY_1",
            "HERMET_SESSION_KEY_12",
            "HERMET_SESSION_KEY_",
        ] {
            let why = said(resolved(WORKER, "", ""), &["OTHER", name]).unwrap();
            assert!(
                why.contains(&format!(
                    ".dev.vars sets {name}, which is the name of one of Hermet's session keys"
                )),
                "{why}"
            );
        }
        // The name of the binding Hermet adds (the Worker's version) is not for a local value either
        assert!(said(resolved(WORKER, "", ""), &["HERMET_WORKER_VERSION"])
            .unwrap()
            .contains(
                ".dev.vars sets HERMET_WORKER_VERSION, which is the name of Hermet's own binding"
            ));
        // Static generation is served (2026-11-29): its pages are public files
        assert_eq!(said(resolved("hermet-prerender", "", ""), &[]), None);
        // Public-file options the front does not follow
        assert_eq!(
            said(resolved(WORKER, "", r#""binding":"ASSETS""#), &[]),
            None
        );
        for option in [
            r#""html_handling":"none""#,
            r#""not_found_handling":"404-page""#,
        ] {
            let why = said(resolved(WORKER, "", option), &[]).unwrap();
            assert!(why.contains("public-file options"), "{option}: {why}");
        }
    }

    /// What `hermet dev d1` and `hermet dev kv` refuse before anything is sent (review of fefadda): a key that would
    /// turn into the list or another path, an option its words do not take, an option it does not know.
    #[test]
    fn store_refuses_before_sending() {
        let run = |kind: &str, args: &[&str]| {
            store(
                kind,
                &args.iter().map(|a| a.to_string()).collect::<Vec<_>>(),
            )
            .err()
            .unwrap_or_default()
        };
        for key in ["", ".", ".."] {
            for verb in ["get", "delete"] {
                assert!(
                    run("kv", &["SESSIONS", verb, key]).contains("cannot be a key"),
                    "{verb} {key:?}"
                );
            }
            assert!(
                run("kv", &["SESSIONS", "put", key, "v"]).contains("cannot be a key"),
                "put {key:?}"
            );
        }
        assert!(run("kv", &["SESSIONS", "get", "k", "--ttl", "600"])
            .contains("--ttl goes with kv put only"));
        assert!(run("kv", &["SESSIONS", "list", "--ttl", "600"])
            .contains("--ttl goes with kv put only"));
        assert!(
            run("d1", &["DB", "SELECT 1", "--ttl", "600"]).contains("--ttl goes with kv put only")
        );
        assert!(run("kv", &["SESSIONS", "get", "k", "--prefix", "a"])
            .contains("--prefix goes with kv list and r2 list only"));
        assert!(run("d1", &["DB", "SELECT 1", "--prefix", "a"])
            .contains("--prefix goes with kv list and r2 list only"));
        assert!(run("d1", &["DB", "--x"]).contains("unknown argument: --x"));
        // cron takes no words, and only its own option; --path goes with kv put, as the value or instead of it
        assert!(run("cron", &["now"]).starts_with("usage: hermet dev cron"));
        assert!(run("cron", &["--ttl", "600"]).contains("--ttl goes with kv put only"));
        assert!(run("d1", &["DB", "SELECT 1", "--cron", "* * * * *"])
            .contains("unknown argument: --cron"));
        // queue takes the consumer's name and one message, which is JSON
        assert!(run("queue", &[]).starts_with("usage: hermet dev queue <CONSUMER> '<JSON>'"));
        assert!(run("queue", &["NOTIFY"]).starts_with("usage: hermet dev queue"));
        assert!(run("queue", &["NOTIFY", "{}", "{}"]).starts_with("usage: hermet dev queue"));
        assert!(run("queue", &["NOTIFY", "{post_id: 7}"]).starts_with(
            "dev queue: the message is not JSON: {post_id: 7}\nusage: hermet dev queue"
        ));
        assert!(
            run("queue", &["NOTIFY", "{}", "--ttl", "600"]).contains("--ttl goes with kv put only")
        );
        assert!(run("queue", &["NOTIFY", "{}", "--cron", "* * * * *"])
            .contains("unknown argument: --cron"));
        // email takes one file and both addresses; the file is read last
        for few in [
            &["m.eml"][..],
            &["m.eml", "--from", "a@example.com"],
            &["m.eml", "--to", "a@example.com"],
            &["--from", "a@example.com", "--to", "b@example.com"],
            &[
                "m.eml",
                "n.eml",
                "--from",
                "a@example.com",
                "--to",
                "b@example.com",
            ],
        ] {
            assert!(
                run("email", few)
                    .starts_with("usage: hermet dev email <file> --from <address> --to <address>"),
                "{few:?}"
            );
        }
        assert!(run(
            "email",
            &["no-such-file", "--from", "a", "--to", "b@example.com"]
        )
        .contains("--from a: give one email address"));
        assert!(run(
            "email",
            &["no-such-file", "--from", "a@example.com", "--to", ""]
        )
        .contains("--to : give one email address"));
        assert!(run(
            "email",
            &["no-such-file", "--from", "", "--to", "b@example.com"]
        )
        .contains("dev email: cannot read no-such-file"));
        assert!(run(
            "email",
            &[
                "no-such-file",
                "--from",
                "a@example.com",
                "--to",
                "b@example.com",
                "--ttl",
                "1"
            ]
        )
        .contains("--ttl goes with kv put only"));
        assert!(run("queue", &["NOTIFY", "{}", "--to", "b@example.com"])
            .contains("unknown argument: --to"));
        assert!(run("kv", &["SESSIONS", "get", "k", "--path", "Cargo.toml"])
            .contains("--path goes with kv put only"));
        assert!(
            run("kv", &["SESSIONS", "put", "k", "v", "--path", "Cargo.toml"]).starts_with("usage:")
        );
        assert!(
            run("kv", &["SESSIONS", "put", ".", "--path", "no-such-file"])
                .contains("cannot be a key")
        );
        assert!(run(
            "kv",
            &[
                "SESSIONS",
                "put",
                "k",
                "--ttl",
                "soon",
                "--path",
                "no-such-file"
            ]
        )
        .contains("is not a number of seconds"));
        // The file is read last: a wrong argument is reported before a file that is not there
        assert!(run(
            "kv",
            &["SESSIONS", "put", "k", "v", "--path", "no-such-file"]
        )
        .starts_with("usage:"));
        assert!(
            run("kv", &["SESSIONS", "put", "k", "--path", "no-such-file"])
                .contains("cannot read no-such-file")
        );
        // d1: a statement or --file, not both and not neither; r2: put takes its value from --path, and a key is never empty
        assert!(run("d1", &["DB", "SELECT 1", "--file", "no-such-file"]).starts_with("usage:"));
        assert!(run("d1", &["DB"]).starts_with("usage:"));
        assert!(run("d1", &["DB", "--file", "no-such-file"])
            .contains("dev d1: cannot read no-such-file"));
        assert!(run("kv", &["SESSIONS", "get", "k", "--file", "x"])
            .contains("unknown argument: --file"));
        assert!(run("r2", &["AUDIO", "put", "a/b.mp3"]).starts_with("usage:"));
        assert!(run("r2", &["AUDIO", "put", "a/b.mp3", "value"]).starts_with("usage:"));
        assert!(run("r2", &["AUDIO", "get", ""]).starts_with("usage:"));
        assert!(run("r2", &["AUDIO", "get", "k", "--path", "x"])
            .contains("--path goes with r2 put only"));
        assert!(
            run("r2", &["AUDIO", "list", "--content-type", "audio/mpeg"])
                .contains("--content-type goes with r2 put only")
        );
        assert!(
            run("r2", &["AUDIO", "put", "a/b.mp3", "--path", "no-such-file"])
                .contains("dev r2: cannot read no-such-file")
        );
        assert!(run("d1", &["DB", "SELECT 1", "--content-type", "x"])
            .contains("unknown argument: --content-type"));
        for empty in ["", "   "] {
            assert!(
                run("cron", &["--cron", empty]).contains("--cron needs a cron expression"),
                "{empty:?}"
            );
        }
        // After --, a word may start with --: this gets as far as the words (two of them: not a d1 call)
        assert!(run("d1", &["DB", "--", "-- a comment", "extra"]).starts_with("usage:"));
    }

    #[test]
    fn kv_keys_as_path_segments() {
        assert_eq!(
            path_segment("session:abc-DEF_1.2~"),
            "session%3Aabc-DEF_1.2~"
        );
        assert_eq!(path_segment("a/b ?#%é"), "a%2Fb%20%3F%23%25%C3%A9");
    }

    #[cfg(unix)]
    #[test]
    fn only_the_mode_and_its_storage_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("hermet-dev-storage-{}", token().unwrap()));
        let hermet = root.join(".hermet");
        let dev = hermet.join("dev");
        let folder = dev.join("default");
        let state = folder.join("state");
        let mail = folder.join("mail");
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        fs::create_dir(&root).unwrap();
        prepare_storage(&folder, false).unwrap();
        assert!(!mail.exists());
        // Compare to a normal directory under the same umask.
        assert_eq!(mode(&hermet), mode(&root));
        assert_eq!(mode(&dev), mode(&root));
        prepare_storage(&folder, true).unwrap();
        for path in [&folder, &state, &mail] {
            assert_eq!(mode(path), 0o700, "{}", path.display());
        }
        let key = local_session_key(&state).unwrap();
        fs::write(state.join("data"), "saved").unwrap();
        fs::write(mail.join("message"), "sent").unwrap();
        // An older mode may still have mail even after its email binding was removed.
        for path in [&folder, &state, &mail] {
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        prepare_storage(&folder, false).unwrap();
        for path in [&folder, &state, &mail] {
            assert_eq!(mode(path), 0o700, "{}", path.display());
        }
        assert_eq!(local_session_key(&state).unwrap(), key);
        assert_eq!(fs::read_to_string(state.join("data")).unwrap(), "saved");
        assert_eq!(fs::read_to_string(mail.join("message")).unwrap(), "sent");
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn linked_storage_must_already_be_private() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let root = std::env::temp_dir().join(format!("hermet-dev-link-{}", token().unwrap()));
        let folder = root.join("default");
        let other = root.join("other");
        fs::create_dir_all(&folder).unwrap();
        fs::create_dir(&other).unwrap();
        let state = folder.join("state");
        symlink(&other, &state).unwrap();
        for mode in [0o755, 0o750, 0o701] {
            fs::set_permissions(&other, fs::Permissions::from_mode(mode)).unwrap();
            let err = prepare_storage(&folder, false).unwrap_err();
            assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
            assert!(err.to_string().contains("chmod 700"));
            assert_eq!(
                fs::metadata(&other).unwrap().permissions().mode() & 0o777,
                mode
            );
        }
        fs::set_permissions(&other, fs::Permissions::from_mode(0o700)).unwrap();
        prepare_storage(&folder, false).unwrap();
        assert_eq!(fs::read_link(&state).unwrap(), other);
        assert_eq!(
            fs::metadata(&other).unwrap().permissions().mode() & 0o777,
            0o700
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_broken_link_or_a_link_to_a_file_stops_startup_even_for_unused_mail() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("hermet-dev-mail-link-{}", token().unwrap()));
        let folder = root.join("default");
        let target = root.join("missing");
        fs::create_dir_all(&folder).unwrap();
        symlink(&target, folder.join("mail")).unwrap();
        let err = prepare_storage(&folder, false).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
        assert!(err.to_string().contains("mail"));
        fs::write(&target, "keep").unwrap();
        assert_eq!(
            prepare_storage(&folder, false).unwrap_err().kind(),
            std::io::ErrorKind::InvalidInput
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
        fs::remove_dir_all(root).unwrap();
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
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        fs::remove_file(&path).unwrap();
        write_private(&path, "made").unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        fs::remove_file(&path).unwrap();
    }

    /// The local session key is made once per state folder, kept for this user only, and made again when the file
    /// does not hold a key
    #[test]
    fn the_local_session_key_is_kept_in_the_state_folder() {
        let state = std::env::temp_dir().join(format!(
            "hermet-dev-session-key-{}-{}",
            std::process::id(),
            token().unwrap()
        ));
        fs::create_dir_all(&state).unwrap();
        let first = local_session_key(&state).unwrap();
        assert!(hermet_syntax::session_key_value_ok(&first));
        assert_eq!(
            fs::read_to_string(state.join(SESSION_KEY_FILE)).unwrap(),
            first
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(state.join(SESSION_KEY_FILE))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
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
        let (a, b) = (token().unwrap(), token().unwrap());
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
        let mut ok_child = std::process::Command::new("sh")
            .args(["-c", "exit 0"])
            .spawn()
            .unwrap();
        let ok = wait_until_stopped(&mut ok_child, Duration::from_millis(200), || false, || true)
            .unwrap();
        assert_eq!(format!("{ok:?}"), format!("{:?}", ExitCode::SUCCESS));

        let mut fail_child = std::process::Command::new("sh")
            .args(["-c", "exit 7"])
            .spawn()
            .unwrap();
        let fail = wait_until_stopped(
            &mut fail_child,
            Duration::from_millis(200),
            || false,
            || true,
        )
        .unwrap();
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
        let mut child = Command::new("sh")
            .args(["-c", "printf ready; read _"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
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
        let code = wait_until_stopped(
            &mut child,
            Duration::from_secs(5),
            || flag.load(Ordering::SeqCst),
            || true,
        )
        .unwrap();
        handle.join().unwrap();
        assert_eq!(format!("{code:?}"), format!("{:?}", ExitCode::SUCCESS));
        assert!(
            began.elapsed() < Duration::from_secs(2),
            "should exit promptly on SIGTERM, took {:?}",
            began.elapsed()
        );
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
        let mut child = Command::new("sh")
            .args(["-c", "trap '' TERM; printf ready; read _"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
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
        let code =
            wait_until_stopped(&mut child, grace, || flag.load(Ordering::SeqCst), || true).unwrap();
        handle.join().unwrap();
        assert_eq!(format!("{code:?}"), format!("{:?}", ExitCode::SUCCESS));
        assert!(
            began.elapsed() >= grace,
            "should wait at least the grace period before SIGKILL, took {:?}",
            began.elapsed()
        );
        assert!(
            began.elapsed() < Duration::from_secs(2),
            "should escalate to SIGKILL promptly after grace, took {:?}",
            began.elapsed()
        );
        assert!(matches!(child.try_wait(), Ok(Some(_))));
    }

    #[cfg(unix)]
    #[test]
    fn wait_until_stopped_skips_duplicate_sigterm_when_already_forwarded() {
        use std::{
            io::Read,
            process::{Command, Stdio},
        };
        let log =
            std::env::temp_dir().join(format!("hermet-dev-sigterm-count-{}", std::process::id()));
        let _ = fs::remove_file(&log);
        let script = format!(
            "trap 'echo TERM >> {:?}' TERM; printf ready; while :; do sleep 1; done",
            log.to_string_lossy()
        );
        let mut child = Command::new("sh")
            .args(["-c", &script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut buf = [0u8; 5];
        child.stdout.take().unwrap().read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"ready");

        let grace = Duration::from_millis(200);
        let began = Instant::now();
        let code = wait_until_stopped(&mut child, grace, || true, || false).unwrap();
        assert_eq!(format!("{code:?}"), format!("{:?}", ExitCode::SUCCESS));
        assert!(
            began.elapsed() >= grace,
            "should wait at least the grace period before SIGKILL, took {:?}",
            began.elapsed()
        );
        assert!(matches!(child.try_wait(), Ok(Some(_))));
        let count = fs::read_to_string(&log).unwrap_or_default().lines().count();
        let _ = fs::remove_file(&log);
        assert_eq!(
            count, 0,
            "wait_or_kill must not send an extra SIGTERM when already forwarded"
        );
    }
}
