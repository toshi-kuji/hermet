//! Cloudflare REST API calls.
//!
//! HTTP and TLS are built into the CLI (reqwest blocking with rustls). Installing hermet is all it takes to talk to the
//! Cloudflare API (no external tools such as curl; switched from calling curl on 2026-11-21).
//! - Proxy: follows environment variables (`HTTPS_PROXY` and so on)
//! - Trusted CAs: the OS certificate store (`SSL_CERT_FILE` also works on Linux)
//! The token is only sent as a header and never printed.

use std::time::Duration;

use reqwest::blocking::{multipart, Client};

use crate::json::Json;

const BASE: &str = "https://api.cloudflare.com/client/v4";

pub(crate) struct Api {
    token: String,
    pub(crate) account: String,
    /// API base URL. Normally Cloudflare. For testing, the HERMET_TEST_API_BASE environment variable can point it at a local
    /// mock API (http://127.0.0.1:<port>; local addresses only, so the token is never sent anywhere else)
    base: String,
    client: Client,
}

/// Request body.
pub(crate) enum Body<'a> {
    None,
    Json(&'a str),
    /// multipart: `metadata` (JSON) and the modules (name, file, type)
    Form { metadata: &'a str, modules: &'a [(String, &'a [u8], &'static str)] },
    /// A batch of public files (multipart): per part (hash, content as base64, type). The part name and file name are the hash
    Assets(&'a [(String, String, String)]),
    /// Raw bytes and their type
    Bytes { bytes: Vec<u8>, content_type: &'a str },
}

/// API response.
pub(crate) struct Reply {
    pub(crate) status: u16,
    pub(crate) json: Option<Json>,
    raw: String,
}

impl Reply {
    pub(crate) fn ok(&self) -> bool {
        (200..300).contains(&self.status) && self.json.as_ref().and_then(|j| j.get("success")) == Some(&Json::Bool(true))
    }

    pub(crate) fn result(&self) -> Option<&Json> {
        self.json.as_ref().and_then(|j| j.get("result"))
    }

    /// The error codes.
    pub(crate) fn codes(&self) -> Vec<i64> {
        let errors = self.json.as_ref().and_then(|j| j.get("errors")).map(Json::list).unwrap_or_default();
        errors.iter().filter_map(|e| e.get("code").and_then(Json::number).map(|n| n as i64)).collect()
    }

    /// Description of the failure (for humans).
    pub(crate) fn describe(&self) -> String {
        let errors = self.json.as_ref().and_then(|j| j.get("errors")).map(Json::list).unwrap_or_default();
        let messages: Vec<String> = errors
            .iter()
            .map(|e| match (e.get("code").and_then(Json::number), e.get("message").and_then(Json::str)) {
                (Some(code), Some(m)) => format!("{m} ({})", code as i64),
                (_, Some(m)) => m.to_string(),
                _ => "(no message)".to_string(),
            })
            .collect();
        if messages.is_empty() {
            format!("HTTP {}: {}", self.status, self.raw.chars().take(200).collect::<String>())
        } else {
            format!("HTTP {}: {}", self.status, messages.join(", "))
        }
    }

    /// Description of the failure of a request that carried a secret value (for humans). It goes to the terminal, and
    /// from there into the log of a CI run, so it must not hold the value. When the answer holds the value, as it was
    /// sent or as a JSON string writes it, nothing of the answer's text is shown: the status and the error codes
    /// only. Otherwise this is [`Reply::describe`].
    pub(crate) fn describe_without(&self, secret: &str) -> String {
        let quoted = hermet_build::diag::json_string(secret);
        let in_json = quoted.strip_prefix('"').and_then(|q| q.strip_suffix('"')).unwrap_or(&quoted);
        if !self.raw.contains(secret) && !self.raw.contains(in_json) {
            return self.describe();
        }
        let codes: Vec<String> = self.codes().iter().map(i64::to_string).collect();
        let codes = match codes.len() {
            0 => String::new(),
            1 => format!(", error code {}", codes[0]),
            _ => format!(", error codes {}", codes.join(", ")),
        };
        format!("HTTP {}{codes}. The API's answer is not shown: it holds the value that was sent", self.status)
    }
}

/// Value of an environment variable (trimmed; empty counts as unset).
fn env_value(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// Whether the string is usable as an account ID (alphanumeric only; it goes into the API path, so nothing else is allowed).
pub(crate) fn account_id_ok(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Authentication and API base before the account is chosen (`deploy` and `secret put` read this first; without a token they stop before the checks).
pub(crate) struct Credentials {
    token: String,
    base: String,
}

/// The account as set in the site's configuration, as it is named in output and hints.
pub(crate) const IN_CLOUDFLARE_RS: &str = "the account ID in cloudflare.rs (Config::account_id)";

/// Where the account ID came from (used for display).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AccountSource {
    Config,
    Env,
    OnlyVisible,
}

impl AccountSource {
    /// `in_config`: how the site's configuration file sets the account ([`IN_CLOUDFLARE_RS`]).
    pub(crate) fn label(self, in_config: &str) -> String {
        match self {
            AccountSource::Config => in_config.to_string(),
            AccountSource::Env => "the CLOUDFLARE_ACCOUNT_ID environment variable".to_string(),
            AccountSource::OnlyVisible => "the only account visible to the token".to_string(),
        }
    }
}

impl Credentials {
    /// Reads the token (required) and the API base from environment variables.
    pub(crate) fn from_env() -> Result<Self, String> {
        let token = env_value("CLOUDFLARE_API_TOKEN").ok_or("the CLOUDFLARE_API_TOKEN environment variable is not set")?;
        let base = match std::env::var("HERMET_TEST_API_BASE") {
            // The port must parse as a number (empty, or larger than 65535, is rejected)
            Ok(b) if b.strip_prefix("http://127.0.0.1:").is_some_and(|port| port.bytes().all(|c| c.is_ascii_digit()) && port.parse::<u16>().is_ok_and(|p| p > 0)) => b,
            Ok(b) => return Err(format!("HERMET_TEST_API_BASE ({b}) may only point at a local mock API (http://127.0.0.1:<port>)")),
            Err(_) => BASE.to_string(),
        };
        Ok(Self { token, base })
    }

    /// Chooses the account and returns a handle for API calls. Same order as the pinned Wrangler (getActiveAccountId and
    /// selectAccountId in 4.172.1): (1) the account ID in the configuration (`Config::account_id`), (2) the `CLOUDFLARE_ACCOUNT_ID` environment variable,
    /// (3) the account visible to the token, if there is exactly one (those in `/accounts` that are also in `/memberships`; only when the first
    /// error code from `/memberships` is 9106 or 10000 (a token that cannot read it) is `/accounts` used alone; any other failure stops).
    /// With two or more, zero, or a list that cannot be read to the end, it stops without choosing.
    ///
    /// `in_config` is how that first source is named in messages ([`IN_CLOUDFLARE_RS`]).
    pub(crate) fn account(self, config: Option<&str>, in_config: &str) -> Result<(Api, AccountSource), String> {
        let mut client = None;
        let (account, source) = if let Some(id) = config {
            (id.to_string(), AccountSource::Config)
        } else if let Some(id) = env_value("CLOUDFLARE_ACCOUNT_ID") {
            (id, AccountSource::Env)
        } else {
            let c = build_client(&self.base)?;
            let id = self.only_visible_account(&c, in_config)?;
            client = Some(c);
            (id, AccountSource::OnlyVisible)
        };
        if !account_id_ok(&account) {
            return Err(format!("invalid account ID from {} (alphanumeric characters only)", source.label(in_config)));
        }
        let client = match client {
            Some(c) => c,
            None => build_client(&self.base)?,
        };
        Ok((Api { token: self.token, account, base: self.base, client }, source))
    }

    /// The ID of the account visible to the token, if there is only one.
    fn only_visible_account(&self, client: &Client, in_config: &str) -> Result<String, String> {
        let hint = format!("Set {in_config} or the CLOUDFLARE_ACCOUNT_ID environment variable. GitHub Actions Variables become environment variables only when listed under env: in the workflow (for example CLOUDFLARE_ACCOUNT_ID: ${{{{ vars.CLOUDFLARE_ACCOUNT_ID }}}})");
        let accounts = self.list(client, "/accounts", &["id"]).map_err(|e| format!("cannot determine the account: neither {in_config} nor CLOUDFLARE_ACCOUNT_ID is set, and the list of accounts visible to the token could not be read ({}). {hint}", e.text()))?;
        let usable: Vec<String> = match self.list(client, "/memberships", &["account", "id"]) {
            Ok(members) => accounts.into_iter().filter(|a| members.contains(a)).collect(),
            // A token that cannot read /memberships (error code 9106 or 10000): decide from /accounts alone (same as Wrangler 4.172.1.
            // Fixed in review on 2026-11-22. Before, any failure, including a transient 500, skipped the cross-check)
            // Only the first error code counts (errors[0].code, as in Wrangler's throwFetchError. Fixed in review on 2026-11-22.
            // Before, a 9106 or 10000 anywhere in the array was enough to continue, so a response like [9999, 9106] also skipped the cross-check)
            Err(ListError::Api { codes, .. }) if !accounts.is_empty() && matches!(codes.first(), Some(9106 | 10000)) => accounts,
            Err(e) => return Err(format!("cannot determine the account: /memberships, used to confirm the accounts visible to the token, could not be read ({}). {hint}", e.text())),
        };
        match usable.as_slice() {
            [one] => Ok(one.clone()),
            many => Err(format!(
                "cannot determine the account: neither {in_config} nor CLOUDFLARE_ACCOUNT_ID is set, and the token can see {} accounts (it is used only when there is exactly one{}). {hint}",
                many.len(),
                if many.is_empty() { String::new() } else { format!(": {}", many.join(", ")) }
            )),
        }
    }

    /// Reads an account-level list (`/accounts`, `/memberships`) to the end, following pages, and collects the value of `key`
    /// (nested keys in order) from each item. Whether more pages remain is decided by `page × per_page < total_count`, as in Wrangler 4.172.1's
    /// hasMorePages (fixed in review on 2026-11-22. Before, it looked only at total_pages, and a response without it was taken as "one" without reading page 2).
    /// If it is not finished by the limit (20 pages), it fails instead of deciding from a partial list.
    fn list(&self, client: &Client, path: &str, key: &[&str]) -> Result<Vec<String>, ListError> {
        const PAGES: u32 = 20;
        let mut out = Vec::new();
        for page in 1..=PAGES {
            let reply = send(client, &self.base, &self.token, "GET", &format!("{path}?page={page}&per_page=50"), &[], Body::None).map_err(ListError::Network)?;
            if !reply.ok() {
                return Err(ListError::Api { codes: reply.codes(), text: reply.describe() });
            }
            for item in reply.result().map(Json::list).unwrap_or_default() {
                let mut v = Some(item);
                for k in key {
                    v = v.and_then(|x| x.get(k));
                }
                if let Some(id) = v.and_then(Json::str) {
                    out.push(id.to_string());
                }
            }
            let info = reply.json.as_ref().and_then(|j| j.get("result_info"));
            let num = |k: &str| match info.and_then(|i| i.get(k)) {
                Some(n) => n.number(),
                None => None,
            };
            let more = matches!((num("page"), num("per_page"), num("total_count")), (Some(p), Some(pp), Some(t)) if p * pp < t);
            if !more {
                return Ok(out);
            }
        }
        Err(ListError::Incomplete(PAGES))
    }
}

/// Why a list could not be read.
#[derive(Debug)]
enum ListError {
    /// Network failure
    Network(String),
    /// The API refused (error codes and their description)
    Api { codes: Vec<i64>, text: String },
    /// Not finished by the page limit
    Incomplete(u32),
}

impl ListError {
    fn text(&self) -> String {
        match self {
            ListError::Network(e) => e.clone(),
            ListError::Api { text, .. } => text.clone(),
            ListError::Incomplete(n) => format!("the list did not end after {n} pages"),
        }
    }
}

impl Api {
    /// `path` is what follows `/accounts/{account}` (`/workers/scripts/…`).
    pub(crate) fn call(&self, method: &str, path: &str, headers: &[&str], body: Body) -> Result<Reply, String> {
        self.call_as(&self.token, method, path, headers, body)
    }

    /// Same as [`Api::call`], but authenticates with `bearer` (instead of the account token). Public file uploads are
    /// sent with the JWT received when the upload session starts (same as Wrangler).
    pub(crate) fn call_as(&self, bearer: &str, method: &str, path: &str, headers: &[&str], body: Body) -> Result<Reply, String> {
        send(&self.client, &self.base, bearer, method, &format!("/accounts/{}{path}", self.account), headers, body)
    }

    #[cfg(test)]
    pub(crate) fn for_test(base: String, account: &str, token: &str) -> Self {
        let client = build_client(&base).expect("build test HTTP client");
        Self { token: token.to_string(), account: account.to_string(), base, client }
    }
}

/// Builds a reusable HTTP client for Cloudflare API requests.
fn build_client(base: &str) -> Result<Client, String> {
    let mut builder = Client::builder().timeout(Duration::from_secs(300)).user_agent("hermet-cli");
    if base != BASE {
        // Never send requests to the local mock API through the proxy
        builder = builder.no_proxy();
    }
    builder.build().map_err(|e| format!("failed to set up the HTTP client: {}", chain(&e)))
}

/// Sends one request. `path` is what follows the API base (`/client/v4`).
fn send(client: &Client, base: &str, bearer: &str, method: &str, path: &str, headers: &[&str], body: Body) -> Result<Reply, String> {
    let method = reqwest::Method::from_bytes(method.as_bytes()).map_err(|_| format!("unknown method: {method}"))?;
    let mut request = client.request(method, format!("{base}{path}")).bearer_auth(bearer);
    for h in headers {
        let (name, value) = h.split_once(':').ok_or_else(|| format!("malformed header: {h}"))?;
        request = request.header(name.trim(), value.trim());
    }
    request = match body {
        Body::None => request,
        Body::Json(json) => request.header("Content-Type", "application/json").body(json.to_string()),
        Body::Form { metadata, modules } => {
            let part = |p: multipart::Part, mime: &str| p.mime_str(mime).map_err(|e| format!("invalid content type ({mime}): {e}"));
            let mut form = multipart::Form::new().part("metadata", part(multipart::Part::text(metadata.to_string()), "application/json")?);
            // The contents are the caller's, read once (the bytes that were checked are the bytes sent); nothing is read here
            for (name, bytes, mime) in modules {
                form = form.part(name.clone(), part(multipart::Part::bytes(bytes.to_vec()).file_name(name.clone()), mime)?);
            }
            request.multipart(form)
        }
        Body::Assets(parts) => {
            let mut form = multipart::Form::new();
            for (hash, base64, kind) in parts {
                let part = multipart::Part::text(base64.clone()).file_name(hash.clone()).mime_str(kind).map_err(|e| format!("invalid content type ({kind}): {e}"))?;
                form = form.part(hash.clone(), part);
            }
            request.multipart(form)
        }
        Body::Bytes { bytes, content_type } => request.header("Content-Type", content_type).body(bytes),
    };
    let response = request.send().map_err(|e| format!("request failed: {}", chain(&e)))?;
    let status = response.status().as_u16();
    let raw = response.text().map_err(|e| format!("cannot read the response: {}", chain(&e)))?;
    Ok(Reply { status, json: Json::parse(&raw), raw })
}

/// Flattens an error and its causes into one line ("error sending request" alone does not tell proxy from certificate problems).
/// reqwest sometimes puts the URL in error text, but the token is never in the URL, so it does not show up.
pub(crate) fn chain(e: &dyn std::error::Error) -> String {
    let mut out = e.to_string();
    let mut source = e.source();
    while let Some(s) = source {
        out.push_str(&format!(": {s}"));
        source = s.source();
    }
    out
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    };
    use std::thread;
    use std::time::Instant;

    use super::*;

    #[test]
    fn a_failure_that_carried_a_secret_is_described_without_it() {
        let reply = |status: u16, raw: &str| Reply { status, json: Json::parse(raw), raw: raw.to_string() };
        let api = |message: &str| format!("{{\"success\":false,\"errors\":[{{\"code\":10053,\"message\":\"{message}\"}},{{\"code\":7003,\"message\":\"second\"}}],\"result\":null}}");
        let secret = "p4ss \"word\"";
        // Nothing of the value in the answer: the same text as for any request
        let plain = reply(400, &api("the name is not accepted"));
        assert_eq!(plain.describe_without(secret), plain.describe());
        assert_eq!(plain.describe_without(secret), "HTTP 400: the name is not accepted (10053), second (7003)");
        // The value as a JSON string writes it (what an API that repeats the request's field answers)
        let echoed = reply(400, &api("not accepted: p4ss \\\"word\\\""));
        assert!(echoed.describe().contains("p4ss"), "the case this guards: {}", echoed.describe());
        assert_eq!(echoed.describe_without(secret), "HTTP 400, error codes 10053, 7003. The API's answer is not shown: it holds the value that was sent");
        // The value as it was sent, in an answer that is not the API's JSON, also past the 200 characters that are shown
        for raw in [format!("bad gateway: {secret}"), format!("{}{secret}", "x".repeat(195))] {
            let other = reply(502, &raw);
            assert_eq!(other.describe_without(secret), "HTTP 502. The API's answer is not shown: it holds the value that was sent", "{raw}");
        }
        assert_eq!(reply(502, "bad gateway").describe_without(secret), "HTTP 502: bad gateway");
    }

    /// Local HTTP/1.1 keep-alive server that serves `expected` sequential requests,
    /// counts accepted TCP connections, and records `(request_line, authorization_header)`.
    fn start_keep_alive_server(
        expected: usize,
        respond: impl Fn(&str) -> String + Send + 'static,
    ) -> (String, Arc<AtomicUsize>, Arc<Mutex<Vec<(String, Option<String>)>>>, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local keep-alive listener");
        let port = listener.local_addr().unwrap().port();
        let accepted = Arc::new(AtomicUsize::new(0));
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let accepted_srv = Arc::clone(&accepted);
        let recorded_srv = Arc::clone(&recorded);

        let handle = thread::spawn(move || {
            let mut served = 0;
            while served < expected {
                let (mut stream, _) = listener.accept().expect("accept connection");
                accepted_srv.fetch_add(1, Ordering::SeqCst);
                let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));

                while served < expected {
                    let mut request_line = String::new();
                    let n = reader.read_line(&mut request_line).expect("read request line");
                    if n == 0 {
                        // Peer closed the connection.
                        break;
                    }
                    let request_line = request_line.trim_end_matches(['\r', '\n']).to_string();

                    let mut content_length = 0usize;
                    let mut auth = None;
                    loop {
                        let mut line = String::new();
                        reader.read_line(&mut line).expect("read header line");
                        let trimmed = line.trim_end_matches(['\r', '\n']);
                        if trimmed.is_empty() {
                            break;
                        }
                        if let Some((name, value)) = trimmed.split_once(':') {
                            if name.eq_ignore_ascii_case("content-length") {
                                content_length = value.trim().parse().unwrap_or(0);
                            } else if name.eq_ignore_ascii_case("authorization") {
                                auth = Some(value.trim().to_string());
                            }
                        }
                    }
                    if content_length > 0 {
                        let mut body = vec![0u8; content_length];
                        reader.read_exact(&mut body).expect("read request body");
                    }

                    let resp_body = respond(&request_line);
                    recorded_srv.lock().unwrap().push((request_line, auth));

                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{}",
                        resp_body.len(),
                        resp_body
                    );
                    stream.write_all(response.as_bytes()).expect("write response");
                    stream.flush().expect("flush response");
                    served += 1;
                }
            }
        });

        (format!("http://127.0.0.1:{port}"), accepted, recorded, handle)
    }

    #[test]
    fn sequential_api_calls_reuse_one_tcp_connection() {
        const BATCH: usize = 20;
        let (base, accepted, recorded, server) = start_keep_alive_server(BATCH, |_| r#"{"success":true,"result":{"ok":true}}"#.to_string());

        let creds = Credentials { token: "acct-token".to_string(), base };
        let (api, source) = creds.account(Some("acc123"), IN_CLOUDFLARE_RS).expect("account");
        assert_eq!(source, AccountSource::Config);

        let start = Instant::now();
        for i in 0..BATCH {
            let reply = if i % 2 == 0 {
                api.call("GET", &format!("/workers/scripts/s{i}"), &[], Body::None)
            } else {
                api.call_as("upload-jwt", "POST", &format!("/workers/assets/upload/{i}"), &[], Body::Json(r#"{"a":1}"#))
            }
            .expect("api call succeeds");
            assert!(reply.ok());
        }
        let elapsed = start.elapsed();
        drop(api);
        server.join().expect("server thread finished");

        let conns = accepted.load(Ordering::SeqCst);
        eprintln!("batch of {BATCH} requests: {conns} TCP connection(s) in {elapsed:?}");

        let log = recorded.lock().unwrap();
        assert_eq!(log.len(), BATCH);
        assert_eq!(log[0].1.as_deref(), Some("Bearer acct-token"));
        assert_eq!(log[1].1.as_deref(), Some("Bearer upload-jwt"));
        assert_eq!(conns, 1, "expected all sequential Api::call and Api::call_as requests to reuse 1 TCP connection, got {conns}");
    }

    #[test]
    fn only_visible_account_and_api_calls_reuse_one_tcp_connection() {
        let (base, accepted, recorded, server) = start_keep_alive_server(3, |req| {
            if req.starts_with("GET /accounts?") {
                r#"{"success":true,"result":[{"id":"acc999"}],"result_info":{"page":1,"per_page":50,"total_count":1}}"#.to_string()
            } else if req.starts_with("GET /memberships?") {
                r#"{"success":true,"result":[{"account":{"id":"acc999"}}],"result_info":{"page":1,"per_page":50,"total_count":1}}"#.to_string()
            } else {
                r#"{"success":true,"result":{"ok":true}}"#.to_string()
            }
        });

        let creds = Credentials { token: "acct-token".to_string(), base };
        let (api, source) = if env_value("CLOUDFLARE_ACCOUNT_ID").is_none() {
            creds.account(None, IN_CLOUDFLARE_RS).expect("account lookup")
        } else {
            let client = build_client(&creds.base).expect("build client");
            let account = creds.only_visible_account(&client, IN_CLOUDFLARE_RS).expect("only visible account");
            (Api { token: creds.token, account, base: creds.base, client }, AccountSource::OnlyVisible)
        };
        assert_eq!(source, AccountSource::OnlyVisible);
        assert_eq!(api.account, "acc999");

        let reply = api.call("GET", "/workers/scripts", &[], Body::None).expect("api call succeeds");
        assert!(reply.ok());

        drop(api);
        server.join().expect("server thread finished");

        let conns = accepted.load(Ordering::SeqCst);
        let log = recorded.lock().unwrap();
        assert_eq!(log.len(), 3);
        assert!(log[0].0.starts_with("GET /accounts?"));
        assert!(log[1].0.starts_with("GET /memberships?"));
        assert!(log[2].0.starts_with("GET /accounts/acc999/workers/scripts "));
        assert_eq!(conns, 1, "expected account lookup and subsequent Api::call to reuse 1 TCP connection, got {conns}");
    }
}
