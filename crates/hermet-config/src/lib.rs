//! Prototype (2026-11-24): a site's Cloudflare configuration written in Rust.
//!
//! The site writes one file, `cloudflare.rs`, with binding name constants and `pub fn site() -> Site`, which registers one
//! function per mode: `Site::new(default).mode("dev", dev)`. Each is `fn(&Ctx) -> Result<Config, ConfigError>`.
//! It is ordinary Rust: shared parts are variables and functions.
//!
//! The settings follow Cloudflare's own programmatic configuration (`cloudflare.config.ts`) as far as Rust allows: a
//! [`Worker`] holds its name and compatibility date, what its code reaches ([`Worker::env`] with [`bindings`]), what
//! starts it ([`Worker::triggers`] with [`triggers`]), the Durable Object classes it exports ([`Worker::exports`] with
//! [`exports`]) and where it is published ([`Worker::domains`]); the account is beside it, on [`Config`]. Hermet's own
//! are the modes, the typed binding names ([`D1`], [`Kv`], [`R2`]) and the build.
//!
//! Hermet evaluates it natively (never in the Worker's Wasm) and writes the result as one environment's configuration in
//! Wrangler's shape ([`Resolved::wrangler_json`]). `hermet-build` and the CLI take that as "one resolved environment":
//! their checks and the upload metadata are built from it, and it is what `wrangler dev` is given as `wrangler.json`.
//!
//! What the site does not write: the Gate and Shared Renderer cache settings, `main`, and the public directory. Hermet adds them,
//! so they cannot be wrong.
//!
//! No external dependencies (JSON is written by hand), so building the runner stays fast.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// The oldest `compatibility_date` Hermet runs on (`ctx.exports` is on by default from this date).
pub const MIN_COMPATIBILITY_DATE: &str = "2025-11-17";

/// What `config()` is evaluated with: the mode, and the environment variables read at evaluation time.
pub struct Ctx {
    mode: String,
    env: Env,
    /// Every name `require_env` was asked for, whatever the outcome (see [`Ctx::env_read`]).
    read: RefCell<BTreeSet<String>>,
}

enum Env {
    /// The process environment. A variable is looked up only when `require_env` asks for it, so a variable the
    /// configuration never reads cannot affect the evaluation (an unrelated value that is not UTF-8, for example).
    Process,
    /// Fixed values (tests).
    Fixed(BTreeMap<String, String>),
}

impl Ctx {
    /// A context that reads the process environment.
    pub fn from_process(mode: &str) -> Self {
        Ctx {
            mode: mode.to_string(),
            env: Env::Process,
            read: RefCell::default(),
        }
    }

    /// A context with the given variables (tests).
    pub fn with_env<const N: usize>(mode: &str, env: [(&str, &str); N]) -> Self {
        let fixed = env
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Ctx {
            mode: mode.to_string(),
            env: Env::Fixed(fixed),
            read: RefCell::default(),
        }
    }

    /// The mode being evaluated: `default`, or a name registered with [`Site::mode`].
    pub fn mode(&self) -> &str {
        &self.mode
    }

    /// An environment variable the mode cannot be evaluated without (a per-developer Worker name or storage ID).
    /// Missing or empty stops this mode with the variable's name. Never use it for secret values.
    pub fn require_env(&self, name: &str) -> Result<String, ConfigError> {
        // Recorded before the lookup: a missing variable is exactly the one whose later appearance must be noticed
        self.read.borrow_mut().insert(name.to_string());
        let value = match &self.env {
            Env::Process => match std::env::var(name) {
                Ok(v) => Some(v),
                Err(std::env::VarError::NotPresent) => None,
                Err(std::env::VarError::NotUnicode(_)) => {
                    return Err(ConfigError::Invalid(format!(
                        "the environment variable {name} is not valid UTF-8"
                    )))
                }
            },
            Env::Fixed(values) => values.get(name).cloned(),
        };
        match value {
            Some(v) if !v.is_empty() => Ok(v),
            _ => Err(ConfigError::EnvMissing(name.to_string())),
        }
    }

    /// The names `require_env` has been asked for so far, sorted, each once. Includes names whose lookup failed.
    /// Only reads made through this context are known: a `std::env::var` call in the site's own code is not.
    pub fn env_read(&self) -> Vec<String> {
        self.read.borrow().iter().cloned().collect()
    }
}

/// Why a mode could not be evaluated. The code is stable (`config.*`); the text is for people.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    /// The mode is neither `default` nor registered. Found before any of the site's functions is called.
    ModeUnknown { mode: String, known: Vec<String> },
    /// The registration itself is wrong (a name registered twice, `default` or an empty name passed to `Site::mode`).
    /// Found before any of the site's functions is called.
    ModesInvalid(String),
    /// `ctx.require_env` found no value.
    EnvMissing(String),
    /// The configuration is wrong in a way that has no code of its own (no Worker, a binding name used twice, an empty
    /// value, ...). Also what a site's own validation in a mode's function returns: `Err(ConfigError::Invalid("...".into()))`.
    Invalid(String),
    /// The mistakes below have a code of their own because each calls for something different from whoever reads the code
    /// (a program reading `--format json` need not parse the text). Where a check of the same meaning exists for
    /// wrangler.toml, the code has that check's name.
    ///
    /// `compatibility_date` is not set.
    CompatibilityDateMissing(String),
    /// `compatibility_date` is not a calendar date in the form YYYY-MM-DD: the value is to be corrected.
    CompatibilityDateInvalid(String),
    /// `compatibility_date` is a date, and before the first one Hermet works with: a later date is needed.
    CompatibilityDateOld(String),
    /// A value is still the sample's placeholder (`<your-name>`): the real name or ID is to be filled in.
    Placeholder(String),
    /// The Worker name cannot be used (it goes into the API path and the workers.dev host name).
    WorkerNameInvalid(String),
    /// The account ID is not a string of alphanumeric characters.
    AccountIdInvalid(String),
    /// Modes disagree on binding names or kinds (the generated constants are shared by every mode).
    BindingsDiffer(String),
    /// What [`Site::preview`] gives does not fit production: a binding is missing or not production's, or one connects to
    /// what production uses.
    PreviewInvalid(String),
}

impl ConfigError {
    pub fn code(&self) -> &'static str {
        match self {
            ConfigError::ModeUnknown { .. } => "config.mode_unknown",
            ConfigError::ModesInvalid(_) => "config.modes_invalid",
            ConfigError::EnvMissing(_) => "config.env_missing",
            ConfigError::Invalid(_) => "config.invalid",
            ConfigError::CompatibilityDateMissing(_) => "config.compatibility_date_missing",
            ConfigError::CompatibilityDateInvalid(_) => "config.compatibility_date_invalid",
            ConfigError::CompatibilityDateOld(_) => "config.compatibility_date_old",
            // The same test as the deploy checks of a wrangler.toml site make, under the same codes
            ConfigError::Placeholder(_) => "deploy.placeholder",
            ConfigError::WorkerNameInvalid(_) => "deploy.name_invalid",
            ConfigError::AccountIdInvalid(_) => "deploy.account_id_invalid",
            ConfigError::BindingsDiffer(_) => "config.bindings_differ",
            ConfigError::PreviewInvalid(_) => "config.preview_invalid",
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::ModeUnknown { mode, known } => write!(
                f,
                "there is no mode \"{mode}\" (modes: {})",
                known.join(", ")
            ),
            ConfigError::EnvMissing(name) => {
                write!(f, "the environment variable {name} is not set")
            }
            ConfigError::ModesInvalid(why)
            | ConfigError::Invalid(why)
            | ConfigError::BindingsDiffer(why)
            | ConfigError::PreviewInvalid(why)
            | ConfigError::CompatibilityDateMissing(why)
            | ConfigError::CompatibilityDateInvalid(why)
            | ConfigError::CompatibilityDateOld(why)
            | ConfigError::Placeholder(why)
            | ConfigError::WorkerNameInvalid(why)
            | ConfigError::AccountIdInvalid(why) => f.write_str(why),
        }
    }
}

/// A D1 binding name. The same constant goes to `Worker::env` here and, once generated, to the App manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct D1(&'static str);
/// A KV binding name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kv(&'static str);
/// An R2 binding name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct R2(&'static str);
/// The name of a binding that sends email (Cloudflare Email Service).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Email(&'static str);
/// The name of a Rate Limiting binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimit(&'static str);
/// The name of the binding that calls a model (Cloudflare Workers AI).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ai(&'static str);
/// The name of the binding that resizes images (Cloudflare Images).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Images(&'static str);

/// The name of a Queues binding: a queue the Worker sends to (Cloudflare Queues).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Queue(&'static str);
/// The site's name for a queue the Worker receives from. Each mode says which queue that is
/// (`triggers::queue(NOTIFY).name("my-site-jobs")`), and the site's manifest names the consumer by this constant, so the
/// manifest is the same in every mode. It is not a binding: a Worker needs none to receive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Consumer(&'static str);

/// The name of a Durable Object binding: the objects of one class the Worker exports (Cloudflare Durable Objects).
/// The class is declared with [`Worker::exports`], and the binding names it (`bindings::durable_object().export_name("Counter")`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DurableObject(&'static str);

impl DurableObject {
    pub const fn binding(name: &'static str) -> Self {
        DurableObject(name)
    }
    pub const fn name(self) -> &'static str {
        self.0
    }
}

impl Queue {
    pub const fn binding(name: &'static str) -> Self {
        Queue(name)
    }
    pub const fn name(self) -> &'static str {
        self.0
    }
}
impl Consumer {
    pub const fn named(name: &'static str) -> Self {
        Consumer(name)
    }
    pub const fn name(self) -> &'static str {
        self.0
    }
}

impl D1 {
    pub const fn binding(name: &'static str) -> Self {
        D1(name)
    }
    pub const fn name(self) -> &'static str {
        self.0
    }
}
impl Kv {
    pub const fn binding(name: &'static str) -> Self {
        Kv(name)
    }
    pub const fn name(self) -> &'static str {
        self.0
    }
}
impl R2 {
    pub const fn binding(name: &'static str) -> Self {
        R2(name)
    }
    pub const fn name(self) -> &'static str {
        self.0
    }
}

impl Email {
    pub const fn binding(name: &'static str) -> Self {
        Email(name)
    }
    pub const fn name(self) -> &'static str {
        self.0
    }
}

impl Images {
    pub const fn binding(name: &'static str) -> Self {
        Images(name)
    }
    pub const fn name(self) -> &'static str {
        self.0
    }
}

impl Ai {
    pub const fn binding(name: &'static str) -> Self {
        Ai(name)
    }
    pub const fn name(self) -> &'static str {
        self.0
    }
}

impl RateLimit {
    pub const fn binding(name: &'static str) -> Self {
        RateLimit(name)
    }
    pub const fn name(self) -> &'static str {
        self.0
    }
}

/// Which D1 database a binding connects to (the resolved form of [`bindings::D1Binding`]).
#[derive(Debug, Clone, PartialEq, Eq)]
struct D1Db {
    id: String,
    name: Option<String>,
}

/// Which KV namespace a binding connects to.
#[derive(Debug, Clone, PartialEq, Eq)]
struct KvNs {
    id: String,
}

/// Which R2 bucket a binding connects to.
#[derive(Debug, Clone, PartialEq, Eq)]
struct R2Bucket {
    name: String,
    jurisdiction: Option<String>,
}

/// What a binding that sends email is restricted to (the resolved form of [`bindings::SendEmailBinding`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct EmailSender {
    destination_address: Option<String>,
    allowed_destination_addresses: Vec<String>,
    allowed_sender_addresses: Vec<String>,
}

/// The queue a Queues binding sends to (the resolved form of [`bindings::QueueBinding`]).
#[derive(Debug, Clone, PartialEq, Eq)]
struct QueueProducer {
    queue: String,
}

/// The class a Durable Object binding reaches (the resolved form of [`bindings::DurableObjectBinding`]).
#[derive(Debug, Clone, PartialEq, Eq)]
struct ObjectClass {
    export_name: String,
}

/// What a Rate Limiting binding counts with (the resolved form of [`bindings::RateLimitBinding`]).
#[derive(Debug, Clone, PartialEq, Eq)]
struct RateLimiter {
    namespace: String,
    limit: u32,
    period: u32,
}

/// What a Worker's `env` holds: the values given to [`Worker::env`]. The names and the options are those of `bindings`
/// in Cloudflare's `cloudflare.config.ts` (`bindings.d1({ id, name })` is `bindings::d1().id(…).name(…)` here).
pub mod bindings {
    use super::Json;

    /// A D1 database. `id` is required: `hermet deploy` identifies the database by it.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct D1Binding {
        pub(crate) id: Option<String>,
        pub(crate) name: Option<String>,
    }
    /// A KV namespace. `id` is required.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct KvBinding {
        pub(crate) id: Option<String>,
    }
    /// An R2 bucket. `name` is required.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct R2Binding {
        pub(crate) name: Option<String>,
        pub(crate) jurisdiction: Option<String>,
    }
    /// A binding that sends email (Cloudflare Email Service; `[[send_email]]` in Wrangler). Nothing is required. The three
    /// settings restrict what the Worker may send through it, and Cloudflare refuses a message outside them.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct SendEmailBinding {
        pub(crate) destination_address: Option<String>,
        pub(crate) allowed_destination_addresses: Vec<String>,
        pub(crate) allowed_sender_addresses: Vec<String>,
    }
    /// A Rate Limiting binding (`[[ratelimits]]` in Wrangler): a count per key that slows a flood down. `namespace` and
    /// `simple` are required. Cloudflare counts approximately and per location, so more calls than the limit can pass.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct RateLimitBinding {
        pub(crate) namespace: Option<String>,
        pub(crate) simple: Option<(u32, u32)>,
    }
    /// A Queues binding (`[[queues.producers]]` in Wrangler): the Worker sends messages to the queue through it. `name`,
    /// the queue's name at Cloudflare, is required. The queue is made by the site's owner; a deploy does not create it.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct QueueBinding {
        pub(crate) name: Option<String>,
    }
    /// A Durable Object binding: the objects of one class this Worker exports. `export_name`, the class's name, is
    /// required, and the class is declared in [`crate::Worker::exports`] with its storage.
    /// Cloudflare uses `bindings.durableObject({ worker, exportName })` for another Worker's class and
    /// recommends `ctx.exports` for local classes. Hermet binds only local classes, so there is no `worker` setting.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct DurableObjectBinding {
        pub(crate) export_name: Option<String>,
    }
    /// The binding that calls a model (Cloudflare Workers AI; `[ai]` in Wrangler). It has no settings, and a Worker has
    /// one. Cloudflare bills what a call uses.
    /// `dev: { remote: true }` of Cloudflare's `bindings.ai()` is not here: `hermet dev` calls no model, and answers from
    /// the site's `dev/ai.json`.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct AiBinding;
    /// The binding that resizes images (Cloudflare Images; `[images]` in Wrangler), for the site's image routes
    /// (`ImageRoute`). It has no settings, and a Worker has one. Without the paid plan of Cloudflare Images a month's
    /// quota is free, and an image past it is not made. `hermet dev` resizes nothing: it answers with the original.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ImagesBinding;
    /// A string the Worker reads as `env.NAME`.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct TextBinding(pub(crate) String);
    /// A JSON value the Worker reads as `env.NAME`.
    #[derive(Debug, Clone, PartialEq)]
    pub struct JsonBinding(pub(crate) Json);
    /// The public files (Static Assets), read by the Worker through this name.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct AssetsBinding;

    pub fn d1() -> D1Binding {
        D1Binding::default()
    }
    pub fn kv() -> KvBinding {
        KvBinding::default()
    }
    pub fn r2() -> R2Binding {
        R2Binding::default()
    }
    pub fn send_email() -> SendEmailBinding {
        SendEmailBinding::default()
    }
    pub fn rate_limit() -> RateLimitBinding {
        RateLimitBinding::default()
    }
    pub fn queue() -> QueueBinding {
        QueueBinding::default()
    }
    pub fn durable_object() -> DurableObjectBinding {
        DurableObjectBinding::default()
    }
    pub fn ai() -> AiBinding {
        AiBinding
    }
    pub fn images() -> ImagesBinding {
        ImagesBinding
    }
    pub fn text(value: impl Into<String>) -> TextBinding {
        TextBinding(value.into())
    }
    pub fn json(value: Json) -> JsonBinding {
        JsonBinding(value)
    }
    pub fn assets() -> AssetsBinding {
        AssetsBinding
    }

    impl D1Binding {
        pub fn id(mut self, id: impl Into<String>) -> Self {
            self.id = Some(id.into());
            self
        }
        /// The database's name (used by Wrangler's local tools; the upload sends only the ID).
        pub fn name(mut self, name: impl Into<String>) -> Self {
            self.name = Some(name.into());
            self
        }
    }
    impl KvBinding {
        pub fn id(mut self, id: impl Into<String>) -> Self {
            self.id = Some(id.into());
            self
        }
    }
    impl R2Binding {
        pub fn name(mut self, name: impl Into<String>) -> Self {
            self.name = Some(name.into());
            self
        }
        pub fn jurisdiction(mut self, jurisdiction: impl Into<String>) -> Self {
            self.jurisdiction = Some(jurisdiction.into());
            self
        }
    }
    impl SendEmailBinding {
        /// The one address the binding may send to: a message addressed elsewhere is refused. A message built with
        /// `SendEmailBuilder` still names its recipient (`to`, `cc` or `bcc`); only the older raw `EmailMessage` with an
        /// empty recipient is sent to this address by Cloudflare.
        pub fn destination_address(mut self, address: impl Into<String>) -> Self {
            self.destination_address = Some(address.into());
            self
        }
        /// The addresses a message may go to. A nonempty list cannot be combined with `destination_address`.
        /// Hermet omits an empty list, so it adds no recipient restriction.
        pub fn allowed_destination_addresses<S: Into<String>>(
            mut self,
            addresses: impl IntoIterator<Item = S>,
        ) -> Self {
            self.allowed_destination_addresses = addresses.into_iter().map(Into::into).collect();
            self
        }
        /// The addresses a message may be sent from. Hermet omits an empty list, so it adds no sender restriction.
        pub fn allowed_sender_addresses<S: Into<String>>(
            mut self,
            addresses: impl IntoIterator<Item = S>,
        ) -> Self {
            self.allowed_sender_addresses = addresses.into_iter().map(Into::into).collect();
            self
        }
    }
    impl QueueBinding {
        /// The queue's name at Cloudflare (`my-site-jobs`).
        pub fn name(mut self, name: impl Into<String>) -> Self {
            self.name = Some(name.into());
            self
        }
    }
    impl DurableObjectBinding {
        /// The class's name, as the Worker exports it: the name of the Rust type with `#[durable_object]` (`Counter`).
        pub fn export_name(mut self, class: impl Into<String>) -> Self {
            self.export_name = Some(class.into());
            self
        }
    }
    impl RateLimitBinding {
        /// The namespace the counts are kept in: a positive whole number of the site's choosing, written as text
        /// (`"1001"`), unique in the Cloudflare account. Two bindings with the same namespace share their counts,
        /// across Workers too.
        pub fn namespace(mut self, namespace: impl Into<String>) -> Self {
            self.namespace = Some(namespace.into());
            self
        }
        /// How many calls with one key pass (`limit`) in each `period` of seconds. The period is 10 or 60.
        pub fn simple(mut self, limit: u32, period: u32) -> Self {
            self.simple = Some((limit, period));
            self
        }
    }
}

/// What starts a Worker other than a request: the values given to [`Worker::triggers`]. As `triggers` in Cloudflare's
/// `cloudflare.config.ts`; of its kinds, Hermet has the schedule, the queue and the route.
pub mod triggers {
    /// One trigger of a Worker.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Trigger(pub(crate) Kind);
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum Kind {
        /// The schedule, and the queue settings written on it by mistake
        Scheduled(String, Vec<&'static str>),
        Queue(QueueTrigger),
        /// A queue the Worker stops receiving from, and the queue settings written on it by mistake
        Detached(String, Vec<&'static str>),
        /// A route with a path, and the queue settings written on it by mistake
        Fetch(String, Vec<&'static str>),
        /// A route the Worker gives up, and the queue settings written on it by mistake
        FetchDetached(String, Vec<&'static str>),
    }
    /// A queue the Worker receives from, with the settings of its consumer.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) struct QueueTrigger {
        pub(crate) consumer: &'static str,
        pub(crate) queue: Option<String>,
        pub(crate) max_batch_size: Option<u32>,
        pub(crate) max_batch_timeout: Option<u32>,
        pub(crate) max_retries: Option<u32>,
        pub(crate) dead_letter_queue: Option<String>,
        pub(crate) max_concurrency: Option<u32>,
        pub(crate) retry_delay: Option<u32>,
    }
    /// A cron schedule (`"0 * * * *"`) on which the Worker's scheduled job runs. `triggers.scheduled({ schedule })` at Cloudflare.
    pub fn scheduled(schedule: impl Into<String>) -> Trigger {
        Trigger(Kind::Scheduled(schedule.into(), Vec::new()))
    }
    /// A queue the Worker receives from: Cloudflare delivers the queue's messages to the Worker, which hands each to the
    /// function the manifest registers for `consumer` (`App::consumer`). `triggers.queue({ name, … })` at Cloudflare.
    ///
    /// `.name(queue)` is required: the queue's name at Cloudflare, which a mode may choose for itself. The other
    /// settings are Cloudflare's, each with Cloudflare's default when left out:
    /// `triggers::queue(NOTIFY).name("my-site-jobs").max_retries(3).dead_letter_queue("my-site-jobs-dead")`.
    pub fn queue(consumer: crate::Consumer) -> Trigger {
        Trigger(Kind::Queue(QueueTrigger {
            consumer: consumer.name(),
            queue: None,
            max_batch_size: None,
            max_batch_timeout: None,
            max_retries: None,
            dead_letter_queue: None,
            max_concurrency: None,
            retry_delay: None,
        }))
    }
    /// A queue the Worker no longer receives from, by its name at Cloudflare: the next deploy removes this Worker as
    /// the queue's consumer. `triggers::queue_detached("my-site-jobs")`.
    ///
    /// A deploy attaches the Worker to the queues of `triggers::queue(…)` and removes it from the queues named here,
    /// and from no other: a consumer that `cloudflare.rs` does not name is never removed, whoever attached it, and
    /// a queue the Worker receives from that is named in neither way stops the deploy before anything is sent. So
    /// to stop receiving from a queue, put this in the place of its `triggers::queue(…)`, deploy, and take the line
    /// out again whenever you like: when the Worker is not that queue's consumer, or the queue is gone, it does nothing.
    pub fn queue_detached(queue: impl Into<String>) -> Trigger {
        Trigger(Kind::Detached(queue.into(), Vec::new()))
    }
    /// A route: the requests of an existing host whose path the pattern matches go to this Worker, and the rest of the
    /// host stays what it is. `triggers::fetch("example.com/api/*")`; `triggers.fetch({ pattern })` at Cloudflare.
    ///
    /// The pattern is a host name of a zone in the same Cloudflare account and a path. A `*` at the end matches the
    /// rest of the path; nothing else is a wildcard, so `example.com/api/*` does not match `/api`, and `example.com/api`
    /// does not match `/api?page=2`. For a whole host, use [`Worker::domains`](crate::Worker::domains).
    ///
    /// - **Cloudflare does not take the path off**: the manifest writes the full path (`/api/users`).
    /// - The host needs a DNS record that is proxied by Cloudflare. A deploy does not make one.
    /// - A deploy adds the routes that are missing. A route of this Worker that is written nowhere stays, and the deploy
    ///   names it: to remove one, write [`fetch_detached`]. A pattern that another Worker has stops the deploy.
    /// - A site with sessions names the hosts of its routes in
    ///   [`Worker::shared_session_hosts`](crate::Worker::shared_session_hosts), or it does not build.
    /// - With a route, `workers.dev` is off unless [`Worker::workers_dev`](crate::Worker::workers_dev) says `true`.
    pub fn fetch(pattern: impl Into<String>) -> Trigger {
        Trigger(Kind::Fetch(pattern.into(), Vec::new()))
    }
    /// A route this Worker gives up, by its pattern: the next deploy removes it. `triggers::fetch_detached("example.com/old-api/*")`.
    ///
    /// Hermet's own, as [`queue_detached`]: Cloudflare's `cloudflare.config.ts` has no such trigger. To take a route out,
    /// put this in the place of its `triggers::fetch(…)` and deploy. The route is removed only when it is this Worker's.
    /// When another Worker has it, the deploy stops before it writes anything. When it is not there, nothing happens, so
    /// the line can stay or go. With no `triggers::fetch(…)` and no domain left, `workers.dev` stays off until
    /// [`Worker::workers_dev`](crate::Worker::workers_dev) says `true`.
    pub fn fetch_detached(pattern: impl Into<String>) -> Trigger {
        Trigger(Kind::FetchDetached(pattern.into(), Vec::new()))
    }
    impl Trigger {
        fn queue_setting(
            mut self,
            setting: &'static str,
            set: impl FnOnce(&mut QueueTrigger),
        ) -> Self {
            match &mut self.0 {
                Kind::Queue(q) => set(q),
                Kind::Scheduled(_, misplaced)
                | Kind::Detached(_, misplaced)
                | Kind::Fetch(_, misplaced)
                | Kind::FetchDetached(_, misplaced) => misplaced.push(setting),
            }
            self
        }
        /// Of a queue trigger: the queue's name at Cloudflare (`my-site-jobs`). The queue is made by the site's owner;
        /// a deploy does not create it.
        pub fn name(self, queue: impl Into<String>) -> Self {
            let queue = queue.into();
            self.queue_setting("name", |q| q.queue = Some(queue))
        }
        /// Of a queue trigger: the most messages in one batch (1 to 100; Cloudflare's default is 10).
        pub fn max_batch_size(self, messages: u32) -> Self {
            self.queue_setting("max_batch_size", |q| q.max_batch_size = Some(messages))
        }
        /// Of a queue trigger: the most seconds Cloudflare waits for a batch to fill (0 to 60; Cloudflare's default is 5).
        pub fn max_batch_timeout(self, seconds: u32) -> Self {
            self.queue_setting("max_batch_timeout", |q| q.max_batch_timeout = Some(seconds))
        }
        /// Of a queue trigger: how many times a message that failed is delivered again (0 to 100; Cloudflare's default
        /// is 3). After that it goes to the dead letter queue, or is discarded when there is none.
        pub fn max_retries(self, retries: u32) -> Self {
            self.queue_setting("max_retries", |q| q.max_retries = Some(retries))
        }
        /// Of a queue trigger: the queue a message goes to after its last retry failed, by its name at Cloudflare.
        /// Without one such a message is discarded.
        pub fn dead_letter_queue(self, queue: impl Into<String>) -> Self {
            let queue = queue.into();
            self.queue_setting("dead_letter_queue", |q| q.dead_letter_queue = Some(queue))
        }
        /// Of a queue trigger: the most batches of the queue the Worker handles at the same moment (1 to 250). Without
        /// it, Cloudflare runs more of them as the backlog grows, up to its own maximum (250 at the time of writing).
        /// `1` handles one batch at a time: for work that must not run in parallel, or an outside service with a limit
        /// on calls at once. (This limits concurrent batches at Cloudflare; within a single batch, `App::consumer`
        /// handles messages one at a time in order unless `App::consumer_concurrent` is used.)
        pub fn max_concurrency(self, batches: u32) -> Self {
            self.queue_setting("max_concurrency", |q| q.max_concurrency = Some(batches))
        }
        /// Of a queue trigger: the seconds a message that failed waits before it is delivered again (0 to 86400, one
        /// day; without it, Cloudflare delivers it again with no wait). For a job that calls an outside service with a
        /// rate limit: retried at once, it meets the same limit and uses up its retries.
        pub fn retry_delay(self, seconds: u32) -> Self {
            self.queue_setting("retry_delay", |q| q.retry_delay = Some(seconds))
        }
    }
}

/// What a Worker exports beside its entry points: the values given to [`Worker::exports`]. As `exports` in Cloudflare's
/// `cloudflare.config.ts`; of its kinds, Hermet has the Durable Object class (the Gate and the Shared Renderer are written by
/// Hermet).
pub mod exports {
    /// One entry of a Worker's exports: a Durable Object class, or what became of one.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Export {
        pub(crate) class: String,
        pub(crate) storage: Option<String>,
        pub(crate) renamed_to: Option<String>,
        pub(crate) deleted: bool,
    }
    /// A Durable Object class by the name the Worker exports it under: the name of the Rust type with
    /// `#[durable_object]`. One of the three settings says what the entry is:
    ///
    /// - `.storage("sqlite")`: a class the Worker exports. Cloudflare creates it at the first deploy that declares it.
    /// - `.renamed_to("Room")`: a class that has the name `Room` now. The next deploy carries the rename out, and the
    ///   objects and their data are `Room`'s from then on.
    /// - `.deleted()`: a class that is gone. The next deploy **deletes its objects and their data, and that cannot be
    ///   undone**.
    ///
    /// `exports.durableObject({ storage })`, `{ state: "renamed", renamedTo }` and `{ state: "deleted" }` at Cloudflare.
    pub fn durable_object(class: impl Into<String>) -> Export {
        Export {
            class: class.into(),
            storage: None,
            renamed_to: None,
            deleted: false,
        }
    }
    impl Export {
        /// Of a class the Worker exports: where its objects keep their data, as Cloudflare names it. `"sqlite"` for a
        /// new class; `"legacy-kv"` is the earlier storage, for a class that exists with it already (the Workers Free
        /// plan has SQLite only).
        pub fn storage(mut self, storage: impl Into<String>) -> Self {
            self.storage = Some(storage.into());
            self
        }
        /// The class has this name now. The new name is declared in the same list with its storage, and the Worker's
        /// code exports the new name and no longer the old one. Once a deploy says the entry can be taken out, it has
        /// no effect any more.
        pub fn renamed_to(mut self, class: impl Into<String>) -> Self {
            self.renamed_to = Some(class.into());
            self
        }
        /// The class is gone: the next deploy deletes its objects and their data, which cannot be undone. The Worker's
        /// code no longer exports the class, and no binding names it. Once a deploy says the entry can be taken out,
        /// it has no effect any more.
        pub fn deleted(mut self) -> Self {
            self.deleted = true;
            self
        }
    }
}

/// What a mode does with the site's WebSocket routes: the value given to [`Worker::websockets`].
///
/// The routes run on two Durable Object classes of Hermet's ([`WEBSOCKET_OBJECTS`]): the rooms, and the record of who
/// is connected. The site does not declare them in [`Worker::exports`] and binds neither: this setting does both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebSockets {
    /// The routes are on. The Worker exports the two classes, and Cloudflare creates them at the first deploy.
    Enabled,
    /// The routes are stopped and what the rooms stored stays: the Worker still exports the two classes, and no new
    /// connection and no message from a handler reaches a room. The Worker keeps its bindings to the two classes, so
    /// that the end of a session (a logout, a revocation, the closing of a member's connections in a room) still
    /// reaches the record and the rooms, and closes the connections a room still holds. Back to
    /// [`WebSockets::Enabled`], the rooms have their data as they left it.
    DisabledKeepData,
    /// The routes are gone: the next deploy **deletes the two classes with every room's data, and that cannot be
    /// undone**. The Worker no longer exports the classes. Once a deploy says the setting can be taken out, it has no
    /// effect any more.
    DeleteData,
}

impl WebSockets {
    /// The setting as the resolved configuration carries it (`"websockets"` in [`Resolved::to_json`]).
    pub fn as_str(self) -> &'static str {
        match self {
            WebSockets::Enabled => "enabled",
            WebSockets::DisabledKeepData => "disabled-keep-data",
            WebSockets::DeleteData => "delete-data",
        }
    }
    /// The state of a word [`WebSockets::as_str`] wrote. `None` for any other text.
    pub fn parse(word: &str) -> Option<WebSockets> {
        [
            WebSockets::Enabled,
            WebSockets::DisabledKeepData,
            WebSockets::DeleteData,
        ]
        .into_iter()
        .find(|state| state.as_str() == word)
    }
    /// Whether the Worker exports the two classes in this state.
    pub fn exports_classes(self) -> bool {
        !matches!(self, WebSockets::DeleteData)
    }
    /// Whether the Worker has the bindings Hermet reaches the two classes through, and the variable that says the
    /// state ([`WEBSOCKET_STATE_BINDING`]): wherever it exports the classes. The bindings do not say that the routes
    /// are on; the variable does. A stopped mode keeps the bindings for the closing of connections.
    pub fn binds_classes(self) -> bool {
        self.exports_classes()
    }
}

/// What a mode does with the record of each user's revocations: the value given to [`Worker::revocation_record`].
///
/// The record is a Durable Object class of Hermet's (`HermetWebSocketRegistry`, the second of
/// [`WEBSOCKET_OBJECTS`]): one object per user. With it, a revocation of a user's sessions (`revoke_user`) goes
/// through the user's object, which keeps the user's latest time of revocation and writes it to the session store
/// itself, one write at a time: the time does not go back when two revocations overlap, and a revocation called
/// again under the same operation ID keeps the time of its first call.
///
/// A mode with WebSocket routes has the record already ([`WebSockets::Enabled`], [`WebSockets::DisabledKeepData`]):
/// the routes run on it. This setting is for a mode without them. The site does not declare the class in
/// [`Worker::exports`] and does not bind it: this setting does both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevocationRecord {
    /// The Worker exports the class, and Cloudflare creates it at the first deploy.
    Enabled,
    /// The record is gone: the next deploy **deletes the class with every user's record, and that cannot be
    /// undone**. The session store keeps its markers, so the sessions that were revoked stay revoked; what goes is
    /// the order of revocations to come, and the operations of the last 24 hours. Once a deploy says the setting
    /// can be taken out, it has no effect any more. Not for a mode whose WebSocket routes keep the class.
    DeleteData,
}

/// What a mode's Worker does with each of Hermet's two classes ([`WEBSOCKET_OBJECTS`], in that order: the rooms,
/// the record), from the mode's two settings: `Some(true)` exported and bound, `Some(false)` deleted, `None` no
/// entry.
///
/// The rooms follow [`Worker::websockets`] alone. The record is exported where the WebSocket routes keep it or
/// [`Worker::revocation_record`] turns it on, and deleted where one of the two settings deletes and neither keeps.
pub fn hermet_classes(
    websockets: Option<WebSockets>,
    revocation_record: Option<RevocationRecord>,
) -> [Option<bool>; 2] {
    let rooms = websockets.map(WebSockets::exports_classes);
    let record = if rooms == Some(true) || revocation_record == Some(RevocationRecord::Enabled) {
        Some(true)
    } else if rooms == Some(false) || revocation_record == Some(RevocationRecord::DeleteData) {
        Some(false)
    } else {
        None
    };
    [rooms, record]
}

