//! The Worker's custom domains: what `Worker::domains`, `Worker::preview_domain` and `Worker::preview_domain_detached`
//! ask for, beside what Cloudflare has.
//!
//! A custom domain serves production, Cloudflare's Worker Previews, or both. What `cloudflare.rs` does not speak of stays as
//! it is, and the deploy stops where keeping it is not possible without a guess.
//!
//! The change is asked for first, as Wrangler does (`domains/changeset`, a call that writes nothing). Then each domain is
//! added or removed by itself. Wrangler sends the whole list instead (`domains/records`), which takes off every domain
//! that is not in it, also one that was attached in the dashboard after the change was asked for.

use hermet_build::{diag::json_string, target::Resolved, CONFIG_RS};

use crate::{
    access,
    api::{Api, Body, Reply},
    deploy::run_bounded,
    json::Json,
};

const PERMISSION: &str = "Workers Scripts: Edit on the account, and Workers Routes: Edit on the zone of each domain that is added or removed";

/// What a mode says about the Worker's custom domains.
#[derive(Debug, Default)]
pub(crate) struct Wanted {
    /// `Worker::domains`
    pub(crate) production: Vec<String>,
    /// `Worker::preview_domain`
    pub(crate) preview: Option<String>,
    /// `Worker::preview_domain_detached`
    pub(crate) detached: Vec<String>,
}

impl Wanted {
    /// `None` when the mode says nothing: the domains are then neither read nor changed.
    pub(crate) fn of(me: &Resolved) -> Option<Self> {
        let wanted = Wanted {
            production: me.domains(),
            preview: me.preview_domain.clone(),
            detached: me.preview_domains_detached.clone(),
        };
        (!wanted.hosts().is_empty() || !wanted.detached.is_empty()).then_some(wanted)
    }

    /// The domains the Worker is to have.
    pub(crate) fn hosts(&self) -> Vec<String> {
        self.production
            .iter()
            .chain(&self.preview)
            .cloned()
            .collect()
    }

    /// The same as the changeset API takes them. A domain is for production alone when nothing else is said.
    fn json(&self) -> String {
        let production = self
            .production
            .iter()
            .map(|host| format!("{{\"hostname\":{}}}", json_string(host)));
        let preview = self.preview.iter().map(|host| {
            format!(
                "{{\"hostname\":{},\"enabled\":false,\"previews_enabled\":true}}",
                json_string(host)
            )
        });
        format!(
            "[{}]",
            production.chain(preview).collect::<Vec<_>>().join(",")
        )
    }
}

/// What a custom domain serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Serves {
    production: bool,
    previews: bool,
}

const PRODUCTION: Serves = Serves {
    production: true,
    previews: false,
};
const PREVIEWS: Serves = Serves {
    production: false,
    previews: true,
};
const BOTH: Serves = Serves {
    production: true,
    previews: true,
};

#[cfg(test)]
impl Removal {
    pub(crate) fn of_production(id: &str, host: &str) -> Self {
        Removal {
            id: id.to_string(),
            host: host.to_string(),
            serves: PRODUCTION,
        }
    }
}

impl Serves {
    /// `None` when Cloudflare did not say, or said that it serves neither.
    fn of(domain: &Json) -> Option<Self> {
        let on = |key| match domain.get(key) {
            Some(Json::Bool(on)) => Some(*on),
            _ => None,
        };
        let serves = Serves {
            production: on("enabled")?,
            previews: on("previews_enabled")?,
        };
        (serves.production || serves.previews).then_some(serves)
    }
}

/// A domain to remove, and what it served when that was decided.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Removal {
    id: String,
    host: String,
    serves: Serves,
}

/// What a deploy does to the domains, and what it leaves.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Plan {
    /// Not attached yet
    pub(crate) add: Vec<String>,
    pub(crate) remove: Vec<Removal>,
    /// The domains for Previews alone that the mode does not name
    kept: Vec<String>,
    /// The domains to detach that are not attached
    gone: Vec<String>,
}

/// What a deploy did to the domains.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Changes {
    /// Production domains that are not in `Worker::domains`
    pub(crate) removed: Vec<String>,
    /// The ones of `Worker::preview_domain_detached`
    pub(crate) detached: Vec<String>,
    pub(crate) kept: Vec<String>,
    pub(crate) gone: Vec<String>,
    /// To be removed by the mode, and left: they were not there, or served something else, when the deploy started
    pub(crate) late: Vec<String>,
}

