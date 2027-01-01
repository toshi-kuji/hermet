//! What production connects to at Cloudflare now, for the commands that write to the storage of a site's Previews.
//!
//! `cloudflare.rs` alone does not say it: a branch can have changed production's own part of the file. So the versions that
//! are deployed are read, all of them when a gradual deployment splits the traffic.

use crate::{
    access,
    api::{Api, Body, Reply},
    d1,
    json::Json,
};

/// A D1 database that a deployed version has: the name of its binding, and its ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Database {
    pub(crate) binding: String,
    pub(crate) id: String,
}

/// The D1 databases of every version that serves production now. An empty list when the Worker does not exist or was never deployed,
/// as Cloudflare says it. `Err`, and why, when any of it could not be read: it is not taken for "none".
pub(crate) fn databases(api: &Api, name: &str) -> Result<Vec<Database>, String> {
    let mut found: Vec<Database> = Vec::new();
    for version in versions(api, name)? {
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
            let text = |key| binding.get(key).and_then(Json::str);
            let kind = text("type").ok_or_else(|| unexpected(&format!("the version {version}")))?;
            if kind != "d1" {
                continue;
            }
            let (Some(name), Some(id)) = (text("name"), text("id").or(text("database_id"))) else {
                return Err(unexpected(&format!(
                    "a D1 database of the version {version}"
                )));
            };
            // Compared with an ID in this form. Anything else would differ from it, and say nothing
            if !d1::d1_id_ok(id) {
                return Err(unexpected(&format!(
                    "the ID of a D1 database of the version {version}"
                )));
            }
            let database = Database {
                binding: name.to_string(),
                id: id.to_string(),
            };
            if !found.contains(&database) {
                found.push(database);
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
