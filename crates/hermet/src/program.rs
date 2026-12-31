//! A POST API for programs outside the browser ([`ProgramApi`], Issue #609): who may call it, which request headers its
//! handler reads and which status codes it answers with are all in the manifest.
//!
//! It is apart from [`crate::Api::post`], which is for JavaScript on the site's own pages, and from [`crate::Webhook`],
//! whose sender signs each body. The rules (which token is right, which header may be read, which status may be
//! declared) are plain Rust and tested here; `examples/programs` tests the route in a running Worker.
//!
//! Everything a request to such a route runs is behind its [`ServiceRoute`], made where a site calls `App::program_api`:
//! a site that calls it nowhere has none of it in its Worker.

use std::{future::Future, pin::Pin, rc::Rc};

use worker::{console_error, console_warn, Env, Headers, Method, Response, Result};

use crate::runtime::{ServiceCall, ServiceRoute};
use crate::{context, ApiBody, Bindings, Deps, Limit, Pattern, Reject};

type Boxed<T> = Pin<Box<dyn Future<Output = T>>>;

/// The largest limit [`ProgramApi::body_limit`] takes: 4 MiB. The body is in memory as a whole, more than once while it
/// is read and parsed, and the requests an isolate serves at one time share its 128 MB.
pub const PROGRAM_BODY_LIMIT_MAX: BodyLimit = BodyLimit::mib(4);

/// How large the body of a request may be, as a route declares it: `BodyLimit::kib(256)`, `BodyLimit::mib(1)`. A request
/// over it gets 413, and no more of it is read. A route that declares none has 64 KiB. For a form with a file
/// ([`crate::Upload::to`]) it is how large the file may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct BodyLimit(usize);

impl BodyLimit {
    /// What a route has that declares none: 64 KiB.
    pub const DEFAULT: BodyLimit = BodyLimit(crate::BODY_LIMIT);

    /// `n` × 1,024 bytes, for `n` from 1 to 1,048,576 (1 GiB).
    pub const fn kib(n: u32) -> BodyLimit {
        assert!(
            n > 0 && n <= 1024 * 1024,
            "a body limit is from 1 KiB to 1 GiB"
        );
        BodyLimit(n as usize * 1024)
    }

    /// `n` × 1,048,576 bytes, for `n` from 1 to 1,024 (1 GiB).
    pub const fn mib(n: u32) -> BodyLimit {
        assert!(n > 0 && n <= 1024, "a body limit is from 1 KiB to 1 GiB");
        BodyLimit(n as usize * 1024 * 1024)
    }

    pub const fn bytes(self) -> usize {
        self.0
    }
}

/// The token a program sent (`Authorization: Bearer <token>`), as the function of [`Callers::checked`] receives it.
///
/// `{:?}` does not print it, so a debug line in a log does not hold it.
#[derive(Clone, PartialEq, Eq)]
pub struct BearerToken(String);

