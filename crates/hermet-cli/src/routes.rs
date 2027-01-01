//! Routes with a path (`triggers::fetch("example.com/api/*")`; Issue #88): what a site's pages need beside them, and what
//! `hermet deploy` does with them at Cloudflare.
//!
//! The host belongs to another site. A pattern another Worker has is never taken over or removed. A route of this Worker
//! is removed only where `cloudflare.rs` says so (`triggers::fetch_detached`); one that is written nowhere is left and
//! named: whether Hermet, the dashboard or another tool made it cannot be told from what Cloudflare answers.
//!
//! The calls are the documented ones on a zone (`/zones/<id>/workers/routes`). Seen on Cloudflare (2026-12-30): a pattern
//! that is there already is refused with code 10020 whoever has it, this Worker included, so a write can never
//! take a route from another Worker. Reading the routes is open to a token that may only read them, so a passed read does
//! not say that a route can be added: that is known when it is.

use std::{
    borrow::Cow,
    collections::{hash_map::Entry, BTreeMap, HashMap, HashSet},
    fs,
    ops::ControlFlow,
    path::Path,
};

use hermet_build::{Diagnostic, Severity, CONFIG_RS};
use hermet_syntax::{base_path, prerender};

use crate::{
    access,
    api::{Api, Body, Reply},
    json::Json,
};

/// The host and the path of a pattern as `cloudflare.rs` takes it.
fn split(pattern: &str) -> (&str, &str) {
    let at = pattern.find('/').unwrap_or(pattern.len());
    pattern.split_at(at)
}

/// Whether the path of a pattern (`/api/*`) matches `path`.
fn matches(route: &str, path: &str) -> bool {
    match route.strip_suffix('*') {
        Some(prefix) => path.starts_with(prefix),
        None => route == path,
    }
}

/// Whether some path is matched by both paths of patterns.
fn meet(a: &str, b: &str) -> bool {
    match (a.strip_suffix('*'), b.strip_suffix('*')) {
        (Some(a), Some(b)) => a.starts_with(b) || b.starts_with(a),
        (Some(_), None) => matches(a, b),
        _ => matches(b, a),
    }
}

/// Whether a page of the manifest (`/docs/{slug}`) can be at a path the route matches. Compared segment by segment, as
/// the manifest matches a request: a `{param}` is one segment that is not empty.
fn reaches(route: &str, page: &str) -> bool {
    let (path, open) = route
        .strip_suffix('*')
        .map_or((route, false), |path| (path, true));
    let (route, page): (Vec<&str>, Vec<&str>) =
        (path.split('/').collect(), page.split('/').collect());
    let last = route.len() - 1;
    (route.len() == page.len() || (open && route.len() < page.len()))
        && route
            .iter()
            .zip(&page)
            .enumerate()
            .all(
                |(i, (route, page))| match (open && i == last, page.starts_with('{')) {
                    // The segment the * stands in: any end of it will do
                    (true, param) => param || page.starts_with(route),
                    (false, true) => !route.is_empty(),
                    (false, false) => route == page,
                },
            )
}

const ATTR_SRC: u16 = 1 << 0;
const ATTR_HREF: u16 = 1 << 1;
const ATTR_POSTER: u16 = 1 << 2;
const ATTR_DATA: u16 = 1 << 3;
const ATTR_XLINK_HREF: u16 = 1 << 4;
const ATTR_SRCSET: u16 = 1 << 5;
const ATTR_IMAGESRCSET: u16 = 1 << 6;
const ATTR_STYLE: u16 = 1 << 7;
const ATTR_TYPE: u16 = 1 << 8;

/// The files of `files` that the HTML of the page at `url` asks for: the URLs in its attributes, and those in its
/// scripts and styles. Text that only names a file (`<code>/sw.js</code>`), a comment and a script that is data ask for none.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn asked_for<'a>(url: &str, html: &str, files: &[&'a str]) -> Vec<&'a str> {
    if files.is_empty() {
        return Vec::new();
    }
    let index: HashMap<&'a str, &'a str> = files.iter().map(|&file| (&file[1..], file)).collect();
    asked_for_indexed(url, html, files, &index)
}

fn asked_for_indexed<'a>(
    url: &str,
    html: &str,
    files: &[&'a str],
    index: &HashMap<&'a str, &'a str>,
) -> Vec<&'a str> {
    if index.is_empty() {
        return Vec::new();
    }
    let mut found: HashSet<&'a str> = HashSet::new();
    let _ = prerender::scan_elements(html, |element| {
        let is_script = element.name.eq_ignore_ascii_case("script");
        let is_style = element.name.eq_ignore_ascii_case("style");
        let mut seen: u16 = 0;
        let mut script_type: Option<Cow<'_, str>> = None;
        for (aname, raw_value) in element.raw_attrs() {
            let bit = if aname.eq_ignore_ascii_case("src") {
                ATTR_SRC
            } else if aname.eq_ignore_ascii_case("href") {
                ATTR_HREF
            } else if aname.eq_ignore_ascii_case("poster") {
                ATTR_POSTER
            } else if aname.eq_ignore_ascii_case("data") {
                ATTR_DATA
            } else if aname.eq_ignore_ascii_case("xlink:href") {
                ATTR_XLINK_HREF
            } else if aname.eq_ignore_ascii_case("srcset") {
                ATTR_SRCSET
            } else if aname.eq_ignore_ascii_case("imagesrcset") {
                ATTR_IMAGESRCSET
            } else if aname.eq_ignore_ascii_case("style") {
                ATTR_STYLE
            } else if aname.eq_ignore_ascii_case("type") {
                ATTR_TYPE
            } else {
                continue;
            };
            if seen & bit != 0 {
                continue;
            }
            seen |= bit;
            let value = prerender::decode_refs_cow(raw_value);
            match bit {
                ATTR_SRC | ATTR_HREF | ATTR_POSTER | ATTR_DATA | ATTR_XLINK_HREF => {
                    if let Some(resolved) = prerender::resolve(url, &value) {
                        if let Some(&file) = index.get(resolved.as_str()) {
                            found.insert(file);
                        }
                    }
                }
                ATTR_SRCSET | ATTR_IMAGESRCSET => {
                    for candidate in prerender::srcset_urls(&value) {
                        if let Some(resolved) = prerender::resolve(url, candidate) {
                            if let Some(&file) = index.get(resolved.as_str()) {
                                found.insert(file);
                            }
                        }
                    }
                }
                ATTR_STYLE => {
                    if !value.is_empty() && found.len() < index.len() {
                        for &file in files {
                            if !found.contains(file) && value.contains(file) {
                                found.insert(file);
                            }
                        }
                    }
                }
                ATTR_TYPE => {
                    if is_script {
                        script_type = Some(value);
                    }
                }
                _ => {}
            }
        }
        if found.len() < index.len() {
            if let Some(content) = element.content.filter(|c| !c.is_empty()) {
                let code = is_style
                    || (is_script
                        && script_type.as_deref().is_none_or(|kind| {
                            let kind = kind.trim().to_ascii_lowercase();
                            matches!(kind.as_str(), "" | "module" | "importmap")
                                || kind.contains("javascript")
                        }));
                if code {
                    for &file in files {
                        if !found.contains(file) && content.contains(file) {
                            found.insert(file);
                        }
                    }
                }
            }
        }
        if found.len() == index.len() {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    });
    let mut found: Vec<&'a str> = found.into_iter().collect();
    found.sort_unstable();
    found
}

