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

use std::{
    collections::{BTreeMap, BTreeSet},
    convert::Infallible,
    sync::{Condvar, Mutex},
};

use crate::{
    api::{Api, Body, Reply},
    concurrency::run_bounded,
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
    reply.status == 401 || (reply.status == 403 && reply.codes().iter().any(|code| [REFUSED, UNAUTHORIZED].contains(code)))
}

/// `why`, with the permission the call takes when the token was refused.
pub(crate) fn described(reply: &Reply, permission: &str) -> String {
    if refused(reply) { format!("{}. This takes the token permission {permission}", reply.describe()) } else { reply.describe() }
}

/// What the token may do with the Worker, as far as a read tells.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Worker {
    Exists,
    /// The account has no Worker of the name yet
    New,
    /// The read failed for a reason that is not the token's
    Unknown,
}

/// Reads the Worker's workers.dev setting with the token. `Err`: the token cannot deploy the Worker, and why.
pub(crate) fn worker(api: &Api, name: &str) -> Result<Worker, String> {
    let Ok(reply) = api.call("GET", &format!("/workers/scripts/{name}/subdomain"), &[], Body::None) else { return Ok(Worker::Unknown) };
    if reply.ok() {
        return Ok(Worker::Exists);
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
    let answers = [api.call_root("/user/tokens/verify"), api.call("GET", "/tokens/verify", &[], Body::None)];
    for reply in answers.iter().flatten().filter(|reply| reply.ok()) {
        match reply.result().and_then(|r| r.get("status")).and_then(Json::str) {
            Some("active") => return Token::Active,
            Some("disabled") => return Token::Status("disabled"),
            Some("expired") => return Token::Status("expired"),
            _ => return Token::Unknown,
        }
    }
    let turned_away = |answer: &Result<Reply, String>| answer.as_ref().is_ok_and(|reply| [400, 401, 403].contains(&reply.status));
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
#[cfg(test)]
pub(crate) fn zones(api: &Api, hosts: &[String]) -> Vec<String> {
    zones_with(api, hosts, &Zones::default())
}

/// Same as [`zones`], sharing a thread-safe [`Zones`] cache with other preflight checks.
pub(crate) fn zones_with(api: &Api, hosts: &[String], zones: &Zones) -> Vec<String> {
    const NEEDED: &str = "Adding a custom domain takes the permission Workers Routes: Edit on its zone";
    if hosts.is_empty() {
        return Vec::new();
    }
    let mut seen_hosts: BTreeSet<&str> = BTreeSet::new();
    let unique_hosts: Vec<&str> = hosts.iter().map(String::as_str).filter(|host| seen_hosts.insert(*host)).collect();
    let found = run_bounded(&unique_hosts, |&host| Ok::<_, Infallible>(zones.of(api, host))).unwrap();
    let resolved: BTreeMap<&str, Option<(String, String)>> = unique_hosts.into_iter().zip(found).collect();

    let mut seen_zones: BTreeSet<String> = BTreeSet::new();
    let mut unique_zones: Vec<(String, String)> = Vec::new();
    for host in hosts {
        if let Some((zone, id)) = resolved.get(host.as_str()).and_then(Option::as_ref) {
            if seen_zones.insert(zone.clone()) {
                unique_zones.push((zone.clone(), id.clone()));
            }
        }
    }
    let probed = run_bounded(&unique_zones, |(zone, id)| {
        let line = match api.call_root(&format!("/zones/{id}/workers/routes")) {
            Ok(reply) if reply.ok() => None,
            Ok(reply) if refused(&reply) => Some(format!("the token cannot read the Workers routes of the zone {zone}, so the step \"custom domains\" may fail. {NEEDED}")),
            _ => Some(format!("whether the token may add a domain in the zone {zone} could not be read. {NEEDED}")),
        };
        Ok::<_, Infallible>(line)
    })
    .unwrap();
    let warnings: BTreeMap<String, Option<String>> = unique_zones.into_iter().map(|(zone, _)| zone).zip(probed).collect();

    let mut checked: BTreeSet<String> = BTreeSet::new();
    let mut lines = Vec::new();
    for host in hosts {
        let Some((zone, _)) = resolved.get(host.as_str()).and_then(Option::as_ref) else {
            lines.push(format!("the token does not show the zone of {host}, so whether it may add this domain is not known. {NEEDED}"));
            continue;
        };
        if checked.insert(zone.clone()) {
            if let Some(Some(line)) = warnings.get(zone) {
                lines.push(line.clone());
            }
        }
    }
    lines
}

enum ZoneEntry {
    InFlight,
    Ready(Option<String>),
}

/// Cleans up an [`ZoneEntry::InFlight`] marker if a lookup panics, so waiting threads never hang.
struct InFlightGuard<'a> {
    zones: &'a Zones,
    name: Option<String>,
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        if let Some(name) = self.name.take() {
            let mut entries = self.zones.entries.lock().unwrap_or_else(|e| e.into_inner());
            if matches!(entries.get(&name), Some(ZoneEntry::InFlight)) {
                entries.remove(&name);
            }
            drop(entries);
            self.zones.ready.notify_all();
        }
    }
}

/// The zones asked for by name, each once across concurrent threads.
#[derive(Default)]
pub(crate) struct Zones {
    entries: Mutex<BTreeMap<String, ZoneEntry>>,
    ready: Condvar,
}

impl Zones {
    /// The name and the ID of the zone `host` is in, if the token shows it: the zone of a.b.example.com is that name or
    /// one of its parents, the longest first; a last label is no zone.
    pub(crate) fn of(&self, api: &Api, host: &str) -> Option<(String, String)> {
        let labels: Vec<&str> = host.split('.').collect();
        (0..labels.len().saturating_sub(1)).map(|i| labels[i..].join(".")).find_map(|name| {
            let id = self.lookup(api, &name)?;
            Some((name, id))
        })
    }

    fn lookup(&self, api: &Api, name: &str) -> Option<String> {
        {
            let mut entries = self.entries.lock().unwrap();
            loop {
                match entries.get(name) {
                    Some(ZoneEntry::Ready(id)) => return id.clone(),
                    Some(ZoneEntry::InFlight) => {
                        entries = self.ready.wait(entries).unwrap();
                    }
                    None => {
                        entries.insert(name.to_string(), ZoneEntry::InFlight);
                        break;
                    }
                }
            }
        }
        let mut guard = InFlightGuard { zones: self, name: Some(name.to_string()) };
        let id = zone_id(api, name);
        let mut entries = self.entries.lock().unwrap();
        guard.name = None;
        entries.insert(name.to_string(), ZoneEntry::Ready(id.clone()));
        drop(entries);
        self.ready.notify_all();
        id
    }
}

/// The ID of the zone of exactly this name, if the token shows it.
fn zone_id(api: &Api, name: &str) -> Option<String> {
    // The name goes into the address: a host name, and nothing that means something else there
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.') {
        return None;
    }
    let reply = api.call_root(&format!("/zones?name={name}&account.id={}", api.account)).ok().filter(Reply::ok)?;
    let zones = reply.result().map(Json::list).unwrap_or_default();
    let zone = zones.iter().find(|zone| zone.get("name").and_then(Json::str) == Some(name))?;
    zone.get("id").and_then(Json::str).filter(|id| crate::api::account_id_ok(id)).map(str::to_string)
}