impl BearerToken {
    /// The token of an `Authorization` header: the scheme `Bearer` in any case, spaces, and one token of the characters
    /// RFC 6750 allows. `None` for anything else, two headers (which arrive joined by a comma) included.
    pub(crate) fn from_header(value: &str) -> Option<BearerToken> {
        let (scheme, token) = value.trim().split_once(' ')?;
        let token = token.trim_start_matches(' ');
        let body = token.trim_end_matches('=');
        let ok = !body.is_empty()
            && body
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-._~+/".contains(&c));
        (scheme.eq_ignore_ascii_case("bearer") && ok).then(|| BearerToken(token.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The SHA-256 of the token, in hex: what a site keeps in place of the token, and looks the caller up by. It suits a
    /// long random token (32 random bytes, say), which cannot be guessed from its hash. It does not suit a password.
    pub fn sha256(&self) -> String {
        hermet_syntax::hex(&hermet_syntax::sha256(self.0.as_bytes()))
    }

    /// Whether it is this secret. Both are hashed first, so the time taken tells neither the secret nor its length.
    fn is(&self, secret: &str) -> bool {
        crate::constant_time_eq(
            &hermet_syntax::sha256(self.0.as_bytes()),
            &hermet_syntax::sha256(secret.as_bytes()),
        )
    }
}

impl std::fmt::Debug for BearerToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BearerToken(not shown)")
    }
}

type Check<C> =
    Box<dyn Fn(context::CallerCheck, BearerToken) -> Boxed<std::result::Result<Option<C>, Reject>>>;

enum Kind<C> {
    /// No token is asked for. Holds what `ctx.caller()` is
    Anyone(fn() -> C),
    /// One of the Workers secrets named in `Callers::secrets`
    Bearer(fn() -> C),
    Checked(Check<C>),
}

/// Who may call a [`ProgramApi`]. It is an argument of [`ProgramApi::at`], so no route is without it:
///
/// | Written | Who | `ctx.caller()` |
/// |---|---|---|
/// | [`Callers::bearer`]`("JOBS_TOKEN")` | who sends the token in this Workers secret | `&()` |
/// | [`Callers::checked`]`(api_key)` | whom the site's own function finds for the token | what the function returned |
/// | [`Callers::anyone`]`()` | any program | `&()` |
///
/// The token is sent as `Authorization: Bearer <token>`. Without one, or with a wrong one, the answer is 401 with
/// `WWW-Authenticate: Bearer`, and the handler is not called.
#[must_use]
pub struct Callers<C = ()> {
    kind: Kind<C>,
    /// The Workers secrets of `Callers::bearer`. The site's code cannot read them ([`crate::binding_refusal`])
    secrets: Vec<&'static str>,
}

impl Callers<()> {
    /// Any program may call the route, and no token is asked for: a public API. A browser is refused all the same.
    /// Give such a route a limit ([`ProgramApi::limit`]).
    pub fn anyone() -> Self {
        Callers {
            kind: Kind::Anyone(|| ()),
            secrets: Vec::new(),
        }
    }

    /// Who sends the token in this Workers secret (`hermet secret put JOBS_TOKEN`: a long random value). The secret is
    /// passed by its name. Only Hermet reads it: `bindings().secret("JOBS_TOKEN")` is refused. While the secret is not
    /// there, or is empty, every request gets 500.
    pub fn bearer(secret: &'static str) -> Self {
        Callers {
            kind: Kind::Bearer(|| ()),
            secrets: vec![secret],
        }
    }

    /// While a token is changed, also accept the one in another secret, as [`crate::Verify::or`]: the new one goes first,
    /// and is required, and the old one here may be absent. For [`Callers::bearer`] alone.
    pub fn or(mut self, secret: &'static str) -> Self {
        assert!(matches!(self.kind, Kind::Bearer(_)), "Callers::or adds a second secret to Callers::bearer(…). Callers::anyone() asks for no token");
        self.secrets.push(secret);
        self
    }
}

impl<C: 'static> Callers<C> {
    /// Whom the site finds for the token: a key of a customer in D1, a token another service issued. The function gets
    /// what it may read ([`context::CallerCheck`]) and the token, and returns who it is, which the handler reads as
    /// `ctx.caller()`, or `None`, which is 401.
    ///
    /// ```
    /// use hermet::{context, BearerToken, Callers, Reject};
    /// struct Customer { id: String }
    /// async fn customer(ctx: context::CallerCheck, token: BearerToken) -> Result<Option<Customer>, Reject> {
    ///     // The table holds the SHA-256 of each key, and not the key
    ///     let row = ctx.bindings().d1("DB")?.prepare("SELECT customer FROM api_keys WHERE hash = ?1").bind(&[token.sha256().into()])?;
    ///     Ok(row.first::<String>(Some("customer")).await?.map(|id| Customer { id }))
    /// }
    /// # let _ =
    /// Callers::checked(customer)
    /// # ;
    /// ```
    ///
    /// **Which tokens are right is the site's to say here**, and a function that returns `Some` for each of them opens
    /// the route to everyone. Hermet calls it only for a request that carries a token. A token that another service
    /// issued (a JWT) is right only when its signature, its issuer, its audience and its times are.
    pub fn checked<F, Fut>(check: F) -> Self
    where
        F: Fn(context::CallerCheck, BearerToken) -> Fut + 'static,
        Fut: Future<Output = std::result::Result<Option<C>, Reject>> + 'static,
    {
        Callers {
            kind: Kind::Checked(Box::new(move |ctx, token| Box::pin(check(ctx, token)))),
            secrets: Vec::new(),
        }
    }
}