/// What the build knows of the pages, for [`unreachable`], [`unused`] and [`missing_files`].
pub(crate) struct Pages<'a> {
    /// The pages the Worker renders, as the manifest has them
    pub(crate) rendered: &'a [String],
    /// The URLs of the pages generated at build time
    pub(crate) generated: &'a [String],
    /// The URLs of the public files
    pub(crate) files: &'a [String],
    /// The base path, which every path above begins with; empty for a site at the root of its host
    pub(crate) base_path: &'a str,
}

/// The pages under a route whose files are at a path of the same host that no route covers: a browser asks the host for
/// `/assets/…`, and the site that is there answers. One problem for each such host.
///
/// An API or a webhook needs no file, so a route with no page under it is never a problem, whatever files the site has.
/// The files of a generated page are the ones its HTML asks for ([`asked_for`]). Those of a page the Worker renders are not known before it is
/// rendered, so there every file the build made for pages counts.
pub(crate) fn missing_files(
    domains: &[String],
    routes: &[String],
    pages: &Pages,
    mut html_for: impl FnMut(&str) -> Result<String, String>,
) -> Result<Vec<Diagnostic>, String> {
    let mut hosts: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for route in routes {
        let (host, path) = split(route);
        hosts.entry(host).or_default().push(path);
    }
    let made_for_pages = |file: &str| {
        let file = file.strip_prefix(pages.base_path).unwrap_or(file);
        file.starts_with("/assets/") || file.starts_with("/static/") || file == "/sw.js"
    };
    let mut found = Vec::new();
    let mut loaded_html: HashMap<&str, String> = HashMap::new();
    // On a host that is a custom domain of this Worker, every path is this Worker's
    for (host, paths) in hosts
        .into_iter()
        .filter(|(host, _)| !domains.iter().any(|d| d == host))
    {
        let outside: Vec<&str> = pages
            .files
            .iter()
            .map(String::as_str)
            .filter(|file| made_for_pages(file) && !paths.iter().any(|path| matches(path, file)))
            .collect();
        if outside.is_empty() {
            continue;
        }
        let index: HashMap<&str, &str> = outside.iter().map(|&file| (&file[1..], file)).collect();
        let rendered: Vec<&str> = pages
            .rendered
            .iter()
            .map(String::as_str)
            .filter(|page| paths.iter().any(|path| reaches(path, page)))
            .collect();
        let mut needing = rendered.clone();
        let mut needed: Vec<&str> = if rendered.is_empty() {
            Vec::new()
        } else {
            outside.clone()
        };
        for url in pages
            .generated
            .iter()
            .map(String::as_str)
            .filter(|url| paths.iter().any(|path| matches(path, url)))
        {
            let html = match loaded_html.entry(url) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert(html_for(url)?),
            };
            let used = asked_for_indexed(url, html, &outside, &index);
            if !used.is_empty() {
                needing.push(url);
                needed.extend(used);
            }
        }
        if needing.is_empty() {
            continue;
        }
        needed.sort_unstable();
        needed.dedup();
        let mut folders: Vec<String> = needed
            .iter()
            .map(|file| {
                file[1..]
                    .split_once('/')
                    .map_or(file.to_string(), |(folder, _)| format!("/{folder}/*"))
            })
            .collect();
        folders.dedup();
        let may = if rendered.is_empty() {
            "use"
        } else {
            "may use"
        };
        found.push(
            Diagnostic::new(
                "deploy.route_files",
                CONFIG_RS,
                format!(
                    "the pages at {host} under this Worker's routes ({}) {may} files that no route covers ({}). A browser asks {host} for them, and the site that is there answers, not this Worker",
                    some(&needing),
                    some(&needed)
                ),
            )
            .key("triggers")
            .fix(format!(
                "Add {} (this takes these paths from the site that is at {host} now), or serve the pages at a host of their own with Worker::domains",
                folders.iter().map(|folder| format!("triggers::fetch(\"{host}{folder}\")")).collect::<Vec<_>>().join(" and ")
            )),
        );
    }
    Ok(found)
}

/// What the Worker answers and no route covers: Cloudflare sends the Worker the whole path, so a request for `/api/users`
/// never arrives at `/users`. One problem for each path, and one for all the generated pages. For a Worker whose routes
/// are its only public address.
pub(crate) fn unreachable(
    routes: &[String],
    endpoints: &[String],
    pages: &Pages,
) -> Vec<Diagnostic> {
    let outside = |path: &str, covered: fn(&str, &str) -> bool| {
        !routes.iter().any(|route| covered(split(route).1, path))
    };
    let mut methods: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let endpoints = endpoints
        .iter()
        .filter_map(|endpoint| endpoint.split_once(':'));
    for (method, path) in pages
        .rendered
        .iter()
        .map(|page| ("GET", page.as_str()))
        .chain(endpoints)
        .filter(|(_, path)| outside(path, reaches))
    {
        let known = methods.entry(path).or_default();
        if !known.contains(&method) {
            known.push(method);
        }
    }
    let problem = |what: &str, path: &str| {
        Diagnostic::new(
            "deploy.unreachable_route",
            CONFIG_RS,
            format!("{what} not covered by any route of this Worker ({}), and it has no other public address, so no request arrives there. Cloudflare sends the Worker the full path of a request and takes nothing off", routes.join(", ")),
        )
        .key("triggers")
        .fix(suggested(routes, path, pages.base_path))
    };
    let mut found: Vec<Diagnostic> = methods
        .iter()
        .map(|(path, methods)| problem(&format!("{} {path} is", methods.join(" and ")), path))
        .collect();
    let generated: Vec<&str> = pages
        .generated
        .iter()
        .map(String::as_str)
        .filter(|url| outside(url, matches))
        .collect();
    if let [first, ..] = generated[..] {
        found.push(problem(
            &format!(
                "the generated {} {} {}",
                if generated.len() == 1 {
                    "page"
                } else {
                    "pages"
                },
                some(&generated),
                if generated.len() == 1 { "is" } else { "are" }
            ),
            first,
        ));
    }
    found
}

