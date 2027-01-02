//! Runs `hermet deploy` against a local mock Cloudflare API (127.0.0.1) ([assets] support, 2026-11-22).
//! Nothing is sent to a real account (the HERMET_TEST_API_BASE environment variable can point the API base only at local addresses).
//!
//! Needs worker-build (0.9.0) and the wasm32 target (no Node.js or Wrangler), so it runs only when the environment variable
//! HERMET_DEPLOY_MOCK_TEST=1 is set. Each site is a sample (configured in cloudflare.rs) copied to a temporary directory.
//! Deploy targets are both mode default (no --mode) and the shop's mode dev.
//!
//! 1. No public files (a site made by hermet new and reduced to one page, mode default): no public file API calls; the existing order (Worker -> cron -> workers.dev)
//! 2. Public files without static generation (examples/shop): checks the public directory, then upload session -> upload per batch
//!    (authenticated with the JWT from the session) -> Worker (metadata holds the completion token and the _headers contents) -> cron -> workers.dev
//! 3. After 2, an HTML file without a CSP rule is left in the public directory: the checks stop, and the API is never called.
//!    The same holds for a Pages _worker.js (file or folder) and an unreadable _redirects: the API is never called.
//!    A readable _redirects goes into the Worker metadata, and a .vtt the site puts there is sent with the same type as Wrangler
//! 4. Static generation (examples/prerender-worker, mode default; rendered natively by the sample's own program): calls the generator and sends the generated pages too. _headers has the rule for that page
//! 5. In 4, the assemble step adds a <script> not in the CSP: generation (its checks) stops, and the API is never called
//! 6. The public file upload fails (the mock API returns 500): the Worker is not sent (the new Worker is not published)
//!
//! Queues (`queue_consumers_against_a_mock_api`, examples/queue): the account's queues are read before anything is sent; a
//! missing queue, or one another consumer has, stops the deploy there; the declared consumers are attached or updated
//! after the Worker is sent; the Worker is removed from a queue only where `triggers::queue_detached` names it, before
//! the Worker is sent; a queue the Worker receives from that `cloudflare.rs` does not name stops the deploy before
//! anything is sent, and nothing is removed. A mode that names no queue is checked the same way
//! (`a_mode_without_queues_is_checked_too`).
//!
//! Durable Objects (`durable_objects_against_a_mock_api`, examples/counter): the binding and the classes go in the
//! Worker upload; the mock answers as Cloudflare did on 2026-12-11 (it creates, renames and deletes from the classes
//! declared, and refuses an upload that leaves an existing class out), and the deploy prints what was done, what can
//! be taken out of `cloudflare.rs`, and a refusal in the file's own terms. What was done is printed as soon as the
//! upload is taken: a deploy whose next step fails (the cron triggers) has said which class was deleted. A declared class the built Worker does not
//! export stops the deploy before anything is sent.
//!
//! Settings that are kept (`settings_are_kept_against_a_mock_api`): the limits, Observability, Logpush, Placement and
//! Tail Workers of a Worker that exists are read, twice, and go back with the upload; what cannot be kept or read stops
//! the deploy before the queues are detached; and a passing failure of these reads, and only of these, is tried again.
//!
//! WebSocket routes (`websocket_classes_against_a_mock_api`, the test site examples/websocket-checks): the state a
//! mode writes (`Worker::websockets`) declares Hermet's two classes and their bindings in the upload, or declares
//! them deleted; a mode that says nothing on a Worker that has the classes is refused, with what to write; and a
//! site whose code does not write the classes stops after the build.
//!
//! The record of languages (`the_record_of_languages_against_a_mock_api`, examples/languages): the record goes up as a
//! data module beside the module that reads it, which the main module imports, and `--no-build` refuses either file
//! changed since the build, before anything is sent.
#![cfg(unix)]

use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
};

use hermet_build::json::Json;

const TOKEN: &str = "hermet-test-account-token";
const UPLOAD_JWT: &str = "h.e30.s";
/// A JWT whose payload is {"wrangler_single_asset_uploads":true} (Cloudflare's signal to send files one at a time)
const SINGLE_JWT: &str = "h.eyJ3cmFuZ2xlcl9zaW5nbGVfYXNzZXRfdXBsb2FkcyI6dHJ1ZX0.s";
const COMPLETION_JWT: &str = "completion-jwt";

#[derive(Debug, Clone)]
struct Req {
    method: String,
    path: String,
    auth: String,
    body: Vec<u8>,
}

impl Req {
    /// What follows `/accounts/<id>`
    fn route(&self) -> String {
        format!(
            "{} {}",
            self.method,
            self.path
                .split_once("/accounts/acct123")
                .map(|(_, r)| r)
                .unwrap_or(&self.path)
        )
    }
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).to_string()
    }
}

/// The mock API's account lists (GET /accounts and GET /memberships)
#[derive(Clone, Copy)]
struct Accounts {
    list: &'static [&'static str],
    /// Accounts returned by /memberships. `Err((HTTP status, error codes))` returns a failure
    members: Result<&'static [&'static str], (u16, &'static [i64])>,
    /// Items per page
    page_size: usize,
}

/// The mock Cloudflare API. With `fail_uploads`, public file uploads get a 500
struct Mock {
    base: String,
    log: Arc<Mutex<Vec<Req>>>,
    /// While set, setting the cron triggers gets a 500 (the step after the Worker upload)
    fail_cron: Arc<std::sync::atomic::AtomicBool>,
    /// The owner attaches late.example.com for production when the Worker upload comes in (1), and it is attached (2)
    late_domain: Arc<std::sync::atomic::AtomicU8>,
    /// While set, the list of a Worker's secrets gets a 403
    fail_secret_names: Arc<std::sync::atomic::AtomicBool>,
    /// While set, the token may read nothing of a Worker (403, code 10000), and is itself valid
    refuse_worker: Arc<std::sync::atomic::AtomicBool>,
    /// While not 0, a Worker upload gets this status, with a message that repeats the upload's `secret_text` values.
    /// 1: a refusal of the Durable Object classes (400, code 100402) that repeats them in its message and in the
    /// class and scenario of its details
    upload_status: Arc<std::sync::atomic::AtomicU16>,
    /// While not 0, the code of a refused upload (`upload_status` 2 to 599) and of a refused `PUT …/secrets` (any
    /// name): the code Cloudflare's documentation gives for a cause Hermet explains. Each message repeats the values
    /// that were sent. 0: an upload gets 10021 (4xx) or 10013 (5xx), and a secret is taken
    refusal_code: Arc<std::sync::atomic::AtomicI64>,
    /// While set, the list of a Worker's secrets answers these names, whatever the Worker has: a command that read
    /// the list before another command's write
    stale_secret_names: Arc<Mutex<Option<Vec<String>>>>,
    /// The names of the secrets of each Worker that exists, as the uploads, `PUT …/secrets` and `DELETE …/secrets/<name>` left them
    secrets: Arc<Mutex<std::collections::BTreeMap<String, Vec<String>>>>,
    /// The workers.dev address and the preview URLs of the Worker (one Worker per mock), as `POST …/subdomain` left them.
    /// On for one that exists before the first upload; off for one an upload made, as on Cloudflare (2027-01-01)
    addresses: Arc<Mutex<(bool, bool)>>,
    /// While set, reading the two gets a 500 (1), an answer without them (2), or setting them a 500 (3)
    fail_addresses: Arc<std::sync::atomic::AtomicU8>,
    /// What the owner does in the dashboard during the next deploy: the two settings, and what fails of them, from the
    /// Worker upload on
    during_deploy: Arc<Mutex<Option<((bool, bool), u8)>>>,
    /// The Worker's custom domains, as GET /workers/domains lists them (the JSON of `result`), or "refused" for a 403
    attached: Arc<Mutex<&'static str>>,
    /// The routes of the zone example.com, as GET /zones/z1/workers/routes lists them. `None`: the token sees no zone
    zone_routes: Arc<Mutex<Option<&'static str>>>,
    /// The settings that a deploy keeps, as the uploads left them
    settings: Arc<Mutex<Settings>>,
    /// What the owner makes of them in the dashboard while the public files of the next deploy are sent
    settings_during_deploy: Arc<Mutex<Option<Settings>>>,
    /// Reads of these settings that fail: what the path ends with (or, for `/versions/`, has), which request for it
    /// (from 1 on), and the answer: a status (0: the connection is closed without one; 404: there is no such Worker) and
    /// a header
    failing_reads: Arc<Mutex<Vec<(&'static str, usize, u16, &'static str)>>>,
}

/// What GET …/deployments, …/versions/<id> and …/script-settings answer about the Worker, in the form of the real API
/// (2027-01-02).
#[derive(Clone)]
struct Settings {
    /// The versions that are deployed now: the ID, `script` and `script_runtime` of each
    versions: Vec<(String, String, String)>,
    worker: String,
}

/// The reads of those settings, by what their path has after the Worker's name.
const SETTING_READS: [&str; 3] = ["/deployments", "/versions/", "/script-settings"];

impl Settings {
    /// One version with these two objects.
    fn new(script: &str, runtime: &str, worker: &str) -> Settings {
        Settings {
            versions: vec![("aaaa-1".into(), script.into(), runtime.into())],
            worker: worker.into(),
        }
    }
    fn unset() -> Settings {
        Settings::new(
            "{}",
            "{}",
            r#"{"logpush":false,"tags":[],"tail_consumers":null,"observability":null}"#,
        )
    }
    /// What an upload makes of them: what its metadata leaves out is gone.
    fn upload(&mut self, metadata: &str, number: usize) {
        let metadata = Json::parse(metadata).unwrap();
        let part = |name: &str, key: &str| match metadata.get(key) {
            Some(value) => format!("{{\"{name}\":{value}}}"),
            None => "{}".to_string(),
        };
        self.versions = vec![(
            format!("bbbb-{number}"),
            part("placement", "placement"),
            part("limits", "limits"),
        )];
        let of = |key: &str| metadata.get(key).cloned().unwrap_or(Json::Null);
        let observability = match of("observability") {
            o if o.get("enabled") == Some(&Json::Bool(false)) => Json::Null,
            o => o,
        };
        let logpush = of("logpush") == Json::Bool(true);
        self.worker = format!("{{\"logpush\":{logpush},\"tags\":[],\"tail_consumers\":{},\"observability\":{observability}}}", of("tail_consumers"));
    }
    fn answer(&self, route: &str) -> String {
        let result = if route.ends_with("/deployments") {
            let versions: Vec<String> = self
                .versions
                .iter()
                .map(|(id, _, _)| format!("{{\"version_id\":\"{id}\",\"percentage\":50}}"))
                .collect();
            match versions.len() {
                0 => "{\"deployments\":[]}".to_string(),
                _ => format!("{{\"deployments\":[{{\"id\":\"d1\",\"versions\":[{}]}},{{\"id\":\"d0\",\"versions\":[{{\"version_id\":\"0000-0\"}}]}}]}}", versions.join(",")),
            }
        } else if route.ends_with("/script-settings") {
            self.worker.clone()
        } else {
            let id = route.rsplit('/').next().unwrap();
            let (_, script, runtime) = self.versions.iter().find(|(v, _, _)| v == id).unwrap();
            format!("{{\"id\":\"{id}\",\"resources\":{{\"bindings\":[],\"script\":{script},\"script_runtime\":{runtime}}}}}")
        };
        format!("{{\"success\":true,\"errors\":[],\"result\":{result}}}")
    }
}

