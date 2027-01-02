//! Checks the deploy target for `hermet deploy`, `hermet secret put`, `hermet build` and `hermet check --deploy`.
//! Hermet CLI design doc, "cloudflare.rs sites" and "Supported settings".
//!
//! The deploy target is one mode of the site's `cloudflare.rs`, evaluated into one resolved environment
//! ([`Resolved::from_config_json`]). Nothing is inherited: the mode's function returns its whole configuration.
//!
//! This only stops when `hermet deploy` cannot create a Worker that matches the settings (a required value is missing, a value
//! has the wrong shape, or a key is not supported yet). Hermet reads no Wrangler configuration file; [`diagnose_config_files`]
//! stops a site that has one next to `cloudflare.rs`.

use std::path::Path;

/// The state a mode writes for the site's WebSocket routes, and whether a class is one of Hermet's two for them: from
/// `hermet-config`, passed on for the readers of a resolved environment (the CLI)
pub use hermet_config::{is_websocket_class, RevocationRecord, WebSockets, WEBSOCKET_OBJECTS};

use crate::{
    diag::{json_string, Diagnostic},
    lookup, w,
};

/// Keys `hermet deploy` handles ("supported" in the design doc's "Supported settings"). `account_id` since 2026-11-22 (as in Wrangler,
/// it takes precedence over the CLOUDFLARE_ACCOUNT_ID environment variable). `routes` passes when empty or when it holds custom domains
/// only (`Worker::domains`); `route` passes only when empty (routes with a path are not sent). `assets` since 2026-11-22. `observability` since 2026-11-22 (as in Wrangler, it goes into the upload
/// metadata as is).
const SUPPORTED: [&str; 27] = [
    "account_id",
    "name",
    "main",
    "compatibility_date",
    "compatibility_flags",
    "workers_dev",
    "preview_urls",
    "cache",
    "exports",
    "version_metadata",
    "vars",
    "d1_databases",
    "kv_namespaces",
    "r2_buckets",
    "send_email",
    "ratelimits",
    "queues",
    "durable_objects",
    "ai",
    "images",
    "triggers",
    "build",
    "route",
    "routes",
    "assets",
    "observability",
    "limits",
];

/// Keys inside `[assets]` that `hermet deploy` handles. The `directory` value and `run_worker_first` are checked by the same check as the build
/// (`diagnose_wrangler_assets`). Any other key stops, because silently ignoring it would produce a Worker that differs from the configuration
const ASSETS_SUPPORTED: [&str; 5] = [
    "directory",
    "base_path",
    "binding",
    "html_handling",
    "not_found_handling",
];

/// Directory of the public files, as written into `assets.directory` (the same folder the build writes).
const PUBLIC_DIRECTORY: &str = crate::PUBLIC_DIR;

impl Resolved {
    /// One resolved environment from the site's Rust configuration: the text `hermet_config::Resolved::to_json` writes
    /// (`{"mode":…,"wrangler":{…},"assets":{…}}`). The CLI passes what the config runner it just started printed, and a build
    /// script passes the text straight from its own evaluation; neither reads a stored file.
    ///
    /// Nothing is inherited here: the configuration already is one environment's, so it goes to the same checks and the same
    /// upload metadata as before without the reproduction of Wrangler's inheritance (`resolve_all`).
    ///
    /// `public_files`: whether the site has public files (static/, Client Island JS, static generation). When it does,
    /// `assets.directory` is set to the public directory, together with the site's settings of the public files.
    pub fn from_config_json(text: &str, public_files: bool) -> Result<Resolved, String> {
        use crate::json::Json;
        fn value(j: &Json) -> Result<toml::Value, String> {
            Ok(match j {
                // The structure the checks and the upload metadata work on has no null. Dropping one silently would change
                // a var's value (a key gone, a list shortened), so it is refused. hermet-config's Json has no null to write
                Json::Null => {
                    return Err(
                        "the resolved configuration contains null, which cannot be represented"
                            .to_string(),
                    )
                }
                Json::Bool(b) => toml::Value::Boolean(*b),
                // Integers arrive exactly (the reader does not go through a float)
                Json::Int(n) => toml::Value::Integer(*n),
                Json::Num(n) => toml::Value::Float(*n),
                Json::Str(s) => toml::Value::String(s.clone()),
                Json::Arr(items) => {
                    toml::Value::Array(items.iter().map(value).collect::<Result<Vec<_>, _>>()?)
                }
                Json::Obj(_) => toml::Value::Table(table(j)?),
            })
        }
        fn table(j: &Json) -> Result<toml::Table, String> {
            let Json::Obj(fields) = j else {
                return Err("the resolved configuration is not a JSON object".to_string());
            };
            let mut out = toml::Table::new();
            for (key, v) in fields {
                // A second value under the same key would replace the first without a trace
                if out.insert(key.clone(), value(v)?).is_some() {
                    return Err(format!(
                        "the resolved configuration has the key {key:?} twice in one object"
                    ));
                }
            }
            Ok(out)
        }
        let json = Json::parse(text).ok_or("cannot read the resolved configuration as JSON")?;
        let mode = json
            .get("mode")
            .and_then(|m| m.str())
            .ok_or("the resolved configuration has no mode")?
            .to_string();
        let mut wrangler = table(
            json.get("wrangler")
                .ok_or("the resolved configuration has no wrangler settings")?,
        )?;
        if wrangler.contains_key("assets") {
            return Err("the resolved configuration must not set assets itself (Hermet adds the public directory)".to_string());
        }
        // The settings of the public files: everything but the directory, which is Hermet's wherever it is written.
        // Checked whether or not the site has public files, so the mistake does not wait for the first static file
        let mut assets = match json.get("assets") {
            Some(a) => table(a)?,
            None => toml::Table::new(),
        };
        if assets.contains_key("directory") {
            return Err("the resolved configuration must not set the assets directory (Hermet serves the public files from its own directory)".to_string());
        }
        if public_files {
            assets.insert(
                "directory".to_string(),
                toml::Value::String(PUBLIC_DIRECTORY.to_string()),
            );
            wrangler.insert("assets".to_string(), toml::Value::Table(assets));
        }
        let name = match wrangler.get("name") {
            Some(toml::Value::String(n)) => Some(n.clone()),
            _ => return Err("the resolved configuration has no Worker name".to_string()),
        };
        let web_analytics = match json.get("web_analytics") {
            None => false,
            Some(Json::Bool(on)) => *on,
            Some(_) => {
                return Err(
                    "the resolved configuration's web_analytics is not true or false".to_string(),
                )
            }
        };
        let public_origin = match json.get("public_origin") {
            None => None,
            Some(Json::Str(origin)) => Some(origin.clone()),
            Some(_) => {
                return Err("the resolved configuration's public_origin is not a string".to_string())
            }
        };
        let base_path = match json.get("base_path") {
            None => String::new(),
            Some(Json::Str(base)) => {
                hermet_syntax::base_path::check(base)
                    .map_err(|why| format!("the resolved configuration: {why}"))?;
                base.clone()
            }
            Some(_) => {
                return Err("the resolved configuration's base_path is not a string".to_string())
            }
        };
        let service_worker = match json.get("service_worker") {
            None => None,
            Some(declared) => match (declared.get("scope"), declared.get("removed")) {
                (Some(Json::Str(scope)), None) => Some(ServiceWorker::Scope(scope.clone())),
                (None, Some(Json::Bool(true))) => Some(ServiceWorker::Removed),
                _ => return Err(
                    "the resolved configuration's service_worker is neither a scope nor removed"
                        .to_string(),
                ),
            },
        };
        let websockets = match json.get("websockets") {
            None => None,
            Some(Json::Str(word)) => Some(
                WebSockets::parse(word)
                    .ok_or("the resolved configuration's websockets is not a state Hermet knows")?,
            ),
            Some(_) => {
                return Err("the resolved configuration's websockets is not a string".to_string())
            }
        };
        let list = |key: &str| match json.get(key) {
            None => Ok(Vec::new()),
            Some(Json::Arr(items)) => items
                .iter()
                .map(|item| item.str().map(str::to_string))
                .collect::<Option<Vec<_>>>()
                .ok_or(format!(
                    "the resolved configuration's {key} holds something other than text"
                )),
            Some(_) => Err(format!("the resolved configuration's {key} is not a list")),
        };
        let (routes_detached, shared_session_hosts) =
            (list("routes_detached")?, list("shared_session_hosts")?);
        let preview_domains_detached = list("preview_domains_detached")?;
        let cpu_ms_default = match json.get("cpu_ms_default") {
            None => false,
            Some(Json::Bool(on)) => *on,
            Some(_) => {
                return Err(
                    "the resolved configuration's cpu_ms_default is not true or false".to_string(),
                )
            }
        };
        let preview_domain = match json.get("preview_domain") {
            None => None,
            Some(Json::Str(domain)) => Some(domain.clone()),
            Some(_) => {
                return Err(
                    "the resolved configuration's preview_domain is not a string".to_string(),
                )
            }
        };
        Ok(Resolved {
            env: (mode != "default").then_some(mode),
            name,
            table: wrangler,
            web_analytics,
            public_origin,
            base_path,
            service_worker,
            websockets,
            routes_detached,
            shared_session_hosts,
            preview_domain,
            preview_domains_detached,
            cpu_ms_default,
        })
    }

    /// The configuration as `wrangler.json` text, for `wrangler dev --config`. Written from this resolved environment on
    /// every build; never read back.
    pub fn wrangler_json(&self) -> String {
        to_json(&toml::Value::Table(self.table.clone()))
    }
}

/// A queue the Worker receives from: the site's name for it, the queue at Cloudflare, and the consumer's settings
/// (`None`: Cloudflare's default).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueConsumer {
    pub consumer: String,
    pub queue: String,
    pub max_batch_size: Option<u32>,
    pub max_batch_timeout: Option<u32>,
    pub max_retries: Option<u32>,
    pub dead_letter_queue: Option<String>,
}

/// The settings of a queue consumer that [`QueueConsumer`] does not have, added after 0.11.0 (#306). `None`:
/// Cloudflare's default. They are a type of their own so that `QueueConsumer` keeps the fields it has, and the type is
/// `#[non_exhaustive]` so that a setting added later breaks no code: make one with `QueueConsumerSettings::default()`
/// and set its fields.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct QueueConsumerSettings {
    /// The most batches handled at the same moment
    pub max_concurrency: Option<u32>,
    /// The seconds a message that failed waits before it is delivered again
    pub retry_delay: Option<u32>,
}

impl QueueConsumer {
    /// The body the consumers API takes to attach `worker` to the queue or to update its consumer, with the settings
    /// of `QueueConsumer` alone. A deploy sends [`QueueConsumer::api_json_with`].
    pub fn api_json(&self, worker: &str) -> String {
        self.api_json_with(worker, &QueueConsumerSettings::default())
    }

    /// The body the consumers API takes to attach `worker` to the queue or to update its consumer, with `more` (from
    /// [`Resolved::queue_consumer_settings`]). The API's names differ from the configuration's: `batch_size`, and the
    /// wait in milliseconds (`max_wait_time_ms`). A setting left out of the configuration is left out here, and
    /// Cloudflare applies its default: the update (`PUT`) replaces the consumer, so a setting taken out of the
    /// configuration goes back to the default at the next deploy. The same body as Wrangler 4.172.1 sends for a
    /// Worker consumer.
    pub fn api_json_with(&self, worker: &str, more: &QueueConsumerSettings) -> String {
        let mut settings = Vec::new();
        if let Some(n) = self.max_batch_size {
            settings.push(format!("\"batch_size\":{n}"));
        }
        if let Some(n) = self.max_retries {
            settings.push(format!("\"max_retries\":{n}"));
        }
        if let Some(seconds) = self.max_batch_timeout {
            settings.push(format!(
                "\"max_wait_time_ms\":{}",
                u64::from(seconds) * 1000
            ));
        }
        if let Some(n) = more.max_concurrency {
            settings.push(format!("\"max_concurrency\":{n}"));
        }
        if let Some(seconds) = more.retry_delay {
            settings.push(format!("\"retry_delay\":{seconds}"));
        }
        let dead = match &self.dead_letter_queue {
            Some(queue) => format!(",\"dead_letter_queue\":{}", json_string(queue)),
            None => String::new(),
        };
        format!(
            "{{\"type\":\"worker\",\"script_name\":{},\"settings\":{{{}}}{dead}}}",
            json_string(worker),
            settings.join(",")
        )
    }
}

/// A Durable Object class in the Worker's exports (`exports::durable_object`): one the Worker exports, or what became
/// of an earlier one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectClass {
    /// The name the Worker exports the class under
    pub name: String,
    pub state: ObjectClassState,
}

/// What an entry of [`ObjectClass`] says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObjectClassState {
    /// The Worker exports the class; its objects keep their data in this storage (`sqlite`, `legacy-kv`)
    Live { storage: String },
    /// The class has this name now, and the Worker no longer exports the old one
    RenamedTo(String),
    /// The class is gone: a deploy deletes its objects and their data
    Deleted,
}

/// One mode's resolved configuration, in the shape the checks and the upload metadata work on.
#[derive(Debug, Clone)]
pub struct Resolved {
    /// The mode's name. `None` for `default`
    pub env: Option<String>,
    /// Name of the Worker to publish
    pub name: Option<String>,
    /// The settings
    pub table: toml::Table,
    /// `Config::web_analytics()`: the pages' Content Security Policy lets Cloudflare Web Analytics' script load. Not a
    /// setting of Wrangler's, so it is beside `table` and not in it
    pub web_analytics: bool,
    /// `Config::public_origin(…)`: the address the pages' canonical URLs and the sitemap are written with
    /// (`https://example.com`). Hermet's own, like `web_analytics`
    pub public_origin: Option<String>,
    /// `Config::base_path(…)`: the path of its host the site is served under (`/blog`), and empty at the root
    pub base_path: String,
    /// `triggers::fetch_detached(…)`: the routes a deploy removes when they are this Worker's
    pub routes_detached: Vec<String>,
    /// `Worker::shared_session_hosts(…)`: the hosts of routes where the session cookie may be shared
    pub shared_session_hosts: Vec<String>,
    /// `Worker::preview_domain(…)`: the custom domain for Previews alone
    pub preview_domain: Option<String>,
    /// `Worker::preview_domain_detached(…)`: the domains for Previews alone that a deploy removes when they are this Worker's
    pub preview_domains_detached: Vec<String>,
    /// `Worker::cpu_ms_default()`: a deploy takes the Worker's own CPU limit away. One in milliseconds is in `table`
    /// ([`Resolved::cpu_limit`] has both)
    pub cpu_ms_default: bool,
    /// `Config::service_worker(…)`: the site's Service Worker, written by static generation. Hermet's own, like `web_analytics`
    pub service_worker: Option<ServiceWorker>,
    /// `Worker::websockets(…)`: what the mode does with the site's WebSocket routes. `None` when it does not say.
    /// Hermet's own, like `web_analytics`; the two classes and their bindings it stands for are in `table`
    pub websockets: Option<WebSockets>,
}

/// The site's Service Worker, as the mode declares it (`hermet_config::ServiceWorker`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceWorker {
    /// A Service Worker for the generated pages under this scope (`/`, or a folder such as `/guide/`)
    Scope(String),
    /// The site stops using one: `/sw.js` removes the Service Worker registered before
    Removed,
}