/// How to bring `path` under one of `routes`: the paths it may have been meant to be, and the other ways.
fn suggested(routes: &[String], path: &str, base: &str) -> String {
    // The manifest has the paths without the base path
    let in_site = |path: &str| path.strip_prefix(base).unwrap_or(path).to_string();
    let written = in_site(path);
    let paths: Vec<String> = routes.iter().map(|route| in_site(split(route).1)).collect();
    let mut meant: Vec<String> = Vec::new();
    for route in paths.iter().filter(|route| {
        !["/assets/", "/static/"]
            .iter()
            .any(|files| route.starts_with(files))
    }) {
        // Under /api/*, /users may be meant to be /api/users. /api itself is not under it, and /api/api is nobody's wish
        let Some(folder) = route
            .strip_suffix("/*")
            .filter(|folder| !folder.is_empty() && *folder != written && written != "/")
        else {
            continue;
        };
        let full = format!("{folder}{written}");
        if !meant.contains(&full) {
            meant.push(full);
        }
    }
    let host = split(&routes[0]).0;
    let other = format!("add a route that covers it, such as triggers::fetch(\"{host}{}\"). A path that only another Worker calls through a service binding can be in a Worker of its own, with .workers_dev(false) and no route", path.split_once('{').map_or(path.to_string(), |(fixed, _)| format!("{fixed}*")));
    match meant.is_empty() {
        true => format!("{}{}", other[..1].to_uppercase(), &other[1..]),
        false => format!(
            "Did you mean {}? Write the full path in the manifest{}. Otherwise {other}",
            meant.join(" or "),
            match base {
                "" => String::new(),
                base => format!(", without the base path {base}"),
            }
        ),
    }
}

/// The routes under which the Worker answers nothing, neither a path of the manifest nor a file: what is likely a wrong
/// path in one of the two. A warning: middleware may answer there, and files may come later.
pub(crate) fn unused(routes: &[String], endpoints: &[String], pages: &Pages) -> Vec<Diagnostic> {
    let endpoints: Vec<&str> = endpoints
        .iter()
        .filter_map(|endpoint| endpoint.split_once(':'))
        .map(|(_, path)| path)
        .collect();
    routes
        .iter()
        .filter(|route| {
            let route = split(route).1;
            !pages.rendered.iter().map(String::as_str).chain(endpoints.iter().copied()).any(|path| reaches(route, path))
                && !pages.generated.iter().chain(pages.files).any(|path| matches(route, path))
        })
        .map(|route| {
            let mut found = Diagnostic::new("deploy.unused_route", CONFIG_RS, format!("the Worker has nothing under its route {route}: no page, form, API, webhook or file is at a path it covers. Cloudflare sends the Worker the full path of a request and takes nothing off")).key("triggers");
            found.severity = Severity::Warning;
            found
        })
        .collect()
}

/// The first three, and how many more.
fn some(list: &[&str]) -> String {
    match list {
        [a, b, c, _, ..] => format!("{a}, {b}, {c} and {} more", list.len() - 3),
        _ => list.join(", "),
    }
}

/// Whether the site's code declares sessions (`Sessions::kv(…)`), as far as its text says. For `hermet check --deploy`
/// alone, which has no build: a test's code counts too. A build and a deploy know it from the built Worker.
pub(crate) fn sessions_in_source(dir: &Path) -> bool {
    fn any(folder: &Path) -> bool {
        let Ok(entries) = fs::read_dir(folder) else {
            return false;
        };
        entries.flatten().any(|entry| {
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => any(&path),
                Ok(kind) if kind.is_file() && path.extension().is_some_and(|e| e == "rs") => {
                    fs::read_to_string(&path).is_ok_and(|text| {
                        text.lines().any(|line| {
                            line.split("//")
                                .next()
                                .is_some_and(|code| code.contains("Sessions::kv("))
                        })
                    })
                }
                _ => false,
            }
        })
    }
    any(&dir.join("src"))
}

