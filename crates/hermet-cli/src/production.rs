//! What production connects to at Cloudflare now, for the commands that write to the storage of a site's Previews.
//!
//! `cloudflare.rs` alone does not say it: a branch can have changed production's own part of the file. So the versions that
//! are deployed are read, all of them when a gradual deployment splits the traffic.

use hermet_syntax::display_text;

use crate::{
    access,
    api::{Api, Body, Reply},
    d1, deploy,
    json::Json,
};

/// A kind of storage that two Workers can share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    D1,
    Kv,
    R2,
    Queue,
    RateLimit,
}

impl Kind {
    /// The kind of a binding, by the `type` Cloudflare gives it.
    fn of(binding: &str) -> Option<Kind> {
        match binding {
            "d1" => Some(Kind::D1),
            "kv_namespace" => Some(Kind::Kv),
            "r2_bucket" => Some(Kind::R2),
            "queue" => Some(Kind::Queue),
            "ratelimit" => Some(Kind::RateLimit),
            _ => None,
        }
    }

    pub(crate) fn words(self) -> &'static str {
        match self {
            Kind::D1 => "the D1 database",
            Kind::Kv => "the KV namespace",
            Kind::R2 => "the R2 bucket",
            Kind::Queue => "the queue",
            Kind::RateLimit => "the Rate Limiting namespace",
        }
    }
}

/// What a binding connects to: the kind, the name of the binding, and what tells two of the kind apart (an ID, or the name
/// of a bucket or a queue).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Connection {
    pub(crate) kind: Kind,
    pub(crate) binding: String,
    pub(crate) id: String,
}

impl Connection {
    /// `field`: the fields of the binding as Cloudflare names them. `None` when what tells it apart is not there or not in
    /// the expected form: compared with one that is, it would differ and say nothing.
    fn of<'a>(
        kind: Kind,
        binding: &str,
        field: impl Fn(&str) -> Option<&'a str>,
    ) -> Option<Connection> {
        let id = match kind {
            Kind::D1 => field("id")
                .or(field("database_id"))
                .filter(|id| d1::d1_id_ok(id))?
                .to_ascii_lowercase(),
            Kind::Kv => field("namespace_id")
                .filter(|id| crate::api::account_id_ok(id))?
                .to_ascii_lowercase(),
            // Buckets of one name in two jurisdictions are two buckets
            Kind::R2 => {
                let name = field("bucket_name")?;
                match field("jurisdiction") {
                    None | Some("default") => name.to_string(),
                    Some(jurisdiction) => format!("{name} ({jurisdiction})"),
                }
            }
            Kind::Queue => field("queue_name")?.to_string(),
            Kind::RateLimit => field("namespace_id")?.to_string(),
        };
        (!id.is_empty()).then(|| Connection {
            kind,
            binding: binding.to_string(),
            id,
        })
    }
}

/// Which of `mine` (what the Previews connect to: the bindings of their upload) production uses, in words. What is read
/// depends on the kinds in `mine`; without one that can be shared, no API is called. `Err`, and why, when it could not
/// be read.
pub(crate) fn shared(
    api: &Api,
    name: &str,
    mine: &[(String, Json)],
) -> Result<Vec<String>, String> {
    let mut previews = Vec::new();
    for (binding, fields) in mine {
        let text = |key: &str| fields.get(key).and_then(Json::str);
        let Some(kind) = text("type").and_then(Kind::of) else {
            continue;
        };
        previews.push(Connection::of(kind, binding, text).ok_or_else(|| {
            format!(
                "what {binding} in Site::preview connects to is not in the form it is compared in"
            )
        })?);
    }
    if previews.is_empty() {
        return Ok(Vec::new());
    }
    let kinds: Vec<Kind> = previews.iter().map(|c| c.kind).collect();
    let versions = versions(api, name)?;
    if versions.is_empty() {
        return Ok(Vec::new());
    }
    // Neither needs the other's answer
    let (production, queues) = std::thread::scope(|s| {
        let queues = kinds
            .contains(&Kind::Queue)
            .then(|| s.spawn(|| receivers(api)));
        let production = connections_of(api, name, &versions, &kinds);
        let queues = queues.map(|q| q.join().expect("a request does not panic"));
        (production, queues.unwrap_or_else(|| Ok(Vec::new())))
    });
    let (production, queues) = (production?, queues?);
    let mut found = Vec::new();
    for c in &previews {
        let about = format!(
            "{} in Site::preview is {} {}",
            c.binding,
            c.kind.words(),
            display_text(&c.id)
        );
        if let Some(other) = production
            .iter()
            .find(|other| other.kind == c.kind && other.id == c.id)
        {
            found.push(format!(
                "{about}, which the deployed Worker {name} binds to {}",
                display_text(&other.binding)
            ));
            continue;
        }
        if c.kind != Kind::Queue {
            continue;
        }
        // A message to one of these would be handled by production, or wait among the ones it could not handle
        let of_production = || queues.iter().filter(|receiver| receiver.worker == name);
        if of_production().any(|receiver| receiver.queue == c.id) {
            found.push(format!(
                "{about}, which the deployed Worker {name} receives from"
            ));
        } else if let Some(receiver) =
            of_production().find(|receiver| receiver.dead_letters.as_deref() == Some(&c.id))
        {
            found.push(format!(
                "{about}, which is the dead letter queue of {} for the deployed Worker {name}",
                display_text(&receiver.queue)
            ));
        }
    }
    Ok(found)
}

/// A Worker that receives from a queue of the account.
struct Receiver {
    queue: String,
    worker: String,
    dead_letters: Option<String>,
}