/// What `cloudflare.rs` says of the Worker's CPU limit, when it says anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CpuLimit {
    /// `Worker::cpu_ms(…)`
    Ms(i64),
    /// `Worker::cpu_ms_default()`: no limit of the Worker's own
    Default,
}

/// The two settings of a Worker beside its domains and routes: its `workers.dev` address and its preview URLs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Addresses {
    pub workers_dev: bool,
    pub preview_urls: bool,
}

impl Addresses {
    /// Body sent to the `workers.dev` settings API. Both are always sent: Cloudflare sets one that is missing by itself.
    pub fn json(&self) -> String {
        format!(
            "{{\"enabled\":{},\"previews_enabled\":{}}}",
            self.workers_dev, self.preview_urls
        )
    }
}

impl Resolved {
    /// `workers_dev` as `cloudflare.rs` has it; `None` when it is left out.
    pub fn workers_dev_written(&self) -> Option<bool> {
        self.table.get("workers_dev").and_then(|v| v.as_bool())
    }

    /// `preview_urls` as `cloudflare.rs` has it; `None` when it is left out.
    pub fn preview_urls_written(&self) -> Option<bool> {
        self.table.get("preview_urls").and_then(|v| v.as_bool())
    }

    /// Whether a deploy leaves `workers.dev` of a Worker that exists as it is: not written, and no domain or route.
    pub fn keeps_workers_dev(&self) -> bool {
        self.workers_dev_written().is_none() && !has_routes(&self.table)
    }

    /// The same for the preview URLs: not written, and nothing written that turns them off.
    pub fn keeps_preview_urls(&self) -> bool {
        self.preview_urls_written().is_none()
            && match self.workers_dev_written() {
                Some(on) => on,
                None => !has_routes(&self.table),
            }
    }

    /// Where the Worker answers after a deploy, beside its domains and routes. `now`: what a Worker that exists has;
    /// `None` for a new one.
    ///
    /// What is written in `cloudflare.rs` holds. What is left out never makes an existing Worker reachable in more places
    /// than before (#755). In this it is stricter than Wrangler (4.177.0), which turns `workers.dev` on again and sends
    /// no value for the preview URLs, upon which Cloudflare turned those on as well (seen on 2027-01-01).
    pub fn addresses(&self, now: Option<Addresses>) -> Addresses {
        let routes = has_routes(&self.table);
        Addresses {
            workers_dev: self.workers_dev_written().unwrap_or_else(|| {
                self.keeps_workers_dev() && now.is_none_or(|now| now.workers_dev)
            }),
            // `.workers_dev(true)` beside a domain or a route asks for workers.dev alone
            preview_urls: self.preview_urls_written().unwrap_or_else(|| {
                self.keeps_preview_urls() && now.map_or(!routes, |now| now.preview_urls)
            }),
        }
    }

    /// `account_id`. As in Wrangler, it takes precedence over the CLOUDFLARE_ACCOUNT_ID environment variable.
    pub fn account_id(&self) -> Option<&str> {
        self.table.get("account_id").and_then(|v| v.as_str())
    }

    /// What the mode's Worker does with Hermet's two classes ([`WEBSOCKET_OBJECTS`], in that order: the rooms, the
    /// record), read from their entries in `table`: `Some(true)` exported, `Some(false)` deleted, `None` no entry.
    pub fn hermet_classes(&self) -> [Option<bool>; 2] {
        let classes = self.durable_object_classes();
        WEBSOCKET_OBJECTS.map(|(_, name)| {
            classes
                .iter()
                .find(|class| class.name == name)
                .map(|class| matches!(class.state, ObjectClassState::Live { .. }))
        })
    }

    /// `Worker::revocation_record(…)`, as far as the mode's settings show it: the state of the record's class in
    /// `table` where the rooms' class does not share it. `Enabled`: the record's class is exported and the rooms'
    /// is not. `DeleteData`: the record's class is deleted and the rooms' is not.
    ///
    /// `None` also where the line is written and changes nothing: beside WebSocket routes that keep their classes
    /// (they have the record), and `DeleteData` beside `WebSockets::DeleteData` (the record goes with the rooms).
    pub fn revocation_record(&self) -> Option<RevocationRecord> {
        match self.hermet_classes() {
            [rooms, Some(true)] if rooms != Some(true) => Some(RevocationRecord::Enabled),
            [rooms, Some(false)] if rooms != Some(false) => Some(RevocationRecord::DeleteData),
            _ => None,
        }
    }

    /// How the deploy target is referred to in output and hints: `mode X`.
    pub fn label(&self) -> String {
        format!("mode {}", self.env.as_deref().unwrap_or("default"))
    }
}

/// What is in `routes`, as (custom domains, routes with a path): `Some` when every entry is
/// `{ pattern = "<host>", custom_domain = true }` and nothing else (the shape `Worker::domains` is written in), or a
/// pattern with a path as text (`triggers::fetch`). Both are empty when `routes` is unset or empty.
fn routes_of(table: &toml::Table) -> Option<(Vec<String>, Vec<String>)> {
    let (mut domains, mut routes) = (Vec::new(), Vec::new());
    let Some(entries) = table.get("routes") else {
        return Some((domains, routes));
    };
    for entry in entries.as_array()? {
        if let Some(pattern) = entry.as_str() {
            pattern
                .contains('/')
                .then(|| routes.push(pattern.to_string()))?;
            continue;
        }
        let entry = entry.as_table()?;
        let only =
            entry.len() == 2 && entry.get("custom_domain").and_then(|v| v.as_bool()) == Some(true);
        domains.push(
            entry
                .get("pattern")
                .and_then(|p| p.as_str())
                .filter(|_| only)?
                .to_string(),
        );
    }
    Some((domains, routes))
}

/// Whether there is an active route (an empty array and an empty string count as none).
fn has_routes(table: &toml::Table) -> bool {
    let non_empty = |v: &toml::Value| match v {
        toml::Value::String(s) => !s.is_empty(),
        toml::Value::Array(a) => !a.is_empty(),
        _ => true,
    };
    table.get("routes").is_some_and(non_empty) || table.get("route").is_some_and(non_empty)
}

/// One storage binding (in a form that can be compared).
struct Storage {
    kind: &'static str,
    binding: String,
    /// The value compared. Without it, it cannot be sent to the API (`hermet deploy` sends IDs)
    id: Option<String>,
    /// The config key where `id` is written (used in hints)
    id_key: &'static str,
}

/// Turns one environment's D1, KV, and R2 into comparable form. Compared the same way as `check_wrangler_bindings`
/// (D1 by `database_id`, KV by `id`, R2 by `jurisdiction` and `bucket_name`).
fn storages(side: &Resolved) -> Vec<Storage> {
    let mut out = Vec::new();
    for (kind, id_key) in [
        ("d1_databases", "database_id"),
        ("kv_namespaces", "id"),
        ("r2_buckets", "bucket_name"),
    ] {
        let Some(list) = side.table.get(kind).and_then(|v| v.as_array()) else {
            continue;
        };
        for item in list.iter().filter_map(|i| i.as_table()) {
            let Some(binding) = item.get("binding").and_then(|v| v.as_str()) else {
                continue;
            };
            let s = |k: &str| {
                item.get(k)
                    .and_then(|v| v.as_str())
                    .map(|v| v.to_ascii_lowercase())
                    .filter(|v| !v.is_empty())
            };
            let id = match kind {
                "r2_buckets" => s("bucket_name")
                    .map(|b| format!("{}/{b}", s("jurisdiction").unwrap_or_default())),
                _ => s(id_key),
            };
            out.push(Storage {
                kind,
                binding: binding.to_string(),
                id,
                id_key,
            });
        }
    }
    out
}

/// The deploy checks for one resolved environment from the site's Rust configuration ([`Resolved::from_config_json`]).
/// A resolved environment is one mode's, so there are no other environments here to share a Worker name or storage with
/// (the config runner reports shared Worker names across modes). Diagnostics are in the Rust configuration's terms
/// ([`crate::rust_config_diagnostic`]).
pub fn diagnose_resolved(me: &Resolved) -> Vec<Diagnostic> {
    diagnose(me)
        .into_iter()
        .map(crate::rust_config_diagnostic)
        .collect()
}

/// The deploy checks for `me`.
fn diagnose(me: &Resolved) -> Vec<Diagnostic> {
    let env = me.env.as_deref();
    // Where the settings of this target are written: the mode
    let here = me.label();
    let mut out = Vec::new();
    let mine = |d: Diagnostic| match env {
        Some(e) => d.env(e.to_string()),
        None => d,
    };

    // Whether a value is still the sample placeholder (a spot to replace, such as `<your-name>`)
    let placeholder = |v: &str| v.contains('<') && v.contains('>');

    // Worker name
    match &me.name {
        None => out.push(mine(w(
            "deploy.name_missing",
            "name",
            "the configuration has no Worker name",
        ))),
        Some(name) => {
            // The name goes straight into the API path (/workers/scripts/<name>). Only allowed forms pass (2026-11-22, added in review.
            // Previously there was no check, so a name with `/` or `..` could end up in the path). A name left as the sample placeholder is reported by deploy.placeholder below
            if !placeholder(name) {
                if let Some(problem) = worker_name_problem(name) {
                    let fix = format!("give the Worker of {here} a name with only lowercase letters, digits, and - (Worker::new)");
                    out.push(mine(w("deploy.name_invalid", "name", problem).fix(fix)));
                }
            }
        }
    }

    // Entry point: whether the inherited main is a non-empty string (the thing uploaded. Whether the file exists
    // after the build is checked at deploy time)
    if !me
        .table
        .get("main")
        .and_then(|v| v.as_str())
        .is_some_and(|m| !m.trim().is_empty())
    {
        out.push(mine(w(
            "deploy.main_missing",
            "main",
            "main (the Worker entry point) is not set",
        )));
    }

    // Values left as the sample placeholder. If they pass, the mistake only shows up as an API error after the build
    // (2026-11-21, added in review). Only the Worker name and the values that point to storage are checked
    let mut unreplaced: Vec<String> = Vec::new();
    if me.name.as_deref().is_some_and(placeholder) {
        unreplaced.push("name".to_string());
    }
    for (kind, keys) in [
        ("d1_databases", &["database_id", "database_name"][..]),
        ("kv_namespaces", &["id"][..]),
        ("r2_buckets", &["bucket_name", "jurisdiction"][..]),
    ] {
        for item in me
            .table
            .get(kind)
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(|i| i.as_table())
        {
            let binding = item.get("binding").and_then(|v| v.as_str()).unwrap_or("?");
            for key in keys {
                if item
                    .get(*key)
                    .and_then(|v| v.as_str())
                    .is_some_and(placeholder)
                {
                    unreplaced.push(format!("{kind}[{binding}].{key}"));
                }
            }
        }
    }
    for key in &unreplaced {
        out.push(mine(
            w("deploy.placeholder", key.clone(), format!("{key} is still a placeholder (<…>)"))
                .fix("Replace it with your Worker name and the names and IDs of your storage. Create the storage in the dashboard or through the API (examples/shop has tools/dev-env.sh, which creates it and prints what to write)"),
        ));
    }

    // Storage: the API needs IDs
    let my_storages = storages(me);
    for t in &my_storages {
        if t.id.is_none() {
            out.push(mine(
                w(
                    "deploy.binding_id_missing",
                    format!("{}[{}].{}", t.kind, t.binding, t.id_key),
                    format!(
                        "{} {} has no {}. hermet deploy identifies the storage by {}",
                        t.kind, t.binding, t.id_key, t.id_key
                    ),
                )
                .fix(format!(
                    "add {2} to {0} {1} in {here}",
                    t.kind, t.binding, t.id_key
                )),
            ));
        }
    }
    // cron shape: only an array of strings (2026-11-22, added in review. Previously a single string such as crons = "0 * * * *", or
    // non-string elements, silently became "no cron", and the deploy removed all of that Worker's schedules).
    // To remove them, write crons = []
    if let Err(problem) = crons_of(&me.table) {
        out.push(mine(w("deploy.cron_invalid", "triggers.crons", problem)));
    }

    // Routes: custom domains (`Worker::domains`, written as { pattern, custom_domain = true }) and patterns with a path
    // (`triggers::fetch`, written as text). Any other shape has something hermet deploy does not send, so it stops
    for key in ["routes", "route"] {
        let Some(value) = me.table.get(key) else {
            continue;
        };
        let empty = matches!(value, toml::Value::Array(a) if a.is_empty())
            || matches!(value, toml::Value::String(s) if s.is_empty());
        if empty || (key == "routes" && routes_of(&me.table).is_some()) {
            continue;
        }
        out.push(mine(w("deploy.routes_unsupported", key, format!("{key} holds a route with settings hermet deploy does not send. It sends custom domains (Worker::domains) and patterns with a path (triggers::fetch)")).fix("Give the Worker a custom domain with Worker::domains or a route with triggers::fetch, or deploy with Wrangler")));
    }

    // Unsupported keys
    for key in me.table.keys() {
        match key.as_str() {
            k if SUPPORTED.contains(&k) => {}
            "secrets" => out.push(mine(w("deploy.secrets_required_unsupported", key, "[secrets] required is not supported yet"))),
            _ => out.push(mine(w("deploy.unsupported_key", key, format!("hermet deploy does not support {key} yet. Ignoring it silently would produce a Worker that differs from {}, so the deploy stops", crate::CONFIG_RS)))),
        }
    }
    for (table, allowed) in [
        ("triggers", &["crons"][..]),
        ("queues", &["producers", "consumers", "detached"][..]),
        ("durable_objects", &["bindings"][..]),
        ("build", &["command"][..]),
        ("assets", &ASSETS_SUPPORTED[..]),
        ("limits", &["cpu_ms"][..]),
    ] {
        if let Some(t) = me.table.get(table).and_then(|v| v.as_table()) {
            for key in t.keys().filter(|k| !allowed.contains(&k.as_str())) {
                out.push(mine(w(
                    "deploy.unsupported_key",
                    format!("{table}.{key}"),
                    format!("hermet deploy does not support {table}.{key} yet"),
                )));
            }
        }
    }
    for key in ["workers_dev", "preview_urls"] {
        if me.table.get(key).is_some_and(|v| !v.is_bool()) {
            out.push(mine(w(
                "deploy.not_boolean",
                key,
                format!("{key} must be true or false"),
            )));
        }
    }
    // account_id is an alphanumeric string (it goes into the API path)
    if let Some(v) = me.table.get("account_id") {
        if !v
            .as_str()
            .is_some_and(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()))
        {
            out.push(mine(w("deploy.account_id_invalid", "account_id", "account_id must be a string of alphanumeric characters (the Cloudflare account ID)")));
        }
    }
    // [observability] stays a table (as in Wrangler, it goes into the upload metadata as is), and so does [limits]
    for key in ["observability", "limits"] {
        if me.table.get(key).is_some_and(|v| !v.is_table()) {
            out.push(mine(w(
                "deploy.not_table",
                key,
                format!("{key} must be a table"),
            )));
        }
    }
    if lookup(&me.table, &["limits", "cpu_ms"]).is_some_and(|v| !v.is_integer()) {
        out.push(mine(w(
            "deploy.not_integer",
            "limits.cpu_ms",
            "limits.cpu_ms must be a whole number",
        )));
    }
    // The [assets] values copied into the upload settings must be strings (as in Wrangler, they are passed to the API as is)
    for key in ["binding", "html_handling", "not_found_handling"] {
        if lookup(&me.table, &["assets", key]).is_some_and(|v| !v.is_str()) {
            out.push(mine(w(
                "deploy.not_string",
                format!("assets.{key}"),
                format!("assets.{key} must be a string"),
            )));
        }
    }

    // Build command: worker-build and its arguments (started without a shell, with separate arguments), or hermet-prerender for static generation
    match build_command(&me.table) {
        Ok(_) => {}
        Err(problem) => out.push(mine(w("deploy.build_command", "build.command", problem))),
    }
    out
}