impl Changes {
    /// The domains that are gone now, also when a later step fails: the next deploy no longer sees that they were there.
    pub(crate) fn removed_lines(&self) -> Vec<String> {
        [
            ("not in Worker::domains", &self.removed),
            ("Worker::preview_domain_detached", &self.detached),
        ]
        .iter()
        .filter(|(_, hosts)| !hosts.is_empty())
        .map(|(why, hosts)| format!("domains removed ({why}): {}", hosts.join(", ")))
        .collect()
    }

    /// What to say of the domains when the deploy fails: what is gone, and what the next run of the command would remove.
    pub(crate) fn failure_lines(&self) -> Vec<String> {
        let mut lines = self.removed_lines();
        if !self.late.is_empty() {
            lines.push(late_line(&self.late));
        }
        lines
    }
}

/// What to say about domains for Previews alone that the mode does not name.
pub(crate) fn kept_line(hosts: &[String]) -> String {
    format!(
        "domains for Previews left as they are (this Worker's, not in {CONFIG_RS}): {}. To remove one, write Worker::preview_domain_detached(\"…\")",
        hosts.join(", ")
    )
}

/// What to say about the domains that came while the deploy ran.
pub(crate) fn late_line(hosts: &[String]) -> String {
    format!(
        "domains left as they are (attached or changed at Cloudflare while the deploy ran): {}. The next deploy removes them. To keep one, name it in {CONFIG_RS} for what it serves",
        hosts.join(", ")
    )
}

/// An answer that is taken, or why not.
fn sent(answer: Result<Reply, String>) -> Result<Reply, String> {
    match answer {
        Ok(reply) if reply.ok() => Ok(reply),
        Ok(reply) => Err(access::described(&reply, PERMISSION)),
        Err(why) => Err(why),
    }
}

fn text<'a>(domain: &'a Json, key: &str) -> Option<&'a str> {
    domain.get(key).and_then(Json::str)
}

fn host(domain: &Json) -> String {
    text(domain, "hostname")
        .unwrap_or("(a domain Cloudflare did not name)")
        .to_string()
}