/// What the handler of a [`ProgramApi`] answers: a status code the route declares ([`ProgramApi::answers`]), with JSON or
/// without a body.
#[must_use]
pub struct Answer {
    status: u16,
    body: Option<serde_json::Result<String>>,
}

impl Answer {
    /// This value as JSON: `Answer::json(200, &job)`, and an error with a body of the site's own, `Answer::json(404, &problem)`.
    pub fn json<T: serde::Serialize + ?Sized>(status: u16, value: &T) -> Answer {
        Answer {
            status,
            body: Some(serde_json::to_string(value)),
        }
    }

    /// The status code alone: `Answer::empty(202)`.
    pub fn empty(status: u16) -> Answer {
        Answer { status, body: None }
    }
}

/// Runs the handler for a caller who was let in: the caller is in it already, so what holds it needs no type of the site's.
type Admitted =
    Box<dyn FnOnce(Deps, ReadHeaders, ApiBody) -> Boxed<std::result::Result<Answer, Reject>>>;
/// Says whether the sender of this token is let in. `None` is 401.
type Admit = Box<
    dyn Fn(Bindings, Option<BearerToken>) -> Boxed<std::result::Result<Option<Admitted>, Reject>>,
>;
/// The declared request headers, and their values in this request.
pub(crate) type ReadHeaders = Vec<(&'static str, Option<String>)>;

/// A POST API for programs outside the browser: a command line tool, another server, an agent. `App::program_api` adds it.
///
/// ```
/// use hermet::{context, Answer, ApiBody, BodyLimit, Callers, Limit, ProgramApi, RateLimit, Reject};
/// const BRAKE: RateLimit = RateLimit::binding("BRAKE");
///
/// #[derive(serde::Deserialize)]
/// struct Order { item: String }
/// #[derive(serde::Serialize)]
/// struct Problem { error: &'static str }
///
/// async fn order(ctx: context::ProgramApi, body: ApiBody) -> Result<Answer, Reject> {
///     let Ok(order) = body.json::<Order>() else {
///         return Ok(Answer::json(400, &Problem { error: "the body is not an order" }));
///     };
///     let request_id = ctx.header("x-request-id")?;
///     // … hand the work to a queue …
///     Ok(Answer::empty(202))
/// }
///
/// # fn app(app: hermet::App) -> hermet::App {
/// app.program_api(
///     ProgramApi::at("/api/orders", Callers::bearer("ORDERS_TOKEN"), order)
///         .reads_headers(["x-request-id"])
///         .answers([202, 400])
///         .body_limit(BodyLimit::kib(256))
///         .limit(Limit::brake(BRAKE).per_client()),
/// )
/// # }
/// ```
///
/// - POST only, at a fixed path, with `Content-Type: application/json` (415 for another type)
/// - **Who may call it is the second argument** ([`Callers`]): there is no form without one
/// - **A browser is refused** with 403: a request with `Sec-Fetch-Site`, or with an `Origin` that is not the site's. No
///   CORS headers. A page of the site calls [`crate::Api::post`]
/// - The handler reads the request headers the route names, and no other. It answers with a status code the route names,
///   with JSON or no body. An answer the route does not declare is a 500, with the reason in the log
/// - There is no session and no cookie, neither read nor set
/// - What Hermet itself refuses, and `Err(Reject::…)` from the handler, is a status code without a body, whether the route
///   names it or not
/// - Every answer is `Cache-Control: no-store` and `X-Content-Type-Options: nosniff`
///
/// Who may call it is not left out by accident:
///
/// ```compile_fail,E0061
/// use hermet::{Answer, ProgramApi};
/// let _ = ProgramApi::at("/api/orders", |_ctx, _body| async { Ok(Answer::empty(200)) });
/// ```
///
/// Nor does the handler answer with a response of its own:
///
/// ```compile_fail,E0271
/// use hermet::{Callers, ProgramApi};
/// let _ = ProgramApi::at("/api/orders", Callers::anyone(), |_ctx, _body| async { Ok(worker::Response::empty()?) });
/// ```
#[must_use]
pub struct ProgramApi {
    pub(crate) pattern: Pattern,
    secrets: Vec<&'static str>,
    admit: Admit,
    asks_token: bool,
    headers: Vec<&'static str>,
    statuses: Vec<u16>,
    body_limit: BodyLimit,
    limits: Vec<Limit>,
}

impl ProgramApi {
    pub fn at<C, F, Fut>(path: &str, callers: Callers<C>, handle: F) -> Self
    where
        C: 'static,
        F: Fn(context::ProgramApi<C>, ApiBody) -> Fut + 'static,
        Fut: Future<Output = std::result::Result<Answer, Reject>> + 'static,
    {
        let Callers { kind, secrets } = callers;
        let asks_token = !matches!(kind, Kind::Anyone(_));
        let (kind, handle, names) = (Rc::new(kind), Rc::new(handle), secrets.clone());
        let admit: Admit = Box::new(move |bindings, token| {
            let (kind, handle, names) = (kind.clone(), handle.clone(), names.clone());
            Box::pin(async move {
                let caller = match (&*kind, token) {
                    (Kind::Anyone(caller), _) => Some(caller()),
                    // Without a token too: a secret that is not there is a 500 for every request
                    (Kind::Bearer(caller), token) => {
                        is_one_of(&bindings.env, &names, token.as_ref())?.then(caller)
                    }
                    (Kind::Checked(_), None) => None,
                    (Kind::Checked(check), Some(token)) => {
                        check(context::CallerCheck::new(bindings), token).await?
                    }
                };
                Ok(caller.map(|caller| -> Admitted {
                    Box::new(move |deps, headers, body| {
                        Box::pin(handle(
                            context::ProgramApi::new(deps, headers, caller),
                            body,
                        ))
                    })
                }))
            })
        });
        ProgramApi {
            pattern: crate::runtime::fixed_write_path(path),
            secrets,
            admit,
            asks_token,
            headers: Vec::new(),
            statuses: vec![200],
            body_limit: BodyLimit::DEFAULT,
            limits: Vec::new(),
        }
    }

    pub(crate) fn into_route(self) -> ServiceRoute {
        let (pattern, secrets, api) = (self.pattern.clone(), self.secrets.clone(), Rc::new(self));
        ServiceRoute {
            pattern,
            secrets,
            bare: true,
            run: Box::new(move |call| {
                let api = api.clone();
                Box::pin(async move { run(&api, call).await })
            }),
        }
    }

    /// The request headers the handler reads, with `ctx.header("x-request-id")`. Headers that carry a credential
    /// (`Authorization`, `Cookie`, the ones of Cloudflare Access) cannot be named: the manifest stops.
    pub fn reads_headers(mut self, names: impl IntoIterator<Item = &'static str>) -> Self {
        for name in names {
            if let Some(why) = header_refusal(name) {
                panic!(
                    "ProgramApi::reads_headers at {}: {why}",
                    self.pattern.source()
                );
            }
            self.headers.push(name);
        }
        self
    }

    /// The status codes the handler answers with ([`Answer`]), all of them: `.answers([200, 202, 404])`. A route without
    /// this answers 200. The codes are 200, 201, 202, 204 and those from 400 to 599: the manifest stops at another.
    pub fn answers(mut self, statuses: impl IntoIterator<Item = u16>) -> Self {
        self.statuses = statuses.into_iter().collect();
        assert!(
            !self.statuses.is_empty(),
            "ProgramApi::answers at {} names no status code",
            self.pattern.source()
        );
        if let Some(status) = self.statuses.iter().find(|s| !status_ok(**s)) {
            panic!("ProgramApi::answers at {}: {status} cannot be an answer. The status codes are 200, 201, 202, 204 and those from 400 to 599", self.pattern.source());
        }
        self
    }

    /// How large the body may be: 64 KiB without this, and at most 4 MiB ([`PROGRAM_BODY_LIMIT_MAX`]). A larger one gets 413.
    pub fn body_limit(mut self, limit: BodyLimit) -> Self {
        assert!(
            limit <= PROGRAM_BODY_LIMIT_MAX,
            "ProgramApi::body_limit at {} is over 4 MiB: the body is held in memory as a whole",
            self.pattern.source()
        );
        self.body_limit = limit;
        self
    }

    /// A limit at the entrance, as [`crate::Api::limit`]. It is applied after the caller is let in and before the body is
    /// read. A client is a token (at [`Callers::anyone`], the connecting IP).
    pub fn limit(mut self, limit: Limit) -> Self {
        self.limits.push(limit);
        self
    }
}

/// Why a request header cannot be declared, if it cannot.
fn header_refusal(name: &str) -> Option<String> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&c))
    {
        return Some(format!("{name:?} is not the name of a header"));
    }
    let lower = name.to_ascii_lowercase();
    let credential = matches!(
        lower.as_str(),
        "authorization" | "proxy-authorization" | "cookie"
    ) || lower.starts_with("cf-access-");
    credential.then(|| format!("{name} carries a credential, which the handler does not receive (who may call the route is said with Callers)"))
}