/// Whether a Worker name can be used with `hermet deploy`. If not, the reason.
/// Accepts names of up to 63 characters that start with a lowercase letter or digit and contain only lowercase letters, digits, and `-` (a valid workers.dev host name).
/// Wrangler also accepts `_`, but it cannot be used in a workers.dev URL, so it is rejected here.
/// The name goes into the API path, so `deploy` and `secret put` check it before calling the API.
pub fn worker_name_problem(name: &str) -> Option<String> {
    let ok = !name.is_empty()
        && name.len() <= 63
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !name.starts_with('-')
        && !name.ends_with('-');
    if ok {
        None
    } else {
        Some(format!("the Worker name ({name}) is not usable. It must start with a lowercase letter or digit, contain only lowercase letters, digits, and -, not end with -, and be at most 63 characters"))
    }
}

/// Reads the cron list from the table. Empty if not set. An error if it is not an array of strings.
fn crons_of(table: &toml::Table) -> Result<Vec<String>, String> {
    let Some(triggers) = table.get("triggers") else {
        return Ok(Vec::new());
    };
    let triggers = triggers.as_table().ok_or("[triggers] must be a table")?;
    let Some(crons) = triggers.get("crons") else {
        return Ok(Vec::new());
    };
    let bad = || {
        "triggers.crons must be an array of strings (for example crons = [\"0 * * * *\"])"
            .to_string()
    };
    crons
        .as_array()
        .ok_or_else(bad)?
        .iter()
        .map(|c| c.as_str().map(str::to_string).ok_or_else(bad))
        .collect()
}

/// How `hermet deploy` builds (decided from `[build] command`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Build {
    /// `worker-build` and its arguments. Started without a shell
    WorkerBuild(Vec<String>),
    /// Static generation (`[build] command = "hermet-prerender"`, for both Worker-rendered and natively rendered sites). The CLI does not start the command;
    /// it calls the generation core (`hermet_build::prerender::generate`) directly. The build also happens inside it
    Prerender,
}

/// Turns `[build] command` into a build method: `hermet-prerender` (no arguments), or `worker-build` and its arguments.
/// Any other command, or shell syntax, is refused.
///
/// Whether static generation is used is decided by this command (Cargo.toml's `[package.metadata.hermet.prerender]` can be omitted for Worker-rendered sites,
/// so its presence does not decide it. If the build command is not hermet-prerender, no static generation pages are generated).
pub fn build_command(table: &toml::Table) -> Result<Build, String> {
    let Some(command) = lookup(table, &["build", "command"]) else {
        return Err("[build] command is not set".to_string());
    };
    let Some(command) = command.as_str() else {
        return Err("[build] command must be a string".to_string());
    };
    let args: Vec<String> = command.split_whitespace().map(str::to_string).collect();
    if args == ["hermet-prerender"] {
        return Ok(Build::Prerender);
    }
    if args.first().map(String::as_str) != Some("worker-build") {
        return Err(format!("[build] command is neither worker-build nor hermet-prerender ({command}). hermet deploy runs only worker-build with its arguments, or static generation (hermet-prerender, no arguments)"));
    }
    if let Some(c) = command
        .chars()
        .find(|c| !(c.is_ascii_alphanumeric() || " -_=.,:/".contains(*c)))
    {
        return Err(format!("[build] command contains an unsupported character ({c}). It is started without a shell, so quotes, variables, pipes, and the like are not allowed"));
    }
    Ok(Build::WorkerBuild(args))
}

/// Result of uploading the public files. Goes into the Worker upload metadata (`upload_metadata`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetsUpload {
    /// Upload completion token (a JWT returned by the API)
    pub jwt: String,
    /// Contents of `_headers` in the public directory (if any)
    pub headers: Option<String>,
    /// Contents of `_redirects` in the public directory (if any)
    pub redirects: Option<String>,
}

impl Resolved {
    /// Whether there is `[assets]` (after inheritance). Decides whether the public files are uploaded
    pub fn has_assets(&self) -> bool {
        self.table.contains_key("assets")
    }

    /// Entry point (`main`).
    pub fn main(&self) -> Option<&str> {
        self.table.get("main").and_then(|v| v.as_str())
    }

    /// The cron list. Empty if not set (clears the previous settings). An error if it is not an array of strings (never silently empty).
    pub fn crons(&self) -> Result<Vec<String>, String> {
        crons_of(&self.table)
    }

    /// Body sent to the cron settings API: `[{"cron":"…"}]`.
    pub fn schedules_json(&self) -> Result<String, String> {
        Ok(format!(
            "[{}]",
            self.crons()?
                .iter()
                .map(|c| format!("{{\"cron\":{}}}", json_string(c)))
                .collect::<Vec<_>>()
                .join(",")
        ))
    }

    /// The queues the Worker receives from (`triggers::queue`), in the order written. Empty if there are none: a deploy
    /// then makes the Worker the consumer of no queue. The settings that `QueueConsumer` does not have are in
    /// [`Resolved::queue_consumer_settings`].
    pub fn queue_consumers(&self) -> Vec<QueueConsumer> {
        self.queue_consumer_settings()
            .into_iter()
            .map(|(consumer, _)| consumer)
            .collect()
    }

    /// The queues the Worker receives from, as [`Resolved::queue_consumers`], each with its other settings.
    pub fn queue_consumer_settings(&self) -> Vec<(QueueConsumer, QueueConsumerSettings)> {
        let list = lookup(&self.table, &["queues", "consumers"]).and_then(|v| v.as_array());
        let text = |t: &toml::Table, k: &str| t.get(k).and_then(|v| v.as_str()).map(str::to_string);
        let number = |t: &toml::Table, k: &str| {
            t.get(k)
                .and_then(|v| v.as_integer())
                .and_then(|n| u32::try_from(n).ok())
        };
        list.into_iter()
            .flatten()
            .filter_map(|item| item.as_table())
            .map(|t| {
                let consumer = QueueConsumer {
                    consumer: text(t, "consumer").unwrap_or_default(),
                    queue: text(t, "queue").unwrap_or_default(),
                    max_batch_size: number(t, "max_batch_size"),
                    max_batch_timeout: number(t, "max_batch_timeout"),
                    max_retries: number(t, "max_retries"),
                    dead_letter_queue: text(t, "dead_letter_queue"),
                };
                (
                    consumer,
                    QueueConsumerSettings {
                        max_concurrency: number(t, "max_concurrency"),
                        retry_delay: number(t, "retry_delay"),
                    },
                )
            })
            .collect()
    }

    /// The queues a deploy removes the Worker from as their consumer (`triggers::queue_detached`). Nothing else is
    /// ever removed: a consumer on a queue the configuration does not name stops the deploy instead.
    pub fn queue_detached(&self) -> Vec<String> {
        let list = lookup(&self.table, &["queues", "detached"]).and_then(|v| v.as_array());
        list.into_iter()
            .flatten()
            .filter_map(|item| item.as_str())
            .map(str::to_string)
            .collect()
    }

    /// The queues the Worker sends to (`bindings::queue`): the binding's name and the queue's.
    pub fn queue_producers(&self) -> Vec<(String, String)> {
        let list = lookup(&self.table, &["queues", "producers"]).and_then(|v| v.as_array());
        let text = |t: &toml::Table, k: &str| {
            t.get(k)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string()
        };
        list.into_iter()
            .flatten()
            .filter_map(|item| item.as_table())
            .map(|t| (text(t, "binding"), text(t, "queue")))
            .collect()
    }

    /// The Workers AI binding's name (`bindings::ai`), when the mode has one.
    pub fn ai_binding(&self) -> Option<String> {
        lookup(&self.table, &["ai", "binding"])
            .and_then(|v| v.as_str())
            .map(str::to_string)
    }

    /// The Cloudflare Images binding's name (`bindings::images`), when the mode has one.
    pub fn images_binding(&self) -> Option<String> {
        lookup(&self.table, &["images", "binding"])
            .and_then(|v| v.as_str())
            .map(str::to_string)
    }

    /// The name of the binding that reads the public files (`bindings::assets`), when the mode has one.
    pub fn assets_binding(&self) -> Option<String> {
        lookup(&self.table, &["assets", "binding"])
            .and_then(|v| v.as_str())
            .map(str::to_string)
    }

    /// The Durable Object bindings: the binding's name and the class's. The site's own (`bindings::durable_object`),
    /// then the two Hermet reaches its classes for WebSocket routes through (`Worker::websockets`), when the mode has them.
    pub fn durable_object_bindings(&self) -> Vec<(String, String)> {
        let list = lookup(&self.table, &["durable_objects", "bindings"]).and_then(|v| v.as_array());
        let text = |t: &toml::Table, k: &str| {
            t.get(k)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string()
        };
        list.into_iter()
            .flatten()
            .filter_map(|item| item.as_table())
            .map(|t| (text(t, "name"), text(t, "class_name")))
            .collect()
    }

    /// The Durable Object classes in the Worker's exports, in name order: the entries of `exports` whose type is
    /// `durable-object`. The site's own (`Worker::exports`) and Hermet's two for WebSocket routes (`Worker::websockets`),
    /// when the mode says a state for them. The Gate and the Shared Renderer are not among them.
    pub fn durable_object_classes(&self) -> Vec<ObjectClass> {
        let Some(exports) = self.table.get("exports").and_then(|v| v.as_table()) else {
            return Vec::new();
        };
        let text = |t: &toml::Table, k: &str| t.get(k).and_then(|v| v.as_str()).map(str::to_string);
        exports
            .iter()
            .filter_map(|(name, entry)| Some((name, entry.as_table()?)))
            .filter(|(_, entry)| text(entry, "type").as_deref() == Some("durable-object"))
            .map(|(name, entry)| {
                let state = match text(entry, "state").as_deref() {
                    Some("renamed") => {
                        ObjectClassState::RenamedTo(text(entry, "renamed_to").unwrap_or_default())
                    }
                    Some("deleted") => ObjectClassState::Deleted,
                    _ => ObjectClassState::Live {
                        storage: text(entry, "storage").unwrap_or_default(),
                    },
                };
                ObjectClass {
                    name: name.clone(),
                    state,
                }
            })
            .collect()
    }

    /// The custom domains (`Worker::domains`). Empty if there are none.
    pub fn domains(&self) -> Vec<String> {
        routes_of(&self.table).unwrap_or_default().0
    }

    /// The routes with a path (`triggers::fetch`), as patterns: `example.com/api/*`. Empty if there are none.
    pub fn routes(&self) -> Vec<String> {
        routes_of(&self.table).unwrap_or_default().1
    }

    /// The custom domains as the domains API takes them: `[{"hostname":"…"}]`.
    pub fn domains_json(&self) -> String {
        format!(
            "[{}]",
            self.domains()
                .iter()
                .map(|d| format!("{{\"hostname\":{}}}", json_string(d)))
                .collect::<Vec<_>>()
                .join(",")
        )
    }

    /// Upload metadata (multipart `metadata`). The shape matches `createWorkerUploadForm` in wrangler 4.172.1
    /// (verified in step 0): `cache_options` = `[cache]` as is, `exports` = `[exports]` as is (the Gate, the Shared Renderer and
    /// the Durable Object classes, which Cloudflare creates, renames and deletes from it; checked on Cloudflare 2026-12-11),
    /// `keep_bindings` = keep Secrets. `main_module` is the name of the entry point among the modules sent.
    pub fn upload_metadata(&self, main_module: &str, assets: Option<&AssetsUpload>) -> String {
        self.upload_metadata_with(main_module, assets, &[], &[])
    }

    /// The text variables (`vars`) the Worker upload sends, each with the size of its value as sent (bytes of UTF-8:
    /// the text of a string, the JSON text of any other value), in the order they are sent. No secret is among them.
    pub fn var_sizes(&self) -> Vec<(String, usize)> {
        let Some(vars) = self.table.get("vars").and_then(|v| v.as_table()) else {
            return Vec::new();
        };
        vars.iter()
            .map(|(name, value)| {
                let size = match value {
                    toml::Value::String(text) => text.len(),
                    other => to_json(other).len(),
                };
                (name.clone(), size)
            })
            .collect()
    }

    /// [`Resolved::upload_metadata_with`] without settings to keep.
    pub fn upload_metadata_with_secrets(
        &self,
        main_module: &str,
        assets: Option<&AssetsUpload>,
        secrets: &[(&str, &str)],
    ) -> String {
        self.upload_metadata_with(main_module, assets, secrets, &[])
    }

    /// [`Resolved::upload_metadata`] with Secrets the upload itself sets (name and value): each becomes a
    /// `secret_text` binding of the Worker in the same step as its code, and the Worker's other Secrets are kept
    /// (`keep_bindings`). `hermet deploy` sends a Worker's first session key this way, so no version of the Worker
    /// runs without one. The text this returns holds the values: it is sent, and written nowhere.
    ///
    /// `kept`: settings of the Worker that `cloudflare.rs` does not set, each as its name and its JSON text. An upload
    /// removes what it leaves out, so `hermet deploy` reads them first and sends them back here. `limits` in it stands
    /// for all the limits, the CPU limit of `cloudflare.rs` included.
    pub fn upload_metadata_with(
        &self,
        main_module: &str,
        assets: Option<&AssetsUpload>,
        secrets: &[(&str, &str)],
        kept: &[(&str, String)],
    ) -> String {
        let bindings: Vec<String> = self
            .upload_bindings(assets.is_some(), secrets)
            .iter()
            .map(|(name, fields)| format!("{{\"name\":{},{fields}}}", json_string(name)))
            .collect();
        let mut fields = self.upload_fields(main_module);
        // observability: put the [observability] table in as is (same as createWorkerUploadForm in Wrangler 4.172.1; since 2026-11-22.
        // Previously it was "not applied, with a warning", so the deployed Worker's logging settings differed from wrangler.toml)
        if let Some(v) = self.observability_json() {
            fields.push(format!("\"observability\":{v}"));
        }
        if !kept.iter().any(|(name, _)| *name == "limits") {
            fields.extend(self.limits_field());
        }
        for (name, value) in kept {
            fields.push(format!("{}:{value}", json_string(name)));
        }
        fields.push(format!("\"bindings\":[{}]", bindings.join(",")));
        fields.push("\"keep_bindings\":[\"secret_text\",\"secret_key\"]".to_string());
        // Public files (same shape as createWorkerUploadForm in Wrangler 4.172.1): assets.jwt is the upload completion token,
        // assets.config is the [assets] settings plus the contents of _redirects and _headers in the public directory (omitted when absent)
        if let Some(a) = assets {
            let mut config = self.assets_config();
            for (key, text) in [("_redirects", &a.redirects), ("_headers", &a.headers)] {
                if let Some(t) = text {
                    config.push(format!("{}:{}", json_string(key), json_string(t)));
                }
            }
            fields.push(format!(
                "\"assets\":{{\"jwt\":{},\"config\":{{{}}}}}",
                json_string(&a.jwt),
                config.join(",")
            ));
        }
        format!("{{{}}}", fields.join(","))
    }