impl Mock {
    fn start(fail_uploads: bool) -> Mock {
        Mock::start_with(fail_uploads, UPLOAD_JWT)
    }
    fn start_with(fail_uploads: bool, session_jwt: &'static str) -> Mock {
        Mock::start_full(
            fail_uploads,
            session_jwt,
            Accounts {
                list: &["acct123"],
                members: Ok(&["acct123"]),
                page_size: 50,
            },
            "[]",
            &[],
        )
    }
    /// `classes`: the Durable Object classes that exist for the Worker before the first upload
    fn start_classes(classes: &'static [&'static str]) -> Mock {
        Mock::start_full(
            false,
            UPLOAD_JWT,
            Accounts {
                list: &["acct123"],
                members: Ok(&["acct123"]),
                page_size: 50,
            },
            "[]",
            classes,
        )
    }
    fn start_accounts(accounts: Accounts) -> Mock {
        Mock::start_full(false, UPLOAD_JWT, accounts, "[]", &[])
    }
    /// `queues`: the account's queues as GET /queues lists them (the JSON of `result`), or "refused" for a 403
    fn start_queues(queues: &'static str) -> Mock {
        Mock::start_full(
            false,
            UPLOAD_JWT,
            Accounts {
                list: &["acct123"],
                members: Ok(&["acct123"]),
                page_size: 50,
            },
            queues,
            &[],
        )
    }
    fn start_full(
        fail_uploads: bool,
        session_jwt: &'static str,
        accounts: Accounts,
        queues: &'static str,
        classes: &'static [&'static str],
    ) -> Mock {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let log = Arc::new(Mutex::new(Vec::new()));
        let shared = log.clone();
        let fail_cron = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cron_fails = fail_cron.clone();
        let late_domain = Arc::new(std::sync::atomic::AtomicU8::new(0));
        let late = late_domain.clone();
        let fail_secret_names = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let names_fail = fail_secret_names.clone();
        let refuse_worker = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_refused = refuse_worker.clone();
        let upload_status = Arc::new(std::sync::atomic::AtomicU16::new(0));
        let upload_answers = upload_status.clone();
        let refusal_code = Arc::new(std::sync::atomic::AtomicI64::new(0));
        let refusal_answers = refusal_code.clone();
        let secrets = Arc::new(Mutex::new(
            std::collections::BTreeMap::<String, Vec<String>>::new(),
        ));
        let kept = secrets.clone();
        let stale_secret_names = Arc::new(Mutex::new(None::<Vec<String>>));
        let stale = stale_secret_names.clone();
        let addresses = Arc::new(Mutex::new((true, true)));
        let set_addresses = addresses.clone();
        let fail_addresses = Arc::new(std::sync::atomic::AtomicU8::new(0));
        let addresses_fail = fail_addresses.clone();
        let during_deploy = Arc::new(Mutex::new(None::<((bool, bool), u8)>));
        let owner_changes = during_deploy.clone();
        let attached = Arc::new(Mutex::new("[]"));
        let attached_domains = attached.clone();
        // The Worker whose domains were asked about last
        let domains_of = Mutex::new(String::new());
        let zone_routes = Arc::new(Mutex::new(None));
        let routes_of_zone = zone_routes.clone();
        let settings = Arc::new(Mutex::new(Settings::unset()));
        let worker_settings = settings.clone();
        let settings_during_deploy = Arc::new(Mutex::new(None::<Settings>));
        let owner_settings = settings_during_deploy.clone();
        let failing_reads = Arc::new(Mutex::new(Vec::new()));
        let reads_fail = failing_reads.clone();
        std::thread::spawn(move || {
            let mut uploads_left = 0usize;
            let mut setting_reads = [0usize; 3];
            let mut worker_uploads = 0usize;
            // The Durable Object classes that exist for the Worker (one Worker per mock)
            let mut existing: Vec<String> = classes.iter().map(|c| c.to_string()).collect();
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let Some(req) = read_request(&mut stream) else {
                    continue;
                };
                let route = req.route();
                // A list page: returns only the ?page=N slice; result_info has page, per_page, and total_count, as Cloudflare does
                // (no total_pages, to check that "more pages" is decided by page × per_page < total_count)
                let page = |list: &[&str], wrap: bool| {
                    let n: usize = req
                        .path
                        .split("page=")
                        .nth(1)
                        .and_then(|p| p.split('&').next())
                        .and_then(|p| p.parse().ok())
                        .unwrap_or(1);
                    let size = accounts.page_size;
                    let items: Vec<String> = list
                        .iter()
                        .skip((n - 1) * size)
                        .take(size)
                        .map(|id| {
                            if wrap {
                                format!("{{\"account\":{{\"id\":\"{id}\"}}}}")
                            } else {
                                format!("{{\"id\":\"{id}\"}}")
                            }
                        })
                        .collect();
                    format!("{{\"success\":true,\"errors\":[],\"result\":[{}],\"result_info\":{{\"page\":{n},\"per_page\":{size},\"total_count\":{}}}}}", items.join(","), list.len())
                };
                // A Worker upload (PUT /workers/scripts/<name>), and the Worker a route under /workers/scripts/ is about
                let is_upload = req.method == "PUT"
                    && route.starts_with("PUT /workers/scripts/")
                    && route.matches('/').count() == 3;
                if is_upload && late.load(std::sync::atomic::Ordering::SeqCst) == 1 {
                    late.store(2, std::sync::atomic::Ordering::SeqCst);
                }
                let worker = req
                    .path
                    .split_once("/workers/scripts/")
                    .map(|(_, rest)| {
                        rest.split(['/', '?'])
                            .next()
                            .unwrap_or_default()
                            .to_string()
                    })
                    .unwrap_or_default();
                let upload_refusal = upload_answers.load(std::sync::atomic::Ordering::SeqCst);
                let refused_with = refusal_answers.load(std::sync::atomic::Ordering::SeqCst);
                let setting_read = SETTING_READS
                    .iter()
                    .position(|read| req.method == "GET" && route.contains(read));
                let failing = setting_read.and_then(|read| {
                    setting_reads[read] += 1;
                    reads_fail
                        .lock()
                        .unwrap()
                        .iter()
                        .find(|(path, nth, _, _): &&(&str, usize, u16, &str)| {
                            *path == SETTING_READS[read] && *nth == setting_reads[read]
                        })
                        .copied()
                });
                if let Some((_, _, 0, _)) = failing {
                    shared.lock().unwrap().push(req);
                    continue;
                }
                let header = failing.map_or("", |(_, _, _, header)| header);
                if route.ends_with("/assets-upload-session") {
                    if let Some(changed) = owner_settings.lock().unwrap().take() {
                        *worker_settings.lock().unwrap() = changed;
                    }
                }
                let (status, body) = if let Some((_, _, status, _)) = failing {
                    let code = if status == 404 { 10007 } else { 10013 };
                    (status, format!("{{\"success\":false,\"errors\":[{{\"code\":{code},\"message\":\"mock failure\"}}],\"result\":null}}"))
                } else if setting_read.is_some() {
                    if worker_refused.load(std::sync::atomic::Ordering::SeqCst) {
                        (403, "{\"success\":false,\"errors\":[{\"code\":10000,\"message\":\"Authentication error\"}],\"result\":null}".to_string())
                    } else if kept.lock().unwrap().contains_key(&worker) || !classes.is_empty() {
                        (200, worker_settings.lock().unwrap().answer(&route))
                    } else {
                        (404, "{\"success\":false,\"errors\":[{\"code\":10007,\"message\":\"This Worker does not exist on your account.\"}],\"result\":null}".to_string())
                    }
                } else if is_upload && upload_refusal == 1 {
                    let sent = secret_bindings(&metadata(&req))
                        .into_iter()
                        .map(|(_, text)| text)
                        .collect::<Vec<_>>()
                        .join(" ");
                    (400, format!("{{\"success\":false,\"errors\":[{{\"code\":100402,\"message\":\"reconciliation failed ({sent})\",\"meta\":{{\"details\":[{{\"class\":\"{sent}\",\"scenario\":\"orphaned_provisioned_namespace\",\"message\":\"class '{sent}' is not in code\"}},{{\"class\":\"HermetWebSocketRoom\",\"scenario\":\"{sent}\",\"message\":\"{sent}\"}}]}}}}],\"result\":null}}"))
                } else if is_upload && upload_refusal != 0 {
                    // A failed upload whose message repeats the secret values it was sent
                    let code = match refused_with {
                        0 if upload_refusal < 500 => 10021,
                        0 => 10013,
                        code => code,
                    };
                    (upload_refusal, format!("{{\"success\":false,\"errors\":[{{\"code\":{code},\"message\":\"mock: the upload was not taken ({})\"}}],\"result\":null}}", secret_bindings(&metadata(&req)).iter().map(|(_, text)| text.as_str()).collect::<Vec<_>>().join(" ")))
                } else if req.method == "GET"
                    && route.starts_with("GET /workers/scripts/")
                    && route.ends_with("/subdomain")
                {
                    // The read the check of the token starts with. A Worker that does not exist: as for its secrets
                    if worker_refused.load(std::sync::atomic::Ordering::SeqCst) {
                        (403, "{\"success\":false,\"errors\":[{\"code\":10000,\"message\":\"Authentication error\"}],\"result\":null}".to_string())
                    } else if kept.lock().unwrap().contains_key(&worker) || !classes.is_empty() {
                        let (on, previews) = *set_addresses.lock().unwrap();
                        match addresses_fail.load(std::sync::atomic::Ordering::SeqCst) {
                            1 => (500, "{\"success\":false,\"errors\":[{\"code\":10013,\"message\":\"mock failure\"}],\"result\":null}".to_string()),
                            2 => (200, "{\"success\":true,\"errors\":[],\"result\":{}}".to_string()),
                            _ => (200, format!("{{\"success\":true,\"errors\":[],\"result\":{{\"enabled\":{on},\"previews_enabled\":{previews}}}}}")),
                        }
                    } else {
                        (404, "{\"success\":false,\"errors\":[{\"code\":10007,\"message\":\"This Worker does not exist on your account.\"}],\"result\":null}".to_string())
                    }
                } else if req.method == "POST" && route.ends_with("/subdomain") {
                    if addresses_fail.load(std::sync::atomic::Ordering::SeqCst) == 3 {
                        (500, "{\"success\":false,\"errors\":[{\"code\":10013,\"message\":\"mock failure\"}],\"result\":null}".to_string())
                    } else {
                        let sent = req.text();
                        *set_addresses.lock().unwrap() = (
                            sent.contains("\"enabled\":true"),
                            sent.contains("\"previews_enabled\":true"),
                        );
                        (
                            200,
                            "{\"success\":true,\"errors\":[],\"result\":{}}".to_string(),
                        )
                    }
                } else if route.starts_with("GET /workers/domains?") {
                    match *attached_domains.lock().unwrap() {
                        "refused" => (403, "{\"success\":false,\"errors\":[{\"code\":10000,\"message\":\"Authentication error\"}],\"result\":null}".to_string()),
                        list => (200, format!("{{\"success\":true,\"errors\":[],\"result\":{list}}}")),
                    }
                } else if req.path == "/user/tokens/verify" {
                    (200, "{\"success\":true,\"errors\":[],\"result\":{\"id\":\"t\",\"status\":\"active\"}}".to_string())
                } else if req.path.starts_with("/zones?name=example.com&")
                    && routes_of_zone.lock().unwrap().is_some()
                {
                    (200, "{\"success\":true,\"errors\":[],\"result\":[{\"id\":\"z1\",\"name\":\"example.com\"}]}".to_string())
                } else if req.method == "GET" && req.path == "/zones/z1/workers/routes" {
                    let list = routes_of_zone.lock().unwrap().unwrap_or("[]");
                    (
                        200,
                        format!("{{\"success\":true,\"errors\":[],\"result\":{list}}}"),
                    )
                } else if req.method == "GET" && req.path == "/zones/z1/workers/routes/r1" {
                    // Asked again right before it is removed
                    (200, "{\"success\":true,\"errors\":[],\"result\":{\"id\":\"r1\",\"pattern\":\"example.com/api/*\",\"script\":\"addresses\"}}".to_string())
                } else if req.path.starts_with("/zones?") {
                    // The token sees no zone
                    (
                        200,
                        "{\"success\":true,\"errors\":[],\"result\":[]}".to_string(),
                    )
                } else if req.method == "GET"
                    && route.ends_with("/secrets")
                    && names_fail.load(std::sync::atomic::Ordering::SeqCst)
                {
                    (403, "{\"success\":false,\"errors\":[{\"code\":10000,\"message\":\"mock: the token cannot read this\"}],\"result\":null}".to_string())
                } else if req.method == "GET"
                    && route.ends_with("/secrets")
                    && stale.lock().unwrap().is_some()
                {
                    let names = stale.lock().unwrap().clone().unwrap_or_default();
                    (
                        200,
                        format!(
                            "{{\"success\":true,\"errors\":[],\"result\":[{}]}}",
                            names
                                .iter()
                                .map(|n| format!("{{\"name\":\"{n}\",\"type\":\"secret_text\"}}"))
                                .collect::<Vec<_>>()
                                .join(",")
                        ),
                    )
                } else if req.method == "GET" && route.ends_with("/secrets") {
                    // As Cloudflare answered on 2026-12-13: 404 with code 10007 for a Worker that does not exist
                    match kept.lock().unwrap().get(&worker) {
                        Some(names) => (200, format!("{{\"success\":true,\"errors\":[],\"result\":[{}]}}", names.iter().map(|n| format!("{{\"name\":\"{n}\",\"type\":\"secret_text\"}}")).collect::<Vec<_>>().join(","))),
                        None if !classes.is_empty() => (200, "{\"success\":true,\"errors\":[],\"result\":[]}".to_string()),
                        None => (404, "{\"success\":false,\"errors\":[{\"code\":10007,\"message\":\"This Worker does not exist on your account.\"}],\"result\":null}".to_string()),
                    }
                } else if req.method == "DELETE" && route.contains("/secrets/") {
                    let name = route.rsplit('/').next().unwrap_or_default().to_string();
                    let mut all = kept.lock().unwrap();
                    match all.get_mut(&worker).filter(|names| names.contains(&name)) {
                        Some(names) => {
                            names.retain(|n| *n != name);
                            (200, "{\"success\":true,\"errors\":[],\"result\":null}".to_string())
                        }
                        None => (404, "{\"success\":false,\"errors\":[{\"code\":10056,\"message\":\"mock: no such secret\"}],\"result\":null}".to_string()),
                    }
                } else if req.method == "GET" && req.path.starts_with("/accounts?") {
                    (200, page(accounts.list, false))
                } else if req.method == "GET" && req.path.starts_with("/memberships?") {
                    match accounts.members {
                        Ok(m) => (200, page(m, true)),
                        Err((status, codes)) => {
                            let errors: Vec<String> = codes
                                .iter()
                                .map(|c| format!("{{\"code\":{c},\"message\":\"mock failure\"}}"))
                                .collect();
                            (
                                status,
                                format!(
                                    "{{\"success\":false,\"errors\":[{}],\"result\":null}}",
                                    errors.join(",")
                                ),
                            )
                        }
                    }
                } else if route.ends_with("/assets-upload-session") {
                    // Split the hashes from the list into two batches and report them as missing
                    let text = req.text();
                    let hashes: Vec<String> = text
                        .match_indices("\"hash\":\"")
                        .map(|(i, m)| text[i + m.len()..i + m.len() + 32].to_string())
                        .collect();
                    let half = hashes.len().div_ceil(2);
                    let buckets: Vec<String> = hashes
                        .chunks(half.max(1))
                        .map(|c| {
                            format!(
                                "[{}]",
                                c.iter()
                                    .map(|h| format!("\"{h}\""))
                                    .collect::<Vec<_>>()
                                    .join(",")
                            )
                        })
                        .collect();
                    // With the one-at-a-time signal, one request arrives per file
                    uploads_left = if session_jwt == SINGLE_JWT {
                        hashes.len()
                    } else {
                        buckets.len()
                    };
                    (200, format!("{{\"success\":true,\"errors\":[],\"result\":{{\"jwt\":\"{session_jwt}\",\"buckets\":[{}]}}}}", buckets.join(",")))
                } else if route.starts_with("POST /workers/assets/upload") {
                    if fail_uploads {
                        (500, "{\"success\":false,\"errors\":[{\"code\":10000,\"message\":\"mock failure\"}],\"result\":null}".to_string())
                    } else {
                        uploads_left = uploads_left.saturating_sub(1);
                        let jwt = if uploads_left == 0 {
                            format!("{{\"jwt\":\"{COMPLETION_JWT}\"}}")
                        } else {
                            "{}".to_string()
                        };
                        (
                            201,
                            format!("{{\"success\":true,\"errors\":[],\"result\":{jwt}}}"),
                        )
                    }
                } else if route.contains("/domains/changeset") {
                    let late_attached = late.load(std::sync::atomic::Ordering::SeqCst) == 2;
                    *domains_of.lock().unwrap() = route.split('/').nth(3).unwrap().to_string();
                    // The plan for a list of domains, by the first label of each name: `taken` is another Worker's, `mine` is this
                    // Worker's with other settings, `same` is this Worker's unchanged, `dns` has a DNS record, anything else is new.
                    // The Worker is the one of the test below (with-domains). It had old.example.com, which the plan removes unless it is listed
                    let text = req.text();
                    let hosts: Vec<&str> = text
                        .split("\"hostname\":\"")
                        .skip(1)
                        .filter_map(|s| s.split('"').next())
                        .collect();
                    let label = |h: &str| h.split('.').next().unwrap().to_string();
                    let item = |h: &str, extra: &str| {
                        format!("{{\"id\":\"rec-{}\",\"hostname\":\"{h}\",\"service\":\"with-domains\"{extra}}}", label(h))
                    };
                    let of = |pick: &dyn Fn(&str) -> Option<&'static str>| {
                        hosts
                            .iter()
                            .filter_map(|h| pick(&label(h)).map(|extra| item(h, extra)))
                            .collect::<Vec<_>>()
                            .join(",")
                    };
                    let added = of(&|l| {
                        (!["taken", "mine", "same", "old", "dns", "unmarked", "unsaid"]
                            .contains(&l))
                        .then_some("")
                    });
                    let updated = of(&|l| match l {
                        "taken" | "mine" => Some(",\"modified\":true"),
                        // An entry that does not say whether it changed (not a form Cloudflare is known to send): `unmarked` is
                        // another Worker's, `unsaid` is this Worker's own
                        "unmarked" | "unsaid" => Some(""),
                        "same" | "old" => Some(",\"modified\":false"),
                        _ => None,
                    });
                    let conflicting = of(&|l| (l == "dns").then_some(""));
                    let removed = if hosts.contains(&"old.example.com") {
                        String::new()
                    } else {
                        item(
                            "old.example.com",
                            ",\"enabled\":true,\"previews_enabled\":false",
                        )
                    };
                    // ... and a domain for Previews alone, attached in the dashboard
                    let removed = [
                        removed,
                        item(
                            "previews.example.com",
                            ",\"enabled\":false,\"previews_enabled\":true",
                        ),
                    ]
                    .into_iter()
                    .chain(late_attached.then(|| {
                        item(
                            "late.example.com",
                            ",\"enabled\":true,\"previews_enabled\":false",
                        )
                    }))
                    .filter(|d| !d.is_empty() && !hosts.iter().any(|h| d.contains(h)))
                    .collect::<Vec<_>>()
                    .join(",");
                    if hosts.contains(&"odd.example.com") {
                        // An answer that succeeds and is not a plan
                        (
                            200,
                            "{\"success\":true,\"errors\":[],\"result\":{\"added\":[]}}"
                                .to_string(),
                        )
                    } else {
                        (200, format!("{{\"success\":true,\"errors\":[],\"result\":{{\"added\":[{added}],\"updated\":[{updated}],\"removed\":[{removed}],\"conflicting\":[{conflicting}]}}}}"))
                    }
                } else if let Some(id) = route.strip_prefix("GET /workers/domains/") {
                    let service = if id == "rec-taken" || id == "rec-unmarked" {
                        "other-worker".to_string()
                    } else {
                        domains_of.lock().unwrap().clone()
                    };
                    // `mine` serves Previews alone. `unsaid` is not said to serve anything
                    let serves = match id {
                        "rec-mine" | "rec-previews" => {
                            ",\"enabled\":false,\"previews_enabled\":true"
                        }
                        "rec-unsaid" => "",
                        _ => ",\"enabled\":true,\"previews_enabled\":false",
                    };
                    (200, format!("{{\"success\":true,\"errors\":[],\"result\":{{\"id\":\"{id}\",\"service\":\"{service}\"{serves}}}}}"))
                } else if route == "PUT /workers/domains"
                    && req.text().contains("refused.example.com")
                {
                    // A name another Worker took after the plan was read: the status, the code and the text of the real API
                    // (2026-12-02)
                    (409, "{\"success\":false,\"errors\":[{\"code\":100116,\"message\":\"Hostname 'refused.example.com' already in use by other custom domain. Either delete it, try a different hostname, or use the option 'override_existing_origin' to override.\"}],\"result\":null}".to_string())
                } else if route.starts_with("DELETE /workers/domains/") {
                    // A removal is answered without a body (the real API, 2027-01-01)
                    (200, String::new())
                } else if route.starts_with("GET /queues?") {
                    if queues == "refused" {
                        (403, "{\"success\":false,\"errors\":[{\"code\":10000,\"message\":\"Authentication error\"}],\"result\":null}".to_string())
                    } else {
                        // One page holds them all: a later page is empty
                        let result = if req.path.contains("page=1&") {
                            queues
                        } else {
                            "[]"
                        };
                        (
                            200,
                            format!("{{\"success\":true,\"errors\":[],\"result\":{result}}}"),
                        )
                    }
                } else if route.ends_with("/consumers") && req.text().contains("\"max_retries\":99")
                {
                    (400, "{\"success\":false,\"errors\":[{\"code\":11003,\"message\":\"mock refusal of the consumer\"}],\"result\":null}".to_string())
                } else if req.method == "PUT"
                    && route.starts_with("PUT /workers/scripts/")
                    && route.matches('/').count() == 3
                    && (metadata(&req).contains("\"durable-object\"") || !existing.is_empty())
                {
                    // The Worker upload of a mode with Durable Object classes, or onto classes that exist: the answer Cloudflare gave to each of
                    // these on 2026-12-11. An existing class that is declared in no form refuses the whole upload
                    // (HTTP 400, code 100402) and nothing changes; otherwise a rename moves the class, a deletion
                    // removes it, a class that is new is created, and an entry for a rename or a deletion whose class
                    // does not exist is named as removable, with a note
                    let declared = declared_classes(&metadata(&req));
                    let orphans: Vec<&String> = existing
                        .iter()
                        .filter(|c| !declared.iter().any(|(name, _)| name == *c))
                        .collect();
                    if !orphans.is_empty() {
                        let details: Vec<String> = orphans
                            .iter()
                            .map(|c| format!("{{\"class\":\"{c}\",\"scenario\":\"orphaned_provisioned_namespace\",\"message\":\"class '{c}' has a provisioned Durable Object namespace (0123) but is neither in code nor in `exports`. This is an orphan; declare a `deleted` tombstone for the class to retire it.\",\"namespace_id\":\"0123\",\"suggestion\":\"declare a tombstone\"}}"))
                            .collect();
                        (400, format!("{{\"success\":false,\"errors\":[{{\"code\":100402,\"message\":\"Durable Object exports reconciliation failed:\\n- [orphaned_provisioned_namespace] …\",\"meta\":{{\"details\":[{}]}}}}],\"result\":null}}", details.join(",")))
                    } else {
                        let (mut created, mut renamed, mut deleted, mut info, mut removable) =
                            (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
                        for (name, entry) in &declared {
                            match entry {
                                Declared::RenamedTo(to) if existing.contains(name) => {
                                    existing.retain(|c| c != name);
                                    existing.push(to.clone());
                                    renamed
                                        .push(format!("{{\"from\":\"{name}\",\"to\":\"{to}\"}}"));
                                }
                                Declared::Deleted if existing.contains(name) => {
                                    existing.retain(|c| c != name);
                                    deleted.push(format!("\"{name}\""));
                                }
                                Declared::RenamedTo(_) | Declared::Deleted => {
                                    let kind = if *entry == Declared::Deleted {
                                        "deleted"
                                    } else {
                                        "renamed"
                                    };
                                    info.push(format!("{{\"class\":\"{name}\",\"scenario\":\"stale_tombstone\",\"message\":\"`{kind}` tombstone for class '{name}' has no effect. Safe to remove from `exports`.\"}}"));
                                    removable.push(format!("\"{name}\""));
                                }
                                Declared::Live => {}
                            }
                        }
                        for (name, entry) in &declared {
                            if *entry == Declared::Live && !existing.contains(name) {
                                existing.push(name.clone());
                                created.push(format!("\"{name}\""));
                            }
                        }
                        (
                            200,
                            format!(
                                "{{\"success\":true,\"errors\":[],\"result\":{{\"exports_reconciliation\":{{\"created\":[{}],\"updated\":[],\"deleted\":[{}],\"renamed\":[{}],\"transferred\":[],\"transfer_pending\":[],\"warnings\":[],\"info\":[{}],\"removable_entries\":[{}]}}}}}}",
                                created.join(","),
                                deleted.join(","),
                                renamed.join(","),
                                info.join(","),
                                removable.join(",")
                            ),
                        )
                    }
                } else if req.method == "PUT"
                    && route.ends_with("/schedules")
                    && cron_fails.load(std::sync::atomic::Ordering::SeqCst)
                {
                    (500, "{\"success\":false,\"errors\":[{\"code\":10000,\"message\":\"mock failure\"}],\"result\":null}".to_string())
                } else if route == "GET /workers/subdomain" {
                    (
                        200,
                        "{\"success\":true,\"errors\":[],\"result\":{\"subdomain\":\"mock\"}}"
                            .to_string(),
                    )
                } else if req.method == "PUT" && route.ends_with("/secrets") && refused_with != 0 {
                    // A refusal with a code Hermet explains, whose message repeats the value it was sent
                    (400, format!("{{\"success\":false,\"errors\":[{{\"code\":{refused_with},\"message\":\"mock: the secret was not taken ({})\"}}],\"result\":null}}", sent_secret_text(&req.text())))
                } else if req.method == "PUT"
                    && route.ends_with("/secrets")
                    && req.text().contains("\"name\":\"ECHOED\"")
                {
                    // An answer that repeats the value it was sent, as the JSON of the request wrote it
                    (400, format!("{{\"success\":false,\"errors\":[{{\"code\":10053,\"message\":\"the value is not accepted: {}\"}}],\"result\":null}}", sent_secret_text(&req.text())))
                } else if req.method == "PUT"
                    && route.ends_with("/secrets")
                    && req.text().contains("\"name\":\"ESCAPED\"")
                {
                    // The same answer with the value written another way: every character as a `\u` escape
                    let escaped: String = sent_secret_value(&req.text())
                        .encode_utf16()
                        .map(|u| format!("\\u{u:04x}"))
                        .collect();
                    (400, format!("{{\"success\":false,\"errors\":[{{\"code\":10053,\"message\":\"the value is not accepted: {escaped}\"}}],\"result\":null}}"))
                } else if req.method == "PUT"
                    && route.ends_with("/secrets")
                    && req.text().contains("\"name\":\"PLAIN\"")
                {
                    // The same answer without the value
                    (400, "{\"success\":false,\"errors\":[{\"code\":10053,\"message\":\"the value is not accepted\"}],\"result\":null}".to_string())
                } else if req.method == "PUT"
                    && route.ends_with("/secrets")
                    && req.text().contains("\"name\":\"NOTJSON\"")
                {
                    (
                        502,
                        format!("upstream could not take: {}", sent_secret_text(&req.text())),
                    )
                } else if req.method == "PUT"
                    && route.ends_with("/secrets")
                    && req.text().contains("\"name\":\"REFUSED\"")
                {
                    (400, "{\"success\":false,\"errors\":[{\"code\":10021,\"message\":\"the name is not accepted\"}],\"result\":null}".to_string())
                } else if route.ends_with("/secrets") {
                    (
                        200,
                        "{\"success\":true,\"errors\":[],\"result\":[]}".to_string(),
                    )
                } else {
                    (
                        200,
                        "{\"success\":true,\"errors\":[],\"result\":{}}".to_string(),
                    )
                };
                // What the Worker has of secrets from now on: an upload that was taken makes the Worker and sets the
                // secrets in its metadata beside the ones it had (`keep_bindings`); a secret that was put is there too
                if status == 200 && is_upload {
                    worker_uploads += 1;
                    worker_settings
                        .lock()
                        .unwrap()
                        .upload(&metadata(&req), worker_uploads);
                    let mut all = kept.lock().unwrap();
                    if !all.contains_key(&worker) && classes.is_empty() {
                        *set_addresses.lock().unwrap() = (false, false);
                    }
                    if let Some((changed, fail)) = owner_changes.lock().unwrap().take() {
                        *set_addresses.lock().unwrap() = changed;
                        addresses_fail.store(fail, std::sync::atomic::Ordering::SeqCst);
                    }
                    let names = all.entry(worker.clone()).or_default();
                    for (name, _) in secret_bindings(&metadata(&req)) {
                        names.retain(|n| *n != name);
                        names.push(name);
                    }
                } else if status == 200 && req.method == "PUT" && route.ends_with("/secrets") {
                    if let Some(name) = req
                        .text()
                        .split("\"name\":\"")
                        .nth(1)
                        .and_then(|rest| rest.split('"').next())
                    {
                        let mut all = kept.lock().unwrap();
                        let names = all.entry(worker.clone()).or_default();
                        names.retain(|n| n != name);
                        names.push(name.to_string());
                    }
                }
                shared.lock().unwrap().push(req);
                let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n{header}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        Mock {
            base,
            log,
            fail_cron,
            late_domain,
            fail_secret_names,
            refuse_worker,
            upload_status,
            refusal_code,
            stale_secret_names,
            secrets,
            addresses,
            fail_addresses,
            during_deploy,
            attached,
            zone_routes,
            settings,
            settings_during_deploy,
            failing_reads,
        }
    }
    /// From now on, the list of a Worker's secrets answers these names (`None`: what the Worker has)
    fn stale_secret_names(&self, names: Option<&[&str]>) {
        *self.stale_secret_names.lock().unwrap() =
            names.map(|names| names.iter().map(|n| n.to_string()).collect());
    }
    /// From now on, the list of a Worker's secrets fails (`true`) or works (`false`)
    fn fail_secret_names(&self, fail: bool) {
        self.fail_secret_names
            .store(fail, std::sync::atomic::Ordering::SeqCst);
    }
    /// From now on, a Worker upload gets this status (0: it is taken)
    fn upload_status(&self, status: u16) {
        self.upload_status
            .store(status, std::sync::atomic::Ordering::SeqCst);
    }
    /// From now on, a refused upload, and every `PUT …/secrets`, get this code (0: as before)
    fn refusal_code(&self, code: i64) {
        self.refusal_code
            .store(code, std::sync::atomic::Ordering::SeqCst);
    }
    /// The Worker has these secrets from now on (it exists)
    fn set_secrets(&self, worker: &str, names: &[&str]) {
        self.secrets.lock().unwrap().insert(
            worker.to_string(),
            names.iter().map(|n| n.to_string()).collect(),
        );
    }
    /// The names of the secrets of a Worker, or `None` when it does not exist
    fn secrets(&self, worker: &str) -> Option<Vec<String>> {
        self.secrets.lock().unwrap().get(worker).cloned()
    }
    /// The Worker exists from now on, with its workers.dev address and its preview URLs as given
    fn exists_with(&self, worker: &str, addresses: (bool, bool)) {
        self.set_secrets(worker, &[]);
        *self.addresses.lock().unwrap() = addresses;
    }
    /// What fails of the two settings from now on (see `fail_addresses` above; 0: nothing)
    fn fail_addresses(&self, what: u8) {
        self.fail_addresses
            .store(what, std::sync::atomic::Ordering::SeqCst);
    }
    /// From now on, setting the cron triggers fails (`true`) or works (`false`)
    fn fail_cron(&self, fail: bool) {
        self.fail_cron
            .store(fail, std::sync::atomic::Ordering::SeqCst);
    }
    /// The Worker exists from now on, with these settings
    fn has_settings(&self, worker: &str, settings: Settings) {
        self.set_secrets(worker, &[]);
        *self.settings.lock().unwrap() = settings;
    }
    /// The calls in order, without the reads of the check of the token, of the attached domains and of the settings that
    /// are kept: they run beside other reads, so their place is not fixed. `find` has them
    fn routes(&self) -> Vec<String> {
        let token_check = |r: &String| {
            r.starts_with("GET /zones?")
                || r.starts_with("GET /workers/domains?")
                || (r.starts_with("GET /workers/scripts/")
                    && (r.ends_with("/subdomain")
                        || SETTING_READS.iter().any(|read| r.contains(read))))
        };
        self.log
            .lock()
            .unwrap()
            .iter()
            .map(Req::route)
            .filter(|r| !token_check(r))
            .collect()
    }
    fn find(&self, prefix: &str) -> Vec<Req> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.route().starts_with(prefix))
            .cloned()
            .collect()
    }
}

/// The value in the body of a `PUT …/secrets`, as its JSON wrote it (between the quotes of `"text"`)
fn sent_secret_text(body: &str) -> String {
    body.split_once("\"text\":\"")
        .and_then(|(_, rest)| rest.rsplit_once("\",\"type\""))
        .map(|(text, _)| text.to_string())
        .unwrap_or_default()
}

/// The value in the body of a `PUT …/secrets`, as it was typed (the JSON string read back). The values the tests send
/// hold a quote and a backslash, and no other character that JSON writes with a backslash
fn sent_secret_value(body: &str) -> String {
    let mut out = String::new();
    let mut chars = sent_secret_text(body)
        .chars()
        .collect::<Vec<_>>()
        .into_iter();
    while let Some(c) = chars.next() {
        out.push(if c == '\\' {
            chars.next().unwrap_or(c)
        } else {
            c
        });
    }
    out
}

fn read_request(stream: &mut TcpStream) -> Option<Req> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 65536];
    let head_end = loop {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, path) = (first.next()?.to_string(), first.next()?.to_string());
    let header = |name: &str| {
        head.split("\r\n").find_map(|l| {
            l.split_once(':')
                .filter(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.trim().to_string())
        })
    };
    let mut body = buf[head_end + 4..].to_vec();
    if let Some(len) = header("content-length").and_then(|l| l.parse::<usize>().ok()) {
        while body.len() < len {
            let n = stream.read(&mut chunk).ok()?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..n]);
        }
    } else if header("transfer-encoding").is_some_and(|t| t.contains("chunked")) {
        while !body.ends_with(b"0\r\n\r\n") {
            let n = stream.read(&mut chunk).ok()?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..n]);
        }
        body = dechunk(&body);
    }
    Some(Req {
        method,
        path,
        auth: header("authorization").unwrap_or_default(),
        body,
    })
}

fn dechunk(mut data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(p) = data.windows(2).position(|w| w == b"\r\n") {
        let size =
            usize::from_str_radix(String::from_utf8_lossy(&data[..p]).trim(), 16).unwrap_or(0);
        data = &data[p + 2..];
        if size == 0 || data.len() < size {
            break;
        }
        out.extend_from_slice(&data[..size]);
        data = &data[(size + 2).min(data.len())..];
    }
    out
}

/// The metadata part of the Worker upload (multipart)
fn metadata(req: &Req) -> String {
    let text = req.text();
    let at = text.find("name=\"metadata\"").expect("no metadata part");
    let start = at + text[at..].find("\r\n\r\n").unwrap() + 4;
    let end = start + text[start..].find("\r\n--").unwrap();
    text[start..end].to_string()
}

/// What an upload's `exports` says about one Durable Object class
#[derive(Debug, PartialEq, Eq)]
enum Declared {
    Live,
    RenamedTo(String),
    Deleted,
}

/// The secrets an upload's metadata sets: the name and the value of each `secret_text` binding. The metadata is
/// written by Hermet with the name first and the value last, and a session key has no character that JSON escapes.
fn secret_bindings(metadata: &str) -> Vec<(String, String)> {
    metadata
        .split("{\"name\":\"")
        .skip(1)
        .filter_map(|entry| {
            let (name, rest) = entry.split_once("\",\"type\":\"secret_text\",\"text\":\"")?;
            Some((name.to_string(), rest.split('"').next()?.to_string()))
        })
        .collect()
}