/// A binding that can be given to [`Worker::env`] under a name of type `N`: a typed constant ([`D1`], [`Kv`], [`R2`],
/// [`Email`], [`RateLimit`], [`Queue`], [`DurableObject`], [`Ai`], [`Images`]) takes its own kind of binding, and a plain name (`"GREETING"`, or a `String`) takes a text, a JSON value or the assets.
#[diagnostic::on_unimplemented(
    message = "this binding cannot be given to `Worker::env` under a name of type `{N}`",
    note = "a `D1` constant takes `bindings::d1()`, a `Kv` constant `bindings::kv()`, an `R2` constant `bindings::r2()`, an `Email` constant `bindings::send_email()`, a `RateLimit` constant `bindings::rate_limit()`, a `Queue` constant `bindings::queue()`, a `DurableObject` constant `bindings::durable_object()`, an `Ai` constant `bindings::ai()`, an `Images` constant `bindings::images()`; a plain name (`&str`, `String`) takes `bindings::text(…)`, `bindings::json(…)` or `bindings::assets()`"
)]
pub trait BindingFor<N>: Sized {
    #[doc(hidden)]
    fn add(self, name: N, worker: &mut Worker);
}
impl BindingFor<D1> for bindings::D1Binding {
    fn add(self, name: D1, worker: &mut Worker) {
        if self.id.is_none() {
            worker.not_given.push(format!(
                "the database ID of {} is not given: add .id(…) to bindings::d1()",
                name.0
            ));
        }
        worker.storage.push((
            name.0,
            Storage::D1(D1Db {
                id: self.id.unwrap_or_default(),
                name: self.name,
            }),
        ));
    }
}
impl BindingFor<Kv> for bindings::KvBinding {
    fn add(self, name: Kv, worker: &mut Worker) {
        if self.id.is_none() {
            worker.not_given.push(format!(
                "the namespace ID of {} is not given: add .id(…) to bindings::kv()",
                name.0
            ));
        }
        worker.storage.push((
            name.0,
            Storage::Kv(KvNs {
                id: self.id.unwrap_or_default(),
            }),
        ));
    }
}
impl BindingFor<R2> for bindings::R2Binding {
    fn add(self, name: R2, worker: &mut Worker) {
        if self.name.is_none() {
            worker.not_given.push(format!(
                "the bucket name of {} is not given: add .name(…) to bindings::r2()",
                name.0
            ));
        }
        worker.storage.push((
            name.0,
            Storage::R2(R2Bucket {
                name: self.name.unwrap_or_default(),
                jurisdiction: self.jurisdiction,
            }),
        ));
    }
}
impl BindingFor<Email> for bindings::SendEmailBinding {
    fn add(self, name: Email, worker: &mut Worker) {
        worker.storage.push((
            name.0,
            Storage::Email(EmailSender {
                destination_address: self.destination_address,
                allowed_destination_addresses: self.allowed_destination_addresses,
                allowed_sender_addresses: self.allowed_sender_addresses,
            }),
        ));
    }
}
impl BindingFor<Queue> for bindings::QueueBinding {
    fn add(self, name: Queue, worker: &mut Worker) {
        if self.name.is_none() {
            worker.not_given.push(format!(
                "the queue of {} is not given: add .name(…) to bindings::queue()",
                name.0
            ));
        }
        worker.storage.push((
            name.0,
            Storage::Queue(QueueProducer {
                queue: self.name.unwrap_or_default(),
            }),
        ));
    }
}
impl BindingFor<DurableObject> for bindings::DurableObjectBinding {
    fn add(self, name: DurableObject, worker: &mut Worker) {
        if self.export_name.is_none() {
            worker.not_given.push(format!(
                "the class of {} is not given: add .export_name(…) to bindings::durable_object()",
                name.0
            ));
        }
        worker.storage.push((
            name.0,
            Storage::DurableObject(ObjectClass {
                export_name: self.export_name.unwrap_or_default(),
            }),
        ));
    }
}
impl BindingFor<Ai> for bindings::AiBinding {
    fn add(self, name: Ai, worker: &mut Worker) {
        worker.storage.push((name.0, Storage::Ai));
    }
}
impl BindingFor<Images> for bindings::ImagesBinding {
    fn add(self, name: Images, worker: &mut Worker) {
        worker.storage.push((name.0, Storage::Images));
    }
}
impl BindingFor<RateLimit> for bindings::RateLimitBinding {
    fn add(self, name: RateLimit, worker: &mut Worker) {
        if self.namespace.is_none() {
            worker.not_given.push(format!(
                "the namespace of {} is not given: add .namespace(…) to bindings::rate_limit()",
                name.0
            ));
        }
        if self.simple.is_none() {
            worker.not_given.push(format!("the limit and the period of {} are not given: add .simple(limit, period) to bindings::rate_limit()", name.0));
        }
        let (limit, period) = self.simple.unwrap_or_default();
        worker.storage.push((
            name.0,
            Storage::RateLimit(RateLimiter {
                namespace: self.namespace.unwrap_or_default(),
                limit,
                period,
            }),
        ));
    }
}
impl<N: AsRef<str>> BindingFor<N> for bindings::TextBinding {
    fn add(self, name: N, worker: &mut Worker) {
        worker
            .vars
            .push((name.as_ref().to_string(), Var::Text(self.0)));
    }
}
impl<N: AsRef<str>> BindingFor<N> for bindings::JsonBinding {
    fn add(self, name: N, worker: &mut Worker) {
        worker
            .vars
            .push((name.as_ref().to_string(), Var::Json(self.0)));
    }
}
impl<N: AsRef<str>> BindingFor<N> for bindings::AssetsBinding {
    fn add(self, name: N, worker: &mut Worker) {
        worker.assets_bindings.push(name.as_ref().to_string());
    }
}

/// Which bindings go under which names in [`Preview::env`]: the ones a Preview does not take from production.
#[diagnostic::on_unimplemented(
    message = "this binding cannot be given to `Preview::env` under a name of type `{N}`",
    note = "a `D1` constant takes `bindings::d1()`, a `Kv` constant `bindings::kv()`, an `R2` constant `bindings::r2()`, an `Email` constant `bindings::send_email()`, a `RateLimit` constant `bindings::rate_limit()`, a `Queue` constant `bindings::queue()`; a plain name (`&str`, `String`) takes `bindings::text(…)` or `bindings::json(…)`. Durable Objects, Workers AI, Images and the public files are taken from production: they are not written in a Preview"
)]
pub trait PreviewBindingFor<N>: BindingFor<N> {}
impl PreviewBindingFor<D1> for bindings::D1Binding {}
impl PreviewBindingFor<Kv> for bindings::KvBinding {}
impl PreviewBindingFor<R2> for bindings::R2Binding {}
impl PreviewBindingFor<Email> for bindings::SendEmailBinding {}
impl PreviewBindingFor<Queue> for bindings::QueueBinding {}
impl PreviewBindingFor<RateLimit> for bindings::RateLimitBinding {}
impl<N: AsRef<str>> PreviewBindingFor<N> for bindings::TextBinding {}
impl<N: AsRef<str>> PreviewBindingFor<N> for bindings::JsonBinding {}

/// A JSON value for `bindings::json` and `Worker::observability`. There is no null: the resolved configuration is checked
/// and sent through the same structures that read `wrangler.toml`, which has no null either, so a null could only be dropped.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Bool(bool),
    Int(i64),
    /// A number with a fraction (`observability`'s `head_sampling_rate`, say). Must be finite: checked at evaluation.
    Float(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}
impl Json {
    pub fn arr<T: Into<Json>>(items: impl IntoIterator<Item = T>) -> Json {
        Json::Arr(items.into_iter().map(Into::into).collect())
    }
    pub fn obj<K: Into<String>>(fields: impl IntoIterator<Item = (K, Json)>) -> Json {
        Json::Obj(fields.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }
    /// Whether a float that is not finite (NaN, an infinity) is anywhere inside this value.
    fn has_non_finite(&self) -> bool {
        match self {
            Json::Float(f) => !f.is_finite(),
            Json::Arr(items) => items.iter().any(Json::has_non_finite),
            Json::Obj(fields) => fields.iter().any(|(_, v)| v.has_non_finite()),
            _ => false,
        }
    }
    /// A key that appears twice in one object, anywhere inside this value.
    fn repeated_key(&self) -> Option<&str> {
        match self {
            Json::Obj(fields) => {
                for (i, (key, value)) in fields.iter().enumerate() {
                    if fields[..i].iter().any(|(k, _)| k == key) {
                        return Some(key);
                    }
                    if let Some(inner) = value.repeated_key() {
                        return Some(inner);
                    }
                }
                None
            }
            Json::Arr(items) => items.iter().find_map(Json::repeated_key),
            _ => None,
        }
    }
    fn write(&self, out: &mut String) {
        match self {
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Int(i) => out.push_str(&i.to_string()),
            // Debug formatting keeps it a float in the text (1.0, not 1), so a reader does not take it for an integer.
            // A value that is not finite has no JSON form; evaluation refuses it before anything is written
            Json::Float(f) if f.is_finite() => out.push_str(&format!("{f:?}")),
            Json::Float(_) => out.push_str("null"),
            Json::Str(s) => out.push_str(&json_string(s)),
            Json::Arr(a) => {
                out.push('[');
                for (i, v) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    v.write(out);
                }
                out.push(']');
            }
            Json::Obj(o) => {
                out.push('{');
                for (i, (k, v)) in o.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&json_string(k));
                    out.push(':');
                    v.write(out);
                }
                out.push('}');
            }
        }
    }
}
impl From<&str> for Json {
    fn from(s: &str) -> Json {
        Json::Str(s.to_string())
    }
}
impl From<i64> for Json {
    fn from(i: i64) -> Json {
        Json::Int(i)
    }
}
impl From<f64> for Json {
    fn from(f: f64) -> Json {
        Json::Float(f)
    }
}
impl From<bool> for Json {
    fn from(b: bool) -> Json {
        Json::Bool(b)
    }
}

/// How the Worker is built: `worker-build`, or static generation (which runs the Worker build inside).
/// The same two that `hermet deploy` runs today.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Build(BuildKind);

#[derive(Debug, Clone, PartialEq, Eq)]
enum BuildKind {
    WorkerBuild(WorkerBuild),
    Prerender,
}

/// `worker-build` and the two things a site sets on it. Only this kind of build has them: static generation takes no
/// arguments, so `Build::prerender().release()` does not compile.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorkerBuild {
    release: bool,
    features: Vec<String>,
}

impl Build {
    pub fn worker_build() -> WorkerBuild {
        WorkerBuild::default()
    }
    /// Static generation: `hermet build` (and `hermet deploy`) builds the Worker, renders the pages, checks them, and applies the output.
    pub fn prerender() -> Build {
        Build(BuildKind::Prerender)
    }
    /// The command line, for `wrangler.json` and for display. One form whatever the order and number of builder calls:
    /// `worker-build [--release] [--features a,b]`, or `hermet-prerender` for static generation (a name the CLI recognizes,
    /// not a command: Hermet calls static generation itself, and the file written for Wrangler builds with `hermet build`).
    pub fn command(&self) -> String {
        match &self.0 {
            BuildKind::Prerender => "hermet-prerender".to_string(),
            BuildKind::WorkerBuild(w) => {
                let mut command = "worker-build".to_string();
                if w.release {
                    command.push_str(" --release");
                }
                if !w.features.is_empty() {
                    command.push_str(" --features ");
                    command.push_str(&w.features.join(","));
                }
                command
            }
        }
    }
}

impl WorkerBuild {
    /// An optimized build (`--release`). Calling it twice is the same as once.
    pub fn release(mut self) -> Self {
        self.release = true;
        self
    }
    /// Cargo features to enable. Added to those of earlier calls; a name given twice counts once.
    /// A name is checked at evaluation (letters, digits, `_`, `-`, and `/` for `dep/feature`; not starting with `-`).
    pub fn features<S: Into<String>>(mut self, features: impl IntoIterator<Item = S>) -> Self {
        for feature in features {
            let feature = feature.into();
            if !self.features.contains(&feature) {
                self.features.push(feature);
            }
        }
        self
    }
    pub fn command(&self) -> String {
        Build::from(self.clone()).command()
    }
}

impl From<WorkerBuild> for Build {
    fn from(w: WorkerBuild) -> Build {
        Build(BuildKind::WorkerBuild(w))
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Var {
    Text(String),
    Json(Json),
}

#[derive(Debug, Clone, PartialEq)]
enum Storage {
    D1(D1Db),
    Kv(KvNs),
    R2(R2Bucket),
    Email(EmailSender),
    RateLimit(RateLimiter),
    Queue(QueueProducer),
    DurableObject(ObjectClass),
    Ai,
    Images,
}

/// What a mode says of the Worker's CPU limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CpuLimit {
    Ms(u32),
    /// The Worker has no limit of its own, and Cloudflare's default applies
    Default,
}

/// The highest CPU limit Cloudflare takes: five minutes.
const MAX_CPU_MS: u32 = 300_000;

/// One Worker: its name, its compatibility date, what its code reaches (`env`), what starts it (`triggers`) and where it
/// is published (`domains`). The settings and their names are those of `worker` in Cloudflare's `cloudflare.config.ts`.
#[derive(Debug, Clone, PartialEq)]
pub struct Worker {
    name: String,
    compatibility_date: Option<String>,
    compatibility_flags: Vec<String>,
    observability: Option<Json>,
    /// The CPU time of one invocation (`Worker::cpu_ms`, `Worker::cpu_ms_default`); `None` when the mode does not say
    cpu_limit: Option<CpuLimit>,
    assets: Assets,
    assets_bindings: Vec<String>,
    /// What a storage binding needs and was not given (its ID or name), in words
    not_given: Vec<String>,
    vars: Vec<(String, Var)>,
    storage: Vec<(&'static str, Storage)>,
    crons: Vec<String>,
    /// The queues the Worker receives from (`triggers::queue`)
    consumers: Vec<triggers::QueueTrigger>,
    /// The queues the Worker stops receiving from (`triggers::queue_detached`)
    detached: Vec<String>,
    /// The routes with a path (`triggers::fetch`)
    routes: Vec<String>,
    /// The routes the Worker gives up (`triggers::fetch_detached`)
    routes_detached: Vec<String>,
    /// The hosts of its routes that may share the session cookie (`Worker::shared_session_hosts`)
    shared_session_hosts: Vec<String>,
    /// A queue setting written on a trigger that is not a queue, in words
    trigger_misuse: Vec<String>,
    /// The Durable Object classes, and what became of earlier ones (`Worker::exports`)
    classes: Vec<exports::Export>,
    /// What the mode does with the site's WebSocket routes (`Worker::websockets`); `None` when it does not say
    websockets: Option<WebSockets>,
    /// What the mode does with the record of each user's revocations (`Worker::revocation_record`); `None` when it
    /// does not say
    revocation_record: Option<RevocationRecord>,
    domains: Vec<String>,
    /// The domain for Previews alone (`Worker::preview_domain`)
    preview_domain: Option<String>,
    /// The domains for Previews that the Worker gives up (`Worker::preview_domain_detached`)
    preview_domains_detached: Vec<String>,
    workers_dev: Option<bool>,
    preview_urls: Option<bool>,
}

impl Worker {
    pub fn new(name: impl Into<String>) -> Self {
        Worker {
            name: name.into(),
            compatibility_date: None,
            compatibility_flags: Vec::new(),
            observability: None,
            cpu_limit: None,
            assets: Assets::default(),
            assets_bindings: Vec::new(),
            not_given: Vec::new(),
            vars: Vec::new(),
            storage: Vec::new(),
            crons: Vec::new(),
            consumers: Vec::new(),
            detached: Vec::new(),
            routes: Vec::new(),
            routes_detached: Vec::new(),
            shared_session_hosts: Vec::new(),
            trigger_misuse: Vec::new(),
            classes: Vec::new(),
            websockets: None,
            revocation_record: None,
            domains: Vec::new(),
            preview_domain: None,
            preview_domains_detached: Vec::new(),
            workers_dev: None,
            preview_urls: None,
        }
    }
    /// Required: a date `YYYY-MM-DD`, [`MIN_COMPATIBILITY_DATE`] or later.
    pub fn compatibility_date(mut self, date: &str) -> Self {
        self.compatibility_date = Some(date.to_string());
        self
    }
    pub fn compatibility_flags<S: Into<String>>(
        mut self,
        flags: impl IntoIterator<Item = S>,
    ) -> Self {
        self.compatibility_flags = flags.into_iter().map(Into::into).collect();
        self
    }
    /// One entry of the Worker's `env`: what its code reaches under `name`.
    ///
    /// - Storage, under a typed constant: `.env(DB, bindings::d1().id("…"))`, `.env(SESSIONS, bindings::kv().id("…"))`,
    ///   `.env(FILES, bindings::r2().name("…"))`. The constant's type decides which binding fits.
    /// - Sending email, under a typed constant: `.env(MAIL, bindings::send_email())`.
    /// - Rate Limiting, under a typed constant: `.env(BRAKE, bindings::rate_limit().namespace("1001").simple(30, 60))`.
    /// - A queue to send to, under a typed constant: `.env(JOBS, bindings::queue().name("my-site-jobs"))`.
    /// - A Durable Object class of this Worker, under a typed constant:
    ///   `.env(COUNTER, bindings::durable_object().export_name("Counter"))`, with the class in [`Worker::exports`].
    /// - Calling a model of Workers AI, under a typed constant: `.env(AI, bindings::ai())`. A Worker has one such binding.
    /// - Resizing images with Cloudflare Images, under a typed constant: `.env(IMAGES, bindings::images())`. A Worker has one such binding.
    /// - A value, under a plain name: `.env("GREETING", bindings::text("hi"))`, `.env("LIMITS", bindings::json(…))`.
    /// - The public files: `.env("ASSETS", bindings::assets())`.
    pub fn env<N, B: BindingFor<N>>(mut self, name: N, binding: B) -> Self {
        binding.add(name, &mut self);
        self
    }
    /// What starts the Worker other than a request: `.triggers([triggers::scheduled("0 * * * *")])`, and
    /// `triggers::queue(NOTIFY).name("my-site-jobs")` for a queue the Worker receives from. The list replaces the one set
    /// before. A deploy makes the Worker's cron triggers this list (none, when it is empty or not set). It attaches the
    /// Worker to the queues of `triggers::queue(…)` and removes it from those of `triggers::queue_detached(…)`; a
    /// queue the Worker receives from that the list does not name stops the deploy.
    pub fn triggers(mut self, triggers: impl IntoIterator<Item = triggers::Trigger>) -> Self {
        (
            self.crons,
            self.consumers,
            self.detached,
            self.trigger_misuse,
        ) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        (self.routes, self.routes_detached) = (Vec::new(), Vec::new());
        for trigger in triggers {
            match trigger.0 {
                triggers::Kind::Scheduled(schedule, misplaced) => {
                    if let Some(setting) = misplaced.first() {
                        self.trigger_misuse.push(format!("triggers::scheduled({schedule:?}) has .{setting}(…), which is a setting of triggers::queue(…)"));
                    }
                    self.crons.push(schedule);
                }
                triggers::Kind::Queue(queue) => self.consumers.push(queue),
                triggers::Kind::Detached(queue, misplaced) => {
                    if let Some(setting) = misplaced.first() {
                        self.trigger_misuse.push(format!("triggers::queue_detached({queue:?}) has .{setting}(…), which is a setting of triggers::queue(…)"));
                    }
                    self.detached.push(queue);
                }
                triggers::Kind::Fetch(pattern, misplaced) => {
                    if let Some(setting) = misplaced.first() {
                        self.trigger_misuse.push(format!("triggers::fetch({pattern:?}) has .{setting}(…), which is a setting of triggers::queue(…)"));
                    }
                    self.routes.push(pattern);
                }
                triggers::Kind::FetchDetached(pattern, misplaced) => {
                    if let Some(setting) = misplaced.first() {
                        self.trigger_misuse.push(format!("triggers::fetch_detached({pattern:?}) has .{setting}(…), which is a setting of triggers::queue(…)"));
                    }
                    self.routes_detached.push(pattern);
                }
            }
        }
        self
    }
    /// The Durable Object classes the Worker exports, and what became of earlier ones:
    /// `.exports([exports::durable_object("Counter").storage("sqlite")])`. The list replaces the one set before.
    ///
    /// The list is the state Cloudflare is brought to, not a history: a deploy sends it, and Cloudflare creates a class
    /// that is new, renames one declared with `.renamed_to(…)` and deletes one declared with `.deleted()`, with its
    /// objects and their data. A class that exists at Cloudflare and is in the list in no form stops the deploy.
    /// Every mode declares the same classes with a storage (the code is one); the entries for a rename or a deletion
    /// may differ per mode.
    pub fn exports(mut self, exports: impl IntoIterator<Item = exports::Export>) -> Self {
        self.classes = exports.into_iter().collect();
        self
    }
    /// What this mode does with the site's WebSocket routes: `.websockets(WebSockets::Enabled)`. A site without
    /// WebSocket routes leaves it out.
    ///
    /// - [`WebSockets::Enabled`]: the routes are on.
    /// - [`WebSockets::DisabledKeepData`]: the routes are stopped in this mode, and what the rooms stored stays.
    /// - [`WebSockets::DeleteData`]: the next deploy **deletes every room's data, and that cannot be undone**.
    ///
    /// Each mode says its own state: the manifest is the same in every mode, and a mode may stop the routes, or
    /// delete their data, while another has them on. With `Enabled` or `DisabledKeepData` the Worker exports
    /// Hermet's two classes, which the site's `lib.rs` writes with `hermet::websocket_classes!(manifest::app())`.
    pub fn websockets(mut self, state: WebSockets) -> Self {
        self.websockets = Some(state);
        self
    }
    /// Gives this mode the record of each user's revocations: `.revocation_record(RevocationRecord::Enabled)`. For
    /// a site that must be able to rely on the order of revocations and has no WebSocket routes (a mode with
    /// [`Worker::websockets`] `Enabled` or `DisabledKeepData` has the record already, and needs no line here).
    ///
    /// - [`RevocationRecord::Enabled`]: `revoke_user` goes through the user's record (a Durable Object), which
    ///   alone writes the user's time of revocation to the session store. The time does not go back when two
    ///   revocations overlap, and `revoke_user_with_disconnect` called again under the same operation ID keeps the
    ///   time of its first call.
    /// - [`RevocationRecord::DeleteData`]: the next deploy **deletes every user's record, and that cannot be
    ///   undone**.
    ///
    /// With `Enabled` the Worker exports Hermet's class `HermetWebSocketRegistry`, which the site's `lib.rs` writes
    /// with `hermet::websocket_classes!(manifest::app())` (the same line as for WebSocket routes; in a mode without
    /// them it writes this one class). A Durable Object is billed by its requests, its running time and its stored
    /// rows: here one request and a few rows written for each revocation, and one row kept per revoked user for as
    /// long as the session store keeps the user's marker.
    ///
    /// Beside [`WebSockets::DeleteData`], `Enabled` keeps the record while the rooms are deleted. The record then drops
    /// what it held of the rooms, and a closing answers `Complete`.
    pub fn revocation_record(mut self, state: RevocationRecord) -> Self {
        self.revocation_record = Some(state);
        self
    }
    /// Observability settings, as a JSON object in the shape of Wrangler's `[observability]`. It goes into the Worker upload as is.
    pub fn observability(mut self, settings: Json) -> Self {
        self.observability = Some(settings);
        self
    }
    /// The most CPU time one invocation of the Worker may use, in milliseconds: `.cpu_ms(50)`, from 1 to 300,000. Time
    /// spent waiting (for a `fetch`, a database, a KV read) is not CPU time.
    ///
    /// It limits one invocation, not what the account spends. The limits of the account's Cloudflare plan hold beside
    /// it, and Cloudflare allows a Worker to go over it now and then. `hermet dev` does not apply it.
    ///
    /// Without this and [`Worker::cpu_ms_default`], `hermet deploy` keeps the limit of a Worker that exists. The last
    /// of the two that is written holds. Neither changes the limit on subrequests. Worker Previews get the limit
    /// written here too.
    pub fn cpu_ms(mut self, ms: u32) -> Self {
        self.cpu_limit = Some(CpuLimit::Ms(ms));
        self
    }
    /// Takes away the CPU limit set on the Worker, here ([`Worker::cpu_ms`]) or in the Cloudflare dashboard, so that the
    /// default of Cloudflare's plan applies. Taking `.cpu_ms(…)` out is not enough: what is not written stays as it is.
    pub fn cpu_ms_default(mut self) -> Self {
        self.cpu_limit = Some(CpuLimit::Default);
        self
    }
    /// Settings of the public files.
    pub fn assets(mut self, assets: Assets) -> Self {
        self.assets = assets;
        self
    }
    /// The custom domains this Worker is published to: host names (`shop.example.com`) of zones in the same Cloudflare
    /// account. The name and the rules are those of `domains` in Cloudflare's `cloudflare.config.ts`:
    ///
    /// - `hermet deploy` makes the Worker's custom domains this list: a domain in the list is attached (Cloudflare makes
    ///   its DNS record and certificate), and a domain attached before and no longer in the list is removed.
    /// - The list is about production. A domain that serves Cloudflare's Worker Previews alone stays, whether or not
    ///   [`Worker::preview_domain`] names it, and a domain in the list that serves Previews too keeps doing so. A domain that
    ///   serves both and is not in the list stops the deploy: whether the Previews are to go too is not known.
    /// - An empty list (or no call) changes nothing: domains attached in the dashboard stay.
    /// - With a domain in the list, `workers.dev` is off unless [`Worker::workers_dev`] says `true`.
    pub fn domains<S: Into<String>>(mut self, domains: impl IntoIterator<Item = S>) -> Self {
        self.domains = domains.into_iter().map(Into::into).collect();
        self
    }
    /// A custom domain for Cloudflare's Worker Previews alone: a host name (`preview.example.com`) of a zone in the same
    /// Cloudflare account. A Preview answers at a name under it (`fix-login.preview.example.com`); the host itself does not
    /// answer, and production does not use it. In Wrangler this is a custom domain with `previews_enabled` on and
    /// `enabled` off.
    ///
    /// - `hermet deploy` attaches it, and leaves the Worker's other domains as they are. It is no production domain:
    ///   `workers.dev` and the preview URLs stay as they are without it.
    /// - A domain that serves production too (set in the Cloudflare dashboard) keeps doing so: the host itself then answers,
    ///   with production. With a list in [`Worker::domains`] the deploy stops there instead, and says so.
    /// - Without the call, a deploy leaves such a domain as it is. To take it off, write
    ///   [`Worker::preview_domain_detached`].
    pub fn preview_domain(mut self, domain: impl Into<String>) -> Self {
        self.preview_domain = Some(domain.into());
        self
    }
    /// Takes the Worker off a domain that serves Previews alone: `.preview_domain_detached("preview.example.com")` in the
    /// place of its [`Worker::preview_domain`], and deploy. Hermet's own, like [`triggers::fetch_detached`].
    ///
    /// The domain is removed if it is this Worker's and serves Previews alone. If it serves production too, or is another
    /// Worker's, the deploy stops before it changes any domain. If it is not there, nothing happens, and the line can go.
    /// One call names one domain.
    pub fn preview_domain_detached(mut self, domain: impl Into<String>) -> Self {
        self.preview_domains_detached.push(domain.into());
        self
    }
    /// For a site with sessions and a route ([`triggers::fetch`]): the hosts of its routes where the session cookie may be
    /// shared, by name (`["example.com"]`). Hermet's own setting; Cloudflare has none like it.
    ///
    /// The cookie (`__Host-hermet-session`, `Path=/`) belongs to the whole host and not to the route's path. By naming a
    /// host you say that you trust everything that is served there:
    ///
    /// - every server behind the host receives the cookie, and its pages can send requests to this site as the visitor;
    /// - another Hermet site at the host is sent the cookie too. Its own has another name when the two have different base
    ///   paths ([`Config::base_path`]), and the same name otherwise, so that a login on one ends the login on the other.
    ///
    /// Without it, a site with sessions stops at `hermet check --deploy`, `hermet build` and `hermet deploy`, also when
    /// the sessions were added long after the route. A host in [`Worker::domains`] is this Worker's alone and is not named.
    pub fn shared_session_hosts<S: Into<String>>(
        mut self,
        hosts: impl IntoIterator<Item = S>,
    ) -> Self {
        self.shared_session_hosts = hosts.into_iter().map(Into::into).collect();
        self
    }
    /// Whether the Worker answers at its `workers.dev` address. `false` turns its preview URLs off too, unless
    /// [`Worker::preview_urls`] says `true`. `true` says nothing about them.
    ///
    /// Without the call, `workers.dev` is off with a domain ([`Worker::domains`]) or a route ([`triggers::fetch`]). With
    /// neither, it is on for a new Worker, and a deploy leaves it as it is on a Worker that exists.
    pub fn workers_dev(mut self, on: bool) -> Self {
        self.workers_dev = Some(on);
        self
    }
    /// Whether versions of the Worker answer at URLs of their own on `workers.dev`. Each version runs with the bindings
    /// it was uploaded with, so with the data of production.
    ///
    /// Without the call, they are off with a domain or a route, and with `.workers_dev(false)`. Otherwise they are on
    /// for a new Worker, and a deploy leaves them as they are on a Worker that exists. With `.workers_dev(true)` beside a
    /// domain or a route, they stay as they are too, and are off for a new Worker.
    pub fn preview_urls(mut self, on: bool) -> Self {
        self.preview_urls = Some(on);
        self
    }
}

/// What `config()` returns for one mode. Nothing is inherited implicitly: what the function returns is the configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    compatibility_date: Option<String>,
    compatibility_flags: Vec<String>,
    build: Build,
    worker: Option<Worker>,
    account_id: Option<String>,
    observability: Option<Json>,
    assets: Assets,
    web_analytics: bool,
    public_origin: Option<String>,
    base_path: Option<String>,
    service_worker: Option<ServiceWorker>,
}

/// The site's Service Worker ([`Config::service_worker`]): the pages generated at build time open offline.
///
/// Hermet writes `/sw.js`; a site does not write one. It stores the generated pages under the scope and the files of the
/// site they need (fonts, images, Client Island JS), and answers with them when the network cannot be reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceWorker(ServiceWorkerKind);

#[derive(Debug, Clone, PartialEq, Eq)]
enum ServiceWorkerKind {
    Scope(String),
    Removed,
}

impl ServiceWorker {
    /// A Service Worker for the pages under `scope`: `"/"` for the whole site, or a folder such as `"/guide/"` (it
    /// starts and ends with `/`). The browser keeps it away from every URL outside the scope.
    pub fn scope(scope: impl Into<String>) -> ServiceWorker {
        ServiceWorker(ServiceWorkerKind::Scope(scope.into()))
    }
    /// For a site that had a Service Worker and stops using one: `/sw.js` becomes a Service Worker that removes its own
    /// registration and the caches Hermet's Service Worker made, and the pages no longer register one. Leaving
    /// [`Config::service_worker`] out instead would leave the earlier one in the visitors' browsers.
    pub fn removed() -> ServiceWorker {
        ServiceWorker(ServiceWorkerKind::Removed)
    }
    /// The scope, or `None` for [`ServiceWorker::removed`].
    pub fn scope_path(&self) -> Option<&str> {
        match &self.0 {
            ServiceWorkerKind::Scope(scope) => Some(scope),
            ServiceWorkerKind::Removed => None,
        }
    }
}

/// Whether `scope` is a path a Service Worker's scope can be written as: `/`, or folders in the characters of a plain
/// URL path, starting and ending with `/`.
fn scope_ok(scope: &str) -> bool {
    scope.starts_with('/')
        && scope.ends_with('/')
        && !scope.contains("//")
        && scope.split('/').all(|part| {
            part != "."
                && part != ".."
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~'))
        })
}

/// Settings of the public files (Static Assets): how a request for one is answered. The name the Worker reads them by is
/// an `env` entry (`.env("ASSETS", bindings::assets())`). Whether a site has public files is not set here: Hermet knows it from the
/// site (static/, Client Island JS, static generation) and always serves them from `.hermet/public`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Assets {
    binding: Option<String>,
    html_handling: Option<String>,
    not_found_handling: Option<String>,
}
impl Assets {
    pub fn new() -> Self {
        Assets::default()
    }
    /// Wrangler's `html_handling` (`auto-trailing-slash`, `force-trailing-slash`, `drop-trailing-slash`, `none`).
    pub fn html_handling(mut self, value: &str) -> Self {
        self.html_handling = Some(value.to_string());
        self
    }
    /// Wrangler's `not_found_handling` (`none`, `404-page`, `single-page-application`).
    pub fn not_found_handling(mut self, value: &str) -> Self {
        self.not_found_handling = Some(value.to_string());
        self
    }
}