/// The Workers that receive from the queues of the account. A consumer that is not read whole could be production's, so it
/// is an error and not left out.
fn receivers(api: &Api) -> Result<Vec<Receiver>, String> {
    let mut found = Vec::new();
    for item in deploy::queue_items(api)? {
        let queue = item
            .get("queue_name")
            .and_then(Json::str)
            .filter(|name| !name.is_empty())
            .ok_or_else(|| unexpected("the queues"))?;
        let unexpected = || unexpected(&format!("the consumers of the queue {queue}"));
        let Some(Json::Arr(consumers)) = item.get("consumers") else {
            return Err(unexpected());
        };
        // Without the number, whether the list has all of them is not known
        let total = item.get("consumers_total_count").and_then(Json::number);
        if total != Some(consumers.len() as f64) {
            return Err(unexpected());
        }
        for consumer in consumers {
            let kind = consumer
                .get("type")
                .and_then(Json::str)
                .filter(|kind| !kind.is_empty());
            let worker = deploy::consumer_worker(consumer);
            // Pulled from outside over HTTP: no Worker receives
            if kind.ok_or_else(unexpected)? == "http_pull" && worker.is_none() {
                continue;
            }
            let worker = worker
                .filter(|name| !name.is_empty())
                .ok_or_else(unexpected)?;
            let dead_letters = match consumer.get("dead_letter_queue") {
                None | Some(Json::Null) => None,
                Some(Json::Str(name)) if !name.is_empty() => Some(name.clone()),
                Some(_) => return Err(unexpected()),
            };
            found.push(Receiver {
                queue: queue.to_string(),
                worker: worker.to_string(),
                dead_letters,
            });
        }
    }
    Ok(found)
}

/// What every version that serves production now connects to, of these kinds. An empty list when the Worker does not exist or was
/// never deployed, as Cloudflare says it. `Err`, and why, when any of it could not be read: it is not taken for "none".
pub(crate) fn connections(
    api: &Api,
    name: &str,
    kinds: &[Kind],
) -> Result<Vec<Connection>, String> {
    connections_of(api, name, &versions(api, name)?, kinds)
}

fn connections_of(
    api: &Api,
    name: &str,
    versions: &[String],
    kinds: &[Kind],
) -> Result<Vec<Connection>, String> {
    let mut found: Vec<Connection> = Vec::new();
    for version in versions {
        let reply = read(api, &format!("/workers/scripts/{name}/versions/{version}"))?;
        let bindings = reply
            .and_then(|r| {
                let resources = r.result()?.get("resources")?;
                match resources.get("bindings")? {
                    Json::Arr(bindings) => Some(bindings.clone()),
                    _ => None,
                }
            })
            .ok_or_else(|| unexpected(&format!("the bindings of the version {version}")))?;
        for binding in &bindings {
            let text = |key: &str| binding.get(key).and_then(Json::str);
            let kind = text("type")
                .filter(|kind| !kind.is_empty())
                .ok_or_else(|| unexpected(&format!("the version {version}")))?;
            let Some(kind) = Kind::of(kind).filter(|kind| kinds.contains(kind)) else {
                continue;
            };
            // Left out, or `null`, it is the default. Anything else that is not a name would be taken for another bucket
            let jurisdiction = binding.get("jurisdiction").unwrap_or(&Json::Null);
            if *jurisdiction != Json::Null && jurisdiction.str().is_none_or(str::is_empty) {
                return Err(unexpected(&format!(
                    "{} of the version {version}",
                    kind.words()
                )));
            }
            let connection = text("name")
                .and_then(|name| Connection::of(kind, name, text))
                .ok_or_else(|| unexpected(&format!("{} of the version {version}", kind.words())))?;
            if !found.contains(&connection) {
                found.push(connection);
            }
        }
    }
    Ok(found)
}

/// The IDs of the versions of the deployment that serves production. Empty also when there is no such Worker.
fn versions(api: &Api, name: &str) -> Result<Vec<String>, String> {
    let deployments = read(api, &format!("/workers/scripts/{name}/deployments"))?;
    Ok(match deployments {
        Some(reply) => serving(&reply)?,
        None => Vec::new(),
    })
}

/// The IDs of the versions that serve production, from the answer about a Worker's deployments: those of the first in
/// Cloudflare's list. Empty for a Worker that was never deployed.
pub(crate) fn serving(reply: &Reply) -> Result<Vec<String>, String> {
    let unexpected = || unexpected("the deployments");
    let Some(Json::Arr(deployments)) = reply.result().and_then(|r| r.get("deployments")) else {
        return Err(unexpected());
    };
    let Some(serving) = deployments.first() else {
        return Ok(Vec::new());
    };
    let ids: Option<Vec<String>> = serving
        .get("versions")
        .map(Json::list)
        .unwrap_or_default()
        .iter()
        .map(|v| v.get("version_id").and_then(Json::str).map(str::to_string))
        .collect();
    ids.filter(|ids| !ids.is_empty())
        // They go into an address
        .filter(|ids| {
            ids.iter()
                .all(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-'))
        })
        .ok_or_else(unexpected)
}

/// `None`: Cloudflare says that there is no such Worker.
fn read(api: &Api, path: &str) -> Result<Option<Reply>, String> {
    of_worker(api.call("GET", path, &[], Body::None)?)
}

/// An answer about a Worker. `None`: Cloudflare says that there is no such Worker.
pub(crate) fn of_worker(reply: Reply) -> Result<Option<Reply>, String> {
    if reply.ok() {
        Ok(Some(reply))
    } else if reply.codes().contains(&access::NO_SUCH_WORKER) {
        Ok(None)
    } else {
        Err(access::described(
            &reply,
            "Workers Scripts: Read on the account",
        ))
    }
}

pub(crate) fn unexpected(what: &str) -> String {
    format!("Cloudflare's answer about {what} was not in the expected form")
}