/// The Durable Object classes in an upload's metadata: the entries of `exports` whose type is `durable-object`, by name.
/// The metadata is written by Hermet with no space and no brace inside an entry's own values.
fn declared_classes(metadata: &str) -> Vec<(String, Declared)> {
    let Some(at) = metadata.find("\"exports\":{") else {
        return Vec::new();
    };
    let mut rest = &metadata[at + "\"exports\":{".len()..];
    let mut classes = Vec::new();
    // One entry at a time: "Name":{ … }, where an entry of a worker holds one more pair of braces ("cache":{…})
    while let Some(name) = rest.strip_prefix('"').and_then(|r| r.split('"').next()) {
        let body_at = name.len() + 3; // the name's two quotes and the colon
        let mut depth = 0usize;
        let end = rest[body_at..].char_indices().find_map(|(i, c)| {
            depth = match c {
                '{' => depth + 1,
                '}' => depth - 1,
                _ => depth,
            };
            (depth == 0).then_some(body_at + i + 1)
        });
        let Some(end) = end else { break };
        let body = &rest[body_at..end];
        if body.contains("\"type\":\"durable-object\"") {
            let renamed = body
                .split("\"renamed_to\":\"")
                .nth(1)
                .and_then(|r| r.split('"').next());
            let entry = match renamed {
                Some(to) => Declared::RenamedTo(to.to_string()),
                None if body.contains("\"state\":\"deleted\"") => Declared::Deleted,
                None => Declared::Live,
            };
            classes.push((name.to_string(), entry));
        }
        rest = match rest[end..].strip_prefix(',') {
            Some(next) => next,
            None => break,
        };
    }
    classes
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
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

/// Copies a sample (configured in cloudflare.rs) to a temporary directory and makes it a workspace of its own
fn site(sample: &str, tag: &str, cargo_extra: &str) -> PathBuf {
    let repo = repo();
    let from = repo.join("examples").join(sample);
    let dir = std::env::temp_dir().join(format!("hermet-deploy-mock-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    for f in [
        "build.rs",
        "cloudflare.rs",
        "src",
        "static",
        "public",
        "db",
        "content",
    ] {
        if from.join(f).exists() {
            copy(&from.join(f), &dir.join(f));
        }
    }
    if from.join("node_modules").exists() {
        std::os::unix::fs::symlink(from.join("node_modules"), dir.join("node_modules")).unwrap();
    }
    fs::copy(repo.join("Cargo.lock"), dir.join("Cargo.lock")).unwrap();
    let root_toml = fs::read_to_string(repo.join("Cargo.toml")).unwrap();
    let crates = repo.join("crates").to_string_lossy().to_string();
    let mut toml = fs::read_to_string(from.join("Cargo.toml"))
        .unwrap()
        .replace("path = \"../../crates/", &format!("path = \"{crates}/"));
    for dep in ["worker", "futures-util", "serde", "serde_json"] {
        if let Some(line) = root_toml
            .lines()
            .find(|l| l.starts_with(&format!("{dep} = ")))
        {
            toml = toml.replace(&format!("{dep} = {{ workspace = true }}"), line);
        }
    }
    // Settings of a table the sample already has go into that table (TOML does not allow the same table twice)
    let table = "[package.metadata.hermet.prerender]\n";
    match cargo_extra.trim_start().strip_prefix(table) {
        Some(lines) if toml.contains(table) => {
            toml = toml.replacen(table, &format!("{table}{lines}"), 1)
        }
        _ => toml.push_str(cargo_extra),
    }
    toml.push_str("\n[workspace]\n\n");
    toml.push_str(&root_toml[root_toml.find("[profile.release]").unwrap()..]);
    fs::write(dir.join("Cargo.toml"), toml).unwrap();
    dir
}

/// The values the shop's mode dev reads from the environment (anything works with the mock API)
const SHOP_DEV: [(&str, &str); 3] = [
    ("SHOP_DEV_NAME", "alice"),
    ("SHOP_DEV_DB_ID", "dev-db"),
    ("SHOP_DEV_SESSIONS_ID", "dev-sessions"),
];

/// Runs `hermet deploy [--mode <mode>]` against the mock API. Returns (success, output)
fn deploy(dir: &Path, env: Option<&str>, mock: &Mock) -> (bool, String) {
    deploy_with(dir, env, &[], mock)
}

/// `deploy` with extra arguments (`--no-build`)
fn deploy_with(dir: &Path, env: Option<&str>, extra: &[&str], mock: &Mock) -> (bool, String) {
    deploy_in(dir, env, extra, &[], mock)
}

/// `deploy_with`, with more environment variables for the deploy and the build it starts
fn deploy_in(
    dir: &Path,
    env: Option<&str>,
    extra: &[&str],
    vars: &[(&str, &str)],
    mock: &Mock,
) -> (bool, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hermet"));
    command.envs(vars.iter().copied());
    command.arg("deploy");
    if let Some(e) = env {
        command.args(["--mode", e]);
    }
    command.envs(SHOP_DEV);
    let out = command
        .args(extra)
        .arg("--dir")
        .arg(dir)
        .env("CLOUDFLARE_API_TOKEN", TOKEN)
        .env("CLOUDFLARE_ACCOUNT_ID", "acct123")
        .env("HERMET_TEST_API_BASE", &mock.base)
        .env("CARGO_TARGET_DIR", repo().join("target"))
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text)
}

/// A site as `hermet new` writes it, reduced to one page that is a whole document: no layout, no component, no page
/// rendered at build time, and so no JS and no HTML to serve (no public files). The tests below start from it.
fn plain(dir: &Path) {
    fs::remove_dir_all(dir.join("src/components")).unwrap();
    fs::remove_dir_all(dir.join("src/bin")).unwrap();
    fs::remove_file(dir.join("src/global.css")).unwrap();
    // Each replacement must find its text: the helper follows what hermet new writes
    let edit = |file: &str, from: &str, to: &str| {
        let text = fs::read_to_string(dir.join(file)).unwrap();
        assert!(text.contains(from), "{file}: {from}");
        fs::write(dir.join(file), text.replace(from, to)).unwrap();
    };
    edit("src/lib.rs", "pub mod components;\n", "");
    edit("cloudflare.rs", ".build(Build::prerender())", "");
    let cargo = fs::read_to_string(dir.join("Cargo.toml")).unwrap();
    let (from, to) = (
        cargo.find("# The render program").unwrap(),
        cargo.find("[dependencies]").unwrap(),
    );
    fs::write(
        dir.join("Cargo.toml"),
        format!("{}{}", &cargo[..from], &cargo[to..]),
    )
    .unwrap();
    fs::write(dir.join("src/manifest.rs"), "use hermet::{App, Page};\n\nuse crate::pages::home;\n\npub fn app() -> App {\n    App::new(hermet::generated!())\n        .page(Page::at(\"/\", home::load).until_deploy())\n}\n").unwrap();
    fs::write(dir.join("src/pages/home.rs"), "use hermet::Result;\n\npub struct HomeView {\n    message: &'static str,\n}\nhermet::template!(HomeView, \"pages/home.html\");\n\npub async fn load() -> Result<HomeView> {\n    Ok(HomeView { message: \"Running on Hermet.\" })\n}\n").unwrap();
    fs::write(dir.join("src/pages/home.html"), "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>t</title>\n{hermet:head}\n</head>\n<body>\n<p>{message}</p>\n</body>\n</html>\n").unwrap();
}

/// Give a test site a session store and enable it in the manifest.
fn enable_sessions(site: &Path) {
    for (file, from, add) in [
        (
            "src/manifest.rs",
            "App::new(hermet::generated!())",
            r#".sessions(hermet::Sessions::kv("SESSIONS"))"#,
        ),
        (
            "cloudflare.rs",
            r#".compatibility_date("2026-11-13")"#,
            r#".env(Kv::binding("SESSIONS"), bindings::kv().id("test-sessions"))"#,
        ),
    ] {
        let text = fs::read_to_string(site.join(file)).unwrap();
        assert!(text.contains(from), "{file}: {from}");
        fs::write(site.join(file), text.replace(from, &format!("{from}{add}"))).unwrap();
    }
}

#[test]
fn deploy_with_and_without_assets_against_a_mock_api() {
    if std::env::var("HERMET_DEPLOY_MOCK_TEST").as_deref() != Ok("1") {
        eprintln!(
            "runs only with HERMET_DEPLOY_MOCK_TEST=1 (needs worker-build and the wasm32 target)"
        );
        return;
    }

    // 1. No public files (the hermet new template, reduced to one page). No --mode; mode default
    let base = std::env::temp_dir().join(format!("hermet-deploy-mock-new-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let made = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["new", "plain", "--hermet-path"])
        .arg(repo())
        .current_dir(&base)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let plain = base.join("plain");
    self::plain(&plain);
    let mock = Mock::start(false);
    // A sessionless site still checks queues. Only the final report asks for secret names, and that
    // request failing cannot block the upload.
    mock.fail_secret_names(true);
    let (ok, out) = deploy(&plain, None, &mock);
    assert!(ok, "{out}");
    assert!(out.contains("Target: plain (mode default)"), "{out}");
    let routes = mock.routes();
    assert_eq!(
        routes[..4],
        [
            "GET /queues?page=1&per_page=100",
            "PUT /workers/scripts/plain",
            "POST /workers/scripts/plain/subdomain",
            "PUT /workers/scripts/plain/schedules"
        ],
        "{routes:?}"
    );
    assert_eq!(
        mock.find("GET /workers/scripts/plain/secrets").len(),
        1,
        "{routes:?}"
    );
    assert!(out.contains("secrets: could not fetch the list"), "{out}");
    assert!(
        !out.contains("queue"),
        "nothing is said about queues: {out}"
    );
    assert!(
        !routes.iter().any(|r| r.contains("assets")),
        "the public file API is not called: {routes:?}"
    );
    assert!(
        !routes.iter().any(|r| r.contains("/domains")),
        "without Worker::domains the domains API is not called: {routes:?}"
    );
    assert!(!metadata(&mock.find("PUT /workers/scripts/plain")[0]).contains("\"assets\""));
    // The site has neither static/ nor public/: a second deploy with nothing changed does not run the build script, so the site crate
    // is not compiled again (2026-11-30. Before, both folders were watched while missing and cargo ran the build script every time)
    // Cargo's line is "Compiling plain v0.1.0 (…)", with color codes between the two words when it is told to color its output (as in CI)
    let compiled = |out: &str| {
        out.lines()
            .any(|l| l.contains("Compiling") && l.contains(" plain v"))
    };
    assert!(
        compiled(&out),
        "the first build compiles the site crate: {out}"
    );
    let mock = Mock::start(false);
    let (ok, out) = deploy(&plain, None, &mock);
    assert!(
        ok && !compiled(&out),
        "nothing changed, so the site crate is not compiled again: {out}"
    );

    // 1a. A token that may not use the Worker: named with the permission, before anything is written, and every call is a read
    for args in [&[][..], &["--no-build"][..]] {
        let mock = Mock::start(false);
        mock.refuse_worker
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let (ok, out) = deploy_with(&plain, None, args, &mock);
        assert!(
            !ok && out
                .contains("Failed: token (it cannot use the Worker plain in the account acct123")
                && out.contains("Workers Scripts: Edit")
                && out.contains("Nothing was written to Cloudflare"),
            "{out}"
        );
        assert!(
            mock.log.lock().unwrap().iter().all(|r| r.method == "GET"),
            "{:?}",
            mock.routes()
        );
        assert!(!out.contains(TOKEN), "the token is never printed");
    }

    // 1b. Zero public files (an empty public directory, no _headers or _redirects): sends an empty list, uses the JWT from the session response
    //     as the completion token, and sends the Worker (Wrangler also sends the empty list as is). The site has one image, and the public
    //     directory is emptied before a run where the build script does not run (unchanged sources). The Worker names no JS or CSS file,
    //     which would stop the deploy (3f)
    fs::create_dir_all(plain.join("static")).unwrap();
    fs::write(plain.join("static/logo.png"), "logo").unwrap();
    let mock = Mock::start(false);
    let (ok, out) = deploy(&plain, None, &mock);
    assert!(ok && out.contains("Public files: 1 files"), "{out}");
    fs::remove_dir_all(plain.join(".hermet/public")).unwrap();
    fs::create_dir_all(plain.join(".hermet/public")).unwrap();
    let mock = Mock::start(false);
    let (ok, out) = deploy(&plain, None, &mock);
    assert!(
        ok && out.contains("Public files: 0 files") && out.contains("sent 0 (the manifest has 0"),
        "{out}"
    );
    assert_eq!(
        mock.find("POST /workers/scripts/plain/assets-upload-session")[0].text(),
        "{\"manifest\":{}}"
    );
    assert!(
        !mock
            .routes()
            .iter()
            .any(|r| r.starts_with("POST /workers/assets/upload")),
        "{:?}",
        mock.routes()
    );
    assert!(
        metadata(&mock.find("PUT /workers/scripts/plain")[0]).contains(&format!(
            "\"assets\":{{\"jwt\":\"{UPLOAD_JWT}\",\"config\":{{}}}}"
        ))
    );

    // 1c. The same site under a base path (Issue #625): the files keep their paths, and Cloudflare is told where they are served.
    //     The build is for that place: it is not sent to another one
    let config = fs::read_to_string(plain.join("cloudflare.rs")).unwrap();
    let place = |path: &str| {
        let new = format!("Config::new().base_path(\"{path}\")");
        fs::write(
            plain.join("cloudflare.rs"),
            config.replacen("Config::new()", &new, 1),
        )
        .unwrap();
    };
    place("/blog");
    let mock = Mock::start(false);
    let (ok, out) = deploy(&plain, None, &mock);
    assert!(ok && out.contains("workers.dev/blog/"), "{out}");
    let session = mock.find("POST /workers/scripts/plain/assets-upload-session")[0].text();
    assert!(
        session.contains("\"/static/logo.") && !session.contains("blog"),
        "{session}"
    );
    let sent = metadata(&mock.find("PUT /workers/scripts/plain")[0]);
    assert!(
        sent.contains("\"base_path\":\"/blog\"")
            && sent.contains("/blog/static/*\\n")
            && !sent.contains("\\n/static/"),
        "{sent}"
    );
    place("/products/blog");
    let mock = Mock::start(false);
    let (ok, out) = deploy_with(&plain, None, &["--no-build"], &mock);
    assert!(
        !ok && out.contains("the build in place is for the base path /blog")
            && out.contains("has /products/blog. Nothing was written to Cloudflare")
            && mock.routes().is_empty(),
        "{out}"
    );
    let _ = fs::remove_dir_all(&base);

    // 2. Public files without static generation (the shop: Client Island JS served from Static Assets). Deployed to the shop's mode dev
    let shop = site("shop", "shop", "");
    let dev = Some("dev");
    // The shop has neither static/ nor public/, and the build script watches neither, so a run with unchanged sources skips the build
    // script and leaves the public directory alone. The "leftover file" in 3 happens on such a skipped run
    let mock = Mock::start(false);
    let (ok, out) = deploy(&shop, dev, &mock);
    assert!(ok, "{out}");
    let name = "hermet-shop-dev-alice";
    let routes = mock.routes();
    let session = routes
        .iter()
        .position(|r| r == &format!("POST /workers/scripts/{name}/assets-upload-session"))
        .expect("upload session");
    let uploads: Vec<usize> = routes
        .iter()
        .enumerate()
        .filter(|(_, r)| r.starts_with("POST /workers/assets/upload"))
        .map(|(i, _)| i)
        .collect();
    let script = routes
        .iter()
        .position(|r| r == &format!("PUT /workers/scripts/{name}"))
        .expect("Worker upload");
    // The mock API splits the files into 2 batches if there are 2 or more, 1 batch if there is one
    let files = mock.find(&format!(
        "POST /workers/scripts/{name}/assets-upload-session"
    ))[0]
        .text()
        .matches("\"hash\":")
        .count();
    assert!(files >= 1, "{routes:?}");
    let preflight_ok = routes[..2].iter().any(|r| r.starts_with("GET /queues?"))
        && routes[..2].iter().any(|r| r.ends_with("/secrets"));
    assert!(
        session == 2
            && preflight_ok
            && uploads.len() == files.min(2)
            && uploads.iter().all(|&u| session < u && u < script),
        "the two reads -> session -> upload per batch -> Worker: {routes:?}"
    );
    // Uploads authenticate with the JWT from the session; everything else uses the account token
    for r in mock.log.lock().unwrap().iter() {
        let want = if r.route().starts_with("POST /workers/assets/upload") {
            UPLOAD_JWT
        } else {
            TOKEN
        };
        assert_eq!(r.auth, format!("Bearer {want}"), "{}", r.route());
    }
    // The list: files in the public directory (without _headers)
    let public = shop.join(".hermet/public");
    let session_body = mock.find(&format!(
        "POST /workers/scripts/{name}/assets-upload-session"
    ))[0]
        .text();
    assert!(
        session_body.starts_with("{\"manifest\":{\"/assets/") && !session_body.contains("_headers"),
        "{session_body}"
    );
    let first_list = session_body.clone();
    // Batch body: part name is the hash, content is base64, type is JS
    let upload = mock.find("POST /workers/assets/upload")[0].text();
    assert!(
        upload.contains("Content-Type: text/javascript; charset=utf-8")
            && upload.contains("filename=\""),
        "{}",
        &upload[..upload.len().min(600)]
    );
    // Worker metadata: the completion token and the _headers contents (serving rules)
    let meta = metadata(&mock.find(&format!("PUT /workers/scripts/{name}"))[0]);
    let headers = fs::read_to_string(public.join("_headers")).unwrap();
    let headers_json = format!("\"_headers\":{}", serde_like(&headers));
    assert!(
        meta.contains(&format!(
            "\"assets\":{{\"jwt\":\"{COMPLETION_JWT}\",\"config\":{{{headers_json}}}}}"
        )),
        "{meta}"
    );
    assert!(headers.contains("/assets/*"), "{headers}");

    // 3. An HTML file without a CSP rule is left in the public directory (a run where the build script does not run and the public directory is not cleared): the checks stop
    fs::write(public.join("stale.html"), "<p>stale</p>").unwrap();
    let mock = Mock::start(false);
    let (ok, out) = deploy(&shop, dev, &mock);
    assert!(
        !ok && out.contains("public.page") && out.contains("Nothing was written to Cloudflare"),
        "{out}"
    );
    assert_eq!(
        mock.routes(),
        Vec::<String>::new(),
        "the API is never called"
    );
    fs::remove_file(public.join("stale.html")).unwrap();

    // 3b. Review (2026-11-22): a Pages _worker.js (file or folder) at the top of the public directory:
    //     to avoid publishing server-side code, building the list stops, and the API is never called
    for as_dir in [false, true] {
        let worker_js = public.join("_worker.js");
        if as_dir {
            fs::create_dir_all(&worker_js).unwrap();
            fs::write(worker_js.join("index.js"), "export default {}").unwrap();
        } else {
            fs::write(&worker_js, "export default {}").unwrap();
        }
        let mock = Mock::start(false);
        let (ok, out) = deploy(&shop, dev, &mock);
        assert!(
            !ok && out.contains("_worker.js") && out.contains("Nothing was written to Cloudflare"),
            "{out}"
        );
        assert_eq!(
            mock.routes(),
            Vec::<String>::new(),
            "_worker.js (folder: {as_dir}): the API is never called"
        );
        if as_dir {
            fs::remove_dir_all(&worker_js).unwrap()
        } else {
            fs::remove_file(&worker_js).unwrap()
        }
    }

    // 3c. An unreadable _redirects (not UTF-8): it is not treated as "not set"; the deploy stops, and the API is never called
    fs::write(public.join("_redirects"), [0xff, 0xfe, b'/', b'a']).unwrap();
    let mock = Mock::start(false);
    let (ok, out) = deploy(&shop, dev, &mock);
    assert!(
        !ok && out.contains("_redirects (") && out.contains("Nothing was written to Cloudflare"),
        "{out}"
    );
    assert_eq!(
        mock.routes(),
        Vec::<String>::new(),
        "unreadable _redirects: the API is never called"
    );

    // 3d. A readable _redirects and captions (.vtt) placed by the site: the _redirects contents go into the Worker metadata (not sent as a file),
    //     and the .vtt is sent with the same type as Wrangler (text/vtt; charset=utf-8)
    fs::write(public.join("_redirects"), "/old /new 301\n").unwrap();
    fs::create_dir_all(public.join("captions")).unwrap();
    fs::write(public.join("captions/ja.vtt"), "WEBVTT\n").unwrap();
    let mock = Mock::start(false);
    let (ok, out) = deploy(&shop, dev, &mock);
    assert!(ok, "{out}");
    let session_body = mock.find(&format!(
        "POST /workers/scripts/{name}/assets-upload-session"
    ))[0]
        .text();
    assert!(
        session_body.contains("\"/captions/ja.vtt\"")
            && !session_body.contains("_redirects")
            && !session_body.contains("_headers"),
        "{session_body}"
    );
    let uploads: String = mock
        .find("POST /workers/assets/upload")
        .iter()
        .map(Req::text)
        .collect();
    assert!(
        uploads.contains("Content-Type: text/vtt; charset=utf-8"),
        "{}",
        &uploads[..uploads.len().min(800)]
    );
    let meta = metadata(&mock.find(&format!("PUT /workers/scripts/{name}"))[0]);
    assert!(
        meta.contains("\"_redirects\":\"/old /new 301\\n\"") && meta.contains("\"_headers\":"),
        "{meta}"
    );
    assert!(
        out.contains("mode: multipart (per bucket, base64)"),
        "{out}"
    );

    // 3e. Cloudflare asks for one at a time (wrangler_single_asset_uploads in the JWT): each file is sent raw
    //     to /workers/assets/upload/<hash>, with its type in the Content-Type header. The completion token from the last response goes into the Worker
    let mock = Mock::start_with(false, SINGLE_JWT);
    let (ok, out) = deploy(&shop, dev, &mock);
    assert!(ok && out.contains("mode: one at a time (raw)"), "{out}");
    let singles = mock.find("POST /workers/assets/upload/");
    let files = mock.find(&format!(
        "POST /workers/scripts/{name}/assets-upload-session"
    ))[0]
        .text()
        .matches("\"hash\":")
        .count();
    assert_eq!(singles.len(), files, "{:?}", mock.routes());
    assert!(
        singles.iter().any(|r| r.body == b"WEBVTT\n")
            && singles
                .iter()
                .all(|r| r.auth == format!("Bearer {SINGLE_JWT}")),
        "sent raw, with the session JWT"
    );
    assert!(
        metadata(&mock.find(&format!("PUT /workers/scripts/{name}"))[0])
            .contains(&format!("\"jwt\":\"{COMPLETION_JWT}\""))
    );

    // 3f. The public directory is emptied before a run where the build script does not run (unchanged sources), and the Worker names
    //     Client Island JS (Issue #495): the deploy names the file and stops, and the API is never called. The next deploy writes the
    //     files again and sends them
    fs::remove_dir_all(&public).unwrap();
    fs::create_dir_all(&public).unwrap();
    let mock = Mock::start(false);
    let (ok, out) = deploy(&shop, dev, &mock);
    assert!(
        !ok && out.contains("error [build.public_file] the built Worker names /assets/")
            && out.contains("Nothing was written to Cloudflare"),
        "{out}"
    );
    assert_eq!(
        mock.routes(),
        Vec::<String>::new(),
        "a public file is missing: the API is never called"
    );
    let mock = Mock::start(false);
    let (ok, out) = deploy(&shop, dev, &mock);
    assert!(ok, "{out}");
    assert_eq!(
        mock.find(&format!(
            "POST /workers/scripts/{name}/assets-upload-session"
        ))[0]
            .text(),
        first_list,
        "the same files as in 2"
    );

    // 6. The public file upload fails: the Worker is not sent
    let mock = Mock::start(true);
    let (ok, out) = deploy(&shop, dev, &mock);
    assert!(
        !ok && out.contains("no new Worker was published") && out.contains("mock failure"),
        "{out}"
    );
    let routes = mock.routes();
    assert!(
        routes
            .iter()
            .any(|r| r.starts_with("POST /workers/assets/upload")),
        "{routes:?}"
    );
    assert!(
        !routes
            .iter()
            .any(|r| r.starts_with(&format!("PUT /workers/scripts/{name}"))),
        "the Worker is not sent: {routes:?}"
    );

    // 7. public/ created with no change to the sources (2026-11-30): the build script watches only the folders that were there, so
    //    cargo alone would skip it, as in 3. The CLI passes the folders that are there to the build, and cargo runs the build script
    //    when that value changes: the file is built and sent. Removed again, the file is gone from the public directory and from what is sent.
    //    Between the two, a build of another profile (hermet check --full: cargo build, dev profile, wasm32) sees the new folder first.
    //    Cargo keeps the value per profile, so the release build of the deploy still runs its build script (added in review: with one
    //    record for the site, the check's build wrote the folder down and the deploy left the file out)
    fs::create_dir_all(shop.join("public")).unwrap();
    fs::write(shop.join("public/robots.txt"), "User-agent: *\n").unwrap();
    let checked = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["check", "--mode", "dev", "--full"])
        .envs(SHOP_DEV)
        .current_dir(&shop)
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let mock = Mock::start(false);
    let (ok, out) = deploy(&shop, dev, &mock);
    assert!(ok, "{out}");
    assert_eq!(
        fs::read_to_string(public.join("robots.txt")).unwrap(),
        "User-agent: *\n"
    );
    assert!(
        mock.find(&format!(
            "POST /workers/scripts/{name}/assets-upload-session"
        ))[0]
            .text()
            .contains("\"/robots.txt\""),
        "{:?}",
        mock.routes()
    );
    fs::remove_dir_all(shop.join("public")).unwrap();
    let mock = Mock::start(false);
    let (ok, out) = deploy(&shop, dev, &mock);
    assert!(ok, "{out}");
    assert!(!public.join("robots.txt").exists());
    assert!(!mock.find(&format!(
        "POST /workers/scripts/{name}/assets-upload-session"
    ))[0]
        .text()
        .contains("robots.txt"));
    // The reverse (added in review): public/ is created, only the check's build (dev profile) sees it and writes its file to the
    // public directory, and public/ is removed before the deploy. The release build is started with the same folders as its
    // last run, so cargo alone would skip its build script and the file would stay and be sent. The public directory says which
    // folders it was written with, and the deploy has the build script run when the site no longer has them
    fs::create_dir_all(shop.join("public")).unwrap();
    fs::write(shop.join("public/robots.txt"), "User-agent: *\n").unwrap();
    let checked = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["check", "--mode", "dev", "--full"])
        .envs(SHOP_DEV)
        .current_dir(&shop)
        .output()
        .unwrap();
    assert!(
        checked.status.success() && public.join("robots.txt").is_file(),
        "the check's build wrote the file: {}",
        String::from_utf8_lossy(&checked.stderr)
    );
    fs::remove_dir_all(shop.join("public")).unwrap();
    let mock = Mock::start(false);
    let (ok, out) = deploy(&shop, dev, &mock);
    assert!(ok, "{out}");
    assert!(
        !public.join("robots.txt").exists(),
        "the file of a removed public/ is not left in the public directory"
    );
    assert!(!mock.find(&format!(
        "POST /workers/scripts/{name}/assets-upload-session"
    ))[0]
        .text()
        .contains("robots.txt"));
    let _ = fs::remove_dir_all(&shop);

    // 4. Static generation (rendered by a Worker; no prerender settings in Cargo.toml). Mode default
    let pre = site("prerender-worker", "prerender", "");
    let mock = Mock::start(false);
    let (ok, out) = deploy(&pre, None, &mock);
    assert!(ok, "{out}");
    assert!(
        out.contains("Static generation") && out.contains("static generation: 5-6. checks passed"),
        "{out}"
    );
    let session_body =
        mock.find("POST /workers/scripts/hermet-prerender-worker/assets-upload-session")[0].text();
    assert!(
        session_body.contains("\"/notes/hello/index.html\""),
        "{session_body}"
    );
    let meta = metadata(&mock.find("PUT /workers/scripts/hermet-prerender-worker")[0]);
    // (the sample's Client Island JS has its /assets/* rule first)
    assert!(
        meta.contains("\"_headers\":\"/assets/*\\n")
            && meta.contains("\\n/notes/hello/\\n  content-security-policy:"),
        "{meta}"
    );

    // 4b. --no-build: publish the outputs from 4 (build/, .hermet/public and the build record the deploy left) without
    //     building or generating. As proof that nothing is built, the Worker's files and the generated page keep their times
    let stamp = |p: &Path| fs::metadata(p).unwrap().modified().unwrap();
    let (wasm, page) = (
        pre.join("build/index_bg.wasm"),
        pre.join(".hermet/public/notes/hello/index.html"),
    );
    let before = (stamp(&wasm), stamp(&page));
    let mock = Mock::start(false);
    let (ok, out) = deploy_with(&pre, None, &["--no-build"], &mock);
    assert!(ok, "{out}");
    assert!(
        out.contains("--no-build: skipping the build and static generation")
            && !out.contains("Static generation")
            && !out.contains("Build: worker-build"),
        "{out}"
    );
    assert_eq!(
        (stamp(&wasm), stamp(&page)),
        before,
        "nothing was built or generated"
    );
    let session_body =
        mock.find("POST /workers/scripts/hermet-prerender-worker/assets-upload-session")[0].text();
    assert!(
        session_body.contains("\"/notes/hello/index.html\""),
        "{session_body}"
    );
    assert!(
        metadata(&mock.find("PUT /workers/scripts/hermet-prerender-worker")[0])
            .contains("\\n/notes/hello/\\n  content-security-policy:")
    );
    // The output checks are the same with --no-build: an HTML file without a CSP rule stops it
    fs::write(pre.join(".hermet/public/stale.html"), "<p>stale</p>").unwrap();
    let mock = Mock::start(false);
    let (ok, out) = deploy_with(&pre, None, &["--no-build"], &mock);
    assert!(
        !ok && out.contains("public.page") && out.contains("Nothing was written to Cloudflare"),
        "{out}"
    );
    assert_eq!(mock.routes(), Vec::<String>::new());
    fs::remove_file(pre.join(".hermet/public/stale.html")).unwrap();
    // Missing outputs: no Worker files (build/) -> stops before calling the API
    fs::rename(pre.join("build"), pre.join("build-keep")).unwrap();
    let mock = Mock::start(false);
    let (ok, out) = deploy_with(&pre, None, &["--no-build"], &mock);
    assert!(
        !ok && out.contains("cannot collect the Worker files")
            && out.contains("Nothing was written to Cloudflare"),
        "{out}"
    );
    assert_eq!(
        mock.routes(),
        Vec::<String>::new(),
        "no build/: the API is never called"
    );
    fs::rename(pre.join("build-keep"), pre.join("build")).unwrap();
    // No public directory -> stops before calling the API (does not publish it empty)
    fs::rename(pre.join(".hermet/public"), pre.join(".hermet/public-keep")).unwrap();
    let mock = Mock::start(false);
    let (ok, out) = deploy_with(&pre, None, &["--no-build"], &mock);
    assert!(
        !ok && out.contains("Nothing was written to Cloudflare"),
        "{out}"
    );
    assert_eq!(
        mock.routes(),
        Vec::<String>::new(),
        "no .hermet/public: the API is never called"
    );
    fs::rename(pre.join(".hermet/public-keep"), pre.join(".hermet/public")).unwrap();
    let _ = fs::remove_dir_all(&pre);

    // 5. The static generation assemble step adds a <script> not in the CSP: generation stops, and the API is not called
    let bad = r#"["sh", "-c", "printf '<script>alert(1)</script>' >> \"$HERMET_PRERENDER_OUT/notes/hello/index.html\""]"#;
    let pre = site(
        "prerender-worker",
        "prerender-bad",
        &format!("\n[package.metadata.hermet.prerender]\nassemble = {bad}\n"),
    );
    let mock = Mock::start(false);
    let (ok, out) = deploy(&pre, None, &mock);
    assert!(
        !ok && out.contains("Failed: static generation")
            && out.contains("/notes/hello/: the content of <script>"),
        "{out}"
    );
    assert_eq!(
        mock.routes(),
        Vec::<String>::new(),
        "the API is never called"
    );
    assert!(!pre.join(".hermet/public/notes/hello/index.html").exists());
    let _ = fs::remove_dir_all(&pre);
}

/// `Worker::domains`: the deploy makes the Worker's custom domains that list, with the calls Wrangler makes, and stops
/// before changing any domain when a name is another Worker's, has a DNS record, or is the Worker's own with other settings
#[test]
fn custom_domains_against_a_mock_api() {
    if std::env::var("HERMET_DEPLOY_MOCK_TEST").as_deref() != Ok("1") {
        eprintln!(
            "runs only with HERMET_DEPLOY_MOCK_TEST=1 (needs worker-build and the wasm32 target)"
        );
        return;
    }
    // A site of its own name: the tests here share one Cargo target folder, and two sites named alike would build over each other
    let base =
        std::env::temp_dir().join(format!("hermet-deploy-mock-domains-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let made = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["new", "with-domains", "--hermet-path"])
        .arg(repo())
        .current_dir(&base)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let site = base.join("with-domains");
    plain(&site);
    let template = fs::read_to_string(site.join("cloudflare.rs")).unwrap();
    assert_eq!(template.matches("Worker::new(\"with-domains\")").count(), 1);
    let with = |calls: &str| {
        fs::write(
            site.join("cloudflare.rs"),
            template.replace(
                "Worker::new(\"with-domains\")",
                &format!("Worker::new(\"with-domains\"){calls}"),
            ),
        )
        .unwrap()
    };
    let script = "/workers/scripts/with-domains";
    let assert_domains_phase = |mock: &Mock, expected_domain_steps: &[String]| {
        let routes = mock.routes();
        let upload = routes
            .iter()
            .position(|r| r == &format!("PUT {script}"))
            .unwrap_or_else(|| panic!("missing PUT {script}: {routes:?}"));
        let subdomain = routes
            .iter()
            .position(|r| r == &format!("POST {script}/subdomain"))
            .unwrap_or_else(|| panic!("missing POST {script}/subdomain: {routes:?}"));
        assert!(upload < subdomain, "{routes:?}");
        let wave = &routes[upload + 1..subdomain];
        let schedules = format!("PUT {script}/schedules");
        assert!(
            wave.iter().any(|r| r == &schedules),
            "cron must run between upload and subdomain: {routes:?}"
        );
        let domain_steps: Vec<String> = wave.iter().filter(|r| **r != schedules).cloned().collect();
        assert_eq!(domain_steps, expected_domain_steps, "{routes:?}");
    };
    let attach = |host: &str| {
        format!(
            r#"{{"hostname":"{host}","service":"with-domains","enabled":true,"previews_enabled":false}}"#
        )
    };
    // The Worker was there before the deploy, with the domains old.example.com and previews.example.com
    let had_domains = || {
        let mock = Mock::start(false);
        mock.exists_with("with-domains", (true, true));
        mock
    };
    let plan_call = format!("POST {script}/domains/changeset?replace_state=true");
    let steps = |calls: &[&str]| -> Vec<String> {
        std::iter::once(plan_call.clone())
            .chain(calls.iter().map(|c| c.to_string()))
            .collect()
    };
    let attached = |mock: &Mock| -> Vec<String> {
        mock.find("PUT /workers/domains")
            .iter()
            .map(|r| r.text())
            .collect()
    };
    // 1. New names only: the plan is asked for, then each domain is added, and the one that is not in the list is removed.
    // The domain for Previews stays. workers.dev is set after the domains.
    // workers.dev goes off, as a domain is a route
    with(".domains([\"shop.example.com\", \"www.shop.example.com\"])");
    let mock = had_domains();
    let (ok, out) = deploy(&site, None, &mock);
    assert!(ok, "{out}");
    assert_domains_phase(
        &mock,
        &steps(&[
            "PUT /workers/domains",
            "PUT /workers/domains",
            "GET /workers/domains/rec-old",
            "DELETE /workers/domains/rec-old",
        ]),
    );
    assert_eq!(
        mock.find(&format!("POST {script}/subdomain"))[0].text(),
        r#"{"enabled":false,"previews_enabled":false}"#
    );
    let origins = r#"[{"hostname":"shop.example.com"},{"hostname":"www.shop.example.com"}]"#;
    assert_eq!(
        mock.find(&format!("POST {script}/domains/changeset"))[0].text(),
        origins
    );
    assert_eq!(
        attached(&mock),
        [attach("shop.example.com"), attach("www.shop.example.com")]
    );
    assert!(out.contains("  workers.dev URL: disabled\n  preview URLs: disabled\n  domains: https://shop.example.com, https://www.shop.example.com\n"), "{out}");
    // What the Worker had and the list does not is removed, and said
    assert!(
        out.contains("  domains removed (not in Worker::domains): old.example.com\n"),
        "{out}"
    );
    assert!(
        out.contains("  domains for Previews left as they are (this Worker's, not in cloudflare.rs): previews.example.com. To remove one, write Worker::preview_domain_detached(\"…\")\n"),
        "{out}"
    );

    // 1a. The domains that are to go are those of before the upload. Here the Worker is new, so old.example.com came while the
    // deploy ran: it stays, and the result says so
    let mock = Mock::start(false);
    let (ok, out) = deploy_with(&site, None, &["--no-build"], &mock);
    assert!(ok && mock.find("DELETE ").is_empty(), "{out}");
    assert!(
        out.contains("  domains left as they are (attached or changed at Cloudflare while the deploy ran): old.example.com. The next deploy removes them."),
        "{out}"
    );

    // The same on a Worker that exists: old.example.com is in both plans and goes, and the domain that is attached during
    // the upload is in the second plan alone and stays. Nothing is sent about it
    let mock = had_domains();
    mock.late_domain
        .store(1, std::sync::atomic::Ordering::SeqCst);
    let (ok, out) = deploy_with(&site, None, &["--no-build"], &mock);
    assert!(ok, "{out}");
    assert_eq!(mock.find(&plan_call).len(), 2, "{:?}", mock.routes());
    assert_eq!(
        mock.find("DELETE ")
            .iter()
            .map(Req::route)
            .collect::<Vec<_>>(),
        ["DELETE /workers/domains/rec-old"]
    );
    assert!(
        out.contains("  domains removed (not in Worker::domains): old.example.com\n")
            && out
                .contains("while the deploy ran): late.example.com. The next deploy removes them."),
        "{out}"
    );

    // 1b. Cron triggers fail while custom domains succeed concurrently: the deploy fails on cron triggers,
    // workers.dev is not changed, custom domains are recorded as applied, and the removed hostname is still surfaced
    // (a retry would no longer see that removal). So is the domain that came during the upload: a retry would remove it
    let mock = had_domains();
    mock.late_domain
        .store(1, std::sync::atomic::Ordering::SeqCst);
    mock.fail_cron(true);
    let (ok, out) = deploy_with(&site, None, &["--no-build"], &mock);
    assert!(!ok, "{out}");
    assert!(
        out.contains("Failed: cron triggers (HTTP 500: mock failure (10000))\n"),
        "{out}"
    );
    assert!(
        out.contains("  steps already applied: Worker upload, custom domains\n"),
        "{out}"
    );
    assert!(
        out.contains("  domains removed (not in Worker::domains): old.example.com\n"),
        "{out}"
    );
    assert!(
        out.contains("  domains left as they are (attached or changed at Cloudflare while the deploy ran): late.example.com. The next deploy removes them. To keep one, name it in cloudflare.rs for what it serves\n  run the same command again to complete all steps\n"),
        "{out}"
    );
    assert!(!out.contains("Deployed:"), "{out}");
    let routes = mock.routes();
    assert!(
        routes.contains(&format!("PUT {script}/schedules")),
        "{routes:?}"
    );
    assert!(
        routes.contains(&"DELETE /workers/domains/rec-old".to_string()),
        "{routes:?}"
    );
    assert!(
        !routes.iter().any(|r| r.ends_with("/subdomain")),
        "workers.dev must not change when cron fails: {routes:?}"
    );

    // 2. Names the Worker has already, unchanged: nothing is looked up, and no domain is written. workers.dev stays on when
    // the site says so
    with(".domains([\"same.example.com\", \"old.example.com\"]).workers_dev(true)");
    let mock = Mock::start(false);
    let (ok, out) = deploy(&site, None, &mock);
    assert!(ok, "{out}");
    assert_domains_phase(&mock, &steps(&[]));
    assert!(
        out.contains("  workers.dev URL: https://with-domains.mock.workers.dev\n")
            && out.contains("  domains: https://same.example.com, https://old.example.com\n"),
        "{out}"
    );
    assert!(!out.contains("domains removed"), "{out}");

    // 2b. A name the Worker has already that serves Previews alone. It is looked up, found to be this Worker's own, and the
    // deploy stops before a domain is changed, with the cause. workers.dev is not touched
    with(".domains([\"shop.example.com\", \"mine.example.com\"])");
    let mock = Mock::start(false);
    let (ok, out) = deploy(&site, None, &mock);
    assert!(!ok, "{out}");
    let said = "Failed: custom domains (workers.dev and the preview URLs were not changed) (mine.example.com is this Worker's own custom domain: it serves Previews alone now, and Worker::domains names it for production. hermet deploy does not change what an attached domain serves. Change that in the Cloudflare dashboard, or name another host in cloudflare.rs. No domain was changed)";
    assert!(out.contains(said), "{out}");
    let untouched = |mock: &Mock| {
        let routes = mock.routes();
        assert!(
            !routes.iter().any(|r| r.starts_with("PUT /workers/domains")
                || r.starts_with("DELETE /workers/domains")
                || r.ends_with("/subdomain")),
            "no domain is changed, and workers.dev is as it was: {routes:?}"
        );
        routes
    };
    assert!(untouched(&mock).contains(&"GET /workers/domains/rec-mine".to_string()));

    // 2c. A domain for Previews: it is added for them alone. Production is not spoken of, so old.example.com stays, and
    // workers.dev is set as for a Worker without a domain
    with(".preview_domain(\"preview.example.com\")");
    let mock = Mock::start(false);
    let (ok, out) = deploy(&site, None, &mock);
    assert!(ok, "{out}");
    assert_eq!(
        attached(&mock),
        [
            r#"{"hostname":"preview.example.com","service":"with-domains","enabled":false,"previews_enabled":true}"#
        ]
    );
    assert!(mock.find("DELETE ").is_empty(), "{:?}", mock.routes());
    assert!(out.contains("  workers.dev URL: https://with-domains.mock.workers.dev\n  preview URLs: enabled\n  domain for Previews: https://<preview>.preview.example.com\n"), "{out}");

    // 2d. ... and taken off by name
    with(".preview_domain_detached(\"previews.example.com\")");
    let mock = had_domains();
    let (ok, out) = deploy(&site, None, &mock);
    assert!(ok, "{out}");
    assert_eq!(
        mock.find("DELETE ")
            .iter()
            .map(Req::route)
            .collect::<Vec<_>>(),
        ["DELETE /workers/domains/rec-previews"]
    );
    assert!(
        out.contains("  domains removed (Worker::preview_domain_detached): previews.example.com\n"),
        "{out}"
    );
    with(".preview_domain_detached(\"gone.example.com\")");
    let mock = Mock::start(false);
    let (ok, out) = deploy(&site, None, &mock);
    assert!(ok && mock.find("DELETE ").is_empty(), "{out}");
    assert!(out.contains("  Worker::preview_domain_detached: nothing to remove at gone.example.com (there is no such domain); the line can go\n"), "{out}");

    // 2e. Another Worker's domain to take off, on a Worker that is new and on one that Cloudflare did not say about: the
    // deploy stops before anything is written
    for unknown in [false, true] {
        let mock = Mock::start(false);
        if unknown {
            mock.exists_with("with-domains", (true, true));
            mock.fail_addresses(1);
        }
        *mock.attached.lock().unwrap() = r#"[{"hostname":"gone.example.com","service":"other-worker","enabled":false,"previews_enabled":true}]"#;
        let (ok, out) = deploy_with(&site, None, &["--no-build"], &mock);
        assert!(!ok && out.contains("Failed: custom domains (gone.example.com is a custom domain of the Worker other-worker. No domain was changed.") && out.contains("Nothing was written to Cloudflare"), "{out}");
        assert!(
            mock.log
                .lock()
                .unwrap()
                .iter()
                .all(|r| r.method == "GET" || r.path.contains("/domains/changeset")),
            "{:?}",
            mock.routes()
        );
    }

    // 3. Another Worker's domain and a name with a DNS record: the deploy stops, the list is not sent, and workers.dev is
    // not touched (this mode would turn it off: the site keeps the address it had)
    with(".domains([\"shop.example.com\", \"taken.example.com\", \"dns.example.com\"])");
    let mock = Mock::start(false);
    let (ok, out) = deploy(&site, None, &mock);
    assert!(!ok, "{out}");
    assert!(
        out.contains("Failed: custom domains (workers.dev and the preview URLs were not changed) (taken.example.com is a custom domain of the Worker other-worker; dns.example.com has a DNS record of its own. No domain was changed."),
        "{out}"
    );
    assert!(
        out.contains("  steps already applied: Worker upload, cron triggers\n"),
        "{out}"
    );
    assert!(!out.contains("Deployed:"), "{out}");
    assert!(untouched(&mock).contains(&"GET /workers/domains/rec-taken".to_string()));

    // On a Worker that exists the same name stops the deploy before anything is written
    let mock = Mock::start(false);
    mock.set_secrets("with-domains", &[]);
    let (ok, out) = deploy(&site, None, &mock);
    assert!(!ok && out.contains("Failed: custom domains (taken.example.com is a custom domain of the Worker other-worker") && out.contains("Nothing was written to Cloudflare"), "{out}");
    assert!(
        mock.log
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.method == "GET" || r.path.contains("/domains/changeset")),
        "{:?}",
        mock.routes()
    );

    // 3b. Cloudflare refuses a name another Worker took after the plan was read: the deploy stops with Cloudflare's words,
    // the domain it was about, and what was added before. Nothing is removed
    with(".domains([\"shop.example.com\", \"refused.example.com\"])");
    let mock = Mock::start(false);
    let (ok, out) = deploy(&site, None, &mock);
    assert!(!ok, "{out}");
    assert!(out.contains("Failed: custom domains (workers.dev and the preview URLs were not changed) (refused.example.com: HTTP 409: Hostname 'refused.example.com' already in use by other custom domain. Either delete it, try a different hostname, or use the option 'override_existing_origin' to override. (100116). Attached before that: shop.example.com)\n"), "{out}");
    let routes = mock.routes();
    assert!(
        !routes
            .iter()
            .any(|r| r.starts_with("DELETE /workers/domains") || r.ends_with("/subdomain")),
        "{routes:?}"
    );

    // 3c. Answers that are not what the plan is known to look like are not read as "nothing to change": a plan without
    // its lists stops, an updated entry that does not say whether it changed is looked up (here it is another Worker's),
    // and so does a domain that is not said to serve anything
    for (domain, said) in [
        (
            "odd.example.com",
            "Cloudflare's answer about the domains was not in the expected form",
        ),
        (
            "unmarked.example.com",
            "unmarked.example.com is a custom domain of the Worker other-worker",
        ),
        (
            "unsaid.example.com",
            "unsaid.example.com is this Worker's own custom domain: Cloudflare did not say what it serves now",
        ),
    ] {
        with(&format!(".domains([\"{domain}\"])"));
        let mock = Mock::start(false);
        let (ok, out) = deploy(&site, None, &mock);
        assert!(!ok && out.contains(said), "{domain}: {out}");
        untouched(&mock);
    }

    // 4. A name that is not a host name stops at the checks: nothing is built and no API is called
    with(".domains([\"https://shop.example.com/\"])");
    let mock = Mock::start(false);
    let (ok, out) = deploy(&site, None, &mock);
    assert!(
        !ok && out.contains("the domain \"https://shop.example.com/\" is not a host name"),
        "{out}"
    );
    assert!(mock.routes().is_empty(), "{:?}", mock.routes());
    let _ = fs::remove_dir_all(&base);
}

/// The workers.dev address and the preview URLs (#755): a setting that cloudflare.rs leaves out never opens an address of a
/// Worker that exists, and the result says what was kept and what to write.
#[test]
fn addresses_are_kept_against_a_mock_api() {
    if std::env::var("HERMET_DEPLOY_MOCK_TEST").as_deref() != Ok("1") {
        eprintln!(
            "runs only with HERMET_DEPLOY_MOCK_TEST=1 (needs worker-build and the wasm32 target)"
        );
        return;
    }
    let base = std::env::temp_dir().join(format!(
        "hermet-deploy-mock-addresses-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let made = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["new", "addresses", "--hermet-path"])
        .arg(repo())
        .current_dir(&base)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let site = base.join("addresses");
    plain(&site);
    let template = fs::read_to_string(site.join("cloudflare.rs")).unwrap();
    assert_eq!(template.matches("Worker::new(\"addresses\")").count(), 1);
    let script = "/workers/scripts/addresses";
    let post = format!("POST {script}/subdomain");
    // Deploys the site with these calls on its Worker. Built once for the calls: the next deploy with the same ones sends
    // what is there
    let built = std::cell::RefCell::new(None::<String>);
    let run = |calls: &str, mock: &Mock| {
        if built.borrow().as_deref() == Some(calls) {
            return deploy_with(&site, None, &["--no-build"], mock);
        }
        fs::write(
            site.join("cloudflare.rs"),
            template.replace(
                "Worker::new(\"addresses\")",
                &format!("Worker::new(\"addresses\"){calls}"),
            ),
        )
        .unwrap();
        *built.borrow_mut() = Some(calls.to_string());
        deploy(&site, None, mock)
    };
    let exists = |addresses: (bool, bool)| {
        let mock = Mock::start(false);
        mock.exists_with("addresses", addresses);
        mock
    };
    let has = |mock: &Mock| *mock.addresses.lock().unwrap();
    const NOWHERE: &str =
        "warning: this deploy knows of no address where visitors reach the Worker";
    const KEPT: &str = "disabled (as before; cloudflare.rs does not set it)\n";

    const ATTACHED: &str = r#"[{"hostname":"shop.example.com","service":"addresses","enabled":true},{"hostname":"previews.example.com","service":"addresses","enabled":false,"previews_enabled":true}]"#;
    const OPEN: &str = "warning: the Worker has a custom domain that cloudflare.rs does not name (shop.example.com), and it also answers at ";

    // 1. Nothing written: a Worker that exists keeps what it has, whatever that is
    for now in [(false, false), (false, true), (true, false), (true, true)] {
        let mock = exists(now);
        let (ok, out) = run("", &mock);
        assert!(ok, "{now:?}: {out}");
        assert_eq!(has(&mock), now, "{out}");
        assert_eq!(
            (
                out.contains(&format!("  workers.dev URL: {KEPT}")),
                out.contains(&format!("  preview URLs: {KEPT}")),
                out.contains(NOWHERE),
            ),
            (!now.0, !now.1, !now.0),
            "{now:?}: {out}"
        );
        // With a domain from the dashboard, it is named with the addresses it does not cover
        *mock.attached.lock().unwrap() = ATTACHED;
        let (ok, out) = run("", &mock);
        assert!(ok && !out.contains(NOWHERE), "{now:?}: {out}");
        let said = match now {
            (false, false) => "",
            (false, true) => "its preview URLs. ",
            (true, false) => "its workers.dev address. ",
            (true, true) => "its workers.dev address and its preview URLs. What you set for the domain at Cloudflare (WAF rules, rate limits, Access) does not apply there. Write .workers_dev(false) and .preview_urls(false) on the Worker to turn that off",
        };
        if said.is_empty() {
            assert!(!out.contains("warning: "), "{out}");
        } else {
            assert!(out.contains(&format!("{OPEN}{said}")), "{out}");
        }
        assert!(out.contains("  domains for Previews left as they are (this Worker's, not in cloudflare.rs): previews.example.com. "), "{out}");
        assert_eq!(has(&mock), now);
    }
    let mock = exists((true, true));
    *mock.attached.lock().unwrap() = "refused";
    let (ok, out) = run("", &mock);
    assert!(
        ok && out.contains("warning: the Worker's custom domains could not be read"),
        "{out}"
    );

    // 2. What the Worker has cannot be read: it is not guessed, and nothing is written
    for what in [1, 2] {
        let mock = exists((false, false));
        mock.fail_addresses(what);
        let (ok, out) = run("", &mock);
        assert!(!ok && out.contains("so what to keep is not known). Nothing was written to Cloudflare\n  run the same command again, or write .workers_dev(true or false) and .preview_urls(true or false) on the Worker in cloudflare.rs\n"), "{out}");
        assert!(
            mock.log.lock().unwrap().iter().all(|r| r.method == "GET"),
            "{:?}",
            mock.routes()
        );
    }

    // 3. A new Worker: both on, set right after the upload
    let mock = Mock::start(false);
    let (ok, out) = run("", &mock);
    assert!(ok && !out.contains("warning: "), "{out}");
    assert_eq!(has(&mock), (true, true));
    let routes = mock.routes();
    let upload = routes
        .iter()
        .position(|r| *r == format!("PUT {script}"))
        .unwrap();
    assert_eq!(routes[upload + 1], post, "{routes:?}");
    assert_eq!(mock.find(&post).len(), 1, "{routes:?}");
    assert!(mock.find("GET /workers/domains?").is_empty());
    // A first deploy that fails at a step after that, and the same command again: the site has its addresses
    let mock = Mock::start(false);
    mock.fail_cron(true);
    let (ok, out) = run("", &mock);
    assert!(
        !ok && out.contains("  steps already applied: Worker upload, workers.dev settings\n"),
        "{out}"
    );
    mock.fail_cron(false);
    let (ok, out) = run("", &mock);
    assert!(ok && !out.contains("warning: "), "{out}");
    assert_eq!(has(&mock), (true, true));
    // ... and one that fails at the setting itself: it says what the next deploy will not do, and that one says it too
    let mock = Mock::start(false);
    mock.fail_addresses(3);
    let (ok, out) = run("", &mock);
    assert!(!ok && out.contains("Failed: workers.dev settings (") && out.contains("If the next one says \"disabled\", write .workers_dev(true) and .preview_urls(true) on the Worker in cloudflare.rs\n"), "{out}");
    mock.fail_addresses(0);
    let (ok, out) = run("", &mock);
    assert!(ok && out.contains(NOWHERE), "{out}");
    assert_eq!(has(&mock), (false, false));

    // 4. `.workers_dev(false)` alone turns both off, also where what the Worker has cannot be read
    let off = ".workers_dev(false)";
    let mock = exists((true, true));
    *mock.attached.lock().unwrap() = ATTACHED;
    let (ok, out) = run(off, &mock);
    assert!(ok && !out.contains("warning: "), "{out}");
    assert_eq!(has(&mock), (false, false));
    mock.fail_addresses(1);
    let (ok, out) = run(off, &mock);
    assert!(ok, "{out}");

    // 5. With a domain, `.workers_dev(true)` opens that address alone: the preview URLs are off on a new Worker, where
    // the two are set after the domain, and stay as they are on one that exists
    let domain = ".domains([\"shop.example.com\"]).workers_dev(true)";
    let mock = Mock::start(false);
    let (ok, out) = run(domain, &mock);
    assert!(ok && out.contains("  preview URLs: disabled\n"), "{out}");
    assert_eq!(has(&mock), (true, false));
    assert_eq!(
        mock.routes().iter().rfind(|r| !r.starts_with("GET ")),
        Some(&post)
    );
    for previews in [false, true] {
        let mock = exists((false, previews));
        let (ok, out) = run(domain, &mock);
        assert!(ok, "{out}");
        assert_eq!(has(&mock), (true, previews));
    }

    // 6. The owner changes the two in the dashboard while the deploy runs: what cloudflare.rs leaves out is as the owner
    // left it, and nothing is sent when nothing is to change
    let changed = |calls: &str, before, during, fail| {
        let mock = exists(before);
        *mock.during_deploy.lock().unwrap() = Some((during, fail));
        let (ok, out) = run(calls, &mock);
        (ok, out, has(&mock), mock.find(&post).len())
    };
    let open = (true, true);
    let (ok, out, after, posts) = changed("", open, (false, false), 0);
    assert!(
        ok && out.contains(&format!("  workers.dev URL: {KEPT}  preview URLs: {KEPT}")),
        "{out}"
    );
    assert_eq!((after, posts), ((false, false), 0));
    // ... also when they cannot be read again: there is nothing to set
    let (ok, out, after, posts) = changed("", open, (false, false), 1);
    assert!(
        ok && out.contains("are shown as they were when the deploy began ("),
        "{out}"
    );
    assert_eq!((after, posts), ((false, false), 0));
    // One is written, the other is kept
    let on = ".workers_dev(true)";
    let (ok, out, after, posts) = changed(on, (false, true), (false, false), 0);
    assert!(ok, "{out}");
    assert_eq!((after, posts), ((true, false), 1));
    let (ok, out, after, posts) = changed(on, open, (true, false), 0);
    assert!(ok, "{out}");
    assert_eq!((after, posts), ((true, false), 0));
    // ... and is not guessed when it cannot be read again
    let (ok, out, after, posts) = changed(on, (false, true), (false, false), 1);
    assert!(
        !ok && out.contains("What to keep is not known, so neither was changed)\n  steps already applied: Worker upload, cron triggers"),
        "{out}"
    );
    assert_eq!((after, posts), ((false, false), 0));
    let closed = ".preview_urls(false)";
    let (ok, out, after, posts) = changed(closed, open, (false, true), 0);
    assert!(ok, "{out}");
    assert_eq!((after, posts), ((false, false), 1));

    // 7. The last route is taken off: workers.dev was off with it and stays off, and the result says that no address is left
    let detached = ".triggers([triggers::fetch_detached(\"example.com/api/*\")])";
    let mock = exists((false, false));
    *mock.zone_routes.lock().unwrap() =
        Some(r#"[{"id":"r1","pattern":"example.com/api/*","script":"addresses"}]"#);
    let (ok, out) = run(detached, &mock);
    assert!(
        ok && out.contains("  routes removed (triggers::fetch_detached): example.com/api/*\n")
            && out.contains(NOWHERE)
            && out.contains("Write .workers_dev(true) on the Worker to turn it on"),
        "{out}"
    );
    assert_eq!(mock.find("DELETE /zones/z1/workers/routes/r1").len(), 1);
    assert_eq!(has(&mock), (false, false));
    // ... but not while the Worker has another route there, which is named
    let mock = exists((false, false));
    *mock.zone_routes.lock().unwrap() = Some(
        r#"[{"id":"r1","pattern":"example.com/api/*","script":"addresses"},{"id":"r2","pattern":"example.com/hook","script":"addresses"}]"#,
    );
    let (ok, out) = run(detached, &mock);
    assert!(
        ok && out.contains("  routes left as they are") && !out.contains(NOWHERE),
        "{out}"
    );
    let _ = fs::remove_dir_all(&base);
}

/// The settings of the Worker that cloudflare.rs does not set: they are read, and sent back with the upload. An upload
/// removes what it leaves out.
#[test]
fn settings_are_kept_against_a_mock_api() {
    if std::env::var("HERMET_DEPLOY_MOCK_TEST").as_deref() != Ok("1") {
        eprintln!(
            "runs only with HERMET_DEPLOY_MOCK_TEST=1 (needs worker-build and the wasm32 target)"
        );
        return;
    }
    let base = std::env::temp_dir().join(format!(
        "hermet-deploy-mock-settings-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let made = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["new", "settings", "--hermet-path"])
        .arg(repo())
        .current_dir(&base)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let site = base.join("settings");
    plain(&site);
    // A public file, so that there is a step between the two reads; and a queue to leave, the step after the second
    fs::create_dir_all(site.join("static")).unwrap();
    fs::write(site.join("static/logo.png"), "logo").unwrap();
    let template = fs::read_to_string(site.join("cloudflare.rs")).unwrap();
    assert_eq!(template.matches("Worker::new(\"settings\")").count(), 1);
    let build = |calls: &str| {
        fs::write(
            site.join("cloudflare.rs"),
            template.replace(
                "Worker::new(\"settings\")",
                &format!(
                    "Worker::new(\"settings\").triggers([triggers::queue_detached(\"jobs\")]){calls}"
                ),
            ),
        )
        .unwrap();
        let (ok, out) = deploy(&site, None, &start());
        assert!(ok, "{out}");
    };
    fn start() -> Mock {
        Mock::start_queues(
            r#"[{"queue_id":"q1","queue_name":"jobs","consumers_total_count":1,"consumers":[{"consumer_id":"c1","type":"worker","script":"settings"}]}]"#,
        )
    }
    let run = |mock: &Mock| deploy_with(&site, None, &["--no-build"], mock);
    let script = "/workers/scripts/settings";
    let upload = format!("PUT {script}");
    let detach = "DELETE /queues/q1/consumers/c1";
    let reads = |mock: &Mock| {
        SETTING_READS.map(|read| {
            let of = mock.find(&format!("GET {script}{read}"));
            of.len()
        })
    };
    const OBSERVABILITY: &str = r#"{"enabled":true,"head_sampling_rate":1,"logs":{"enabled":true,"head_sampling_rate":1,"invocation_logs":true},"issues":{"enabled":true}}"#;
    let all = || {
        Settings::new(
            r#"{"placement":{"mode":"targeted","target":[{"region":"aws:us-east-1","type":"region"}]}}"#,
            r#"{"limits":{"cpu_ms":50,"subrequests":40}}"#,
            &format!(
                r#"{{"logpush":true,"tags":["trial"],"tail_consumers":[{{"service":"log-reader"}}],"observability":{OBSERVABILITY}}}"#
            ),
        )
    };
    const PRESERVED: &str = "CPU limit: 50 ms (preserved)\nsubrequest limit: 40 (preserved)\nPlacement: region aws:us-east-1 (preserved)\nWorkers Logs: enabled (preserved)\nWorkers Issues: enabled (preserved)\nLogpush: enabled (preserved)\nTail Workers: log-reader (preserved)\n";
    build("");

    // 1. All five are kept, with five reads, and by the next deploy too
    let mock = start();
    mock.has_settings("settings", all());
    for deploys in 1..=2 {
        let (ok, out) = run(&mock);
        assert!(ok && out.contains(PRESERVED), "{out}");
        assert_eq!(reads(&mock), [2, 1, 2].map(|n| n * deploys));
        let now = mock.settings.lock().unwrap().clone();
        let want = all();
        assert_eq!(now.versions[0].1, want.versions[0].1);
        assert_eq!(now.versions[0].2, want.versions[0].2);
        assert!(now.worker.contains(OBSERVABILITY), "{}", now.worker);
    }

    // 2. Nothing set, a new Worker, and a Worker without a version: nothing is sent or said
    let none = start();
    let unset = start();
    unset.has_settings("settings", Settings::unset());
    let no_version = start();
    no_version.has_settings(
        "settings",
        Settings {
            versions: Vec::new(),
            ..Settings::unset()
        },
    );
    for mock in [none, unset, no_version] {
        let (ok, out) = run(&mock);
        assert!(ok && !out.contains("(preserved)"), "{out}");
        let sent = metadata(&mock.find(&upload)[0]);
        for name in ["limits", "placement", "observability", "logpush", "tail"] {
            assert!(!sent.contains(name), "{sent}");
        }
    }

    // 3. What the owner changes while the public files are sent is what is kept
    let mock = start();
    mock.has_settings("settings", all());
    let mut changed = all();
    changed.versions[0].0 = "aaaa-2".to_string();
    changed.versions[0].2 = r#"{"limits":{"cpu_ms":80}}"#.to_string();
    *mock.settings_during_deploy.lock().unwrap() = Some(changed);
    let (ok, out) = run(&mock);
    assert!(
        ok && out.contains("CPU limit: 80 ms (preserved)\nPlacement"),
        "{out}"
    );
    assert_eq!(reads(&mock), [2, 2, 2]);

    // 4. What cannot be kept stops the deploy before anything is written: another form of Placement, and versions that differ
    let mut other = all();
    other.versions[0].1 = r#"{"placement":{"mode":"nearby"}}"#.to_string();
    let mut gradual = all();
    gradual.versions.push((
        "aaaa-2".into(),
        gradual.versions[0].1.clone(),
        r#"{"limits":{"cpu_ms":200,"subrequests":40}}"#.into(),
    ));
    for (settings, said) in [
        (
            other,
            [
                r#"Placement is set in a form that this version of Hermet does not know how to keep: {"mode":"nearby"}"#,
                "turn Placement off",
            ],
        ),
        (
            gradual.clone(),
            [
                "CPU limit: 50 ms in aaaa-1, 200 ms in aaaa-2",
                "finish the gradual deployment first",
            ],
        ),
    ] {
        let mock = start();
        mock.has_settings("settings", settings);
        let (ok, out) = run(&mock);
        assert!(
            !ok && out.contains("Nothing was written to Cloudflare"),
            "{out}"
        );
        assert!(said.iter().all(|text| out.contains(text)), "{out}");
        assert!(!out.contains("run the same command again"), "{out}");
        let log = mock.log.lock().unwrap();
        assert!(log.iter().all(|r| r.method == "GET"));
    }
    // ... and versions with the same settings do not
    let mut alike = gradual.clone();
    alike.versions[1].2 = alike.versions[0].2.clone();
    let mock = start();
    mock.has_settings("settings", alike);
    let (ok, out) = run(&mock);
    assert!(ok && out.contains(PRESERVED), "{out}");
    // A gradual deployment that starts during the deploy: the Worker that is live keeps its queue
    let mock = start();
    mock.has_settings("settings", all());
    *mock.settings_during_deploy.lock().unwrap() = Some(gradual.clone());
    let (ok, out) = run(&mock);
    assert!(
        !ok && out.contains("before the upload (no new Worker was published)")
            && out.contains("steps already applied: public file upload\n")
            && out.contains("finish the gradual deployment first"),
        "{out}"
    );
    assert!(mock.find(detach).is_empty() && mock.find(&upload).is_empty());

    // A Worker without a version can have settings too. When only one of the two answers still has the Worker in the
    // second read, what to keep is not known
    for path in ["/script-settings", "/deployments"] {
        let mock = start();
        mock.has_settings(
            "settings",
            Settings {
                versions: Vec::new(),
                ..all()
            },
        );
        *mock.failing_reads.lock().unwrap() = vec![(path, 2, 404, "")];
        let (ok, out) = run(&mock);
        assert!(
            !ok && out.contains("do not agree on whether the Worker exists")
                && out.contains("steps already applied: public file upload\n"),
            "{out}"
        );
        assert!(mock.find(detach).is_empty() && mock.find(&upload).is_empty());
    }

    // 5. Passing failures of each read, before and after the public files: tried again, and the deploy goes on
    let mock = start();
    mock.has_settings("settings", all());
    *mock.failing_reads.lock().unwrap() = vec![
        ("/deployments", 1, 0, ""),
        ("/deployments", 2, 502, ""),
        ("/versions/", 1, 503, ""),
        ("/script-settings", 1, 429, "Retry-After: 2\r\n"),
        ("/script-settings", 3, 504, ""),
    ];
    let (ok, out) = run(&mock);
    assert!(ok && out.contains(PRESERVED), "{out}");
    assert_eq!(reads(&mock), [4, 2, 4]);
    // The limit, in the first read and in the second
    for (path, first, done) in [
        ("/versions/", 1, None),
        ("/script-settings", 2, Some("public file upload")),
    ] {
        let mock = start();
        mock.has_settings("settings", all());
        *mock.failing_reads.lock().unwrap() =
            (first..first + 3).map(|n| (path, n, 503, "")).collect();
        let (ok, out) = run(&mock);
        assert!(
            !ok && out.contains("HTTP 503: mock failure (10013); tried 3 times")
                && out.contains("run the same command again"),
            "{out}"
        );
        match done {
            None => assert!(out.contains("Nothing was written to Cloudflare"), "{out}"),
            Some(done) => assert!(
                out.contains(&format!("steps already applied: {done}\n")),
                "{out}"
            ),
        }
        assert!(mock.find(detach).is_empty() && mock.find(&upload).is_empty());
    }
    // Any other failure is not tried again
    for status in [401, 403, 500] {
        let mock = start();
        mock.has_settings("settings", all());
        *mock.failing_reads.lock().unwrap() = vec![("/script-settings", 1, status, "")];
        let (ok, out) = run(&mock);
        assert!(
            !ok && out.contains(&format!("HTTP {status}: mock failure"))
                && out.contains("Nothing was written to Cloudflare"),
            "{out}"
        );
        assert_eq!(reads(&mock)[2], 1);
    }
    // The upload itself is not either
    let mock = start();
    mock.has_settings("settings", all());
    mock.upload_status(503);
    let (ok, out) = run(&mock);
    assert!(!ok && out.contains("Failed: Worker upload"), "{out}");
    assert_eq!(mock.find(&upload).len(), 1);

    // 6. Observability in cloudflare.rs takes the place of the Worker's, and what that changes is said
    build(".observability(Json::obj([(\"enabled\", true.into()), (\"logs\", Json::obj([(\"enabled\", true.into()), (\"head_sampling_rate\", 1.into()), (\"invocation_logs\", true.into())]))]))");
    let mock = start();
    mock.has_settings("settings", all());
    let (ok, out) = run(&mock);
    assert!(
        ok && out.contains("Tail Workers: log-reader (preserved)\nWorkers Issues: enabled → disabled (not in .observability in cloudflare.rs)\n")
            && !out.contains("Workers Logs: "),
        "{out}"
    );
    assert_eq!(reads(&mock), [2, 1, 3]);
    assert_eq!(
        metadata(&mock.find(&upload)[0])
            .matches("\"observability\"")
            .count(),
        1
    );
    // The check after the upload fails: the Worker was updated, and the deploy goes on
    let mock = start();
    mock.has_settings("settings", all());
    *mock.failing_reads.lock().unwrap() =
        (3..=5).map(|n| ("/script-settings", n, 503, "")).collect();
    let (ok, out) = run(&mock);
    assert!(
        ok && out.contains("warning: the Worker was updated, with the Observability in cloudflare.rs. Only the check of what that changed could not be made (HTTP 503: mock failure (10013); tried 3 times)"),
        "{out}"
    );
    assert_eq!(mock.find(&format!("PUT {script}/schedules")).len(), 1);

    // 7. The CPU limit in cloudflare.rs: on a new Worker, in place of the Worker's with the other limits kept, and where
    // the versions differ in it. Cloudflare's default takes the limit away
    for (calls, new, limits, to) in [
        (
            ".cpu_ms(100)",
            Some(r#"{"cpu_ms":100}"#),
            r#"{"cpu_ms":100,"subrequests":40}"#,
            "100 ms (.cpu_ms in cloudflare.rs)",
        ),
        (
            ".cpu_ms_default()",
            None,
            r#"{"subrequests":40}"#,
            "Cloudflare's default (.cpu_ms_default in cloudflare.rs)",
        ),
    ] {
        build(calls);
        let mock = start();
        let (ok, out) = run(&mock);
        assert!(ok && !out.contains("CPU limit"), "{out}");
        let sent = metadata(&mock.find(&upload)[0]);
        match new {
            Some(new) => assert!(sent.contains(&format!("\"limits\":{new}")), "{sent}"),
            None => assert!(!sent.contains("limits"), "{sent}"),
        }
        for (settings, from) in [
            (all(), "50 ms"),
            (gradual.clone(), "50 ms in aaaa-1, 200 ms in aaaa-2"),
        ] {
            let mock = start();
            mock.has_settings("settings", settings);
            let (ok, out) = run(&mock);
            let said = format!("CPU limit: {from} → {to}\nsubrequest limit: 40 (preserved)\n");
            assert!(ok && out.contains(&said), "{out}");
            let sent = metadata(&mock.find(&upload)[0]);
            assert!(sent.contains(&format!("\"limits\":{limits}")), "{sent}");
            // The next deploy has nothing to say of it
            let (ok, out) = run(&mock);
            assert!(ok && !out.contains("CPU limit"), "{out}");
        }
    }
    let _ = fs::remove_dir_all(&base);
}

/// A site that receives email (examples/inbox): the deploy says where the addresses are set, and asks Cloudflare nothing
/// about them.
#[test]
fn a_worker_that_receives_email_against_a_mock_api() {
    if std::env::var("HERMET_DEPLOY_MOCK_TEST").as_deref() != Ok("1") {
        eprintln!(
            "runs only with HERMET_DEPLOY_MOCK_TEST=1 (needs worker-build and the wasm32 target)"
        );
        return;
    }
    let site = site("inbox", "inbox", "");
    let mock = Mock::start_queues(
        r#"[{"queue_id":"q-arrived","queue_name":"hermet-inbox-arrived","consumers":[]}]"#,
    );
    let (ok, out) = deploy(&site, None, &mock);
    assert!(ok, "{out}");
    assert!(out.contains("  incoming email: this Worker has a handler. The addresses that go to it are set in the Cloudflare dashboard"), "{out}");
    assert!(
        !mock
            .routes()
            .iter()
            .any(|route| route.contains("email") || route.contains("zones")),
        "{:?}",
        mock.routes()
    );
}

/// Queues (examples/queue, mode local: a binding that sends to hermet-queue-jobs, a consumer of that queue with
/// max_retries 2 and the dead letter queue hermet-queue-dead, and a consumer of the dead letter queue).
#[test]
fn queue_consumers_against_a_mock_api() {
    if std::env::var("HERMET_DEPLOY_MOCK_TEST").as_deref() != Ok("1") {
        eprintln!(
            "runs only with HERMET_DEPLOY_MOCK_TEST=1 (needs worker-build and the wasm32 target)"
        );
        return;
    }
    let site = site("queue", "queue", "");
    let local = Some("local");
    let name = "hermet-queue-local";
    let script = format!("/workers/scripts/{name}");
    let read = "GET /queues?page=1&per_page=100".to_string();
    // The sample has public files, so each deploy also uploads them. The steps below are the requests without those;
    // where a queue step stands among the uploads is checked on its own in case 2
    let steps = |mock: &Mock| {
        mock.routes()
            .into_iter()
            .filter(|r| !r.contains("/assets"))
            .collect::<Vec<_>>()
    };
    let assert_same_set = |actual: &[String], expected: &[String], all: &[String]| {
        let mut a = actual.to_vec();
        let mut e = expected.to_vec();
        a.sort();
        e.sort();
        assert_eq!(a, e, "{all:?}");
    };

    // The Worker exists in these cases: a new one gets its workers.dev address right after the upload
    // 1. Both queues are there and have no consumer. They are read first; the Worker is sent with the binding that
    // sends; after the Worker upload, cron triggers and queue consumers run before workers.dev
    let mock = Mock::start_queues(
        r#"[{"queue_id":"q-jobs","queue_name":"hermet-queue-jobs","consumers":[]},{"queue_id":"q-dead","queue_name":"hermet-queue-dead","consumers":[]},{"queue_id":"q-other","queue_name":"someone-elses","consumers":[{"consumer_id":"c-other","script":"other-worker","type":"worker"}]}]"#,
    );
    mock.exists_with(name, (true, true));
    let (ok, out) = deploy(&site, local, &mock);
    assert!(ok, "{out}");
    let routes = steps(&mock);
    let all_routes = mock.routes();
    let preflight = [read];
    assert_same_set(&all_routes[..1], &preflight, &all_routes);
    assert_same_set(&routes[..1], &preflight, &routes);
    assert_eq!(routes[1], format!("PUT {script}"), "{routes:?}");
    assert_same_set(
        &routes[2..5],
        &[
            format!("PUT {script}/schedules"),
            "POST /queues/q-jobs/consumers".to_string(),
            "POST /queues/q-dead/consumers".to_string(),
        ],
        &routes,
    );
    assert!(
        mock.find(&format!("POST {script}/subdomain")).is_empty(),
        "nothing to change: {routes:?}"
    );
    assert!(
        metadata(&mock.find(&format!("PUT {script}"))[0])
            .contains(r#"{"name":"JOBS","type":"queue","queue_name":"hermet-queue-jobs"}"#),
        "{}",
        metadata(&mock.find(&format!("PUT {script}"))[0])
    );
    assert_eq!(
        mock.find("POST /queues/q-jobs/consumers")[0].text(),
        r#"{"type":"worker","script_name":"hermet-queue-local","settings":{"max_retries":2},"dead_letter_queue":"hermet-queue-dead"}"#
    );
    assert_eq!(
        mock.find("POST /queues/q-dead/consumers")[0].text(),
        r#"{"type":"worker","script_name":"hermet-queue-local","settings":{}}"#
    );
    assert!(out.contains("  queue consumers: RUN receives from hermet-queue-jobs, GIVEN_UP receives from hermet-queue-dead\n"), "{out}");
    assert!(
        !out.contains("queue consumers removed"),
        "another Worker's consumer is left alone: {out}"
    );
    assert!(
        !out.contains("incoming email"),
        "a Worker without a handler of it: {out}"
    );
    assert!(
        !routes.iter().any(|r| r.starts_with("DELETE ")),
        "{routes:?}"
    );

    // 2. The Worker is the consumer of both already (as the list of queues names it, `script`; and as the consumers API
    // does, `script_name`), and also of a queue the mode does not name, attached by someone else (the dashboard,
    // another tool) or by an earlier deploy. Who attached it cannot be told from the Worker's name, so it is not
    // removed (review of #237); and the new Worker would go on receiving from a queue it may have no consumer for, so
    // the deploy stops before anything is sent and asks which of the two lines is meant
    const ATTACHED: &str = r#"[{"queue_id":"q-jobs","queue_name":"hermet-queue-jobs","consumers":[{"consumer_id":"c-jobs","script":"hermet-queue-local","type":"worker"}]},{"queue_id":"q-dead","queue_name":"hermet-queue-dead","consumers":[{"consumer_id":"c-dead","script_name":"hermet-queue-local","type":"worker"}]},{"queue_id":"q-old","queue_name":"hermet-queue-old","consumers":[{"consumer_id":"c-old","script":"hermet-queue-local","type":"worker"}]},{"queue_id":"q-other","queue_name":"someone-elses","consumers":[{"consumer_id":"c-other","script":"other-worker","type":"worker"}]}]"#;
    const UPDATED: &str = r#"[{"queue_id":"q-jobs","queue_name":"hermet-queue-jobs","consumers":[{"consumer_id":"c-jobs","script":"hermet-queue-local","type":"worker"}]},{"queue_id":"q-dead","queue_name":"hermet-queue-dead","consumers":[{"consumer_id":"c-dead","script_name":"hermet-queue-local","type":"worker"}]},{"queue_id":"q-old","queue_name":"hermet-queue-old","consumers":[]},{"queue_id":"q-other","queue_name":"someone-elses","consumers":[{"consumer_id":"c-other","script":"other-worker","type":"worker"}]}]"#;
    let mock = Mock::start_queues(ATTACHED);
    mock.exists_with(name, (true, true));
    let (ok, out) = deploy_with(&site, local, &["--no-build"], &mock);
    assert!(!ok, "{out}");
    assert!(
        out.contains("Failed: queues (the Worker hermet-queue-local is the consumer of a queue, which this mode does not name: hermet-queue-old. Say which is meant in cloudflare.rs: triggers::queue(…).name(\"hermet-queue-old\") to go on receiving from it, or triggers::queue_detached(\"hermet-queue-old\") to have this deploy remove the Worker from it."),
        "{out}"
    );
    assert!(
        out.contains("Nothing was written to Cloudflare") && !out.contains("someone-elses"),
        "{out}"
    );
    let preflight_routes = mock.routes();
    assert_same_set(&preflight_routes, &preflight, &preflight_routes);

    // 2a. With every queue it receives from named, the two consumers are updated in place
    let mock = Mock::start_queues(UPDATED);
    mock.exists_with(name, (true, true));
    let (ok, out) = deploy_with(&site, local, &["--no-build"], &mock);
    assert!(ok, "{out}");
    let routes = steps(&mock);
    assert_same_set(&routes[..1], &preflight, &routes);
    assert_eq!(routes[1], format!("PUT {script}"), "{routes:?}");
    assert_same_set(
        &routes[2..5],
        &[
            format!("PUT {script}/schedules"),
            "PUT /queues/q-jobs/consumers/c-jobs".to_string(),
            "PUT /queues/q-dead/consumers/c-dead".to_string(),
        ],
        &routes,
    );
    assert!(
        mock.find(&format!("POST {script}/subdomain")).is_empty(),
        "nothing to change: {routes:?}"
    );
    assert_eq!(
        mock.find("PUT /queues/q-jobs/consumers/c-jobs")[0].text(),
        r#"{"type":"worker","script_name":"hermet-queue-local","settings":{"max_retries":2},"dead_letter_queue":"hermet-queue-dead"}"#
    );
    assert!(
        !mock.routes().iter().any(|r| r.starts_with("DELETE ")),
        "{:?}",
        mock.routes()
    );
    assert!(
        !out.contains("queue consumers removed") && !out.contains("someone-elses"),
        "{out}"
    );

    // 2b. The mode declares that queue as detached: the Worker is removed from it, and from no other, after the
    // public files and before the Worker is sent. (The configuration changed, so this deploy builds.)
    let config = fs::read_to_string(site.join("cloudflare.rs")).unwrap();
    // One call, with no line break in it: how the sample is laid out does not matter
    let declared = "triggers::queue(GIVEN_UP)";
    assert_eq!(config.matches(declared).count(), 1);
    let detaching = |queues: &str| {
        config.replace(
            declared,
            &format!(
                "{}{declared}",
                queues
                    .split(' ')
                    .map(|q| format!("triggers::queue_detached({q:?}), "))
                    .collect::<String>()
            ),
        )
    };
    fs::write(site.join("cloudflare.rs"), detaching("hermet-queue-old")).unwrap();
    let mock = Mock::start_queues(ATTACHED);
    mock.exists_with(name, (true, true));
    let (ok, out) = deploy(&site, local, &mock);
    assert!(ok, "{out}");
    let all = mock.routes();
    let at = |what: &str| {
        all.iter()
            .position(|r| r == what)
            .unwrap_or_else(|| panic!("{what} is not in {all:?}"))
    };
    let uploads = all
        .iter()
        .rposition(|r| r.contains("/assets"))
        .expect("the sample's public files are uploaded");
    assert!(
        uploads < at("DELETE /queues/q-old/consumers/c-old")
            && at("DELETE /queues/q-old/consumers/c-old") < at(&format!("PUT {script}")),
        "detached after the public files and before the Worker: {all:?}"
    );
    let routes = steps(&mock);
    assert_same_set(&routes[..1], &preflight, &routes);
    assert_eq!(
        routes[1..3],
        [
            "DELETE /queues/q-old/consumers/c-old".to_string(),
            format!("PUT {script}")
        ],
        "{routes:?}"
    );
    assert_same_set(
        &routes[3..6],
        &[
            format!("PUT {script}/schedules"),
            "PUT /queues/q-jobs/consumers/c-jobs".to_string(),
            "PUT /queues/q-dead/consumers/c-dead".to_string(),
        ],
        &routes,
    );
    assert!(
        mock.find(&format!("POST {script}/subdomain")).is_empty(),
        "nothing to change: {routes:?}"
    );
    assert_eq!(
        all.iter().filter(|r| r.starts_with("DELETE ")).count(),
        1,
        "{all:?}"
    );
    assert!(
        out.contains("  queue consumers removed (triggers::queue_detached): hermet-queue-old\n"),
        "{out}"
    );
    assert!(!out.contains("nothing to remove"), "{out}");

    // 2c. The line may stay: a queue declared as detached on which the Worker is not the consumer (it was removed
    // already, another Worker has it, or the queue is gone) changes nothing, and the result says the line can go.
    // Another Worker's consumer is never removed
    fs::write(
        site.join("cloudflare.rs"),
        detaching("hermet-queue-old someone-elses hermet-queue-gone"),
    )
    .unwrap();
    let mock = Mock::start_queues(UPDATED);
    let (ok, out) = deploy(&site, local, &mock);
    assert!(ok, "{out}");
    assert!(
        !mock.routes().iter().any(|r| r.starts_with("DELETE ")),
        "{:?}",
        mock.routes()
    );
    assert!(out.contains("  triggers::queue_detached: nothing to remove from hermet-queue-old, someone-elses, hermet-queue-gone (this Worker is not its consumer); the line can go\n"), "{out}");

    // 2d. The wait before a retry and the limit on batches at once reach the consumers API under its names (#306), on
    // an update as on an attach. Taken out of cloudflare.rs again (the deploy just below), they are not sent: the update
    // replaces the consumer, so Cloudflare's defaults apply again
    let run = ".max_retries(2)";
    assert_eq!(config.matches(run).count(), 1);
    fs::write(
        site.join("cloudflare.rs"),
        config.replace(run, &format!("{run}.retry_delay(30).max_concurrency(1)")),
    )
    .unwrap();
    let mock = Mock::start_queues(UPDATED);
    let (ok, out) = deploy(&site, local, &mock);
    assert!(ok, "{out}");
    assert_eq!(
        mock.find("PUT /queues/q-jobs/consumers/c-jobs")[0].text(),
        r#"{"type":"worker","script_name":"hermet-queue-local","settings":{"max_retries":2,"max_concurrency":1,"retry_delay":30},"dead_letter_queue":"hermet-queue-dead"}"#
    );
    assert_eq!(
        mock.find("PUT /queues/q-dead/consumers/c-dead")[0].text(),
        r#"{"type":"worker","script_name":"hermet-queue-local","settings":{}}"#
    );
    let mock = Mock::start_queues(
        r#"[{"queue_id":"q-jobs","queue_name":"hermet-queue-jobs","consumers":[]},{"queue_id":"q-dead","queue_name":"hermet-queue-dead","consumers":[]}]"#,
    );
    let (ok, out) = deploy_with(&site, local, &["--no-build"], &mock);
    assert!(ok, "{out}");
    assert_eq!(
        mock.find("POST /queues/q-jobs/consumers")[0].text(),
        r#"{"type":"worker","script_name":"hermet-queue-local","settings":{"max_retries":2,"max_concurrency":1,"retry_delay":30},"dead_letter_queue":"hermet-queue-dead"}"#
    );
    fs::write(site.join("cloudflare.rs"), &config).unwrap();
    let mock = Mock::start_queues(UPDATED);
    let (ok, out) = deploy(&site, local, &mock);
    assert!(
        ok,
        "the sample's own configuration is built again for the cases below: {out}"
    );
    assert_eq!(
        mock.find("PUT /queues/q-jobs/consumers/c-jobs")[0].text(),
        r#"{"type":"worker","script_name":"hermet-queue-local","settings":{"max_retries":2},"dead_letter_queue":"hermet-queue-dead"}"#
    );

    // 3. A queue the mode names is not in the account (here the dead letter queue): nothing is written
    let mock = Mock::start_queues(
        r#"[{"queue_id":"q-jobs","queue_name":"hermet-queue-jobs","consumers":[]}]"#,
    );
    let (ok, out) = deploy_with(&site, local, &["--no-build"], &mock);
    assert!(!ok, "{out}");
    assert!(out.contains("Failed: queues (a queue this mode names is not in this account: hermet-queue-dead. hermet deploy uses queues that are there and creates none."), "{out}");
    assert!(out.contains("Nothing was written to Cloudflare"), "{out}");
    assert_same_set(&mock.routes(), &preflight, &mock.routes());
    // ... and with none of them, both are named
    let mock = Mock::start_queues("[]");
    let (ok, out) = deploy_with(&site, local, &["--no-build"], &mock);
    assert!(
        !ok && out.contains(
            "queues this mode names are not in this account: hermet-queue-dead, hermet-queue-jobs."
        ),
        "{out}"
    );
    assert_same_set(&mock.routes(), &preflight, &mock.routes());

    // 4. A queue the mode receives from has another Worker as its consumer: it is not taken over, and nothing is written
    let mock = Mock::start_queues(
        r#"[{"queue_id":"q-jobs","queue_name":"hermet-queue-jobs","consumers":[{"consumer_id":"c-x","script":"other-worker","type":"worker"}]},{"queue_id":"q-dead","queue_name":"hermet-queue-dead","consumers":[{"consumer_id":"c-y","type":"http_pull"}]}]"#,
    );
    let (ok, out) = deploy_with(&site, local, &["--no-build"], &mock);
    assert!(!ok, "{out}");
    assert!(out.contains("Failed: queues (hermet-queue-jobs has the Worker other-worker as its consumer; hermet-queue-dead has a consumer that is not a Worker. A queue has one consumer, and hermet deploy does not take over another one's."), "{out}");
    assert_same_set(&mock.routes(), &preflight, &mock.routes());

    // 5. The queues cannot be read: a mode that names queues stops before anything is written
    let mock = Mock::start_queues("refused");
    let (ok, out) = deploy_with(&site, local, &["--no-build"], &mock);
    assert!(
        !ok && out.contains("Failed: queues (HTTP 403: Authentication error")
            && out.contains("Nothing was written to Cloudflare"),
        "{out}"
    );
    assert_same_set(&mock.routes(), &preflight, &mock.routes());

    // 6. Cloudflare refuses a consumer (the mock refuses max_retries 99): the deploy stops there and says what was applied
    let config = fs::read_to_string(site.join("cloudflare.rs")).unwrap();
    assert_eq!(config.matches(".max_retries(2)").count(), 1);
    fs::write(
        site.join("cloudflare.rs"),
        config.replace(".max_retries(2)", ".max_retries(99)"),
    )
    .unwrap();
    let mock = Mock::start_queues(
        r#"[{"queue_id":"q-jobs","queue_name":"hermet-queue-jobs","consumers":[]},{"queue_id":"q-dead","queue_name":"hermet-queue-dead","consumers":[]}]"#,
    );
    mock.exists_with(name, (true, true));
    let (ok, out) = deploy(&site, local, &mock);
    assert!(!ok, "{out}");
    assert!(out.contains("Failed: queue consumers: RUN on hermet-queue-jobs (HTTP 400: mock refusal of the consumer"), "{out}");
    assert!(
        out.contains("  steps already applied: public file upload, Worker upload, cron triggers\n"),
        "{out}"
    );
    assert!(
        !mock.routes().iter().any(|r| r.ends_with("/subdomain")),
        "{:?}",
        mock.routes()
    );

    // (A mode that names no queue at all is the test below.)
    let _ = fs::remove_dir_all(&site);
}

/// A site that names no queue is checked too: the account's queues are read, and a queue its Worker is still the
/// consumer of (added in the dashboard, or left from an earlier configuration) stops the deploy before anything is
/// sent. Nothing is removed. Declared as detached, the Worker is removed from that queue and from no other.
#[test]
fn a_mode_without_queues_is_checked_too() {
    if std::env::var("HERMET_DEPLOY_MOCK_TEST").as_deref() != Ok("1") {
        eprintln!(
            "runs only with HERMET_DEPLOY_MOCK_TEST=1 (needs worker-build and the wasm32 target)"
        );
        return;
    }
    let base =
        std::env::temp_dir().join(format!("hermet-deploy-mock-plain-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let made = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["new", "plain-site", "--hermet-path"])
        .arg(repo())
        .current_dir(&base)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let site = base.join("plain-site");
    plain(&site);
    let script = "/workers/scripts/plain-site";
    let read = "GET /queues?page=1&per_page=100";
    const QUEUES: &str = r#"[{"queue_id":"q-1","queue_name":"jobs","consumers":[{"consumer_id":"c-1","script":"plain-site","type":"worker"}]},{"queue_id":"q-2","queue_name":"other","consumers":[{"consumer_id":"c-2","script":"other-worker","type":"worker"}]},{"queue_id":"q-3","queue_name":"kept","consumers":[{"consumer_id":"c-3","script":"plain-site","type":"worker"}]}]"#;

    // The Worker is the consumer of two queues, and cloudflare.rs names none: the deploy stops and names both
    let mock = Mock::start_queues(QUEUES);
    let (ok, out) = deploy(&site, None, &mock);
    assert!(!ok, "{out}");
    assert!(
        out.contains("Failed: queues (the Worker plain-site is the consumer of queues, which this mode does not name: jobs, kept. Say which is meant in cloudflare.rs: triggers::queue(…).name(\"jobs\") to go on receiving from it, or triggers::queue_detached(\"jobs\") to have this deploy remove the Worker from it (one line for each queue)."),
        "{out}"
    );
    assert!(out.contains("Nothing was written to Cloudflare"), "{out}");
    assert_eq!(mock.routes(), [read]);

    // The queues cannot be read (a token that may not): a mode that names none is deployed as before, and the result
    // says that the check was not made
    let mock = Mock::start_queues("refused");
    mock.exists_with("plain-site", (true, true));
    let (ok, out) = deploy_with(&site, None, &["--no-build"], &mock);
    assert!(ok, "{out}");
    let routes = mock.routes();
    assert_eq!(routes[0], read, "{routes:?}");
    assert_eq!(
        routes[1..3],
        [format!("PUT {script}"), format!("PUT {script}/schedules")],
        "{routes:?}"
    );
    assert!(
        mock.find(&format!("POST {script}/subdomain")).is_empty(),
        "nothing to change: {routes:?}"
    );
    assert!(out.contains("  queues: the account's queues could not be read (HTTP 403: Authentication error") && out.contains("This mode names none, so the deploy went on; whether this Worker is still the consumer of a queue was not looked at\n"), "{out}");

    // One of the two is declared as detached and the other is not named: still stopped, for the other one
    let config = fs::read_to_string(site.join("cloudflare.rs")).unwrap();
    let date = ".compatibility_date(";
    assert_eq!(config.matches(date).count(), 1);
    let detaching = |queues: &str| {
        config.replace(
            date,
            &format!(
                ".triggers([{}]).compatibility_date(",
                queues
                    .split(' ')
                    .map(|q| format!("triggers::queue_detached({q:?})"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )
    };
    fs::write(site.join("cloudflare.rs"), detaching("jobs")).unwrap();
    let mock = Mock::start_queues(QUEUES);
    let (ok, out) = deploy(&site, None, &mock);
    assert!(
        !ok && out.contains("is the consumer of a queue, which this mode does not name: kept.")
            && out.contains("Nothing was written to Cloudflare"),
        "{out}"
    );
    assert_eq!(mock.routes(), [read]);

    // Both are declared as detached: the Worker is removed from them before it is sent; another Worker's consumer
    // is not touched
    fs::write(site.join("cloudflare.rs"), detaching("jobs kept")).unwrap();
    let mock = Mock::start_queues(QUEUES);
    mock.exists_with("plain-site", (true, true));
    let (ok, out) = deploy(&site, None, &mock);
    assert!(ok, "{out}");
    let routes = mock.routes();
    assert_eq!(routes[0], read, "{routes:?}");
    let mut detaches = routes[1..3].to_vec();
    detaches.sort();
    assert_eq!(
        detaches,
        [
            "DELETE /queues/q-1/consumers/c-1",
            "DELETE /queues/q-3/consumers/c-3"
        ],
        "{routes:?}"
    );
    assert_eq!(
        routes[3..5],
        [format!("PUT {script}"), format!("PUT {script}/schedules")],
        "{routes:?}"
    );
    assert_eq!(
        routes.iter().filter(|r| r.starts_with("DELETE ")).count(),
        2,
        "{routes:?}"
    );
    assert!(
        out.contains("  queue consumers removed (triggers::queue_detached): jobs, kept\n"),
        "{out}"
    );

    // A mode that names a queue needs the list: when it cannot be read, nothing is written
    let mock = Mock::start_queues("refused");
    let (ok, out) = deploy_with(&site, None, &["--no-build"], &mock);
    assert!(
        !ok && out.contains("Failed: queues (HTTP 403: Authentication error")
            && out.contains("Nothing was written to Cloudflare"),
        "{out}"
    );
    assert_eq!(mock.routes(), [read]);
    let _ = fs::remove_dir_all(&base);
}

/// How the account is chosen (same order as Wrangler 4.172.1): Config::account_id in cloudflare.rs -> the CLOUDFLARE_ACCOUNT_ID environment variable ->
/// the single account visible to the token (those in /accounts that are also in /memberships; /accounts alone if /memberships gives 9106 or 10000;
/// any other failure, or failing to read to the last page, stops).
/// Checked with `secret put`, which needs no build, so this runs without worker-build
#[test]
fn durable_objects_against_a_mock_api() {
    if std::env::var("HERMET_DEPLOY_MOCK_TEST").as_deref() != Ok("1") {
        eprintln!(
            "runs only with HERMET_DEPLOY_MOCK_TEST=1 (needs worker-build and the wasm32 target)"
        );
        return;
    }
    // The mock reads the classes from the metadata as Hermet writes it
    assert_eq!(
        declared_classes(
            r#"{"main_module":"index.js","exports":{"Counter":{"renamed_to":"Room","state":"renamed","type":"durable-object"},"SharedRenderer":{"cache":{"enabled":true},"type":"worker"},"Room":{"storage":"sqlite","type":"durable-object"},"Unused":{"state":"deleted","type":"durable-object"},"default":{"cache":{"enabled":false},"type":"worker"}},"bindings":[]}"#
        ),
        [
            (
                "Counter".to_string(),
                Declared::RenamedTo("Room".to_string())
            ),
            ("Room".to_string(), Declared::Live),
            ("Unused".to_string(), Declared::Deleted)
        ]
    );
    let site = site("counter", "counter", "");
    enable_sessions(&site);
    let script = "/workers/scripts/hermet-counter".to_string();
    let put = format!("PUT {script}");
    let edit = |file: &str, from: &str, to: &str| {
        let text = fs::read_to_string(site.join(file)).unwrap();
        assert!(text.contains(from), "{file}: {from}");
        fs::write(site.join(file), text.replace(from, to)).unwrap();
    };
    let uploads = |mock: &Mock| {
        mock.find(&put)
            .into_iter()
            .filter(|r| r.route() == put)
            .collect::<Vec<_>>()
    };
    const LIVE: &str = r#".exports([exports::durable_object("Counter").storage("sqlite")])"#;

    // 1. The Worker already has a class the mode does not declare in any form (`Old`, of an earlier version of the
    // site). Cloudflare refuses the upload and changes nothing. The deploy says which class, and what to write in
    // cloudflare.rs for each of the two ways out; it does not say to run the same command again, and no later step is sent
    let mock = Mock::start_classes(&["Old"]);
    // A Worker last deployed by 0.11.0 or earlier has no session key, so this upload carries one: the refusal is said
    // without Cloudflare's text, the class is not named (it is not one cloudflare.rs declares), and the deploy says how
    // to see the message, and that session-key add makes a new version of the Worker
    let (ok, out) = deploy(&site, None, &mock);
    assert!(!ok, "{out}");
    assert!(out.contains("Failed: Worker upload. Cloudflare refused the Durable Object classes, and no new Worker was published\n  - a class whose name is not shown\n  Cloudflare's message is not shown, because this upload carried the Worker's new session key\n  to see the full error on the next deploy, run hermet session-key add first. This adds a secret and deploys a new Worker version with the current code\n"), "{out}");
    assert!(!out.contains("Old"), "{out}");
    // With a session key, the upload carries none, and Cloudflare's sentence is quoted
    mock.set_secrets("hermet-counter", &["HERMET_SESSION_KEY_1"]);
    let (ok, out) = deploy(&site, None, &mock);
    assert!(!ok, "{out}");
    let sent = metadata(&uploads(&mock)[1]);
    assert!(
        sent.contains(
            r#"{"name":"COUNTER","type":"durable_object_namespace","class_name":"Counter"}"#
        ),
        "{sent}"
    );
    assert!(sent.contains(r#""exports":{"Counter":{"storage":"sqlite","type":"durable-object"},"SharedRenderer":{"cache":{"enabled":true},"type":"worker"},"default":{"cache":{"enabled":false},"type":"worker"}}"#), "{sent}");
    assert!(!sent.contains("migrations"), "{sent}");
    assert!(out.contains("Failed: Worker upload. Cloudflare refused the Durable Object classes, and no new Worker was published\n"), "{out}");
    assert!(
        out.contains("  - the class Old exists at Cloudflare with its objects, and mode default declares it in no form. To keep it, export the class and declare it (exports::durable_object(\"Old\").storage(…)); to delete it with its objects and their data, declare exports::durable_object(\"Old\").deleted(). Cloudflare: class 'Old' has a provisioned Durable Object namespace"),
        "{out}"
    );
    assert!(out.contains("  nothing was created, renamed or deleted. Change cloudflare.rs or the code, and deploy again\n") && !out.contains("run the same command again"), "{out}");
    assert!(
        !mock
            .routes()
            .iter()
            .any(|r| r.ends_with("/schedules") || r.ends_with("/subdomain")),
        "{:?}",
        mock.routes()
    );

    // 2. The deletion is written in cloudflare.rs, and the step after the upload fails (the cron triggers). The Worker
    // is taken: the class of the site is created and the old one is deleted with its data, whatever comes after. The
    // deploy says both as soon as the upload is taken, before the failure, so a failed deploy does not leave a
    // deletion unsaid
    edit(
        "cloudflare.rs",
        LIVE,
        r#".exports([exports::durable_object("Counter").storage("sqlite"), exports::durable_object("Old").deleted()])"#,
    );
    mock.fail_cron(true);
    let (ok, out) = deploy(&site, None, &mock);
    assert!(!ok, "{out}");
    let sent = metadata(uploads(&mock).last().unwrap());
    assert!(
        sent.contains(r#""Old":{"state":"deleted","type":"durable-object"}"#),
        "{sent}"
    );
    const SAID: &str = "Worker uploaded. Durable Object classes (in effect from this upload on, also if a later step fails):\n  Durable Object classes created: Counter\n  Durable Object classes deleted, with their objects and their data: Old\n";
    const FAILED: &str = "Failed: cron triggers (HTTP 500: mock failure (10000))\n";
    assert!(out.contains(SAID) && out.contains(FAILED), "{out}");
    assert!(
        out.find(SAID) < out.find(FAILED),
        "the classes are said before the failure: {out}"
    );
    assert!(
        out.contains("Worker upload\n  run the same command again to complete all steps\n")
            && !out.contains("Deployed:")
            && !out.contains("can be taken out"),
        "{out}"
    );
    assert!(
        !mock.routes().iter().any(|r| r.ends_with("/subdomain")),
        "{:?}",
        mock.routes()
    );

    // The same upload with the Worker's first key still names both locally declared classes before the failure.
    let fresh = Mock::start_classes(&["Old"]);
    fresh.fail_cron(true);
    let (ok, out) = deploy_with(&site, None, &["--no-build"], &fresh);
    assert!(!ok && out.contains(FAILED));
    assert_eq!(secret_bindings(&metadata(&uploads(&fresh)[0])).len(), 1);
    assert!(out.contains(SAID) && out.find(SAID) < out.find(FAILED));

    // If Old is already gone, keep the local cleanup advice but withhold the API's note on the first upload.
    let empty = Mock::start_classes(&[]);
    let (ok, out) = deploy_with(&site, None, &["--no-build"], &empty);
    assert!(ok && out.contains("Cloudflare notes not shown: 1"));
    assert!(out.contains(r#"can be taken out of cloudflare.rs: exports::durable_object("Old")"#));
    assert!(!out.contains("tombstone") && !out.contains("Safe to remove"));

    // 3. The same command again, as the failure says, with the cron triggers working: the deploy completes. Nothing is
    // created or deleted this time (it was done by the upload before), and the entry for the deletion is named as one
    // that can go, with Cloudflare's own note, before the result
    mock.fail_cron(false);
    let (ok, out) = deploy_with(&site, None, &["--no-build"], &mock);
    assert!(ok, "{out}");
    assert!(
        !out.contains("classes created") && !out.contains("classes deleted"),
        "{out}"
    );
    const NOTED: &str = "Worker uploaded. Durable Object classes (in effect from this upload on, also if a later step fails):\n  Durable Objects, from Cloudflare: `deleted` tombstone for class 'Old' has no effect. Safe to remove from `exports`.\n  Durable Object entries that have no effect any more and can be taken out of cloudflare.rs: exports::durable_object(\"Old\")\n";
    assert!(
        out.contains(NOTED) && out.find(NOTED) < out.find("Deployed: hermet-counter\n"),
        "{out}"
    );
    let routes = mock.routes();
    assert!(
        routes.iter().any(|r| r.ends_with("/subdomain")),
        "{routes:?}"
    );

    // 4. The class is renamed, in the code and in cloudflare.rs (the old name stays as an entry that says so, and the
    // binding names the new class): the deploy says the rename, and the binding in the upload names the new class
    edit(
        "cloudflare.rs",
        r#"exports::durable_object("Counter").storage("sqlite"), exports::durable_object("Old").deleted()"#,
        r#"exports::durable_object("Room").storage("sqlite"), exports::durable_object("Counter").renamed_to("Room")"#,
    );
    edit(
        "cloudflare.rs",
        r#".export_name("Counter")"#,
        r#".export_name("Room")"#,
    );
    edit(
        "src/counter.rs",
        "pub struct Counter {",
        "pub struct Room {",
    );
    edit(
        "src/counter.rs",
        "impl DurableObject for Counter {",
        "impl DurableObject for Room {",
    );
    let (ok, out) = deploy(&site, None, &mock);
    assert!(ok, "{out}");
    let sent = metadata(uploads(&mock).last().unwrap());
    assert!(
        sent.contains(
            r#"{"name":"COUNTER","type":"durable_object_namespace","class_name":"Room"}"#
        ) && sent.contains(
            r#""Counter":{"renamed_to":"Room","state":"renamed","type":"durable-object"}"#
        ),
        "{sent}"
    );
    assert!(out.contains("  Durable Object classes renamed: Counter to Room (the objects and their data are the new class's)\n") && !out.contains("classes created"), "{out}");
    assert!(
        out.find("classes renamed") < out.find("Deployed: hermet-counter\n"),
        "{out}"
    );

    // 5. A class that is declared and that the built Worker does not export (a name with no type behind it): the
    // deploy stops after the build, before anything is sent
    edit(
        "cloudflare.rs",
        r#"exports::durable_object("Counter").renamed_to("Room")"#,
        r#"exports::durable_object("Counter").renamed_to("Room"), exports::durable_object("Ghost").storage("sqlite")"#,
    );
    let before = mock.routes().len();
    let (ok, out) = deploy(&site, None, &mock);
    assert!(!ok, "{out}");
    assert!(out.contains("error [build.durable_object_export] cloudflare.rs: the Durable Object class Ghost is declared in Worker::exports, and the built Worker does not export it."), "{out}");
    assert!(out.contains("Failed: the Durable Object classes of mode default and the built Worker do not agree (1 problems). Nothing was written to Cloudflare"), "{out}");
    assert_eq!(
        mock.routes().len(),
        before,
        "nothing was sent: {:?}",
        &mock.routes()[before..]
    );

    let _ = fs::remove_dir_all(&site);
}

/// The state a mode writes for the site's WebSocket routes (`Worker::websockets`), through `hermet deploy`: Hermet's
/// two classes are created, kept while the routes are stopped, and deleted with their data only when the mode says
/// so. The test site examples/websocket-checks has one mode per state; its code is the same in all of them.
#[test]
fn websocket_classes_against_a_mock_api() {
    if std::env::var("HERMET_DEPLOY_MOCK_TEST").as_deref() != Ok("1") {
        eprintln!(
            "runs only with HERMET_DEPLOY_MOCK_TEST=1 (needs worker-build and the wasm32 target)"
        );
        return;
    }
    let site = site("websocket-checks", "websocket-checks", "");
    let uploads = |mock: &Mock, name: &str| {
        let put = format!("PUT /workers/scripts/{name}");
        mock.find(&put)
            .into_iter()
            .filter(|r| r.route() == put)
            .collect::<Vec<_>>()
    };
    const CLASSES: &str = r#""exports":{"HermetWebSocketRegistry":{"storage":"sqlite","type":"durable-object"},"HermetWebSocketRoom":{"storage":"sqlite","type":"durable-object"},"SharedRenderer":"#;
    const BINDINGS: &str = r#"{"name":"HERMET_WEBSOCKET_ROOM","type":"durable_object_namespace","class_name":"HermetWebSocketRoom"},{"name":"HERMET_WEBSOCKET_REGISTRY","type":"durable_object_namespace","class_name":"HermetWebSocketRegistry"}"#;
    const UPLOADED: &str = "Worker uploaded. Durable Object classes (in effect from this upload on, also if a later step fails):\n";

    // 1. The routes are on (the default mode): the upload declares the two classes and binds them, and Cloudflare
    // creates them
    let mock = Mock::start_classes(&[]);
    let (ok, out) = deploy(&site, None, &mock);
    assert!(ok, "{out}");
    let sent = metadata(&uploads(&mock, "hermet-websocket-checks")[0]);
    assert!(
        sent.contains(CLASSES)
            && sent.contains(BINDINGS)
            && sent.contains(
                r#"{"name":"HERMET_WEBSOCKET_STATE","type":"plain_text","text":"enabled"}"#
            ),
        "{sent}"
    );
    assert!(out.contains(&format!("{UPLOADED}  Durable Object classes created: HermetWebSocketRegistry, HermetWebSocketRoom\n")), "{out}");

    // 2. The routes are stopped and their data stays: the same two classes in the upload and the same two bindings
    // (the end of a session still reaches the record and the rooms), with the variable that says the routes are
    // stopped; nothing is created or deleted (the mock keeps one list of classes, as one Worker's)
    let (ok, out) = deploy(&site, Some("stopped"), &mock);
    assert!(ok, "{out}");
    let sent = metadata(&uploads(&mock, "hermet-websocket-checks-stopped")[0]);
    assert!(sent.contains(CLASSES) && sent.contains(BINDINGS) && sent.contains(r#"{"name":"HERMET_WEBSOCKET_STATE","type":"plain_text","text":"disabled-keep-data"}"#), "{sent}");
    assert!(!out.contains("Durable Object"), "{out}");
    // The stop is written, so the deploy goes on, and it names the routes that are stopped
    assert!(out.contains("Stopped in mode stopped (WebSockets::DisabledKeepData): the WebSocket routes brake-per-client, brake-per-route, exact-per-client, exact-per-route, limited, limited-exact, members, rooms, text. "), "{out}");

    // 3. The site's code registers routes, and the mode says nothing of WebSocket routes, or deletes their data: the
    // deploy stops after the build, before anything is sent. The routes are read from the built Worker
    const ROUTES: &str = "error [build.websocket_route] cloudflare.rs: the site's code registers WebSocket routes (brake-per-client, brake-per-route, exact-per-client, exact-per-route, limited, limited-exact, members, rooms, text), and mode ";
    for (mode, why) in [("unsaid", "unsaid says nothing of WebSocket routes. Write the state on the mode's Worker"), ("deleted", "deleted deletes what their rooms stored (WebSockets::DeleteData). Take the routes out of the manifest")] {
        let before = mock.routes().len();
        let (ok, out) = deploy(&site, Some(mode), &mock);
        assert!(!ok, "{out}");
        assert!(out.contains(&format!("{ROUTES}{why}")), "{out}");
        assert!(out.contains(&format!("Failed: the WebSocket routes of the site's code and mode {mode} do not agree (1 problems). Nothing was written to Cloudflare")), "{out}");
        assert_eq!(mock.routes().len(), before, "nothing was sent: {:?}", &mock.routes()[before..]);
    }
    // The same code without the routes, for the two modes (the test site leaves them out under this variable)
    const NO_ROUTES: &[(&str, &str)] = &[("WEBSOCKET_CHECKS", "no-routes")];

    // 4. A mode that says nothing of WebSocket routes, on a Worker that has the two classes with their data:
    // Cloudflare refuses the upload and changes nothing. The deploy says what to write for each way out. The Worker
    // has a session key (the mock keeps one list of classes for every Worker, so it is given one by hand), so the
    // upload carries none and Cloudflare's sentence is quoted
    mock.set_secrets("hermet-websocket-checks-unsaid", &["HERMET_SESSION_KEY_1"]);
    let (ok, out) = deploy_in(&site, Some("unsaid"), &[], NO_ROUTES, &mock);
    assert!(!ok, "{out}");
    let sent = metadata(&uploads(&mock, "hermet-websocket-checks-unsaid")[0]);
    assert!(
        !sent.contains("durable") && !sent.contains("WebSocket"),
        "{sent}"
    );
    assert!(out.contains("Failed: Worker upload. Cloudflare refused the Durable Object classes, and no new Worker was published\n"), "{out}");
    // The record's class can be kept without the routes, so its line names both settings
    for line in [
        "  - the class HermetWebSocketRegistry exists at Cloudflare with each user's record (the user's WebSocket connections and revocations), and mode unsaid has no setting that keeps or deletes it. To keep it: on a site with WebSocket routes, .websockets(WebSockets::Enabled) or .websockets(WebSockets::DisabledKeepData) on the Worker; for the record of revocations alone, .revocation_record(RevocationRecord::Enabled). To delete it: .websockets(WebSockets::DeleteData), with what the routes' rooms stored, or .revocation_record(RevocationRecord::DeleteData). Cloudflare: ",
        "  - the class HermetWebSocketRoom exists at Cloudflare with what the site's WebSocket routes stored, and mode unsaid says nothing of WebSocket routes. To keep the data, write .websockets(WebSockets::DisabledKeepData) on the Worker (the routes are stopped), or WebSockets::Enabled; to delete it, .websockets(WebSockets::DeleteData). Cloudflare: ",
    ] {
        assert!(out.contains(line), "{out}");
    }
    assert!(out.contains("  nothing was created, renamed or deleted. Change cloudflare.rs or the code, and deploy again\n"), "{out}");

    // 5. The data is deleted (the mode says so): the upload declares the two classes deleted and binds neither, and
    // the deploy says the deletion as soon as the upload is taken
    let (ok, out) = deploy_in(&site, Some("deleted"), &[], NO_ROUTES, &mock);
    assert!(ok, "{out}");
    let sent = metadata(&uploads(&mock, "hermet-websocket-checks-deleted")[0]);
    assert!(sent.contains(r#""exports":{"HermetWebSocketRegistry":{"state":"deleted","type":"durable-object"},"HermetWebSocketRoom":{"state":"deleted","type":"durable-object"},"SharedRenderer":"#), "{sent}");
    assert!(!sent.contains("durable_object_namespace"), "{sent}");
    let said = format!("{UPLOADED}  Durable Object classes deleted, with their objects and their data: HermetWebSocketRegistry, HermetWebSocketRoom\n");
    assert!(
        out.contains(&said)
            && out.find(&said) < out.find("Deployed: hermet-websocket-checks-deleted\n")
            && !out.contains("can be taken out"),
        "{out}"
    );

    // 6. The same mode again: nothing is left to delete, and the setting is named as what can be taken out, once
    let (ok, out) = deploy_with(&site, Some("deleted"), &["--no-build"], &mock);
    assert!(ok, "{out}");
    assert!(!out.contains("classes deleted"), "{out}");
    assert!(out.contains("  Durable Object entries that have no effect any more and can be taken out of cloudflare.rs: .websockets(WebSockets::DeleteData)\n"), "{out}");

    // 7. The record of revocations alone (Worker::revocation_record, a mode without WebSocket routes), on a Worker
    // that has neither class: the upload declares the record's class and binds it, and nothing of the rooms
    let (ok, out) = deploy_in(&site, Some("record"), &[], NO_ROUTES, &mock);
    assert!(ok, "{out}");
    let sent = metadata(&uploads(&mock, "hermet-websocket-checks-record")[0]);
    assert!(sent.contains(r#""exports":{"HermetWebSocketRegistry":{"storage":"sqlite","type":"durable-object"},"SharedRenderer":"#), "{sent}");
    assert!(sent.contains(r#"{"name":"HERMET_WEBSOCKET_REGISTRY","type":"durable_object_namespace","class_name":"HermetWebSocketRegistry"}"#) && !sent.contains("HermetWebSocketRoom") && !sent.contains("HERMET_WEBSOCKET_ROOM"), "{sent}");
    assert!(
        out.contains(&format!(
            "{UPLOADED}  Durable Object classes created: HermetWebSocketRegistry\n"
        )),
        "{out}"
    );

    // 8. The routes are on and the site's code does not write the classes: the deploy stops after the build, before
    // anything is sent, and says the line to write
    let lib = fs::read_to_string(site.join("src/lib.rs")).unwrap();
    assert!(lib.contains("    hermet::websocket_classes!(manifest::app());\n"));
    fs::write(
        site.join("src/lib.rs"),
        lib.replace("    hermet::websocket_classes!(manifest::app());\n", ""),
    )
    .unwrap();
    let before = mock.routes().len();
    let (ok, out) = deploy(&site, None, &mock);
    assert!(!ok, "{out}");
    for class in ["HermetWebSocketRegistry", "HermetWebSocketRoom"] {
        let line = format!("error [build.durable_object_export] cloudflare.rs: the mode says a state for the site's WebSocket routes (Worker::websockets), and the built Worker does not export Hermet's class {class}. Write hermet::websocket_classes!(manifest::app()); in the site's lib.rs, beside the Gate and the Shared Renderer\n");
        assert!(out.contains(&line), "{out}");
    }
    assert!(out.contains("Failed: the Durable Object classes of mode default and the built Worker do not agree (2 problems). Nothing was written to Cloudflare"), "{out}");
    assert_eq!(
        mock.routes().len(),
        before,
        "nothing was sent: {:?}",
        &mock.routes()[before..]
    );

    let _ = fs::remove_dir_all(&site);
}

/// A failed `secret put` prints the HTTP status and the API's numeric error codes, and none of the answer's text: an
/// answer can repeat the value, and can write it in more than one way. The output of a command ends up in the log of
/// a CI run. Standard output and standard error are looked at one by one.
#[test]
fn secret_put_failure_does_not_show_the_value() {
    let base = std::env::temp_dir().join(format!("hermet-secret-out-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let made = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["new", "acc", "--hermet-path"])
        .arg(repo())
        .current_dir(&base)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let site = base.join("acc");
    // A quote and a backslash: the JSON of the request writes them with a backslash before, and an answer can repeat either form
    const VALUE: &str = r#"s3cret-"quoted"-back\slash-0123456789"#;
    let mock = Mock::start(false);
    let put = |key: &str| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_hermet"));
        c.args(["secret", "put", key, "--dir"])
            .arg(&site)
            .env("CLOUDFLARE_API_TOKEN", TOKEN)
            .env("HERMET_TEST_API_BASE", &mock.base)
            .env("CLOUDFLARE_ACCOUNT_ID", "acct123");
        let mut child = c
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(VALUE.as_bytes());
        let out = child.wait_with_output().unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).to_string(),
            String::from_utf8_lossy(&out.stderr).to_string(),
        )
    };
    // No part of the value, and nothing of what the API said (the mock's messages all hold "accepted" or "upstream")
    let hidden = |out: &str| {
        ![
            "s3cret",
            "quoted",
            "slash",
            "0123456789",
            "accepted",
            "upstream",
            "\\u00",
        ]
        .iter()
        .any(|part| out.contains(part))
    };
    // Standard error without cargo's own progress lines (the check before the request builds the site's configuration;
    // "Blocking waiting for file lock" comes and goes with the other tests that run at the same moment)
    let said = |stderr: &str| -> String {
        let progress = [
            "Blocking",
            "Updating",
            "Locking",
            "Adding",
            "Downloading",
            "Downloaded",
            "Compiling",
            "Finished",
            "Running",
        ];
        // cargo colours the first word where CARGO_TERM_COLOR says so (CI does): the line is read without the escapes
        let plain = |line: &str| -> String {
            let mut out = String::new();
            let mut chars = line.chars();
            while let Some(c) = chars.next() {
                if c == '\u{1b}' {
                    for d in chars.by_ref() {
                        if d == 'm' {
                            break;
                        }
                    }
                } else {
                    out.push(c);
                }
            }
            out
        };
        let is_progress = |line: &str| {
            let line = plain(line);
            line.starts_with(' ')
                && progress
                    .iter()
                    .any(|word| line.trim_start().starts_with(word))
        };
        stderr
            .lines()
            .filter(|line| !is_progress(line))
            .map(|line| format!("{line}\n"))
            .collect()
    };
    const NOT_SHOWN: &str = "  the API's message is not shown by this command, because a message can repeat the value that was sent\n";

    // The value went out as it was typed, and a success prints the name only. (This run is first, so that what the
    // first check of a new site writes to standard error, while it resolves the site's dependencies, is not in the runs compared below)
    let (code, stdout, stderr) = put("FINE");
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    assert!(
        hidden(&stdout) && hidden(&stderr) && stdout.contains("Set secret FINE on acc"),
        "{stdout}{stderr}"
    );

    // The API's message repeats the value as the request's JSON wrote it, repeats it as `\u` escapes, or does not
    // hold it. The three answers are the same answer to a JSON reader, and to this command: the same lines
    let mut seen = Vec::new();
    for key in ["ECHOED", "ESCAPED", "PLAIN"] {
        let (code, stdout, stderr) = put(key);
        assert_eq!(code, Some(1), "{key}: {stdout}{stderr}");
        assert!(hidden(&stdout), "{key}, standard output: {stdout}");
        assert!(hidden(&stderr), "{key}, standard error: {stderr}");
        assert!(
            stdout.ends_with(&format!(
                "Failed: setting the secret (HTTP 400, error code 10053)\n{NOT_SHOWN}"
            )),
            "{key}: {stdout}"
        );
        seen.push((stdout, said(&stderr)));
    }
    assert!(seen.iter().all(|s| *s == seen[0]), "{seen:?}");

    // An answer that is not the API's JSON repeats it: the status only
    let (code, stdout, stderr) = put("NOTJSON");
    assert_eq!(code, Some(1), "{stdout}{stderr}");
    assert!(hidden(&stdout) && hidden(&stderr), "{stdout}{stderr}");
    assert!(
        stdout.ends_with(&format!(
            "Failed: setting the secret (HTTP 502)\n{NOT_SHOWN}"
        )),
        "{stdout}"
    );

    // Another code
    let (code, stdout, stderr) = put("REFUSED");
    assert_eq!(code, Some(1), "{stdout}{stderr}");
    assert!(hidden(&stdout) && hidden(&stderr), "{stdout}{stderr}");
    assert!(
        stdout.ends_with(&format!(
            "Failed: setting the secret (HTTP 400, error code 10021)\n{NOT_SHOWN}"
        )),
        "{stdout}"
    );

    let sent = mock.find("PUT /workers/scripts/acc/secrets");
    assert_eq!(sent.len(), 6);
    assert!(
        sent.iter().all(|r| r
            .text()
            .contains(r#"s3cret-\"quoted\"-back\\slash-0123456789"#)),
        "{}",
        sent[0].text()
    );

    // A code Hermet explains (Issue #325): its own line after the others, chosen by the code, with nothing of the
    // answer (whose message repeats the value)
    mock.refusal_code(10054);
    let (code, stdout, stderr) = put("TOOBIG");
    assert_eq!(code, Some(1), "{stdout}{stderr}");
    assert!(
        hidden(&stdout) && hidden(&stderr) && !stdout.contains("not taken"),
        "{stdout}{stderr}"
    );
    assert!(stdout.ends_with(&format!("Failed: setting the secret (HTTP 400, error code 10054)\n{NOT_SHOWN}  code 10054: the value is larger than Cloudflare takes for a secret (5 KB). Make it smaller; a credential that cannot be made smaller belongs in a secret manager suited to it, not in a store for the site's data\n")), "{stdout}");
    mock.refusal_code(10035);
    let (_, stdout, _) = put("BUSY");
    assert!(
        stdout.ends_with(&format!(
            "Run hermet secret put BUSY --dir {} again once that has finished\n",
            site.display()
        )) && hidden(&stdout),
        "{stdout}"
    );
    mock.refusal_code(0);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn account_is_chosen_like_wrangler() {
    let base = std::env::temp_dir().join(format!("hermet-account-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let made = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["new", "acc", "--hermet-path"])
        .arg(repo())
        .current_dir(&base)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let site = base.join("acc");
    let config = fs::read_to_string(site.join("cloudflare.rs")).unwrap();
    let with_account = |id: &str| {
        config.replace(
            "Config::new()",
            &format!("Config::new().account_id({id:?})"),
        )
    };
    let put = |mock: &Mock, env_account: Option<&str>| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_hermet"));
        c.args(["secret", "put", "K", "--dir"])
            .arg(&site)
            .env("CLOUDFLARE_API_TOKEN", TOKEN)
            .env("HERMET_TEST_API_BASE", &mock.base)
            .env_remove("CLOUDFLARE_ACCOUNT_ID");
        if let Some(a) = env_account {
            c.env("CLOUDFLARE_ACCOUNT_ID", a);
        }
        let mut child = c
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // A command that stops before it reads standard input closes it
        let _ = child.stdin.take().unwrap().write_all(b"v");
        let out = child.wait_with_output().unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).to_string()
                + &String::from_utf8_lossy(&out.stderr),
        )
    };
    let puts = |mock: &Mock| {
        mock.log
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.method == "PUT")
            .map(|r| r.path.clone())
            .collect::<Vec<_>>()
    };

    // Environment variable only
    let mock = Mock::start(false);
    let (code, out) = put(&mock, Some("envacct"));
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains("Account: the CLOUDFLARE_ACCOUNT_ID environment variable"),
        "{out}"
    );
    assert_eq!(
        puts(&mock),
        ["/accounts/envacct/workers/scripts/acc/secrets"]
    );

    // The account ID in cloudflare.rs wins over the environment variable (same as Wrangler)
    fs::write(site.join("cloudflare.rs"), with_account("cfgacct")).unwrap();
    let mock = Mock::start(false);
    let (code, out) = put(&mock, Some("envacct"));
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains("Account: the account ID in cloudflare.rs (Config::account_id)"),
        "{out}"
    );
    assert_eq!(
        puts(&mock),
        ["/accounts/cfgacct/workers/scripts/acc/secrets"]
    );
    // A malformed account ID stops at the checks, and the API is not called
    fs::write(site.join("cloudflare.rs"), with_account("a/b")).unwrap();
    let mock = Mock::start(false);
    let (code, out) = put(&mock, None);
    assert!(
        code == Some(1) && out.contains("deploy.account_id_invalid"),
        "{out}"
    );
    assert_eq!(mock.routes(), Vec::<String>::new());
    fs::write(site.join("cloudflare.rs"), &config).unwrap();

    // Neither is set: if exactly one account is visible to the token, use it
    let mock = Mock::start_accounts(Accounts {
        list: &["only1", "other"],
        members: Ok(&["only1"]),
        page_size: 50,
    });
    let (code, out) = put(&mock, None);
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains("Account: the only account visible to the token"),
        "{out}"
    );
    assert_eq!(puts(&mock), ["/accounts/only1/workers/scripts/acc/secrets"]);
    // A token that cannot read /memberships (error code 9106 or 10000): decide from /accounts alone (same as Wrangler 4.172.1)
    for code in [&[9106][..], &[10000], &[9106, 9999]] {
        let mock = Mock::start_accounts(Accounts {
            list: &["solo"],
            members: Err((403, code)),
            page_size: 50,
        });
        let (exit, out) = put(&mock, None);
        assert_eq!(exit, Some(0), "{code:?}: {out}");
        assert_eq!(puts(&mock), ["/accounts/solo/workers/scripts/acc/secrets"]);
    }
    // Review (2026-11-22): any other /memberships failure (such as a transient 500) stops without skipping the cross-check, and nothing is written.
    // Only the first error code counts (same as Wrangler): [9999, 9106] stops even though 9106 comes later
    for (status, code) in [(500, &[10013][..]), (403, &[9109]), (500, &[9999, 9106])] {
        let mock = Mock::start_accounts(Accounts {
            list: &["solo"],
            members: Err((status, code)),
            page_size: 50,
        });
        let (exit, out) = put(&mock, None);
        assert!(
            exit == Some(1) && out.contains("/memberships, used to confirm"),
            "{status} {code:?}: {out}"
        );
        assert_eq!(
            puts(&mock),
            Vec::<String>::new(),
            "{status} {code:?}: nothing is written"
        );
    }
    // Review (2026-11-22): another account on page 2 (1 per page, 2 in total): reads to the end and stops with two
    let mock = Mock::start_accounts(Accounts {
        list: &["p1", "p2"],
        members: Ok(&["p1", "p2"]),
        page_size: 1,
    });
    let (code, out) = put(&mock, None);
    assert!(
        code == Some(1) && out.contains("can see 2 accounts"),
        "{out}"
    );
    assert_eq!(puts(&mock), Vec::<String>::new());
    assert!(
        mock.log
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.path.starts_with("/accounts?page=2")),
        "page 2 was read"
    );
    // Across pages, one is still chosen (only page 2 of /accounts has an account that is also in /memberships)
    let mock = Mock::start_accounts(Accounts {
        list: &["x1", "x2"],
        members: Ok(&["x2"]),
        page_size: 1,
    });
    let (code, out) = put(&mock, None);
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(puts(&mock), ["/accounts/x2/workers/scripts/acc/secrets"]);
    // Not finished by the limit (20 pages): do not decide from a partial list
    const MANY: [&str; 21] = ["m"; 21];
    let mock = Mock::start_accounts(Accounts {
        list: &MANY,
        members: Ok(&MANY),
        page_size: 1,
    });
    let (code, out) = put(&mock, None);
    assert!(
        code == Some(1) && out.contains("the list did not end after 20 pages"),
        "{out}"
    );
    assert_eq!(puts(&mock), Vec::<String>::new());
    // Two visible: stops without choosing, and no API that changes the Worker is called. Shows a hint about GitHub Actions Variables
    let mock = Mock::start_accounts(Accounts {
        list: &["a1", "a2"],
        members: Ok(&["a1", "a2"]),
        page_size: 50,
    });
    let (code, out) = put(&mock, None);
    assert!(
        code == Some(1)
            && out.contains("can see 2 accounts")
            && out.contains("only when listed under env:"),
        "{out}"
    );
    assert_eq!(puts(&mock), Vec::<String>::new());
    // Zero is the same
    let mock = Mock::start_accounts(Accounts {
        list: &[],
        members: Ok(&[]),
        page_size: 50,
    });
    let (code, out) = put(&mock, None);
    assert!(
        code == Some(1) && out.contains("can see 0 accounts"),
        "{out}"
    );
    assert_eq!(puts(&mock), Vec::<String>::new());
    let _ = fs::remove_dir_all(&base);
}

/// A JSON string (only newlines and quotes; for comparing _headers contents)
fn serde_like(s: &str) -> String {
    format!(
        "\"{}\"",
        s.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
    )
}

/// A Worker's session keys: `hermet deploy` makes the first one for a Worker that has none and sets it with the
/// upload; a later deploy sends none and leaves the Worker's secrets as they are; a deploy that cannot read the
/// names of the secrets writes nothing; a failed upload that carried a key shows none of the API's text, whatever
/// the answer. `hermet session-key add` makes the key of the next number, and `remove` takes an older one away, never
/// the one new sessions are signed with. No value of a key is printed by any of them, on stdout or stderr. Two
/// commands that read the list of secrets before either writes choose the same number: the second write replaces
/// the first key, which is why the README says to run them one at a time for a Worker.
#[test]
fn session_keys_against_a_mock_api() {
    if std::env::var("HERMET_DEPLOY_MOCK_TEST").as_deref() != Ok("1") {
        eprintln!(
            "runs only with HERMET_DEPLOY_MOCK_TEST=1 (needs worker-build and the wasm32 target)"
        );
        return;
    }
    let base = std::env::temp_dir().join(format!("hermet-deploy-mock-keys-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let made = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["new", "keys", "--hermet-path"])
        .arg(repo())
        .current_dir(&base)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let site = base.join("keys");
    plain(&site);
    // Without App::sessions, even the first upload has no key and a refusal can quote the API.
    // --no-build uses the completed manifest of the build, without another manifest check.
    let without = Mock::start(false);
    let manifest = fs::read_to_string(site.join("src/manifest.rs")).unwrap();
    without.upload_status(400);
    let (ok, out) = deploy(&site, None, &without);
    assert!(
        !ok && out.contains("mock: the upload was not taken ()"),
        "{out}"
    );
    without.upload_status(0);
    let (ok, out) = deploy_with(&site, None, &["--no-build"], &without);
    assert!(ok && !out.contains("Session key:"), "{out}");
    assert_eq!(without.secrets("keys"), Some(vec![]));

    // Adding sessions to that Worker makes the key in the same upload. Removing sessions keeps it for rollbacks.
    enable_sessions(&site);
    let with_sessions = fs::read_to_string(site.join("src/manifest.rs")).unwrap();
    let (ok, out) = deploy(&site, None, &without);
    assert!(
        ok && out.contains("HERMET_SESSION_KEY_1 was made and set with this upload"),
        "{out}"
    );
    fs::write(site.join("src/manifest.rs"), manifest).unwrap();
    let (ok, out) = deploy(&site, None, &without);
    assert!(ok && !out.contains("Session key:"), "{out}");
    assert_eq!(
        without.secrets("keys"),
        Some(vec!["HERMET_SESSION_KEY_1".to_string()])
    );
    fs::write(site.join("src/manifest.rs"), with_sessions).unwrap();

    let mock = Mock::start(false);
    let uploads = || {
        mock.find("PUT /workers/scripts/keys")
            .into_iter()
            .filter(|r| r.route() == "PUT /workers/scripts/keys")
            .collect::<Vec<_>>()
    };
    let key_ok = |value: &str| {
        value.len() == 43
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    let session_key = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_hermet"))
            .arg("session-key")
            .args(args)
            .arg("--dir")
            .arg(&site)
            .env("CLOUDFLARE_API_TOKEN", TOKEN)
            .env("CLOUDFLARE_ACCOUNT_ID", "acct123")
            .env("HERMET_TEST_API_BASE", &mock.base)
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).to_string()
                + &String::from_utf8_lossy(&out.stderr),
        )
    };
    // Every value of a key the mock was sent so far: none of them may be in anything a command printed
    let sent_keys = || -> Vec<String> {
        let mut keys: Vec<String> = uploads()
            .iter()
            .flat_map(|r| secret_bindings(&metadata(r)))
            .map(|(_, text)| text)
            .collect();
        keys.extend(
            mock.find("PUT /workers/scripts/keys/secrets")
                .iter()
                .map(|r| sent_secret_value(&r.text())),
        );
        keys
    };
    let hidden = |out: &str| sent_keys().iter().all(|key| !out.contains(key.as_str()));

    // 1. Before the Worker exists, session-key has nothing to add to: it asks for a deploy, and writes nothing
    let (code, out) = session_key(&["add"]);
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("Failed: the Worker keys does not exist yet. Nothing was written")
            && out.contains("run hermet deploy first: it makes the Worker's first session key"),
        "{out}"
    );
    assert!(mock.find("PUT ").is_empty(), "{:?}", mock.routes());

    // 2. The names of the secrets cannot be read: the deploy stops before it sends anything
    mock.fail_secret_names(true);
    let (ok, out) = deploy(&site, None, &mock);
    assert!(!ok, "{out}");
    assert!(out.contains("Failed: session key (the names of the Worker's secrets could not be read: HTTP 403: mock: the token cannot read this (10000)). Nothing was written to Cloudflare"), "{out}");
    assert!(
        mock.find("PUT ").is_empty() && mock.find("POST ").is_empty(),
        "{:?}",
        mock.routes()
    );
    mock.fail_secret_names(false);

    // 3. A first upload that fails, with an answer that repeats the key: the status and the code only, and no part of
    //    the key, for a refusal (4xx) as for another answer (5xx). The same for a refusal of the Durable Object
    //    classes, which has a path of its own: what is said there is Hermet's own
    mock.upload_status(400);
    let (ok, out) = deploy(&site, None, &mock);
    assert!(!ok, "{out}");
    let refused_key = secret_bindings(&metadata(uploads().last().unwrap()))
        .remove(0)
        .1;
    assert!(key_ok(&refused_key), "{refused_key}");
    assert!(out.contains("Failed: Worker upload (HTTP 400, error code 10021; the API's message is not shown, because this upload carried the Worker's new session key)"), "{out}");
    assert!(
        out.contains("  the key in this upload is not used again: the next deploy makes another"),
        "{out}"
    );
    assert!(
        !out.contains(&refused_key) && !out.contains("not taken"),
        "{out}"
    );
    assert_eq!(
        mock.secrets("keys"),
        None,
        "a refused upload makes no Worker"
    );
    mock.upload_status(500);
    let (ok, out) = deploy(&site, None, &mock);
    assert!(!ok, "{out}");
    let unknown_key = secret_bindings(&metadata(uploads().last().unwrap()))
        .remove(0)
        .1;
    assert!(
        key_ok(&unknown_key) && unknown_key != refused_key,
        "a key is made anew for each upload"
    );
    assert!(out.contains("Failed: Worker upload (HTTP 500, error code 10013; the API's message is not shown, because this upload carried the Worker's new session key)"), "{out}");
    assert!(
        !out.contains(&unknown_key) && !out.contains("not taken"),
        "{out}"
    );
    //    A code Hermet explains (Issue #325): a line of its own, from the code and from what was sent, also where the
    //    answer is not shown; it takes the place of the line that says to run the command again
    mock.upload_status(400);
    mock.refusal_code(10027);
    let (ok, out) = deploy(&site, None, &mock);
    assert!(!ok, "{out}");
    let large_key = secret_bindings(&metadata(uploads().last().unwrap()))
        .remove(0)
        .1;
    assert!(out.contains("Failed: Worker upload (HTTP 400, error code 10027; the API's message is not shown, because this upload carried the Worker's new session key)\n  code 10027: the Worker is larger than Cloudflare takes (64 MiB uncompressed, on every plan; the public files do not count). The modules of this upload came to "), "{out}");
    assert!(out.contains(", the largest ") && out.contains("Make the Worker's code smaller, then deploy again\n  steps already applied: none\n"), "{out}");
    assert!(
        !out.contains("run the same command again")
            && !out.contains(&large_key)
            && !out.contains("not taken"),
        "{out}"
    );
    mock.refusal_code(10055);
    let (ok, out) = deploy(&site, None, &mock);
    assert!(!ok, "{out}");
    assert!(
        out.contains(
            "  code 10055: the Worker would have more variables and secrets than Cloudflare takes"
        ) && out.contains(" text variables and 1 secret, and the Worker's secrets count too"),
        "{out}"
    );
    assert!(hidden(&out) && !out.contains("not taken"), "{out}");
    mock.refusal_code(0);
    mock.upload_status(1);
    let (ok, out) = deploy(&site, None, &mock);
    assert!(!ok, "{out}");
    let classes_key = secret_bindings(&metadata(uploads().last().unwrap()))
        .remove(0)
        .1;
    assert!(out.contains("Failed: Worker upload. Cloudflare refused the Durable Object classes, and no new Worker was published"), "{out}");
    assert!(
        out.contains("  - a class whose name is not shown\n")
            && out.contains("  - the class HermetWebSocketRoom\n"),
        "{out}"
    );
    assert!(out.contains("  Cloudflare's message is not shown, because this upload carried the Worker's new session key"), "{out}");
    assert!(
        !out.contains(&classes_key)
            && !out.contains("reconciliation")
            && !out.contains("not in code"),
        "{out}"
    );
    assert!(hidden(&out), "{out}");
    mock.upload_status(0);

    // 4. The first deploy that is taken: the names are read first, the upload carries the key as a secret beside
    //    the code, and the deploy says so without the value
    let before = mock.routes().len();
    let (ok, out) = deploy(&site, None, &mock);
    assert!(ok, "{out}");
    let routes = mock.routes()[before..].to_vec();
    let mut preflight = routes[..2].to_vec();
    preflight.sort();
    assert_eq!(
        preflight,
        [
            "GET /queues?page=1&per_page=100",
            "GET /workers/scripts/keys/secrets"
        ],
        "{routes:?}"
    );
    assert_eq!(routes[2], "PUT /workers/scripts/keys", "{routes:?}");
    let first = secret_bindings(&metadata(uploads().last().unwrap()));
    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!(first[0].0, "HERMET_SESSION_KEY_1");
    assert!(
        key_ok(&first[0].1) && first[0].1 != unknown_key,
        "{}",
        first[0].1.len()
    );
    assert!(metadata(uploads().last().unwrap())
        .contains(r#""keep_bindings":["secret_text","secret_key"]"#));
    assert!(out.contains("Session key: this Worker had none, so HERMET_SESSION_KEY_1 was made and set with this upload"), "{out}");
    assert!(out.contains("  secrets: HERMET_SESSION_KEY_1\n"), "{out}");
    assert!(hidden(&out), "{out}");
    assert_eq!(
        mock.secrets("keys"),
        Some(vec!["HERMET_SESSION_KEY_1".to_string()])
    );

    // 5. A deploy again: the Worker has a key, so the upload carries none and nothing is said of one
    let (ok, out) = deploy(&site, None, &mock);
    assert!(ok, "{out}");
    //    ... a code Hermet explains, with the answer shown (the upload carries no key): Cloudflare's message, then
    //    Hermet's line, which says to run the command again for this code
    mock.upload_status(409);
    mock.refusal_code(10035);
    let (ok, busy) = deploy(&site, None, &mock);
    assert!(!ok, "{busy}");
    assert!(busy.contains("Failed: Worker upload (HTTP 409: mock: the upload was not taken () (10035))\n  code 10035: Cloudflare was changing the Worker keys for another request at the same time (another deploy, or a change in the dashboard). Run the same command again once that has finished\n  steps already applied: none\n"), "{busy}");
    assert!(!busy.contains("to complete all steps"), "{busy}");
    mock.upload_status(0);
    //    ... and session-key add refused with a code Hermet explains: the line, and nothing of the answer or the key
    mock.refusal_code(10055);
    let (code, refused) = session_key(&["add"]);
    assert_eq!(code, Some(1), "{refused}");
    assert!(refused.contains("Failed: adding the session key 2 (HTTP 400, error code 10055)\n  the API's message is not shown by this command, because a message can repeat the value that was sent\n  code 10055: the Worker keys has as many variables and secrets as Cloudflare takes"), "{refused}");
    assert!(
        refused.contains("then run hermet session-key add again")
            && hidden(&refused)
            && !refused.contains("not taken"),
        "{refused}"
    );
    assert_eq!(
        mock.secrets("keys"),
        Some(vec!["HERMET_SESSION_KEY_1".to_string()])
    );
    mock.refusal_code(0);
    assert!(
        secret_bindings(&metadata(uploads().last().unwrap())).is_empty(),
        "{}",
        metadata(uploads().last().unwrap())
    );
    assert!(
        !out.contains("Session key:") && out.contains("  secrets: HERMET_SESSION_KEY_1\n"),
        "{out}"
    );
    //    ... also when the names cannot be read then: nothing is sent
    mock.fail_secret_names(true);
    let sent_before = uploads().len();
    let (ok, out) = deploy(&site, None, &mock);
    assert!(
        !ok && out
            .contains("Failed: session key (the names of the Worker's secrets could not be read"),
        "{out}"
    );
    assert_eq!(uploads().len(), sent_before);
    mock.fail_secret_names(false);

    // 6. hermet secret put refuses the names of the session keys, before it reads the value or calls the API
    let before = mock.routes().len();
    let out = Command::new(env!("CARGO_BIN_EXE_hermet"))
        .args(["secret", "put", "HERMET_SESSION_KEY_1", "--dir"])
        .arg(&site)
        .env("CLOUDFLARE_API_TOKEN", TOKEN)
        .env("HERMET_TEST_API_BASE", &mock.base)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("HERMET_SESSION_KEY_1 is the name of one of Hermet's session keys"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(mock.routes().len(), before);

    // 7. session-key add: the key of the next number, put as a secret; the earlier key stays. (The add refused in 5
    //    sent one before: only what this one sends is counted)
    let refused_puts = mock.find("PUT /workers/scripts/keys/secrets").len();
    assert_eq!(refused_puts, 1);
    let (code, out) = session_key(&["add"]);
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains(
            "Added the session key 2 to keys (mode default), as the secret HERMET_SESSION_KEY_2"
        ) && out.contains("the sessions signed with the earlier keys (1) go on as they are"),
        "{out}"
    );
    assert!(
        out.contains("check the preview URLs for keys in Cloudflare")
            && out.contains(".preview_urls(false)"),
        "{out}"
    );
    let put = mock.find("PUT /workers/scripts/keys/secrets")[refused_puts..].to_vec();
    assert_eq!(put.len(), 1);
    assert!(
        put[0]
            .text()
            .starts_with(r#"{"name":"HERMET_SESSION_KEY_2","text":""#)
            && put[0].text().ends_with(r#"","type":"secret_text"}"#),
        "the form of a secret put"
    );
    let second = sent_secret_value(&put[0].text());
    assert!(key_ok(&second) && second != first[0].1);
    assert!(hidden(&out), "{out}");
    assert_eq!(
        mock.secrets("keys"),
        Some(vec![
            "HERMET_SESSION_KEY_1".to_string(),
            "HERMET_SESSION_KEY_2".to_string()
        ])
    );
    //    ... and a deploy after it leaves both as they are
    let (ok, out) = deploy(&site, None, &mock);
    assert!(
        ok && secret_bindings(&metadata(uploads().last().unwrap())).is_empty()
            && out.contains("  secrets: HERMET_SESSION_KEY_1, HERMET_SESSION_KEY_2\n"),
        "{out}"
    );

    // 8. session-key remove: not the key new sessions are signed with, not a key the Worker does not have, not a
    //    number that is none; an earlier key is taken away
    for (args, said) in [
        (vec!["remove", "2"], "Failed: 2 is the key the Worker keys signs new sessions with. Nothing was written"),
        (vec!["remove", "3"], "Failed: the Worker keys has no session key 3 (its session keys: 1, 2). Nothing was written"),
    ] {
        let (code, out) = session_key(&args);
        assert_eq!(code, Some(1), "{out}");
        assert!(out.contains(said), "{out}");
    }
    for bad in [
        vec!["remove", "0"],
        vec!["remove", "01"],
        vec!["remove", "10000"],
        vec!["remove"],
        vec!["add", "3"],
        vec![],
        vec!["list"],
    ] {
        let (code, out) = session_key(&bad);
        assert_eq!(code, Some(2), "{bad:?}: {out}");
    }
    assert!(mock.find("DELETE ").is_empty(), "{:?}", mock.routes());
    let (code, out) = session_key(&["remove", "1"]);
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains("Removed the session key 1 from keys (mode default)")
            && out.contains("The Worker's session keys now: 2"),
        "{out}"
    );
    assert!(
        out.contains("check the preview URLs for keys in Cloudflare")
            && out.contains(".preview_urls(false)"),
        "{out}"
    );
    assert_eq!(
        mock.find("DELETE ")
            .iter()
            .map(Req::route)
            .collect::<Vec<_>>(),
        ["DELETE /workers/scripts/keys/secrets/HERMET_SESSION_KEY_1"]
    );
    assert_eq!(
        mock.secrets("keys"),
        Some(vec!["HERMET_SESSION_KEY_2".to_string()])
    );
    //    ... and the next key after 2 is 3, whatever was removed below it
    let (code, out) = session_key(&["add"]);
    assert_eq!(code, Some(0), "{out}");
    assert!(
        out.contains("Added the session key 3 to keys") && hidden(&out),
        "{out}"
    );

    // 9. Two `add` that read the list before either writes: both choose 4, and the second value replaces the first.
    //    The API has no write that fails when the name is taken, so nothing in the command can see this; the README
    //    says to run deploys and key changes of a Worker one at a time
    mock.stale_secret_names(Some(&["HERMET_SESSION_KEY_2", "HERMET_SESSION_KEY_3"]));
    let (first_code, first_out) = session_key(&["add"]);
    let (second_code, second_out) = session_key(&["add"]);
    mock.stale_secret_names(None);
    assert_eq!(
        (first_code, second_code),
        (Some(0), Some(0)),
        "{first_out}{second_out}"
    );
    let fours: Vec<String> = mock
        .find("PUT /workers/scripts/keys/secrets")
        .iter()
        .map(|r| r.text())
        .filter(|t| t.starts_with(r#"{"name":"HERMET_SESSION_KEY_4","#))
        .map(|t| sent_secret_value(&t))
        .collect();
    assert_eq!(fours.len(), 2, "{fours:?}");
    assert_ne!(
        fours[0], fours[1],
        "two values under one name: the cookies signed with the first are no longer accepted"
    );
    assert_eq!(
        mock.secrets("keys"),
        Some(vec![
            "HERMET_SESSION_KEY_2".to_string(),
            "HERMET_SESSION_KEY_3".to_string(),
            "HERMET_SESSION_KEY_4".to_string()
        ])
    );
    assert!(hidden(&first_out) && hidden(&second_out));
    let _ = fs::remove_dir_all(&base);
}

/// The record of languages (#302, the sample examples/languages: every language has a prefix, and pages of lists and of a folder of Markdown are
/// generated in languages): it goes up with the Worker as a data module the main module imports, and `--no-build`
/// refuses a record changed since the build, before anything is sent.
#[test]
fn the_record_of_languages_against_a_mock_api() {
    if std::env::var("HERMET_DEPLOY_MOCK_TEST").as_deref() != Ok("1") {
        eprintln!(
            "runs only with HERMET_DEPLOY_MOCK_TEST=1 (needs worker-build and the wasm32 target)"
        );
        return;
    }
    let site = site("languages", "languages", "");
    let put = "PUT /workers/scripts/hermet-languages";
    let upload = |mock: &Mock| {
        mock.find(put)
            .into_iter()
            .find(|r| r.route() == put)
            .unwrap()
    };
    // The part of a module in the upload: its headers, up to the blank line before its bytes
    let part = |body: &str, name: &str| -> String {
        let at = body
            .find(&format!("name=\"{name}\"; filename=\"{name}\""))
            .unwrap_or_else(|| panic!("no part {name}"));
        body[at..at + body[at..].find("\r\n\r\n").unwrap()].to_string()
    };

    // 1. Built and deployed: the record, the module that reads it, and the import the main module starts with
    let mock = Mock::start(false);
    let (ok, out) = deploy(&site, None, &mock);
    assert!(ok, "{out}");
    assert!(
        out.contains("the languages of 7 generated path(s) are in the Worker (hermet-langs.bin)"),
        "{out}"
    );
    let record = fs::read(site.join("build/hermet-langs.bin")).unwrap();
    assert!(record.starts_with(b"HMLR"));
    let sent = upload(&mock);
    let body = sent.text();
    assert!(
        part(&body, "hermet-langs.bin").ends_with("Content-Type: application/octet-stream"),
        "{}",
        part(&body, "hermet-langs.bin")
    );
    assert!(part(&body, "hermet-langs.js").ends_with("Content-Type: application/javascript+module"));
    assert!(
        sent.body.windows(record.len()).any(|w| w == record),
        "the record's bytes are sent as they are"
    );
    assert!(
        body.contains("import \"./hermet-langs.js\";\n"),
        "the main module imports the module that reads the record"
    );
    assert!(
        metadata(&sent).contains("\"main_module\":\"index.js\""),
        "{}",
        metadata(&sent)
    );

    // 2. --no-build sends the same files
    let mock = Mock::start(false);
    let (ok, out) = deploy_with(&site, None, &["--no-build"], &mock);
    assert!(ok, "{out}");
    assert!(upload(&mock)
        .body
        .windows(record.len())
        .any(|w| w == record));

    // 3. A record or a module that reads it changed since the build: --no-build stops, and the API is never called
    for (name, change) in [("hermet-langs.bin", b'/'), ("hermet-langs.js", b' ')] {
        let file = site.join("build").join(name);
        let kept = fs::read(&file).unwrap();
        let mut changed = kept.clone();
        let last = changed.len() - 1;
        changed[last] ^= change;
        fs::write(&file, &changed).unwrap();
        let mock = Mock::start(false);
        let (ok, out) = deploy_with(&site, None, &["--no-build"], &mock);
        assert!(
            !ok && out.contains(&format!("{name} is not the one that was built"))
                && out.contains("No Cloudflare API was called"),
            "{out}"
        );
        assert_eq!(
            mock.routes(),
            Vec::<String>::new(),
            "{name} changed: the API is never called"
        );
        fs::write(&file, kept).unwrap();
    }

    let _ = fs::remove_dir_all(&site);
}