impl Config {
    pub fn new() -> Self {
        Config {
            compatibility_date: None,
            compatibility_flags: Vec::new(),
            build: Build::worker_build().release().into(),
            worker: None,
            account_id: None,
            observability: None,
            assets: Assets::default(),
            web_analytics: false,
            public_origin: None,
            base_path: None,
            service_worker: None,
        }
    }
    pub fn build(mut self, build: impl Into<Build>) -> Self {
        self.build = build.into();
        self
    }
    pub fn worker(mut self, worker: Worker) -> Self {
        self.worker = Some(worker);
        self
    }
    /// The Cloudflare account to deploy to. As in Wrangler, it takes precedence over `CLOUDFLARE_ACCOUNT_ID`.
    pub fn account_id(mut self, id: &str) -> Self {
        self.account_id = Some(id.to_string());
        self
    }
    /// Lets Cloudflare Web Analytics run on the site's pages.
    ///
    /// On a domain Cloudflare proxies, Web Analytics adds its script to the HTML on the way to the browser. A Hermet
    /// page's Content Security Policy allows only the site's own scripts, by hash, so the browser refuses that one and
    /// nothing is measured. With this, the policy of every page also names the one host the script comes from
    /// (`script-src https://static.cloudflareinsights.com`); what it reports goes to the page's own host, which the policy
    /// already allows. Nothing else is opened: no other host, and no inline script.
    ///
    /// Off unless written: a site that does not ask for it loads no script from another host. It does not turn Web
    /// Analytics on; that is a setting of the domain at Cloudflare.
    pub fn web_analytics(mut self) -> Self {
        self.web_analytics = true;
        self
    }
    /// The site's public origin: the one address its pages are meant to be found at (`"https://example.com"`).
    ///
    /// One Worker answers on its `workers.dev` address and on each custom domain, and only the site can say which of
    /// them is the one to show. With this, Hermet writes what needs an absolute URL:
    /// - `<link rel="canonical" href="<origin><path>">` in the `<head>` of every page, rendered by the Worker or generated
    ///   at build time (a page with `only_for` or `cloudflare_access` gets none, and `Page::canonical` names another URL or none);
    /// - on a site with languages, `<link rel="alternate" hreflang="…">` for each language a page is generated in, and
    ///   `x-default` for the default one, in each page generated in more than one. A page rendered on request has them
    ///   when its `load` says its languages (`ctx.set_available_languages`);
    /// - `sitemap.xml`, written by static generation with the URL of every generated page (a sitemap index naming
    ///   `sitemap-1.xml`, `sitemap-2.xml`, … above 50,000 URLs or 25 MiB).
    ///
    /// A response on another host (the `workers.dev` address, a second domain) carries the same canonical URL; it is
    /// not redirected. Without this, Hermet writes neither, as before. A mode for development usually has none.
    ///
    /// The form is `https://` and a host name in lower case, with nothing after it (no path, no port, no `/` at the
    /// end). When the Worker lists custom domains ([`Worker::domains`]), the host is one of them.
    pub fn public_origin(mut self, origin: impl Into<String>) -> Self {
        self.public_origin = Some(origin.into());
        self
    }
    /// Serves the whole site under a path of its host, beside a site that is already there: with `"/blog"`, the page
    /// `/about` is at `https://example.com/blog/about`.
    ///
    /// ```ignore
    /// Config::new()
    ///     .base_path("/blog")
    ///     .public_origin("https://example.com")
    ///     .worker(Worker::new("blog").triggers([triggers::fetch("example.com/blog/*")]))
    /// ```
    ///
    /// Nothing else of the site changes. Its routes, links, redirects and files are written as paths of the site
    /// (`/about`), and Hermet adds the base path where it writes a URL. JavaScript of the site asks for it with
    /// `hermet.siteUrl("/api/cart")`. A link to a page of the site around this one is written as a whole URL
    /// (`https://example.com/cart`): `/cart` is this site's `/blog/cart`.
    ///
    /// The form is one `/` at the start and none at the end, in letters, digits, `-`, `_`, `.` and `~`, with as many
    /// segments as needed (`"/products/blog"`). The routes of the Worker are under it (`example.com/blog/*`). `/blog` itself,
    /// without the `/` at the end, is no path of the route: the site around it, or a redirect rule of Cloudflare, sends it to
    /// `/blog/`.
    ///
    /// Without this, the site is at the root of its host.
    pub fn base_path(mut self, path: impl Into<String>) -> Self {
        self.base_path = Some(path.into());
        self
    }
    /// Gives the site a Service Worker: after a visitor's first visit, the pages generated at build time under the scope
    /// open offline, a page the visitor has not opened included, with their styles, fonts, images and Client Islands.
    ///
    /// ```ignore
    /// Config::new().build(Build::prerender()).service_worker(ServiceWorker::scope("/"))
    /// ```
    ///
    /// Hermet writes `/sw.js` and registers it from every page, generated or rendered, and adds what the registration
    /// needs to the pages' Content Security Policy. Only generated pages are stored, so the build is static generation
    /// ([`Build::prerender`]). A site that stops using one writes [`ServiceWorker::removed`].
    pub fn service_worker(mut self, service_worker: ServiceWorker) -> Self {
        self.service_worker = Some(service_worker);
        self
    }
}

impl Default for Config {
    fn default() -> Self {
        Config::new()
    }
}

/// The signature of a mode's function.
pub type ConfigFn = fn(&Ctx) -> Result<Config, ConfigError>;

/// The function that gives what a site's Previews use ([`Site::preview`]).
pub type PreviewFn = fn(&Ctx) -> Result<Preview, ConfigError>;

/// What the site's Previews connect to, given by the function of [`Site::preview`]:
///
/// ```
/// use hermet_config::*;
/// const DB: D1 = D1::binding("DB");
///
/// fn preview(_: &Ctx) -> Result<Preview, ConfigError> {
///     Ok(Preview::new().env(DB, bindings::d1().id("the ID of a database for Previews")))
/// }
/// ```
///
/// It is the difference from the `default` mode, and only what a Preview must not share with production has a place in it.
/// Everything else (the Worker's name, the compatibility date, the build, Durable Objects, Workers AI, Images, the public
/// files) is production's, and writing it here does not compile:
///
/// ```compile_fail
/// use hermet_config::*;
/// const AI: Ai = Ai::binding("AI");
/// let _ = Preview::new().env(AI, bindings::ai());
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    /// Holds what `env` was given, and nothing else
    worker: Worker,
}

impl Default for Preview {
    fn default() -> Self {
        Self::new()
    }
}

impl Preview {
    pub fn new() -> Self {
        Preview {
            worker: Worker::new(""),
        }
    }

    /// A binding or a value of production, for Previews: the same name as in [`Worker::env`], and another database,
    /// namespace, bucket or queue. Every one that production has must be given, so that none is forgotten. A value that may be
    /// the same is written here too.
    pub fn env<N, B: PreviewBindingFor<N>>(mut self, name: N, binding: B) -> Self {
        binding.add(name, &mut self.worker);
        self
    }
}

/// A site's modes: one function for `default`, and one per named mode. What `cloudflare.rs` returns from `pub fn site()`.
///
/// The list of modes and the function each one calls come from this one registration. A mode that is not registered is
/// refused before anything is called, and evaluating a mode calls that mode's function only: there is no shared `match`
/// whose catch-all arm a forgotten or mistyped mode could fall into, and choosing `dev` reads none of `default`'s variables.
pub struct Site {
    default: ConfigFn,
    modes: Vec<(String, ConfigFn)>,
    /// The functions given to [`Site::preview`]. More than one is a mistake, said when they are evaluated
    previews: Vec<PreviewFn>,
}

impl Site {
    /// The site with its `default` mode (used when no mode is chosen).
    pub fn new(default: ConfigFn) -> Self {
        Site {
            default,
            modes: Vec::new(),
            previews: Vec::new(),
        }
    }

    /// What Cloudflare's Worker Previews of the site use in place of production's storage and values ([`Preview`]).
    ///
    /// A Preview is no mode: it is made on the Worker of the `default` mode, and takes the rest of its configuration from
    /// there. The function is called by `hermet check` and by the commands for Previews, and not by a build or a deploy,
    /// so an environment variable that it reads is needed by those alone. `ctx.mode()` is `default` in it.
    ///
    /// A site without D1, KV, R2, queues to send to, Rate Limiting, email and values (`bindings::text`, `bindings::json`)
    /// needs no call.
    pub fn preview(mut self, preview: PreviewFn) -> Self {
        self.previews.push(preview);
        self
    }

    /// Registers a named mode. A name is ASCII letters, digits, `-` and `_`, and does not start with `-` (it is typed as
    /// `--mode <name>` and printed in tab-separated lines; a name such as `--all` could not be told from the runner's flags).
    /// A name of another form, `default`, and a name registered twice are reported by [`Site::mode_names`]
    /// (and so by every evaluation) before any function is called.
    pub fn mode(mut self, name: &str, config: ConfigFn) -> Self {
        self.modes.push((name.to_string(), config));
        self
    }

    /// Every mode name, `default` first, then in registration order. Checks the registration; calls none of the functions,
    /// so it works before any environment variable is set.
    pub fn mode_names(&self) -> Result<Vec<String>, ConfigError> {
        let mut names = vec!["default".to_string()];
        for (name, _) in &self.modes {
            if name.is_empty() {
                return Err(ConfigError::ModesInvalid(
                    "a mode is registered with an empty name".into(),
                ));
            }
            if name.starts_with('-')
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                return Err(ConfigError::ModesInvalid(format!("the mode name {name:?} is not usable: letters, digits, - and _ only, not starting with -")));
            }
            if name == "default" {
                return Err(ConfigError::ModesInvalid("\"default\" is the mode given to Site::new; it cannot be registered again with .mode()".into()));
            }
            if names.contains(name) {
                return Err(ConfigError::ModesInvalid(format!(
                    "the mode \"{name}\" is registered twice"
                )));
            }
            names.push(name.clone());
        }
        Ok(names)
    }

    /// The function of one mode. The registration is checked first; an unregistered mode is `config.mode_unknown`.
    fn function(&self, mode: &str) -> Result<ConfigFn, ConfigError> {
        let known = self.mode_names()?;
        if mode == "default" {
            return Ok(self.default);
        }
        match self.modes.iter().find(|(name, _)| name == mode) {
            Some((_, f)) => Ok(*f),
            None => Err(ConfigError::ModeUnknown {
                mode: mode.to_string(),
                known,
            }),
        }
    }
}

/// One mode's configuration after evaluation and checks. Every output format is written from this.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    /// Private: the name was checked at evaluation and is used in output paths (`.hermet/wrangler/<mode>.json`), so a caller
    /// must not be able to change it afterwards. Read it with [`Resolved::mode`].
    mode: String,
    config: Config,
    worker: Worker,
}

/// Evaluates one mode: the registration and the mode name are checked, then that mode's function runs (and no other),
/// then the result is checked.
pub fn evaluate(ctx: &Ctx, site: &Site) -> Result<Resolved, ConfigError> {
    resolve(ctx.mode(), site.function(ctx.mode())?(ctx)?)
}

/// Checks what a mode's function returned.
fn resolve(mode: &str, mut config: Config) -> Result<Resolved, ConfigError> {
    let worker = config.worker.clone().ok_or_else(|| {
        ConfigError::Invalid(
            "the configuration has no Worker (call .worker(Worker::new(...)))".into(),
        )
    })?;
    // The settings written on the Worker, in the one place the checks and the output read them from
    config.compatibility_date = worker.compatibility_date.clone();
    config.compatibility_flags = worker.compatibility_flags.clone();
    config.observability = worker.observability.clone();
    config.assets = worker.assets.clone();
    if worker.assets_bindings.len() > 1 {
        return Err(ConfigError::Invalid(format!(
            "the assets binding is given twice ({}). A Worker has one",
            worker.assets_bindings.join(", ")
        )));
    }
    config.assets.binding = worker.assets_bindings.first().cloned();
    // A value still holding the sample placeholder (`<your-name>`) is named as such, before the checks of its form
    if is_placeholder(&worker.name) {
        return Err(ConfigError::Placeholder(format!(
            "the Worker name \"{}\" is still a placeholder (<…>)",
            worker.name
        )));
    }
    if !worker_name_ok(&worker.name) {
        return Err(ConfigError::WorkerNameInvalid(format!(
            "the Worker name \"{}\" is not usable. It must start with a lowercase letter or digit, contain only lowercase letters, digits, and -, not end with -, and be at most 63 characters",
            worker.name
        )));
    }
    match &config.compatibility_date {
        None => {
            return Err(ConfigError::CompatibilityDateMissing(
                "compatibility_date is not set".into(),
            ))
        }
        Some(d) if !is_calendar_date(d) => {
            return Err(ConfigError::CompatibilityDateInvalid(format!(
                "compatibility_date \"{d}\" is not a date (YYYY-MM-DD)"
            )))
        }
        // Both are YYYY-MM-DD by now, and such dates compare as strings
        Some(d) if d.as_str() < MIN_COMPATIBILITY_DATE => {
            return Err(ConfigError::CompatibilityDateOld(format!(
                "compatibility_date is too old ({d}). Use {MIN_COMPATIBILITY_DATE} or later"
            )))
        }
        Some(_) => {}
    }
    // A storage binding written without its ID or name: said as what is missing, not as an empty value
    if let Some(missing) = worker.not_given.first() {
        return Err(ConfigError::Invalid(missing.clone()));
    }
    if let Some(misuse) = worker.trigger_misuse.first() {
        return Err(ConfigError::Invalid(misuse.clone()));
    }
    // The queues the Worker receives from. The name is the site's own and becomes a Rust constant, as a binding's does
    for c in &worker.consumers {
        let name = c.consumer;
        let mut chars = name.chars();
        let first_ok = chars
            .next()
            .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_');
        if !first_ok || !chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
            let what = if is_placeholder(name) {
                "is still a placeholder (<…>)"
            } else {
                "is not usable: a letter or _ first, then letters, digits and _"
            };
            return Err(ConfigError::Invalid(format!(
                "the consumer name {name:?} {what}"
            )));
        }
        // The manifest names a consumer by its constant alone, and these five cannot be a Rust identifier in any spelling
        if ["_", "self", "Self", "crate", "super"].contains(&name) {
            return Err(ConfigError::Invalid(format!(
                "the consumer name {name:?} cannot be a Rust constant. Use another name"
            )));
        }
        let Some(queue) = &c.queue else {
            return Err(ConfigError::Invalid(format!("the queue of the consumer {name} is not given: add .name(…) to triggers::queue({name})")));
        };
        for (what, value) in std::iter::once(("queue", queue.as_str())).chain(
            c.dead_letter_queue
                .as_deref()
                .map(|d| ("dead letter queue", d)),
        ) {
            if value.trim().is_empty() {
                return Err(ConfigError::Invalid(format!(
                    "the {what} of the consumer {name} is empty"
                )));
            }
            if is_placeholder(value) {
                return Err(ConfigError::Placeholder(format!(
                    "the {what} of the consumer {name} (\"{value}\") is still a placeholder (<…>)"
                )));
            }
            if value.trim() != value {
                return Err(ConfigError::Invalid(format!(
                    "the {what} of the consumer {name} ({value:?}) starts or ends with whitespace"
                )));
            }
        }
        if c.dead_letter_queue.as_deref() == Some(queue.as_str()) {
            return Err(ConfigError::Invalid(format!("the dead letter queue of the consumer {name} is its own queue ({queue}): a message that failed its last retry would be delivered again without end. Name another queue")));
        }
        // Cloudflare's limits; anything else would only show as an API error, after the Worker was uploaded
        if c.max_batch_size.is_some_and(|n| !(1..=100).contains(&n)) {
            return Err(ConfigError::Invalid(format!(
                "max_batch_size of the consumer {name} is {}. Cloudflare takes 1 to 100",
                c.max_batch_size.unwrap_or_default()
            )));
        }
        if c.max_batch_timeout.is_some_and(|n| n > 60) {
            return Err(ConfigError::Invalid(format!(
                "max_batch_timeout of the consumer {name} is {} seconds. Cloudflare takes 0 to 60",
                c.max_batch_timeout.unwrap_or_default()
            )));
        }
        if c.max_retries.is_some_and(|n| n > 100) {
            return Err(ConfigError::Invalid(format!(
                "max_retries of the consumer {name} is {}. Cloudflare takes 0 to 100",
                c.max_retries.unwrap_or_default()
            )));
        }
        if c.max_concurrency.is_some_and(|n| !(1..=250).contains(&n)) {
            return Err(ConfigError::Invalid(format!(
                "max_concurrency of the consumer {name} is {}. Cloudflare takes 1 to 250",
                c.max_concurrency.unwrap_or_default()
            )));
        }
        if c.retry_delay.is_some_and(|n| n > 86_400) {
            return Err(ConfigError::Invalid(format!("retry_delay of the consumer {name} is {} seconds. Cloudflare takes 0 to 86400 (one day)", c.retry_delay.unwrap_or_default())));
        }
    }
    for (i, c) in worker.consumers.iter().enumerate() {
        if worker.consumers[..i]
            .iter()
            .any(|before| before.consumer == c.consumer)
        {
            return Err(ConfigError::Invalid(format!(
                "the consumer name {} is used twice",
                c.consumer
            )));
        }
        if let Some(before) = worker.consumers[..i]
            .iter()
            .find(|before| before.queue == c.queue)
        {
            return Err(ConfigError::Invalid(format!("the consumers {} and {} name the same queue ({}). A Worker receives from a queue once", before.consumer, c.consumer, c.queue.as_deref().unwrap_or_default())));
        }
    }
    // A ring of dead letter queues among the consumers declared here: the dead letter queue of one is the queue of
    // the next, and the last one's is the queue of the first. Each queue has one consumer (checked above), so there
    // is one path to follow from each consumer, and it is at most as long as the list
    for start in &worker.consumers {
        let mut path = vec![start];
        while let Some(next) = path
            .last()
            .and_then(|c| c.dead_letter_queue.as_deref())
            .and_then(|dlq| {
                worker
                    .consumers
                    .iter()
                    .find(|c| c.queue.as_deref() == Some(dlq))
            })
        {
            if next.consumer == start.consumer {
                let names = path
                    .iter()
                    .map(|c| c.consumer)
                    .collect::<Vec<_>>()
                    .join(", ");
                let queues = path
                    .iter()
                    .chain(std::iter::once(&start))
                    .map(|c| c.queue.as_deref().unwrap_or_default())
                    .collect::<Vec<_>>()
                    .join(" → ");
                return Err(ConfigError::Invalid(format!("the dead letter queues of the consumers {names} form a ring ({queues}): a message that failed its last retry in each of them would be delivered again without end. Name another queue")));
            }
            if path.iter().any(|c| c.consumer == next.consumer)
                || path.len() >= worker.consumers.len()
            {
                break; // a ring further on, which the pass that starts inside it reports
            }
            path.push(next);
        }
    }
    // The queues the Worker stops receiving from
    for (i, queue) in worker.detached.iter().enumerate() {
        if queue.trim().is_empty() {
            return Err(ConfigError::Invalid(
                "the queue of triggers::queue_detached(…) is empty".to_string(),
            ));
        }
        if is_placeholder(queue) {
            return Err(ConfigError::Placeholder(format!(
                "the queue of triggers::queue_detached(\"{queue}\") is still a placeholder (<…>)"
            )));
        }
        if queue.trim() != queue {
            return Err(ConfigError::Invalid(format!(
                "the queue of triggers::queue_detached({queue:?}) starts or ends with whitespace"
            )));
        }
        if worker.detached[..i].contains(queue) {
            return Err(ConfigError::Invalid(format!(
                "triggers::queue_detached({queue:?}) is written twice"
            )));
        }
        if let Some(c) = worker
            .consumers
            .iter()
            .find(|c| c.queue.as_deref() == Some(queue.as_str()))
        {
            return Err(ConfigError::Invalid(format!("the queue {queue} is both received from (the consumer {}) and detached (triggers::queue_detached). Keep one of the two", c.consumer)));
        }
    }
    // The Durable Object classes. A class's name is the name of a Rust type and a key of the Worker's exports, beside
    // the Gate (`default`) and the Shared Renderer
    for (i, class) in worker.classes.iter().enumerate() {
        let name = class.class.as_str();
        if is_placeholder(name) {
            return Err(ConfigError::Placeholder(format!(
                "the class name \"{name}\" in Worker::exports is still a placeholder (<…>)"
            )));
        }
        let mut chars = name.chars();
        let first_ok = chars
            .next()
            .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_');
        if !first_ok || !chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
            return Err(ConfigError::Invalid(format!("the class name {name:?} in Worker::exports is not usable: a letter or _ first, then letters, digits and _ (the name of the Rust type with #[durable_object])")));
        }
        if name == "default" || name == "SharedRenderer" {
            return Err(ConfigError::Invalid(format!("the class name {name} in Worker::exports is an entry point of Hermet's (the Gate is the default export, and the Shared Renderer is SharedRenderer). Give the class another name")));
        }
        if is_websocket_class(name) {
            return Err(ConfigError::Invalid(format!("the class name {name} in Worker::exports is a class of Hermet's (the site's WebSocket routes run on it). Worker::websockets(…) declares it; give a class of the site's another name")));
        }
        if worker.classes[..i]
            .iter()
            .any(|before| before.class == class.class)
        {
            return Err(ConfigError::Invalid(format!(
                "the class {name} is declared twice in Worker::exports"
            )));
        }
        match [class.storage.is_some(), class.renamed_to.is_some(), class.deleted].iter().filter(|said| **said).count() {
            0 => {
                return Err(ConfigError::Invalid(format!(
                    "exports::durable_object({name:?}) says neither where the class keeps its data nor what became of it: add .storage(\"sqlite\") for a class the Worker exports, or .renamed_to(…) or .deleted() for one it no longer exports"
                )))
            }
            1 => {}
            _ => {
                return Err(ConfigError::Invalid(format!(
                    "exports::durable_object({name:?}) has more than one of .storage(…), .renamed_to(…) and .deleted(). A class the Worker exports has a storage, and one that was renamed or deleted has that alone"
                )))
            }
        }
        if let Some(storage) = class
            .storage
            .as_deref()
            .filter(|s| !OBJECT_STORAGE.contains(s))
        {
            return Err(ConfigError::Invalid(format!(
                "the storage of the class {name} is \"{storage}\". It must be one of: {}",
                OBJECT_STORAGE.join(", ")
            )));
        }
        if let Some(to) = &class.renamed_to {
            if to == name {
                return Err(ConfigError::Invalid(format!(
                    "the class {name} is renamed to itself"
                )));
            }
            if is_websocket_class(to) {
                return Err(ConfigError::Invalid(format!("the class {name} is renamed to {to}, a class of Hermet's (the site's WebSocket routes run on it). Give the class another name")));
            }
            // Cloudflare's rule: the new name is in the same list, as a class the Worker exports
            if !worker
                .classes
                .iter()
                .any(|c| &c.class == to && c.storage.is_some())
            {
                return Err(ConfigError::Invalid(format!("the class {name} is renamed to {to}, which Worker::exports does not declare with a storage: add exports::durable_object({to:?}).storage(…) to the list")));
            }
        }
    }
    // Cloudflare takes one Workers AI binding and one Images binding per Worker (`ai` and `images` are tables in Wrangler's
    // configuration, not lists)
    for (kind, what, does) in [
        (Storage::Ai, "Workers AI", "calls every model"),
        (Storage::Images, "Cloudflare Images", "resizes every image"),
    ] {
        let names: Vec<&str> = worker
            .storage
            .iter()
            .filter(|(_, storage)| *storage == kind)
            .map(|(binding, _)| *binding)
            .collect();
        if names.len() > 1 {
            return Err(ConfigError::Invalid(format!(
                "the {what} binding is given twice ({}). A Worker has one, and it {does}",
                names.join(", ")
            )));
        }
    }
    // The two ways to restrict where an email binding sends are a choice: one address, or a list
    for (binding, storage) in &worker.storage {
        if let Storage::Email(e) = storage {
            if e.destination_address.is_some() && !e.allowed_destination_addresses.is_empty() {
                return Err(ConfigError::Invalid(format!(
                    "{binding} sets both destination_address and allowed_destination_addresses. Use one: destination_address for a single recipient, allowed_destination_addresses for a list"
                )));
            }
        }
    }
    // A Rate Limiting binding: Cloudflare takes a positive whole number as the namespace, a limit of at least 1, and a
    // period of 10 or 60 seconds. Anything else would only show as an API error after the build
    for (binding, storage) in &worker.storage {
        if let Storage::RateLimit(r) = storage {
            let n = r.namespace.as_str();
            // An empty value, the placeholder and a value with whitespace at its ends are passed over here: the loop
            // below refuses each of them, for every kind of binding, with its own message
            if !n.trim().is_empty()
                && !is_placeholder(n)
                && n.trim() == n
                && !(n.bytes().all(|b| b.is_ascii_digit()) && !n.starts_with('0'))
            {
                return Err(ConfigError::Invalid(format!(
                    "the namespace of {binding} ({n:?}) is not a positive whole number (\"1001\")"
                )));
            }
            if r.limit == 0 {
                return Err(ConfigError::Invalid(format!(
                    "the limit of {binding} is 0: no call would pass. Give a limit of 1 or more"
                )));
            }
            if r.period != 10 && r.period != 60 {
                return Err(ConfigError::Invalid(format!(
                    "the period of {binding} is {} seconds. Cloudflare takes 10 or 60",
                    r.period
                )));
            }
        }
    }
    // What each binding connects to. Left empty or as the placeholder, the mistake would only show as an API error after the build
    for (binding, storage) in &worker.storage {
        let values: Vec<(&str, &str)> = match storage {
            Storage::D1(db) => std::iter::once(("database ID", db.id.as_str()))
                .chain(db.name.as_deref().map(|n| ("database name", n)))
                .collect(),
            Storage::Kv(ns) => vec![("namespace ID", ns.id.as_str())],
            Storage::R2(b) => std::iter::once(("bucket name", b.name.as_str()))
                .chain(b.jurisdiction.as_deref().map(|j| ("jurisdiction", j)))
                .collect(),
            Storage::Email(e) => (e
                .destination_address
                .as_deref()
                .map(|a| ("destination address", a))
                .into_iter())
            .chain(
                e.allowed_destination_addresses
                    .iter()
                    .map(|a| ("allowed destination address", a.as_str())),
            )
            .chain(
                e.allowed_sender_addresses
                    .iter()
                    .map(|a| ("allowed sender address", a.as_str())),
            )
            .collect(),
            Storage::RateLimit(r) => vec![("namespace", r.namespace.as_str())],
            Storage::Queue(q) => vec![("queue", q.queue.as_str())],
            Storage::DurableObject(o) => vec![("class", o.export_name.as_str())],
            Storage::Ai | Storage::Images => vec![],
        };
        for (what, value) in values {
            if value.trim().is_empty() {
                return Err(ConfigError::Invalid(format!(
                    "the {what} of {binding} is empty"
                )));
            }
            if is_placeholder(value) {
                return Err(ConfigError::Placeholder(format!(
                    "the {what} of {binding} (\"{value}\") is still a placeholder (<…>)"
                )));
            }
            if value.trim() != value {
                return Err(ConfigError::Invalid(format!(
                    "the {what} of {binding} ({value:?}) starts or ends with whitespace"
                )));
            }
            // An address restricts where mail goes or comes from: one that is not an address would restrict nothing Cloudflare can match
            if matches!(storage, Storage::Email(_)) && !is_address(value) {
                return Err(ConfigError::Invalid(format!("the {what} of {binding} ({value:?}) is not an email address (name@example.com, without a display name)")));
            }
        }
    }
    // A Durable Object binding reaches a class the Worker exports: one declared with a storage in this mode. Cloudflare
    // refuses the upload otherwise, and a class cannot be deleted while a binding names it
    for (binding, storage) in &worker.storage {
        let Storage::DurableObject(o) = storage else {
            continue;
        };
        let class = o.export_name.as_str();
        if is_websocket_class(class) {
            return Err(ConfigError::Invalid(format!("the binding {binding} names the class {class}, a class of Hermet's (the site's WebSocket routes run on it). Only Hermet calls it: take the binding out")));
        }
        match worker.classes.iter().find(|c| c.class == class) {
            Some(c) if c.storage.is_some() => {}
            Some(c) if c.deleted => {
                return Err(ConfigError::Invalid(format!("the binding {binding} names the class {class}, which Worker::exports declares deleted. Take the binding out as well: a class is not deleted while a binding names it")))
            }
            Some(c) => {
                return Err(ConfigError::Invalid(format!("the binding {binding} names the class {class}, which is renamed to {}. Name the new class in .export_name(…)", c.renamed_to.as_deref().unwrap_or_default())))
            }
            None => {
                return Err(ConfigError::Invalid(format!(
                    "the binding {binding} names the class {class}, which Worker::exports does not declare: add .exports([exports::durable_object({class:?}).storage(\"sqlite\")]) to the Worker"
                )))
            }
        }
    }
    if let BuildKind::WorkerBuild(w) = &config.build.0 {
        // A feature name goes into the build command, which is started without a shell and split at spaces
        // and it must not start with -, or the command could not tell it from an option (`--features --release`)
        if let Some(bad) = w.features.iter().find(|f| {
            f.is_empty()
                || f.starts_with('-')
                || !f
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'/')
        }) {
            return Err(ConfigError::Invalid(format!("the build feature {bad:?} is not usable: letters, digits, _, - and / only, not starting with -")));
        }
    }
    // Binding names (vars, storage, the assets binding) are how the Worker's code reaches them (`env.NAME`), and storage
    // names become Rust constants: a letter or _ first, then letters, digits and _
    let binding_names = worker
        .vars
        .iter()
        .map(|(n, _)| n.as_str())
        .chain(worker.storage.iter().map(|(n, _)| *n))
        .chain(config.assets.binding.as_deref());
    for name in binding_names {
        let mut chars = name.chars();
        let first_ok = chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
        if !first_ok || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
            let what = if is_placeholder(name) {
                "is still a placeholder (<…>)"
            } else {
                "is not usable: a letter or _ first, then letters, digits and _"
            };
            return Err(ConfigError::Invalid(format!(
                "the binding name {name:?} {what}"
            )));
        }
    }
    // A JSON object with a key twice would lose one of the two values on the way to the Worker
    for (what, json) in worker
        .vars
        .iter()
        .filter_map(|(n, v)| match v {
            Var::Json(j) => Some((format!("the env entry {n}"), j)),
            Var::Text(_) => None,
        })
        .chain(
            config
                .observability
                .iter()
                .map(|j| ("observability".to_string(), j)),
        )
    {
        if let Some(key) = json.repeated_key() {
            return Err(ConfigError::Invalid(format!(
                "{what} has the key {key:?} twice in one JSON object"
            )));
        }
        if json.has_non_finite() {
            return Err(ConfigError::Invalid(format!("{what} contains a number that is not finite (NaN or an infinity), which JSON cannot represent")));
        }
    }
    // List entries the configuration is built from: not empty, no whitespace at the ends
    let entries = config
        .compatibility_flags
        .iter()
        .map(|f| ("a compatibility flag", f.as_str()))
        .chain(
            worker
                .crons
                .iter()
                .map(|c| ("a cron expression", c.as_str())),
        );
    for (what, value) in entries {
        if value.trim().is_empty() {
            return Err(ConfigError::Invalid(format!("{what} is empty")));
        }
        if value.trim() != value {
            return Err(ConfigError::Invalid(format!(
                "{what} ({value:?}) starts or ends with whitespace"
            )));
        }
    }
    // Custom domains: host names only. A scheme, a path, a port or a `*` would be a route (`triggers::fetch`)
    for (i, domain) in worker.domains.iter().enumerate() {
        if is_placeholder(domain) {
            return Err(ConfigError::Placeholder(format!(
                "the domain \"{domain}\" is still a placeholder (<…>)"
            )));
        }
        if !host_name_ok(domain) {
            return Err(ConfigError::Invalid(format!(
                "the domain {domain:?} is not a host name. Write the name alone, in lower case (\"shop.example.com\"): no https://, no path, no port and no *"
            )));
        }
        if worker.domains[..i].contains(domain) {
            return Err(ConfigError::Invalid(format!(
                "the domain {domain:?} is listed twice"
            )));
        }
    }
    // The domains for Previews: host names too, each with one use
    let detached = &worker.preview_domains_detached;
    for (call, domain) in worker
        .preview_domain
        .iter()
        .map(|d| ("preview_domain", d))
        .chain(detached.iter().map(|d| ("preview_domain_detached", d)))
    {
        if is_placeholder(domain) {
            return Err(ConfigError::Placeholder(format!(
                "the domain of Worker::{call}(\"{domain}\") is still a placeholder (<…>)"
            )));
        }
        if !host_name_ok(domain) {
            return Err(ConfigError::Invalid(format!(
                "the domain of Worker::{call}({domain:?}) is not a host name. Write the name alone, in lower case (\"preview.example.com\"): no https://, no path, no port and no *"
            )));
        }
        if worker.domains.contains(domain) {
            return Err(ConfigError::Invalid(format!("{domain} is named in Worker::domains, for production, and in Worker::{call}, for Previews alone. Keep one of the two")));
        }
    }
    for (i, domain) in detached.iter().enumerate() {
        if detached[..i].contains(domain) {
            return Err(ConfigError::Invalid(format!(
                "Worker::preview_domain_detached({domain:?}) is written twice"
            )));
        }
        if worker.preview_domain.as_ref() == Some(domain) {
            return Err(ConfigError::Invalid(format!("the domain {domain} is both added (Worker::preview_domain) and removed (Worker::preview_domain_detached). Keep one of the two")));
        }
    }
    // Routes: a host name and a path. The whole host is a custom domain's (`Worker::domains`)
    for (i, pattern) in worker.routes.iter().enumerate() {
        if is_placeholder(pattern) {
            return Err(ConfigError::Placeholder(format!(
                "the route \"{pattern}\" is still a placeholder (<…>)"
            )));
        }
        if let Some(problem) = route_problem(pattern) {
            return Err(ConfigError::Invalid(format!(
                "the route {pattern:?} {problem}"
            )));
        }
        if worker.routes[..i].contains(pattern) {
            return Err(ConfigError::Invalid(format!(
                "the route {pattern:?} is listed twice"
            )));
        }
    }
    for (i, pattern) in worker.routes_detached.iter().enumerate() {
        if is_placeholder(pattern) {
            return Err(ConfigError::Placeholder(format!(
                "the route of triggers::fetch_detached(\"{pattern}\") is still a placeholder (<…>)"
            )));
        }
        if let Some(problem) = route_problem(pattern) {
            return Err(ConfigError::Invalid(format!(
                "the route of triggers::fetch_detached({pattern:?}) {problem}"
            )));
        }
        if worker.routes_detached[..i].contains(pattern) {
            return Err(ConfigError::Invalid(format!(
                "triggers::fetch_detached({pattern:?}) is written twice"
            )));
        }
        if worker.routes.contains(pattern) {
            return Err(ConfigError::Invalid(format!("the route {pattern} is both added (triggers::fetch) and removed (triggers::fetch_detached). Keep one of the two")));
        }
    }
    // A host with no route shares nothing: a mistyped name, or a route that is gone
    for (i, host) in worker.shared_session_hosts.iter().enumerate() {
        if !worker
            .routes
            .iter()
            .any(|r| r.split('/').next() == Some(host.as_str()))
        {
            return Err(ConfigError::Invalid(format!("Worker::shared_session_hosts names {host:?}, which is not the host of a route (triggers::fetch). Write the host name of a route alone (\"example.com\"), or take it out")));
        }
        if worker.shared_session_hosts[..i].contains(host) {
            return Err(ConfigError::Invalid(format!(
                "Worker::shared_session_hosts names {host:?} twice"
            )));
        }
    }
    // The public origin: https:// and a host name, nothing else. It is written into every page as it is
    if let Some(origin) = &config.public_origin {
        if is_placeholder(origin) {
            return Err(ConfigError::Placeholder(format!(
                "the public origin \"{origin}\" is still a placeholder (<…>)"
            )));
        }
        let Some(host) = origin
            .strip_prefix("https://")
            .filter(|host| host_name_ok(host))
        else {
            return Err(ConfigError::Invalid(format!(
                "the public origin {origin:?} is not https:// and a host name. Write the origin alone, in lower case (\"https://shop.example.com\"): no path, no port and no / at the end"
            )));
        };
        // The hosts of its routes count beside its domains: the pages under a route are at that host
        let hosts = || {
            worker
                .domains
                .iter()
                .map(String::as_str)
                .chain(worker.routes.iter().filter_map(|r| r.split('/').next()))
        };
        if hosts().next().is_some() && !hosts().any(|h| h == host) {
            let (what, listed) = if worker.routes.is_empty() {
                ("domains", worker.domains.clone())
            } else {
                (
                    "domains and routes",
                    worker
                        .domains
                        .iter()
                        .chain(&worker.routes)
                        .cloned()
                        .collect(),
                )
            };
            return Err(ConfigError::Invalid(format!(
                "the public origin {origin:?} is not one of the Worker's {what} ({}). The pages would name an address this Worker is not published at",
                listed.join(", ")
            )));
        }
    }
    // The base path: written into every URL of the site as it is, and the routes bring the requests under it
    if let Some(base) = &config.base_path {
        if is_placeholder(base) {
            return Err(ConfigError::Placeholder(format!(
                "the base path \"{base}\" is still a placeholder (<…>)"
            )));
        }
        if base.is_empty() || base == "/" {
            return Err(ConfigError::Invalid(format!("the base path {base:?} is the root of the host, where a site is without Config::base_path. Take the call out")));
        }
        if !base_path_ok(base) {
            return Err(ConfigError::Invalid(format!("the base path {base:?} is not a path a site can be placed under. Write it with / at the start and none at the end (\"/blog\", \"/products/blog\"), in letters, digits, -, _, . and ~")));
        }
        if base.split('/').nth(1) == Some("cdn-cgi") {
            return Err(ConfigError::Invalid(format!("the base path {base:?} is under /cdn-cgi/, which Cloudflare answers itself on every host")));
        }
        if let Some(route) = worker.routes.iter().find(|r| {
            r.find('/')
                .and_then(|at| r[at..].strip_prefix(base.as_str()))
                .is_none_or(|rest| !rest.starts_with('/'))
        }) {
            let host = route.split('/').next().unwrap_or_default();
            return Err(ConfigError::Invalid(format!("the route {route:?} is not under the base path {base:?}, so the site would answer its requests with 404. Write \"{host}{base}/*\"")));
        }
    }
    // The Service Worker: its scope is written into /sw.js and into every page, and what it stores is what static generation wrote
    if let Some(service_worker) = &config.service_worker {
        if let Some(scope) = service_worker.scope_path() {
            if is_placeholder(scope) {
                return Err(ConfigError::Placeholder(format!(
                    "the Service Worker's scope \"{scope}\" is still a placeholder (<…>)"
                )));
            }
            if !scope_ok(scope) {
                return Err(ConfigError::Invalid(format!(
                    "the Service Worker's scope {scope:?} is not a folder of the site. Write \"/\" for the whole site, or a path that starts and ends with / (\"/guide/\")"
                )));
            }
            if config.build != Build::prerender() {
                return Err(ConfigError::Invalid(
                    "the site has a Service Worker (Config::service_worker) and its build is not static generation. The Service Worker stores the pages generated at build time: use Build::prerender()".to_string(),
                ));
            }
        } else if config.build != Build::prerender() {
            return Err(ConfigError::Invalid(
                "the site removes its Service Worker (ServiceWorker::removed) and its build is not static generation. /sw.js is written by static generation: use Build::prerender()".to_string(),
            ));
        }
    }
    // The account ID goes into the API path: the same rule as today's deploy.account_id_invalid (alphanumeric only)
    if let Some(account) = config
        .account_id
        .as_deref()
        .filter(|a| !a.trim().is_empty() && !is_placeholder(a))
    {
        if !account.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(ConfigError::AccountIdInvalid(format!("account_id ({account:?}) must be a string of alphanumeric characters (the Cloudflare account ID)")));
        }
    }
    // The settings beside the Worker: the same rule as storage values (not empty, not the placeholder, no whitespace at the ends)
    let mut settings: Vec<(&str, &str)> = Vec::new();
    if let Some(account) = &config.account_id {
        settings.push(("account_id", account));
    }
    for (what, value) in [
        ("the assets binding", &config.assets.binding),
        ("assets html_handling", &config.assets.html_handling),
        (
            "assets not_found_handling",
            &config.assets.not_found_handling,
        ),
    ] {
        if let Some(v) = value {
            settings.push((what, v));
        }
    }
    for (what, value) in settings {
        if value.trim().is_empty() {
            return Err(ConfigError::Invalid(format!("{what} is empty")));
        }
        if is_placeholder(value) {
            return Err(ConfigError::Placeholder(format!(
                "{what} (\"{value}\") is still a placeholder (<…>)"
            )));
        }
        if value.trim() != value {
            return Err(ConfigError::Invalid(format!(
                "{what} ({value:?}) starts or ends with whitespace"
            )));
        }
    }
    for (what, value, allowed) in [
        (
            "assets html_handling",
            &config.assets.html_handling,
            &[
                "auto-trailing-slash",
                "force-trailing-slash",
                "drop-trailing-slash",
                "none",
            ][..],
        ),
        (
            "assets not_found_handling",
            &config.assets.not_found_handling,
            &["single-page-application", "404-page", "none"][..],
        ),
    ] {
        if let Some(v) = value.as_deref().filter(|v| !allowed.contains(v)) {
            return Err(ConfigError::Invalid(format!(
                "{what} is \"{v}\". It must be one of: {}",
                allowed.join(", ")
            )));
        }
    }
    if let Some(observability) = &config.observability {
        if !matches!(observability, Json::Obj(_)) {
            return Err(ConfigError::Invalid(
                "observability must be a JSON object (Json::obj([...]))".into(),
            ));
        }
    }
    if let Some(CpuLimit::Ms(ms)) = worker.cpu_limit {
        if !(1..=MAX_CPU_MS).contains(&ms) {
            return Err(ConfigError::Invalid(format!("Worker::cpu_ms is {ms}. It must be from 1 to {MAX_CPU_MS} (milliseconds). For Cloudflare's default, write .cpu_ms_default()")));
        }
    }
    // Binding names: vars, storage, and the assets binding share one namespace in the Worker, with the one Hermet adds
    if worker
        .vars
        .iter()
        .map(|(n, _)| n.as_str())
        .chain(worker.storage.iter().map(|(n, _)| *n))
        .chain(config.assets.binding.as_deref())
        .any(|n| n == WORKER_VERSION_BINDING)
    {
        return Err(ConfigError::Invalid(format!("the binding name {WORKER_VERSION_BINDING} is Hermet's own (the Worker reads its version from it). Use another name")));
    }
    if let Some(name) = worker
        .vars
        .iter()
        .map(|(n, _)| n.as_str())
        .chain(worker.storage.iter().map(|(n, _)| *n))
        .chain(config.assets.binding.as_deref())
        .find(|n| n.starts_with(SESSION_KEY_PREFIX))
    {
        return Err(ConfigError::Invalid(format!("the binding name {name} is Hermet's own (a session key: a secret that `hermet deploy` makes, never a value in this file). Use another name")));
    }
    if let Some(name) = worker
        .vars
        .iter()
        .map(|(n, _)| n.as_str())
        .chain(worker.storage.iter().map(|(n, _)| *n))
        .chain(config.assets.binding.as_deref())
        .find(|n| WEBSOCKET_OBJECTS.iter().any(|(binding, _)| binding == n))
    {
        return Err(ConfigError::Invalid(format!("the binding name {name} is Hermet's own (it reaches a class the site's WebSocket routes run on). Use another name")));
    }
    if worker
        .vars
        .iter()
        .map(|(n, _)| n.as_str())
        .chain(worker.storage.iter().map(|(n, _)| *n))
        .chain(config.assets.binding.as_deref())
        .any(|n| n == WEBSOCKET_STATE_BINDING)
    {
        return Err(ConfigError::Invalid(format!("the binding name {WEBSOCKET_STATE_BINDING} is Hermet's own (it says which state the site's WebSocket routes are in). Use another name")));
    }
    // The record of revocations is the class the WebSocket routes run on: a mode that keeps the routes' classes
    // cannot delete it
    if worker.revocation_record == Some(RevocationRecord::DeleteData) {
        if let Some(state) = worker.websockets.filter(|state| state.exports_classes()) {
            return Err(ConfigError::Invalid(format!(
                "Worker::revocation_record(RevocationRecord::DeleteData) deletes the record of each user's revocations, and the mode's WebSocket routes keep that class (Worker::websockets(WebSockets::{state:?})): the routes run on it. Take the revocation_record line out; the record goes with the routes' data (WebSockets::DeleteData)"
            )));
        }
    }
    let mut names: Vec<&str> = worker
        .vars
        .iter()
        .map(|(n, _)| n.as_str())
        .chain(worker.storage.iter().map(|(n, _)| *n))
        .chain(config.assets.binding.as_deref())
        .collect();
    names.sort_unstable();
    if let Some(dup) = names.windows(2).find(|w| w[0] == w[1]) {
        return Err(ConfigError::Invalid(format!(
            "the binding name {} is used twice",
            dup[0]
        )));
    }
    // A consumer's name and a binding's name become constants side by side (`hermet::bindings!()`)
    if let Some(c) = worker
        .consumers
        .iter()
        .find(|c| names.contains(&c.consumer))
    {
        return Err(ConfigError::Invalid(format!("{} names both a binding and a consumer. Give the consumer another name: the site's code gets one constant for each", c.consumer)));
    }
    Ok(Resolved {
        mode: mode.to_string(),
        config,
        worker,
    })
}

