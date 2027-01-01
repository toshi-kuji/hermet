//! What `hermet deploy` can tell about the Cloudflare token before it writes anything (Issue #103).
//!
//! Every call here reads. A token that may read and not write passes them all, so a passed check is not a promise that
//! the deploy goes through. The other way round it is firm: the deploy is stopped only for a refusal that one of its
//! own writes would meet as well, so that no token a deploy works with today is turned away. What cannot be told is
//! said and does not stop the deploy.
//!
//! Which permission a call takes is from Cloudflare's documentation (the API's description and "Workers roles and
//! permissions"; read on 2026-12-30):
//! - `GET …/scripts/<name>/subdomain` is open to every permission that may upload the Worker, set its cron triggers and
//!   change its workers.dev setting, so a token refused here cannot do any of them.
//! - A binding to D1, KV, R2 or a queue takes no permission on the storage: it is not looked at.
//! - Adding a custom domain takes Workers Routes (Edit) on the domain's zone; leaving the domains as they are does not.
//!
//! Seen on Cloudflare the same day: the read of a Worker that does not exist answers 404 with 10007, and one in an
//! account the token cannot use 403 with 10000. Tokens of limited permissions were not tried.

use std::collections::BTreeMap;

use hermet_build::target::Addresses;

use crate::{
    api::{Api, Body, Reply},
    json::Json,
};

/// The code of the API error for a Worker that does not exist (seen on Cloudflare 2026-12-13, for the list of its secrets).
pub(crate) const NO_SUCH_WORKER: i64 = 10007;
/// The code for a token without the permission a call takes ("Authentication error").
pub(crate) const REFUSED: i64 = 10000;
/// The code for a resource the token may not use ("Unauthorized to access requested resource").
const UNAUTHORIZED: i64 = 9109;

/// The permission that uploads a Worker, as the dashboard names it.
pub(crate) const WORKERS_EDIT: &str = "Workers Scripts: Edit";

/// Whether an answer says that the token may not make the call. A status of 403 alone does not: other things answer it too.
pub(crate) fn refused(reply: &Reply) -> bool {
    reply.status == 401
        || (reply.status == 403
            && reply
                .codes()
                .iter()
                .any(|code| [REFUSED, UNAUTHORIZED].contains(code)))
}

/// `why`, with the permission the call takes when the token was refused.
pub(crate) fn described(reply: &Reply, permission: &str) -> String {
    if refused(reply) {
        format!(
            "{}. This takes the token permission {permission}",
            reply.describe()
        )
    } else {
        reply.describe()
    }
}

/// What the token may do with the Worker, as far as a read tells.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Worker {
    /// With the setting that was read, or `None` when the answer did not have it in the expected form
    Exists(Option<Addresses>),
    /// The account has no Worker of the name yet
    New,
    /// The read failed for a reason that is not the token's
    Unknown,
}

/// Reads the Worker's workers.dev setting with the token. `Err`: the token cannot deploy the Worker, and why.
pub(crate) fn worker(api: &Api, name: &str) -> Result<Worker, String> {
    let Ok(reply) = api.call(
        "GET",
        &format!("/workers/scripts/{name}/subdomain"),
        &[],
        Body::None,
    ) else {
        return Ok(Worker::Unknown);
    };
    if reply.ok() {
        let on = |key| match reply.result().and_then(|r| r.get(key)) {
            Some(Json::Bool(on)) => Some(*on),
            _ => None,
        };
        return Ok(Worker::Exists(
            on("enabled")
                .zip(on("previews_enabled"))
                .map(|(workers_dev, preview_urls)| Addresses {
                    workers_dev,
                    preview_urls,
                }),
        ));
    }
    if reply.codes().contains(&NO_SUCH_WORKER) {
        return Ok(Worker::New);
    }
    // 400: how a token that is not in the form of one can be answered
    if !refused(&reply) && reply.status != 400 {
        return Ok(Worker::Unknown);
    }
    match verify(api) {
        Token::NotAccepted => Err(format!("Cloudflare does not accept the token ({}). It is mistyped, deleted or expired: make a new one in the Cloudflare dashboard", reply.describe())),
        Token::Status(status) => Err(format!("the token is {status}, not active ({}). Check it in the Cloudflare dashboard", reply.describe())),
        Token::Active | Token::Unknown if refused(&reply) => Err(format!(
            "it cannot use the Worker {name} in the account {} ({}). The upload, the cron triggers and the workers.dev settings take the permission Workers Scripts: Edit on this account. Check the token's permissions and that the account is the one meant. A token for chosen Workers only cannot make a new Worker",
            api.account,
            reply.describe()
        )),
        Token::Active | Token::Unknown => Ok(Worker::Unknown),
    }
}