/// Whether a route may declare this status code. No redirect: a program that follows one would send the body elsewhere.
fn status_ok(status: u16) -> bool {
    matches!(status, 200 | 201 | 202 | 204 | 400..=599)
}

/// Why this answer is not sent, if it is not: a mistake in the site, for the log.
fn answer_mistake(answer: &Answer, declared: &[u16]) -> Option<String> {
    if !declared.contains(&answer.status) {
        return Some(format!(
            "the handler answered {}, which the route does not declare (ProgramApi::answers)",
            answer.status
        ));
    }
    match &answer.body {
        Some(_) if answer.status == 204 => {
            Some("the handler answered 204 with a body: a 204 has none (Answer::empty)".into())
        }
        Some(Err(e)) => Some(format!("the answer cannot be written as JSON: {e}")),
        _ => None,
    }
}

/// The value of a declared header. An error for one the route does not declare: a mistake in the site, not a request without it.
pub(crate) fn declared_header<'a>(
    headers: &'a ReadHeaders,
    name: &str,
) -> std::result::Result<Option<&'a str>, String> {
    match headers.iter().find(|(declared, _)| declared.eq_ignore_ascii_case(name)) {
        Some((_, value)) => Ok(value.as_deref()),
        None => Err(format!("the handler read the request header {name}, which the route does not declare (ProgramApi::reads_headers)")),
    }
}