    /// The metadata of a deployment to a Worker Preview (`POST …/previews/{id}/deployments`). Its bindings are in `env`, by
    /// name. What is not sent is gone, or is kept when the Preview was made while the Worker had a Previews Base (checked
    /// on Cloudflare, 2027-01-01). So both are said: `kept` names the secrets taken over from the Preview's last
    /// deployment, and `removed` the bindings the Preview no longer has. `jwt`: the upload completion token of the public
    /// files; their `_headers` and `_redirects` are sent as files.
    pub fn preview_metadata(
        &self,
        main_module: &str,
        jwt: Option<&str>,
        secrets: &[(&str, &str)],
        kept: &[String],
        removed: &[String],
    ) -> String {
        let env: Vec<String> = self
            .upload_bindings(jwt.is_some(), secrets)
            .iter()
            .map(|(name, fields)| format!("{}:{{{fields}}}", json_string(name)))
            .chain(
                kept.iter()
                    .map(|name| format!("{}:{{\"type\":\"inherit\"}}", json_string(name))),
            )
            .chain(
                removed
                    .iter()
                    .map(|name| format!("{}:null", json_string(name))),
            )
            .collect();
        let mut fields = self.upload_fields(main_module);
        fields.push(format!("\"env\":{{{}}}", env.join(",")));
        // The CPU limit of cloudflare.rs. The limits of the Preview itself are not read, and production's are not sent
        fields.extend(self.limits_field());
        if let Some(jwt) = jwt {
            fields.push(format!(
                "\"assets\":{{\"jwt\":{},\"config\":{{{}}}}}",
                json_string(jwt),
                self.assets_config().join(",")
            ));
        }
        format!("{{{}}}", fields.join(","))
    }

    /// The bindings an upload has, without secrets: each name with its fields, as Cloudflare names them.
    pub fn sent_bindings(&self) -> Vec<(String, crate::json::Json)> {
        self.upload_bindings(self.has_assets(), &[])
            .into_iter()
            .filter_map(|(name, fields)| {
                Some((name, crate::json::Json::parse(&format!("{{{fields}}}"))?))
            })
            .collect()
    }

    /// `Worker::observability(…)`, as JSON.
    pub fn observability_json(&self) -> Option<String> {
        self.table.get("observability").map(to_json)
    }

    /// What `cloudflare.rs` says of the CPU limit. `None`: nothing, so a deploy keeps the limit the Worker has.
    pub fn cpu_limit(&self) -> Option<CpuLimit> {
        if self.cpu_ms_default {
            return Some(CpuLimit::Default);
        }
        let ms = lookup(&self.table, &["limits", "cpu_ms"])?.as_integer()?;
        Some(CpuLimit::Ms(ms))
    }

    /// The limits `cloudflare.rs` sets, as a field of an upload's metadata.
    fn limits_field(&self) -> Option<String> {
        match self.cpu_limit()? {
            CpuLimit::Ms(ms) => Some(format!("\"limits\":{{\"cpu_ms\":{ms}}}")),
            CpuLimit::Default => None,
        }
    }

    fn assets_config(&self) -> Vec<String> {
        ["html_handling", "not_found_handling", "base_path"]
            .iter()
            .filter_map(|key| {
                let value = lookup(&self.table, &["assets", key])?.as_str()?;
                Some(format!("{}:{}", json_string(key), json_string(value)))
            })
            .collect()
    }

    /// The bindings of an upload, each as its name and its fields (`"type":…`, without the braces). `assets`: with the
    /// binding of the public files.
    fn upload_bindings(&self, assets: bool, secrets: &[(&str, &str)]) -> Vec<(String, String)> {
        let mut bindings = Vec::new();
        for (name, value) in secrets {
            bindings.push((
                name.to_string(),
                format!("\"type\":\"secret_text\",\"text\":{}", json_string(value)),
            ));
        }
        if let Some(vars) = self.table.get("vars").and_then(|v| v.as_table()) {
            for (name, value) in vars {
                bindings.push(match value {
                    toml::Value::String(text) => (
                        name.to_string(),
                        format!("\"type\":\"plain_text\",\"text\":{}", json_string(text)),
                    ),
                    other => (
                        name.to_string(),
                        format!("\"type\":\"json\",\"json\":{}", to_json(other)),
                    ),
                });
            }
        }
        let each = |kind: &str| {
            self.table
                .get(kind)
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|i| i.as_table()).collect::<Vec<_>>())
                .unwrap_or_default()
        };
        let s = |t: &toml::Table, k: &str| {
            t.get(k)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string()
        };
        for b in each("kv_namespaces") {
            bindings.push((
                s(b, "binding"),
                format!(
                    "\"type\":\"kv_namespace\",\"namespace_id\":{}",
                    json_string(&s(b, "id"))
                ),
            ));
        }
        for b in each("d1_databases") {
            bindings.push((
                s(b, "binding"),
                format!(
                    "\"type\":\"d1\",\"id\":{}",
                    json_string(&s(b, "database_id"))
                ),
            ));
        }
        for b in each("r2_buckets") {
            let jurisdiction = match b.get("jurisdiction").and_then(|v| v.as_str()) {
                Some(j) => format!(",\"jurisdiction\":{}", json_string(j)),
                None => String::new(),
            };
            bindings.push((
                s(b, "binding"),
                format!(
                    "\"type\":\"r2_bucket\",\"bucket_name\":{}{jurisdiction}",
                    json_string(&s(b, "bucket_name"))
                ),
            ));
        }
        // Email sending: the binding's name, and the restrictions that are set (the keys are those of `[[send_email]]`)
        for b in each("send_email") {
            let mut fields = "\"type\":\"send_email\"".to_string();
            for key in [
                "destination_address",
                "allowed_destination_addresses",
                "allowed_sender_addresses",
            ] {
                if let Some(v) = b.get(key) {
                    fields.push_str(&format!(",\"{key}\":{}", to_json(v)));
                }
            }
            bindings.push((s(b, "name"), fields));
        }
        // Rate Limiting: the namespace as text, and `simple` (limit and period) as written
        for b in each("ratelimits") {
            let simple = b
                .get("simple")
                .map(to_json)
                .unwrap_or_else(|| "{}".to_string());
            bindings.push((
                s(b, "name"),
                format!(
                    "\"type\":\"ratelimit\",\"namespace_id\":{},\"simple\":{simple}",
                    json_string(&s(b, "namespace_id"))
                ),
            ));
        }
        // A queue to send to: the queue by its name
        for (binding, queue) in self.queue_producers() {
            bindings.push((
                binding.to_string(),
                format!("\"type\":\"queue\",\"queue_name\":{}", json_string(&queue)),
            ));
        }
        // A Durable Object class of this Worker: the class by its name. The classes themselves are in `exports`
        for (binding, class) in self.durable_object_bindings() {
            bindings.push((
                binding.to_string(),
                format!(
                    "\"type\":\"durable_object_namespace\",\"class_name\":{}",
                    json_string(&class)
                ),
            ));
        }
        // Workers AI: the binding's name and nothing else. There is nothing to create beforehand
        if let Some(name) = self.ai_binding() {
            bindings.push((name.to_string(), "\"type\":\"ai\"".to_string()));
        }
        // Cloudflare Images: the same shape
        if let Some(name) = self.images_binding() {
            bindings.push((name.to_string(), "\"type\":\"images\"".to_string()));
        }
        // The Worker's own version (Hermet's binding; the same shape as createWorkerUploadForm in Wrangler 4.172.1)
        if let Some(name) =
            lookup(&self.table, &["version_metadata", "binding"]).and_then(|v| v.as_str())
        {
            bindings.push((
                name.to_string(),
                "\"type\":\"version_metadata\"".to_string(),
            ));
        }
        // [assets] binding (how the Worker reads the public files). Only when uploading
        if let (Some(_), Some(name)) = (
            assets.then_some(()),
            lookup(&self.table, &["assets", "binding"]).and_then(|v| v.as_str()),
        ) {
            bindings.push((name.to_string(), "\"type\":\"assets\"".to_string()));
        }
        bindings
    }

    /// The fields of an upload that a deploy and a Preview have in common: the main module, and how it runs.
    fn upload_fields(&self, main_module: &str) -> Vec<String> {
        let mut fields = vec![format!("\"main_module\":{}", json_string(main_module))];
        if let Some(date) = self
            .table
            .get("compatibility_date")
            .and_then(|v| v.as_str())
        {
            fields.push(format!("\"compatibility_date\":{}", json_string(date)));
        }
        for (key, name) in [
            ("compatibility_flags", "compatibility_flags"),
            ("cache", "cache_options"),
            ("exports", "exports"),
        ] {
            if let Some(v) = self.table.get(key) {
                fields.push(format!("\"{name}\":{}", to_json(v)));
            }
        }
        fields
    }
}

/// The names a built Worker's main module exports (`build/index.js`, written by worker-build): `export const Name = …`,
/// `export class Name`, `export function Name`, and each name of an `export { a, b as Name };` list. The default export
/// is not a name. Only statements that start a line are read, which is how worker-build writes them.
pub fn exported_names(main_module: &str) -> std::collections::BTreeSet<String> {
    let ident = |text: &str| -> Option<String> {
        let name: String = text
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$')
            .collect();
        (!name.is_empty()).then_some(name)
    };
    let mut names = std::collections::BTreeSet::new();
    for line in main_module.lines() {
        let Some(rest) = line.strip_prefix("export ") else {
            continue;
        };
        let rest = rest.trim_start();
        if let Some(list) = rest.strip_prefix('{') {
            // `a`, `a as b`: the exported name is the last word of each item
            for item in list.split('}').next().unwrap_or_default().split(',') {
                names.extend(item.split_whitespace().last().and_then(ident));
            }
            continue;
        }
        let rest = rest.strip_prefix("async ").unwrap_or(rest);
        for keyword in [
            "const ",
            "let ",
            "var ",
            "class ",
            "function* ",
            "function ",
        ] {
            if let Some(after) = rest.strip_prefix(keyword) {
                names.extend(ident(after));
                break;
            }
        }
    }
    names
}

/// What the mode's Durable Object classes and the built Worker disagree on, in words: a class declared with a storage
/// that the Worker does not export, and a class declared renamed or deleted that it still exports. Cloudflare refuses
/// the upload for each (checked on Cloudflare 2026-12-11), so the build stops on them first. A class the Worker exports
/// that the mode does not declare is not one of them: Cloudflare accepts it, and nothing can reach it.
pub fn durable_object_export_problems(me: &Resolved, main_module: &str) -> Vec<String> {
    let classes = me.durable_object_classes();
    if classes.is_empty() {
        return Vec::new();
    }
    let exported = exported_names(main_module);
    let mut problems = Vec::new();
    for class in classes {
        let name = &class.name;
        // Hermet's two classes: the build writes them for the mode, where the site's code asks for them. The record's
        // is there for the WebSocket routes, or by itself (Worker::revocation_record)
        if is_websocket_class(name) {
            // Which of the mode's two settings the class is there (or gone) by: the record's own setting for the
            // record's class where the routes do not account for it, the routes' state otherwise
            let by_record = *name == WEBSOCKET_OBJECTS[1].1 && me.revocation_record().is_some();
            match (&class.state, exported.contains(name)) {
                (ObjectClassState::Live { .. }, false) if !by_record => problems.push(format!(
                    "the mode says a state for the site's WebSocket routes (Worker::websockets), and the built Worker does not export Hermet's class {name}. Write hermet::websocket_classes!(manifest::app()); in the site's lib.rs, beside the Gate and the Shared Renderer"
                )),
                (ObjectClassState::Live { .. }, false) => problems.push(format!(
                    "the mode has the record of each user's revocations (Worker::revocation_record), and the built Worker does not export Hermet's class {name}. Write hermet::websocket_classes!(manifest::app()); in the site's lib.rs, beside the Gate and the Shared Renderer (the line of a site with WebSocket routes: in this mode it writes the record's class alone)"
                )),
                (ObjectClassState::Deleted, true) if !by_record => problems.push(format!(
                    "the mode deletes the data of the site's WebSocket routes (WebSockets::DeleteData), and the built Worker still exports the class {name}. The site's code has a type of this name, which is Hermet's: take it out"
                )),
                (ObjectClassState::Deleted, true) => problems.push(format!(
                    "the mode deletes the record of each user's revocations (RevocationRecord::DeleteData), and the built Worker still exports the class {name}. The site's code has a type of this name, which is Hermet's: take it out"
                )),
                _ => {}
            }
            continue;
        }
        match (&class.state, exported.contains(name)) {
            (ObjectClassState::Live { .. }, false) => problems.push(format!(
                "the Durable Object class {name} is declared in Worker::exports, and the built Worker does not export it. A class is a type with #[durable_object] whose name is the declared one, in the site's crate (a module of it counts)"
            )),
            (ObjectClassState::RenamedTo(to), true) => problems.push(format!(
                "the Durable Object class {name} is declared renamed to {to}, and the built Worker still exports {name}. Rename the type in the code, or take .renamed_to(…) out"
            )),
            (ObjectClassState::Deleted, true) => problems.push(format!(
                "the Durable Object class {name} is declared deleted, and the built Worker still exports it. Take the type out of the code first: a deploy deletes the class's objects and their data"
            )),
            _ => {}
        }
    }
    problems
}

/// The IDs of the WebSocket routes the site's code registers, read from the built Worker's Wasm: one for each place in
/// the code that registers a route (`hermet::websocket_route!` leaves it in the section
/// [`hermet_syntax::WEBSOCKET_ROUTES_SECTION`]), in the order they are there. An ID that is there twice is given twice.
/// A constant of a route that nothing registers is not among them. Empty for a Worker without a route.
///
/// The Worker is not run for this. `Err` for a file that is not Wasm, or whose section is not what the macro writes.
pub fn websocket_routes_in_wasm(wasm: &[u8]) -> Result<Vec<String>, String> {
    let sections = custom_sections(wasm)
        .ok_or("the built Worker's Wasm cannot be read for its WebSocket routes")?;
    let mut routes = Vec::new();
    for (name, mut entries) in sections {
        if name != hermet_syntax::WEBSOCKET_ROUTES_SECTION.as_bytes() {
            continue;
        }
        while let Some((&length, after)) = entries.split_first() {
            let id = after
                .get(..usize::from(length))
                .and_then(|id| std::str::from_utf8(id).ok())
                .filter(|id| !id.is_empty());
            let id = id.ok_or("the built Worker's list of WebSocket routes is not one this version of Hermet writes. Build the site again with the hermet crate of this version")?;
            routes.push(id.to_string());
            entries = &after[usize::from(length)..];
        }
    }
    Ok(routes)
}

/// The version of the check of the manifest that the built Worker answers ([`hermet_syntax::MANIFEST_CHECK_SECTION`],
/// which the runtime writes beside the Shared Renderer), read from its Wasm without running it. `None` for a Worker built with a
/// Hermet older than the check. `Err` for a file that is not Wasm, or a section that is not one byte.
pub fn manifest_check_in_wasm(wasm: &[u8]) -> Result<Option<u8>, String> {
    let sections = custom_sections(wasm).ok_or("the built Worker's Wasm cannot be read")?;
    let mut found = None;
    for (name, content) in sections {
        if name != hermet_syntax::MANIFEST_CHECK_SECTION.as_bytes() {
            continue;
        }
        // The section is one byte in each copy of the runtime that is linked; one runtime is linked into a Worker
        match (content, found) {
            ([version], None) => found = Some(*version),
            ([version], Some(seen)) if *version == seen => {}
            _ => {
                return Err(format!(
                    "the built Worker's section {} is not one this version of Hermet reads",
                    hermet_syntax::MANIFEST_CHECK_SECTION
                ))
            }
        }
    }
    Ok(found)
}

