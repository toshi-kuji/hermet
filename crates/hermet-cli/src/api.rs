//! Cloudflare REST API calls.
//!
//! HTTP and TLS are built into the CLI (reqwest blocking with rustls). Installing hermet is all it takes to talk to the
//! Cloudflare API (no external tools such as curl; switched from calling curl on 2026-11-21).
//! - Proxy: follows environment variables (`HTTPS_PROXY` and so on)
//! - Trusted CAs: the OS certificate store (`SSL_CERT_FILE` also works on Linux)
//! The token is only sent as a header and never printed.

use std::time::Duration;

use reqwest::blocking::{multipart, Client};

use crate::{json::Json, token::TokenInput};

const BASE: &str = "https://api.cloudflare.com/client/v4";

pub(crate) struct Api {
    token: String,
    pub(crate) account: String,
    /// API base URL. Normally Cloudflare. For testing, the HERMET_TEST_API_BASE environment variable can point it at a local
    /// mock API (http://127.0.0.1:<port>; local addresses only, so the token is never sent anywhere else)
    base: String,
    client: Client,
}

/// How often a read of [`Api::get_with_retries`] is sent at most.
const READ_TRIES: u32 = 3;
/// How long one of them may take. The answers are small; the client's own limit is for uploads.
const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// The longest `Retry-After` that is waited for.
const LONGEST_WAIT: Duration = Duration::from_secs(60);