/// Whether `value` has the form of one bare email address: something before one `@`, a host with a dot after it, and no
/// whitespace, angle brackets, commas or control characters (so no display name and no list).
fn is_address(value: &str) -> bool {
    let Some((local, host)) = value.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !host.contains('@')
        && host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && !value.chars().any(|c| {
            c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | ',' | ';' | '"')
        })
}

/// The same rule as today's path (`hermet_build::target::worker_name_problem`): the name is a workers.dev host name and
/// goes into the API path.
fn worker_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 63
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-')
}

/// A host name as a custom domain takes it: two or more labels of lower-case ASCII letters, digits and `-` (not at a
/// label's ends), 253 characters at most, and a last label that is not all digits (so not an IPv4 address). A name in
/// another script is written in its `xn--` form.
fn host_name_ok(name: &str) -> bool {
    let label_ok = |l: &str| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    };
    let last_is_number = name
        .rsplit('.')
        .next()
        .is_some_and(|l| l.bytes().all(|b| b.is_ascii_digit()));
    name.len() <= 253
        && name.split('.').count() >= 2
        && name.split('.').all(label_ok)
        && !last_is_number
}

/// Why a pattern is not a route [`triggers::fetch`] takes, in words that follow it; `None` when it is one: a host name
/// and a path, whose only wildcard is one `*` at the end. Cloudflare refuses any other wildcard and a query string too
/// (seen on its API, 2026-12-30).
fn route_problem(pattern: &str) -> Option<&'static str> {
    const SHAPE: &str = "is not a host name and a path. Write both, the host in lower case (\"example.com/api/*\"): no https://, no port, no * in the host and no ? or #";
    let Some((host, path)) = pattern.split_once('/') else {
        return Some(if host_name_ok(pattern) {
            "has no path. For a whole host, use Worker::domains"
        } else {
            SHAPE
        });
    };
    if !host_name_ok(host)
        || !path
            .bytes()
            .all(|b| b.is_ascii_graphic() && !b"?#\"<>\\^`{|}".contains(&b))
    {
        return Some(SHAPE);
    }
    match path.strip_suffix('*').unwrap_or(path) {
        rest if rest.contains('*') => {
            Some("has a * that is not at the end of the path, and Cloudflare takes one only there")
        }
        "" if !path.is_empty() => {
            Some("is every path of the host. For a whole host, use Worker::domains")
        }
        _ => None,
    }
}

/// Whether a path has the form of a base path ([`Config::base_path`]). The same rule as `hermet_syntax::base_path::check`.
fn base_path_ok(base: &str) -> bool {
    base.strip_prefix('/').is_some_and(|rest| {
        rest.split('/').all(|segment| {
            !matches!(segment, "" | "." | "..")
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.~".contains(&b))
        })
    })
}

/// Still the sample placeholder (a spot to replace, such as `<your-name>`). The same test as today's `deploy.placeholder`.
fn is_placeholder(value: &str) -> bool {
    value.contains('<') && value.contains('>')
}

/// `YYYY-MM-DD` with ASCII digits, and a day that exists (month 1 to 12, the month's length, leap years).
fn is_calendar_date(date: &str) -> bool {
    let b = date.as_bytes();
    if b.len() != 10
        || b[4] != b'-'
        || b[7] != b'-'
        || !b
            .iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
    {
        return false;
    }
    let num = |range: std::ops::Range<usize>| date[range].parse::<u32>().unwrap_or(0);
    let (year, month, day) = (num(0..4), num(5..7), num(8..10));
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&day)
}

/// The configuration of the site's Previews: `production` (the `default` mode, evaluated), with what [`Site::preview`] gives
/// in the place of its storage and values, and without what starts or publishes production (domains, routes, schedules,
/// queues it receives from). `Err` when something is missing or connects to what production uses.
pub fn evaluate_preview(
    ctx: &Ctx,
    site: &Site,
    production: &Resolved,
) -> Result<Resolved, ConfigError> {
    let given = match site.previews.as_slice() {
        [] => Preview::new(),
        [preview] => preview(ctx)?,
        _ => {
            return Err(ConfigError::PreviewInvalid(
                "Site::preview is called twice. A site has one configuration for its Previews"
                    .to_string(),
            ))
        }
    };
    let mut config = production.config.clone();
    config.worker = Some(preview_worker(
        &production.worker,
        given.worker,
        site.previews.is_empty(),
    )?);
    let preview = resolve(production.mode(), config)?;
    let shared = shared_with_production(&production.worker, &preview.worker);
    if !shared.is_empty() {
        return Err(ConfigError::PreviewInvalid(format!(
            "{}. A Preview would read and write what production uses: give it one of its own",
            shared.join("; ")
        )));
    }
    Ok(preview)
}

/// Production's Worker with the bindings and values of its Previews. Every name that is missing is said at once.
fn preview_worker(
    production: &Worker,
    given: Worker,
    undeclared: bool,
) -> Result<Worker, ConfigError> {
    // These hold no data of production: a Preview has objects of its own, and the other two are calls
    let taken = |storage: &Storage| {
        matches!(
            storage,
            Storage::DurableObject(_) | Storage::Ai | Storage::Images
        )
    };
    let missing: Vec<String> = production
        .storage
        .iter()
        .filter(|(name, storage)| !taken(storage) && !given.storage.iter().any(|(n, _)| n == name))
        .map(|(name, storage)| format!("{name} ({})", kind_words(storage)))
        .chain(
            production
                .vars
                .iter()
                .filter(|(name, _)| !given.vars.iter().any(|(n, _)| n == name))
                .map(|(name, _)| format!("{name} (a value)")),
        )
        .collect();
    if !missing.is_empty() {
        let missing = missing.join(", ");
        return Err(ConfigError::PreviewInvalid(if undeclared {
            format!("the Previews of this site need what they use in place of production's {missing}. Add .preview(preview) to the Site, with a function that gives each: Ok(Preview::new().env(NAME, …))")
        } else {
            format!("production has {missing}, and the function of Site::preview does not give it. Add it with Preview::env (a value that may be the same is written there too)")
        }));
    }
    for (name, storage) in &given.storage {
        match production.storage.iter().find(|(n, _)| n == name) {
            Some((_, production)) if kind_words(production) == kind_words(storage) => {}
            Some((_, production)) => {
                return Err(ConfigError::PreviewInvalid(format!("the binding {name} is {} in production and {} in Site::preview. The site's code uses one constant for both", kind_words(production), kind_words(storage))))
            }
            None => {
                return Err(ConfigError::PreviewInvalid(format!("the binding {name} ({}) is in Site::preview and not in production (the mode default). Previews have the same bindings", kind_words(storage))))
            }
        }
    }
    let mut storage: Vec<(&'static str, Storage)> = production
        .storage
        .iter()
        .filter(|(_, storage)| taken(storage))
        .cloned()
        .collect();
    storage.extend(given.storage);
    Ok(Worker {
        storage,
        vars: given.vars,
        not_given: given.not_given,
        crons: Vec::new(),
        consumers: Vec::new(),
        detached: Vec::new(),
        trigger_misuse: Vec::new(),
        routes: Vec::new(),
        routes_detached: Vec::new(),
        shared_session_hosts: Vec::new(),
        domains: Vec::new(),
        preview_domain: None,
        preview_domains_detached: Vec::new(),
        ..production.clone()
    })
}

/// What the Previews would share with production by this file, in words. Compared across binding names: production's `DB`
/// under the name `ARCHIVE` is still production's database.
fn shared_with_production(production: &Worker, preview: &Worker) -> Vec<String> {
    let mut shared = Vec::new();
    for (name, storage) in &preview.storage {
        let same = production
            .storage
            .iter()
            .find(|(_, other)| match (storage, other) {
                (Storage::D1(a), Storage::D1(b)) => a.id.eq_ignore_ascii_case(&b.id),
                (Storage::Kv(a), Storage::Kv(b)) => a.id.eq_ignore_ascii_case(&b.id),
                // Buckets of one name in two jurisdictions are two buckets
                (Storage::R2(a), Storage::R2(b)) => {
                    let jurisdiction = |b: &R2Bucket| {
                        b.jurisdiction
                            .clone()
                            .unwrap_or_else(|| "default".to_string())
                    };
                    a.name == b.name && jurisdiction(a) == jurisdiction(b)
                }
                (Storage::Queue(a), Storage::Queue(b)) => a.queue == b.queue,
                // Calls are counted per namespace, across Workers
                (Storage::RateLimit(a), Storage::RateLimit(b)) => a.namespace == b.namespace,
                _ => false,
            });
        if let Some((other, _)) = same {
            shared.push(format!(
                "{name} in Site::preview connects to what production's {other} does ({})",
                kind_words(storage)
            ));
            continue;
        }
        // A message to a queue that production receives from would be handled by production
        if let Storage::Queue(q) = storage {
            for c in &production.consumers {
                let what = if c.queue.as_ref() == Some(&q.queue) {
                    "the queue"
                } else if c.dead_letter_queue.as_ref() == Some(&q.queue) {
                    "the dead letter queue"
                } else {
                    continue;
                };
                shared.push(format!(
                    "{name} in Site::preview sends to {what} of production's consumer {} ({})",
                    c.consumer, q.queue
                ));
                break;
            }
        }
    }
    shared
}

/// Evaluates every mode with the process environment, each with its own context. For commands that look at the whole site
/// (a check of all modes); evaluating one mode never does this. A mode that cannot be evaluated here (a developer's mode
/// whose variables are not set, say) is an `Err` in the list and does not stop the others.
pub fn evaluate_all(
    site: &Site,
) -> Result<Vec<(String, Result<Resolved, ConfigError>)>, ConfigError> {
    Ok(site
        .mode_names()?
        .into_iter()
        .map(|mode| {
            let result = evaluate(&Ctx::from_process(&mode), site);
            (mode, result)
        })
        .collect())
}

/// Modes that resolve to the same Worker name: deploying one would replace the other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedName {
    pub name: String,
    /// `same_account`: the modes that set this one `account_id`. Otherwise: the modes that set no `account_id`.
    pub modes: Vec<String>,
    /// Only when `same_account` is false: the other modes with this Worker name, which do set an `account_id`.
    pub others: Vec<String>,
    /// These modes set the same `account_id`, so they are one Worker for certain: an error.
    /// Otherwise a warning: a mode without `account_id` takes its account from the environment at deploy time, so it may or
    /// may not be the same Worker as another mode of this name.
    pub same_account: bool,
}

impl fmt::Display for SharedName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (modes, name) = (self.modes.join(", "), &self.name);
        if self.same_account {
            write!(
                f,
                "modes {modes} resolve to the same Worker name \"{name}\" in the same account"
            )
        } else if self.others.is_empty() {
            write!(
                f,
                "modes {modes} resolve to the same Worker name \"{name}\""
            )
        } else {
            write!(
                f,
                "{modes} (no account_id) may resolve to the same Worker \"{name}\" as {}",
                self.others.join(", ")
            )
        }
    }
}

/// Modes that resolve to the same Worker name, among those given (the ones that could be evaluated). Each pair of modes is
/// reported at most once:
/// - modes that set the same `account_id`: one entry, an error;
/// - modes that set different `account_id`s: different Workers, not reported;
/// - modes that set no `account_id`: one entry, a warning, naming them and (separately) the other modes of that name.
pub fn shared_worker_names(all: &[Resolved]) -> Vec<SharedName> {
    let mut by_name: BTreeMap<&str, Vec<&Resolved>> = BTreeMap::new();
    for r in all {
        by_name.entry(r.worker_name()).or_default().push(r);
    }
    let mut out = Vec::new();
    for (name, group) in by_name {
        let mut accounts: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        let mut unknown = Vec::new();
        for r in &group {
            match r.config.account_id.as_deref() {
                Some(account) => accounts.entry(account).or_default().push(r.mode.clone()),
                None => unknown.push(r.mode.clone()),
            }
        }
        for modes in accounts.values().filter(|modes| modes.len() > 1) {
            out.push(SharedName {
                name: name.to_string(),
                modes: modes.clone(),
                others: Vec::new(),
                same_account: true,
            });
        }
        if !unknown.is_empty() && group.len() > 1 {
            let others = group
                .iter()
                .filter(|r| r.config.account_id.is_some())
                .map(|r| r.mode.clone())
                .collect();
            out.push(SharedName {
                name: name.to_string(),
                modes: unknown,
                others,
                same_account: false,
            });
        }
    }
    out
}

/// Every mode must give the same binding names the same kinds: the site's code uses one typed constant per name
/// (`hermet::bindings!()`), whichever mode is built. What a binding connects to (the database, the namespace, the bucket)
/// is not compared: pointing a mode at its own storage is what modes are for.
pub fn check_same_bindings(all: &[Resolved]) -> Result<(), ConfigError> {
    match bindings_difference(all) {
        Some((_, why)) => Err(ConfigError::BindingsDiffer(why)),
        None => Ok(()),
    }
}

/// The first difference in binding names or kinds between the first mode and another: the two modes, and the difference in words.
fn bindings_difference(all: &[Resolved]) -> Option<(Vec<String>, String)> {
    // Storage bindings and the assets binding: what the site's code names. Vars are not compared (a mode may have its own)
    let shape = |r: &Resolved| -> std::collections::BTreeMap<String, &'static str> {
        r.worker
            .storage
            .iter()
            .map(|(n, st)| (n.to_string(), kind_words(st)))
            .chain(
                r.config
                    .assets
                    .binding
                    .iter()
                    .map(|n| (n.clone(), "the assets binding")),
            )
            .collect()
    };
    let first = all.first()?;
    let mine = shape(first);
    for other in &all[1..] {
        let theirs = shape(other);
        let (a, b) = (&first.mode, &other.mode);
        let modes = vec![a.clone(), b.clone()];
        // The same name as two kinds: no one constant can stand for both
        if let Some((name, kind)) = mine
            .iter()
            .find(|(n, k)| theirs.get(*n).is_some_and(|t| t != *k))
        {
            return Some((modes, format!("the binding {name} is {kind} in mode {a} and {} in mode {b}. A binding name must be the same kind in every mode (the site's code uses one typed constant for it)", theirs[name])));
        }
        if let Some((name, kind)) = mine.iter().find(|(n, _)| !theirs.contains_key(*n)) {
            return Some((modes, format!("the binding {name} ({kind}) is in mode {a} and not in mode {b}. Every mode must have the same bindings (the site's code uses one constant for each)")));
        }
        if let Some((name, kind)) = theirs.iter().find(|(n, _)| !mine.contains_key(*n)) {
            return Some((modes, format!("the binding {name} ({kind}) is in mode {b} and not in mode {a}. Every mode must have the same bindings (the site's code uses one constant for each)")));
        }
        // The Durable Object classes the Worker exports: the code is one, so each mode declares the same ones. What
        // became of earlier classes (a rename, a deletion) is not compared: a mode may have carried it out before another
        let classes = |r: &Resolved| -> std::collections::BTreeSet<String> {
            r.worker
                .classes
                .iter()
                .filter(|c| c.storage.is_some())
                .map(|c| c.class.clone())
                .collect()
        };
        let (first_k, other_k) = (classes(first), classes(other));
        if let Some(name) = first_k.symmetric_difference(&other_k).next() {
            let (has, lacks) = if first_k.contains(name) {
                (a, b)
            } else {
                (b, a)
            };
            return Some((modes, format!("the Durable Object class {name} is declared with a storage in mode {has} and not in mode {lacks}. Every mode must declare the same classes (the site's code is one); only the entries for a rename or a deletion may differ")));
        }
        // The consumers: the manifest registers a function for each by its constant, in every mode
        let consumers = |r: &Resolved| -> std::collections::BTreeSet<&'static str> {
            r.worker.consumers.iter().map(|c| c.consumer).collect()
        };
        let (first_c, other_c) = (consumers(first), consumers(other));
        if let Some(name) = first_c.symmetric_difference(&other_c).next() {
            let (has, lacks) = if first_c.contains(name) {
                (a, b)
            } else {
                (b, a)
            };
            return Some((modes, format!("the consumer {name} is in mode {has} and not in mode {lacks}. Every mode must have the same consumers (the site's manifest names each by one constant); a mode names its own queue")));
        }
    }
    None
}

fn kind_words(s: &Storage) -> &'static str {
    match s {
        Storage::Email(_) => "a binding that sends email",
        Storage::RateLimit(_) => "a Rate Limiting binding",
        Storage::Queue(_) => "a queue to send to",
        Storage::DurableObject(_) => "a Durable Object binding",
        Storage::Ai => "a Workers AI binding",
        Storage::Images => "a Cloudflare Images binding",
        Storage::D1(_) => "a D1 database",
        Storage::Kv(_) => "a KV namespace",
        Storage::R2(_) => "an R2 bucket",
    }
}

impl Resolved {
    /// The mode this was evaluated for: `default` or a registered name (letters, digits, `-` and `_`).
    pub fn mode(&self) -> &str {
        &self.mode
    }

    pub fn worker_name(&self) -> &str {
        &self.worker.name
    }

    /// The build command.
    pub fn build_command(&self) -> String {
        self.config.build.command()
    }

    /// The cron list as the schedules API takes it.
    pub fn crons(&self) -> &[String] {
        &self.worker.crons
    }

    /// The custom domains, as written in [`Worker::domains`].
    pub fn domains(&self) -> &[String] {
        &self.worker.domains
    }

    /// The domain for Previews alone, as written in [`Worker::preview_domain`].
    pub fn preview_domain(&self) -> Option<&str> {
        self.worker.preview_domain.as_deref()
    }

    /// The domains for Previews that the Worker gives up, as written in [`Worker::preview_domain_detached`].
    pub fn preview_domains_detached(&self) -> &[String] {
        &self.worker.preview_domains_detached
    }

    /// The routes with a path, as written in [`triggers::fetch`].
    pub fn routes(&self) -> &[String] {
        &self.worker.routes
    }

    /// The routes the Worker gives up, as written in [`triggers::fetch_detached`].
    pub fn routes_detached(&self) -> &[String] {
        &self.worker.routes_detached
    }

    /// The hosts that may share the session cookie, as written in [`Worker::shared_session_hosts`].
    pub fn shared_session_hosts(&self) -> &[String] {
        &self.worker.shared_session_hosts
    }

    /// The site's public origin (`https://example.com`), as written in [`Config::public_origin`].
    pub fn public_origin(&self) -> Option<&str> {
        self.config.public_origin.as_deref()
    }
    /// The path the site is served under (`/blog`), as written in [`Config::base_path`].
    pub fn base_path(&self) -> Option<&str> {
        self.config.base_path.as_deref()
    }
    /// The site's Service Worker, as written in [`Config::service_worker`].
    pub fn service_worker(&self) -> Option<&ServiceWorker> {
        self.config.service_worker.as_ref()
    }

    /// What the mode does with the record of each user's revocations, as written in
    /// [`Worker::revocation_record`]. `None` when the mode does not say.
    pub fn revocation_record(&self) -> Option<RevocationRecord> {
        self.worker.revocation_record
    }
    /// What the mode's Worker does with Hermet's two classes: [`hermet_classes`] of the mode's two settings.
    pub fn hermet_classes(&self) -> [Option<bool>; 2] {
        hermet_classes(self.worker.websockets, self.worker.revocation_record)
    }
    /// What the mode does with the site's WebSocket routes, as written in [`Worker::websockets`]. `None` when the
    /// mode does not say.
    pub fn websockets(&self) -> Option<WebSockets> {
        self.worker.websockets
    }

    /// Whether the first deploy of the mode's Worker turns `workers.dev` on: as [`Worker::workers_dev`] says, and on
    /// without it when there is no custom domain and no route. On a Worker that exists, a deploy does not turn on what
    /// the site leaves out.
    pub fn workers_dev(&self) -> bool {
        self.worker
            .workers_dev
            .unwrap_or(self.worker.domains.is_empty() && self.worker.routes.is_empty())
    }

    /// The same for the preview URLs: as [`Worker::preview_urls`] says, and without it on when `workers.dev` is on and
    /// there is no custom domain and no route.
    pub fn preview_urls(&self) -> bool {
        self.worker.preview_urls.unwrap_or(
            self.workers_dev() && self.worker.domains.is_empty() && self.worker.routes.is_empty(),
        )
    }