/// The URLs of the JS and CSS files that the build of this Worker wrote to the public directory, read from its Wasm
/// ([`hermet_syntax::PUBLIC_FILES_SECTION`]). Empty for a Worker without any, and for one built with a Hermet that does
/// not write the section (0.13.0 and earlier).
pub fn public_files_in_wasm(wasm: &[u8]) -> Result<std::collections::BTreeSet<String>, String> {
    let sections = custom_sections(wasm)
        .ok_or("the built Worker's Wasm cannot be read for its public files")?;
    let mut files = std::collections::BTreeSet::new();
    for (_, content) in sections
        .into_iter()
        .filter(|(name, _)| *name == hermet_syntax::PUBLIC_FILES_SECTION.as_bytes())
    {
        let text = std::str::from_utf8(content).map_err(|_| {
            format!(
                "the built Worker's section {} is not one this version of Hermet reads",
                hermet_syntax::PUBLIC_FILES_SECTION
            )
        })?;
        files.extend(text.lines().map(String::from));
    }
    Ok(files)
}

/// The lines of the section [`hermet_syntax::ASSETS_SECTION`] of a built Worker's Wasm: what the site names in
/// `assets/`. Empty for a site that does not use the folder.
pub(crate) fn assets_lines(wasm: &[u8]) -> Result<std::collections::BTreeSet<String>, String> {
    let sections =
        custom_sections(wasm).ok_or("the built Worker's Wasm cannot be read for its assets")?;
    let mut lines = std::collections::BTreeSet::new();
    for (_, content) in sections
        .into_iter()
        .filter(|(name, _)| *name == hermet_syntax::ASSETS_SECTION.as_bytes())
    {
        let text = std::str::from_utf8(content).map_err(|_| {
            format!(
                "the built Worker's section {} is not one this version of Hermet reads",
                hermet_syntax::ASSETS_SECTION
            )
        })?;
        lines.extend(text.lines().map(String::from));
    }
    Ok(lines)
}

/// Where the data of a Wasm module is in its bytes (the data sections): what [`crate::assets`] may write in.
pub(crate) fn data_ranges(wasm: &[u8]) -> Option<Vec<std::ops::Range<usize>>> {
    let start = wasm.as_ptr() as usize;
    Some(
        wasm_sections(wasm)?
            .into_iter()
            .filter(|(kind, _)| *kind == 11)
            .map(|(_, section)| {
                let at = section.as_ptr() as usize - start;
                at..at + section.len()
            })
            .collect(),
    )
}

/// Whether the site receives email: the built Worker has a handler of it (`#[event(email)]`), read from what its Wasm
/// exports without running it.
pub fn receives_email_in_wasm(wasm: &[u8]) -> Result<bool, String> {
    let read = || {
        // The export section: how many, then for each its name, a byte for its kind (0: a function), and an index
        for (_, exports) in wasm_sections(wasm)?
            .into_iter()
            .filter(|(kind, _)| *kind == 7)
        {
            let (count, mut rest) = leb128(exports)?;
            for _ in 0..count {
                let (name, after) = counted(rest)?;
                let (&kind, after) = after.split_first()?;
                if name == b"email" && kind == 0 {
                    return Some(true);
                }
                rest = leb128(after)?.1;
            }
        }
        Some(false)
    };
    read().ok_or_else(|| "the built Worker's Wasm cannot be read for what it exports".to_string())
}

/// An unsigned LEB128 number of at most 32 bits, and what follows it.
fn leb128(bytes: &[u8]) -> Option<(usize, &[u8])> {
    let mut value = 0u32;
    for (i, byte) in bytes.iter().take(5).enumerate() {
        value |= u32::from(byte & 0x7f).checked_shl(7 * i as u32)?;
        if byte & 0x80 == 0 {
            return Some((value as usize, &bytes[i + 1..]));
        }
    }
    None
}

/// As many bytes as the number before them says, and what follows them.
fn counted(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (length, rest) = leb128(bytes)?;
    (rest.len() >= length).then(|| rest.split_at(length))
}

/// The custom sections of a Wasm module, in order: name, then content. `None` when `wasm` is not one.
fn custom_sections(wasm: &[u8]) -> Option<Vec<(&[u8], &[u8])>> {
    // A custom section: its name, then its content
    wasm_sections(wasm)?
        .into_iter()
        .filter(|(kind, _)| *kind == 0)
        .map(|(_, section)| counted(section))
        .collect()
}

/// The sections of a Wasm module, in order: kind, then content. `None` when `wasm` is not one.
fn wasm_sections(wasm: &[u8]) -> Option<Vec<(u8, &[u8])>> {
    let mut rest = wasm
        .strip_prefix(b"\0asm")
        .and_then(|after| after.get(4..))?;
    let mut sections = Vec::new();
    while let Some((&kind, after)) = rest.split_first() {
        let (section, after) = counted(after)?;
        rest = after;
        sections.push((kind, section));
    }
    Some(sections)
}

/// What the routes the site's code registers (`routes`: [`websocket_routes_in_wasm`]) and the mode's state for them do
/// not agree on, in words: an ID that is registered at more than one place, routes in a mode that says nothing of
/// WebSocket routes, and routes in a mode that deletes their data. The build stops on each, before anything is sent.
pub fn websocket_route_problems(me: &Resolved, routes: &[String]) -> Vec<String> {
    let mut ids: Vec<&String> = routes.iter().collect();
    ids.sort();
    let mut problems = Vec::new();
    for same in ids.chunk_by(|a, b| a == b).filter(|same| same.len() > 1) {
        problems.push(format!(
            "the WebSocket route ID {:?} is registered at {} places in the site's code (hermet::websocket_route!). An ID names its route's rooms and what they stored: register a route once, and give each route an ID of its own",
            same[0],
            same.len()
        ));
    }
    ids.dedup();
    if ids.is_empty() {
        return problems;
    }
    let (label, list) = (
        me.label(),
        ids.iter()
            .map(|id| id.as_str())
            .collect::<Vec<_>>()
            .join(", "),
    );
    match me.websockets {
        None => problems.push(format!(
            "the site's code registers WebSocket routes ({list}), and {label} says nothing of WebSocket routes. Write the state on the mode's Worker: .websockets(WebSockets::Enabled) to have the routes on, or .websockets(WebSockets::DisabledKeepData) to have them stopped in this mode"
        )),
        Some(WebSockets::DeleteData) => problems.push(format!(
            "the site's code registers WebSocket routes ({list}), and {label} deletes what their rooms stored (WebSockets::DeleteData). Take the routes out of the manifest, or change to a state that keeps the data (WebSockets::DisabledKeepData, or WebSockets::Enabled)"
        )),
        Some(WebSockets::Enabled | WebSockets::DisabledKeepData) => {}
    }
    problems
}

/// What a build says of routes that are stopped in the mode it builds: the stop is written, so the build goes on.
pub fn websocket_routes_stopped(me: &Resolved, routes: &[String]) -> Option<String> {
    let mut ids: Vec<&str> = routes.iter().map(String::as_str).collect();
    ids.sort();
    ids.dedup();
    (me.websockets == Some(WebSockets::DisabledKeepData) && !ids.is_empty()).then(|| {
        format!(
            "Stopped in {} (WebSockets::DisabledKeepData): the WebSocket routes {}. This build refuses their handshakes and the messages handlers send to them; what their rooms stored stays",
            me.label(),
            ids.join(", ")
        )
    })
}