/// Whether the request comes from a browser, or from a page: page JS cannot add or remove `Sec-Fetch-Site`. `Origin` is
/// looked at too, for a browser that sends no `Sec-Fetch-Site`; a program may send the site's own.
fn from_browser(sec_fetch_site: Option<&str>, origin: Option<&str>, self_origin: &str) -> bool {
    sec_fetch_site.is_some() || origin.is_some_and(|o| !o.trim().eq_ignore_ascii_case(self_origin))
}

/// Whether the token is one of these secrets. The first is required, so a new one that was forgotten is not hidden by the
/// old one that still works (as for a webhook).
fn is_one_of(
    env: &Env,
    names: &[&'static str],
    token: Option<&BearerToken>,
) -> std::result::Result<bool, Reject> {
    let secrets = names
        .iter()
        .map(|name| env.secret(name).ok().map(|s| s.to_string()));
    matches_secret(secrets, token).ok_or_else(|| {
        Reject::Internal(worker::Error::RustError(format!(
            "the secret {} of Callers::bearer is not configured",
            names[0]
        )))
    })
}

/// `None` when the first secret is not there or is empty, whatever the request sent.
fn matches_secret(
    secrets: impl Iterator<Item = Option<String>>,
    token: Option<&BearerToken>,
) -> Option<bool> {
    let mut secrets = secrets.map(|secret| secret.filter(|s| !s.is_empty()));
    let first = secrets.next()??;
    let Some(token) = token else {
        return Some(false);
    };
    Some(
        secrets
            .flatten()
            .fold(token.is(&first), |right, secret| right | token.is(&secret)),
    )
}

/// A status code without a body, with the headers every answer of the Gate has.
fn bare(status: u16) -> Result<Response> {
    Ok(Response::empty()?
        .with_status(status)
        .with_headers(crate::runtime::write_headers()?))
}

/// A refusal of Hermet's, without its text: `Retry-After` stays.
fn without_text(refused: Response) -> Result<Response> {
    let res = bare(refused.status_code())?;
    if let Some(seconds) = refused.headers().get("retry-after")? {
        res.headers().set("retry-after", &seconds)?;
    }
    Ok(res)
}

/// 401, which names the scheme (RFC 6750). `sent`: whether the request had a token, so that it is the token that is wrong.
fn unauthorized(sent: bool) -> Result<Response> {
    let res = bare(401)?;
    res.headers().set(
        "www-authenticate",
        if sent {
            r#"Bearer realm="api", error="invalid_token""#
        } else {
            r#"Bearer realm="api""#
        },
    )?;
    Ok(res)
}

fn rejected(path: &str, reject: Reject) -> Result<Response> {
    match reject {
        Reject::Login => unauthorized(true),
        reject => without_text(crate::runtime::reject_response(path, reject)?),
    }
}

async fn run(api: &ProgramApi, call: ServiceCall) -> Result<Response> {
    let ServiceCall {
        mut req,
        env,
        deps,
        self_origin,
        allow,
    } = call;
    let path = api.pattern.source();
    let path = path.as_str();
    if req.method() != Method::Post {
        let res = bare(405)?;
        res.headers().set("allow", allow)?;
        return Ok(res);
    }
    let headers: Headers = req.headers().clone();
    let (site, origin) = (headers.get("sec-fetch-site")?, headers.get("origin")?);
    if from_browser(site.as_deref(), origin.as_deref(), &self_origin) {
        console_warn!("program API {path}: browser request refused (sec-fetch-site={site:?} origin={origin:?})");
        return bare(403);
    }
    // Who calls, before anything about the body is looked at. A token is not logged, right or wrong
    let authorization = if api.asks_token {
        headers.get("authorization")?
    } else {
        None
    };
    let token = authorization.as_deref().and_then(BearerToken::from_header);
    // One token is one client. The key of a count holds its hash and not the token
    let client = token.as_ref().map(|t| format!("token:{}", t.sha256()));
    let admitted = match (api.admit)(deps.bindings().clone(), token).await {
        Ok(Some(admitted)) => admitted,
        Ok(None) => return unauthorized(authorization.is_some()),
        Err(reject) => return rejected(path, reject),
    };
    let limit = api.body_limit.bytes();
    if headers
        .get("content-length")?
        .and_then(|v| v.parse::<usize>().ok())
        .is_some_and(|n| n > limit)
    {
        return bare(413);
    }
    let content_type = headers
        .get("content-type")?
        .unwrap_or_default()
        .to_ascii_lowercase();
    if content_type.split(';').next().map(str::trim) != Some("application/json") {
        return bare(415);
    }
    let ip = if crate::runtime::limits_by_client(&api.limits) {
        headers.get("cf-connecting-ip")?
    } else {
        None
    };
    if let Some(refused) = crate::runtime::refuse_by_limit(
        &env,
        "POST",
        path,
        &api.limits,
        client.as_deref(),
        ip.as_deref(),
    )
    .await?
    {
        return without_text(refused);
    }
    let mut read = ReadHeaders::with_capacity(api.headers.len());
    for name in &api.headers {
        read.push((name, headers.get(name)?));
    }
    let Some(body) = crate::runtime::read_limited(&mut req, limit).await? else {
        return bare(413);
    };
    let answer = match admitted(deps, read, ApiBody::of(body)).await {
        Ok(answer) => answer,
        Err(reject) => return rejected(path, reject),
    };
    if let Some(why) = answer_mistake(&answer, &api.statuses) {
        console_error!("program API {path}: {why}");
        return bare(500);
    }
    let Some(Ok(json)) = answer.body else {
        return if answer.status == 401 {
            unauthorized(true)
        } else {
            bare(answer.status)
        };
    };
    let headers = crate::runtime::write_headers()?;
    headers.set("content-type", "application/json")?;
    if answer.status == 401 {
        headers.set(
            "www-authenticate",
            r#"Bearer realm="api", error="invalid_token""#,
        )?;
    }
    Ok(Response::ok(json)?
        .with_status(answer.status)
        .with_headers(headers))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_secret_is_needed_whatever_was_sent() {
        let sent = BearerToken("old".into());
        let answer = |secrets: &[Option<&str>], token| {
            matches_secret(secrets.iter().map(|s| s.map(String::from)), token)
        };
        for first in [None, Some("")] {
            assert_eq!(answer(&[first, Some("old")], None), None);
            assert_eq!(answer(&[first, Some("old")], Some(&sent)), None);
        }
        assert_eq!(answer(&[Some("new"), Some("old")], None), Some(false));
        assert_eq!(answer(&[Some("new"), Some("old")], Some(&sent)), Some(true));
        assert_eq!(answer(&[Some("new"), None], Some(&sent)), Some(false));
        assert_eq!(answer(&[Some("new"), Some("")], Some(&sent)), Some(false));
    }

    #[test]
    fn the_token_of_an_authorization_header() {
        let token = |h: &str| BearerToken::from_header(h).map(|t| t.as_str().to_string());
        for (header, want) in [
            ("Bearer abc", "abc"),
            ("bearer  a.b_c-d~e+f/g==", "a.b_c-d~e+f/g=="),
            (" BEARER x ", "x"),
        ] {
            assert_eq!(token(header).as_deref(), Some(want), "{header:?}");
        }
        // Nothing, another scheme, two tokens, two headers joined, characters that no token has
        for bad in [
            "",
            "Bearer",
            "Bearer ",
            "Bearer =",
            "abc",
            "Basic abc",
            "Bearer a b",
            "Bearer a, Bearer b",
            "Bearer a=b",
            "Bearer\tabc",
            "Bearer あ",
            "Bearerabc",
        ] {
            assert_eq!(token(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_token_is_compared_and_not_printed() {
        let token = BearerToken::from_header("Bearer s3cret").unwrap();
        assert!(token.is("s3cret"));
        for other in ["", "s3cre", "s3cret2", "S3cret"] {
            assert!(!token.is(other), "{other:?}");
        }
        assert_eq!(format!("{token:?}"), "BearerToken(not shown)");
        assert_eq!(
            BearerToken("abc".into()).sha256(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn a_header_with_a_credential_is_not_declared() {
        for ok in [
            "x-request-id",
            "MCP-Protocol-Version",
            "idempotency-key",
            "cf-connecting-ip",
            "accept",
        ] {
            assert_eq!(header_refusal(ok), None, "{ok}");
        }
        for bad in [
            "Authorization",
            "proxy-authorization",
            "cookie",
            "Cookie",
            "cf-access-jwt-assertion",
            "CF-Access-Client-Secret",
        ] {
            assert!(header_refusal(bad).unwrap().contains("credential"), "{bad}");
        }
        for bad in ["", "x request", "x:y", "あ"] {
            assert!(
                header_refusal(bad).unwrap().contains("not the name"),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn a_header_that_is_not_declared_is_an_error_and_an_absent_one_is_not() {
        let headers: ReadHeaders = vec![("X-Request-Id", Some("r1".into())), ("mcp-method", None)];
        assert_eq!(declared_header(&headers, "x-request-id"), Ok(Some("r1")));
        assert_eq!(declared_header(&headers, "Mcp-Method"), Ok(None));
        assert!(declared_header(&headers, "accept")
            .unwrap_err()
            .contains("does not declare"));
    }

    #[test]
    fn a_browser_is_told_from_a_program() {
        let own = "https://site.example";
        assert!(!from_browser(None, None, own));
        assert!(!from_browser(None, Some("https://SITE.example"), own));
        // Whatever Sec-Fetch-Site says: a page of the site itself has Api::post
        for site in ["same-origin", "none", "cross-site", ""] {
            assert!(from_browser(Some(site), None, own), "{site:?}");
        }
        for origin in ["https://other.example", "null", "http://site.example", ""] {
            assert!(from_browser(None, Some(origin), own), "{origin:?}");
        }
    }

    #[test]
    fn an_answer_is_one_the_route_declares() {
        let why = |answer: Answer, declared: &[u16]| answer_mistake(&answer, declared);
        assert_eq!(why(Answer::json(200, "ok"), &[200]), None);
        assert_eq!(why(Answer::empty(202), &[200, 202]), None);
        assert_eq!(why(Answer::empty(204), &[204]), None);
        assert!(why(Answer::empty(202), &[200]).unwrap().contains("202"));
        assert!(why(Answer::json(204, "x"), &[204])
            .unwrap()
            .contains("204 has none"));
        // A map whose keys are not text has no JSON
        let no_json = std::collections::BTreeMap::from([((1, 2), 3)]);
        assert!(why(Answer::json(200, &no_json), &[200])
            .unwrap()
            .contains("JSON"));
    }

    fn api() -> ProgramApi {
        ProgramApi::at("/api/x", Callers::anyone(), |_ctx, _body| async {
            Ok(Answer::empty(200))
        })
    }

    #[test]
    fn what_a_route_may_declare() {
        assert_eq!(
            api()
                .answers([200, 201, 202, 204, 400, 401, 404, 429, 500, 599])
                .statuses
                .len(),
            10
        );
        assert_eq!(
            (api().statuses, api().body_limit),
            (vec![200], BodyLimit::kib(64))
        );
        assert_eq!(
            api().body_limit(BodyLimit::mib(4)).body_limit.bytes(),
            4 * 1024 * 1024
        );
        let stops =
            |f: fn(ProgramApi) -> ProgramApi| std::panic::catch_unwind(move || f(api())).is_err();
        for (name, declare) in [
            (
                "no status",
                (|a| a.answers([])) as fn(ProgramApi) -> ProgramApi,
            ),
            ("a redirect", |a| a.answers([302])),
            ("no change", |a| a.answers([304])),
            ("a part", |a| a.answers([206])),
            ("not a status", |a| a.answers([600])),
            ("a credential", |a| a.reads_headers(["authorization"])),
            ("a large body", |a| a.body_limit(BodyLimit::kib(4097))),
        ] {
            assert!(stops(declare), "{name}");
        }
        assert!(std::panic::catch_unwind(|| Callers::anyone().or("X")).is_err());
        assert!(std::panic::catch_unwind(|| BodyLimit::kib(0)).is_err());
        assert!(std::panic::catch_unwind(|| ProgramApi::at(
            "/api/{id}",
            Callers::anyone(),
            |_ctx, _body| async { Ok(Answer::empty(200)) }
        ))
        .is_err());
    }
}