    /// This mode as one environment's configuration in Wrangler's shape (the keys of `wrangler.json`), with nothing left to
    /// inherit. `hermet-build` and the CLI build their checks and the Worker upload metadata from it, and `wrangler dev` is
    /// given it as its configuration file.
    ///
    /// Written by Hermet, never by the site: `main`, `[cache]`, the Gate (`exports.default`, cache off) and Shared Renderer
    /// (`exports.SharedRenderer`, cache on) settings, and the binding the Worker reads its own version from
    /// ([`WORKER_VERSION_BINDING`]). `assets` is not in it: whether the site has public files is known from the site,
    /// and the reader adds `assets.directory` together with [`Resolved::assets_json`].
    pub fn wrangler_json(&self) -> String {
        let obj = |fields: Vec<(&str, Json)>| {
            Json::Obj(
                fields
                    .into_iter()
                    .map(|(k, v)| (k.to_string(), v))
                    .collect(),
            )
        };
        let text = |s: &str| Json::Str(s.to_string());
        let strings =
            |list: &[String]| Json::Arr(list.iter().map(|s| Json::Str(s.clone())).collect());
        let cache = |on: bool| obj(vec![("enabled", Json::Bool(on))]);
        // The Worker's cache is shared by its versions (`cross_version_cache`): what a response is kept under is then
        // decided by Hermet alone, through the props the Gate calls the Shared Renderer with (the version, or for a page
        // that is kept across deploys, what that page was made of). The version comes from the binding below
        let shared_cache = obj(vec![
            ("enabled", Json::Bool(true)),
            ("cross_version_cache", Json::Bool(true)),
        ]);
        let mut top = vec![
            ("name", text(&self.worker.name)),
            ("main", text("build/index.js")),
        ];
        if let Some(account) = &self.config.account_id {
            top.push(("account_id", text(account)));
        }
        if let Some(date) = &self.config.compatibility_date {
            top.push(("compatibility_date", text(date)));
        }
        if !self.config.compatibility_flags.is_empty() {
            top.push((
                "compatibility_flags",
                strings(&self.config.compatibility_flags),
            ));
        }
        // Written only when the site set them: unset, the reader applies Wrangler's defaults
        if let Some(on) = self.worker.workers_dev {
            top.push(("workers_dev", Json::Bool(on)));
        }
        if let Some(on) = self.worker.preview_urls {
            top.push(("preview_urls", Json::Bool(on)));
        }
        // Custom domains in Wrangler's shape, as Cloudflare's own conversion of `domains` writes them
        // A route with a path is the pattern alone
        if !self.worker.domains.is_empty() || !self.worker.routes.is_empty() {
            let domains = self.worker.domains.iter().map(|d| {
                obj(vec![
                    ("pattern", text(d)),
                    ("custom_domain", Json::Bool(true)),
                ])
            });
            top.push((
                "routes",
                Json::Arr(
                    domains
                        .chain(self.worker.routes.iter().map(|r| text(r)))
                        .collect(),
                ),
            ));
        }
        top.push(("build", obj(vec![("command", text(&self.build_command()))])));
        top.push(("cache", shared_cache));
        // The Gate and the Shared Renderer, then the site's Durable Object classes in the shape the Worker upload takes them
        let mut exports = vec![
            (
                "default",
                obj(vec![("type", text("worker")), ("cache", cache(false))]),
            ),
            (
                "SharedRenderer",
                obj(vec![("type", text("worker")), ("cache", cache(true))]),
            ),
        ];
        for class in &self.worker.classes {
            let mut entry = vec![("type", text("durable-object"))];
            if let Some(storage) = &class.storage {
                entry.push(("storage", text(storage)));
            } else if let Some(to) = &class.renamed_to {
                entry.extend([("state", text("renamed")), ("renamed_to", text(to))]);
            } else {
                entry.push(("state", text("deleted")));
            }
            exports.push((class.class.as_str(), obj(entry)));
        }
        // Hermet's two classes, as the mode's settings have them (`hermet_classes`): exported with SQLite storage,
        // or deleted. A mode that says nothing of either has neither entry
        for ((_, class), exported) in WEBSOCKET_OBJECTS.iter().zip(self.hermet_classes()) {
            if let Some(exported) = exported {
                let entry = if exported {
                    ("storage", text("sqlite"))
                } else {
                    ("state", text("deleted"))
                };
                exports.push((class, obj(vec![("type", text("durable-object")), entry])));
            }
        }
        top.push(("exports", obj(exports)));
        top.push((
            "version_metadata",
            obj(vec![("binding", text(WORKER_VERSION_BINDING))]),
        ));
        let mut vars: Vec<_> = self
            .worker
            .vars
            .iter()
            .map(|(name, var)| {
                (
                    name.clone(),
                    match var {
                        Var::Text(t) => Json::Str(t.clone()),
                        Var::Json(j) => j.clone(),
                    },
                )
            })
            .collect();
        // The state of the WebSocket routes, after the site's own variables: written wherever the two bindings are
        if let Some(state) = self.worker.websockets.filter(|state| state.binds_classes()) {
            vars.push((
                WEBSOCKET_STATE_BINDING.to_string(),
                Json::Str(state.as_str().to_string()),
            ));
        }
        if !vars.is_empty() {
            top.push(("vars", Json::Obj(vars)));
        }
        let (mut d1, mut kv, mut r2, mut email, mut ratelimits, mut producers, mut objects) = (
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        for (binding, storage) in &self.worker.storage {
            match storage {
                Storage::D1(db) => {
                    let mut item = vec![("binding", text(binding)), ("database_id", text(&db.id))];
                    if let Some(name) = &db.name {
                        item.push(("database_name", text(name)));
                    }
                    d1.push(obj(item));
                }
                Storage::Kv(ns) => {
                    kv.push(obj(vec![("binding", text(binding)), ("id", text(&ns.id))]))
                }
                Storage::R2(b) => {
                    let mut item = vec![("binding", text(binding)), ("bucket_name", text(&b.name))];
                    if let Some(j) = &b.jurisdiction {
                        item.push(("jurisdiction", text(j)));
                    }
                    r2.push(obj(item));
                }
                // Wrangler's `[[send_email]]`, where the binding's name is under `name`
                Storage::Email(e) => {
                    let mut item = vec![("name", text(binding))];
                    if let Some(a) = &e.destination_address {
                        item.push(("destination_address", text(a)));
                    }
                    if !e.allowed_destination_addresses.is_empty() {
                        item.push((
                            "allowed_destination_addresses",
                            strings(&e.allowed_destination_addresses),
                        ));
                    }
                    if !e.allowed_sender_addresses.is_empty() {
                        item.push((
                            "allowed_sender_addresses",
                            strings(&e.allowed_sender_addresses),
                        ));
                    }
                    email.push(obj(item));
                }
                // Wrangler's `[[ratelimits]]`: the name under `name`, the namespace as text
                Storage::RateLimit(r) => ratelimits.push(obj(vec![
                    ("name", text(binding)),
                    ("namespace_id", text(&r.namespace)),
                    (
                        "simple",
                        obj(vec![
                            ("limit", Json::Int(r.limit.into())),
                            ("period", Json::Int(r.period.into())),
                        ]),
                    ),
                ])),
                // Wrangler's `[[queues.producers]]`
                Storage::Queue(q) => producers.push(obj(vec![
                    ("binding", text(binding)),
                    ("queue", text(&q.queue)),
                ])),
                // Wrangler's `[ai]`: one table, not a list (a second binding is refused at evaluation)
                Storage::Ai => top.push(("ai", obj(vec![("binding", text(binding))]))),
                // `[images]` is one table too
                Storage::Images => top.push(("images", obj(vec![("binding", text(binding))]))),
                // Wrangler's `[[durable_objects.bindings]]`
                Storage::DurableObject(o) => objects.push(obj(vec![
                    ("name", text(binding)),
                    ("class_name", text(&o.export_name)),
                ])),
            }
        }
        // The bindings Hermet reaches its classes through, after the site's own: for each class the Worker exports
        // (the two where the routes are on or stopped with their data kept; the record alone with
        // `Worker::revocation_record`)
        for ((binding, class), exported) in WEBSOCKET_OBJECTS.iter().zip(self.hermet_classes()) {
            if exported == Some(true) {
                objects.push(obj(vec![
                    ("name", text(binding)),
                    ("class_name", text(class)),
                ]));
            }
        }
        if !objects.is_empty() {
            top.push((
                "durable_objects",
                obj(vec![("bindings", Json::Arr(objects))]),
            ));
        }
        for (key, list) in [
            ("d1_databases", d1),
            ("kv_namespaces", kv),
            ("r2_buckets", r2),
            ("send_email", email),
            ("ratelimits", ratelimits),
        ] {
            if !list.is_empty() {
                top.push((key, Json::Arr(list)));
            }
        }
        // Wrangler's `[queues]`, with two keys of Hermet's: `consumer` in a consumer, the site's name for it, and
        // `detached`, the queues a deploy removes the Worker from (written only when there are any). Left out when
        // the Worker has none of the three
        if !producers.is_empty()
            || !self.worker.consumers.is_empty()
            || !self.worker.detached.is_empty()
        {
            let consumers = self
                .worker
                .consumers
                .iter()
                .map(|c| {
                    let mut item = vec![
                        ("consumer", text(c.consumer)),
                        ("queue", text(c.queue.as_deref().unwrap_or_default())),
                    ];
                    for (key, value) in [
                        ("max_batch_size", c.max_batch_size),
                        ("max_batch_timeout", c.max_batch_timeout),
                        ("max_retries", c.max_retries),
                        ("max_concurrency", c.max_concurrency),
                        ("retry_delay", c.retry_delay),
                    ] {
                        if let Some(n) = value {
                            item.push((key, Json::Int(n.into())));
                        }
                    }
                    if let Some(d) = &c.dead_letter_queue {
                        item.push(("dead_letter_queue", text(d)));
                    }
                    obj(item)
                })
                .collect();
            let mut queues = vec![
                ("producers", Json::Arr(producers)),
                ("consumers", Json::Arr(consumers)),
            ];
            if !self.worker.detached.is_empty() {
                queues.push(("detached", strings(&self.worker.detached)));
            }
            top.push(("queues", obj(queues)));
        }
        // Always written, an empty list too: the cron settings are replaced on every deploy
        top.push((
            "triggers",
            obj(vec![("crons", strings(&self.worker.crons))]),
        ));
        if let Some(observability) = &self.config.observability {
            top.push(("observability", observability.clone()));
        }
        if let Some(CpuLimit::Ms(ms)) = self.worker.cpu_limit {
            top.push(("limits", obj(vec![("cpu_ms", Json::Int(ms.into()))])));
        }
        let mut out = String::new();
        obj(top).write(&mut out);
        out
    }

    /// The settings of the public files, as the keys of Wrangler's `[assets]` other than `directory`. The reader puts
    /// `directory = ".hermet/public"` beside them when the site has public files.
    pub fn assets_json(&self) -> String {
        let a = &self.config.assets;
        let fields = [
            ("binding", &a.binding),
            ("html_handling", &a.html_handling),
            ("not_found_handling", &a.not_found_handling),
            // The files stay at the root of the directory, and Cloudflare serves them under the path
            ("base_path", &self.config.base_path),
        ];
        let mut out = String::new();
        Json::Obj(
            fields
                .into_iter()
                .filter_map(|(k, v)| v.as_ref().map(|v| (k.to_string(), Json::Str(v.clone()))))
                .collect(),
        )
        .write(&mut out);
        out
    }

    /// What the runner hands to the CLI that started it (they are two processes): the mode, [`Resolved::wrangler_json`] and
    /// [`Resolved::assets_json`]. The CLI reads the output of the run it just started, and the next command evaluates again.
    /// The JSON is never stored and read on a later run: that would bring back a stale storage ID when only an environment
    /// variable changed. A build script does not go through a file either: it passes this text straight on.
    pub fn to_json(&self) -> String {
        // "web_analytics" is written only when the site asked for it: the reader takes its absence as off
        let web_analytics = if self.config.web_analytics {
            ",\"web_analytics\":true"
        } else {
            ""
        };
        // "public_origin" likewise: only when the site declared one
        let public_origin = self
            .config
            .public_origin
            .as_ref()
            .map(|o| format!(",\"public_origin\":{}", json_string(o)))
            .unwrap_or_default();
        let base_path = self
            .config
            .base_path
            .as_ref()
            .map(|base| format!(",\"base_path\":{}", json_string(base)))
            .unwrap_or_default();
        // "service_worker" likewise: {"scope":"/"} for a Service Worker, {"removed":true} for its removal
        let service_worker = match self
            .config
            .service_worker
            .as_ref()
            .map(ServiceWorker::scope_path)
        {
            None => String::new(),
            Some(Some(scope)) => {
                format!(",\"service_worker\":{{\"scope\":{}}}", json_string(scope))
            }
            Some(None) => ",\"service_worker\":{\"removed\":true}".to_string(),
        };
        // "websockets" likewise: the state the mode wrote, in the words of `WebSockets::as_str`
        let websockets = self
            .worker
            .websockets
            .map(|state| format!(",\"websockets\":{}", json_string(state.as_str())))
            .unwrap_or_default();
        // "cpu_ms_default" likewise. A limit in milliseconds is a setting of Wrangler's, and in "wrangler"
        let cpu_ms_default = if self.worker.cpu_limit == Some(CpuLimit::Default) {
            ",\"cpu_ms_default\":true"
        } else {
            ""
        };
        // "routes_detached" and "shared_session_hosts" likewise: only when the mode names any. Wrangler has neither
        let list = |key: &str, items: &[String]| {
            if items.is_empty() {
                String::new()
            } else {
                format!(
                    ",\"{key}\":[{}]",
                    items
                        .iter()
                        .map(|item| json_string(item))
                        .collect::<Vec<_>>()
                        .join(",")
                )
            }
        };
        let routes = format!(
            "{}{}",
            list("routes_detached", &self.worker.routes_detached),
            list("shared_session_hosts", &self.worker.shared_session_hosts)
        );
        // The domains for Previews likewise: `wrangler dev` has no use for them
        let preview_domains = format!(
            "{}{}",
            self.worker
                .preview_domain
                .as_ref()
                .map(|domain| format!(",\"preview_domain\":{}", json_string(domain)))
                .unwrap_or_default(),
            list(
                "preview_domains_detached",
                &self.worker.preview_domains_detached
            )
        );
        // The record of revocations has no key here: its class and its binding in "wrangler" say all of it
        format!("{{\"mode\":{},\"wrangler\":{},\"assets\":{}{web_analytics}{public_origin}{base_path}{service_worker}{websockets}{cpu_ms_default}{routes}{preview_domains}}}", json_string(&self.mode), self.wrangler_json(), self.assets_json())
    }
}

/// The binding Hermet adds to every Worker: Cloudflare's version metadata (`version_metadata`), from which the Gate
/// reads the ID of the version it runs as. The ID goes into what the Shared Renderer's responses are cached under, so that a
/// deploy starts from an empty cache for everything except the pages that chose to be kept across deploys. A site
/// cannot give a binding of its own this name.
pub const WORKER_VERSION_BINDING: &str = "HERMET_WORKER_VERSION";

/// What the names of the Worker's session keys start with (`HERMET_SESSION_KEY_<number>`): secrets that
/// `hermet deploy` and `hermet session-key add` make, and the cookies of sessions are signed with. No binding of
/// `cloudflare.rs` may have such a name. The same text as `hermet_syntax::SESSION_KEY_PREFIX`.
pub const SESSION_KEY_PREFIX: &str = "HERMET_SESSION_KEY_";

/// Hermet's two Durable Object classes for the site's WebSocket routes, each with the binding Hermet reaches it
/// through: the rooms (one object per room of a route), and the record of who is connected (one object per member).
/// [`Worker::websockets`] declares them. The record also keeps the order of a user's revocations, and a mode without
/// WebSocket routes can have it alone ([`Worker::revocation_record`]); its name stays the one it was given with the
/// routes. A site can give neither a class nor a binding of its own one of these names, and the names stay as they
/// are: a class's objects and their data are kept under the class's name.
pub const WEBSOCKET_OBJECTS: [(&str, &str); 2] = [
    ("HERMET_WEBSOCKET_ROOM", "HermetWebSocketRoom"),
    ("HERMET_WEBSOCKET_REGISTRY", "HermetWebSocketRegistry"),
];

/// The text variable Hermet writes beside the two bindings of [`WEBSOCKET_OBJECTS`]: the state the mode has the
/// WebSocket routes in, in the words of [`WebSockets::as_str`]. The Gate and the rooms read from it whether the routes
/// are on. A site can give no binding of its own this name.
pub const WEBSOCKET_STATE_BINDING: &str = "HERMET_WEBSOCKET_STATE";

/// Whether `class` is one of Hermet's two classes for WebSocket routes ([`WEBSOCKET_OBJECTS`]).
pub fn is_websocket_class(class: &str) -> bool {
    WEBSOCKET_OBJECTS.iter().any(|(_, name)| *name == class)
}

/// Where the objects of a Durable Object class keep their data, as Cloudflare names it (`exports::durable_object(…).storage(…)`).
const OBJECT_STORAGE: [&str; 2] = ["sqlite", "legacy-kv"];

/// The name of the environment variable a build script takes the mode from.
pub const MODE_ENV: &str = "HERMET_MODE";

/// Set by `hermet check` for the runner: `--all` then also checks what [`Site::preview`] gives. A variable and not an
/// argument, because the site may have an earlier `hermet-config`, which refuses an argument it does not know.
pub const CHECK_PREVIEW_ENV: &str = "HERMET_CHECK_PREVIEW";

/// Evaluation from a site's `build.rs`: the mode comes from `HERMET_MODE` (`default` only if unset; empty is an unknown mode), and Cargo is told to run
/// the build script again when that variable, or any variable the configuration read through `ctx.require_env`, changes.
/// Without those lines Cargo reuses the previous run, and a changed storage ID or developer name would keep its old value.
///
/// The lines are printed whether the evaluation succeeds or not, so setting a variable that was missing reruns the script.
/// Changes to `cloudflare.rs` and to files it pulls in need no line: they are sources of the build script itself.
pub fn evaluate_in_build_script(site: &Site) -> Result<Resolved, ConfigError> {
    println!("cargo:rerun-if-env-changed={MODE_ENV}");
    // Only an unset variable means `default`. An empty value is passed on and refused as an unknown mode, as the runner does:
    // a development mode whose name came out empty must not resolve to the default Worker
    let mode = match std::env::var(MODE_ENV) {
        Ok(m) => m,
        Err(std::env::VarError::NotPresent) => "default".to_string(),
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err(ConfigError::Invalid(format!(
                "the environment variable {MODE_ENV} is not valid UTF-8"
            )))
        }
    };
    let ctx = Ctx::from_process(&mode);
    let result = evaluate(&ctx, site);
    for name in ctx.env_read() {
        println!("cargo:rerun-if-env-changed={name}");
    }
    result
}