/// Converts a TOML value to JSON. Datetimes become strings.
pub fn to_json(value: &toml::Value) -> String {
    match value {
        toml::Value::String(s) => json_string(s),
        toml::Value::Integer(i) => i.to_string(),
        // Debug formatting keeps a float a float in the text (1.0, 1e100). Display would write 1.0 as 1, which reads back
        // as an integer, and 1e100 as a hundred-and-one-digit integer, which does not read back at all
        toml::Value::Float(f) if f.is_finite() => format!("{f:?}"),
        toml::Value::Float(_) => "null".to_string(),
        toml::Value::Boolean(b) => b.to_string(),
        toml::Value::Datetime(d) => json_string(&d.to_string()),
        toml::Value::Array(a) => {
            format!("[{}]", a.iter().map(to_json).collect::<Vec<_>>().join(","))
        }
        toml::Value::Table(t) => format!(
            "{{{}}}",
            t.iter()
                .map(|(k, v)| format!("{}:{}", json_string(k), to_json(v)))
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

/// The configuration files Wrangler reads, by name. Hermet reads none of them.
pub const WRANGLER_FILES: [&str; 3] = ["wrangler.toml", "wrangler.json", "wrangler.jsonc"];

/// Checks that the site is configured in `cloudflare.rs` and only there: `config.missing` when the site root has no
/// `cloudflare.rs`, and one `config.wrangler_file` for each Wrangler configuration file next to it (the file found is in
/// `file`). Wrangler in someone's CI would read that file instead, and deploy settings Hermet never checked.
///
/// `.hermet/wrangler/<mode>.json`, which the build writes for `wrangler dev --config`, is not at the site root and passes.
/// `check`, `build`, `deploy` and `secret put` all call this before anything else, and stop on any result.
pub fn diagnose_config_files(root: &Path) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    if !root.join(crate::CONFIG_RS).is_file() {
        out.push(
            Diagnostic::new("config.missing", crate::CONFIG_RS, format!("there is no {} in {}. Hermet reads the site's Cloudflare configuration from that file only", crate::CONFIG_RS, root.display()))
                .fix("run hermet in the site folder (or pass --dir), or start a site with hermet new"),
        );
    }
    for f in WRANGLER_FILES.into_iter().filter(|f| root.join(f).exists()) {
        out.push(
            Diagnostic::new("config.wrangler_file", f, format!("{f} is at the site root. Hermet reads only {}, and Wrangler would read {f} instead", crate::CONFIG_RS))
                .fix(format!("move what {f} sets into {} and delete {f}. For wrangler dev, use the file the build writes: npx wrangler dev --config .hermet/wrangler/<mode>.json", crate::CONFIG_RS)),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diag::Severity;

    /// One mode's settings, as the checks see them (what `Resolved::from_config_json` makes from a mode of cloudflare.rs)
    const BASE: &str = r#"
name = "shop-dev-alice"
main = "build/index.js"
compatibility_date = "2026-11-13"
[build]
command = "worker-build --release"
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
[triggers]
crons = []
[[d1_databases]]
binding = "CATALOG"
database_name = "shop-catalog-alice"
database_id = "bbbb"
[[kv_namespaces]]
binding = "SESSIONS"
id = "kv-alice"
"#;

    /// A resolved environment of mode `alice` from settings written as a table
    fn resolved(settings: &str) -> Resolved {
        let table: toml::Table = settings.parse().unwrap();
        let name = table
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        Resolved {
            env: Some("alice".to_string()),
            name,
            table,
            web_analytics: false,
            public_origin: None,
            base_path: String::new(),
            service_worker: None,
            websockets: None,
            routes_detached: Vec::new(),
            preview_domain: None,
            preview_domains_detached: Vec::new(),
            cpu_ms_default: false,
            shared_session_hosts: Vec::new(),
        }
    }

    /// The error codes in order (warnings excluded)
    fn codes(settings: &str) -> Vec<&'static str> {
        diagnose(&resolved(settings))
            .into_iter()
            .filter(|d| d.severity == Severity::Error)
            .map(|d| d.code)
            .collect()
    }

    /// Settings with `extra` inserted before `[build]` (top-level keys and tables)
    fn with(extra: &str) -> String {
        BASE.replace("[build]", &format!("{extra}\n[build]"))
    }

    #[test]
    fn a_complete_mode_passes() {
        assert_eq!(diagnose(&resolved(BASE)), vec![]);
        assert_eq!(resolved(BASE).label(), "mode alice");
        assert_eq!(
            Resolved {
                env: None,
                ..resolved(BASE)
            }
            .label(),
            "mode default"
        );
    }

    /// Review (2026-11-22): the name goes into the API path. Only allowed forms pass
    #[test]
    fn worker_name_must_be_a_plain_name() {
        for bad in [
            "shop/../other",
            "shop?x=1",
            "shop#a",
            "Shop-Dev-Alice",
            "shop dev",
            "shop_dev",
            "-shop",
            "shop-",
            "",
            "shop.dev",
            "shöp",
        ] {
            assert_eq!(
                codes(&BASE.replace("shop-dev-alice", bad)),
                ["deploy.name_invalid"],
                "{bad}"
            );
            assert!(worker_name_problem(bad).is_some(), "{bad}");
        }
        assert!(
            worker_name_problem(&"a".repeat(64)).is_some()
                && worker_name_problem(&"a".repeat(63)).is_none()
        );
        assert!(
            worker_name_problem("shop-dev-alice2").is_none()
                && worker_name_problem("2shop").is_none()
        );
        assert_eq!(
            codes(&BASE.replace("name = \"shop-dev-alice\"\n", "")),
            ["deploy.name_missing"]
        );
    }

    /// Review (2026-11-22): cron must be an array of strings. Other shapes do not silently become "no cron" (removing the schedules)
    #[test]
    fn crons_must_be_a_list_of_strings() {
        for bad in [
            "crons = \"0 * * * *\"",
            "crons = [\"0 * * * *\", 5]",
            "crons = [[\"0 * * * *\"]]",
            "crons = true",
            "crons = { a = 1 }",
        ] {
            let w = BASE.replace("crons = []", bad);
            assert_eq!(codes(&w), ["deploy.cron_invalid"], "{bad}");
            // The body the deploy sends cannot be built either (even if called without the check, it does not send an empty array)
            assert!(
                resolved(&w).schedules_json().is_err() && resolved(&w).crons().is_err(),
                "{bad}"
            );
        }
        // [triggers] is not a table
        assert_eq!(
            codes(
                &BASE
                    .replace("[triggers]\ncrons = []\n", "")
                    .replace("[build]", "triggers = \"x\"\n[build]")
            ),
            ["deploy.cron_invalid"]
        );
        // An explicit crons = [] becomes the removal body (an empty array)
        assert_eq!(resolved(BASE).schedules_json().unwrap(), "[]");
        let w = BASE.replace("crons = []", "crons = [\"0 * * * *\", \"*/5 * * * *\"]");
        assert_eq!(codes(&w), [] as [&str; 0]);
        assert_eq!(resolved(&w).crons().unwrap(), ["0 * * * *", "*/5 * * * *"]);
    }

    #[test]
    fn storage_ids_are_required() {
        assert_eq!(
            codes(&BASE.replace("database_id = \"bbbb\"\n", "")),
            ["deploy.binding_id_missing"]
        );
    }

    #[test]
    fn routes_pass_as_custom_domains_and_as_patterns() {
        assert_eq!(
            codes(&with(
                "routes = [{ pattern = \"example.com/*\", zone_name = \"example.com\" }]"
            )),
            ["deploy.routes_unsupported"]
        );
        assert_eq!(
            codes(&with("route = \"example.com/*\"")),
            ["deploy.routes_unsupported"]
        );
        assert_eq!(codes(&with("routes = []\nroute = \"\"")), [] as [&str; 0]);
        // A custom domain beside a route, or with a setting Hermet does not send, stops too
        for bad in [
            "routes = [{ pattern = \"example.com\", custom_domain = true }, \"example.org\"]",
            "routes = [{ pattern = \"example.com\", custom_domain = false }]",
            "routes = [{ pattern = \"example.com\", custom_domain = true, zone_name = \"example.com\" }]",
            "routes = [{ pattern = \"example.com\", custom_domain = true, previews_enabled = true }]",
            "routes = \"example.com\"",
        ] {
            assert_eq!(codes(&with(bad)), ["deploy.routes_unsupported"], "{bad}");
            assert!(resolved(&with(bad)).domains().is_empty() && resolved(&with(bad)).routes().is_empty(), "{bad}");
        }
        // Patterns with a path, beside a custom domain. workers.dev is off with one, as with a domain
        let w = with("routes = [{ pattern = \"shop.example.com\", custom_domain = true }, \"example.com/api/*\"]");
        assert_eq!(codes(&w), [] as [&str; 0]);
        assert_eq!(
            (resolved(&w).domains(), resolved(&w).routes()),
            (
                vec!["shop.example.com".to_string()],
                vec!["example.com/api/*".to_string()]
            )
        );
        assert!(
            !resolved(&with("routes = [\"example.com/api/*\"]"))
                .addresses(None)
                .workers_dev
        );
        let w = with("routes = [{ pattern = \"example.com\", custom_domain = true }, { pattern = \"www.example.com\", custom_domain = true }]");
        assert_eq!(codes(&w), [] as [&str; 0]);
        let r = resolved(&w);
        assert_eq!(r.domains(), ["example.com", "www.example.com"]);
        assert_eq!(
            r.domains_json(),
            r#"[{"hostname":"example.com"},{"hostname":"www.example.com"}]"#
        );
        // A custom domain is a route: workers.dev and the preview URLs are off unless set
        assert_eq!(
            r.addresses(None).json(),
            r#"{"enabled":false,"previews_enabled":false}"#
        );
        assert_eq!(
            (
                resolved(BASE).domains(),
                resolved(BASE).domains_json().as_str()
            ),
            (Vec::new(), "[]")
        );
    }

    /// A queue to send to goes into the upload as `type: "queue"`; a queue to receive from is not a binding, and is
    /// read for the consumers API
    #[test]
    fn queues_in_the_upload_and_for_the_consumers_api() {
        let w = with(concat!(
            "[[queues.producers]]\nbinding = \"JOBS\"\nqueue = \"my-site-jobs\"\n",
            "[[queues.consumers]]\nconsumer = \"NOTIFY\"\nqueue = \"my-site-jobs\"\nmax_batch_size = 25\nmax_batch_timeout = 2\nmax_retries = 3\nmax_concurrency = 1\nretry_delay = 300\ndead_letter_queue = \"my-site-jobs-dead\"\n",
            "[[queues.consumers]]\nconsumer = \"DEAD\"\nqueue = \"my-site-jobs-dead\""
        ));
        assert_eq!(codes(&w), [] as [&str; 0]);
        let me = resolved(&w);
        let meta = me.upload_metadata("index.js", None);
        assert!(
            meta.contains(r#"{"name":"JOBS","type":"queue","queue_name":"my-site-jobs"}"#),
            "{meta}"
        );
        assert!(
            !meta.contains("NOTIFY") && !meta.contains("my-site-jobs-dead"),
            "{meta}"
        );
        let consumers = me.queue_consumers();
        assert_eq!(
            consumers
                .iter()
                .map(|c| (c.consumer.as_str(), c.queue.as_str()))
                .collect::<Vec<_>>(),
            [("NOTIFY", "my-site-jobs"), ("DEAD", "my-site-jobs-dead")]
        );
        let settings = me.queue_consumer_settings();
        assert_eq!(
            settings.iter().map(|(c, _)| c.clone()).collect::<Vec<_>>(),
            consumers
        );
        assert_eq!(
            settings[0].0.api_json_with("my-site", &settings[0].1),
            r#"{"type":"worker","script_name":"my-site","settings":{"batch_size":25,"max_retries":3,"max_wait_time_ms":2000,"max_concurrency":1,"retry_delay":300},"dead_letter_queue":"my-site-jobs-dead"}"#
        );
        // api_json is the body without the settings QueueConsumer does not have, as in 0.11.0
        assert_eq!(
            consumers[0].api_json("my-site"),
            r#"{"type":"worker","script_name":"my-site","settings":{"batch_size":25,"max_retries":3,"max_wait_time_ms":2000},"dead_letter_queue":"my-site-jobs-dead"}"#
        );
        assert_eq!(settings[1].1, QueueConsumerSettings::default());
        // Settings left out are not sent: Cloudflare's defaults apply
        assert_eq!(
            consumers[1].api_json("my-site"),
            r#"{"type":"worker","script_name":"my-site","settings":{}}"#
        );
        let code = crate::bindings_code(&me);
        assert!(code.contains("pub const r#JOBS: ::hermet::Queue<\n    r#JOBS // from hermet::bindings! { JOBS: Queue<crate::YourMessage> }\n> = ::hermet::Queue::binding(\"JOBS\");"), "{code}");
        // It receives from the queue JOBS sends to: one queue, one type
        assert!(code.contains("pub const r#NOTIFY: ::hermet::Consumer<\n    r#JOBS // from hermet::bindings! { JOBS: Queue<crate::YourMessage> }\n> = ::hermet::Consumer::of(\"NOTIFY\", \"my-site-jobs\");"), "{code}");
        // The dead letter queue has a type of its own, although what arrives there was sent to JOBS
        assert!(code.contains("pub const r#DEAD: ::hermet::Consumer<\n    r#DEAD // from hermet::bindings! { DEAD: Consumer<crate::YourMessage> }\n> = ::hermet::Consumer::of(\"DEAD\", \"my-site-jobs-dead\");"), "{code}");
        // Two bindings that send to one queue have one type too, the first one's (in name order), and so has its consumer.
        // A name that cannot be a constant gives the type to none
        let two = crate::bindings_code(&resolved(&with(concat!(
            "[[queues.producers]]\nbinding = \"LATER\"\nqueue = \"jobs\"\n",
            "[[queues.producers]]\nbinding = \"JOBS\"\nqueue = \"jobs\"\n",
            "[[queues.producers]]\nbinding = \"Self\"\nqueue = \"jobs\"\n",
            "[[queues.producers]]\nbinding = \"MAILS\"\nqueue = \"mails\"\n",
            "[[queues.consumers]]\nconsumer = \"A\"\nqueue = \"jobs\"\n"
        ))));
        assert_eq!(
            two.matches(
                "\n    r#JOBS // from hermet::bindings! { JOBS: Queue<crate::YourMessage> }\n"
            )
            .count(),
            3,
            "{two}"
        );
        assert_eq!(two.matches("\n    r#MAILS // from").count(), 1, "{two}");
        assert!(
            two.contains("// The Queue binding `Self` has no constant"),
            "{two}"
        );
        // The queues a deploy removes the Worker from: read by the deploy alone (not in the upload, no constant)
        assert!(me.queue_detached().is_empty());
        let d = with("[queues]\ndetached = [\"old-jobs\", \"older-jobs\"]");
        assert_eq!(codes(&d), [] as [&str; 0]);
        assert_eq!(resolved(&d).queue_detached(), ["old-jobs", "older-jobs"]);
        assert!(
            !resolved(&d)
                .upload_metadata("index.js", None)
                .contains("old-jobs")
                && !crate::bindings_code(&resolved(&d)).contains("old")
        );
        // A site without queues: no consumer, and a key of [queues] Hermet does not know stops the deploy
        assert!(
            resolved(BASE).queue_consumers().is_empty()
                && resolved(BASE).queue_producers().is_empty()
                && resolved(BASE).queue_detached().is_empty()
        );
        assert_eq!(
            codes(&with("[queues]\nother = 1")),
            ["deploy.unsupported_key"]
        );
    }

    /// A Durable Object binding goes into the upload as `type: "durable_object_namespace"`, and the classes go in
    /// `exports` beside the Gate and the Shared Renderer, as the configuration wrote them
    #[test]
    fn durable_objects_in_the_upload() {
        let w = with(concat!(
            "[[durable_objects.bindings]]\nname = \"COUNTER\"\nclass_name = \"Room\"\n",
            "[exports.Room]\ntype = \"durable-object\"\nstorage = \"sqlite\"\n",
            "[exports.Counter]\ntype = \"durable-object\"\nstate = \"renamed\"\nrenamed_to = \"Room\"\n",
            "[exports.Unused]\ntype = \"durable-object\"\nstate = \"deleted\""
        ));
        assert_eq!(codes(&w), [] as [&str; 0]);
        let me = resolved(&w);
        let meta = me.upload_metadata("index.js", None);
        assert!(
            meta.contains(
                r#"{"name":"COUNTER","type":"durable_object_namespace","class_name":"Room"}"#
            ),
            "{meta}"
        );
        assert!(
            meta.contains(concat!(
                r#""exports":{"Counter":{"renamed_to":"Room","state":"renamed","type":"durable-object"},"#,
                r#""Room":{"storage":"sqlite","type":"durable-object"},"#,
                r#""SharedRenderer":{"cache":{"enabled":true},"type":"worker"},"#,
                r#""Unused":{"state":"deleted","type":"durable-object"},"#,
                r#""default":{"cache":{"enabled":false},"type":"worker"}}"#
            )),
            "{meta}"
        );
        // The ordered history (`migrations`) is never sent: Cloudflare refuses an upload with both
        assert!(!meta.contains("migrations"), "{meta}");
        assert_eq!(
            me.durable_object_bindings(),
            [("COUNTER".to_string(), "Room".to_string())]
        );
        let class = |name: &str, state| ObjectClass {
            name: name.to_string(),
            state,
        };
        assert_eq!(
            me.durable_object_classes(),
            [
                class("Counter", ObjectClassState::RenamedTo("Room".to_string())),
                class(
                    "Room",
                    ObjectClassState::Live {
                        storage: "sqlite".to_string()
                    }
                ),
                class("Unused", ObjectClassState::Deleted),
            ]
        );
        let code = crate::bindings_code(&me);
        assert!(code.contains("pub const r#COUNTER: ::hermet::DurableObject = ::hermet::DurableObject::binding(\"COUNTER\");"), "{code}");
        // A site without a class: no binding, no class, and the exports are the two of Hermet's
        assert!(
            resolved(BASE).durable_object_bindings().is_empty()
                && resolved(BASE).durable_object_classes().is_empty()
        );
        assert!(!resolved(BASE)
            .upload_metadata("index.js", None)
            .contains("durable"));
        assert_eq!(
            codes(&with("[durable_objects]\nother = 1")),
            ["deploy.unsupported_key"]
        );
    }

    /// The classes a mode declares are compared with what the built Worker exports
    #[test]
    fn declared_classes_are_compared_with_the_built_worker() {
        // The export statements of worker-build (the pinned one), with a class of the site's among workers-rs's own
        let built = concat!(
            "import { WorkerEntrypoint } from \"cloudflare:workers\";\n",
            "// export const Commented = 1;\n",
            "export default new Proxy(Entrypoint, classProxyHooks);\n",
            "export const ContainerStartupOptions = new Proxy(exports.ContainerStartupOptions, classProxyHooks);\n",
            "export const Counter = new Proxy(exports.Counter, classProxyHooks);\n",
            "export const R2Range = new Proxy(exports.R2Range, classProxyHooks);\n",
            "export { __worker_entrypoint_0 as SharedRenderer };\n",
            "export class Plain {}\nexport async function run() {}\nexport { a, b as Other };\n",
        );
        assert_eq!(
            exported_names(built).into_iter().collect::<Vec<_>>(),
            [
                "ContainerStartupOptions",
                "Counter",
                "Other",
                "Plain",
                "R2Range",
                "SharedRenderer",
                "a",
                "run"
            ]
        );
        let mode = |exports: &str| resolved(&with(exports));
        let live = |name: &str| {
            format!("[exports.{name}]\ntype = \"durable-object\"\nstorage = \"sqlite\"\n")
        };
        assert_eq!(
            durable_object_export_problems(&mode(&live("Counter")), built),
            [] as [String; 0]
        );
        // Declared and not exported: the type is missing, or has another name
        let problems = durable_object_export_problems(&mode(&live("Room")), built);
        assert!(problems.len() == 1 && problems[0].starts_with("the Durable Object class Room is declared in Worker::exports, and the built Worker does not export it."), "{problems:?}");
        // Declared renamed or deleted, and still exported: Cloudflare refuses it, and a deletion would take the data
        let renamed = format!("{}[exports.Counter]\ntype = \"durable-object\"\nstate = \"renamed\"\nrenamed_to = \"Plain\"\n", live("Plain"));
        let problems = durable_object_export_problems(&mode(&renamed), built);
        assert!(problems.len() == 1 && problems[0].starts_with("the Durable Object class Counter is declared renamed to Plain, and the built Worker still exports Counter."), "{problems:?}");
        let deleted = "[exports.Counter]\ntype = \"durable-object\"\nstate = \"deleted\"\n";
        let problems = durable_object_export_problems(&mode(deleted), built);
        assert!(problems.len() == 1 && problems[0].starts_with("the Durable Object class Counter is declared deleted, and the built Worker still exports it."), "{problems:?}");
        // Hermet's two classes for WebSocket routes: the site's code has them where it writes the macro, so that is
        // what a missing one is about. Declared deleted, the build writes neither: an export of that name is the site's own
        let hermets = |state: &str| {
            format!("[exports.HermetWebSocketRoom]\ntype = \"durable-object\"\n{state}\n[exports.HermetWebSocketRegistry]\ntype = \"durable-object\"\n{state}\n")
        };
        let problems =
            durable_object_export_problems(&mode(&hermets("storage = \"sqlite\"")), built);
        assert_eq!(
            problems,
            [
                "the mode says a state for the site's WebSocket routes (Worker::websockets), and the built Worker does not export Hermet's class HermetWebSocketRegistry. Write hermet::websocket_classes!(manifest::app()); in the site's lib.rs, beside the Gate and the Shared Renderer",
                "the mode says a state for the site's WebSocket routes (Worker::websockets), and the built Worker does not export Hermet's class HermetWebSocketRoom. Write hermet::websocket_classes!(manifest::app()); in the site's lib.rs, beside the Gate and the Shared Renderer",
            ]
        );
        let with_classes = format!("{built}export const HermetWebSocketRegistry = new Proxy(exports.HermetWebSocketRegistry, classProxyHooks);\nexport const HermetWebSocketRoom = new Proxy(exports.HermetWebSocketRoom, classProxyHooks);\n");
        assert_eq!(
            durable_object_export_problems(&mode(&hermets("storage = \"sqlite\"")), &with_classes),
            [] as [String; 0]
        );
        assert_eq!(
            durable_object_export_problems(&mode(&hermets("state = \"deleted\"")), built),
            [] as [String; 0]
        );
        // The record alone (Worker::revocation_record): the same line writes it, and the message says which setting
        let record = |state: &str| {
            format!("[exports.HermetWebSocketRegistry]\ntype = \"durable-object\"\n{state}\n")
        };
        assert_eq!(
            durable_object_export_problems(&mode(&record("storage = \"sqlite\"")), built),
            ["the mode has the record of each user's revocations (Worker::revocation_record), and the built Worker does not export Hermet's class HermetWebSocketRegistry. Write hermet::websocket_classes!(manifest::app()); in the site's lib.rs, beside the Gate and the Shared Renderer (the line of a site with WebSocket routes: in this mode it writes the record's class alone)"]
        );
        assert_eq!(
            durable_object_export_problems(&mode(&record("storage = \"sqlite\"")), &with_classes),
            [] as [String; 0]
        );
        assert_eq!(
            durable_object_export_problems(&mode(&record("state = \"deleted\"")), &with_classes),
            ["the mode deletes the record of each user's revocations (RevocationRecord::DeleteData), and the built Worker still exports the class HermetWebSocketRegistry. The site's code has a type of this name, which is Hermet's: take it out"]
        );
        // The rooms deleted and the record kept (WebSockets::DeleteData with RevocationRecord::Enabled): each class is
        // spoken of by the setting it follows
        let kept = "[exports.HermetWebSocketRoom]\ntype = \"durable-object\"\nstate = \"deleted\"\n[exports.HermetWebSocketRegistry]\ntype = \"durable-object\"\nstorage = \"sqlite\"\n";
        assert_eq!(
            (mode(kept).hermet_classes(), mode(kept).revocation_record()),
            ([Some(false), Some(true)], Some(RevocationRecord::Enabled))
        );
        assert_eq!(
            durable_object_export_problems(&mode(kept), &with_classes),
            ["the mode deletes the data of the site's WebSocket routes (WebSockets::DeleteData), and the built Worker still exports the class HermetWebSocketRoom. The site's code has a type of this name, which is Hermet's: take it out"]
        );
        // What the settings show of Worker::revocation_record: the record's class where the rooms' does not share
        // its state
        assert_eq!(
            (
                mode(&record("storage = \"sqlite\"")).hermet_classes(),
                mode(&record("storage = \"sqlite\"")).revocation_record()
            ),
            ([None, Some(true)], Some(RevocationRecord::Enabled))
        );
        assert_eq!(
            (
                mode(&record("state = \"deleted\"")).hermet_classes(),
                mode(&record("state = \"deleted\"")).revocation_record()
            ),
            ([None, Some(false)], Some(RevocationRecord::DeleteData))
        );
        assert_eq!(
            (
                mode(&hermets("storage = \"sqlite\"")).hermet_classes(),
                mode(&hermets("storage = \"sqlite\"")).revocation_record()
            ),
            ([Some(true), Some(true)], None)
        );
        assert_eq!(
            (
                mode(&hermets("state = \"deleted\"")).hermet_classes(),
                mode(&hermets("state = \"deleted\"")).revocation_record()
            ),
            ([Some(false), Some(false)], None)
        );
        assert_eq!(
            (
                resolved(BASE).hermet_classes(),
                resolved(BASE).revocation_record()
            ),
            ([None, None], None)
        );
        let problems =
            durable_object_export_problems(&mode(&hermets("state = \"deleted\"")), &with_classes);
        assert!(problems.len() == 2 && problems[1].starts_with("the mode deletes the data of the site's WebSocket routes (WebSockets::DeleteData), and the built Worker still exports the class HermetWebSocketRoom."), "{problems:?}");
        // Gone from the code as declared: nothing to say. A class in the code that is not declared is not compared,
        // and a mode without a class reads nothing
        let gone = "[exports.Old]\ntype = \"durable-object\"\nstate = \"deleted\"\n";
        assert_eq!(
            durable_object_export_problems(&mode(gone), built),
            [] as [String; 0]
        );
        assert_eq!(
            durable_object_export_problems(&resolved(BASE), built),
            [] as [String; 0]
        );
    }

    /// A Wasm module with custom sections of these names and contents, between two sections of other kinds.
    fn wasm_with(sections: &[(&str, &[u8])]) -> Vec<u8> {
        let mut wasm = b"\0asm\x01\0\0\0".to_vec();
        // A type section with no type, and a section longer than one byte of length says
        wasm.extend([1, 1, 0]);
        for (name, content) in sections {
            wasm.extend([0, (1 + name.len() + content.len()) as u8, name.len() as u8]);
            wasm.extend(name.bytes());
            wasm.extend(*content);
        }
        wasm.extend([0, 0x86, 0x01, 4]);
        wasm.extend(b"name");
        wasm.extend([7; 129]);
        wasm
    }

    #[test]
    fn websocket_routes_of_a_built_worker() {
        let ids = |wasm: &[u8]| websocket_routes_in_wasm(wasm);
        // No route: no section, or one with nothing in it
        assert_eq!(ids(&wasm_with(&[])), Ok(vec![]));
        assert_eq!(
            ids(&wasm_with(&[("hermet_websocket_routes", b"")])),
            Ok(vec![])
        );
        // One entry for each place that registers a route, as they are there: an ID that is there twice is given twice
        assert_eq!(
            ids(&wasm_with(&[
                ("producers", b"\x05rooms"),
                ("hermet_websocket_routes", b"\x05rooms\x04text\x05rooms")
            ])),
            Ok(vec![
                "rooms".to_string(),
                "text".to_string(),
                "rooms".to_string()
            ])
        );
        // The section in two parts
        assert_eq!(
            ids(&wasm_with(&[
                ("hermet_websocket_routes", b"\x01a"),
                ("hermet_websocket_routes", b"\x01b")
            ])),
            Ok(vec!["a".to_string(), "b".to_string()])
        );
        // Not what the macro writes: an entry longer than what is left, an empty one
        assert!(
            ids(&wasm_with(&[("hermet_websocket_routes", b"\x09rooms")]))
                .unwrap_err()
                .contains("not one this version of Hermet writes")
        );
        assert!(ids(&wasm_with(&[("hermet_websocket_routes", b"\x00")])).is_err());
        // Not Wasm, and Wasm that ends inside a section
        assert!(ids(b"export default {}")
            .unwrap_err()
            .contains("cannot be read"));
        let cut = wasm_with(&[("hermet_websocket_routes", b"\x05rooms")]);
        assert!(ids(&cut[..cut.len() - 1]).is_err());
        assert_eq!(
            hermet_syntax::WEBSOCKET_ROUTES_SECTION,
            "hermet_websocket_routes"
        );
    }

    #[test]
    fn a_built_worker_that_receives_email() {
        // An export section: each export is its name, its kind (0: a function, 2: a memory) and an index
        let exports = |list: &[(&str, u8, &[u8])]| {
            let mut section = vec![list.len() as u8];
            for (name, kind, index) in list {
                section.push(name.len() as u8);
                section.extend(name.bytes());
                section.push(*kind);
                section.extend(*index);
            }
            let mut wasm = b"\0asm\x01\0\0\0".to_vec();
            wasm.extend([7, section.len() as u8]);
            wasm.extend(section);
            wasm
        };
        let receives = |wasm: &[u8]| receives_email_in_wasm(wasm);
        assert_eq!(receives(b"\0asm\x01\0\0\0"), Ok(false));
        assert_eq!(
            receives(&exports(&[
                ("memory", 2, &[0]),
                ("fetch", 0, &[0x80, 0x02]),
                ("email", 0, &[3])
            ])),
            Ok(true)
        );
        // Another name that has the word in it, and something of that name that is no function
        assert_eq!(
            receives(&exports(&[
                ("email_x", 0, &[1]),
                ("send_email", 0, &[2]),
                ("email", 2, &[0])
            ])),
            Ok(false)
        );
        assert!(receives(b"export default {}").is_err());
        let cut = exports(&[("fetch", 0, &[0x80])]);
        assert!(receives(&cut).is_err());
    }

    #[test]
    fn public_files_of_a_built_worker() {
        let files = |wasm: &[u8]| {
            public_files_in_wasm(wasm).map(|files| files.into_iter().collect::<Vec<_>>())
        };
        // A Worker with no JS and no CSS file, and one built with a Hermet that writes no section
        assert_eq!(
            files(&wasm_with(&[(hermet_syntax::PUBLIC_FILES_SECTION, b"")])),
            Ok(vec![])
        );
        assert_eq!(
            files(&wasm_with(&[("producers", b"/assets/a.js\n")])),
            Ok(vec![])
        );
        // In two parts, with a file named in both (`generated!()` written at two places)
        let two = wasm_with(&[
            ("hermet_public_files", b"/assets/b.js\n/assets/a.js\n"),
            ("hermet_public_files", b"/assets/b.js\n"),
        ]);
        assert_eq!(
            files(&two),
            Ok(vec!["/assets/a.js".to_string(), "/assets/b.js".to_string()])
        );
        assert!(files(&wasm_with(&[("hermet_public_files", b"\xff\n")]))
            .unwrap_err()
            .contains("not one this version of Hermet reads"));
        assert!(files(b"export default {}")
            .unwrap_err()
            .contains("cannot be read"));
    }

    #[test]
    fn the_check_of_the_manifest_a_built_worker_answers() {
        let check = |wasm: &[u8]| manifest_check_in_wasm(wasm);
        // A Worker built with a Hermet older than the check has no section
        assert_eq!(check(&wasm_with(&[("producers", b"\x05rooms")])), Ok(None));
        assert_eq!(
            check(&wasm_with(&[("hermet_manifest_check", b"\x01")])),
            Ok(Some(1))
        );
        // The same byte twice is one check; two versions, or a section of another size, are not what the runtime writes
        assert_eq!(
            check(&wasm_with(&[
                ("hermet_manifest_check", b"\x01"),
                ("hermet_manifest_check", b"\x01")
            ])),
            Ok(Some(1))
        );
        assert!(check(&wasm_with(&[
            ("hermet_manifest_check", b"\x01"),
            ("hermet_manifest_check", b"\x02")
        ]))
        .is_err());
        assert!(check(&wasm_with(&[("hermet_manifest_check", b"")])).is_err());
        assert!(check(&wasm_with(&[("hermet_manifest_check", b"\x01\x01")])).is_err());
        assert!(check(b"export default {}").is_err());
        assert_eq!(
            hermet_syntax::MANIFEST_CHECK_SECTION,
            "hermet_manifest_check"
        );
    }

    #[test]
    fn websocket_routes_against_the_modes_state() {
        let mode = |state: Option<WebSockets>| Resolved {
            websockets: state,
            ..resolved(BASE)
        };
        let routes = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        let (none, two) = (routes(&[]), routes(&["text", "rooms"]));
        // No route: nothing to say, whatever the mode says
        for state in [
            None,
            Some(WebSockets::Enabled),
            Some(WebSockets::DisabledKeepData),
            Some(WebSockets::DeleteData),
        ] {
            assert_eq!(
                websocket_route_problems(&mode(state), &none),
                [] as [String; 0]
            );
            assert_eq!(websocket_routes_stopped(&mode(state), &none), None);
        }
        // Routes in a mode whose state has them on or stopped: the build goes on, and says a stop
        assert_eq!(
            websocket_route_problems(&mode(Some(WebSockets::Enabled)), &two),
            [] as [String; 0]
        );
        assert_eq!(
            websocket_routes_stopped(&mode(Some(WebSockets::Enabled)), &two),
            None
        );
        assert_eq!(
            websocket_route_problems(&mode(Some(WebSockets::DisabledKeepData)), &two),
            [] as [String; 0]
        );
        assert_eq!(
            websocket_routes_stopped(&mode(Some(WebSockets::DisabledKeepData)), &two).unwrap(),
            "Stopped in mode alice (WebSockets::DisabledKeepData): the WebSocket routes rooms, text. This build refuses their handshakes and the messages handlers send to them; what their rooms stored stays"
        );
        // Routes in a mode that says nothing, and in one that deletes the data: the build stops, naming the mode and the routes
        assert_eq!(
            websocket_route_problems(&mode(None), &two),
            ["the site's code registers WebSocket routes (rooms, text), and mode alice says nothing of WebSocket routes. Write the state on the mode's Worker: .websockets(WebSockets::Enabled) to have the routes on, or .websockets(WebSockets::DisabledKeepData) to have them stopped in this mode"]
        );
        assert_eq!(
            websocket_route_problems(&mode(Some(WebSockets::DeleteData)), &two),
            ["the site's code registers WebSocket routes (rooms, text), and mode alice deletes what their rooms stored (WebSockets::DeleteData). Take the routes out of the manifest, or change to a state that keeps the data (WebSockets::DisabledKeepData, or WebSockets::Enabled)"]
        );
        // An ID at two places, whatever constant each names: refused in every state, with the state's own problem after it
        let twice = routes(&["rooms", "text", "rooms", "text", "text"]);
        let problems = websocket_route_problems(&mode(Some(WebSockets::Enabled)), &twice);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(
            problems[0].starts_with(
                "the WebSocket route ID \"rooms\" is registered at 2 places in the site's code"
            ) && problems[1]
                .starts_with("the WebSocket route ID \"text\" is registered at 3 places"),
            "{problems:?}"
        );
        let problems = websocket_route_problems(&mode(None), &twice);
        assert!(
            problems.len() == 3
                && problems[2]
                    .starts_with("the site's code registers WebSocket routes (rooms, text), and"),
            "{problems:?}"
        );
    }

    /// A Rate Limiting binding goes into the upload as `type: "ratelimit"`, with its namespace, limit and period
    #[test]
    fn rate_limiting_bindings_in_the_upload() {
        let w = with("[[ratelimits]]\nname = \"BRAKE\"\nnamespace_id = \"1001\"\nsimple = { limit = 30, period = 60 }");
        assert_eq!(codes(&w), [] as [&str; 0]);
        let meta = resolved(&w).upload_metadata("index.js", None);
        assert!(meta.contains(r#"{"name":"BRAKE","type":"ratelimit","namespace_id":"1001","simple":{"limit":30,"period":60}}"#), "{meta}");
        let code = crate::bindings_code(&resolved(&w));
        assert!(
            code.contains(
                "pub const r#BRAKE: ::hermet::RateLimit = ::hermet::RateLimit::binding(\"BRAKE\");"
            ),
            "{code}"
        );
    }

    /// The Workers AI binding goes into the upload as `type: "ai"`, and the site's code gets a typed constant for it
    #[test]
    fn the_workers_ai_binding_in_the_upload() {
        let w = with("[ai]\nbinding = \"AI\"");
        assert_eq!(codes(&w), [] as [&str; 0]);
        let meta = resolved(&w).upload_metadata("index.js", None);
        assert!(meta.contains(r#"{"name":"AI","type":"ai"}"#), "{meta}");
        let code = crate::bindings_code(&resolved(&w));
        assert!(
            code.contains("pub const r#AI: ::hermet::Ai = ::hermet::Ai::binding(\"AI\");"),
            "{code}"
        );
        // A site without it sends none
        assert!(!resolved(&with(""))
            .upload_metadata("index.js", None)
            .contains("\"ai\""));
    }

    /// The Images binding goes into the upload as `type: "images"`, and the site's code gets a typed constant for it, and one for the
    /// binding of the public files
    #[test]
    fn the_images_binding_in_the_upload() {
        let w = with("[images]\nbinding = \"IMAGES\"\n[assets]\ndirectory = \".hermet/public\"\nbinding = \"ASSETS\"");
        assert_eq!(codes(&w), [] as [&str; 0]);
        let meta = resolved(&w).upload_metadata("index.js", None);
        assert!(
            meta.contains(r#"{"name":"IMAGES","type":"images"}"#),
            "{meta}"
        );
        let code = crate::bindings_code(&resolved(&w));
        for constant in [
            "pub const r#IMAGES: ::hermet::Images = ::hermet::Images::binding(\"IMAGES\");",
            "pub const r#ASSETS: ::hermet::Assets = ::hermet::Assets::binding(\"ASSETS\");",
        ] {
            assert!(code.contains(constant), "{code}");
        }
        assert!(!resolved(&with(""))
            .upload_metadata("index.js", None)
            .contains("\"images\""));
    }

    /// An email binding goes into the upload as `type: "send_email"`, with the restrictions that are set
    #[test]
    fn email_bindings_in_the_upload() {
        let w = with("[[send_email]]\nname = \"MAIL\"\n[[send_email]]\nname = \"OWNER\"\ndestination_address = \"owner@example.com\"\nallowed_sender_addresses = [\"site@example.com\"]");
        assert_eq!(codes(&w), [] as [&str; 0]);
        let meta = resolved(&w).upload_metadata("index.js", None);
        assert!(
            meta.contains(r#"{"name":"MAIL","type":"send_email"}"#),
            "{meta}"
        );
        // The site's code gets a typed constant for each, as for storage
        let code = crate::bindings_code(&resolved(&w));
        assert!(
            code.contains(
                "pub const r#MAIL: ::hermet::Email = ::hermet::Email::binding(\"MAIL\");"
            ) && code.contains("pub const r#OWNER: ::hermet::Email"),
            "{code}"
        );
        assert!(meta.contains(r#"{"name":"OWNER","type":"send_email","destination_address":"owner@example.com","allowed_sender_addresses":["site@example.com"]}"#), "{meta}");
    }

    #[test]
    fn upload_bodies_match_wrangler_shapes() {
        let w = with("preview_urls = false\n[vars]\nGREETING = \"héllo\"\nLIMITS = { max = 3 }\n[[r2_buckets]]\nbinding = \"AUDIO\"\nbucket_name = \"audio-alice\"\njurisdiction = \"eu\"").replace("crons = []", "crons = [\"*/5 * * * *\"]");
        let me = resolved(&w);
        assert_eq!(
            me.upload_metadata("index.js", None),
            concat!(
                r#"{"main_module":"index.js","compatibility_date":"2026-11-13","#,
                r#""cache_options":{"cross_version_cache":true,"enabled":true},"#,
                r#""exports":{"SharedRenderer":{"cache":{"enabled":true},"type":"worker"},"default":{"cache":{"enabled":false},"type":"worker"}},"#,
                r#""bindings":[{"name":"GREETING","type":"plain_text","text":"héllo"},{"name":"LIMITS","type":"json","json":{"max":3}},"#,
                r#"{"name":"SESSIONS","type":"kv_namespace","namespace_id":"kv-alice"},{"name":"CATALOG","type":"d1","id":"bbbb"},"#,
                r#"{"name":"AUDIO","type":"r2_bucket","bucket_name":"audio-alice","jurisdiction":"eu"},{"name":"HERMET_WORKER_VERSION","type":"version_metadata"}],"#,
                r#""keep_bindings":["secret_text","secret_key"]}"#
            )
        );
        // The variables' sizes as sent (bytes of UTF-8: the text, or the JSON text), for the explanation of a refusal
        assert_eq!(
            me.var_sizes(),
            [
                ("GREETING".to_string(), "héllo".len()),
                ("LIMITS".to_string(), r#"{"max":3}"#.len())
            ]
        );
        // A secret the upload itself sets: one more binding, before the others, and the Worker's other secrets are
        // still kept. Without one, the metadata is the same text as above
        let with_key =
            me.upload_metadata_with_secrets("index.js", None, &[("HERMET_SESSION_KEY_1", "k\"1")]);
        assert!(with_key.contains(r#""bindings":[{"name":"HERMET_SESSION_KEY_1","type":"secret_text","text":"k\"1"},{"name":"GREETING","#), "{with_key}");
        assert!(
            with_key.ends_with(r#""keep_bindings":["secret_text","secret_key"]}"#),
            "{with_key}"
        );
        assert_eq!(
            me.upload_metadata_with("index.js", None, &[], &[]),
            me.upload_metadata("index.js", None)
        );
        // A setting of the Worker that is kept is a field of its own
        let kept = me.upload_metadata_with(
            "index.js",
            None,
            &[],
            &[("limits", r#"{"cpu_ms":50}"#.to_string())],
        );
        assert!(
            kept.contains(r#","limits":{"cpu_ms":50},"bindings":["#),
            "{kept}"
        );
        assert_eq!(me.schedules_json().unwrap(), r#"[{"cron":"*/5 * * * *"}]"#);
        assert_eq!(
            me.addresses(None).json(),
            r#"{"enabled":true,"previews_enabled":false}"#
        );
        assert_eq!(me.main(), Some("build/index.js"));
    }

    /// The CPU limit goes into the metadata of an upload and of a Preview's deployment. Limits that are kept have it
    /// already, so the field is there once.
    #[test]
    fn the_cpu_limit_is_applied() {
        let w = with("[limits]\ncpu_ms = 100");
        assert_eq!(codes(&w), [] as [&str; 0]);
        let mut me = resolved(&w);
        assert_eq!(me.cpu_limit(), Some(CpuLimit::Ms(100)));
        let limits = r#""limits":{"cpu_ms":100}"#;
        let preview = |me: &Resolved| me.preview_metadata("index.js", None, &[], &[], &[]);
        assert!(me.upload_metadata("index.js", None).contains(limits));
        assert!(preview(&me).contains(limits));
        let all = r#"{"cpu_ms":100,"subrequests":40}"#;
        let kept = me.upload_metadata_with("index.js", None, &[], &[("limits", all.into())]);
        assert!(
            kept.contains(all) && kept.matches("limits").count() == 1,
            "{kept}"
        );
        // Cloudflare's default, and nothing written: no limit is sent
        me.table.remove("limits");
        for (default, says) in [(true, Some(CpuLimit::Default)), (false, None)] {
            me.cpu_ms_default = default;
            assert_eq!(me.cpu_limit(), says);
            assert!(!me.upload_metadata("index.js", None).contains("limits"));
            assert!(!preview(&me).contains("limits"));
        }
        // How the configuration runner hands it over
        for (key, says) in [
            ("", None),
            (r#","cpu_ms_default":true"#, Some(CpuLimit::Default)),
        ] {
            let text = format!(r#"{{"mode":"default","wrangler":{{"name":"w"}}{key}}}"#);
            let me = Resolved::from_config_json(&text, false).unwrap();
            assert_eq!(me.cpu_limit(), says);
        }
        assert_eq!(codes(&with("limits = 100")), ["deploy.not_table"]);
        assert_eq!(
            codes(&with("[limits]\ncpu_ms = \"100\"")),
            ["deploy.not_integer"]
        );
        assert_eq!(
            codes(&with("[limits]\nsubrequests = 40")),
            ["deploy.unsupported_key"]
        );
    }

    /// observability goes into the metadata as a table, as in Wrangler 4.172.1
    #[test]
    fn observability_is_applied() {
        let w = with("[observability]\nenabled = true\nhead_sampling_rate = 0.5\n[observability.logs]\ninvocation_logs = false");
        assert_eq!(codes(&w), [] as [&str; 0]);
        let meta = resolved(&w).upload_metadata("index.js", None);
        assert!(meta.contains(r#""observability":{"enabled":true,"head_sampling_rate":0.5,"logs":{"invocation_logs":false}}"#), "{meta}");
        // Not sent if not set (same as Wrangler)
        assert!(!resolved(BASE)
            .upload_metadata("index.js", None)
            .contains("observability"));
        assert_eq!(codes(&with("observability = true")), ["deploy.not_table"]);
    }

    #[test]
    fn placeholders_are_refused() {
        let found = diagnose(&resolved(
            &BASE
                .replace("shop-dev-alice", "shop-dev-<your-name>")
                .replace("kv-alice", "<ID of the dev KV>"),
        ));
        assert_eq!(
            found
                .iter()
                .map(|d| (d.code, d.key.as_deref().unwrap()))
                .collect::<Vec<_>>(),
            [
                ("deploy.placeholder", "name"),
                ("deploy.placeholder", "kv_namespaces[SESSIONS].id")
            ]
        );
        assert!(found[0].fix.as_deref().unwrap().contains("dev-env.sh"));
    }

    #[test]
    fn main_is_required() {
        assert_eq!(
            codes(&BASE.replace("main = \"build/index.js\"\n", "")),
            ["deploy.main_missing"]
        );
        assert_eq!(
            codes(&BASE.replace("main = \"build/index.js\"", "main = \"\"")),
            ["deploy.main_missing"]
        );
    }

    #[test]
    fn unsupported_keys_stop() {
        for (extra, code) in [
            ("logpush = true", "deploy.unsupported_key"),
            (
                "[assets]\ndirectory = \".hermet/public\"\nrun_worker = \"/x\"",
                "deploy.unsupported_key",
            ),
            (
                "[assets]\ndirectory = \".hermet/public\"\nbinding = 1",
                "deploy.not_string",
            ),
            ("[placement]\nmode = \"smart\"", "deploy.unsupported_key"),
            (
                "[secrets]\nrequired = [\"A\"]",
                "deploy.secrets_required_unsupported",
            ),
        ] {
            assert_eq!(codes(&with(extra)), [code], "{extra}");
        }
        let found = diagnose(&resolved(&with("logpush = true")));
        assert!(
            found[0].message.contains("differs from cloudflare.rs"),
            "{}",
            found[0].message
        );
    }

    /// [assets] passes if it only has handled keys
    #[test]
    fn assets_are_supported() {
        let w = with("[assets]\ndirectory = \".hermet/public\"\nbinding = \"ASSETS\"\nhtml_handling = \"none\"");
        assert_eq!(codes(&w), [] as [&str; 0]);
        let me = resolved(&w);
        assert!(me.has_assets());
        // Metadata: the assets binding, plus assets.jwt and assets.config ([assets] settings and the contents of _headers). Same shape as Wrangler 4.172.1
        let up = AssetsUpload {
            jwt: "J".into(),
            headers: Some("/a\n  X: y\n".into()),
            redirects: None,
        };
        let meta = me.upload_metadata("index.js", Some(&up));
        assert!(
            meta.contains(r#"{"name":"ASSETS","type":"assets"}"#),
            "{meta}"
        );
        assert!(meta.ends_with(r#""keep_bindings":["secret_text","secret_key"],"assets":{"jwt":"J","config":{"html_handling":"none","_headers":"/a\n  X: y\n"}}}"#), "{meta}");
        // When not uploading, neither the assets binding nor its settings are included
        assert!(!me.upload_metadata("index.js", None).contains("assets"));
    }

    #[test]
    fn build_command_is_worker_build_only() {
        let w = BASE.replace("worker-build --release", "hermet-prerender");
        assert_eq!(
            build_command(&w.parse::<toml::Table>().unwrap()),
            Ok(Build::Prerender)
        );
        assert_eq!(codes(&w), [] as [&str; 0]);
        for (command, ok) in [
            ("worker-build --release", true),
            ("worker-build --release --features local-checks", true),
            ("hermet-prerender --x", false),
            ("node tools/build.cjs", false),
            ("worker-build --release && echo x", false),
            ("worker-build $FLAGS", false),
        ] {
            assert_eq!(
                codes(&BASE.replace("worker-build --release", command)).is_empty(),
                ok,
                "{command}"
            );
        }
    }

    /// Each way to write the two settings, with and without a domain or a route, for a new Worker and for one in each
    /// state it can be in (#755)
    #[test]
    fn a_setting_left_out_never_opens_an_address_of_an_existing_worker() {
        const ROUTE: &str = "routes = [\"example.com/*\"]\n";
        const DOMAIN: &str = "routes = [{ pattern = \"example.com\", custom_domain = true }]\n";
        const STATES: [(bool, bool); 4] =
            [(false, false), (false, true), (true, false), (true, true)];
        let of = |extra: &str, now: Option<(bool, bool)>| {
            let after = resolved(&with(extra)).addresses(now.map(|(workers_dev, preview_urls)| {
                Addresses {
                    workers_dev,
                    preview_urls,
                }
            }));
            (after.workers_dev, after.preview_urls)
        };
        // A new Worker
        for (extra, after) in [
            ("", (true, true)),
            ("routes = []", (true, true)),
            ("workers_dev = true", (true, true)),
            ("workers_dev = false", (false, false)),
            ("preview_urls = false", (true, false)),
        ] {
            assert_eq!(of(extra, None), after, "{extra}");
        }
        for place in [ROUTE, DOMAIN] {
            assert_eq!(of(place, None), (false, false));
            assert_eq!(
                of(&format!("workers_dev = true\n{place}"), None),
                (true, false)
            );
        }
        for now in STATES {
            let (workers_dev, preview_urls) = now;
            // Both left out: as they are, and off with a domain or a route
            assert_eq!(of("", Some(now)), now);
            for place in [ROUTE, DOMAIN] {
                assert_eq!(of(place, Some(now)), (false, false), "{now:?}");
            }
            for place in ["", ROUTE, DOMAIN] {
                let of = |written: &str| of(&format!("{written}{place}"), Some(now));
                assert_eq!(of("workers_dev = false\n"), (false, false), "{now:?}");
                assert_eq!(of("workers_dev = true\n"), (true, preview_urls), "{now:?}");
                let kept = place.is_empty() && workers_dev;
                for preview in [false, true] {
                    assert_eq!(
                        of(&format!("preview_urls = {preview}\n")),
                        (kept, preview),
                        "{now:?}"
                    );
                    for on in [false, true] {
                        assert_eq!(
                            of(&format!("workers_dev = {on}\npreview_urls = {preview}\n")),
                            (on, preview),
                            "{now:?}"
                        );
                    }
                }
            }
        }
        // Whether the state is needed at all
        for (extra, needed) in [
            ("", (true, true)),
            (ROUTE, (false, false)),
            ("workers_dev = false", (false, false)),
            ("workers_dev = true", (false, true)),
            ("preview_urls = true", (true, false)),
            ("workers_dev = true\npreview_urls = true", (false, false)),
        ] {
            let r = resolved(&with(extra));
            assert_eq!(
                (r.keeps_workers_dev(), r.keeps_preview_urls()),
                needed,
                "{extra}"
            );
        }
    }

    /// A site configured in cloudflare.rs and only there passes; a missing cloudflare.rs, and each Wrangler configuration file
    /// next to it, is one diagnostic naming the file. The file the build writes for wrangler dev is not at the root and passes
    #[test]
    fn the_configuration_is_cloudflare_rs_only() {
        let dir = std::env::temp_dir().join(format!("hermet-config-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".hermet/wrangler")).unwrap();
        let found = |d: &Path| {
            diagnose_config_files(d)
                .into_iter()
                .map(|x| (x.code, x.file))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            found(&dir),
            [("config.missing", "cloudflare.rs".to_string())]
        );
        std::fs::write(dir.join("cloudflare.rs"), "").unwrap();
        std::fs::write(dir.join(".hermet/wrangler/default.json"), "{}").unwrap();
        assert_eq!(found(&dir), []);
        for f in WRANGLER_FILES {
            std::fs::write(dir.join(f), "").unwrap();
            assert_eq!(
                found(&dir),
                [("config.wrangler_file", f.to_string())],
                "{f}"
            );
            std::fs::remove_file(dir.join(f)).unwrap();
        }
        for f in WRANGLER_FILES {
            std::fs::write(dir.join(f), "").unwrap();
        }
        assert_eq!(found(&dir).len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