/// The ID of a domain, when it can go into an address.
fn id(domain: &Json) -> Option<&str> {
    text(domain, "id")
        .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

/// Asks Cloudflare what the mode's domains change, and stops where a domain would have to be taken from another Worker, or
/// where what to do with one of this Worker's is not known. Writes nothing.
pub(crate) fn plan(api: &Api, name: &str, wanted: &Wanted) -> Result<Plan, String> {
    let mut plan = Plan::default();
    read_plan(api, name, wanted, &mut plan)?;
    Ok(plan)
}

/// Fills in the plan. On `Err`, it has what was known by then: the domains to remove are read from the first answer.
fn read_plan(api: &Api, name: &str, wanted: &Wanted, plan: &mut Plan) -> Result<(), String> {
    let reply = sent(api.call(
        "POST",
        &format!("/workers/scripts/{name}/domains/changeset?replace_state=true"),
        &[],
        Body::Json(&wanted.json()),
    ))?;
    // An answer that is not the plan (no result, or a list missing from it) stops here: it is not read as "nothing to change"
    let Some(result) = reply.result().filter(|r| {
        ["added", "updated", "removed", "conflicting"]
            .iter()
            .all(|key| matches!(r.get(key), Some(Json::Arr(_))))
    }) else {
        return Err("Cloudflare's answer about the domains was not in the expected form (added, updated, removed, conflicting). No domain was changed".to_string());
    };
    let listed = |key: &str| result.get(key).map(Json::list).unwrap_or_default();
    plan.add = listed("added").into_iter().map(host).collect();
    let mut taken: Vec<String> = Vec::new();
    let mut unclear: Vec<String> = Vec::new();

    // The Worker's domains that the mode does not ask for
    for domain in listed("removed") {
        let host = host(domain);
        let detached = wanted.detached.contains(&host);
        // Without Worker::domains, nothing is said about production
        if !detached && wanted.production.is_empty() {
            if Serves::of(domain) == Some(PREVIEWS) {
                plan.kept.push(host);
            }
            continue;
        }
        match (Serves::of(domain), id(domain)) {
            (Some(PREVIEWS), _) if !detached => plan.kept.push(host),
            (Some(serves), Some(id)) if serves == if detached { PREVIEWS } else { PRODUCTION } => {
                plan.remove.push(Removal { id: id.to_string(), host, serves })
            }
            (None, _) | (_, None) => unclear.push(format!("Cloudflare did not say what the domain {host} serves (production, Previews or both), so whether to remove it is not known")),
            _ if detached => unclear.push(format!("{host} serves production, and Worker::preview_domain_detached removes a domain for Previews alone. Change what it serves in the Cloudflare dashboard")),
            _ => unclear.push(format!("{host} serves production and Previews, and is not in Worker::domains. Whether the Previews are to go too is not known. To keep it as it is, name it in Worker::domains. To end only production there, set it to Previews alone in the Cloudflare dashboard; to end both, remove it from the Worker there")),
        }
    }
    // Names that are a custom domain already, of this Worker or of another. Only an entry that says it is unchanged is
    // passed over. The plan names this Worker, the owner to be, and the settings to be: the record has those of now
    let to_check: Vec<&Json> = listed("updated")
        .into_iter()
        .filter(|d| d.get("modified") != Some(&Json::Bool(false)))
        .collect();
    let records = run_bounded(&to_check, |d| match id(d) {
        Some(id) => record(api, id).map(Some),
        None => Ok(None),
    })?;
    for (domain, now) in to_check.into_iter().zip(records) {
        let host = host(domain);
        let now = now.as_ref().and_then(Reply::result);
        match now.and_then(|r| text(r, "service")) {
            Some(owner) if owner == name => {
                unclear.extend(already(wanted, &host, now.and_then(Serves::of)))
            }
            Some(owner) => taken.push(of_another(&host, owner)),
            None => taken.push(format!(
                "{host} is a custom domain already, and Cloudflare did not say of which Worker"
            )),
        }
    }
    taken.extend(
        listed("conflicting")
            .into_iter()
            .map(|d| format!("{} has a DNS record of its own", host(d))),
    );

    // A name to detach that the Worker does not have: another Worker's, or no domain
    let has: Vec<String> = listed("removed").into_iter().map(host).collect();
    for host in wanted.detached.iter().filter(|h| !has.contains(h)) {
        match owner(api, host)? {
            None => plan.gone.push(host.clone()),
            Some(owner) => taken.push(of_another(host, &owner)),
        }
    }
    if !taken.is_empty() {
        return Err(not_free(&taken));
    }
    if !unclear.is_empty() {
        return Err(format!("{}. No domain was changed", unclear.join(". ")));
    }
    Ok(())
}

/// The Worker that has the domain, or `None` when there is no such domain.
fn owner(api: &Api, host: &str) -> Result<Option<String>, String> {
    let reply = sent(api.call(
        "GET",
        &format!("/workers/domains?hostname={host}"),
        &[],
        Body::None,
    ))?;
    let Some(Json::Arr(found)) = reply.result() else {
        return Err(format!("Cloudflare's answer about the domain {host} was not in the expected form (a list). No domain was changed"));
    };
    Ok(found
        .iter()
        .find(|d| text(d, "hostname") == Some(host))
        .map(|d| text(d, "service").unwrap_or("(not named)").to_string()))
}

/// For a Worker that does not exist yet, which Cloudflare makes no plan for: stops when a domain to detach is another
/// Worker's. Makes no call when the mode detaches none.
pub(crate) fn check_detached(api: &Api, name: &str, wanted: &Wanted) -> Result<(), String> {
    let mut taken = Vec::new();
    for host in &wanted.detached {
        if let Some(owner) = owner(api, host)?.filter(|owner| owner != name) {
            taken.push(of_another(host, &owner));
        }
    }
    if taken.is_empty() {
        Ok(())
    } else {
        Err(not_free(&taken))
    }
}

fn not_free(taken: &[String]) -> String {
    format!(
        "{}. No domain was changed. Free the name in the Cloudflare dashboard (remove it from that Worker, or delete the DNS record), or take it out of {CONFIG_RS}",
        taken.join("; ")
    )
}

fn of_another(host: &str, owner: &str) -> String {
    format!("{host} is a custom domain of the Worker {owner}")
}

/// A domain the mode names that is this Worker's already: what stands against leaving it as it is.
fn already(wanted: &Wanted, host: &str, serves: Option<Serves>) -> Option<String> {
    let preview = wanted.preview.as_deref() == Some(host);
    let why = match serves {
        None => "Cloudflare did not say what it serves now (production, Previews or both)",
        // For production: that it serves Previews too is a setting of the dashboard, and stays
        Some(PRODUCTION | BOTH) if !preview => return None,
        Some(_) if !preview => {
            "it serves Previews alone now, and Worker::domains names it for production"
        }
        Some(PREVIEWS) => return None,
        // Without Worker::domains, nothing is said about production, so it stays beside the Previews
        Some(BOTH) if wanted.production.is_empty() => return None,
        Some(_) => {
            "it serves production now, and Worker::preview_domain names it for Previews alone"
        }
    };
    Some(format!("{host} is this Worker's own custom domain: {why}. hermet deploy does not change what an attached domain serves. Change that in the Cloudflare dashboard, or name another host in {CONFIG_RS}"))
}

fn record(api: &Api, id: &str) -> Result<Reply, String> {
    sent(api.call("GET", &format!("/workers/domains/{id}"), &[], Body::None))
}

/// Adds and removes the domains. The plan is asked for again: the upload in between can take minutes.
///
/// A domain that another Worker has, and a host name with a DNS record of its own, are never taken over: no override is
/// sent, so Cloudflare itself refuses a name that was taken since the plan.
///
/// A domain is removed only if it was to be removed before the upload too (`planned`), and served the same then: one that
/// the owner attached in between stays. What it serves is read once more right before. Returns what was done, also when it
/// stops in the middle.
pub(crate) fn set(
    api: &Api,
    name: &str,
    wanted: &Wanted,
    planned: &[Removal],
) -> (Changes, Result<(), String>) {
    let mut changes = Changes::default();
    let mut plan = Plan::default();
    let planning = read_plan(api, name, wanted, &mut plan);
    let (to_remove, late): (Vec<Removal>, Vec<Removal>) =
        plan.remove.into_iter().partition(|r| planned.contains(r));
    (changes.kept, changes.gone) = (plan.kept, plan.gone);
    changes.late = late.into_iter().map(|r| r.host).collect();
    if let Err(why) = planning {
        return (changes, Err(why));
    }
    // Added first, so that a site that moves from one domain to another is not without one
    for (i, host) in plan.add.iter().enumerate() {
        let preview = wanted.preview.as_deref() == Some(host);
        let body = format!(
            "{{\"hostname\":{},\"service\":{},\"enabled\":{},\"previews_enabled\":{preview}}}",
            json_string(host),
            json_string(name),
            !preview
        );
        if let Err(why) = sent(api.call("PUT", "/workers/domains", &[], Body::Json(&body))) {
            let before = match &plan.add[..i] {
                [] => "No domain was changed".to_string(),
                added => format!("Attached before that: {}", added.join(", ")),
            };
            return (changes, Err(format!("{host}: {why}. {before}")));
        }
    }
    for Removal { id, host, serves } in to_remove {
        if let Err(why) = remove(api, name, &id, serves) {
            return (changes, Err(format!("{host}: {why}")));
        }
        if serves == PREVIEWS {
            changes.detached.push(host);
        } else {
            changes.removed.push(host);
        }
    }
    (changes, Ok(()))
}

fn remove(api: &Api, name: &str, id: &str, serves: Serves) -> Result<(), String> {
    let now = record(api, id)?;
    let same = now
        .result()
        .is_some_and(|d| text(d, "service") == Some(name) && Serves::of(d) == Some(serves));
    if !same {
        return Err("what it serves was changed at Cloudflare while the deploy ran, so it was left as it is. Deploy again".to_string());
    }
    let reply = api.call("DELETE", &format!("/workers/domains/{id}"), &[], Body::None)?;
    // Cloudflare answers a removal without a body
    if reply.ok() || ((200..300).contains(&reply.status) && reply.json.is_none()) {
        return Ok(());
    }
    Err(access::described(&reply, PERMISSION))
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        sync::{Arc, Mutex},
    };

    use super::*;

    /// A domain at the mock: its host name, its Worker, and what it serves
    #[derive(Debug, Clone, PartialEq)]
    struct Domain(&'static str, &'static str, Serves);

    /// A change that is made at the mock right before the call that begins with the text is answered
    type Meanwhile = (&'static str, fn(&mut Vec<Domain>));

    struct Cloudflare {
        api: Api,
        domains: Arc<Mutex<Vec<Domain>>>,
        calls: Arc<Mutex<Vec<String>>>,
    }

    /// The four calls on custom domains, as Cloudflare answers them (seen on 2027-01-01).
    fn cloudflare(domains: &[Domain], mut meanwhile: Option<Meanwhile>) -> Cloudflare {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let api = Api::for_test(
            format!("http://{}", listener.local_addr().unwrap()),
            "acc",
            "tok",
        );
        let domains = Arc::new(Mutex::new(domains.to_vec()));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let (state, log) = (Arc::clone(&domains), Arc::clone(&calls));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let (mut first, mut line, mut len) = (String::new(), String::new(), 0);
                reader.read_line(&mut first).unwrap();
                while reader.read_line(&mut line).unwrap() > 2 {
                    if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                        len = n.trim().parse().unwrap();
                    }
                    line.clear();
                }
                let mut body = vec![0; len];
                reader.read_exact(&mut body).unwrap();
                let (route, _) = first.rsplit_once(' ').unwrap();
                let route = route.replace("/accounts/acc", "");
                let mut domains = state.lock().unwrap();
                if let Some((_, change)) = meanwhile.take_if(|(at, _)| route.starts_with(*at)) {
                    change(&mut domains);
                }
                let (status, answer) =
                    answer(&route, &String::from_utf8(body).unwrap(), &mut domains);
                log.lock().unwrap().push(route);
                let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len());
            }
        });
        Cloudflare {
            api,
            domains,
            calls,
        }
    }

    fn shown(Domain(host, service, serves): &Domain) -> String {
        format!("{{\"id\":\"d-{}\",\"hostname\":\"{host}\",\"service\":\"{service}\",\"enabled\":{},\"previews_enabled\":{}}}", host.replace('.', "-"), serves.production, serves.previews)
    }

    fn answer(route: &str, body: &str, domains: &mut Vec<Domain>) -> (u16, String) {
        let ok = |result: String| {
            (
                200,
                format!("{{\"success\":true,\"errors\":[],\"result\":{result}}}"),
            )
        };
        let refused = |code: u32, message: &str| {
            (409, format!("{{\"success\":false,\"errors\":[{{\"code\":{code},\"message\":\"{message}\"}}],\"result\":null}}"))
        };
        let wanted = |d: &Json| {
            let on = |key, or| match d.get(key) {
                Some(Json::Bool(on)) => *on,
                _ => or,
            };
            let host = text(d, "hostname").unwrap().to_string();
            Domain(
                host.leak(),
                "app",
                Serves {
                    production: on("enabled", true),
                    previews: on("previews_enabled", false),
                },
            )
        };
        if route.starts_with("POST /workers/scripts/app/domains/changeset?replace_state=true") {
            let (mut added, mut updated) = (Vec::new(), Vec::new());
            let list: Vec<Domain> = Json::parse(body)
                .unwrap()
                .list()
                .iter()
                .map(wanted)
                .collect();
            for domain in &list {
                match domains.iter().find(|d| d.0 == domain.0) {
                    None => added.push(shown(domain)),
                    Some(now) => updated.push(
                        shown(domain).replace('}', &format!(",\"modified\":{}}}", now != domain)),
                    ),
                }
            }
            let removed: Vec<String> = domains
                .iter()
                .filter(|d| d.1 == "app" && !list.iter().any(|l| l.0 == d.0))
                .map(shown)
                .collect();
            return ok(format!(
                "{{\"added\":[{}],\"updated\":[{}],\"removed\":[{}],\"conflicting\":[]}}",
                added.join(","),
                updated.join(","),
                removed.join(",")
            ));
        }
        if let Some(host) = route.strip_prefix("GET /workers/domains?hostname=") {
            let found: Vec<String> = domains.iter().filter(|d| d.0 == host).map(shown).collect();
            return ok(format!("[{}]", found.join(",")));
        }
        if route == "PUT /workers/domains" {
            let new = wanted(&Json::parse(body).unwrap());
            if domains.iter().any(|d| d.0 == new.0 && d.1 != new.1) {
                return refused(
                    100116,
                    &format!("Hostname '{}' already in use by other custom domain", new.0),
                );
            }
            domains.retain(|d| d.0 != new.0);
            domains.push(new.clone());
            return ok(shown(&new));
        }
        let at = route
            .split_once("/workers/domains/d-")
            .and_then(|(_, id)| domains.iter().position(|d| d.0.replace('.', "-") == *id));
        match at {
            Some(at) if route.starts_with("GET ") => ok(shown(&domains[at])),
            Some(at) if route.starts_with("DELETE ") => {
                domains.remove(at);
                (200, String::new())
            }
            _ => panic!("an unexpected call: {route}"),
        }
    }

    const MAIN: Domain = Domain("example.com", "app", PRODUCTION);
    const PREVIEW: Domain = Domain("preview.example.com", "app", PREVIEWS);
    const SHARED: Domain = Domain("both.example.com", "app", BOTH);

    fn wanted(production: &[&str], preview: Option<&str>, detached: &[&str]) -> Wanted {
        let list = |hosts: &[&str]| hosts.iter().map(|h| h.to_string()).collect();
        Wanted {
            production: list(production),
            preview: preview.map(str::to_string),
            detached: list(detached),
        }
    }

    /// Plans and sets the domains, as a deploy does, and returns what was done, the domains then, and the calls that write.
    fn run(
        before: &[Domain],
        wanted: &Wanted,
        meanwhile: Option<Meanwhile>,
    ) -> (Changes, Result<(), String>, Vec<Domain>, Vec<String>) {
        let cloudflare = cloudflare(before, meanwhile);
        let planned = plan(&cloudflare.api, "app", wanted).map_or(vec![], |p| p.remove);
        let (changes, result) = set(&cloudflare.api, "app", wanted, &planned);
        let writes = cloudflare.calls.lock().unwrap().clone();
        let writes = writes
            .into_iter()
            .filter(|c| !c.starts_with("GET ") && !c.contains("/changeset"))
            .collect();
        let after = cloudflare.domains.lock().unwrap().clone();
        (changes, result, after, writes)
    }

    #[test]
    fn what_the_mode_does_not_speak_of_stays() {
        let old = Domain("old.example.com", "app", PRODUCTION);
        for (before, wanted, after, writes) in [
            // Worker::domains alone: production is the list, and the domains for Previews stay
            (
                vec![MAIN, PREVIEW, SHARED],
                wanted(&["example.com", "both.example.com"], None, &[]),
                vec![MAIN, PREVIEW, SHARED],
                0,
            ),
            (
                vec![old.clone(), PREVIEW],
                wanted(&["example.com"], None, &[]),
                vec![PREVIEW, MAIN],
                2,
            ),
            // Worker::preview_domain alone: production stays
            (
                vec![MAIN, SHARED],
                wanted(&[], Some("preview.example.com"), &[]),
                vec![MAIN, SHARED, PREVIEW],
                1,
            ),
            (
                vec![SHARED],
                wanted(&[], Some("both.example.com"), &[]),
                vec![SHARED],
                0,
            ),
            // Both
            (
                vec![old.clone()],
                wanted(&["example.com"], Some("preview.example.com"), &[]),
                vec![MAIN, PREVIEW],
                3,
            ),
            // Worker::preview_domain_detached: that one alone
            (
                vec![MAIN, PREVIEW, SHARED],
                wanted(&[], None, &["preview.example.com"]),
                vec![MAIN, SHARED],
                1,
            ),
            (
                vec![MAIN, PREVIEW],
                wanted(&["example.com"], None, &["preview.example.com"]),
                vec![MAIN],
                1,
            ),
        ] {
            let (_, result, now, wrote) = run(&before, &wanted, None);
            assert_eq!((result, now), (Ok(()), after), "{before:?} {wanted:?}");
            assert_eq!(wrote.len(), writes, "{wrote:?}");
        }
    }

    #[test]
    fn what_was_left_and_what_was_not_there_is_known() {
        let wanted_domains = wanted(&["example.com"], None, &["gone.example.com"]);
        let (changes, result, ..) = run(&[MAIN, PREVIEW], &wanted_domains, None);
        assert_eq!(result, Ok(()));
        assert_eq!(
            changes,
            Changes {
                kept: vec!["preview.example.com".to_string()],
                gone: vec!["gone.example.com".to_string()],
                ..Changes::default()
            }
        );
        // A site whose domains are as the mode says makes one call, and it writes nothing
        let cloudflare = cloudflare(&[MAIN], None);
        let (_, result) = set(
            &cloudflare.api,
            "app",
            &wanted(&["example.com"], None, &[]),
            &[],
        );
        assert_eq!(result, Ok(()));
        assert_eq!(
            *cloudflare.calls.lock().unwrap(),
            ["POST /workers/scripts/app/domains/changeset?replace_state=true"]
        );
    }

    #[test]
    fn a_deploy_stops_before_it_changes_a_domain_by_a_guess() {
        let other = Domain("other.example.com", "another", PREVIEWS);
        for (before, wanted, said) in [
            (
                vec![MAIN, SHARED],
                wanted(&["example.com"], None, &[]),
                "both.example.com serves production and Previews, and is not in Worker::domains",
            ),
            (
                vec![SHARED],
                wanted(&["example.com"], Some("both.example.com"), &[]),
                "both.example.com is this Worker's own custom domain: it serves production now, and Worker::preview_domain names it",
            ),
            (
                vec![MAIN],
                wanted(&[], Some("example.com"), &[]),
                "example.com is this Worker's own custom domain: it serves production now",
            ),
            (
                vec![PREVIEW],
                wanted(&["preview.example.com"], None, &[]),
                "preview.example.com is this Worker's own custom domain: it serves Previews alone now",
            ),
            (
                vec![SHARED],
                wanted(&[], None, &["both.example.com"]),
                "both.example.com serves production, and Worker::preview_domain_detached removes",
            ),
            (
                vec![other.clone()],
                wanted(&[], None, &["other.example.com"]),
                "other.example.com is a custom domain of the Worker another",
            ),
            (
                vec![other],
                wanted(&["new.example.com"], Some("other.example.com"), &[]),
                "other.example.com is a custom domain of the Worker another",
            ),
        ] {
            let (_, result, after, writes) = run(&before, &wanted, None);
            let why = result.unwrap_err();
            assert!(why.contains(said) && why.contains("No domain was changed"), "{why}");
            assert_eq!((after, writes), (before, vec![]));
        }
    }

    /// Cloudflare's list does not say what a domain serves: it is neither kept nor removed on a guess.
    #[test]
    fn a_domain_of_unknown_use_stops_the_deploy() {
        for serves in [
            "",
            ",\"enabled\":true",
            ",\"enabled\":false,\"previews_enabled\":false",
        ] {
            let domain = Json::parse(&format!("{{\"id\":\"d\"{serves}}}")).unwrap();
            assert_eq!(Serves::of(&domain), None, "{serves}");
        }
        let why = already(
            &wanted(&["a.example.com"], None, &[]),
            "a.example.com",
            None,
        );
        assert!(why
            .unwrap()
            .contains("Cloudflare did not say what it serves now"));
    }

    /// The owner changes the domains in the dashboard while the deploy runs, after the plan was read.
    #[test]
    fn a_change_made_since_the_plan_is_not_undone() {
        // A domain attached since then stays, when another is added and when one is removed
        let old = Domain("old.example.com", "app", PRODUCTION);
        for at in ["PUT /workers/domains", "DELETE /workers/domains/"] {
            let (_, result, after, _) = run(
                std::slice::from_ref(&old),
                &wanted(&["example.com"], None, &[]),
                Some((at, |domains| domains.push(PREVIEW))),
            );
            assert_eq!(result, Ok(()));
            assert!(
                after.contains(&PREVIEW) && !after.contains(&old),
                "{after:?}"
            );
        }
        // A domain that was for production alone now serves Previews too
        let (changes, result, after, writes) = run(
            &[MAIN, old],
            &wanted(&["example.com"], None, &[]),
            Some(("GET /workers/domains/d-old", |domains| domains[1].2 = BOTH)),
        );
        assert!(result
            .unwrap_err()
            .starts_with("old.example.com: what it serves was changed at Cloudflare"));
        assert_eq!(
            (after[1].2, writes, changes.removed),
            (BOTH, vec![], vec![])
        );
        // A domain for Previews alone now serves production too
        let (_, result, after, _) = run(
            &[PREVIEW],
            &wanted(&[], None, &["preview.example.com"]),
            Some(("GET /workers/domains/d-preview", |domains| {
                domains[0].2 = BOTH
            })),
        );
        assert!(result.is_err() && after[0].2 == BOTH);
        // A name that another Worker took is refused by Cloudflare: what was done before is said
        let (_, result, after, _) = run(
            &[],
            &wanted(&["example.com", "www.example.com"], None, &[]),
            Some(("PUT /workers/domains", |domains| {
                domains.push(Domain("www.example.com", "another", PRODUCTION))
            })),
        );
        let why = result.unwrap_err();
        assert!(
            why.starts_with("www.example.com: HTTP 409")
                && why.ends_with("Attached before that: example.com"),
            "{why}"
        );
        assert_eq!(after.len(), 2);
    }

    /// The upload is between the first plan and the second: what the owner attaches or changes there is not removed.
    #[test]
    fn a_domain_that_came_during_the_upload_is_not_removed() {
        const SHOP: Domain = Domain("shop.example.com", "app", PRODUCTION);
        let old = Domain("old.example.com", "app", PRODUCTION);
        let production = wanted(&["example.com"], None, &[]);
        let detach = wanted(&[], None, &["preview.example.com"]);
        for (before, wanted, during, removed) in [
            // Attached: the one that was to go before goes, and the new one stays
            (
                vec![MAIN, old.clone()],
                &production,
                vec![MAIN, old, SHOP],
                vec!["old.example.com"],
            ),
            (vec![MAIN], &production, vec![MAIN, SHOP], vec![]),
            // For Previews alone before, and for production now
            (
                vec![MAIN, Domain("shop.example.com", "app", PREVIEWS)],
                &production,
                vec![MAIN, SHOP],
                vec![],
            ),
            (vec![], &detach, vec![PREVIEW], vec![]),
        ] {
            let late = during.last().unwrap().clone();
            let cloudflare = cloudflare(&before, None);
            let planned = plan(&cloudflare.api, "app", wanted).unwrap().remove;
            *cloudflare.domains.lock().unwrap() = during;
            let (changes, result) = set(&cloudflare.api, "app", wanted, &planned);
            assert_eq!(result, Ok(()));
            assert_eq!(changes.removed, removed);
            assert_eq!(
                (changes.detached, changes.late),
                (vec![], vec![late.0.to_string()])
            );
            assert!(cloudflare.domains.lock().unwrap().contains(&late));
        }
    }

    /// The next run of the command would remove it, so a deploy that stops names it too.
    #[test]
    fn a_domain_that_came_during_the_upload_is_named_when_the_deploy_stops() {
        let both = wanted(&["example.com", "www.example.com"], None, &[]);
        let cloudflare = cloudflare(&[MAIN], None);
        let planned = plan(&cloudflare.api, "app", &both).unwrap().remove;
        cloudflare.domains.lock().unwrap().extend([
            Domain("shop.example.com", "app", PRODUCTION),
            Domain("www.example.com", "another", PRODUCTION),
        ]);
        let (changes, result) = set(&cloudflare.api, "app", &both, &planned);
        assert!(result
            .unwrap_err()
            .starts_with("www.example.com is a custom domain of the Worker another"));
        assert_eq!(
            changes.failure_lines(),
            [late_line(&["shop.example.com".to_string()])]
        );
    }

    /// Cloudflare makes no plan for a Worker that does not exist yet.
    #[test]
    fn a_new_worker_detaches_no_domain_of_another() {
        let other = Domain("other.example.com", "another", PREVIEWS);
        let cloudflare = cloudflare(&[other], None);
        let check = |w: &Wanted| check_detached(&cloudflare.api, "app", w);
        let why = check(&wanted(&[], None, &["other.example.com"])).unwrap_err();
        assert!(
            why.starts_with("other.example.com is a custom domain of the Worker another"),
            "{why}"
        );
        assert_eq!(check(&wanted(&[], None, &["gone.example.com"])), Ok(()));
        cloudflare.calls.lock().unwrap().clear();
        assert_eq!(check(&wanted(&["example.com"], None, &[])), Ok(()));
        assert!(cloudflare.calls.lock().unwrap().is_empty());
    }
}
