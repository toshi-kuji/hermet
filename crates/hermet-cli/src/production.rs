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
    let (production, queues) = if kinds.contains(&Kind::Queue) {
        let (production, queues) = std::thread::scope(|s| {
            let queues = s.spawn(|| receivers(api));
            let production = connections_of(api, name, &versions, &kinds);
            (
                production,
                queues.join().expect("receivers thread panicked"),
            )
        });
        (production?, queues?)
    } else {
        (connections_of(api, name, &versions, &kinds)?, Vec::new())
    };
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
    let per_version = deploy::run_bounded(versions, |version| {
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
        let mut version_found = Vec::new();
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
            version_found.push(connection);
        }
        Ok(version_found)
    })?;
    let mut found: Vec<Connection> = Vec::new();
    for version_connections in per_version {
        for connection in version_connections {
            if !found.contains(&connection) {
                found.push(connection);
            }
        }
    }
    Ok(found)
}

/// The IDs of the versions of the deployment that serves production: the first in Cloudflare's list.
fn versions(api: &Api, name: &str) -> Result<Vec<String>, String> {
    let Some(reply) = read(api, &format!("/workers/scripts/{name}/deployments"))? else {
        return Ok(Vec::new());
    };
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
    let reply = api.call("GET", path, &[], Body::None)?;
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

fn unexpected(what: &str) -> String {
    format!("Cloudflare's answer about {what} was not in the expected form")
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::deploy::tests::MockServer;
    use crate::overlap::Overlap;

    fn good(result: &str) -> (u16, String) {
        (
            200,
            format!(r#"{{"success":true,"errors":[],"result":{result}}}"#),
        )
    }

    fn bad(code: u32) -> (u16, String) {
        (
            500,
            format!(
                r#"{{"success":false,"errors":[{{"code":{code},"message":"boom"}}],"result":null}}"#
            ),
        )
    }

    #[test]
    fn connections_of_runs_bounded_in_order_with_lowest_index_error() {
        let versions: Vec<String> = (0..6).map(|i| format!("a{i}")).collect();
        let overlap = Arc::new(Overlap::new(deploy::MAX_API_CONCURRENCY));
        let overlap_srv = Arc::clone(&overlap);

        let server = MockServer::start(move |method, path| {
            assert_eq!(method, "GET");
            let id = path.rsplit('/').next().unwrap().to_string();
            let idx: usize = id.trim_start_matches('a').parse().unwrap();
            let dup = if idx == 0 || idx == 3 {
                r#",{"type":"d1","name":"DUP","id":"aaaaaaaa-2222-3333-4444-555555555555"}"#
            } else {
                ""
            };
            let body = good(&format!(
                r#"{{"resources":{{"bindings":[{{"type":"d1","name":"DB_{idx}","id":"00000000-0000-0000-0000-00000000000{idx}"}}{dup}]}}}}"#
            ));
            overlap_srv.call(|| {
                if idx == 0 {
                    overlap_srv.wait_done(deploy::MAX_API_CONCURRENCY - 1);
                }
                body
            })
        });

        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let found = connections_of(&api, "shop", &versions, &[Kind::D1]).unwrap();
        let names: Vec<&str> = found.iter().map(|c| c.binding.as_str()).collect();
        assert_eq!(
            names,
            ["DB_0", "DUP", "DB_1", "DB_2", "DB_3", "DB_4", "DB_5"]
        );
        assert_eq!(overlap.peak(), deploy::MAX_API_CONCURRENCY);
        assert!(overlap.kept());

        // When multiple in-flight versions fail, the lowest-index error wins even if a higher index fails first.
        let fail_versions: Vec<String> = (0..4).map(|i| format!("b{i}")).collect();
        let err_overlap = Arc::new(Overlap::new(4));
        let err_overlap_srv = Arc::clone(&err_overlap);
        let server = MockServer::start(move |_method, path| {
            let id = path.rsplit('/').next().unwrap().to_string();
            let idx: usize = id.trim_start_matches('b').parse().unwrap();
            err_overlap_srv.call(|| {
                if idx == 1 {
                    err_overlap_srv.wait_done(3);
                    return good(r#"{"resources":{"bindings":null}}"#);
                }
                if idx == 3 {
                    return good(r#"{"resources":{"bindings":null}}"#);
                }
                good(r#"{"resources":{"bindings":[]}}"#)
            })
        });

        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let err = connections_of(&api, "shop", &fail_versions, &[Kind::D1]).unwrap_err();
        assert!(
            err.contains("b1"),
            "expected lowest-index error b1, got: {err}"
        );
        assert!(err_overlap.kept());
    }

    #[test]
    fn shared_overlaps_connections_and_receivers_for_queues() {
        let queue_mine = vec![(
            "JOBS".to_string(),
            Json::parse(r#"{"type":"queue","queue_name":"jobs"}"#).unwrap(),
        )];
        let deployments = good(r#"{"deployments":[{"versions":[{"version_id":"a1"}]}]}"#);

        // Queue binding present: connections_of and receivers overlap.
        let overlap = Arc::new(Overlap::new(2));
        let overlap_srv = Arc::clone(&overlap);
        let dep = deployments.clone();
        let server = MockServer::start(move |method, path| {
            assert_eq!(method, "GET");
            let path = path.trim_start_matches("/accounts/acc");
            match path {
                "/workers/scripts/shop/deployments" => dep.clone(),
                "/workers/scripts/shop/versions/a1" => {
                    overlap_srv.call(|| good(r#"{"resources":{"bindings":[]}}"#))
                }
                "/queues?page=1&per_page=100" => overlap_srv.call(|| good("[]")),
                other => panic!("unexpected path: {other}"),
            }
        });
        let api = Api::for_test(server.base.clone(), "acc", "tok");
        assert!(shared(&api, "shop", &queue_mine).unwrap().is_empty());
        assert_eq!(overlap.peak(), 2);
        assert!(overlap.kept());

        // Error precedence: connections_of error wins over receivers error even when receivers finishes first.
        let err_overlap = Arc::new(Overlap::new(2));
        let err_overlap_srv = Arc::clone(&err_overlap);
        let dep = deployments.clone();
        let server = MockServer::start(move |_method, path| {
            let path = path.trim_start_matches("/accounts/acc");
            match path {
                "/workers/scripts/shop/deployments" => dep.clone(),
                "/workers/scripts/shop/versions/a1" => err_overlap_srv.call(|| {
                    err_overlap_srv.wait_done(1);
                    good(r#"{"resources":{"bindings":null}}"#)
                }),
                "/queues?page=1&per_page=100" => err_overlap_srv.call(|| bad(10000)),
                other => panic!("unexpected path: {other}"),
            }
        });
        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let err = shared(&api, "shop", &queue_mine).unwrap_err();
        assert!(
            err.contains("the bindings of the version a1"),
            "expected connections_of error first, got: {err}"
        );
        assert!(err_overlap.kept());

        // No queue binding: receivers is skipped entirely.
        let d1_mine = vec![(
            "DB".to_string(),
            Json::parse(r#"{"type":"d1","database_id":"aaaaaaaa-2222-3333-4444-555555555555"}"#)
                .unwrap(),
        )];
        let asked = Arc::new(Mutex::new(Vec::new()));
        let asked_srv = Arc::clone(&asked);
        let server = MockServer::start(move |_method, path| {
            let path = path.trim_start_matches("/accounts/acc").to_string();
            asked_srv.lock().unwrap().push(path.clone());
            match path.as_str() {
                "/workers/scripts/shop/deployments" => deployments.clone(),
                "/workers/scripts/shop/versions/a1" => good(r#"{"resources":{"bindings":[]}}"#),
                other => panic!("unexpected path: {other}"),
            }
        });
        let api = Api::for_test(server.base.clone(), "acc", "tok");
        assert!(shared(&api, "shop", &d1_mine).unwrap().is_empty());
        assert!(!asked
            .lock()
            .unwrap()
            .iter()
            .any(|p| p.starts_with("/queues")));
    }
}