/// Why a site with sessions stops: a host of its routes where the session cookie is shared with whatever else is served
/// there, and that the mode does not name in `Worker::shared_session_hosts`.
pub(crate) fn sessions_not_agreed(
    domains: &[String],
    routes: &[String],
    agreed: &[String],
    base: &str,
) -> Option<Diagnostic> {
    let mut hosts: Vec<&str> = routes
        .iter()
        .map(|route| split(route).0)
        .filter(|host| !domains.iter().chain(agreed).any(|d| d == host))
        .collect();
    hosts.sort_unstable();
    hosts.dedup();
    if hosts.is_empty() {
        return None;
    }
    let names = agreed
        .iter()
        .map(String::as_str)
        .chain(hosts.iter().copied())
        .map(|host| format!("\"{host}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let cookie = format!("__Host-hermet-session{}", base_path::cookie_suffix(base));
    let other = if base.is_empty() {
        "Another Hermet site there has a cookie of the same name: a login on one ends the login on the other"
    } else {
        "A Hermet site at another base path there has a cookie of another name, so a login on one does not end the login on the other. That does not keep either site from what the other can do with the cookies of the host"
    };
    Some(
        Diagnostic::new(
            "deploy.route_sessions",
            CONFIG_RS,
            format!(
                "this site has sessions and a route at {}, and its session cookie ({cookie}, Path=/) belongs to the whole host, not to the route's path. Everything served there receives the cookie, and its pages can send requests to this site as the visitor. {other}",
                hosts.join(", ")
            ),
        )
        .key("triggers")
        .fix(format!("If you trust everything that is served there, say so on the Worker: .shared_session_hosts([{names}]). Otherwise give this Worker a host of its own with Worker::domains")),
    )
}

/// What to say when a host sends `{base}` alone, which the route `{base}/*` does not match, somewhere else than to `{base}/` with
/// its query: `None` when it goes there. It is the site that is at the host which answers it, or a Redirect Rule, and
/// neither is Hermet's to change, so it is only said: a login of Cloudflare Access or a rule that is not in effect yet gives
/// another answer too.
pub(crate) fn without_slash(api: &Api, host: &str, base: &str) -> Option<String> {
    slash_problem(host, base, api.visit(host, &format!("{base}?{QUERY}")))
}

/// The query [`without_slash`] asks with.
const QUERY: &str = "hermet-check=1";

/// [`without_slash`] for the answer: the status and `Location`.
fn slash_problem(
    host: &str,
    base: &str,
    answer: Result<(u16, Option<String>), String>,
) -> Option<String> {
    let address = format!("https://{host}{base}");
    let found = match answer {
        Ok((status, Some(to))) if (300..400).contains(&status) => {
            let to = to.strip_prefix(&format!("https://{host}")).unwrap_or(&to);
            let (path, query) = to.split_once('?').unwrap_or((to, ""));
            if path.strip_suffix('/') == Some(base) {
                if query == QUERY {
                    return None;
                }
                format!(
                    "goes to {base}/ without the query of the request ({address}?a=1 loses ?a=1)"
                )
            } else {
                format!("goes to {path} (status {status})")
            }
        }
        Ok((status, _)) => format!("answers with status {status}"),
        Err(why) => format!("could not be opened ({why})"),
    };
    Some(format!("{address} {found}. The route of this Worker begins at {base}/, so the site at {host} answers {base} alone. Have it redirect to {base}/ and keep the query: in that site, or with a Redirect Rule of the zone. If you have just set this up, or the address is behind a login, open it in a browser to check"))
}

/// What a deploy does with the routes.
#[derive(Debug, Default)]
pub(crate) struct Plan {
    /// The routes to add: the ID of the zone and the pattern
    add: Vec<(String, String)>,
    /// The routes to remove (`triggers::fetch_detached`): the ID of the zone, the ID of the route and the pattern
    remove: Vec<(String, String, String)>,
    /// The routes to remove that are not there
    pub(crate) gone: Vec<String>,
    /// This Worker's routes, in the zones that were read, that are written nowhere: they stay
    pub(crate) undeclared: Vec<String>,
    /// What a route to be added shares paths with
    pub(crate) notes: Vec<String>,
}

impl Plan {
    /// The patterns of the routes to remove.
    pub(crate) fn removed(&self) -> Vec<String> {
        self.remove
            .iter()
            .map(|(.., route)| route.clone())
            .collect()
    }
}

/// Cloudflare's code for a pattern that already has a route, of any Worker
const PATTERN_EXISTS: i64 = 10020;

const PERMISSION: &str = "Workers Routes: Edit on the zone of each route";

/// A route as Cloudflare has it.
struct Route {
    id: Option<String>,
    pattern: String,
    worker: Option<String>,
}

/// The routes of a zone.
fn in_zone(api: &Api, zone: &str) -> Result<Vec<Route>, String> {
    let reply = api.call_root(&format!("/zones/{zone}/workers/routes"))?;
    if !reply.ok() {
        return Err(access::described(&reply, PERMISSION));
    }
    // Read as "no routes", an answer in another form would hide a route that is not free
    let read = match reply.result() {
        Some(Json::Arr(list)) => list
            .iter()
            .map(|r| {
                let text = |key: &str| {
                    r.get(key)
                        .and_then(Json::str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                };
                Some(Route {
                    id: text("id").filter(|id| id.chars().all(|c| c.is_ascii_alphanumeric())),
                    pattern: text("pattern")?,
                    worker: text("script"),
                })
            })
            .collect::<Option<Vec<_>>>(),
        _ => None,
    };
    read.ok_or("Cloudflare's answer was not in the expected form".to_string())
}

/// Reads the routes of the zones of `routes` and `detached` and says what a deploy adds and removes. Writes nothing.
/// `Err` stops the deploy: a zone or its routes cannot be read, or a pattern is another Worker's.
pub(crate) fn plan(
    api: &Api,
    worker: &str,
    routes: &[String],
    detached: &[String],
) -> Result<Plan, String> {
    let mut plan = Plan::default();
    let mut zones = access::Zones::default();
    // The routes of each zone, read once
    let mut there: BTreeMap<String, Vec<Route>> = BTreeMap::new();
    let mut taken = Vec::new();
    for route in routes.iter().chain(detached) {
        let (host, path) = split(route);
        let Some((name, id)) = zones.of(api, host) else {
            return Err(format!("the token does not show the zone of {host}, so what is at the route {route} is not known. The host must be in a zone of the same Cloudflare account, and the token needs Zone: Read and Workers Routes: Edit on that zone"));
        };
        if !there.contains_key(&id) {
            let read = in_zone(api, &id).map_err(|why| {
                format!("the Workers routes of the zone {name} could not be read: {why}")
            })?;
            plan.undeclared.extend(
                read.iter()
                    .filter(|r| {
                        r.worker.as_deref() == Some(worker)
                            && !routes.contains(&r.pattern)
                            && !detached.contains(&r.pattern)
                    })
                    .map(|r| r.pattern.clone()),
            );
            there.insert(id.clone(), read);
        }
        let here = &there[&id];
        let remove = detached.contains(route);
        match here.iter().find(|r| r.pattern == *route) {
            Some(Route {
                worker: Some(owner),
                id: route_id,
                ..
            }) if owner == worker => {
                if remove {
                    let route_id = route_id.clone().ok_or(format!(
                        "Cloudflare's answer about the route {route} has no ID to remove it by"
                    ))?;
                    plan.remove.push((id.clone(), route_id, route.clone()));
                }
                continue;
            }
            Some(Route {
                worker: Some(owner),
                ..
            }) => taken.push(format!("{route} is a route of the Worker {owner}")),
            Some(_) => taken.push(format!(
                "{route} is a route with no Worker, which keeps these requests from every Worker"
            )),
            None if remove => plan.gone.push(route.clone()),
            None => plan.add.push((id.clone(), route.clone())),
        }
        // Cloudflare gives a request to the most specific pattern that matches, so a route that is free can still share
        // paths with another. Said when a route is added, not at every deploy after it
        if plan.add.last().is_some_and(|(_, added)| added == route) {
            for other in here
                .iter()
                .filter(|r| r.worker.as_deref() != Some(worker) && shares(&r.pattern, host, path))
            {
                let owner = other
                    .worker
                    .as_ref()
                    .map_or("no Worker".to_string(), |owner| {
                        format!("the Worker {owner}")
                    });
                plan.notes.push(format!("{route} shares paths with {} ({owner}). Cloudflare gives each request to the more specific of the two", other.pattern));
            }
        }
    }
    if !taken.is_empty() {
        return Err(format!("{}. No route was changed. hermet deploy neither takes over nor removes a route that is not this Worker's. Change it in the Cloudflare dashboard, or take it out of {CONFIG_RS}", taken.join("; ")));
    }
    Ok(plan)
}

/// Whether a pattern as Cloudflare has it (`https://*.example.com/*`) matches some path of `host` that `path` matches.
fn shares(pattern: &str, host: &str, path: &str) -> bool {
    let pattern = pattern.split_once("://").map_or(pattern, |(_, rest)| rest);
    let (its_host, its_path) = split(pattern);
    let its_host = its_host.to_ascii_lowercase();
    let same_host = match its_host.strip_prefix('*') {
        Some(end) => host.ends_with(end),
        None => host == its_host,
    };
    same_host && meet(if its_path.is_empty() { "/" } else { its_path }, path)
}

/// Adds the routes of the plan and then removes the ones it gives up, one after the other: a route that takes the place of
/// another is there before the other goes. Nothing is sent when there is nothing to change. `Err`: what failed, with what
/// was done before it, which stays.
pub(crate) fn apply(api: &Api, worker: &str, plan: &Plan) -> Result<(), String> {
    let mut done: Vec<String> = Vec::new();
    let stopped = |why: String, done: &[String]| {
        let all: Vec<String> = plan
            .add
            .iter()
            .map(|(_, route)| format!("{route} added"))
            .chain(
                plan.remove
                    .iter()
                    .map(|(.., route)| format!("{route} removed")),
            )
            .collect();
        let left: Vec<String> = all[done.len()..]
            .iter()
            .map(|change| {
                change
                    .replace(" added", " (to add)")
                    .replace(" removed", " (to remove)")
            })
            .collect();
        format!(
            "{why}. Done before it, and it stays: {}. Not done: {}",
            if done.is_empty() {
                "none".to_string()
            } else {
                done.join(", ")
            },
            left.join(", ")
        )
    };
    for (zone, route) in &plan.add {
        let body = format!(
            "{{\"pattern\":{},\"script\":{}}}",
            hermet_build::diag::json_string(route),
            hermet_build::diag::json_string(worker)
        );
        let reply = api.call_zone(
            "POST",
            &format!("/zones/{zone}/workers/routes"),
            Body::Json(&body),
        );
        // The list can miss a route made a moment before (seen on 2026-12-30, right after a deploy that had stopped), and
        // then the route is refused as one that exists. It is as declared when it is this Worker's
        let there = || {
            in_zone(api, zone).is_ok_and(|read| {
                read.iter()
                    .any(|r| r.pattern == *route && r.worker.as_deref() == Some(worker))
            })
        };
        if !reply
            .as_ref()
            .is_ok_and(|r| r.codes().contains(&PATTERN_EXISTS) && there())
        {
            sent(reply).map_err(|why| stopped(format!("{route}: {why}"), &done))?;
        }
        done.push(format!("{route} added"));
    }
    for (zone, id, route) in &plan.remove {
        let path = format!("/zones/{zone}/workers/routes/{id}");
        remove(api, worker, &path, route)
            .map_err(|why| stopped(format!("{route}: {why}"), &done))?;
        done.push(format!("{route} removed"));
    }
    Ok(())
}

/// Removes a route, once it is read again: it can have been given to another Worker since the plan, under the same ID.
fn remove(api: &Api, worker: &str, path: &str, route: &str) -> Result<(), String> {
    let now = api.call_root(path)?;
    if now.status == 404 {
        return Ok(());
    }
    if !now.ok() {
        return Err(access::described(&now, PERMISSION));
    }
    let text = |key: &str| now.result().and_then(|r| r.get(key)).and_then(Json::str);
    if (text("script"), text("pattern")) != (Some(worker), Some(route)) {
        return Err("it is not this Worker's any more, so it was not removed".to_string());
    }
    sent(api.call_zone("DELETE", path, Body::None))
}

fn sent(reply: Result<Reply, String>) -> Result<(), String> {
    match reply? {
        reply if reply.ok() => Ok(()),
        reply => Err(access::described(&reply, PERMISSION)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn patterns_and_pages() {
        for (route, path, expected) in [
            ("/api/*", "/api/users", true),
            ("/api/*", "/api/", true),
            ("/api/*", "/api", false),
            ("/api/*", "/apix", false),
            ("/api*", "/apix", true),
            ("/api", "/api", true),
            ("/api", "/api/", false),
        ] {
            assert_eq!(matches(route, path), expected, "{route} {path}");
        }
        for (route, page, expected) in [
            ("/docs/*", "/docs/{slug}", true),
            ("/docs/*", "/{section}/{page}", true),
            ("/docs/*", "/docs", false),
            ("/docs/*", "/about", false),
            ("/docs/a/*", "/docs/{slug}/edit", true),
            ("/hook", "/{slug}", true),
            ("/hook", "/docs/{slug}", false),
            // What is written after a parameter counts too, and a parameter is one segment that is not empty
            ("/api/v1/*", "/{lang}/docs/{slug}", false),
            ("/en/docs/*", "/{lang}/docs/{slug}", true),
            ("/en/do*", "/{lang}/docs/{slug}", true),
            ("/en/docs/a/*", "/{lang}/docs/{slug}", false),
            ("/en//*", "/{lang}/{slug}/edit", false),
            ("/en/docs", "/{lang}/docs/{slug}", false),
            ("/en/docs/a", "/{lang}/docs/{slug}", true),
        ] {
            assert_eq!(reaches(route, page), expected, "{route} {page}");
        }
        for (pattern, expected) in [
            ("*.example.com/*", true),
            ("*example.com/*", true),
            ("https://shop.example.com/api/users", true),
            ("shop.example.com/apix", false),
            ("shop.example.com", false),
            ("example.com/*", false),
            ("*.example.org/*", false),
        ] {
            assert_eq!(
                shares(pattern, "shop.example.com", "/api/*"),
                expected,
                "{pattern}"
            );
        }
    }

    #[test]
    fn every_path_is_under_a_route() {
        let check = |routes: &[&str], endpoints: &[&str], rendered: &[&str], generated: &[&str]| {
            unreachable(
                &list(routes),
                &list(endpoints),
                &Pages {
                    rendered: &list(rendered),
                    generated: &list(generated),
                    files: &[],
                    base_path: "",
                },
            )
        };
        const API: &str = "example.com/api/*";
        for (routes, path, covered) in [
            (&[API][..], "/api/users", true),
            (&[API], "/users", false),
            (&[API], "/api/users/{id}", true),
            (&[API], "/users/{id}", false),
            (&[API], "/api", false),
            (&[API, "example.com/api"], "/api", true),
            (&[API], "/apiary/users", false),
            (&[API, "example.com/hooks/*"], "/hooks/payment", true),
            (&[API, "example.org/hooks/*"], "/hooks/payment", true),
        ] {
            for method in ["GET", "POST"] {
                let found = check(routes, &[&format!("{method}:{path}")], &[], &[]);
                assert_eq!(found.is_empty(), covered, "{routes:?} {path}: {found:?}");
                assert!(
                    found.iter().all(|d| (d.severity, d.code)
                        == (Severity::Error, "deploy.unreachable_route")
                        && d.message
                            .starts_with(&format!("{method} {path} is not covered by any route"))),
                    "{found:?}"
                );
            }
        }
        // One that is covered does not speak for the others: each path is a problem of its own, with all its methods
        let found = check(
            &[API],
            &[
                "GET:/api/users",
                "GET:/orders",
                "POST:/orders",
                "POST:/hook",
            ],
            &["/", "/orders"],
            &["/docs/", "/about"],
        );
        let said: Vec<&str> = found
            .iter()
            .map(|d| d.message.split(" not covered").next().unwrap())
            .collect();
        assert_eq!(
            said,
            [
                "GET / is",
                "POST /hook is",
                "GET and POST /orders is",
                "the generated pages /docs/, /about are"
            ]
        );
        // The likely mistake is named, and only where it makes sense
        let fix = |routes: &[&str], path: &str| {
            check(routes, &[&format!("GET:{path}")], &[], &[])[0]
                .fix
                .clone()
                .unwrap()
        };
        assert!(fix(&[API], "/users").starts_with("Did you mean /api/users? "));
        assert!(fix(
            &[
                API,
                "example.com/v2/*",
                "example.org/api/*",
                "example.com/assets/*",
                "example.com/hook"
            ],
            "/users/{id}"
        )
        .starts_with("Did you mean /api/users/{id} or /v2/users/{id}? "));
        assert!(fix(&[API], "/users/{id}").contains("triggers::fetch(\"example.com/users/*\")"));
        assert!(fix(&[API], "/api").starts_with(
            "Add a route that covers it, such as triggers::fetch(\"example.com/api\")"
        ));
    }

    #[test]
    fn a_route_with_nothing_under_it() {
        let files = list(&["/assets/app.1.js"]);
        let check = |routes: &[&str], endpoints: &[&str], rendered: &[&str]| {
            let generated = ["/docs/".to_string()];
            unused(
                &list(routes),
                &list(endpoints),
                &Pages {
                    rendered: &list(rendered),
                    generated: &generated,
                    files: &files,
                    base_path: "",
                },
            )
            .iter()
            .map(|d| {
                (
                    d.severity,
                    d.message
                        .contains("nothing under its route example.com/api/*:"),
                )
            })
            .collect::<Vec<_>>()
        };
        assert_eq!(
            check(&["example.com/api/*"], &["GET:/users"], &["/"]),
            [(Severity::Warning, true)]
        );
        assert!(check(
            &[
                "example.com/api/*",
                "example.com/assets/*",
                "example.com/docs/*"
            ],
            &["GET:/api/users"],
            &[]
        )
        .is_empty());
        assert!(check(&["example.com/api/*"], &[], &["/api/{page}"]).is_empty());
    }

    #[test]
    fn files_of_pages_under_a_route() {
        let files = list(&[
            "/assets/app.1.js",
            "/static/fonts.2.css",
            "/static/logo.3.svg",
            "/robots.txt",
            "/docs/index.html",
        ]);
        let check =
            |domains: &[&str], routes: &[&str], rendered: &[&str], generated: &[(&str, &str)]| {
                let urls: Vec<String> = generated.iter().map(|(url, _)| url.to_string()).collect();
                let html_map: HashMap<&str, &str> = generated.iter().copied().collect();
                missing_files(
                    &list(domains),
                    &list(routes),
                    &Pages {
                        rendered: &list(rendered),
                        generated: &urls,
                        files: &files,
                        base_path: "",
                    },
                    |url| Ok(html_map[url].to_string()),
                )
                .unwrap()
                .iter()
                .map(|d| format!("{} | {}", d.message, d.fix.clone().unwrap()))
                .collect::<Vec<_>>()
            };
        // An API alone: the pages are elsewhere, and the files are not needed under the route
        assert!(check(&[], &["example.com/api/*"], &["/", "/docs/{slug}"], &[]).is_empty());
        // A page the Worker renders. A custom domain on another host does not help: the browser asks the page's host
        for domains in [&[][..], &["shop.example.com"]] {
            let found = check(
                domains,
                &["example.com/docs/*"],
                &["/", "/docs/{slug}"],
                &[],
            );
            assert_eq!(found.len(), 1, "{found:?}");
            assert!(found[0].contains("the pages at example.com under this Worker's routes (/docs/{slug}) may use files that no route covers (/assets/app.1.js, /static/fonts.2.css, /static/logo.3.svg)"), "{found:?}");
            assert!(found[0].contains("Add triggers::fetch(\"example.com/assets/*\") and triggers::fetch(\"example.com/static/*\")"), "{found:?}");
        }
        // Covered on the page's own host: by routes, or as a domain. Routes on another host do not count
        assert!(check(
            &[],
            &[
                "example.com/docs/*",
                "example.com/assets/*",
                "example.com/static/*"
            ],
            &["/docs/{slug}"],
            &[]
        )
        .is_empty());
        assert!(check(
            &["example.com"],
            &["example.com/docs/*"],
            &["/docs/{slug}"],
            &[]
        )
        .is_empty());
        assert_eq!(
            check(
                &[],
                &[
                    "example.com/docs/*",
                    "example.org/assets/*",
                    "example.org/static/*"
                ],
                &["/docs/{slug}"],
                &[]
            )
            .len(),
            1
        );
        // A generated page: only the files its HTML names
        let found = check(
            &[],
            &["example.com/docs/*"],
            &[],
            &[
                ("/docs/", "<img src=\"/static/logo.3.svg\">"),
                ("/about", "<script src=\"/assets/app.1.js\">"),
            ],
        );
        assert_eq!(found.len(), 1);
        assert!(
            found[0].contains("(/docs/) use files that no route covers (/static/logo.3.svg)")
                && !found[0].contains("assets"),
            "{found:?}"
        );
        assert!(check(
            &[],
            &["example.com/docs/*"],
            &[],
            &[("/docs/", "<p>text</p>")]
        )
        .is_empty());
    }

    #[test]
    fn only_what_a_page_asks_for_counts() {
        let files = [
            "/sw.js",
            "/assets/app.1.js",
            "/static/logo.3.svg",
            "/static/big.4.svg",
        ];
        let asked = |html: &str| asked_for("/docs/a", html, &files).join(" ");
        for text in [
            "<code>/sw.js</code>",
            "<p>&lt;script src=\"/assets/app.1.js\"&gt;</p>",
            "<!-- <script src=\"/assets/app.1.js\"></script> -->",
            "<img alt=\"/static/logo.3.svg\" src=\"https://example.org/static/logo.3.svg\">",
            "<script type=\"application/ld+json\">{\"text\":\"/sw.js\"}</script>",
        ] {
            assert_eq!(asked(text), "", "{text}");
        }
        for (html, expected) in [
            ("<script>{const u=\"/sw.js\"}</script>", "/sw.js"),
            ("<script type=\"importmap\">{\"imports\":{\"app\":\"/assets/app.1.js\"}}</script>", "/assets/app.1.js"),
            ("<script type=module src=/assets/app.1.js></script>", "/assets/app.1.js"),
            ("<img src=\"../static/logo.3.svg?x\" srcset=\"/static/logo.3.svg 1x, /static/big.4.svg 2x\">", "/static/big.4.svg /static/logo.3.svg"),
            // No space after the comma, and a comma in a URL
            ("<img srcset=\"/a.png 1x,/static/logo.3.svg 2x\">", "/static/logo.3.svg"),
            ("<link rel=preload as=image imagesrcset=\"/cdn/w=1,q=2/a.png 1x, /static/big.4.svg 2x\">", "/static/big.4.svg"),
            ("<style>a{background:url(\"/static/logo.3.svg\")}</style>", "/static/logo.3.svg"),
            ("<a href=\"/static/logo.3.svg\">the logo</a>", "/static/logo.3.svg"),
        ] {
            assert_eq!(asked(html), expected, "{html}");
        }
    }

    /// A site under a base path: the routes and the paths are the host's, and what is said of the manifest is the site's
    #[test]
    fn the_paths_of_a_site_under_a_base_path() {
        let files = list(&["/blog/assets/app.1.js", "/blog/robots.txt"]);
        let rendered = list(&["/blog/", "/blog/users/{id}"]);
        let pages = Pages {
            rendered: &rendered,
            generated: &[],
            files: &files,
            base_path: "/blog",
        };
        let whole = list(&["example.com/blog/*"]);
        assert!(unreachable(&whole, &list(&["POST:/blog/cart"]), &pages).is_empty());
        assert!(missing_files(&[], &whole, &pages, |_| unreachable!())
            .unwrap()
            .is_empty());
        assert!(unused(&whole, &[], &pages).is_empty());
        // A part of the site alone: its files are missing, and the path that was meant is named as the manifest has it
        let part = list(&["example.com/blog/v2/*", "example.com/blog/users/*"]);
        let found = missing_files(&[], &part, &pages, |_| unreachable!()).unwrap();
        assert!(
            found.len() == 1 && found[0].message.contains("(/blog/assets/app.1.js)"),
            "{found:?}"
        );
        let found = unreachable(&part, &list(&["POST:/blog/cart"]), &pages);
        let fixes: Vec<&str> = found.iter().filter_map(|d| d.fix.as_deref()).collect();
        assert!(
            fixes.iter().any(|fix| fix.starts_with("Did you mean /v2/cart or /users/cart? Write the full path in the manifest, without the base path /blog. Otherwise add a route that covers it, such as triggers::fetch(\"example.com/blog/cart\")")),
            "{fixes:?}"
        );
        // The session cookie is the base path's own, and the host still has to be named
        let found = sessions_not_agreed(&[], &whole, &[], "/blog").unwrap();
        assert!(
            found
                .message
                .contains("(__Host-hermet-session-8caafe4386f95803, Path=/)")
                && found.message.contains("a cookie of another name"),
            "{found:?}"
        );
    }

    #[test]
    fn the_address_without_the_slash() {
        let said = |status: u16, to: Option<&str>| {
            slash_problem("example.com", "/blog", Ok((status, to.map(str::to_string))))
        };
        for to in [
            "/blog/?hermet-check=1",
            "https://example.com/blog/?hermet-check=1",
        ] {
            assert_eq!(said(307, Some(to)), None);
        }
        for (status, to, words) in [
            (301, Some("/blog/"), "goes to /blog/ without the query"),
            (
                302,
                Some("https://login.example/x"),
                "goes to https://login.example/x (status 302)",
            ),
            (
                302,
                Some("https://example.com.evil.example/blog/?hermet-check=1"),
                "(status 302)",
            ),
            (200, None, "answers with status 200"),
            (404, None, "answers with status 404"),
        ] {
            let found = said(status, to).unwrap();
            assert!(
                found.contains(words) && found.contains("Redirect Rule"),
                "{found}"
            );
        }
        let found = slash_problem("example.com", "/blog", Err("timed out".to_string())).unwrap();
        assert!(found.contains("https://example.com/blog could not be opened (timed out)"));
    }

    /// The request of [`without_slash`]: no token, and the redirect is the answer
    #[test]
    fn the_address_is_opened_without_the_token() {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let base = format!("http://{}", server.local_addr().unwrap());
        let asked = std::thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            let mut text = Vec::new();
            let mut part = [0; 1024];
            while !text.ends_with(b"\r\n\r\n") {
                let n = stream.read(&mut part).unwrap();
                text.extend_from_slice(&part[..n]);
            }
            stream.write_all(b"HTTP/1.1 307 Temporary Redirect\r\nLocation: https://example.com/blog/?hermet-check=1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            String::from_utf8(text).unwrap().to_ascii_lowercase()
        });
        let api = Api::for_test(base, "acc", "the-token");
        assert_eq!(without_slash(&api, "example.com", "/blog"), None);
        let asked = asked.join().unwrap();
        assert!(
            asked.starts_with("get /site/example.com/blog?hermet-check=1 ")
                && !asked.contains("the-token")
                && !asked.contains("authorization"),
            "{asked}"
        );
    }

    #[test]
    fn sessions_need_the_hosts_named() {
        let stops = |domains: &[&str], routes: &[&str], agreed: &[&str]| {
            sessions_not_agreed(&list(domains), &list(routes), &list(agreed), "")
        };
        assert!(stops(&[], &[], &[]).is_none());
        assert!(
            stops(&["example.com"], &["example.com/api/*"], &[]).is_none(),
            "the whole host is this Worker's"
        );
        assert!(stops(&[], &["example.com/api/*"], &["example.com"]).is_none());
        // Another host is another decision
        let found = stops(
            &["shop.example.com"],
            &["example.com/api/*", "example.org/api/*", "example.org/hook"],
            &["example.com"],
        )
        .unwrap();
        assert_eq!(
            (found.severity, found.code),
            (Severity::Error, "deploy.route_sessions")
        );
        assert!(
            found.message.contains("a route at example.org, and")
                && found
                    .fix
                    .as_ref()
                    .unwrap()
                    .contains(".shared_session_hosts([\"example.com\", \"example.org\"])"),
            "{found:?}"
        );
    }

    #[test]
    fn missing_files_loads_html_lazily_and_at_most_once() {
        let files = list(&[
            "/assets/app.1.js",
            "/static/logo.3.svg",
            "/docs/index.html",
            "/about.html",
        ]);
        let generated = list(&["/docs/", "/about"]);
        let pages = Pages {
            rendered: &[],
            generated: &generated,
            files: &files,
            base_path: "",
        };

        // Custom domains cover all route hosts -> zero HTML loads
        let mut loads = 0usize;
        let diags = missing_files(
            &list(&["example.com"]),
            &list(&["example.com/docs/*"]),
            &pages,
            |_| {
                loads += 1;
                Ok(String::new())
            },
        )
        .unwrap();
        assert!(diags.is_empty());
        assert_eq!(loads, 0);

        // `outside` is empty (all asset paths covered by routes) -> zero HTML loads
        let mut loads = 0usize;
        let diags = missing_files(
            &[],
            &list(&[
                "example.com/docs/*",
                "example.com/assets/*",
                "example.com/static/*",
            ]),
            &pages,
            |_| {
                loads += 1;
                Ok(String::new())
            },
        )
        .unwrap();
        assert!(diags.is_empty());
        assert_eq!(loads, 0);

        // No generated page matches any route -> zero HTML loads
        let mut loads = 0usize;
        let diags = missing_files(&[], &list(&["example.com/api/*"]), &pages, |_| {
            loads += 1;
            Ok(String::new())
        })
        .unwrap();
        assert!(diags.is_empty());
        assert_eq!(loads, 0);

        // Multiple hosts matching the same generated page -> loaded at most once per URL
        let mut counts: HashMap<String, usize> = HashMap::new();
        let diags = missing_files(
            &[],
            &list(&["a.example.com/docs/*", "b.example.com/docs/*"]),
            &pages,
            |url| {
                *counts.entry(url.to_string()).or_default() += 1;
                Ok("<img src=\"/static/logo.3.svg\">".to_string())
            },
        )
        .unwrap();
        assert_eq!(diags.len(), 2);
        assert_eq!(counts.get("/docs/").copied(), Some(1));
        assert!(!counts.contains_key("/about"));

        // Loader error is propagated
        let err = missing_files(&[], &list(&["example.com/docs/*"]), &pages, |url| {
            Err(format!("cannot read .hermet/public{url}index.html: boom"))
        })
        .unwrap_err();
        assert_eq!(err, "cannot read .hermet/public/docs/index.html: boom");
    }

    #[test]
    fn asked_for_preserves_html_dedup_entities_and_script_types() {
        let files = [
            "/sw.js",
            "/assets/app.1.js",
            "/static/logo.3.svg",
            "/static/big.4.svg",
        ];
        let asked = |html: &str| asked_for("/docs/a", html, &files).join(" ");

        // First-attribute-wins deduplication (including mixed ASCII case)
        assert_eq!(
            asked("<img SRC=\"/other.png\" src=\"/static/logo.3.svg\">"),
            ""
        );
        assert_eq!(
            asked("<img src=\"/static/logo.3.svg\" SRC=\"/static/big.4.svg\">"),
            "/static/logo.3.svg"
        );
        assert_eq!(
            asked("<script TYPE=\"application/ld+json\" type=\"module\">\"/sw.js\"</script>"),
            ""
        );
        assert_eq!(
            asked("<script type=\"module\" TYPE=\"application/ld+json\">\"/sw.js\"</script>"),
            "/sw.js"
        );
        assert_eq!(
            asked("<div style=\"color:red\" STYLE=\"background:url('/static/logo.3.svg')\"></div>"),
            ""
        );

        // Entity-encoded attribute URLs and style attributes
        assert_eq!(
            asked("<img src=\"&#x2f;static/logo.3.svg?a=1&amp;b=2\">"),
            "/static/logo.3.svg"
        );
        assert_eq!(
            asked("<div style=\"background:url(&quot;/static/logo.3.svg&quot;)\"></div>"),
            "/static/logo.3.svg"
        );

        // srcset and imagesrcset with entity-encoded URLs and mixed case
        assert_eq!(
            asked("<IMG SRCSET=\"&#x2f;static/logo.3.svg 1x, /static/big.4.svg 2x\">"),
            "/static/big.4.svg /static/logo.3.svg"
        );
        assert_eq!(
            asked("<LINK rel=preload as=image IMAGESRCSET=\"/other.png 1x, &#x2f;static/big.4.svg?x=1&amp;y=2 2x\">"),
            "/static/big.4.svg"
        );

        // Inline <style> and executable vs non-executable <script>
        assert_eq!(
            asked("<STYLE>.hero{background:url(/static/logo.3.svg)}</STYLE>"),
            "/static/logo.3.svg"
        );
        assert_eq!(
            asked("<SCRIPT type=\"TEXT/JAVASCRIPT; charset=utf-8\">fetch('/sw.js')</SCRIPT>"),
            "/sw.js"
        );
        assert_eq!(
            asked("<script type=\"application/json\">{\"url\":\"/sw.js\"}</script>"),
            ""
        );
        // Non-executable script still checks src attribute, matching prerender::scan behavior
        assert_eq!(
            asked(
                "<script type=\"application/ld+json\" src=\"/assets/app.1.js\">\"/sw.js\"</script>"
            ),
            "/assets/app.1.js"
        );
    }

    #[test]
    #[ignore]
    fn route_validation_bench() {
        let mut files: Vec<String> = (0..75)
            .map(|i| format!("/assets/chunk-{i:03}.js"))
            .collect();
        files.extend((0..75).map(|i| format!("/static/img-{i:03}.svg")));
        let mut generated_urls: Vec<String> = Vec::with_capacity(200);
        let mut html_by_url: HashMap<String, String> = HashMap::with_capacity(200);
        for p in 0..200 {
            let mut html = String::with_capacity(16 * 1024);
            html.push_str("<!doctype html><html><head><meta charset=\"utf-8\">");
            html.push_str(&format!(
                "<link rel=\"stylesheet\" href=\"/static/img-{:03}.svg\">",
                p % 75
            ));
            html.push_str(&format!(
                "<script type=\"module\" src=\"/assets/chunk-{:03}.js\"></script>",
                p % 75
            ));
            html.push_str("</head><body>");
            // 294 elements in body + 6 above = 300 elements per page
            for e in 0..98 {
                html.push_str(&format!(
                    "<div class=\"item\" data-idx=\"{e}\"><a href=\"/docs/p{e:03}/\">Item {e}</a><img src=\"/other/icon-{e}.png\" alt=\"icon\"></div>"
                ));
            }
            html.push_str("</body></html>");
            let url = format!("/docs/p{p:03}/");
            generated_urls.push(url.clone());
            html_by_url.insert(url, html);
        }
        let routes = list(&["example.com/docs/*"]);
        let pages = Pages {
            rendered: &[],
            generated: &generated_urls,
            files: &files,
            base_path: "",
        };
        let start = std::time::Instant::now();
        let diags =
            missing_files(&[], &routes, &pages, |url| Ok(html_by_url[url].clone())).unwrap();
        let elapsed = start.elapsed();
        assert_eq!(diags.len(), 1);
        println!(
            "POST-FIX route_validation_bench: {:.2} ms | msg={}",
            elapsed.as_secs_f64() * 1000.0,
            diags[0].message
        );
    }
}