/// The entry point of the small runner program the CLI builds around a site's `cloudflare.rs`:
/// - `runner <mode>` evaluates that mode. Only that mode's function is called.
/// - `runner --modes` lists the modes. No function is called, so it needs no environment variables.
/// - `runner --all` evaluates every mode, to the end. With [`CHECK_PREVIEW_ENV`] set, also what [`Site::preview`] gives.
/// - `runner --preview` evaluates `default`, and the configuration of its Previews from it.
///
/// **Output: one JSON object per line** (a text with a tab or a line break in it stays one record, and what a record is about
/// is a field, not its position):
/// - `{"result":"ok","mode":…,"wrangler":{…},"assets":{…}}`: a mode's resolved configuration. The line as a whole is what
///   `hermet_build::target::Resolved::from_config_json` reads.
/// - `{"result":"modes","modes":[…]}`: the answer to `--modes`.
/// - `{"result":"error","mode":…,"code":…,"message":…}`: this mode cannot be evaluated. `mode` is `null` when the problem
///   is not one mode's: the registration itself is wrong (nothing was evaluated), or several modes together
///   (`"modes":[…]`: the same Worker name in the same account).
/// - `{"result":"skipped","mode":…,"code":"config.env_missing","message":…}` (`--all` only): only a variable is not set
///   (a developer's mode on another machine: not a mistake in the site).
/// - `{"result":"warning","mode":null,"modes":[…],"code":"config.name_shared","message":…}` (`--all` only). With the code
///   `config.preview_skipped`: only a variable that the function of `Site::preview` reads is not set.
/// - `{"result":"production","mode":"default",…}` and `{"result":"preview","mode":"default",…}`: the answer to `--preview`,
///   each with the fields of an `ok` record.
///
/// Exit codes: 0 done; 1 at least one `error` record was printed (`skipped` and `warning` do not count); 2 usage.
///
/// Only the compiled runner is kept between calls. The values are evaluated on every call, so an environment
/// variable changed since the last call is always seen.
pub fn run_cli(site: &Site) -> std::process::ExitCode {
    use std::process::ExitCode;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (lines, failed) = match args.as_slice() {
        [flag] if flag == "--modes" => match site.mode_names() {
            Ok(names) => (
                vec![format!(
                    "{{\"result\":\"modes\",\"modes\":[{}]}}",
                    names
                        .iter()
                        .map(|m| json_string(m))
                        .collect::<Vec<_>>()
                        .join(",")
                )],
                false,
            ),
            Err(e) => (
                vec![record("error", None, &[], e.code(), &e.to_string())],
                true,
            ),
        },
        [flag] if flag == "--all" => match evaluate_all(site) {
            Ok(all) => {
                let preview = std::env::var_os(CHECK_PREVIEW_ENV)
                    .and_then(|_| preview_problem(&Ctx::from_process("default"), site, &all));
                let (mut lines, mut failed) = all_report(all);
                if let Some((line, error)) = preview {
                    lines.push(line);
                    failed |= error;
                }
                (lines, failed)
            }
            Err(e) => (
                vec![record("error", None, &[], e.code(), &e.to_string())],
                true,
            ),
        },
        [flag] if flag == "--preview" => {
            let ctx = Ctx::from_process("default");
            match evaluate(&ctx, site) {
                Ok(production) => match evaluate_preview(&ctx, site, &production) {
                    Ok(preview) => (
                        vec![
                            resolved_record("production", &production),
                            resolved_record("preview", &preview),
                        ],
                        false,
                    ),
                    Err(e) => (vec![preview_record("error", e.code(), &e)], true),
                },
                Err(e) => (
                    vec![record(
                        "error",
                        Some("default"),
                        &[],
                        e.code(),
                        &e.to_string(),
                    )],
                    true,
                ),
            }
        }
        [mode] => match evaluate(&Ctx::from_process(mode), site) {
            Ok(resolved) => (vec![resolved_record("ok", &resolved)], false),
            // A registration problem is not this mode's: nothing was evaluated
            Err(e @ ConfigError::ModesInvalid(_)) => (
                vec![record("error", None, &[], e.code(), &e.to_string())],
                true,
            ),
            Err(e) => (
                vec![record("error", Some(mode), &[], e.code(), &e.to_string())],
                true,
            ),
        },
        _ => {
            eprintln!("usage: <runner> <mode> | --modes | --all | --preview");
            return ExitCode::from(2);
        }
    };
    for line in lines {
        println!("{line}");
    }
    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// A resolved configuration as one record: `{"result":"ok",` followed by the fields of [`Resolved::to_json`].
fn resolved_record(result: &str, resolved: &Resolved) -> String {
    format!(
        "{{\"result\":{},{}",
        json_string(result),
        &resolved.to_json()[1..]
    )
}

/// A problem with what [`Site::preview`] gives. It is not a mode's.
fn preview_record(result: &str, code: &str, why: &ConfigError) -> String {
    record(result, None, &[], code, &format!("for Previews: {why}"))
}

/// Checks what [`Site::preview`] gives, for `hermet check`: the record to print, and whether it is an error. `None` when
/// there is nothing to say: the site has no such call, `default` could not be evaluated (said already), or all is well.
fn preview_problem(
    ctx: &Ctx,
    site: &Site,
    all: &[(String, Result<Resolved, ConfigError>)],
) -> Option<(String, bool)> {
    if site.previews.is_empty() {
        return None;
    }
    let (_, production) = all.iter().find(|(mode, _)| mode == "default")?;
    match evaluate_preview(ctx, site, production.as_ref().ok()?) {
        Ok(_) => None,
        Err(e @ ConfigError::EnvMissing(_)) => Some((
            preview_record("warning", "config.preview_skipped", &e),
            false,
        )),
        Err(e) => Some((preview_record("error", e.code(), &e), true)),
    }
}

/// A problem as one record. `mode` is the mode it is about, if it is about one; `modes` lists several when it is about them together.
fn record(result: &str, mode: Option<&str>, modes: &[String], code: &str, message: &str) -> String {
    let mode = mode.map(json_string).unwrap_or_else(|| "null".to_string());
    let modes = if modes.is_empty() {
        String::new()
    } else {
        format!(
            "\"modes\":[{}],",
            modes
                .iter()
                .map(|m| json_string(m))
                .collect::<Vec<_>>()
                .join(",")
        )
    };
    format!(
        "{{\"result\":{},\"mode\":{mode},{modes}\"code\":{},\"message\":{}}}",
        json_string(result),
        json_string(code),
        json_string(message)
    )
}

/// The records `--all` prints, and whether any is an `error`. A variable that is not set is `skipped`.
fn all_report(all: Vec<(String, Result<Resolved, ConfigError>)>) -> (Vec<String>, bool) {
    let (mut lines, mut resolved, mut failed) = (Vec::new(), Vec::new(), false);
    for (mode, result) in all {
        match result {
            Ok(r) => {
                lines.push(resolved_record("ok", &r));
                resolved.push(r);
            }
            Err(e @ ConfigError::EnvMissing(_)) => lines.push(record(
                "skipped",
                Some(&mode),
                &[],
                e.code(),
                &e.to_string(),
            )),
            Err(e) => {
                failed = true;
                lines.push(record("error", Some(&mode), &[], e.code(), &e.to_string()));
            }
        }
    }
    // Compared among the modes that could be evaluated here (one that only lacks an environment variable is not)
    if let Some((modes, why)) = bindings_difference(&resolved) {
        failed = true;
        lines.push(record(
            "error",
            None,
            &modes,
            "config.bindings_differ",
            &why,
        ));
    }
    for shared in shared_worker_names(&resolved) {
        let modes: Vec<String> = shared.modes.iter().chain(&shared.others).cloned().collect();
        if shared.same_account {
            failed = true;
            lines.push(record(
                "error",
                None,
                &modes,
                "config.name_shared",
                &shared.to_string(),
            ));
        } else {
            lines.push(record(
                "warning",
                None,
                &modes,
                "config.name_shared",
                &shared.to_string(),
            ));
        }
    }
    (lines, failed)
}

fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const DB: D1 = D1::binding("DB");

    fn base() -> Config {
        Config::new()
    }
    fn default(_: &Ctx) -> Result<Config, ConfigError> {
        Ok(base().worker(
            Worker::new("shop")
                .compatibility_date("2026-11-13")
                .env(DB, bindings::d1().id("prod-id"))
                .triggers([triggers::scheduled("* * * * *")]),
        ))
    }
    fn dev(ctx: &Ctx) -> Result<Config, ConfigError> {
        Ok(base().worker(
            Worker::new("shop-dev")
                .compatibility_date("2026-11-13")
                .env(DB, bindings::d1().id(ctx.require_env("DEV_DB_ID")?)),
        ))
    }
    fn site() -> Site {
        Site::new(default).mode("dev", dev)
    }
    /// A function that must never run: stands for production settings the caller does not have.
    fn never(_: &Ctx) -> Result<Config, ConfigError> {
        panic!("this mode's function must not be called");
    }

    #[test]
    fn an_unregistered_mode_stops_and_no_function_is_called() {
        // "staging" was never registered (or was mistyped at the call): neither default's function nor dev's runs
        let e = evaluate(
            &Ctx::with_env("staging", []),
            &Site::new(never).mode("dev", never),
        )
        .unwrap_err();
        assert_eq!(e.code(), "config.mode_unknown");
        assert_eq!(
            e.to_string(),
            "there is no mode \"staging\" (modes: default, dev)"
        );
    }

    #[test]
    fn a_mode_is_evaluated_alone() {
        // default stands for production: its function would fail here. dev does not need it
        let r = evaluate(
            &Ctx::with_env("dev", [("DEV_DB_ID", "x")]),
            &Site::new(never).mode("dev", dev),
        )
        .unwrap();
        assert_eq!(r.worker_name(), "shop-dev");
    }

    #[test]
    fn a_wrong_registration_stops_before_any_function_is_called() {
        let cases = [
            (Site::new(never).mode("dev", never).mode("dev", never), "the mode \"dev\" is registered twice"),
            (Site::new(never).mode("default", never), "\"default\" is the mode given to Site::new; it cannot be registered again with .mode()"),
            (Site::new(never).mode("", never), "a mode is registered with an empty name"),
            // Names the runner could not tell from its flags, or that would break a tab-separated line
            (Site::new(never).mode("--all", never), "the mode name \"--all\" is not usable: letters, digits, - and _ only, not starting with -"),
            (Site::new(never).mode("--modes", never), "the mode name \"--modes\" is not usable: letters, digits, - and _ only, not starting with -"),
            (Site::new(never).mode("a b", never), "the mode name \"a b\" is not usable: letters, digits, - and _ only, not starting with -"),
            (Site::new(never).mode("a\tb", never), "the mode name \"a\\tb\" is not usable: letters, digits, - and _ only, not starting with -"),
        ];
        for (site, text) in cases {
            // Listing the modes, and evaluating any mode (even a valid one), report it
            for e in [
                site.mode_names().unwrap_err(),
                evaluate(&Ctx::with_env("default", []), &site).unwrap_err(),
            ] {
                assert_eq!(
                    (e.code(), e.to_string().as_str()),
                    ("config.modes_invalid", text)
                );
            }
        }
        // The names come from the registration alone
        assert_eq!(
            Site::new(never)
                .mode("dev", never)
                .mode("staging", never)
                .mode_names()
                .unwrap(),
            ["default", "dev", "staging"]
        );
    }

    #[test]
    fn modes_with_the_same_worker_name_are_reported_among_those_evaluated() {
        fn staging(_: &Ctx) -> Result<Config, ConfigError> {
            // Copied from default; the name was not changed
            Ok(base().worker(
                Worker::new("shop")
                    .compatibility_date("2026-11-13")
                    .env(DB, bindings::d1().id("staging-id")),
            ))
        }
        let site = Site::new(default).mode("dev", dev).mode("staging", staging);
        // dev cannot be evaluated (its variable is not set); default and staging still are, and their clash is reported
        let results: Vec<_> = site
            .mode_names()
            .unwrap()
            .iter()
            .map(|m| evaluate(&Ctx::with_env(m, []), &site))
            .collect();
        assert_eq!(
            results[1].as_ref().unwrap_err().code(),
            "config.env_missing"
        );
        let resolved: Vec<Resolved> = results.into_iter().filter_map(Result::ok).collect();
        let shared = shared_worker_names(&resolved);
        assert_eq!(shared.len(), 1);
        // No account is set: it is decided at deploy time, so this is a warning
        assert!(!shared[0].same_account);
        assert_eq!(
            shared[0].to_string(),
            "modes default, staging resolve to the same Worker name \"shop\""
        );
        assert!(shared_worker_names(&resolved[..1]).is_empty());
    }

    #[test]
    fn the_same_worker_name_is_an_error_only_in_the_same_account() {
        fn a(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(base()
                .account_id("acca")
                .worker(Worker::new("shop").compatibility_date("2026-11-13")))
        }
        fn a2(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(base()
                .account_id("acca")
                .worker(Worker::new("shop").compatibility_date("2026-11-13")))
        }
        fn b(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(base()
                .account_id("accb")
                .worker(Worker::new("shop").compatibility_date("2026-11-13")))
        }
        fn unset(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(base().worker(Worker::new("shop").compatibility_date("2026-11-13")))
        }
        let shared = |site: Site| {
            let all: Vec<Resolved> = site
                .mode_names()
                .unwrap()
                .iter()
                .map(|m| evaluate(&Ctx::with_env(m, []), &site).unwrap())
                .collect();
            shared_worker_names(&all)
        };
        // Different accounts: two Workers, nothing to report
        assert!(shared(Site::new(a).mode("other", b)).is_empty());
        // The same account: one Worker for certain
        let same = shared(Site::new(a).mode("other", a2));
        assert_eq!(
            (
                same.len(),
                same[0].same_account,
                same[0].to_string().as_str()
            ),
            (
                1,
                true,
                "modes default, other resolve to the same Worker name \"shop\" in the same account"
            )
        );
        // One without an account: it could be either, so a warning that names it apart from the mode it may collide with
        let maybe = shared(Site::new(a).mode("other", unset));
        assert_eq!((maybe.len(), maybe[0].same_account), (1, false));
        assert_eq!(
            maybe[0].to_string(),
            "other (no account_id) may resolve to the same Worker \"shop\" as default"
        );
        // Mixed: two in one account (an error, once), one in another account (not part of it), one without an account
        // (a warning that does not repeat the certain pair as if it were uncertain)
        let mixed = shared(
            Site::new(a)
                .mode("staging", a2)
                .mode("elsewhere", b)
                .mode("dev", unset),
        );
        assert_eq!(
            mixed.iter().map(|m| (m.same_account, m.to_string())).collect::<Vec<_>>(),
            [
                (true, "modes default, staging resolve to the same Worker name \"shop\" in the same account".to_string()),
                (false, "dev (no account_id) may resolve to the same Worker \"shop\" as default, staging, elsewhere".to_string()),
            ]
        );
        // Two different accounts and nothing else: no report at all
        assert!(shared(Site::new(a).mode("elsewhere", b)).is_empty());
        // And --all fails only for the certain case
        let report = |site: Site| {
            all_report(
                site.mode_names()
                    .unwrap()
                    .into_iter()
                    .map(|m| (m.clone(), evaluate(&Ctx::with_env(&m, []), &site)))
                    .collect(),
            )
        };
        let (lines, failed) = report(Site::new(a).mode("other", a2));
        assert!(failed);
        assert_eq!(
            lines.last().unwrap(),
            r#"{"result":"error","mode":null,"modes":["default","other"],"code":"config.name_shared","message":"modes default, other resolve to the same Worker name \"shop\" in the same account"}"#
        );
        let (lines, failed) = report(Site::new(a).mode("other", unset));
        assert!(!failed);
        assert!(lines.last().unwrap().starts_with(r#"{"result":"warning","mode":null,"modes":["other","default"],"code":"config.name_shared","#), "{lines:?}");
    }

    #[test]
    fn the_all_report_fails_on_a_mistake_but_not_on_an_unset_variable() {
        fn no_worker(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(base())
        }
        let run = |site: &Site| {
            all_report(
                site.mode_names()
                    .unwrap()
                    .into_iter()
                    .map(|m| (m.clone(), evaluate(&Ctx::with_env(&m, []), site)))
                    .collect(),
            )
        };
        // dev's variable is not set here: skipped, and the whole report is not a failure
        let (lines, failed) = run(&site());
        assert!(!failed);
        assert!(
            lines[0].starts_with(r#"{"result":"ok","mode":"default","wrangler":{"#),
            "{lines:?}"
        );
        assert_eq!(
            lines[1],
            r#"{"result":"skipped","mode":"dev","code":"config.env_missing","message":"the environment variable DEV_DB_ID is not set"}"#
        );
        // A mode with a mistake: the others are still evaluated, and the report fails
        let (lines, failed) = run(&Site::new(default)
            .mode("broken", no_worker)
            .mode("dev", dev));
        assert!(failed);
        assert!(
            lines[1].starts_with(
                r#"{"result":"error","mode":"broken","code":"config.invalid","message":"#
            ),
            "{lines:?}"
        );
        assert!(
            lines[2].starts_with(r#"{"result":"skipped","mode":"dev","#),
            "{lines:?}"
        );
    }

    /// A text with a tab and a line break stays one record on one line, and a problem that is not one mode's says so in a
    /// field rather than by how many fields the line has.
    #[test]
    fn a_record_is_one_line_whatever_its_text() {
        let line = record(
            "error",
            None,
            &[],
            "config.modes_invalid",
            "first\tsecond\nthird \"quoted\"",
        );
        assert_eq!(
            line,
            r#"{"result":"error","mode":null,"code":"config.modes_invalid","message":"first\tsecond\nthird \"quoted\""}"#
        );
        assert!(!line.contains('\n') && !line.contains('\t'));
        let line = record("error", Some("dev"), &[], "config.invalid", "a\tb");
        assert_eq!(
            line,
            r#"{"result":"error","mode":"dev","code":"config.invalid","message":"a\tb"}"#
        );
    }

    #[test]
    fn an_empty_mode_is_unknown_not_default() {
        let e = evaluate(&Ctx::with_env("", []), &site()).unwrap_err();
        assert_eq!(e.code(), "config.mode_unknown");
    }

    /// Through the build-script entry itself, so that turning an empty or unreadable HERMET_MODE into `default` there fails this test.
    /// The only test that touches HERMET_MODE (tests share the process environment).
    #[cfg(unix)]
    #[test]
    fn the_build_script_takes_default_only_from_an_unset_mode() {
        use std::os::unix::ffi::OsStringExt;
        std::env::remove_var(MODE_ENV);
        assert_eq!(
            evaluate_in_build_script(&site()).unwrap().worker_name(),
            "shop"
        );
        std::env::set_var(MODE_ENV, "");
        assert_eq!(
            evaluate_in_build_script(&site()).unwrap_err().code(),
            "config.mode_unknown"
        );
        std::env::set_var(MODE_ENV, std::ffi::OsString::from_vec(vec![0xff]));
        let e = evaluate_in_build_script(&site()).unwrap_err();
        assert_eq!(
            (e.code(), e.to_string().as_str()),
            (
                "config.invalid",
                "the environment variable HERMET_MODE is not valid UTF-8"
            )
        );
        std::env::remove_var(MODE_ENV);
    }

    #[test]
    fn missing_env_is_a_different_error_and_names_the_variable() {
        let e = evaluate(&Ctx::with_env("dev", []), &site()).unwrap_err();
        assert_eq!(
            (e.code(), e.to_string().as_str()),
            (
                "config.env_missing",
                "the environment variable DEV_DB_ID is not set"
            )
        );
        // An empty value counts as missing
        assert_eq!(
            evaluate(&Ctx::with_env("dev", [("DEV_DB_ID", "")]), &site())
                .unwrap_err()
                .code(),
            "config.env_missing"
        );
    }

    #[test]
    fn env_values_are_read_at_each_evaluation() {
        let a = evaluate(&Ctx::with_env("dev", [("DEV_DB_ID", "one")]), &site()).unwrap();
        let b = evaluate(&Ctx::with_env("dev", [("DEV_DB_ID", "two")]), &site()).unwrap();
        assert!(a.wrangler_json().contains("\"database_id\":\"one\""));
        assert!(b.wrangler_json().contains("\"database_id\":\"two\""));
    }

    #[test]
    fn names_asked_for_are_recorded_whatever_the_outcome() {
        fn reads(ctx: &Ctx) -> Result<Config, ConfigError> {
            let _ = ctx.require_env("B_SET");
            let _ = ctx.require_env("A_MISSING");
            let _ = ctx.require_env("B_SET");
            let _ = ctx.require_env("C_EMPTY");
            Ok(Config::new().worker(Worker::new("w").compatibility_date("2026-11-13")))
        }
        let ctx = Ctx::with_env(
            "default",
            [("B_SET", "x"), ("C_EMPTY", ""), ("NEVER_ASKED", "y")],
        );
        evaluate(&ctx, &Site::new(reads)).unwrap();
        // Sorted, each name once, and only what was asked for
        assert_eq!(ctx.env_read(), ["A_MISSING", "B_SET", "C_EMPTY"]);
        // A failed evaluation still knows which variable it stopped on
        let ctx = Ctx::with_env("dev", []);
        assert_eq!(
            evaluate(&ctx, &site()).unwrap_err().code(),
            "config.env_missing"
        );
        assert_eq!(ctx.env_read(), ["DEV_DB_ID"]);
    }

    #[cfg(unix)]
    #[test]
    fn the_process_environment_is_read_only_for_names_asked_for() {
        use std::os::unix::ffi::OsStringExt;
        let bad = || std::ffi::OsString::from_vec(vec![0xff]);
        // Names used by this test only. An unrelated variable that is not UTF-8 does not matter
        std::env::set_var("HERMET_CONFIG_TEST_UNRELATED", bad());
        std::env::set_var("HERMET_CONFIG_TEST_ID", "from-process");
        fn one(ctx: &Ctx) -> Result<Config, ConfigError> {
            Ok(
                Config::new().worker(Worker::new("w").compatibility_date("2026-11-13").env(
                    DB,
                    bindings::d1().id(ctx.require_env("HERMET_CONFIG_TEST_ID")?),
                )),
            )
        }
        let r = evaluate(&Ctx::from_process("default"), &Site::new(one)).unwrap();
        assert!(r
            .wrangler_json()
            .contains("\"database_id\":\"from-process\""));
        // The variable that is asked for and is not UTF-8 is an error naming it, not a panic
        fn asks_bad(ctx: &Ctx) -> Result<Config, ConfigError> {
            ctx.require_env("HERMET_CONFIG_TEST_UNRELATED")?;
            unreachable!()
        }
        let e = evaluate(&Ctx::from_process("default"), &Site::new(asks_bad)).unwrap_err();
        assert_eq!(
            (e.code(), e.to_string().as_str()),
            (
                "config.invalid",
                "the environment variable HERMET_CONFIG_TEST_UNRELATED is not valid UTF-8"
            )
        );
    }

    #[test]
    fn what_hermet_owns_is_always_written_and_the_site_cannot_change_it() {
        let json = evaluate(&Ctx::with_env("default", []), &site())
            .unwrap()
            .wrangler_json();
        assert!(json.contains(r#""main":"build/index.js""#), "{json}");
        // The cache is shared by the Worker's versions: Hermet puts the version, or what a kept page was made of, in the key itself
        assert!(
            json.contains(r#""cache":{"enabled":true,"cross_version_cache":true}"#),
            "{json}"
        );
        assert!(
            json.contains(r#""version_metadata":{"binding":"HERMET_WORKER_VERSION"}"#),
            "{json}"
        );
        // The Gate bypasses the cache, the Shared Renderer goes through it
        assert!(json.contains(r#""exports":{"default":{"type":"worker","cache":{"enabled":false}},"SharedRenderer":{"type":"worker","cache":{"enabled":true}}}"#), "{json}");
        // Public files: not in the Wrangler-shaped configuration (the reader adds the directory when the site has them)
        assert!(!json.contains("\"assets\""), "{json}");
    }

    #[test]
    fn the_whole_configuration_in_wranglers_shape() {
        const KV: Kv = Kv::binding("KV");
        const BUCKET: R2 = R2::binding("BUCKET");
        fn full(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(Config::new()
                .account_id("acc")
                .build(Build::worker_build().release().features(["x"]))
                .worker(
                    Worker::new("w")
                        .compatibility_date("2026-11-13")
                        .compatibility_flags(["global_fetch_strictly_public"])
                        .observability(Json::obj([("enabled", Json::Bool(true))]))
                        .assets(Assets::new().not_found_handling("404-page"))
                        .env("ASSETS", bindings::assets())
                        .env("GREETING", bindings::text("hi \"there\""))
                        .env("LIMITS", bindings::json(Json::obj([("max", Json::Int(3))])))
                        .env(DB, bindings::d1().id("d").name("dn"))
                        .env(KV, bindings::kv().id("k"))
                        .env(BUCKET, bindings::r2().name("b").jurisdiction("eu"))
                        .triggers([triggers::scheduled("0 * * * *")])
                        .workers_dev(true)
                        .preview_urls(false),
                ))
        }
        let r = evaluate(&Ctx::with_env("default", []), &Site::new(full)).unwrap();
        assert_eq!(
            r.wrangler_json(),
            concat!(
                r#"{"name":"w","main":"build/index.js","account_id":"acc","compatibility_date":"2026-11-13","compatibility_flags":["global_fetch_strictly_public"],"#,
                r#""workers_dev":true,"preview_urls":false,"build":{"command":"worker-build --release --features x"},"cache":{"enabled":true,"cross_version_cache":true},"#,
                r#""exports":{"default":{"type":"worker","cache":{"enabled":false}},"SharedRenderer":{"type":"worker","cache":{"enabled":true}}},"version_metadata":{"binding":"HERMET_WORKER_VERSION"},"#,
                r#""vars":{"GREETING":"hi \"there\"","LIMITS":{"max":3}},"#,
                r#""d1_databases":[{"binding":"DB","database_id":"d","database_name":"dn"}],"kv_namespaces":[{"binding":"KV","id":"k"}],"#,
                r#""r2_buckets":[{"binding":"BUCKET","bucket_name":"b","jurisdiction":"eu"}],"triggers":{"crons":["0 * * * *"]},"observability":{"enabled":true}}"#
            )
        );
        assert_eq!(
            r.assets_json(),
            r#"{"binding":"ASSETS","not_found_handling":"404-page"}"#
        );
        assert_eq!(
            r.to_json(),
            format!(
                "{{\"mode\":\"default\",\"wrangler\":{},\"assets\":{}}}",
                r.wrangler_json(),
                r.assets_json()
            )
        );
        // Config::web_analytics(): one more key, beside Wrangler's settings and not among them; absent when not asked for
        fn analytics(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(Config::new()
                .web_analytics()
                .worker(Worker::new("x").compatibility_date("2026-11-13")))
        }
        let a = evaluate(&Ctx::with_env("default", []), &Site::new(analytics)).unwrap();
        assert_eq!(
            a.to_json(),
            format!(
                "{{\"mode\":\"default\",\"wrangler\":{},\"assets\":{},\"web_analytics\":true}}",
                a.wrangler_json(),
                a.assets_json()
            )
        );
        assert!(
            !a.wrangler_json().contains("web_analytics") && !r.to_json().contains("web_analytics")
        );
        // The smallest: unset settings are left out (the reader applies Wrangler's defaults), the cron list is always there
        let small = check(Worker::new("w"), "2026-11-13").unwrap();
        assert_eq!(
            small.wrangler_json(),
            concat!(
                r#"{"name":"w","main":"build/index.js","compatibility_date":"2026-11-13","build":{"command":"worker-build --release"},"cache":{"enabled":true,"cross_version_cache":true},"#,
                r#""exports":{"default":{"type":"worker","cache":{"enabled":false}},"SharedRenderer":{"type":"worker","cache":{"enabled":true}}},"version_metadata":{"binding":"HERMET_WORKER_VERSION"},"triggers":{"crons":[]}}"#
            )
        );
        assert_eq!(small.assets_json(), "{}");
    }

    #[test]
    fn invalid_configurations_stop() {
        fn no_worker(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(Config::new())
        }
        fn old_date(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(Config::new().worker(Worker::new("w").compatibility_date("2025-11-16")))
        }
        fn twice(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(Config::new().worker(
                Worker::new("w")
                    .compatibility_date("2026-11-13")
                    .env(DB, bindings::d1().id("a"))
                    .env("DB", bindings::text("x")),
            ))
        }
        fn bad_name(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(Config::new().worker(Worker::new("Shop_1").compatibility_date("2026-11-13")))
        }
        fn own_rule(ctx: &Ctx) -> Result<Config, ConfigError> {
            // A site's own validation in a mode's function
            Err(ConfigError::Invalid(format!(
                "mode {} needs a region",
                ctx.mode()
            )))
        }
        for (f, code) in [
            (no_worker as ConfigFn, "config.invalid"),
            (old_date, "config.compatibility_date_old"),
            (twice, "config.invalid"),
            (bad_name, "deploy.name_invalid"),
            (own_rule, "config.invalid"),
        ] {
            assert_eq!(
                evaluate(&Ctx::with_env("default", []), &Site::new(f))
                    .unwrap_err()
                    .code(),
                code
            );
        }
    }

    /// A mistake that calls for something different from whoever reads the code has a code of its own; where wrangler.toml
    /// has a check of the same meaning, the code is that check's. Everything else is `config.invalid`.
    #[test]
    fn mistakes_a_caller_handles_differently_have_their_own_codes() {
        thread_local! { static CASE: RefCell<Option<Config>> = const { RefCell::new(None) }; }
        fn from_case(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(CASE.with(|c| c.borrow().clone().unwrap()))
        }
        let code = |config: Config| {
            CASE.with(|c| *c.borrow_mut() = Some(config));
            let e = evaluate(&Ctx::with_env("default", []), &Site::new(from_case)).unwrap_err();
            (e.code(), e.to_string())
        };
        let w = |name: &str| Worker::new(name).compatibility_date("2026-11-13");
        let cases = [
            // The date: none, not a date (correct the value), a date that is too early (use a later one; the text says which)
            (
                Config::new().worker(Worker::new("w")),
                "config.compatibility_date_missing",
                "is not set",
            ),
            (
                Config::new().worker(Worker::new("w").compatibility_date("2026-13-40")),
                "config.compatibility_date_invalid",
                "is not a date",
            ),
            (
                Config::new().worker(Worker::new("w").compatibility_date("13 Nov 2026")),
                "config.compatibility_date_invalid",
                "is not a date",
            ),
            (
                Config::new().worker(Worker::new("w").compatibility_date("2025-11-16")),
                "config.compatibility_date_old",
                "Use 2025-11-17 or later",
            ),
            // A placeholder left in: the Worker name, a storage ID, the account
            (
                Config::new().worker(w("<your-name>")),
                "deploy.placeholder",
                "the Worker name",
            ),
            (
                Config::new().worker(w("w").env(DB, bindings::d1().id("<database-id>"))),
                "deploy.placeholder",
                "<database-id>",
            ),
            (
                Config::new().account_id("<account-id>").worker(w("w")),
                "deploy.placeholder",
                "<account-id>",
            ),
            // The same tests as the deploy checks of a wrangler.toml site
            (
                Config::new().worker(w("Shop_1")),
                "deploy.name_invalid",
                "is not usable",
            ),
            (
                Config::new().account_id("a/b").worker(w("w")),
                "deploy.account_id_invalid",
                "alphanumeric",
            ),
            // No code of its own
            (
                Config::new().worker(w("w").env(DB, bindings::d1().id(""))),
                "config.invalid",
                "is empty",
            ),
            (Config::new(), "config.invalid", "has no Worker"),
        ];
        for (config, expected, text) in cases {
            let (got, message) = code(config);
            assert_eq!(got, expected, "{message}");
            assert!(message.contains(text), "{expected}: {message}");
        }
    }

    /// One Worker, with the given change, evaluated as `default`.
    fn check(worker: Worker, date: &str) -> Result<Resolved, ConfigError> {
        thread_local! { static CASE: RefCell<Option<Config>> = const { RefCell::new(None) }; }
        fn from_case(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(CASE.with(|c| c.borrow().clone().unwrap()))
        }
        CASE.with(|c| {
            *c.borrow_mut() = Some(Config::new().worker(worker.compatibility_date(date)))
        });
        evaluate(&Ctx::with_env("default", []), &Site::new(from_case))
    }
    fn why(r: Result<Resolved, ConfigError>) -> String {
        // The text only; which code each kind of mistake has is in mistakes_a_caller_handles_differently_have_their_own_codes
        r.unwrap_err().to_string()
    }

    #[test]
    fn a_worker_name_must_be_a_usable_host_name() {
        for name in [
            "shop-",
            "-shop",
            "-",
            "alice-",
            "Shop",
            "shop_1",
            "",
            &"a".repeat(64),
        ] {
            assert!(
                why(check(Worker::new(name), "2026-11-13")).contains("is not usable"),
                "{name:?}"
            );
        }
        for name in ["shop", "shop-dev-alice", "a", "0", &"a".repeat(63)] {
            assert!(check(Worker::new(name), "2026-11-13").is_ok(), "{name:?}");
        }
        assert_eq!(
            why(check(Worker::new("hermet-<your-name>"), "2026-11-13")),
            "the Worker name \"hermet-<your-name>\" is still a placeholder (<…>)"
        );
    }

    #[test]
    fn storage_left_empty_or_as_the_placeholder_stops() {
        const KV: Kv = Kv::binding("KV");
        const BUCKET: R2 = R2::binding("BUCKET");
        let w = || Worker::new("w");
        let cases: Vec<(Worker, &str)> = vec![
            (
                w().env(DB, bindings::d1().id("")),
                "the database ID of DB is empty",
            ),
            // Not given at all: the message says which call to add
            (
                w().env(DB, bindings::d1()),
                "the database ID of DB is not given: add .id(…) to bindings::d1()",
            ),
            (
                w().env(DB, bindings::d1().name("my-db")),
                "the database ID of DB is not given: add .id(…) to bindings::d1()",
            ),
            (
                w().env(Kv::binding("K"), bindings::kv()),
                "the namespace ID of K is not given: add .id(…) to bindings::kv()",
            ),
            (
                w().env(R2::binding("B"), bindings::r2().jurisdiction("eu")),
                "the bucket name of B is not given: add .name(…) to bindings::r2()",
            ),
            (
                w().env(DB, bindings::d1().id("   ")),
                "the database ID of DB is empty",
            ),
            (
                w().env(DB, bindings::d1().id("<database-id>")),
                "the database ID of DB (\"<database-id>\") is still a placeholder (<…>)",
            ),
            (
                w().env(DB, bindings::d1().id("abc ")),
                "the database ID of DB (\"abc \") starts or ends with whitespace",
            ),
            (
                w().env(DB, bindings::d1().id("abc").name("<your-db>")),
                "the database name of DB (\"<your-db>\") is still a placeholder (<…>)",
            ),
            (
                w().env(KV, bindings::kv().id("")),
                "the namespace ID of KV is empty",
            ),
            (
                w().env(KV, bindings::kv().id("<kv-id>")),
                "the namespace ID of KV (\"<kv-id>\") is still a placeholder (<…>)",
            ),
            (
                w().env(BUCKET, bindings::r2().name("")),
                "the bucket name of BUCKET is empty",
            ),
            (
                w().env(BUCKET, bindings::r2().name("data").jurisdiction("")),
                "the jurisdiction of BUCKET is empty",
            ),
            (
                w().env(BUCKET, bindings::r2().name("<bucket>")),
                "the bucket name of BUCKET (\"<bucket>\") is still a placeholder (<…>)",
            ),
        ];
        for (worker, text) in cases {
            assert_eq!(why(check(worker, "2026-11-13")), text);
        }
        assert!(check(
            w().env(DB, bindings::d1().id("abc").name("shop"))
                .env(KV, bindings::kv().id("k"))
                .env(BUCKET, bindings::r2().name("data").jurisdiction("eu")),
            "2026-11-13"
        )
        .is_ok());
    }

    #[test]
    fn the_account_observability_and_assets_settings_are_checked() {
        thread_local! { static CASE: RefCell<Option<Config>> = const { RefCell::new(None) }; }
        fn from_case(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(CASE.with(|c| c.borrow().clone().unwrap()))
        }
        let eval = |config: Config| {
            CASE.with(|c| *c.borrow_mut() = Some(config));
            evaluate(&Ctx::with_env("default", []), &Site::new(from_case))
        };
        let okw = || {
            Worker::new("w")
                .compatibility_date("2026-11-13")
                .env(DB, bindings::d1().id("d"))
                .env("GREETING", bindings::text("hi"))
        };
        let ok = || base().worker(okw());
        let cases: Vec<(Config, &str)> = vec![
            (ok().account_id(""), "account_id is empty"),
            (ok().account_id("  "), "account_id is empty"),
            (ok().account_id("<your-account-id>"), "account_id (\"<your-account-id>\") is still a placeholder (<…>)"),
            (ok().account_id("abc "), "account_id (\"abc \") must be a string of alphanumeric characters (the Cloudflare account ID)"),
            // It goes into the API path
            (ok().account_id("../evil"), "account_id (\"../evil\") must be a string of alphanumeric characters (the Cloudflare account ID)"),
            (ok().account_id("abc/def"), "account_id (\"abc/def\") must be a string of alphanumeric characters (the Cloudflare account ID)"),
            (base().worker(okw().compatibility_flags([""])), "a compatibility flag is empty"),
            (base().worker(okw().compatibility_flags([" x"])), "a compatibility flag (\" x\") starts or ends with whitespace"),
            (base().worker(Worker::new("w").compatibility_date("2026-11-13").env("", bindings::text("x"))), "the binding name \"\" is not usable: a letter or _ first, then letters, digits and _"),
            (base().worker(Worker::new("w").compatibility_date("2026-11-13").env(" A", bindings::json(Json::Int(1)))), "the binding name \" A\" is not usable: a letter or _ first, then letters, digits and _"),
            (base().worker(Worker::new("w").compatibility_date("2026-11-13").triggers([triggers::scheduled("")])), "a cron expression is empty"),
            (ok().build(Build::worker_build().features(["a b"])), "the build feature \"a b\" is not usable: letters, digits, _, - and / only, not starting with -"),
            (ok().build(Build::worker_build().features([""])), "the build feature \"\" is not usable: letters, digits, _, - and / only, not starting with -"),
            (ok().build(Build::worker_build().features(["--release"])), "the build feature \"--release\" is not usable: letters, digits, _, - and / only, not starting with -"),
            (ok().build(Build::worker_build().features(["-x"])), "the build feature \"-x\" is not usable: letters, digits, _, - and / only, not starting with -"),
            (ok().build(Build::worker_build().features(["x;rm"])), "the build feature \"x;rm\" is not usable: letters, digits, _, - and / only, not starting with -"),
            (base().worker(okw().observability(Json::Bool(true))), "observability must be a JSON object (Json::obj([...]))"),
            (base().worker(okw().observability(Json::Str("on".into()))), "observability must be a JSON object (Json::obj([...]))"),
            (base().worker(okw().env("", bindings::assets())), "the binding name \"\" is not usable: a letter or _ first, then letters, digits and _"),
            (base().worker(okw().env("<name>", bindings::assets())), "the binding name \"<name>\" is still a placeholder (<…>)"),
            (base().worker(okw().env("a b", bindings::assets())), "the binding name \"a b\" is not usable: a letter or _ first, then letters, digits and _"),
            // Storage binding names and var names: the same rule
            (base().worker(Worker::new("w").compatibility_date("2026-11-13").env(D1::binding(""), bindings::d1().id("d"))), "the binding name \"\" is not usable: a letter or _ first, then letters, digits and _"),
            (base().worker(Worker::new("w").compatibility_date("2026-11-13").env(D1::binding("my db"), bindings::d1().id("d"))), "the binding name \"my db\" is not usable: a letter or _ first, then letters, digits and _"),
            (base().worker(Worker::new("w").compatibility_date("2026-11-13").env(Kv::binding("1ST"), bindings::kv().id("k"))), "the binding name \"1ST\" is not usable: a letter or _ first, then letters, digits and _"),
            (base().worker(Worker::new("w").compatibility_date("2026-11-13").env(R2::binding("A-B"), bindings::r2().name("b"))), "the binding name \"A-B\" is not usable: a letter or _ first, then letters, digits and _"),
            (base().worker(Worker::new("w").compatibility_date("2026-11-13").env("a\tb", bindings::text("x"))), "the binding name \"a\\tb\" is not usable: a letter or _ first, then letters, digits and _"),
            // A key twice in one JSON object, at any depth
            (base().worker(Worker::new("w").compatibility_date("2026-11-13").env("X", bindings::json(Json::obj([("a", Json::Int(1)), ("a", Json::Int(2))])))), "the env entry X has the key \"a\" twice in one JSON object"),
            (base().worker(Worker::new("w").compatibility_date("2026-11-13").env("X", bindings::json(Json::arr([Json::obj([("in", Json::obj([("k", Json::Int(1)), ("k", Json::Int(2))]))])])))), "the env entry X has the key \"k\" twice in one JSON object"),
            (base().worker(okw().observability(Json::obj([("enabled", Json::Bool(true)), ("enabled", Json::Bool(false))]))), "observability has the key \"enabled\" twice in one JSON object"),
            (base().worker(okw().observability(Json::obj([("head_sampling_rate", Json::Float(f64::NAN))]))), "observability contains a number that is not finite (NaN or an infinity), which JSON cannot represent"),
            (base().worker(Worker::new("w").compatibility_date("2026-11-13").env("X", bindings::json(Json::arr([Json::obj([("r", Json::Float(f64::INFINITY))])])))), "the env entry X contains a number that is not finite (NaN or an infinity), which JSON cannot represent"),
            // The assets binding shares the namespace of vars and storage
            (base().worker(okw().env("DB", bindings::assets())), "the binding name DB is used twice"),
            (base().worker(okw().env("GREETING", bindings::assets())), "the binding name GREETING is used twice"),
            // The name of the binding Hermet adds is not the site's to use, whatever the kind
            (base().worker(okw().env("HERMET_WORKER_VERSION", bindings::text("x"))), "the binding name HERMET_WORKER_VERSION is Hermet's own (the Worker reads its version from it). Use another name"),
            (base().worker(okw().env(Kv::binding("HERMET_WORKER_VERSION"), bindings::kv().id("k"))), "the binding name HERMET_WORKER_VERSION is Hermet's own (the Worker reads its version from it). Use another name"),
            // Nor are the names of the session keys (secrets that hermet deploy makes)
            (base().worker(okw().env("HERMET_SESSION_KEY_1", bindings::text("x"))), "the binding name HERMET_SESSION_KEY_1 is Hermet's own (a session key: a secret that `hermet deploy` makes, never a value in this file). Use another name"),
            (base().worker(okw().env(Kv::binding("HERMET_SESSION_KEY_OLD"), bindings::kv().id("k"))), "the binding name HERMET_SESSION_KEY_OLD is Hermet's own (a session key: a secret that `hermet deploy` makes, never a value in this file). Use another name"),
            (base().worker(okw().assets(Assets::new().html_handling("sometimes"))), "assets html_handling is \"sometimes\". It must be one of: auto-trailing-slash, force-trailing-slash, drop-trailing-slash, none"),
            (base().worker(okw().assets(Assets::new().not_found_handling("spa"))), "assets not_found_handling is \"spa\". It must be one of: single-page-application, 404-page, none"),
        ];
        for (config, text) in cases {
            assert_eq!(why(eval(config)), text);
        }
        assert!(eval(
            base().account_id("acc").worker(
                okw()
                    .observability(Json::obj([("enabled", Json::Bool(true))]))
                    .env("ASSETS", bindings::assets())
                    .assets(
                        Assets::new()
                            .html_handling("none")
                            .not_found_handling("404-page")
                    )
            )
        )
        .is_ok());
        // A plain name can be a String, owned or borrowed (a name built at evaluation time)
        let name = String::from("FLAG_alice");
        let r = eval(
            base().worker(
                okw()
                    .env(&name, bindings::text("on"))
                    .env(name.clone(), bindings::json(Json::Int(1)))
                    .env(String::from("FILES"), bindings::assets()),
            ),
        )
        .unwrap_err();
        assert_eq!(r.to_string(), "the binding name FLAG_alice is used twice");
        assert!(eval(
            base().worker(
                okw()
                    .env(&name, bindings::text("on"))
                    .env(String::from("FILES"), bindings::assets())
            )
        )
        .unwrap()
        .wrangler_json()
        .contains(r#""FLAG_alice":"on""#));
        // One Worker has one assets binding
        assert_eq!(
            why(eval(
                base().worker(
                    okw()
                        .env("ASSETS", bindings::assets())
                        .env("FILES", bindings::assets())
                )
            )),
            "the assets binding is given twice (ASSETS, FILES). A Worker has one"
        );
    }

    #[test]
    fn the_compatibility_date_must_be_a_real_date() {
        for date in [
            "2025-2-01",
            "latest",
            "2026/11/13",
            "2026-13-01",
            "2026-00-10",
            "2026-11-00",
            "2026-11-31",
            "2026-02-29",
            "2026-02-30",
            "2100-02-29",
            "2026-99-99",
            "２０２６-11-13",
            " 2026-11-13",
            "2026-11-13 ",
            "",
        ] {
            assert_eq!(
                why(check(Worker::new("w"), date)),
                format!("compatibility_date \"{date}\" is not a date (YYYY-MM-DD)"),
                "{date:?}"
            );
        }
        // Real dates: the last day of a month, 29 February in leap years (2028, and 2400 by the 400-year rule), the minimum itself
        for date in [
            "2026-11-30",
            "2026-12-31",
            "2028-02-29",
            "2400-02-29",
            MIN_COMPATIBILITY_DATE,
        ] {
            assert!(check(Worker::new("w"), date).is_ok(), "{date}");
        }
        // A real date older than the minimum is a different message
        assert_eq!(
            why(check(Worker::new("w"), "2025-11-16")),
            "compatibility_date is too old (2025-11-16). Use 2025-11-17 or later"
        );
    }

    /// The Images binding: one, with no settings
    #[test]
    fn the_images_binding() {
        const IMAGES: Images = Images::binding("IMAGES");
        let eval = |f: ConfigFn| evaluate(&Ctx::with_env("default", []), &Site::new(f));
        fn one(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(Config::new().worker(
                Worker::new("w")
                    .compatibility_date("2026-11-13")
                    .env(IMAGES, bindings::images()),
            ))
        }
        fn two(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(Config::new().worker(
                Worker::new("w")
                    .compatibility_date("2026-11-13")
                    .env(IMAGES, bindings::images())
                    .env(Images::binding("SECOND"), bindings::images()),
            ))
        }
        let json = eval(one).unwrap().wrangler_json();
        assert!(json.contains(r#""images":{"binding":"IMAGES"}"#), "{json}");
        let why = eval(two).unwrap_err().to_string();
        assert!(
            why.contains("the Cloudflare Images binding is given twice (IMAGES, SECOND)"),
            "{why}"
        );
    }

    /// The Workers AI binding: one, with no settings, the same kind in every mode
    #[test]
    fn the_workers_ai_binding() {
        const AI: Ai = Ai::binding("AI");
        let eval = |f: ConfigFn| evaluate(&Ctx::with_env("default", []), &Site::new(f));
        fn one(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(Config::new().worker(
                Worker::new("w")
                    .compatibility_date("2026-11-13")
                    .env(AI, bindings::ai()),
            ))
        }
        fn two(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(Config::new().worker(
                Worker::new("w")
                    .compatibility_date("2026-11-13")
                    .env(AI, bindings::ai())
                    .env(Ai::binding("SECOND"), bindings::ai()),
            ))
        }
        fn none(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(Config::new().worker(Worker::new("w").compatibility_date("2026-11-13")))
        }
        let json = eval(one).unwrap().wrangler_json();
        assert!(json.contains(r#""ai":{"binding":"AI"}"#), "{json}");
        assert!(!eval(none).unwrap().wrangler_json().contains("\"ai\""));
        let why = eval(two).unwrap_err().to_string();
        assert!(
            why.contains("the Workers AI binding is given twice (AI, SECOND)"),
            "{why}"
        );
        let all: Vec<Resolved> = ["default", "dev"]
            .iter()
            .map(|mode| {
                evaluate(&Ctx::with_env(mode, []), &Site::new(one).mode("dev", none)).unwrap()
            })
            .collect();
        let why = check_same_bindings(&all).unwrap_err().to_string();
        assert!(
            why.contains(
                "the binding AI (a Workers AI binding) is in mode default and not in mode dev"
            ),
            "{why}"
        );
    }

    /// A queue to send to is a binding; a queue to receive from is a trigger, under a name of the site's
    #[test]
    fn queues_to_send_to_and_to_receive_from() {
        const JOBS: Queue = Queue::binding("JOBS");
        const NOTIFY: Consumer = Consumer::named("NOTIFY");
        const DEAD: Consumer = Consumer::named("DEAD");
        let w = || Worker::new("w");
        let json = check(
            w().env(JOBS, bindings::queue().name("my-site-jobs")),
            "2026-11-13",
        )
        .unwrap()
        .wrangler_json();
        assert!(json.contains(r#""queues":{"producers":[{"binding":"JOBS","queue":"my-site-jobs"}],"consumers":[]}"#), "{json}");
        // A Worker that only receives has no binding. Settings left out are not written (Cloudflare's defaults apply)
        let json = check(
            w().triggers([triggers::queue(NOTIFY).name("my-site-jobs")]),
            "2026-11-13",
        )
        .unwrap()
        .wrangler_json();
        assert!(json.contains(r#""queues":{"producers":[],"consumers":[{"consumer":"NOTIFY","queue":"my-site-jobs"}]}"#), "{json}");
        let full = triggers::queue(NOTIFY)
            .name("my-site-jobs")
            .max_batch_size(25)
            .max_batch_timeout(0)
            .max_retries(3)
            .dead_letter_queue("my-site-jobs-dead")
            .max_concurrency(1)
            .retry_delay(300);
        let json = check(
            w().env(JOBS, bindings::queue().name("my-site-jobs"))
                .triggers([
                    triggers::scheduled("0 * * * *"),
                    full.clone(),
                    triggers::queue(DEAD).name("my-site-jobs-dead"),
                ]),
            "2026-11-13",
        )
        .unwrap()
        .wrangler_json();
        assert!(
            json.contains(concat!(
                r#""queues":{"producers":[{"binding":"JOBS","queue":"my-site-jobs"}],"consumers":["#,
                r#"{"consumer":"NOTIFY","queue":"my-site-jobs","max_batch_size":25,"max_batch_timeout":0,"max_retries":3,"max_concurrency":1,"retry_delay":300,"dead_letter_queue":"my-site-jobs-dead"},"#,
                r#"{"consumer":"DEAD","queue":"my-site-jobs-dead"}]}"#
            )),
            "{json}"
        );
        assert!(
            json.contains(r#""triggers":{"crons":["0 * * * *"]}"#),
            "{json}"
        );
        // A site without a queue: the key is not written
        assert!(!check(w(), "2026-11-13")
            .unwrap()
            .wrangler_json()
            .contains("queues"));

        let why = |r: Result<Resolved, ConfigError>| r.unwrap_err().to_string();
        assert_eq!(
            why(check(w().env(JOBS, bindings::queue()), "2026-11-13")),
            "the queue of JOBS is not given: add .name(…) to bindings::queue()"
        );
        assert_eq!(
            why(check(
                w().env(JOBS, bindings::queue().name("")),
                "2026-11-13"
            )),
            "the queue of JOBS is empty"
        );
        assert_eq!(
            why(check(
                w().env(JOBS, bindings::queue().name("<your-queue>")),
                "2026-11-13"
            )),
            "the queue of JOBS (\"<your-queue>\") is still a placeholder (<…>)"
        );
        assert_eq!(
            why(check(
                w().env(JOBS, bindings::queue().name("q"))
                    .env("JOBS", bindings::text("x")),
                "2026-11-13"
            )),
            "the binding name JOBS is used twice"
        );
        let q = || triggers::queue(NOTIFY).name("q");
        let cases: Vec<(Vec<triggers::Trigger>, &str)> = vec![
            (vec![triggers::queue(NOTIFY)], "the queue of the consumer NOTIFY is not given: add .name(…) to triggers::queue(NOTIFY)"),
            (vec![triggers::queue(NOTIFY).name(" q")], "the queue of the consumer NOTIFY (\" q\") starts or ends with whitespace"),
            (vec![triggers::queue(NOTIFY).name("<queue>")], "the queue of the consumer NOTIFY (\"<queue>\") is still a placeholder (<…>)"),
            (vec![q().dead_letter_queue("")], "the dead letter queue of the consumer NOTIFY is empty"),
            (vec![q().dead_letter_queue("q")], "the dead letter queue of the consumer NOTIFY is its own queue (q): a message that failed its last retry would be delivered again without end. Name another queue"),
            (vec![q().max_batch_size(0)], "max_batch_size of the consumer NOTIFY is 0. Cloudflare takes 1 to 100"),
            (vec![q().max_batch_size(101)], "max_batch_size of the consumer NOTIFY is 101. Cloudflare takes 1 to 100"),
            (vec![q().max_batch_timeout(61)], "max_batch_timeout of the consumer NOTIFY is 61 seconds. Cloudflare takes 0 to 60"),
            (vec![q().max_retries(101)], "max_retries of the consumer NOTIFY is 101. Cloudflare takes 0 to 100"),
            (vec![q().max_concurrency(0)], "max_concurrency of the consumer NOTIFY is 0. Cloudflare takes 1 to 250"),
            (vec![q().max_concurrency(251)], "max_concurrency of the consumer NOTIFY is 251. Cloudflare takes 1 to 250"),
            (vec![q().retry_delay(86_401)], "retry_delay of the consumer NOTIFY is 86401 seconds. Cloudflare takes 0 to 86400 (one day)"),
            (vec![triggers::scheduled("0 * * * *").retry_delay(60)], "triggers::scheduled(\"0 * * * *\") has .retry_delay(…), which is a setting of triggers::queue(…)"),
            (vec![q().dead_letter_queue("d"), triggers::queue(DEAD).name("d").dead_letter_queue("q")], "the dead letter queues of the consumers NOTIFY, DEAD form a ring (q → d → q): a message that failed its last retry in each of them would be delivered again without end. Name another queue"),
            // A longer ring, entered from a consumer that is not part of it: the ring is named, not the way into it
            (vec![triggers::queue(Consumer::named("IN")).name("in").dead_letter_queue("q"), q().dead_letter_queue("d"), triggers::queue(DEAD).name("d").dead_letter_queue("e"), triggers::queue(Consumer::named("LAST")).name("e").dead_letter_queue("q")], "the dead letter queues of the consumers NOTIFY, DEAD, LAST form a ring (q → d → e → q): a message that failed its last retry in each of them would be delivered again without end. Name another queue"),
            (vec![q(), triggers::queue(NOTIFY).name("other")], "the consumer name NOTIFY is used twice"),
            (vec![q(), triggers::queue(DEAD).name("q")], "the consumers NOTIFY and DEAD name the same queue (q). A Worker receives from a queue once"),
            (vec![triggers::queue(Consumer::named("my-queue")).name("q")], "the consumer name \"my-queue\" is not usable: a letter or _ first, then letters, digits and _"),
            (vec![triggers::queue(Consumer::named("self")).name("q")], "the consumer name \"self\" cannot be a Rust constant. Use another name"),
            (vec![triggers::scheduled("0 * * * *").max_retries(3)], "triggers::scheduled(\"0 * * * *\") has .max_retries(…), which is a setting of triggers::queue(…)"),
        ];
        for (list, want) in cases {
            assert_eq!(why(check(w().triggers(list), "2026-11-13")), want);
        }
        // A chain that ends is not a ring: the dead letter queue of one consumer is received by another, whose own
        // dead letter queue has no consumer here
        assert!(check(
            w().triggers([
                q().dead_letter_queue("d"),
                triggers::queue(DEAD).name("d").dead_letter_queue("e")
            ]),
            "2026-11-13"
        )
        .is_ok());
        // The ends of Cloudflare's ranges are taken
        for t in [
            q().max_concurrency(1).retry_delay(0),
            q().max_concurrency(250).retry_delay(86_400),
        ] {
            assert!(check(w().triggers([t]), "2026-11-13").is_ok());
        }
        // One name cannot be both: the site's code gets one constant for each
        assert_eq!(
            why(check(w().env(JOBS, bindings::queue().name("q")).triggers([triggers::queue(Consumer::named("JOBS")).name("q")]), "2026-11-13")),
            "JOBS names both a binding and a consumer. Give the consumer another name: the site's code gets one constant for each"
        );
        // A second call replaces the list, the consumers with it
        let json = check(
            w().triggers([q()])
                .triggers([triggers::scheduled("0 * * * *")]),
            "2026-11-13",
        )
        .unwrap()
        .wrangler_json();
        assert!(
            !json.contains("queues") && json.contains(r#""crons":["0 * * * *"]"#),
            "{json}"
        );
    }

    /// A queue the Worker stops receiving from is named: a deploy removes the Worker from that queue and no other
    #[test]
    fn queues_to_stop_receiving_from() {
        const NOTIFY: Consumer = Consumer::named("NOTIFY");
        let w = || Worker::new("w");
        // Alone: the Worker receives from no queue any more
        let json = check(
            w().triggers([triggers::queue_detached("old-jobs")]),
            "2026-11-13",
        )
        .unwrap()
        .wrangler_json();
        assert!(
            json.contains(r#""queues":{"producers":[],"consumers":[],"detached":["old-jobs"]}"#),
            "{json}"
        );
        // Beside a consumer of another queue (the queue was renamed), in the order written
        let json = check(
            w().triggers([
                triggers::queue(NOTIFY).name("jobs"),
                triggers::queue_detached("old-jobs"),
                triggers::queue_detached("older-jobs"),
            ]),
            "2026-11-13",
        )
        .unwrap()
        .wrangler_json();
        assert!(json.contains(r#""consumers":[{"consumer":"NOTIFY","queue":"jobs"}],"detached":["old-jobs","older-jobs"]}"#), "{json}");
        // Without one the key is not written
        assert!(!check(
            w().triggers([triggers::queue(NOTIFY).name("jobs")]),
            "2026-11-13"
        )
        .unwrap()
        .wrangler_json()
        .contains("detached"));

        let why = |list: Vec<triggers::Trigger>| {
            check(w().triggers(list), "2026-11-13")
                .unwrap_err()
                .to_string()
        };
        assert_eq!(
            why(vec![triggers::queue_detached("")]),
            "the queue of triggers::queue_detached(…) is empty"
        );
        assert_eq!(
            why(vec![triggers::queue_detached("<queue>")]),
            "the queue of triggers::queue_detached(\"<queue>\") is still a placeholder (<…>)"
        );
        assert_eq!(
            why(vec![triggers::queue_detached("q ")]),
            "the queue of triggers::queue_detached(\"q \") starts or ends with whitespace"
        );
        assert_eq!(
            why(vec![
                triggers::queue_detached("q"),
                triggers::queue_detached("q")
            ]),
            "triggers::queue_detached(\"q\") is written twice"
        );
        assert_eq!(
            why(vec![triggers::queue(NOTIFY).name("q"), triggers::queue_detached("q")]),
            "the queue q is both received from (the consumer NOTIFY) and detached (triggers::queue_detached). Keep one of the two"
        );
        assert_eq!(why(vec![triggers::queue_detached("q").max_retries(3)]), "triggers::queue_detached(\"q\") has .max_retries(…), which is a setting of triggers::queue(…)");
        // A second call replaces the list, this with it
        assert!(!check(
            w().triggers([triggers::queue_detached("q")]).triggers([]),
            "2026-11-13"
        )
        .unwrap()
        .wrangler_json()
        .contains("queues"));
    }

    /// Every mode declares the same consumers, each with a queue of its own choice
    #[test]
    fn modes_must_share_their_consumers() {
        const NOTIFY: Consumer = Consumer::named("NOTIFY");
        fn with(queue: Option<&str>, name: &str) -> Result<Config, ConfigError> {
            let w = Worker::new(name)
                .compatibility_date("2026-11-13")
                .env(DB, bindings::d1().id("id"));
            Ok(base().worker(match queue {
                Some(q) => w.triggers([triggers::queue(NOTIFY).name(q)]),
                None => w,
            }))
        }
        fn production(_: &Ctx) -> Result<Config, ConfigError> {
            with(Some("jobs"), "w")
        }
        fn dev_own_queue(_: &Ctx) -> Result<Config, ConfigError> {
            with(Some("jobs-dev"), "w-dev")
        }
        fn dev_without(_: &Ctx) -> Result<Config, ConfigError> {
            with(None, "w-dev")
        }
        let all = |site: &Site| -> Vec<Resolved> {
            ["default", "dev"]
                .iter()
                .map(|m| evaluate(&Ctx::with_env(m, []), site).unwrap())
                .collect()
        };
        assert!(
            check_same_bindings(&all(&Site::new(production).mode("dev", dev_own_queue))).is_ok()
        );
        let e =
            check_same_bindings(&all(&Site::new(production).mode("dev", dev_without))).unwrap_err();
        assert_eq!(e.code(), "config.bindings_differ");
        assert!(
            e.to_string()
                .starts_with("the consumer NOTIFY is in mode default and not in mode dev."),
            "{e}"
        );
        let e = check_same_bindings(&all(&Site::new(dev_without).mode("dev", dev_own_queue)))
            .unwrap_err();
        assert!(
            e.to_string()
                .starts_with("the consumer NOTIFY is in mode dev and not in mode default."),
            "{e}"
        );
    }

    #[test]
    fn a_rate_limiting_binding() {
        const BRAKE: RateLimit = RateLimit::binding("BRAKE");
        let w = || Worker::new("w");
        let json = check(
            w().env(
                BRAKE,
                bindings::rate_limit().namespace("1001").simple(30, 60),
            ),
            "2026-11-13",
        )
        .unwrap()
        .wrangler_json();
        assert!(json.contains(r#""ratelimits":[{"name":"BRAKE","namespace_id":"1001","simple":{"limit":30,"period":60}}]"#), "{json}");
        let why = |r: Result<Resolved, ConfigError>| r.unwrap_err().to_string();
        let cases: Vec<(bindings::RateLimitBinding, &str)> = vec![
            (bindings::rate_limit().simple(30, 60), "the namespace of BRAKE is not given: add .namespace(…) to bindings::rate_limit()"),
            (bindings::rate_limit().namespace("1001"), "the limit and the period of BRAKE are not given: add .simple(limit, period) to bindings::rate_limit()"),
            (bindings::rate_limit().namespace("").simple(30, 60), "the namespace of BRAKE is empty"),
            (bindings::rate_limit().namespace("<your-namespace>").simple(30, 60), "the namespace of BRAKE (\"<your-namespace>\") is still a placeholder (<…>)"),
            (bindings::rate_limit().namespace(" 1001").simple(30, 60), "the namespace of BRAKE (\" 1001\") starts or ends with whitespace"),
            (bindings::rate_limit().namespace("contact").simple(30, 60), "the namespace of BRAKE (\"contact\") is not a positive whole number (\"1001\")"),
            (bindings::rate_limit().namespace("0").simple(30, 60), "the namespace of BRAKE (\"0\") is not a positive whole number (\"1001\")"),
            (bindings::rate_limit().namespace("-5").simple(30, 60), "the namespace of BRAKE (\"-5\") is not a positive whole number (\"1001\")"),
            (bindings::rate_limit().namespace("1001").simple(0, 60), "the limit of BRAKE is 0: no call would pass. Give a limit of 1 or more"),
            (bindings::rate_limit().namespace("1001").simple(30, 3600), "the period of BRAKE is 3600 seconds. Cloudflare takes 10 or 60"),
        ];
        for (binding, want) in cases {
            assert_eq!(why(check(w().env(BRAKE, binding), "2026-11-13")), want);
        }
        assert_eq!(
            why(check(
                w().env(BRAKE, bindings::rate_limit().namespace("1").simple(1, 10))
                    .env("BRAKE", bindings::text("x")),
                "2026-11-13"
            )),
            "the binding name BRAKE is used twice"
        );
    }

    #[test]
    fn empty_email_lists_are_omitted_independently() {
        const MAIL: Email = Email::binding("MAIL");
        let json = |binding: bindings::SendEmailBinding| {
            check(Worker::new("w").env(MAIL, binding), "2026-11-13")
                .unwrap()
                .wrangler_json()
        };
        let empty: [&str; 0] = [];
        let plain = bindings::send_email()
            .allowed_destination_addresses(empty)
            .allowed_sender_addresses(empty);
        assert_eq!(json(plain), json(bindings::send_email()));

        let fixed = || bindings::send_email().destination_address("owner@example.com");
        assert_eq!(
            json(fixed().allowed_destination_addresses(empty)),
            json(fixed())
        );
        let senders = || bindings::send_email().allowed_sender_addresses(["site@example.com"]);
        assert_eq!(
            json(senders().allowed_destination_addresses(empty)),
            json(senders())
        );
        let recipients =
            || bindings::send_email().allowed_destination_addresses(["owner@example.com"]);
        assert_eq!(
            json(recipients().allowed_sender_addresses(empty)),
            json(recipients())
        );
    }

    #[test]
    fn a_binding_that_sends_email() {
        const MAIL: Email = Email::binding("MAIL");
        let w = || Worker::new("w");
        // Nothing is required; the three restrictions are written when given, under Wrangler's keys
        let plain = check(w().env(MAIL, bindings::send_email()), "2026-11-13")
            .unwrap()
            .wrangler_json();
        assert!(
            plain.contains(r#""send_email":[{"name":"MAIL"}]"#),
            "{plain}"
        );
        let one = bindings::send_email()
            .destination_address("owner@example.com")
            .allowed_sender_addresses(["site@example.com"]);
        let json = check(w().env(MAIL, one), "2026-11-13")
            .unwrap()
            .wrangler_json();
        assert!(json.contains(r#""send_email":[{"name":"MAIL","destination_address":"owner@example.com","allowed_sender_addresses":["site@example.com"]}]"#), "{json}");
        let list = bindings::send_email()
            .allowed_destination_addresses(["a@example.com", "b@example.com"]);
        let json = check(w().env(MAIL, list), "2026-11-13")
            .unwrap()
            .wrangler_json();
        assert!(json.contains(r#""send_email":[{"name":"MAIL","allowed_destination_addresses":["a@example.com","b@example.com"]}]"#), "{json}");
        // One recipient or a list of them: not both on one binding
        let both = bindings::send_email()
            .destination_address("owner@example.com")
            .allowed_destination_addresses(["a@example.com"]);
        assert_eq!(
            why(check(w().env(MAIL, both), "2026-11-13")),
            "MAIL sets both destination_address and allowed_destination_addresses. Use one: destination_address for a single recipient, allowed_destination_addresses for a list"
        );
        // An address that is empty, a placeholder, or not one bare address stops
        let cases: Vec<(bindings::SendEmailBinding, &str)> = vec![
            (bindings::send_email().destination_address(""), "the destination address of MAIL is empty"),
            (bindings::send_email().allowed_destination_addresses([""]), "the allowed destination address of MAIL is empty"),
            (bindings::send_email().allowed_sender_addresses([""]), "the allowed sender address of MAIL is empty"),
            (bindings::send_email().destination_address("<your-address>"), "the destination address of MAIL (\"<your-address>\") is still a placeholder (<…>)"),
            (bindings::send_email().destination_address("owner"), "the destination address of MAIL (\"owner\") is not an email address (name@example.com, without a display name)"),
            (
                bindings::send_email().allowed_destination_addresses(["a@example.com", "A <a@example.com>"]),
                "the allowed destination address of MAIL (\"A <a@example.com>\") is still a placeholder (<…>)",
            ),
            (
                bindings::send_email().allowed_sender_addresses(["a@example.com,b@example.com"]),
                "the allowed sender address of MAIL (\"a@example.com,b@example.com\") is not an email address (name@example.com, without a display name)",
            ),
            (bindings::send_email().allowed_sender_addresses(["a@localhost"]), "the allowed sender address of MAIL (\"a@localhost\") is not an email address (name@example.com, without a display name)"),
        ];
        for (binding, text) in cases {
            assert_eq!(why(check(w().env(MAIL, binding), "2026-11-13")), text);
        }
        // The name shares the Worker's one namespace of bindings
        assert_eq!(
            why(check(
                w().env(MAIL, bindings::send_email())
                    .env("MAIL", bindings::text("x")),
                "2026-11-13"
            )),
            "the binding name MAIL is used twice"
        );
    }

    /// Not written, a value, and Cloudflare's default are three states, and the last call decides.
    #[test]
    fn the_cpu_limit_is_a_value_the_default_or_not_written() {
        let of = |worker: Worker| check(worker, "2026-11-13");
        let w = || Worker::new("w");
        let value = |ms: u32| (format!(r#","limits":{{"cpu_ms":{ms}}}"#), false);
        let default = (String::new(), true);
        for (worker, (limits, is_default)) in [
            (w(), (String::new(), false)),
            (w().cpu_ms(1), value(1)),
            (w().cpu_ms(300_000), value(300_000)),
            (w().cpu_ms_default(), default.clone()),
            (w().cpu_ms(50).cpu_ms(100), value(100)),
            (w().cpu_ms(50).cpu_ms_default(), default),
            (w().cpu_ms_default().cpu_ms(50), value(50)),
        ] {
            let resolved = of(worker).unwrap();
            let (wrangler, json) = (resolved.wrangler_json(), resolved.to_json());
            assert_eq!(wrangler.contains("limits"), !limits.is_empty(), "{json}");
            assert!(wrangler.contains(&limits), "{json}");
            assert_eq!(
                json.contains(r#","cpu_ms_default":true"#),
                is_default,
                "{json}"
            );
            assert!(!wrangler.contains("cpu_ms_default"), "{json}");
        }
        for ms in [0, 300_001] {
            assert_eq!(
                why(of(w().cpu_ms(ms))),
                format!("Worker::cpu_ms is {ms}. It must be from 1 to 300000 (milliseconds). For Cloudflare's default, write .cpu_ms_default()")
            );
        }
    }

    #[test]
    fn floats_are_written_as_floats() {
        fn rates(_: &Ctx) -> Result<Config, ConfigError> {
            let observability = Json::obj([
                ("enabled", Json::Bool(true)),
                ("head_sampling_rate", Json::Float(0.25)),
            ]);
            Ok(base().worker(
                Worker::new("w")
                    .compatibility_date("2026-11-13")
                    .observability(observability)
                    .env(
                        "R",
                        bindings::json(Json::arr([
                            Json::Float(1.0),
                            Json::from(-0.5),
                            Json::Float(1e100),
                            Json::Int(1),
                        ])),
                    ),
            ))
        }
        let json = evaluate(&Ctx::with_env("default", []), &Site::new(rates))
            .unwrap()
            .wrangler_json();
        assert!(
            json.contains(r#""observability":{"enabled":true,"head_sampling_rate":0.25}"#),
            "{json}"
        );
        // 1.0 keeps its point (it is not the integer 1, which is written beside it)
        assert!(json.contains(r#""R":[1.0,-0.5,1e100,1]"#), "{json}");
    }

    #[test]
    fn an_r2_jurisdiction_is_written_when_set_and_left_out_otherwise() {
        const BUCKET: R2 = R2::binding("BUCKET");
        let set = check(
            Worker::new("w").env(BUCKET, bindings::r2().name("data").jurisdiction("eu")),
            "2026-11-13",
        )
        .unwrap()
        .wrangler_json();
        assert!(
            set.contains(
                r#""r2_buckets":[{"binding":"BUCKET","bucket_name":"data","jurisdiction":"eu"}]"#
            ),
            "{set}"
        );
        let unset = check(
            Worker::new("w").env(BUCKET, bindings::r2().name("data")),
            "2026-11-13",
        )
        .unwrap()
        .wrangler_json();
        assert!(
            unset.contains(r#""r2_buckets":[{"binding":"BUCKET","bucket_name":"data"}]"#),
            "{unset}"
        );
        assert!(!unset.contains("jurisdiction"), "{unset}");
    }

    #[test]
    fn modes_must_share_binding_names_and_kinds() {
        const CACHE: Kv = Kv::binding("DB");
        fn dev_with_kv(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(base().worker(
                Worker::new("w-dev")
                    .compatibility_date("2026-11-13")
                    .env(CACHE, bindings::kv().id("k")),
            ))
        }
        let differs = Site::new(default).mode("dev", dev_with_kv);
        let all: Vec<Resolved> = ["default", "dev"]
            .iter()
            .map(|m| evaluate(&Ctx::with_env(m, []), &differs).unwrap())
            .collect();
        let e = check_same_bindings(&all).unwrap_err();
        assert_eq!(e.code(), "config.bindings_differ");
        assert!(
            e.to_string().starts_with(
                "the binding DB is a D1 database in mode default and a KV namespace in mode dev."
            ),
            "{e}"
        );
        // The same name and kind connected to another database is what a mode is for: not a difference
        fn dev_other_db(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(base().worker(
                Worker::new("w-dev")
                    .compatibility_date("2026-11-13")
                    .env(DB, bindings::d1().id("another-database").name("dev-copy")),
            ))
        }
        let other_target = Site::new(default).mode("dev", dev_other_db);
        let all: Vec<Resolved> = ["default", "dev"]
            .iter()
            .map(|m| evaluate(&Ctx::with_env(m, []), &other_target).unwrap())
            .collect();
        assert_ne!(
            all[0].wrangler_json().contains("another-database"),
            all[1].wrangler_json().contains("another-database"),
            "the two modes connect DB to different databases"
        );
        assert_eq!(check_same_bindings(&all), Ok(()));
        // The assets binding is a name the site's code uses too
        fn dev_with_assets(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(base().worker(
                Worker::new("w-dev")
                    .compatibility_date("2026-11-13")
                    .env("ASSETS", bindings::assets())
                    .env(DB, bindings::d1().id("a")),
            ))
        }
        let differs = Site::new(default).mode("dev", dev_with_assets);
        let all: Vec<Resolved> = ["default", "dev"]
            .iter()
            .map(|m| evaluate(&Ctx::with_env(m, []), &differs).unwrap())
            .collect();
        assert_eq!(check_same_bindings(&all).unwrap_err().to_string(), "the binding ASSETS (the assets binding) is in mode dev and not in mode default. Every mode must have the same bindings (the site's code uses one constant for each)");
        let same: Vec<Resolved> = ["default", "dev"]
            .iter()
            .map(|m| evaluate(&Ctx::with_env(m, [("DEV_DB_ID", "x")]), &site()).unwrap())
            .collect();
        assert_eq!(check_same_bindings(&same), Ok(()));
    }

    #[test]
    fn durable_object_classes_and_their_bindings() {
        const COUNTER: DurableObject = DurableObject::binding("COUNTER");
        let w = || Worker::new("w");
        let counter = || exports::durable_object("Counter").storage("sqlite");
        // The class goes beside the Gate and the Shared Renderer in the shape the upload takes, and the binding in Wrangler's
        let json = check(
            w().env(COUNTER, bindings::durable_object().export_name("Counter"))
                .exports([counter()]),
            "2026-11-13",
        )
        .unwrap()
        .wrangler_json();
        assert!(
            json.contains(concat!(
                r#""exports":{"default":{"type":"worker","cache":{"enabled":false}},"SharedRenderer":{"type":"worker","cache":{"enabled":true}},"#,
                r#""Counter":{"type":"durable-object","storage":"sqlite"}}"#
            )),
            "{json}"
        );
        assert!(
            json.contains(
                r#""durable_objects":{"bindings":[{"name":"COUNTER","class_name":"Counter"}]}"#
            ),
            "{json}"
        );
        // A rename and a deletion, as entries beside the class that is exported. A class needs no binding
        let later = [
            exports::durable_object("Room").storage("legacy-kv"),
            exports::durable_object("Counter").renamed_to("Room"),
            exports::durable_object("Unused").deleted(),
        ];
        let json = check(w().exports(later), "2026-11-13")
            .unwrap()
            .wrangler_json();
        assert!(
            json.contains(concat!(
                r#""Room":{"type":"durable-object","storage":"legacy-kv"},"#,
                r#""Counter":{"type":"durable-object","state":"renamed","renamed_to":"Room"},"#,
                r#""Unused":{"type":"durable-object","state":"deleted"}}"#
            )),
            "{json}"
        );
        assert!(!json.contains("durable_objects"), "{json}");
        // A site without a class: the exports are the two of Hermet's, as before
        let json = check(w(), "2026-11-13").unwrap().wrangler_json();
        assert!(json.contains(r#""exports":{"default":{"type":"worker","cache":{"enabled":false}},"SharedRenderer":{"type":"worker","cache":{"enabled":true}}},"#) && !json.contains("durable"), "{json}");
        // The list replaces the one set before
        let json = check(
            w().exports([counter()])
                .exports([exports::durable_object("Room").storage("sqlite")]),
            "2026-11-13",
        )
        .unwrap()
        .wrangler_json();
        assert!(
            json.contains("\"Room\"") && !json.contains("\"Counter\""),
            "{json}"
        );

        let bound = |class: &str| w().env(COUNTER, bindings::durable_object().export_name(class));
        let cases: Vec<(Worker, &str)> = vec![
            // The binding
            (w().env(COUNTER, bindings::durable_object()).exports([counter()]), "the class of COUNTER is not given: add .export_name(…) to bindings::durable_object()"),
            (bound("").exports([counter()]), "the class of COUNTER is empty"),
            (bound("<class>").exports([counter()]), "the class of COUNTER (\"<class>\") is still a placeholder (<…>)"),
            (bound("Counter"), "the binding COUNTER names the class Counter, which Worker::exports does not declare: add .exports([exports::durable_object(\"Counter\").storage(\"sqlite\")]) to the Worker"),
            (bound("Counter").exports([exports::durable_object("Counter").deleted()]), "the binding COUNTER names the class Counter, which Worker::exports declares deleted. Take the binding out as well"),
            (bound("Counter").exports([exports::durable_object("Room").storage("sqlite"), exports::durable_object("Counter").renamed_to("Room")]), "the binding COUNTER names the class Counter, which is renamed to Room. Name the new class in .export_name(…)"),
            // The classes
            (w().exports([exports::durable_object("Counter")]), "exports::durable_object(\"Counter\") says neither where the class keeps its data nor what became of it"),
            (w().exports([counter().deleted()]), "exports::durable_object(\"Counter\") has more than one of .storage(…), .renamed_to(…) and .deleted()"),
            (w().exports([exports::durable_object("Counter").renamed_to("Room").deleted(), exports::durable_object("Room").storage("sqlite")]), "has more than one of"),
            (w().exports([exports::durable_object("Counter").storage("kv")]), "the storage of the class Counter is \"kv\". It must be one of: sqlite, legacy-kv"),
            (w().exports([counter(), counter()]), "the class Counter is declared twice in Worker::exports"),
            (w().exports([counter(), exports::durable_object("Counter").deleted()]), "the class Counter is declared twice in Worker::exports"),
            (w().exports([exports::durable_object("my-class").storage("sqlite")]), "the class name \"my-class\" in Worker::exports is not usable"),
            (w().exports([exports::durable_object("").storage("sqlite")]), "the class name \"\" in Worker::exports is not usable"),
            (w().exports([exports::durable_object("<class>").storage("sqlite")]), "the class name \"<class>\" in Worker::exports is still a placeholder (<…>)"),
            (w().exports([exports::durable_object("SharedRenderer").storage("sqlite")]), "the class name SharedRenderer in Worker::exports is an entry point of Hermet's"),
            (w().exports([exports::durable_object("default").storage("sqlite")]), "the class name default in Worker::exports is an entry point of Hermet's"),
            // A rename names a class the Worker exports
            (w().exports([exports::durable_object("Counter").renamed_to("Room")]), "the class Counter is renamed to Room, which Worker::exports does not declare with a storage: add exports::durable_object(\"Room\").storage(…) to the list"),
            (w().exports([exports::durable_object("Counter").renamed_to("Room"), exports::durable_object("Room").deleted()]), "the class Counter is renamed to Room, which Worker::exports does not declare with a storage"),
            (w().exports([exports::durable_object("Counter").renamed_to("Counter")]), "the class Counter is renamed to itself"),
        ];
        for (worker, text) in cases {
            let message = why(check(worker, "2026-11-13"));
            assert!(message.contains(text), "expected {text:?}: {message}");
        }
        // The binding's name is checked as every binding's is, and shares their one set of names
        assert!(why(check(
            w().env(
                DurableObject::binding("my-counter"),
                bindings::durable_object().export_name("Counter")
            )
            .exports([counter()]),
            "2026-11-13"
        ))
        .contains("the binding name \"my-counter\" is not usable"));
        assert!(why(check(
            bound("Counter")
                .env("COUNTER", bindings::text("x"))
                .exports([counter()]),
            "2026-11-13"
        ))
        .contains("the binding name COUNTER is used twice"));
    }

    #[test]
    fn websocket_routes_and_hermets_two_classes() {
        const COUNTER: DurableObject = DurableObject::binding("COUNTER");
        let w = || Worker::new("w");
        let counter = || exports::durable_object("Counter").storage("sqlite");
        let all = |state: WebSockets| check(w().websockets(state), "2026-11-13").unwrap();
        // On, and stopped with the data kept: the two classes with SQLite storage beside the Gate and the Shared Renderer,
        // and the two bindings Hermet reaches them through in both. The variable says which of the two states it is
        for (state, word) in [
            (WebSockets::Enabled, "enabled"),
            (WebSockets::DisabledKeepData, "disabled-keep-data"),
        ] {
            let (resolved, json) = (all(state), all(state).wrangler_json());
            assert!(
                json.contains(concat!(
                    r#""SharedRenderer":{"type":"worker","cache":{"enabled":true}},"#,
                    r#""HermetWebSocketRoom":{"type":"durable-object","storage":"sqlite"},"HermetWebSocketRegistry":{"type":"durable-object","storage":"sqlite"}}"#
                )),
                "{json}"
            );
            let bound = json.contains(r#""durable_objects":{"bindings":[{"name":"HERMET_WEBSOCKET_ROOM","class_name":"HermetWebSocketRoom"},{"name":"HERMET_WEBSOCKET_REGISTRY","class_name":"HermetWebSocketRegistry"}]}"#);
            assert!(bound, "{json}");
            assert!(
                json.contains(&format!(r#""vars":{{"HERMET_WEBSOCKET_STATE":"{word}"}}"#)),
                "{json}"
            );
            assert_eq!(resolved.websockets(), Some(state));
            assert!(
                resolved
                    .to_json()
                    .ends_with(&format!(",\"websockets\":\"{word}\"}}")),
                "{}",
                resolved.to_json()
            );
        }
        // Deleted: the two classes as deleted entries, and no binding (a class is not deleted while a binding names it)
        let (resolved, json) = (
            all(WebSockets::DeleteData),
            all(WebSockets::DeleteData).wrangler_json(),
        );
        assert!(json.contains(r#""HermetWebSocketRoom":{"type":"durable-object","state":"deleted"},"HermetWebSocketRegistry":{"type":"durable-object","state":"deleted"}}"#), "{json}");
        assert!(
            !json.contains("durable_objects") && !json.contains("HERMET_WEBSOCKET"),
            "{json}"
        );
        assert!(
            resolved
                .to_json()
                .ends_with(",\"websockets\":\"delete-data\"}"),
            "{}",
            resolved.to_json()
        );
        // A mode that does not say: nothing of the two classes, and the resolved configuration as before
        let resolved = check(w(), "2026-11-13").unwrap();
        assert!(
            !resolved.to_json().contains("WebSocket")
                && !resolved.to_json().contains("websockets")
                && resolved.websockets().is_none(),
            "{}",
            resolved.to_json()
        );
        // Beside the site's own class, binding and variable: the site's come first. The last call is the mode's state
        let json = check(
            w().env(COUNTER, bindings::durable_object().export_name("Counter"))
                .env("GREETING", bindings::text("hi"))
                .exports([counter()])
                .websockets(WebSockets::DeleteData)
                .websockets(WebSockets::Enabled),
            "2026-11-13",
        )
        .unwrap()
        .wrangler_json();
        assert!(json.contains(r#""Counter":{"type":"durable-object","storage":"sqlite"},"HermetWebSocketRoom":{"type":"durable-object","storage":"sqlite"},"#), "{json}");
        assert!(json.contains(r#""bindings":[{"name":"COUNTER","class_name":"Counter"},{"name":"HERMET_WEBSOCKET_ROOM","class_name":"HermetWebSocketRoom"},"#), "{json}");
        assert!(
            json.contains(r#""vars":{"GREETING":"hi","HERMET_WEBSOCKET_STATE":"enabled"}"#),
            "{json}"
        );
        // The names are Hermet's, whether or not the mode has WebSocket routes: a class, the new name of a class, the
        // class of a binding, and the name of a binding of any kind
        let cases = [
            (w().exports([exports::durable_object("HermetWebSocketRoom").storage("sqlite")]), "the class name HermetWebSocketRoom in Worker::exports is a class of Hermet's (the site's WebSocket routes run on it). Worker::websockets(…) declares it; give a class of the site's another name"),
            (w().websockets(WebSockets::Enabled).exports([exports::durable_object("HermetWebSocketRegistry").deleted()]), "the class name HermetWebSocketRegistry in Worker::exports is a class of Hermet's"),
            (w().exports([exports::durable_object("Counter").renamed_to("HermetWebSocketRoom")]), "the class Counter is renamed to HermetWebSocketRoom, a class of Hermet's"),
            (w().websockets(WebSockets::Enabled).env(COUNTER, bindings::durable_object().export_name("HermetWebSocketRoom")), "the binding COUNTER names the class HermetWebSocketRoom, a class of Hermet's (the site's WebSocket routes run on it). Only Hermet calls it: take the binding out"),
            (w().env(DurableObject::binding("HERMET_WEBSOCKET_ROOM"), bindings::durable_object().export_name("Counter")).exports([counter()]), "the binding name HERMET_WEBSOCKET_ROOM is Hermet's own (it reaches a class the site's WebSocket routes run on). Use another name"),
            (w().env("HERMET_WEBSOCKET_REGISTRY", bindings::text("x")), "the binding name HERMET_WEBSOCKET_REGISTRY is Hermet's own"),
            (w().env("HERMET_WEBSOCKET_STATE", bindings::text("enabled")), "the binding name HERMET_WEBSOCKET_STATE is Hermet's own (it says which state the site's WebSocket routes are in). Use another name"),
        ];
        for (worker, expected) in cases {
            let said = why(check(worker, "2026-11-13"));
            assert!(said.starts_with(expected), "{said}");
        }
    }

    /// The record of revocations alone (`Worker::revocation_record`), and beside each state of the WebSocket routes.
    #[test]
    fn the_record_of_revocations_without_websocket_routes() {
        let w = || Worker::new("w");
        const ROOM: &str = r#""HermetWebSocketRoom":{"type":"durable-object","#;
        const RECORD: &str = r#""HermetWebSocketRegistry":{"type":"durable-object","#;
        const RECORD_BOUND: &str =
            r#"{"name":"HERMET_WEBSOCKET_REGISTRY","class_name":"HermetWebSocketRegistry"}"#;
        let stored = |class: &str| format!(r#"{class}"storage":"sqlite"}}"#);
        let deleted = |class: &str| format!(r#"{class}"state":"deleted"}}"#);
        // On: the one class with SQLite storage and its binding. No class of the rooms, and no variable that says a
        // state of WebSocket routes
        let resolved = check(
            w().revocation_record(RevocationRecord::Enabled),
            "2026-11-13",
        )
        .unwrap();
        let json = resolved.wrangler_json();
        assert!(
            json.contains(&stored(RECORD))
                && json.contains(&format!(
                    r#""durable_objects":{{"bindings":[{RECORD_BOUND}]}}"#
                )),
            "{json}"
        );
        assert!(
            !json.contains("HermetWebSocketRoom")
                && !json.contains("HERMET_WEBSOCKET_ROOM")
                && !json.contains("HERMET_WEBSOCKET_STATE"),
            "{json}"
        );
        assert_eq!(
            (
                resolved.revocation_record(),
                resolved.websockets(),
                resolved.hermet_classes()
            ),
            (Some(RevocationRecord::Enabled), None, [None, Some(true)])
        );
        assert!(
            !resolved.to_json().contains("revocation_record"),
            "{}",
            resolved.to_json()
        );
        // Deleted: the class as a deleted entry, and no binding
        let resolved = check(
            w().revocation_record(RevocationRecord::DeleteData),
            "2026-11-13",
        )
        .unwrap();
        let json = resolved.wrangler_json();
        assert!(
            json.contains(&deleted(RECORD))
                && !json.contains("durable_objects")
                && !json.contains("HermetWebSocketRoom"),
            "{json}"
        );
        assert_eq!(resolved.hermet_classes(), [None, Some(false)]);
        // A mode that does not say: nothing, and the resolved configuration as before
        let resolved = check(w(), "2026-11-13").unwrap();
        assert!(
            !resolved.to_json().contains("revocation_record")
                && resolved.revocation_record().is_none()
                && resolved.hermet_classes() == [None, None],
            "{}",
            resolved.to_json()
        );
        // Beside WebSocket routes that keep their classes: the routes have the record, and the line changes nothing
        for state in [WebSockets::Enabled, WebSockets::DisabledKeepData] {
            let with = check(
                w().websockets(state)
                    .revocation_record(RevocationRecord::Enabled),
                "2026-11-13",
            )
            .unwrap();
            assert_eq!(
                with.wrangler_json(),
                check(w().websockets(state), "2026-11-13")
                    .unwrap()
                    .wrangler_json()
            );
            assert_eq!(with.hermet_classes(), [Some(true), Some(true)]);
            // ... and they cannot lose it
            let said = why(check(
                w().websockets(state)
                    .revocation_record(RevocationRecord::DeleteData),
                "2026-11-13",
            ));
            assert!(said.starts_with("Worker::revocation_record(RevocationRecord::DeleteData) deletes the record of each user's revocations, and the mode's WebSocket routes keep that class"), "{said}");
        }
        // The routes' data deleted and the record kept: the rooms go, the record stays with its binding
        let resolved = check(
            w().websockets(WebSockets::DeleteData)
                .revocation_record(RevocationRecord::Enabled),
            "2026-11-13",
        )
        .unwrap();
        let json = resolved.wrangler_json();
        assert!(
            json.contains(&deleted(ROOM))
                && json.contains(&stored(RECORD))
                && json.contains(&format!(r#""bindings":[{RECORD_BOUND}]"#)),
            "{json}"
        );
        assert!(
            !json.contains("HERMET_WEBSOCKET_ROOM") && !json.contains("HERMET_WEBSOCKET_STATE"),
            "{json}"
        );
        assert_eq!(resolved.hermet_classes(), [Some(false), Some(true)]);
        // Both deleted
        let resolved = check(
            w().websockets(WebSockets::DeleteData)
                .revocation_record(RevocationRecord::DeleteData),
            "2026-11-13",
        )
        .unwrap();
        assert_eq!(
            resolved.wrangler_json(),
            check(w().websockets(WebSockets::DeleteData), "2026-11-13")
                .unwrap()
                .wrangler_json()
        );
    }

    /// Each mode says its own state of the WebSocket routes: the two classes are not among the classes every mode
    /// must share, as the code that has them is written by the build for the mode
    #[test]
    fn modes_have_their_own_state_of_the_websocket_routes() {
        fn with(name: &str, state: Option<WebSockets>) -> Result<Config, ConfigError> {
            let worker = Worker::new(name)
                .compatibility_date("2026-11-13")
                .env(DB, bindings::d1().id("id"));
            Ok(base().worker(match state {
                Some(state) => worker.websockets(state),
                None => worker,
            }))
        }
        fn on(_: &Ctx) -> Result<Config, ConfigError> {
            with("w", Some(WebSockets::Enabled))
        }
        fn stopped(_: &Ctx) -> Result<Config, ConfigError> {
            with("w-stopped", Some(WebSockets::DisabledKeepData))
        }
        fn deleted(_: &Ctx) -> Result<Config, ConfigError> {
            with("w-deleted", Some(WebSockets::DeleteData))
        }
        fn unsaid(_: &Ctx) -> Result<Config, ConfigError> {
            with("w-unsaid", None)
        }
        let site = Site::new(on)
            .mode("stopped", stopped)
            .mode("deleted", deleted)
            .mode("unsaid", unsaid);
        let all: Vec<Resolved> = ["default", "stopped", "deleted", "unsaid"]
            .iter()
            .map(|m| evaluate(&Ctx::with_env(m, []), &site).unwrap())
            .collect();
        assert_eq!(check_same_bindings(&all), Ok(()));
        assert_eq!(
            all.iter().map(Resolved::websockets).collect::<Vec<_>>(),
            [
                Some(WebSockets::Enabled),
                Some(WebSockets::DisabledKeepData),
                Some(WebSockets::DeleteData),
                None
            ]
        );
    }

    #[test]
    fn modes_must_share_their_durable_object_classes() {
        const COUNTER: DurableObject = DurableObject::binding("COUNTER");
        fn with(name: &str, classes: Vec<exports::Export>) -> Result<Config, ConfigError> {
            Ok(base().worker(
                Worker::new(name)
                    .compatibility_date("2026-11-13")
                    .env(DB, bindings::d1().id("id"))
                    .env(COUNTER, bindings::durable_object().export_name("Room"))
                    .exports(classes),
            ))
        }
        fn production(_: &Ctx) -> Result<Config, ConfigError> {
            // Production still has the objects under the old name and an unused class to delete: its own entries
            with(
                "w",
                vec![
                    exports::durable_object("Room").storage("legacy-kv"),
                    exports::durable_object("Counter").renamed_to("Room"),
                    exports::durable_object("Unused").deleted(),
                ],
            )
        }
        fn dev(_: &Ctx) -> Result<Config, ConfigError> {
            with(
                "w-dev",
                vec![exports::durable_object("Room").storage("sqlite")],
            )
        }
        fn dev_with_more(_: &Ctx) -> Result<Config, ConfigError> {
            with(
                "w-dev",
                vec![
                    exports::durable_object("Room").storage("sqlite"),
                    exports::durable_object("Lobby").storage("sqlite"),
                ],
            )
        }
        fn dev_with_d1(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(base().worker(
                Worker::new("w-dev")
                    .compatibility_date("2026-11-13")
                    .env(DB, bindings::d1().id("id"))
                    .env(D1::binding("COUNTER"), bindings::d1().id("x")),
            ))
        }
        let all = |site: &Site| -> Vec<Resolved> {
            ["default", "dev"]
                .iter()
                .map(|m| evaluate(&Ctx::with_env(m, []), site).unwrap())
                .collect()
        };
        // The same classes with a storage; the storage itself and what became of earlier classes are each mode's
        assert_eq!(
            check_same_bindings(&all(&Site::new(production).mode("dev", dev))),
            Ok(())
        );
        let e = check_same_bindings(&all(&Site::new(production).mode("dev", dev_with_more)))
            .unwrap_err();
        assert_eq!(e.code(), "config.bindings_differ");
        assert!(e.to_string().starts_with("the Durable Object class Lobby is declared with a storage in mode dev and not in mode default."), "{e}");
        let e = check_same_bindings(&all(&Site::new(dev_with_more).mode("dev", production)))
            .unwrap_err();
        assert!(e.to_string().starts_with("the Durable Object class Lobby is declared with a storage in mode default and not in mode dev."), "{e}");
        // The binding's kind is compared as every binding's is
        let e =
            check_same_bindings(&all(&Site::new(production).mode("dev", dev_with_d1))).unwrap_err();
        assert!(e.to_string().starts_with("the binding COUNTER is a Durable Object binding in mode default and a D1 database in mode dev."), "{e}");
    }

    #[test]
    fn service_worker() {
        thread_local! { static CASE: RefCell<(Option<ServiceWorker>, bool)> = const { RefCell::new((None, true)) }; }
        fn from_case(_: &Ctx) -> Result<Config, ConfigError> {
            let (service_worker, prerender) = CASE.with(|c| c.borrow().clone());
            let config = if prerender {
                base().build(Build::prerender())
            } else {
                base()
            };
            let config = config.worker(Worker::new("w").compatibility_date("2026-11-13"));
            Ok(match service_worker {
                Some(s) => config.service_worker(s),
                None => config,
            })
        }
        let eval = |service_worker: Option<ServiceWorker>, prerender: bool| {
            CASE.with(|c| *c.borrow_mut() = (service_worker, prerender));
            evaluate(&Ctx::with_env("default", []), &Site::new(from_case))
        };
        // Written beside Wrangler's settings, not among them; a site without one writes nothing
        let r = eval(Some(ServiceWorker::scope("/guide/")), true).unwrap();
        assert_eq!(
            r.service_worker().and_then(ServiceWorker::scope_path),
            Some("/guide/")
        );
        assert!(
            r.to_json()
                .ends_with(",\"service_worker\":{\"scope\":\"/guide/\"}}")
                && !r.wrangler_json().contains("service_worker"),
            "{}",
            r.to_json()
        );
        let removed = eval(Some(ServiceWorker::removed()), true).unwrap();
        assert!(
            removed
                .to_json()
                .ends_with(",\"service_worker\":{\"removed\":true}}"),
            "{}",
            removed.to_json()
        );
        let none = eval(None, true).unwrap();
        assert!(none.service_worker().is_none() && !none.to_json().contains("service_worker"));
        // The scope is a folder of the site
        for ok in ["/", "/guide/", "/a/b-c/d_e.f/"] {
            assert!(eval(Some(ServiceWorker::scope(ok)), true).is_ok(), "{ok:?}");
        }
        for bad in [
            "",
            "guide/",
            "/guide",
            "//",
            "/a//b/",
            "/a/../b/",
            "/./",
            "/a b/",
            "/a?x/",
            "/a#/",
            "/%61/",
            "https://example.com/",
            "/ガイド/",
        ] {
            let e = eval(Some(ServiceWorker::scope(bad)), true).unwrap_err();
            assert_eq!(e.code(), "config.invalid", "{bad:?}");
            assert!(e.to_string().contains("is not a folder of the site"), "{e}");
        }
        assert_eq!(
            eval(Some(ServiceWorker::scope("/<folder>/")), true)
                .unwrap_err()
                .code(),
            "deploy.placeholder"
        );
        // Only generated pages are stored, and static generation writes /sw.js
        let e = eval(Some(ServiceWorker::scope("/")), false).unwrap_err();
        assert!(
            e.to_string().contains("its build is not static generation")
                && e.to_string().contains("Build::prerender()"),
            "{e}"
        );
        let e = eval(Some(ServiceWorker::removed()), false).unwrap_err();
        assert!(
            e.to_string().contains("removes its Service Worker")
                && e.to_string().contains("Build::prerender()"),
            "{e}"
        );
    }

    #[test]
    fn public_origin() {
        thread_local! { static CASE: RefCell<(&'static str, Vec<&'static str>)> = const { RefCell::new(("", Vec::new())) }; }
        fn from_case(_: &Ctx) -> Result<Config, ConfigError> {
            let (origin, domains) = CASE.with(|c| c.borrow().clone());
            Ok(base().public_origin(origin).worker(
                Worker::new("w")
                    .compatibility_date("2026-11-13")
                    .domains(domains),
            ))
        }
        let eval = |origin: &'static str, domains: &[&'static str]| {
            CASE.with(|c| *c.borrow_mut() = (origin, domains.to_vec()));
            evaluate(&Ctx::with_env("default", []), &Site::new(from_case))
        };
        // Written beside Wrangler's settings, not among them; a site without one writes nothing
        let r = eval("https://example.com", &[]).unwrap();
        assert_eq!(r.public_origin(), Some("https://example.com"));
        assert!(
            r.to_json()
                .ends_with(",\"public_origin\":\"https://example.com\"}")
                && !r.wrangler_json().contains("public_origin"),
            "{}",
            r.to_json()
        );
        let none = evaluate(
            &Ctx::with_env("default", []),
            &Site::new(|_| Ok(base().worker(Worker::new("w").compatibility_date("2026-11-13")))),
        )
        .unwrap();
        assert!(none.public_origin().is_none() && !none.to_json().contains("public_origin"));
        // With custom domains, the origin is one of them
        assert!(eval(
            "https://www.example.com",
            &["example.com", "www.example.com"]
        )
        .is_ok());
        let e = eval("https://example.org", &["example.com", "www.example.com"]).unwrap_err();
        assert_eq!(e.to_string(), "the public origin \"https://example.org\" is not one of the Worker's domains (example.com, www.example.com). The pages would name an address this Worker is not published at");
        for bad in [
            "",
            "example.com",
            "http://example.com",
            "https://example.com/",
            "https://example.com/shop",
            "https://example.com:443",
            "https://Example.com",
            "https://",
            "https://例え.com",
            " https://example.com",
            "https://example.com?x",
        ] {
            let e = eval(bad, &[]).unwrap_err();
            assert_eq!(e.code(), "config.invalid", "{bad:?}");
            assert!(
                e.to_string().contains("is not https:// and a host name"),
                "{e}"
            );
        }
        assert_eq!(
            eval("https://<your-domain>", &[]).unwrap_err().code(),
            "deploy.placeholder"
        );
    }

    #[test]
    fn custom_domains() {
        thread_local! { static CASE: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) }; }
        fn from_case(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(base().worker(
                Worker::new("w")
                    .compatibility_date("2026-11-13")
                    .domains(CASE.with(|c| c.borrow().clone())),
            ))
        }
        let eval = |domains: &[&'static str]| {
            CASE.with(|c| *c.borrow_mut() = domains.to_vec());
            evaluate(&Ctx::with_env("default", []), &Site::new(from_case))
        };
        // In Wrangler's shape a custom domain is a route, as Cloudflare's own conversion of `domains` writes it
        let r = eval(&[
            "example.com",
            "www.example.com",
            "xn--r8jz45g.example.co.jp",
        ])
        .unwrap();
        assert!(eval(&["1.example.com", "123.example.co"]).is_ok());
        assert_eq!(
            r.domains(),
            [
                "example.com",
                "www.example.com",
                "xn--r8jz45g.example.co.jp"
            ]
        );
        assert!(
            r.wrangler_json().contains(r#""routes":[{"pattern":"example.com","custom_domain":true},{"pattern":"www.example.com","custom_domain":true},{"pattern":"xn--r8jz45g.example.co.jp","custom_domain":true}]"#),
            "{}",
            r.wrangler_json()
        );
        // With a domain, workers.dev and the preview URLs are off unless the site says otherwise, each for itself
        assert_eq!((r.workers_dev(), r.preview_urls()), (false, false));
        fn kept(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(base().worker(
                Worker::new("w")
                    .compatibility_date("2026-11-13")
                    .domains(["example.com"])
                    .workers_dev(true),
            ))
        }
        let r = evaluate(&Ctx::with_env("default", []), &Site::new(kept)).unwrap();
        assert_eq!((r.workers_dev(), r.preview_urls()), (true, false));
        // No domain: nothing about routes is written
        let r = eval(&[]).unwrap();
        assert!(
            !r.wrangler_json().contains("routes") && r.workers_dev(),
            "{}",
            r.wrangler_json()
        );

        for bad in [
            "",
            " ",
            "example",
            "https://example.com",
            "example.com/",
            "example.com/shop",
            "example.com:443",
            "*.example.com",
            "Example.com",
            "example..com",
            ".example.com",
            "example.com.",
            "-a.example.com",
            "a-.example.com",
            "ex ample.com",
            "例え.com",
            "127.0.0.1",
            "1.2",
            "example.123",
        ] {
            let e = eval(&[bad]).unwrap_err();
            assert_eq!(e.code(), "config.invalid", "{bad:?}");
            assert!(
                e.to_string()
                    .contains(&format!("the domain {bad:?} is not a host name")),
                "{e}"
            );
        }
        let e = eval(&["<your-domain>"]).unwrap_err();
        assert_eq!(
            (e.code(), e.to_string().as_str()),
            (
                "deploy.placeholder",
                "the domain \"<your-domain>\" is still a placeholder (<…>)"
            )
        );
        assert_eq!(
            eval(&["a.example.com", "b.example.com", "a.example.com"])
                .unwrap_err()
                .to_string(),
            "the domain \"a.example.com\" is listed twice"
        );
    }

    #[test]
    fn a_base_path_and_the_routes_under_it() {
        thread_local! { static CASE: RefCell<(Option<&'static str>, Vec<&'static str>)> = const { RefCell::new((None, Vec::new())) }; }
        fn from_case(_: &Ctx) -> Result<Config, ConfigError> {
            let (path, routes) = CASE.with(|c| c.borrow().clone());
            let config = base().worker(
                Worker::new("w")
                    .compatibility_date("2026-11-13")
                    .triggers(routes.into_iter().map(triggers::fetch)),
            );
            Ok(match path {
                Some(path) => config.base_path(path),
                None => config,
            })
        }
        let eval = |path: Option<&'static str>, routes: &[&'static str]| {
            CASE.with(|c| *c.borrow_mut() = (path, routes.to_vec()));
            evaluate(&Ctx::with_env("default", []), &Site::new(from_case))
        };
        // None: nothing says so anywhere
        let r = eval(None, &["example.com/blog/*"]).unwrap();
        assert!(r.base_path().is_none() && !r.to_json().contains("base_path"));
        for (path, route) in [
            ("/blog", "example.com/blog/*"),
            ("/products/blog", "example.com/products/blog/*"),
            ("/blog", "example.com/blog/docs/*"),
        ] {
            let r = eval(Some(path), &[route]).unwrap();
            assert_eq!(r.base_path(), Some(path));
            assert_eq!(r.assets_json(), format!("{{\"base_path\":\"{path}\"}}"));
            assert!(r
                .to_json()
                .contains(&format!("}},\"base_path\":\"{path}\"")));
            // Not a key of the Worker itself
            assert!(!r.wrangler_json().contains("base_path"));
        }
        assert!(eval(Some("/blog"), &[]).is_ok());
        for (path, routes, why) in [
            ("/", vec![], "is the root of the host"),
            ("", vec![], "is the root of the host"),
            ("blog", vec![], "is not a path a site can be placed under"),
            ("/blog/", vec![], "is not a path a site can be placed under"),
            (
                "/a/../b",
                vec![],
                "is not a path a site can be placed under",
            ),
            ("/<path>", vec![], "still a placeholder"),
            ("/cdn-cgi/a", vec![], "Cloudflare answers itself"),
            (
                "/blog",
                vec!["example.com/blog/*", "example.com/api/*"],
                "Write \"example.com/blog/*\"",
            ),
            (
                "/blog",
                vec!["example.com/blog*"],
                "is not under the base path",
            ),
            (
                "/blog",
                vec!["example.com/blogger/*"],
                "is not under the base path",
            ),
            (
                "/blog",
                vec!["example.com/blog"],
                "is not under the base path",
            ),
        ] {
            let found = eval(Some(path), &routes).unwrap_err().to_string();
            assert!(found.contains(why), "{path}: {found}");
        }
    }

    #[test]
    fn routes_with_a_path() {
        thread_local! { static CASE: RefCell<(Option<&'static str>, Vec<&'static str>, Vec<&'static str>)> = const { RefCell::new((None, Vec::new(), Vec::new())) }; }
        fn from_case(_: &Ctx) -> Result<Config, ConfigError> {
            let (origin, domains, routes) = CASE.with(|c| c.borrow().clone());
            let config = base().worker(
                Worker::new("w")
                    .compatibility_date("2026-11-13")
                    .domains(domains)
                    .triggers(routes.into_iter().map(triggers::fetch)),
            );
            Ok(match origin {
                Some(origin) => config.public_origin(origin),
                None => config,
            })
        }
        let eval =
            |origin: Option<&'static str>, domains: &[&'static str], routes: &[&'static str]| {
                CASE.with(|c| *c.borrow_mut() = (origin, domains.to_vec(), routes.to_vec()));
                evaluate(&Ctx::with_env("default", []), &Site::new(from_case))
            };
        // After the custom domains, as the pattern alone; workers.dev is off with a route, as with a domain
        let r = eval(
            None,
            &["shop.example.com"],
            &["example.com/api/*", "example.com/hook"],
        )
        .unwrap();
        assert!(r.wrangler_json().contains(r#""routes":[{"pattern":"shop.example.com","custom_domain":true},"example.com/api/*","example.com/hook"]"#), "{}", r.wrangler_json());
        let r = eval(None, &[], &["example.com/api/*"]).unwrap();
        assert!(
            r.wrangler_json()
                .contains(r#""routes":["example.com/api/*"]"#)
                && !r.workers_dev()
                && !r.preview_urls(),
            "{}",
            r.wrangler_json()
        );
        assert_eq!(
            (r.routes(), r.domains().len()),
            (&["example.com/api/*".to_string()][..], 0)
        );
        for ok in [
            "example.com/",
            "example.com/api*",
            "example.com/a/b.c-d_e~f/%E3%81%82/*",
            "example.com/a//b",
            "xn--r8jz45g.example.co.jp/api/*",
        ] {
            assert!(eval(None, &[], &[ok]).is_ok(), "{ok}");
        }
        for (bad, said) in [
            ("example.com", "has no path"),
            ("example.com/*", "is every path of the host"),
            ("example.com/a*b/*", "has a * that is not at the end"),
            ("example.com/**", "has a * that is not at the end"),
            ("", "is not a host name and a path"),
            ("/api/*", "is not a host name and a path"),
            ("https://example.com/api/*", "is not a host name and a path"),
            ("*.example.com/api/*", "is not a host name and a path"),
            ("example.com:443/api/*", "is not a host name and a path"),
            ("Example.com/api/*", "is not a host name and a path"),
            ("example.com/api?x=1", "is not a host name and a path"),
            ("example.com/{id}", "is not a host name and a path"),
            ("example.com/a b", "is not a host name and a path"),
            ("example.com/日本", "is not a host name and a path"),
        ] {
            let e = eval(None, &[], &[bad]).unwrap_err();
            assert_eq!(e.code(), "config.invalid", "{bad:?}");
            assert!(
                e.to_string()
                    .starts_with(&format!("the route {bad:?} {said}")),
                "{e}"
            );
        }
        assert_eq!(
            eval(None, &[], &["<your-domain>/api/*"])
                .unwrap_err()
                .code(),
            "deploy.placeholder"
        );
        assert_eq!(
            eval(None, &[], &["example.com/a", "example.com/a"])
                .unwrap_err()
                .to_string(),
            "the route \"example.com/a\" is listed twice"
        );
        // The public origin may be a route's host
        assert!(eval(
            Some("https://example.com"),
            &["shop.example.com"],
            &["example.com/api/*"]
        )
        .is_ok());
        let e = eval(
            Some("https://example.org"),
            &["shop.example.com"],
            &["example.com/api/*"],
        )
        .unwrap_err();
        assert!(e.to_string().contains("is not one of the Worker's domains and routes (shop.example.com, example.com/api/*)"), "{e}");
        // Routes given up, and the hosts that may share the session cookie: beside Wrangler's settings, not among them
        thread_local! { static WORKER: RefCell<Option<Worker>> = const { RefCell::new(None) }; }
        let worker = |of: fn(Worker) -> Worker| {
            WORKER.with(|w| {
                *w.borrow_mut() = Some(of(Worker::new("w").compatibility_date("2026-11-13")))
            });
            evaluate(
                &Ctx::with_env("default", []),
                &Site::new(|_| Ok(base().worker(WORKER.with(|w| w.borrow().clone().unwrap())))),
            )
        };
        let r = worker(|w| {
            w.triggers([
                triggers::fetch("example.com/api/*"),
                triggers::fetch_detached("example.com/old/*"),
            ])
            .shared_session_hosts(["example.com"])
        })
        .unwrap();
        assert!(r.to_json().ends_with(",\"routes_detached\":[\"example.com/old/*\"],\"shared_session_hosts\":[\"example.com\"]}") && !r.wrangler_json().contains("old"), "{}", r.to_json());
        // The domains for Previews: beside Wrangler's settings, and no production domain
        let r = worker(|w| {
            w.preview_domain("preview.example.com")
                .preview_domain_detached("old.example.com")
                .preview_domain_detached("older.example.com")
        })
        .unwrap();
        assert!(r.to_json().ends_with(",\"preview_domain\":\"preview.example.com\",\"preview_domains_detached\":[\"old.example.com\",\"older.example.com\"]}") && !r.wrangler_json().contains("example.com"), "{}", r.to_json());
        assert!(r.domains().is_empty() && r.workers_dev() && r.preview_urls());
        for (of, said) in [
            (
                (|w| w.preview_domain("https://preview.example.com")) as fn(Worker) -> Worker,
                "the domain of Worker::preview_domain(\"https://preview.example.com\") is not a host name",
            ),
            (
                |w| w.preview_domain_detached("<your domain>"),
                "the domain of Worker::preview_domain_detached(\"<your domain>\") is still a placeholder",
            ),
            (
                |w| w.domains(["a.example.com"]).preview_domain("a.example.com"),
                "a.example.com is named in Worker::domains, for production, and in Worker::preview_domain, for Previews alone",
            ),
            (
                |w| w.domains(["a.example.com"]).preview_domain_detached("a.example.com"),
                "and in Worker::preview_domain_detached, for Previews alone",
            ),
            (
                |w| w.preview_domain("a.example.com").preview_domain_detached("a.example.com"),
                "the domain a.example.com is both added (Worker::preview_domain) and removed (Worker::preview_domain_detached)",
            ),
            (
                |w| w.preview_domain_detached("a.example.com").preview_domain_detached("a.example.com"),
                "Worker::preview_domain_detached(\"a.example.com\") is written twice",
            ),
        ] {
            let e = worker(of).unwrap_err().to_string();
            assert!(e.contains(said), "{e}");
        }
        assert!(
            worker(|w| w.triggers([triggers::fetch_detached("example.com/api/*")]))
                .unwrap()
                .workers_dev(),
            "no route is left"
        );
        for (of, said) in [
            (
                (|w| {
                    w.triggers([
                        triggers::fetch("example.com/a"),
                        triggers::fetch_detached("example.com/a"),
                    ])
                }) as fn(Worker) -> Worker,
                "is both added (triggers::fetch) and removed (triggers::fetch_detached)",
            ),
            (
                |w| {
                    w.triggers([
                        triggers::fetch_detached("example.com/a"),
                        triggers::fetch_detached("example.com/a"),
                    ])
                },
                "is written twice",
            ),
            (
                |w| w.triggers([triggers::fetch_detached("example.com")]),
                "has no path",
            ),
            (
                |w| w.shared_session_hosts(["example.com"]),
                "is not the host of a route",
            ),
            (
                |w| {
                    w.triggers([triggers::fetch("example.com/a")])
                        .shared_session_hosts(["example.com/a"])
                },
                "is not the host of a route",
            ),
            (
                |w| {
                    w.triggers([triggers::fetch("example.com/a")])
                        .shared_session_hosts(["example.com", "example.com"])
                },
                "twice",
            ),
        ] {
            let e = worker(of).unwrap_err();
            assert!(
                e.code() == "config.invalid" && e.to_string().contains(said),
                "{e}"
            );
        }
        // A queue's setting on a route is said, as on a schedule
        let misplaced = |_: &Ctx| {
            Ok(base().worker(
                Worker::new("w")
                    .compatibility_date("2026-11-13")
                    .triggers([triggers::fetch("example.com/api/*").max_retries(3)]),
            ))
        };
        let e = evaluate(&Ctx::with_env("default", []), &Site::new(misplaced)).unwrap_err();
        assert_eq!(e.to_string(), "triggers::fetch(\"example.com/api/*\") has .max_retries(…), which is a setting of triggers::queue(…)");
    }

    #[test]
    fn build_command_and_defaults() {
        let b = Build::worker_build().release().features(["island-bundle"]);
        assert_eq!(
            b.command(),
            "worker-build --release --features island-bundle"
        );
        assert_eq!(Build::prerender().command(), "hermet-prerender");
        // One form whatever the calls: twice is once, features add up, the order of calls does not matter
        assert_eq!(
            Build::worker_build()
                .features(["a"])
                .release()
                .release()
                .features(["b", "a", "dep/feat"])
                .command(),
            "worker-build --release --features a,b,dep/feat"
        );
        assert_eq!(Build::worker_build().command(), "worker-build");
        assert_eq!(
            Build::worker_build()
                .features(Vec::<String>::new())
                .command(),
            "worker-build"
        );
        let r = evaluate(&Ctx::with_env("default", []), &site()).unwrap();
        assert_eq!(
            (
                r.workers_dev(),
                r.preview_urls(),
                r.build_command().as_str()
            ),
            (true, true, "worker-build --release")
        );
    }

    const CACHE: Kv = Kv::binding("CACHE");
    const FILES: R2 = R2::binding("FILES");
    const SEND: Queue = Queue::binding("SEND");
    const SLOW: RateLimit = RateLimit::binding("SLOW");
    const MODEL: Ai = Ai::binding("MODEL");

    /// Production with one binding of each kind that a Preview has to give, and what it takes as it is
    fn production(_: &Ctx) -> Result<Config, ConfigError> {
        Ok(base()
            .public_origin("https://example.com")
            .account_id("0123456789abcdef0123456789abcdef")
            .worker(
                Worker::new("shop")
                    .compatibility_date("2026-11-13")
                    .env(DB, bindings::d1().id("prod-id").name("shop"))
                    .env(CACHE, bindings::kv().id("prod-kv"))
                    .env(FILES, bindings::r2().name("files"))
                    .env(SEND, bindings::queue().name("out"))
                    .env(SLOW, bindings::rate_limit().namespace("1").simple(3, 60))
                    .env(MODEL, bindings::ai())
                    .env("GREETING", bindings::text("hello"))
                    .triggers([
                        triggers::scheduled("* * * * *"),
                        triggers::queue(Consumer::named("WORK"))
                            .name("in")
                            .dead_letter_queue("dead"),
                    ])
                    .domains(["example.com"])
                    .preview_domain("preview.example.com"),
            ))
    }
    fn own() -> Preview {
        Preview::new()
            .env(DB, bindings::d1().id("own-id"))
            .env(CACHE, bindings::kv().id("own-kv"))
            .env(FILES, bindings::r2().name("own-files"))
            .env(SEND, bindings::queue().name("own-out"))
            .env(SLOW, bindings::rate_limit().namespace("2").simple(3, 60))
            .env("GREETING", bindings::text("hello"))
    }
    fn previewed(site: &Site) -> Result<Resolved, ConfigError> {
        let ctx = Ctx::with_env("default", []);
        evaluate_preview(&ctx, site, &evaluate(&ctx, site)?)
    }

    #[test]
    fn previews_take_from_production_all_but_what_they_connect_to() {
        let site = Site::new(production).preview(|_| Ok(own()));
        let r = previewed(&site).unwrap();
        assert_eq!((r.mode(), r.worker_name()), ("default", "shop"));
        assert_eq!(r.public_origin(), Some("https://example.com"));
        let json = r.to_json();
        for own in [
            "own-id",
            "own-kv",
            "own-files",
            "own-out",
            "MODEL",
            "0123456789abcdef",
        ] {
            assert!(json.contains(own), "{own}: {json}");
        }
        for not in [
            "prod-",
            "\"files\"",
            "* * * * *",
            "example.com\"]",
            "preview.example.com",
        ] {
            assert!(!json.contains(not), "{not}: {json}");
        }
        assert!(r.crons().is_empty() && r.domains().is_empty() && r.preview_domain().is_none());
        // It is no mode, and the modes know nothing of it
        assert_eq!(site.mode_names().unwrap(), ["default"]);
        let all = all_report(evaluate_all(&site).unwrap());
        assert!(!all.1 && all.0.len() == 1, "{all:?}");
    }

    #[test]
    fn previews_need_no_call_without_something_of_their_own() {
        fn plain(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(base().worker(
                Worker::new("shop")
                    .compatibility_date("2026-11-13")
                    .env(MODEL, bindings::ai())
                    .env("ASSETS", bindings::assets()),
            ))
        }
        assert!(previewed(&Site::new(plain)).is_ok());
        // Every name that is missing is said at once, and what to write
        let why = previewed(&Site::new(production)).unwrap_err();
        assert_eq!(why.code(), "config.preview_invalid");
        let why = why.to_string();
        assert!(why.contains("DB (a D1 database), CACHE (a KV namespace), FILES (an R2 bucket), SEND (a queue to send to), SLOW (a Rate Limiting binding), GREETING (a value)") && why.contains("Add .preview(preview) to the Site"), "{why}");
        let why = previewed(&Site::new(default).preview(|_| Ok(Preview::new())))
            .unwrap_err()
            .to_string();
        assert!(
            why.starts_with("production has DB (a D1 database), and the function of Site::preview does not give it"),
            "{why}"
        );
    }

    #[test]
    fn previews_share_nothing_with_production() {
        const OTHER: D1 = D1::binding("OTHER");
        fn two(_: &Ctx) -> Result<Config, ConfigError> {
            Ok(base().worker(
                Worker::new("shop")
                    .compatibility_date("2026-11-13")
                    .env(DB, bindings::d1().id("abc-1"))
                    .env(OTHER, bindings::d1().id("abc-2")),
            ))
        }
        // Under another binding's name, and in other letters
        let why = previewed(&Site::new(two).preview(|_| {
            Ok(Preview::new()
                .env(DB, bindings::d1().id("own"))
                .env(OTHER, bindings::d1().id("ABC-1")))
        }))
        .unwrap_err()
        .to_string();
        assert!(
            why.starts_with(
                "OTHER in Site::preview connects to what production's DB does (a D1 database)"
            ),
            "{why}"
        );
        let cases: [(PreviewFn, &str); 7] = [
            (|_| Ok(with(CACHE, bindings::kv().id("prod-kv"))), "CACHE in Site::preview connects to what production's CACHE does (a KV namespace)"),
            (|_| Ok(with(FILES, bindings::r2().name("files").jurisdiction("default"))), "FILES in Site::preview connects to"),
            (|_| Ok(with(SEND, bindings::queue().name("out"))), "SEND in Site::preview connects to"),
            (|_| Ok(with(SEND, bindings::queue().name("in"))), "SEND in Site::preview sends to the queue of production's consumer WORK (in)"),
            (|_| Ok(with(SEND, bindings::queue().name("dead"))), "SEND in Site::preview sends to the dead letter queue of production's consumer WORK (dead)"),
            (|_| Ok(with(SLOW, bindings::rate_limit().namespace("1").simple(9, 10))), "SLOW in Site::preview connects to"),
            (|_| Ok(own().env(OTHER, bindings::d1().id("more"))), "the binding OTHER (a D1 database) is in Site::preview and not in production"),
        ];
        for (preview, said) in cases {
            let why = previewed(&Site::new(production).preview(preview)).unwrap_err();
            assert_eq!(why.code(), "config.preview_invalid", "{why}");
            assert!(why.to_string().starts_with(said), "{why}");
        }
        // A bucket of the same name in another jurisdiction is another bucket
        assert!(previewed(
            &Site::new(production)
                .preview(|_| Ok(with(FILES, bindings::r2().name("files").jurisdiction("eu"))))
        )
        .is_ok());
    }

    /// `own()` with one binding in place of its own
    fn with<N, B: PreviewBindingFor<N>>(name: N, binding: B) -> Preview {
        let one = Preview::new().env(name, binding);
        let mut all = own();
        for (name, storage) in one.worker.storage {
            all.worker
                .storage
                .iter_mut()
                .find(|(n, _)| *n == name)
                .unwrap()
                .1 = storage;
        }
        all
    }

    #[test]
    fn mistakes_in_a_preview_are_found_as_in_a_mode() {
        for (preview, code, said) in [
            (
                (|_| Ok(Preview::new().env(DB, bindings::d1()))) as PreviewFn,
                "config.invalid",
                "the database ID of DB is not given",
            ),
            (
                |_| Ok(Preview::new().env(DB, bindings::d1().id("<preview-id>"))),
                "deploy.placeholder",
                "still a placeholder",
            ),
            (
                |ctx| Ok(Preview::new().env(DB, bindings::d1().id(ctx.require_env("PREVIEW_DB")?))),
                "config.env_missing",
                "PREVIEW_DB is not set",
            ),
        ] {
            let site = Site::new(default).preview(preview);
            let why = previewed(&site).unwrap_err();
            assert!(
                why.code() == code && why.to_string().contains(said),
                "{why}"
            );
            // hermet check: an error, or a warning when only a variable is missing
            let ctx = Ctx::with_env("default", []);
            let all = [("default".to_string(), evaluate(&ctx, &site))];
            let (line, error) = preview_problem(&ctx, &site, &all).unwrap();
            assert_eq!(error, code != "config.env_missing");
            assert!(
                line.contains("\"mode\":null") && line.contains("for Previews: "),
                "{line}"
            );
            assert_eq!(line.contains("config.preview_skipped"), !error, "{line}");
        }
        let twice = Site::new(default)
            .preview(|_| Ok(Preview::new()))
            .preview(|_| Ok(Preview::new()));
        assert!(previewed(&twice)
            .unwrap_err()
            .to_string()
            .contains("called twice"));
        // A deploy and a build do not call it
        fn never_called(_: &Ctx) -> Result<Preview, ConfigError> {
            panic!("only hermet check and the commands for Previews call this");
        }
        let site = Site::new(default).preview(never_called);
        assert!(evaluate(&Ctx::with_env("default", []), &site).is_ok());
        evaluate_all(&site).unwrap();
    }
}