/// Request body.
pub(crate) enum Body<'a> {
    None,
    Json(&'a str),
    /// multipart: `metadata` (JSON) and the modules (name, file, type)
    Form {
        metadata: &'a str,
        modules: &'a [(String, &'a [u8], &'static str)],
    },
    /// As `Form`, with each module as a file of the one part `files` (how the API of Worker Previews takes them)
    Files {
        metadata: &'a str,
        modules: &'a [(String, &'a [u8], &'static str)],
    },
    /// A batch of public files (multipart): per part (hash, content as base64, type). The part name and file name are the hash
    Assets(&'a [(String, String, String)]),
    /// Raw bytes and their type
    Bytes {
        bytes: Vec<u8>,
        content_type: &'a str,
    },
}

/// API response.
pub(crate) struct Reply {
    pub(crate) status: u16,
    pub(crate) json: Option<Json>,
    raw: String,
}

impl Reply {
    pub(crate) fn ok(&self) -> bool {
        (200..300).contains(&self.status)
            && self.json.as_ref().and_then(|j| j.get("success")) == Some(&Json::Bool(true))
    }

    pub(crate) fn result(&self) -> Option<&Json> {
        self.json.as_ref().and_then(|j| j.get("result"))
    }

    /// The error codes.
    pub(crate) fn codes(&self) -> Vec<i64> {
        let errors = self
            .json
            .as_ref()
            .and_then(|j| j.get("errors"))
            .map(Json::list)
            .unwrap_or_default();
        errors
            .iter()
            .filter_map(|e| e.get("code").and_then(Json::number).map(|n| n as i64))
            .collect()
    }

    /// Description of the failure (for humans).
    pub(crate) fn describe(&self) -> String {
        let errors = self
            .json
            .as_ref()
            .and_then(|j| j.get("errors"))
            .map(Json::list)
            .unwrap_or_default();
        let messages: Vec<String> = errors
            .iter()
            .map(|e| {
                match (
                    e.get("code").and_then(Json::number),
                    e.get("message").and_then(Json::str),
                ) {
                    (Some(code), Some(m)) => format!("{m} ({})", code as i64),
                    (_, Some(m)) => m.to_string(),
                    _ => "(no message)".to_string(),
                }
            })
            .collect();
        if messages.is_empty() {
            format!(
                "HTTP {}: {}",
                self.status,
                self.raw.chars().take(200).collect::<String>()
            )
        } else {
            format!("HTTP {}: {}", self.status, messages.join(", "))
        }
    }

    /// Description of the failure of a request that carried a secret value (for humans): the HTTP status and the
    /// API's numeric error codes, and nothing of the answer's text. It goes to the terminal, and from there into the
    /// log of a CI run, so it must not hold the value. An answer can repeat the value in more than one way (as it was
    /// sent, with a backslash before a quote, as `\u` escapes), so no text of the answer is compared with the value:
    /// neither a message nor the body is used. [`Reply::describe`] is for requests that carry no secret.
    pub(crate) fn describe_codes(&self) -> String {
        let codes: Vec<String> = self.codes().iter().map(i64::to_string).collect();
        match codes.len() {
            0 => format!("HTTP {}", self.status),
            1 => format!("HTTP {}, error code {}", self.status, codes[0]),
            _ => format!("HTTP {}, error codes {}", self.status, codes.join(", ")),
        }
    }

    /// Description of a failed Worker upload (for humans). An upload that carried a new session key is described by
    /// the status and the numeric codes alone, as for `hermet secret put` ([`Reply::describe_codes`]), whatever the
    /// status: a refusal can repeat what it was sent as well as any other answer, and the text goes into CI logs.
    pub(crate) fn describe_upload(&self, carried_key: bool) -> String {
        if carried_key {
            format!("{}; the API's message is not shown, because this upload carried the Worker's new session key", self.describe_codes())
        } else {
            self.describe()
        }
    }
}

/// Value of an environment variable (trimmed; empty counts as unset).
fn env_value(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Whether the string is usable as an account ID (alphanumeric only; it goes into the API path, so nothing else is allowed).
pub(crate) fn account_id_ok(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Authentication and API base before the account is chosen.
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

/// Keep the existing early environment checks. An explicit token source is validated here,
/// but only invoked by acquire() after site code and all local checks have finished.
pub(crate) enum Authentication {
    Environment(Credentials),
    Deferred { input: TokenInput, base: String },
}

impl Authentication {
    pub(crate) fn prepare(
        site: &std::path::Path,
        input: Option<TokenInput>,
    ) -> Result<Self, String> {
        let token = match input {
            Some(mut input) => {
                input.check(site)?;
                return Ok(Self::Deferred {
                    input,
                    base: Self::base()?,
                });
            }
            None => env_value("CLOUDFLARE_API_TOKEN")
                .ok_or("the CLOUDFLARE_API_TOKEN environment variable is not set")?,
        };
        Ok(Self::Environment(Credentials {
            token,
            base: Self::base()?,
        }))
    }

    fn base() -> Result<String, String> {
        let base = match std::env::var("HERMET_TEST_API_BASE") {
            // The port must parse as a number (empty, or larger than 65535, is rejected)
            Ok(b) if b.strip_prefix("http://127.0.0.1:").is_some_and(|port| port.bytes().all(|c| c.is_ascii_digit()) && port.parse::<u16>().is_ok_and(|p| p > 0)) => b,
            Ok(b) => return Err(format!("HERMET_TEST_API_BASE ({b}) may only point at a local mock API (http://127.0.0.1:<port>)")),
            Err(_) => BASE.to_string(),
        };
        Ok(base)
    }

    pub(crate) fn acquire(self, config_account: Option<&str>) -> Result<Credentials, String> {
        match self {
            Self::Environment(credentials) => Ok(credentials),
            Self::Deferred { input, base } => {
                // The configuration checks already validated any explicit account. When the environment
                // selects it, reject a malformed ID before prompting or launching the helper.
                if config_account.is_none()
                    && env_value("CLOUDFLARE_ACCOUNT_ID").is_some_and(|id| !account_id_ok(&id))
                {
                    return Err("invalid account ID from the CLOUDFLARE_ACCOUNT_ID environment variable (alphanumeric characters only)".into());
                }
                Ok(Credentials {
                    token: input.read()?,
                    base,
                })
            }
        }
    }
}

impl Credentials {
    /// Chooses the account and returns a handle for API calls. Same order as the pinned Wrangler (getActiveAccountId and
    /// selectAccountId in 4.172.1): (1) the account ID in the configuration (`Config::account_id`), (2) the `CLOUDFLARE_ACCOUNT_ID` environment variable,
    /// (3) the account visible to the token, if there is exactly one (those in `/accounts` that are also in `/memberships`; only when the first
    /// error code from `/memberships` is 9106 or 10000 (a token that cannot read it) is `/accounts` used alone; any other failure stops).
    /// With two or more, zero, or a list that cannot be read to the end, it stops without choosing.
    ///
    /// `in_config` is how that first source is named in messages ([`IN_CLOUDFLARE_RS`]).
    pub(crate) fn account(
        self,
        config: Option<&str>,
        in_config: &str,
    ) -> Result<(Api, AccountSource), String> {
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
            return Err(format!(
                "invalid account ID from {} (alphanumeric characters only)",
                source.label(in_config)
            ));
        }
        let client = match client {
            Some(c) => c,
            None => build_client(&self.base)?,
        };
        Ok((
            Api {
                token: self.token,
                account,
                base: self.base,
                client,
            },
            source,
        ))
    }

    /// The ID of the account visible to the token, if there is only one.
    fn only_visible_account(&self, client: &Client, in_config: &str) -> Result<String, String> {
        let hint = format!("Set {in_config} or the CLOUDFLARE_ACCOUNT_ID environment variable. GitHub Actions Variables become environment variables only when listed under env: in the workflow (for example CLOUDFLARE_ACCOUNT_ID: ${{{{ vars.CLOUDFLARE_ACCOUNT_ID }}}})");
        let (accounts_res, memberships_res) = std::thread::scope(|s| {
            let memberships = s.spawn(|| self.list(client, "/memberships", &["account", "id"]));
            let accounts = self.list(client, "/accounts", &["id"]);
            (
                accounts,
                memberships
                    .join()
                    .expect("memberships lookup thread panicked"),
            )
        });
        let accounts = accounts_res.map_err(|e| format!("cannot determine the account: neither {in_config} nor CLOUDFLARE_ACCOUNT_ID is set, and the list of accounts visible to the token could not be read ({}). {hint}", e.text()))?;
        let usable: Vec<String> = match memberships_res {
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
            let reply = send(
                client,
                &self.base,
                &self.token,
                "GET",
                &format!("{path}?page={page}&per_page=50"),
                &[],
                Body::None,
            )
            .map_err(ListError::Network)?;
            if !reply.ok() {
                return Err(ListError::Api {
                    codes: reply.codes(),
                    text: reply.describe(),
                });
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
    pub(crate) fn call(
        &self,
        method: &str,
        path: &str,
        headers: &[&str],
        body: Body,
    ) -> Result<Reply, String> {
        self.call_as(&self.token, method, path, headers, body)
    }

    /// A `GET` that is tried again when it fails for a passing reason, [`READ_TRIES`] times in all: no answer (the
    /// connection failed or timed out), HTTP 502, 503 or 504, and HTTP 429 after the time Cloudflare asks to wait. Any
    /// other answer is returned as it is, at once. `Err`, and why, when there is none to return.
    ///
    /// For the reads of the settings a deploy keeps ([`crate::kept`]). Nothing else is sent again by itself.
    pub(crate) fn get_with_retries(&self, path: &str) -> Result<Reply, String> {
        self.get_retrying(path, READ_TIMEOUT, &|pause| {
            if pause.as_secs() >= 5 {
                println!(
                    "Cloudflare asks to wait before the next request: {} seconds",
                    pause.as_secs()
                );
            }
            std::thread::sleep(pause);
        })
    }

    fn get_retrying(
        &self,
        path: &str,
        timeout: Duration,
        wait: &dyn Fn(Duration),
    ) -> Result<Reply, String> {
        let url = format!("{}/accounts/{}{path}", self.base, self.account);
        let get = || -> Result<(Reply, Option<String>), String> {
            let response = self
                .client
                .get(&url)
                .bearer_auth(&self.token)
                .timeout(timeout)
                .send()
                .map_err(|e| format!("request failed: {}", chain(&e)))?;
            let status = response.status().as_u16();
            let retry_after = response
                .headers()
                .get("retry-after")
                .map(|v| v.to_str().unwrap_or_default().trim().to_string());
            let raw = response
                .text()
                .map_err(|e| format!("cannot read the response: {}", chain(&e)))?;
            let json = Json::parse(&raw);
            Ok((Reply { status, json, raw }, retry_after))
        };
        let mut pause = Duration::from_secs(1);
        let mut tries = 1;
        loop {
            let mut asked = Duration::ZERO;
            let why = match get() {
                Ok((reply, retry_after)) => match reply.status {
                    502..=504 => reply.describe(),
                    429 => {
                        if let Some(text) = retry_after {
                            // Asking again before that time would not respect it, so a time that is not understood, or
                            // is too long to sit out, ends the read
                            asked = match text.parse::<u64>() {
                                Ok(seconds) if seconds <= LONGEST_WAIT.as_secs() => {
                                    Duration::from_secs(seconds)
                                }
                                Ok(seconds) => return Err(format!("{}; Cloudflare asks to wait {seconds} seconds before the next request", reply.describe())),
                                Err(_) => return Err(format!("{}; the time Cloudflare asks to wait could not be read", reply.describe())),
                            };
                        }
                        reply.describe()
                    }
                    _ => return Ok(reply),
                },
                Err(why) => why,
            };
            if tries == READ_TRIES {
                return Err(format!("{why}; tried {tries} times"));
            }
            tries += 1;
            wait(pause.max(asked));
            pause *= 2;
        }
    }

    /// A read outside the account: `path` is what follows the API base (`/zones?name=…`).
    pub(crate) fn call_root(&self, path: &str) -> Result<Reply, String> {
        send(
            &self.client,
            &self.base,
            &self.token,
            "GET",
            path,
            &[],
            Body::None,
        )
    }

    /// A write outside the account, on a zone: `path` is what follows the API base (`/zones/<id>/…`).
    pub(crate) fn call_zone(&self, method: &str, path: &str, body: Body) -> Result<Reply, String> {
        send(
            &self.client,
            &self.base,
            &self.token,
            method,
            path,
            &[],
            body,
        )
    }

    /// Opens an address of the deployed site as a visitor does, without the token and without following a redirect: the
    /// status and `Location`. With a mock API, the mock is asked for `/site/<host><path>`.
    pub(crate) fn visit(&self, host: &str, path: &str) -> Result<(u16, Option<String>), String> {
        let (url, mock) = if self.base == BASE {
            (format!("https://{host}{path}"), false)
        } else {
            (format!("{}/site/{host}{path}", self.base), true)
        };
        let mut builder = Client::builder()
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("hermet-cli");
        if mock {
            builder = builder.no_proxy();
        }
        let answer = builder
            .build()
            .and_then(|client| client.get(url).send())
            .map_err(|e| chain(&e))?;
        let to = answer
            .headers()
            .get("location")
            .and_then(|to| to.to_str().ok())
            .map(str::to_string);
        Ok((answer.status().as_u16(), to))
    }

    /// Same as [`Api::call`], but authenticates with `bearer` (instead of the account token). Public file uploads are
    /// sent with the JWT received when the upload session starts (same as Wrangler).
    pub(crate) fn call_as(
        &self,
        bearer: &str,
        method: &str,
        path: &str,
        headers: &[&str],
        body: Body,
    ) -> Result<Reply, String> {
        send(
            &self.client,
            &self.base,
            bearer,
            method,
            &format!("/accounts/{}{path}", self.account),
            headers,
            body,
        )
    }

    #[cfg(test)]
    pub(crate) fn for_test(base: String, account: &str, token: &str) -> Self {
        let client = build_client(&base).expect("build test HTTP client");
        Self {
            token: token.to_string(),
            account: account.to_string(),
            base,
            client,
        }
    }
}

/// Builds a reusable HTTP client for Cloudflare API requests.
fn build_client(base: &str) -> Result<Client, String> {
    let mut builder = Client::builder()
        .timeout(Duration::from_secs(300))
        .user_agent("hermet-cli");
    if base != BASE {
        // Never send requests to the local mock API through the proxy
        builder = builder.no_proxy();
    }
    builder
        .build()
        .map_err(|e| format!("failed to set up the HTTP client: {}", chain(&e)))
}

/// Sends one request. `path` is what follows the API base (`/client/v4`).
fn send(
    client: &Client,
    base: &str,
    bearer: &str,
    method: &str,
    path: &str,
    headers: &[&str],
    body: Body,
) -> Result<Reply, String> {
    let method = reqwest::Method::from_bytes(method.as_bytes())
        .map_err(|_| format!("unknown method: {method}"))?;
    let mut request = client
        .request(method, format!("{base}{path}"))
        .bearer_auth(bearer);
    for h in headers {
        let (name, value) = h
            .split_once(':')
            .ok_or_else(|| format!("malformed header: {h}"))?;
        request = request.header(name.trim(), value.trim());
    }
    let named = matches!(body, Body::Form { .. });
    request = match body {
        Body::None => request,
        Body::Json(json) => request
            .header("Content-Type", "application/json")
            .body(json.to_string()),
        Body::Form { metadata, modules } | Body::Files { metadata, modules } => {
            let part = |p: multipart::Part, mime: &str| {
                p.mime_str(mime)
                    .map_err(|e| format!("invalid content type ({mime}): {e}"))
            };
            let mut form = multipart::Form::new().part(
                "metadata",
                part(
                    multipart::Part::text(metadata.to_string()),
                    "application/json",
                )?,
            );
            // The contents are the caller's, read once (the bytes that were checked are the bytes sent); nothing is read here
            for (name, bytes, mime) in modules {
                form = form.part(
                    if named {
                        name.clone()
                    } else {
                        "files".to_string()
                    },
                    part(
                        multipart::Part::bytes(bytes.to_vec()).file_name(name.clone()),
                        mime,
                    )?,
                );
            }
            request.multipart(form)
        }
        Body::Assets(parts) => {
            let mut form = multipart::Form::new();
            for (hash, base64, kind) in parts {
                let part = multipart::Part::text(base64.clone())
                    .file_name(hash.clone())
                    .mime_str(kind)
                    .map_err(|e| format!("invalid content type ({kind}): {e}"))?;
                form = form.part(hash.clone(), part);
            }
            request.multipart(form)
        }
        Body::Bytes {
            bytes,
            content_type,
        } => request.header("Content-Type", content_type).body(bytes),
    };
    let response = request
        .send()
        .map_err(|e| format!("request failed: {}", chain(&e)))?;
    let status = response.status().as_u16();
    let raw = response
        .text()
        .map_err(|e| format!("cannot read the response: {}", chain(&e)))?;
    Ok(Reply {
        status,
        json: Json::parse(&raw),
        raw,
    })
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

    /// A server that closes each connection after one answer: `answers` in order, each the status, the headers and the
    /// body. `None`: the connection is closed without an answer. Status 0: it answers nothing until the client gives up.
    /// Returns its address and the number of requests it got.
    fn one_answer_each(
        answers: Vec<Option<(u16, &'static str, &'static str)>>,
    ) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let asked = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&asked);
        thread::spawn(move || {
            for answer in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 2 {
                    line.clear();
                }
                count.fetch_add(1, Ordering::SeqCst);
                match answer {
                    None => {}
                    Some((0, _, _)) => {
                        let _ = reader.read(&mut [0u8; 1]);
                    }
                    Some((status, headers, body)) => {
                        let _ = write!(stream, "HTTP/1.1 {status} X\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                    }
                }
            }
        });
        (base, asked)
    }

    #[test]
    fn a_read_is_tried_again_only_for_a_passing_failure() {
        const OK: Option<(u16, &str, &str)> = Some((200, "", r#"{"success":true,"result":{}}"#));
        const FAILED: &str =
            r#"{"success":false,"errors":[{"code":10013,"message":"mock failure"}]}"#;
        let status = |status: u16| Some((status, "", FAILED));
        // The result, how many requests were sent, and the waits in seconds
        let run = |answers: Vec<Option<(u16, &'static str, &'static str)>>| {
            let (base, asked) = one_answer_each(answers);
            let api = Api::for_test(base, "acc123", "token");
            let waits = Mutex::new(Vec::new());
            let got = api
                .get_retrying("/x", Duration::from_millis(300), &|pause| {
                    waits.lock().unwrap().push(pause.as_secs())
                })
                .map(|reply| reply.status);
            (
                got,
                asked.load(Ordering::SeqCst),
                waits.into_inner().unwrap(),
            )
        };
        assert_eq!(run(vec![OK]), (Ok(200), 1, vec![]));
        for passing in [
            None,
            Some((0, "", "")),
            status(502),
            status(503),
            status(504),
        ] {
            assert_eq!(
                run(vec![passing, passing, OK]),
                (Ok(200), 3, vec![1, 2]),
                "{passing:?}"
            );
        }
        // The limit
        let (got, asked, waits) = run(vec![status(503); 3]);
        let why = got.unwrap_err();
        assert_eq!(why, "HTTP 503: mock failure (10013); tried 3 times");
        assert_eq!((asked, waits), (3, vec![1, 2]));
        let (got, asked, _) = run(vec![None; 3]);
        assert!(got.unwrap_err().ends_with("; tried 3 times"));
        assert_eq!(asked, 3);
        // Any other answer is the answer
        for other in [400, 401, 403, 404, 500] {
            assert_eq!(run(vec![status(other)]), (Ok(other), 1, vec![]), "{other}");
        }
        // 429: not before the time Cloudflare asks for
        let limited = |header| Some((429, header, FAILED));
        assert_eq!(
            run(vec![limited("Retry-After: 7\r\n"), limited(""), OK]),
            (Ok(200), 3, vec![7, 2])
        );
        for (header, said) in [
            ("Retry-After: 300\r\n", "asks to wait 300 seconds"),
            ("Retry-After: later\r\n", "could not be read"),
        ] {
            let (got, asked, waits) = run(vec![limited(header)]);
            assert!(got.unwrap_err().contains(said));
            assert_eq!((asked, waits), (1, vec![]));
        }
    }

    #[test]
    fn a_failure_that_carried_a_secret_is_described_by_its_status_and_codes_only() {
        let reply = |status: u16, raw: &str| Reply {
            status,
            json: Json::parse(raw),
            raw: raw.to_string(),
        };
        let api = |message: &str| {
            format!("{{\"success\":false,\"errors\":[{{\"code\":10053,\"message\":\"{message}\"}},{{\"code\":7003,\"message\":\"second\"}}],\"result\":null}}")
        };
        let codes = "HTTP 400, error codes 10053, 7003";
        // The same value in an answer three ways: with a backslash before each quote, as `\u` escapes for every
        // character, and a mix. `describe()` reads all three as the same message and would print the value
        let escaped: String = "p4ss \"word\""
            .encode_utf16()
            .map(|u| format!("\\u{u:04x}"))
            .collect();
        for message in [
            "not accepted: p4ss \\\"word\\\"".to_string(),
            format!("not accepted: {escaped}"),
            "not accepted: p4ss \\u0022word\\u0022".to_string(),
        ] {
            let echoed = reply(400, &api(&message));
            assert_eq!(
                echoed.describe(),
                "HTTP 400: not accepted: p4ss \"word\" (10053), second (7003)",
                "the case this guards: {message}"
            );
            assert_eq!(echoed.describe_codes(), codes, "{message}");
        }
        // An answer without the value reads the same: the text is not shown whether or not it holds the value
        assert_eq!(
            reply(400, &api("the name is not accepted")).describe_codes(),
            codes
        );
        assert_eq!(
            reply(
                400,
                "{\"success\":false,\"errors\":[{\"code\":10021,\"message\":\"m\"}]}"
            )
            .describe_codes(),
            "HTTP 400, error code 10021"
        );
        // An answer that is not the API's JSON: the status only, none of the body
        for raw in ["bad gateway: p4ss \"word\"", "bad gateway", ""] {
            assert_eq!(reply(502, raw).describe_codes(), "HTTP 502", "{raw}");
        }
        // A Worker upload: with no key in it, the API's message, whatever the status. With a new session key in it,
        // the codes alone, whatever the status
        for (status, raw) in [(400, api("not taken: the-key-that-was-sent")), (500, api("could not take: the-key-that-was-sent")), (502, "bad gateway: the-key-that-was-sent".to_string()), (200, "{\"success\":false,\"errors\":[{\"code\":1,\"message\":\"the-key-that-was-sent\"}]}".to_string())] {
            let unknown = reply(status, &raw);
            assert_eq!(unknown.describe_upload(false), unknown.describe(), "{status}");
            let said = unknown.describe_upload(true);
            assert!(said.starts_with(&unknown.describe_codes()) && !said.contains("the-key-that-was-sent") && said.contains("is not shown"), "{said}");
        }
    }

    /// Local HTTP/1.1 keep-alive server that serves `expected` sequential requests,
    /// counts accepted TCP connections, and records `(request_line, authorization_header)`.
    fn start_keep_alive_server(
        expected: usize,
        respond: impl Fn(&str) -> String + Send + 'static,
    ) -> (
        String,
        Arc<AtomicUsize>,
        Arc<Mutex<Vec<(String, Option<String>)>>>,
        thread::JoinHandle<()>,
    ) {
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
                    let n = reader
                        .read_line(&mut request_line)
                        .expect("read request line");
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
                    stream
                        .write_all(response.as_bytes())
                        .expect("write response");
                    stream.flush().expect("flush response");
                    served += 1;
                }
            }
        });

        (
            format!("http://127.0.0.1:{port}"),
            accepted,
            recorded,
            handle,
        )
    }

    #[test]
    fn sequential_api_calls_reuse_one_tcp_connection() {
        const BATCH: usize = 20;
        let (base, accepted, recorded, server) = start_keep_alive_server(BATCH, |_| {
            r#"{"success":true,"result":{"ok":true}}"#.to_string()
        });

        let creds = Credentials {
            token: "acct-token".to_string(),
            base,
        };
        let (api, source) = creds
            .account(Some("acc123"), IN_CLOUDFLARE_RS)
            .expect("account");
        assert_eq!(source, AccountSource::Config);

        let start = Instant::now();
        for i in 0..BATCH {
            let reply = if i % 2 == 0 {
                api.call("GET", &format!("/workers/scripts/s{i}"), &[], Body::None)
            } else {
                api.call_as(
                    "upload-jwt",
                    "POST",
                    &format!("/workers/assets/upload/{i}"),
                    &[],
                    Body::Json(r#"{"a":1}"#),
                )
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

    /// Multi-threaded HTTP/1.1 keep-alive server for concurrent request tests.
    /// Counts accepted TCP connections and records `(request_line, authorization_header)`.
    struct ParallelKeepAliveServer {
        base: String,
        addr: std::net::SocketAddr,
        accepted: Arc<AtomicUsize>,
        recorded: Arc<Mutex<Vec<(String, Option<String>)>>>,
        stop: Arc<std::sync::atomic::AtomicBool>,
        accept_thread: Option<thread::JoinHandle<()>>,
    }

    impl ParallelKeepAliveServer {
        fn start<F>(respond: F) -> Self
        where
            F: Fn(&str) -> (u16, String) + Send + Sync + 'static,
        {
            let listener =
                TcpListener::bind("127.0.0.1:0").expect("bind local parallel keep-alive listener");
            let addr = listener.local_addr().unwrap();
            let base = format!("http://127.0.0.1:{}", addr.port());
            let accepted = Arc::new(AtomicUsize::new(0));
            let recorded = Arc::new(Mutex::new(Vec::new()));
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let accepted_srv = Arc::clone(&accepted);
            let recorded_srv = Arc::clone(&recorded);
            let stop_srv = Arc::clone(&stop);
            let respond = Arc::new(respond);

            let accept_thread = thread::spawn(move || {
                let mut workers = Vec::new();
                while let Ok((mut stream, _)) = listener.accept() {
                    if stop_srv.load(Ordering::Acquire) {
                        break;
                    }
                    accepted_srv.fetch_add(1, Ordering::SeqCst);
                    let recorded_conn = Arc::clone(&recorded_srv);
                    let respond_conn = Arc::clone(&respond);
                    workers.push(thread::spawn(move || {
                        let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
                        loop {
                            let mut request_line = String::new();
                            let Ok(n) = reader.read_line(&mut request_line) else {
                                break;
                            };
                            if n == 0 {
                                break;
                            }
                            let request_line = request_line.trim_end_matches(['\r', '\n']).to_string();

                            let mut content_length = 0usize;
                            let mut auth = None;
                            loop {
                                let mut line = String::new();
                                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                                    break;
                                }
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
                                if reader.read_exact(&mut body).is_err() {
                                    break;
                                }
                            }

                            let (status, resp_body) = respond_conn(&request_line);
                            recorded_conn.lock().unwrap().push((request_line, auth));

                            let response = format!(
                                "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{}",
                                resp_body.len(),
                                resp_body
                            );
                            if stream.write_all(response.as_bytes()).is_err() || stream.flush().is_err() {
                                break;
                            }
                        }
                    }));
                }
                for w in workers {
                    let _ = w.join();
                }
            });

            Self {
                base,
                addr,
                accepted,
                recorded,
                stop,
                accept_thread: Some(accept_thread),
            }
        }

        fn shutdown(mut self) -> (usize, Vec<(String, Option<String>)>) {
            self.stop.store(true, Ordering::Release);
            let _ = std::net::TcpStream::connect(self.addr);
            if let Some(t) = self.accept_thread.take() {
                t.join().expect("server thread finished");
            }
            let conns = self.accepted.load(Ordering::SeqCst);
            let log = self.recorded.lock().unwrap().clone();
            (conns, log)
        }
    }

    impl Drop for ParallelKeepAliveServer {
        fn drop(&mut self) {
            if let Some(t) = self.accept_thread.take() {
                self.stop.store(true, Ordering::Release);
                let _ = std::net::TcpStream::connect(self.addr);
                let _ = t.join();
            }
        }
    }

    #[test]
    fn only_visible_account_and_api_calls_reuse_tcp_connections() {
        let server = ParallelKeepAliveServer::start(|req| {
            if req.starts_with("GET /accounts?") {
                (200, r#"{"success":true,"result":[{"id":"acc999"}],"result_info":{"page":1,"per_page":50,"total_count":1}}"#.to_string())
            } else if req.starts_with("GET /memberships?") {
                (200, r#"{"success":true,"result":[{"account":{"id":"acc999"}}],"result_info":{"page":1,"per_page":50,"total_count":1}}"#.to_string())
            } else {
                (200, r#"{"success":true,"result":{"ok":true}}"#.to_string())
            }
        });

        let creds = Credentials {
            token: "acct-token".to_string(),
            base: server.base.clone(),
        };
        let (api, source) = if env_value("CLOUDFLARE_ACCOUNT_ID").is_none() {
            creds
                .account(None, IN_CLOUDFLARE_RS)
                .expect("account lookup")
        } else {
            let client = build_client(&creds.base).expect("build client");
            let account = creds
                .only_visible_account(&client, IN_CLOUDFLARE_RS)
                .expect("only visible account");
            (
                Api {
                    token: creds.token,
                    account,
                    base: creds.base,
                    client,
                },
                AccountSource::OnlyVisible,
            )
        };
        assert_eq!(source, AccountSource::OnlyVisible);
        assert_eq!(api.account, "acc999");

        let reply = api
            .call("GET", "/workers/scripts", &[], Body::None)
            .expect("api call succeeds");
        assert!(reply.ok());

        drop(api);
        let (conns, log) = server.shutdown();

        assert_eq!(log.len(), 3);
        let discovery = &log[..2];
        assert!(
            discovery
                .iter()
                .any(|(req, _)| req.starts_with("GET /accounts?")),
            "{log:?}"
        );
        assert!(
            discovery
                .iter()
                .any(|(req, _)| req.starts_with("GET /memberships?")),
            "{log:?}"
        );
        assert!(
            log[2]
                .0
                .starts_with("GET /accounts/acc999/workers/scripts "),
            "{log:?}"
        );
        assert!(conns >= 1 && conns <= 2, "expected subsequent Api::call to reuse a pooled connection from account lookup (<= 2 total), got {conns}");
    }

    #[test]
    fn only_visible_account_fetches_accounts_and_memberships_in_parallel() {
        // Each request is answered only once both are in flight at the same time
        let overlap = Arc::new(crate::overlap::Overlap::new(2));
        let overlap_srv = Arc::clone(&overlap);

        let server = ParallelKeepAliveServer::start(move |req| {
            overlap_srv.call(|| {
                if req.starts_with("GET /accounts?") {
                    (200, r#"{"success":true,"result":[{"id":"acc999"}],"result_info":{"page":1,"per_page":50,"total_count":1}}"#.to_string())
                } else {
                    (200, r#"{"success":true,"result":[{"account":{"id":"acc999"}}],"result_info":{"page":1,"per_page":50,"total_count":1}}"#.to_string())
                }
            })
        });

        let creds = Credentials {
            token: "acct-token".to_string(),
            base: server.base.clone(),
        };
        let client = build_client(&creds.base).expect("build client");
        let account = creds
            .only_visible_account(&client, IN_CLOUDFLARE_RS)
            .expect("only visible account");
        drop(client);
        let _ = server.shutdown();

        assert_eq!(account, "acc999");
        assert_eq!(
            overlap.peak(),
            2,
            "expected /accounts and /memberships to be in flight at the same time"
        );
        assert!(overlap.kept(), "a wait for the other calls ran out");
    }

    #[test]
    fn only_visible_account_prefers_accounts_error_and_preserves_fallback() {
        // Both fail, with /memberships failing immediately and /accounts failing after a delay:
        // /accounts error must still take precedence.
        let server = ParallelKeepAliveServer::start(|req| {
            if req.starts_with("GET /accounts?") {
                thread::sleep(Duration::from_millis(40));
                (500, r#"{"success":false,"errors":[{"code":10013,"message":"accounts down"}],"result":null}"#.to_string())
            } else {
                (500, r#"{"success":false,"errors":[{"code":10013,"message":"memberships down"}],"result":null}"#.to_string())
            }
        });
        let creds = Credentials {
            token: "acct-token".to_string(),
            base: server.base.clone(),
        };
        let client = build_client(&creds.base).expect("build client");
        let err = creds
            .only_visible_account(&client, IN_CLOUDFLARE_RS)
            .unwrap_err();
        drop(client);
        let _ = server.shutdown();
        assert!(
            err.contains("the list of accounts visible to the token could not be read")
                && err.contains("accounts down"),
            "{err}"
        );

        // /memberships fails with 9106 while /accounts succeeds: fallback to /accounts alone still works.
        let server = ParallelKeepAliveServer::start(|req| {
            if req.starts_with("GET /accounts?") {
                thread::sleep(Duration::from_millis(30));
                (200, r#"{"success":true,"result":[{"id":"solo"}],"result_info":{"page":1,"per_page":50,"total_count":1}}"#.to_string())
            } else {
                (403, r#"{"success":false,"errors":[{"code":9106,"message":"forbidden"}],"result":null}"#.to_string())
            }
        });
        let creds = Credentials {
            token: "acct-token".to_string(),
            base: server.base.clone(),
        };
        let client = build_client(&creds.base).expect("build client");
        let account = creds
            .only_visible_account(&client, IN_CLOUDFLARE_RS)
            .expect("9106 fallback succeeds");
        drop(client);
        let _ = server.shutdown();
        assert_eq!(account, "solo");
    }
}