enum Token {
    Active,
    /// `disabled` or `expired`
    Status(&'static str),
    /// Neither a user's token nor one of the account
    NotAccepted,
    Unknown,
}

/// Asks Cloudflare about the token itself: a user's token at one address, a token of the account at another. Asked only
/// once a call was refused, to say which of the two is wrong, the token or its permissions.
fn verify(api: &Api) -> Token {
    let answers = [
        api.call_root("/user/tokens/verify"),
        api.call("GET", "/tokens/verify", &[], Body::None),
    ];
    for reply in answers.iter().flatten().filter(|reply| reply.ok()) {
        match reply
            .result()
            .and_then(|r| r.get("status"))
            .and_then(Json::str)
        {
            Some("active") => return Token::Active,
            Some("disabled") => return Token::Status("disabled"),
            Some("expired") => return Token::Status("expired"),
            _ => return Token::Unknown,
        }
    }
    let turned_away = |answer: &Result<Reply, String>| {
        answer
            .as_ref()
            .is_ok_and(|reply| [400, 401, 403].contains(&reply.status))
    };
    if !answers.iter().all(turned_away) {
        return Token::Unknown;
    }
    // A token of another account is turned away at both, as an invalid one is (seen on Cloudflare 2026-12-30). It can
    // still list its own account
    match api.call_root("/accounts") {
        Ok(reply) if reply.ok() => Token::Active,
        answer if turned_away(&answer) => Token::NotAccepted,
        _ => Token::Unknown,
    }
}

/// What to say about the token and the zones of the domains a deploy adds, one line per zone or per domain whose zone
/// the token does not see. Empty when it may read the Workers routes of every zone. Never a reason to stop.
pub(crate) fn zones(api: &Api, hosts: &[String]) -> Vec<String> {
    const NEEDED: &str =
        "Adding a custom domain takes the permission Workers Routes: Edit on its zone";
    let mut zones = Zones::default();
    let mut checked: Vec<String> = Vec::new();
    let mut lines = Vec::new();
    for host in hosts {
        let Some((zone, id)) = zones.of(api, host) else {
            lines.push(format!("the token does not show the zone of {host}, so whether it may add this domain is not known. {NEEDED}"));
            continue;
        };
        if checked.contains(&zone) {
            continue;
        }
        match api.call_root(&format!("/zones/{id}/workers/routes")) {
            Ok(reply) if reply.ok() => {}
            Ok(reply) if refused(&reply) => lines.push(format!("the token cannot read the Workers routes of the zone {zone}, so the step \"custom domains\" may fail. {NEEDED}")),
            _ => lines.push(format!("whether the token may add a domain in the zone {zone} could not be read. {NEEDED}")),
        }
        checked.push(zone);
    }
    lines
}

/// The zones asked for by name, each once.
#[derive(Default)]
pub(crate) struct Zones(BTreeMap<String, Option<String>>);

impl Zones {
    /// The name and the ID of the zone `host` is in, if the token shows it: the zone of a.b.example.com is that name or
    /// one of its parents, the longest first; a last label is no zone.
    pub(crate) fn of(&mut self, api: &Api, host: &str) -> Option<(String, String)> {
        let labels: Vec<&str> = host.split('.').collect();
        (0..labels.len().saturating_sub(1))
            .map(|i| labels[i..].join("."))
            .find_map(|name| {
                let id = self
                    .0
                    .entry(name.clone())
                    .or_insert_with(|| zone_id(api, &name))
                    .clone()?;
                Some((name, id))
            })
    }
}

/// The ID of the zone of exactly this name, if the token shows it.
fn zone_id(api: &Api, name: &str) -> Option<String> {
    // The name goes into the address: a host name, and nothing that means something else there
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
    {
        return None;
    }
    let reply = api
        .call_root(&format!("/zones?name={name}&account.id={}", api.account))
        .ok()
        .filter(Reply::ok)?;
    let zones = reply.result().map(Json::list).unwrap_or_default();
    let zone = zones
        .iter()
        .find(|zone| zone.get("name").and_then(Json::str) == Some(name))?;
    zone.get("id")
        .and_then(Json::str)
        .filter(|id| crate::api::account_id_ok(id))
        .map(str::to_string)
}
