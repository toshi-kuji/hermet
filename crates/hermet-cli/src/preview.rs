//! `hermet preview`: builds the site and puts it at an address of its own on Cloudflare (a Worker Preview), without a
//! change to what production serves (Issue #87).
//!
//! - **Nothing here changes production.** The writes are the public files (which wait for the deployment that names them),
//!   the Preview and its deployment. A Worker that does not exist is made without a version, with the addresses a first
//!   `hermet deploy` would give it. The addresses of a Worker that exists are read and never set.
//! - **Everything is read and compared before the first write**: whether the Worker has an address for Previews, what
//!   production connects to now ([`production::shared`]), and what the Preview has from before.
//! - The Preview's configuration is made from `default` (`hermet_config::evaluate_preview`), and the build is that of
//!   `default`. No build record is written, and the one in place is removed first, so `hermet deploy --no-build` cannot
//!   send this build to production.
//! - Cloudflare adds `X-Robots-Tag: noindex` on `workers.dev` and not on a custom domain, so it is added here to
//!   everything: to the public files by a rule of `_headers`, and to the Worker's responses by a module that stands before
//!   the built one ([`MAIN`]). Both are made when they are sent. Production's build has nothing of it.
//!
//! What the API does was tried on 2027-01-01: a deployment keeps the bindings of the one before (the first one has those
//! of the Worker's Previews Base) where it does not send them. Secrets stay by that. Any other binding that
//! `cloudflare.rs` does not name is removed, as it could be production's storage.

use std::{path::Path, process::ExitCode};

use hermet_build::{
    credentials,
    diag::json_string,
    target::{Addresses, Resolved},
    PUBLIC_DIR,
};
use hermet_syntax::display_text;

use crate::{
    access,
    api::{Api, Authentication, Body, Reply},
    assets, codes, d1,
    deploy::{self, Checked, Options},
    json::Json,
    production, record,
    token::TokenInput,
    workerd, Args,
};

/// The main module of a Preview's upload: the built Worker, with `X-Robots-Tag: noindex` on its responses. A response with
/// a WebSocket is passed on as it is.
const MAIN: (&str, &str) = ("hermet-preview.js", include_str!("preview.js"));

/// How every failure after the build ends.
const UNCHANGED: &str = "Production was not changed";

pub(crate) fn run(args: &[String]) -> Result<ExitCode, String> {
    match args.first().map(String::as_str) {
        Some("list") => list(&args[1..]),
        Some("delete") => delete(&args[1..]),
        _ => create(args),
    }
}

/// `--name`, and the options of every command that calls the API. There is no mode: Previews are made from `default`.
fn options<'a>(
    args: &'a [String],
    rest: &'a mut Vec<String>,
    command: &str,
) -> Result<(Option<&'a str>, Options<'a>), String> {
    let mut name = None;
    let mut args = Args::new(args);
    while let Some(arg) = args.next() {
        match arg {
            "--name" => name = Some(args.value(arg)?),
            "--mode" | "--env" => {
                return Err(format!(
                "{command}: {arg} is not an option here (Previews are made from the mode default)"
            ))
            }
            other => rest.push(other.to_string()),
        }
    }
    if name.is_some_and(|name| name.trim().is_empty()) {
        return Err(format!("{command}: --name is empty"));
    }
    let options = deploy::options(rest, command, true)?;
    if let Some(extra) = options.rest.first() {
        return Err(format!("{command}: unexpected argument: {extra}"));
    }
    Ok((name, options))
}

/// The branch the site folder is on. A CI checks out a commit without a branch for a pull request, and says the branch in
/// its environment (GitHub Actions, Workers Builds).
fn branch(dir: &Path) -> Option<String> {
    let current = credentials::command("git")
        .args(["branch", "--show-current"])
        .current_dir(dir)
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned());
    current
        .into_iter()
        .chain(
            ["GITHUB_HEAD_REF", "WORKERS_CI_BRANCH"].map(|n| std::env::var(n).unwrap_or_default()),
        )
        .map(|name| name.trim().to_string())
        .find(|name| !name.is_empty())
}

/// The Worker as the API has it (`GET /workers/workers/<name>`).
struct Worker {
    /// Its preview URLs are on, which Previews on `workers.dev` need
    workers_dev: bool,
    /// Production was deployed at least once
    deployed: bool,
    /// The bindings of its Previews Base: a new Preview starts with them
    base: Vec<(String, Json)>,
}

/// `None`: the account has no Worker of this name.
fn worker(api: &Api, name: &str) -> Result<Option<Worker>, String> {
    let reply = api.call("GET", &format!("/workers/workers/{name}"), &[], Body::None)?;
    if reply.codes().contains(&access::NO_SUCH_WORKER) {
        return Ok(None);
    }
    let result = ok(&reply)?;
    let Some(Json::Bool(workers_dev)) = result
        .get("subdomain")
        .and_then(|s| s.get("previews_enabled"))
    else {
        return Err(unexpected("the Worker's preview URLs"));
    };
    let deployed = match Deployed::of(result) {
        Deployed::At(_) => true,
        Deployed::Never => false,
        Deployed::Unknown => return Err(unexpected("whether the Worker was deployed")),
    };
    // A Worker without a Previews Base has no such field, and an empty one has no `env`
    let base = match result.get("previews_base_config") {
        None | Some(Json::Null) => Some(Vec::new()),
        Some(base @ Json::Obj(_)) if base.get("env").is_none() => Some(Vec::new()),
        Some(base) => bindings(base),
    };
    Ok(Some(Worker {
        workers_dev: *workers_dev,
        deployed,
        base: base.ok_or_else(|| unexpected("the bindings of the Worker's Previews settings"))?,
    }))
}

/// Whether the Worker has a custom domain that is for Previews too.
fn has_preview_domain(api: &Api, name: &str) -> Result<bool, String> {
    let path = format!("/workers/domains?service={name}");
    let reply = api.call("GET", &path, &[], Body::None)?;
    Ok(items(&reply, "the Worker's domains")?
        .iter()
        .any(|domain| domain.get("previews_enabled") == Some(&Json::Bool(true))))
}

/// `env` of the Previews Base or of a deployment, by name. `None` when it is not there, or when the type of one of them is
/// not said: a secret would be taken for a binding to remove.
fn bindings(of: &Json) -> Option<Vec<(String, Json)>> {
    match of.get("env")? {
        Json::Obj(env) => env
            .iter()
            .all(|(_, binding)| {
                let kind = binding.get("type").and_then(Json::str);
                kind.is_some_and(|kind| !kind.is_empty())
            })
            .then(|| env.clone()),
        _ => None,
    }
}

fn is_secret(binding: &Json) -> bool {
    let kind = binding.get("type").and_then(Json::str);
    kind.is_some_and(|kind| kind.starts_with("secret"))
}

/// `deployed_on` of a Worker or of a Preview. Cloudflare writes `null` for one that was never deployed, so an answer
/// without it does not say that.
enum Deployed {
    At(String),
    Never,
    Unknown,
}

impl Deployed {
    fn of(json: &Json) -> Deployed {
        match json.get("deployed_on") {
            Some(Json::Str(at)) if !at.is_empty() => Deployed::At(at.clone()),
            Some(Json::Null) => Deployed::Never,
            _ => Deployed::Unknown,
        }
    }
}

/// One Preview of the Worker, as the list has it.
struct Preview {
    id: String,
    name: String,
    urls: Vec<String>,
    deployed: Deployed,
}

impl Preview {
    fn of(json: &Json) -> Option<Preview> {
        let text = |key| json.get(key).and_then(Json::str).map(str::to_string);
        Some(Preview {
            // It goes into an address
            id: text("id").filter(|id| {
                !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            })?,
            name: text("name")?,
            urls: urls(json),
            deployed: Deployed::of(json),
        })
    }
}

fn urls(of: &Json) -> Vec<String> {
    of.get("urls")
        .map(Json::list)
        .unwrap_or_default()
        .iter()
        .filter_map(|url| url.str().map(str::to_string))
        .collect()
}

const PREVIEWS_PER_PAGE: usize = 100;

/// Fetches one page of a Worker's Previews. `Ok(None)` means Cloudflare reports `NO_SUCH_WORKER`.
fn fetch_previews_page(
    api: &Api,
    worker: &str,
    page: usize,
    per_page: usize,
) -> Result<Option<(Vec<Preview>, Option<usize>)>, String> {
    let path = format!("/workers/workers/{worker}/previews?page={page}&per_page={per_page}");
    let reply = api.call("GET", &path, &[], Body::None)?;
    if reply.codes().contains(&access::NO_SUCH_WORKER) {
        return Ok(None);
    }
    let raw = items(&reply, "the Worker's Previews")?;
    let mut parsed = Vec::with_capacity(raw.len());
    for item in raw {
        parsed.push(Preview::of(item).ok_or_else(|| unexpected("a Preview"))?);
    }
    Ok(Some((parsed, deploy::total_pages(&reply, per_page))))
}

/// The Worker's Previews. A Preview is looked for in this list by its whole name: the API also takes the text of an
/// address in the place of a name, and `feature-a` can be the address of a Preview named `feature/A`.
fn previews(api: &Api, worker: &str) -> Result<Vec<Preview>, String> {
    let Some((mut all, total_pages)) = fetch_previews_page(api, worker, 1, PREVIEWS_PER_PAGE)?
    else {
        return Ok(Vec::new());
    };
    if let Some(total_pages) = total_pages {
        if total_pages <= 1 {
            return Ok(all);
        }
        let pages: Vec<usize> = (2..=total_pages).collect();
        let rest = deploy::run_bounded(&pages, |&page| {
            fetch_previews_page(api, worker, page, PREVIEWS_PER_PAGE)
                .map(|opt| opt.map(|(items, _)| items))
        })?;
        for page_items in rest {
            let Some(page_items) = page_items else {
                break;
            };
            all.extend(page_items);
        }
        return Ok(all);
    }
    if all.len() < PREVIEWS_PER_PAGE {
        return Ok(all);
    }
    for page in 2.. {
        let Some((page_items, _)) = fetch_previews_page(api, worker, page, PREVIEWS_PER_PAGE)?
        else {
            break;
        };
        let done = page_items.len() < PREVIEWS_PER_PAGE;
        all.extend(page_items);
        if done {
            break;
        }
    }
    Ok(all)
}

/// Finds a Preview by its exact whole name (`preview.name == name`), stopping as soon as it is found.
fn find_preview(api: &Api, worker: &str, name: &str) -> Result<Option<Preview>, String> {
    let Some((page1, total_pages)) = fetch_previews_page(api, worker, 1, PREVIEWS_PER_PAGE)? else {
        return Ok(None);
    };
    let page1_len = page1.len();
    if let Some(found) = page1.into_iter().find(|preview| preview.name == name) {
        return Ok(Some(found));
    }
    if let Some(total_pages) = total_pages {
        if total_pages <= 1 {
            return Ok(None);
        }
        let remaining: Vec<usize> = (2..=total_pages).collect();
        for chunk in remaining.chunks(deploy::MAX_API_CONCURRENCY) {
            let pages = deploy::run_bounded(chunk, |&page| {
                fetch_previews_page(api, worker, page, PREVIEWS_PER_PAGE)
            })?;
            for page in pages {
                let Some((items, _)) = page else {
                    return Ok(None);
                };
                if let Some(found) = items.into_iter().find(|preview| preview.name == name) {
                    return Ok(Some(found));
                }
            }
        }
        return Ok(None);
    }
    if page1_len < PREVIEWS_PER_PAGE {
        return Ok(None);
    }
    for page in 2.. {
        let Some((items, _)) = fetch_previews_page(api, worker, page, PREVIEWS_PER_PAGE)? else {
            return Ok(None);
        };
        let done = items.len() < PREVIEWS_PER_PAGE;
        if let Some(found) = items.into_iter().find(|preview| preview.name == name) {
            return Ok(Some(found));
        }
        if done {
            return Ok(None);
        }
    }
    Ok(None)
}

fn ok(reply: &Reply) -> Result<&Json, String> {
    if !reply.ok() {
        return Err(access::described(reply, access::WORKERS_EDIT));
    }
    reply
        .result()
        .ok_or_else(|| unexpected("the Worker's Previews"))
}

/// A list of Cloudflare's answer. An answer that is no list is not an empty one.
fn items<'a>(reply: &'a Reply, what: &str) -> Result<&'a [Json], String> {
    match ok(reply)? {
        Json::Arr(items) => Ok(items),
        _ => Err(unexpected(what)),
    }
}

fn unexpected(what: &str) -> String {
    format!("Cloudflare's answer about {what} was not in the expected form")
}

fn failed(step: &str, why: &str, end: &str) -> Result<ExitCode, String> {
    println!("Failed: {step} ({why}). {end}");
    Ok(ExitCode::from(1))
}

/// What is known of the Worker and the Preview before anything is written.
struct Plan {
    worker: Option<Worker>,
    preview: Option<Preview>,
    /// The bindings the next deployment starts with
    before: Vec<(String, Json)>,
    /// The names of production's secrets, without its session keys. `None`: they could not be read
    production_secrets: Option<Vec<String>>,
}

/// Reads and compares. `Err` is the step that stopped, why, and lines that say what to do.
fn plan(
    api: &Api,
    me: &Resolved,
    production: &Resolved,
    worker_name: &str,
    preview_name: &str,
) -> Result<Plan, (&'static str, String, Vec<String>)> {
    let stop = |step| move |why: String| (step, why, Vec::new());
    let found = worker(api, worker_name).map_err(stop("the Worker"))?;
    let open = match &found {
        Some(worker) if worker.workers_dev => true,
        Some(_) => has_preview_domain(api, worker_name).map_err(stop("the Worker's domains"))?,
        None => production.addresses(None).preview_urls,
    };
    if !open {
        let config = hermet_build::CONFIG_RS;
        let deployed = found.as_ref().is_some_and(|worker| worker.deployed);
        let mut lines = vec![format!(
            "a domain of their own: .preview_domain(\"preview.example.com\") on the Worker in {config}, then hermet deploy{}",
            if deployed { "" } else { " (Cloudflare takes the domain once production has been deployed)" }
        )];
        lines.push(format!(
            "on workers.dev: .preview_urls(true){}. It also opens the preview URLs of production's own versions, which run with production's storage",
            if found.is_some() { ", then hermet deploy" } else { "" }
        ));
        return Err((
            "no address for Previews",
            format!("the Worker {worker_name} has no domain for Previews, and its preview URLs on workers.dev are off"),
            lines,
        ));
    }
    let shared = production::shared(api, worker_name, &me.sent_bindings())
        .map_err(|why| ("comparison with production", format!("what the Worker {worker_name} connects to now could not be read, so whether a Preview would share it is not known: {why}"), Vec::new()))?;
    if !shared.is_empty() {
        return Err((
            "comparison with production",
            "a Preview would read and write what production uses. Give Previews storage of their own".to_string(),
            shared,
        ));
    }
    let Some(worker) = found else {
        return Ok(Plan {
            worker: None,
            preview: None,
            before: Vec::new(),
            production_secrets: Some(Vec::new()),
        });
    };
    let read_preview = || -> Result<(Option<Preview>, Vec<(String, Json)>), (&'static str, String, Vec<String>)> {
        let preview = find_preview(api, worker_name, preview_name)
            .map_err(stop("the Worker's Previews"))?;
        let before = match &preview {
            Some(Preview {
                id,
                deployed: Deployed::At(_),
                ..
            }) => {
                // Without them, whether the Preview has its session key and what to remove is not known
                last_bindings(api, &latest_path(worker_name, id))
                    .map_err(stop("the Preview's last deployment"))?
            }
            // Taken for a first deployment, it would get a new session key and lose its secrets
            Some(Preview {
                deployed: Deployed::Unknown,
                ..
            }) => {
                return Err(stop("the Preview")(unexpected("whether it was deployed")));
            }
            _ => worker.base.clone(),
        };
        Ok((preview, before))
    };
    let ((preview, before), production_secrets) = if worker.deployed {
        let (preview_res, secrets) = std::thread::scope(|s| {
            let secrets = s.spawn(|| {
                api.call(
                    "GET",
                    &format!("/workers/scripts/{worker_name}/secrets"),
                    &[],
                    Body::None,
                )
                .ok()
                .filter(Reply::ok)
                .and_then(|r| r.result().and_then(deploy::secret_names))
            });
            let preview_res = read_preview();
            (
                preview_res,
                secrets.join().expect("secrets thread panicked"),
            )
        });
        (preview_res?, secrets)
    } else {
        (read_preview()?, Some(Vec::new()))
    };
    Ok(Plan {
        worker: Some(worker),
        preview,
        before,
        production_secrets: production_secrets.map(|names| {
            names
                .into_iter()
                .filter(|name| hermet_syntax::session_key_number(name).is_none())
                .collect()
        }),
    })
}

fn create(args: &[String]) -> Result<ExitCode, String> {
    const NOTHING_WRITTEN: &str = "Nothing was written to Cloudflare";
    let mut rest = Vec::new();
    let (name, options) = options(args, &mut rest, "preview")?;
    let dir = options.dir;
    let name = match name {
        Some(name) => name.to_string(),
        None => branch(&dir).ok_or("preview: the Git branch, which a Preview is named after, is not known here. Name it: hermet preview --name <name>")?,
    };
    let shown = display_text(&name);
    let auth = Authentication::prepare(&dir, options.input)?;
    let Some(Checked {
        me,
        production: Some(production),
        worker_build,
        mode,
        words,
    }) = deploy::guard_preview(&dir, true, deploy::NO_API)?
    else {
        return Ok(ExitCode::from(1));
    };
    let worker_name = deploy::worker_name(&me)?;
    println!("Preview: {shown}, of the Worker {worker_name}");

    let built = deploy::prepare_and_connect(auth, &me, &words, || {
        // From here on, what is in the site folder is a Preview's build. Without a record, no deploy sends it
        record::remove(&dir)?;
        if !deploy::run_build(
            &dir,
            &me,
            worker_build.as_deref(),
            &mode,
            false,
            NOTHING_WRITTEN,
        )? {
            return Ok(None);
        }
        let Some(built) = deploy::artifacts(&dir, &me, false, NOTHING_WRITTEN)? else {
            return Ok(None);
        };
        let workerd = workerd::Checked::default();
        let answers = deploy::manifest_checked(&dir, &me, &built, &workerd, NOTHING_WRITTEN)?;
        Ok(answers.map(|(sessions, paths)| (built, sessions, paths)))
    })?;
    let Some((api, (built, sessions, paths))) = built else {
        return Ok(ExitCode::from(1));
    };

    let plan = match plan(&api, &me, &production, &worker_name, &name) {
        Ok(plan) => plan,
        Err((step, why, lines)) => {
            println!("Failed: {step} ({why}). {NOTHING_WRITTEN}");
            for line in lines {
                println!("  - {line}");
            }
            return Ok(ExitCode::from(1));
        }
    };
    let updates = plan
        .preview
        .as_ref()
        .is_some_and(|preview| matches!(preview.deployed, Deployed::At(_)));
    let own = me.sent_bindings();
    let secrets = Secrets::of(&plan.before, updates, sessions, &own);
    let key_name = hermet_syntax::session_key_name(1);
    let key = match secrets.needs_key {
        true => Some(deploy::new_session_key()?),
        false => None,
    };
    let Secrets { kept, removed, .. } = secrets;
    let secrets: Vec<(&str, &str)> = key
        .iter()
        .map(|key| (key_name.as_str(), key.as_str()))
        .collect();

    // From here on, things are written
    if plan.worker.is_none() {
        if let Err(why) = make_worker(&api, &production, &worker_name, "")
            .and_then(|reply| ok(&reply).map(|_| ()))
        {
            return failed("the new Worker", &why, NOTHING_WRITTEN);
        }
        println!("{}", made(&worker_name));
    }
    let mut files: Vec<(String, Vec<u8>, &'static str)> = built
        .modules
        .iter()
        .map(|(name, module)| (name.clone(), module.bytes.clone(), module.mime))
        .collect();
    files.push((
        MAIN.0.to_string(),
        MAIN.1
            .replace("MAIN_MODULE", &built.main_module)
            .into_bytes(),
        "application/javascript+module",
    ));
    let mut every_file = true;
    let jwt = match &built.public {
        None => None,
        Some((entries, headers, redirects)) => {
            let uploaded = match assets::upload(&api, &worker_name, &dir.join(PUBLIC_DIR), entries)
            {
                Ok(uploaded) => uploaded,
                Err(why) => return failed("public file upload", &why, UNCHANGED),
            };
            println!(
                "Uploaded public files: sent {} ({} were already on Cloudflare)",
                uploaded.sent,
                entries.len() - uploaded.sent.min(entries.len())
            );
            let (text, all) =
                hermet_syntax::prerender::noindex_headers(headers.as_deref().unwrap_or_default());
            every_file = all;
            files.push(("_headers".to_string(), text.into_bytes(), "text/plain"));
            if let Some(text) = redirects {
                files.push((
                    "_redirects".to_string(),
                    text.clone().into_bytes(),
                    "text/plain",
                ));
            }
            Some(uploaded.jwt)
        }
    };
    let base = format!("/workers/workers/{worker_name}/previews");
    let observability = me.observability_json();
    let preview = match plan.preview {
        Some(preview) => {
            // A setting of the Preview, not of a deployment
            if let Some(json) = &observability {
                let body = format!("{{\"observability\":{json}}}");
                let path = format!("{base}/{}", preview.id);
                if let Err(why) = api
                    .call("PATCH", &path, &[], Body::Json(&body))
                    .and_then(|reply| ok(&reply).map(|_| ()))
                {
                    return failed("the Preview's observability", &why, UNCHANGED);
                }
            }
            preview
        }
        None => {
            let observability = observability
                .map(|json| format!(",\"observability\":{json}"))
                .unwrap_or_default();
            let body = format!("{{\"name\":{}{observability}}}", json_string(&name));
            let made = api
                .call("POST", &base, &[], Body::Json(&body))
                .and_then(|reply| {
                    Preview::of(ok(&reply)?).ok_or_else(|| unexpected("the new Preview"))
                });
            match made {
                Ok(preview) => preview,
                Err(why) => return failed("the new Preview", &why, UNCHANGED),
            }
        }
    };
    let modules: Vec<(String, &[u8], &'static str)> = files
        .iter()
        .map(|(name, bytes, mime)| (name.clone(), bytes.as_slice(), *mime))
        .collect();
    let send = |removed: &[String]| {
        let metadata = me.preview_metadata(MAIN.0, jwt.as_deref(), &secrets, &kept, removed);
        api.call(
            "POST",
            &format!("{base}/{}/deployments", preview.id),
            &[],
            Body::Files {
                metadata: &metadata,
                modules: &modules,
            },
        )
    };
    let deployed = match send(&removed) {
        // A Preview that was made without a Previews Base refuses to be told what to remove: there, what is not sent is
        // gone by itself. The API does not say which kind a Preview is. Any other refusal is the command's result
        Ok(reply) if refuses_removal(reply.json.as_ref(), &removed) => send(&[]),
        other => other,
    };
    let reply = match deployed {
        Ok(reply) if reply.ok() => reply,
        other => {
            let (why, explained) = match &other {
                Ok(reply) => {
                    let sent = codes::Upload {
                        worker: &worker_name,
                        modules: files
                            .iter()
                            .map(|(name, bytes, _)| (name.as_str(), bytes.len()))
                            .collect(),
                        vars: me.var_sizes(),
                        secrets: secrets.len(),
                    };
                    (
                        reply.describe_upload(key.is_some()),
                        codes::upload(&reply.codes(), &sent),
                    )
                }
                Err(why) => (why.clone(), Vec::new()),
            };
            println!("Failed: the Preview's deployment ({why}). {UNCHANGED}");
            for line in explained {
                println!("  {line}");
            }
            if !updates {
                println!("  the Preview {shown} exists without a deployment. The same command uses it again");
            }
            return Ok(ExitCode::from(1));
        }
    };
    let deployment = reply.result().cloned().unwrap_or(Json::Null);
    if !removed.is_empty() {
        // The deployment is there by now, so what it connects to is said as Cloudflare answers it
        let left: Option<Vec<String>> = match deployment.get("env") {
            Some(Json::Obj(env)) => Some(
                env.iter()
                    .map(|(name, _)| name.clone())
                    .filter(|name| removed.contains(name))
                    .collect(),
            ),
            _ => None,
        };
        let why = match left {
            Some(left) if left.is_empty() => None,
            Some(left) => Some(format!("it still has {}", left.join(", "))),
            None => Some(format!(
                "Cloudflare's answer does not say whether it still has {}",
                removed.join(", ")
            )),
        };
        if let Some(why) = why {
            println!(
                "Failed: bindings that {} does not give were to be taken off the Preview {shown}, and {why}. The Preview was deployed and may use them. {UNCHANGED}",
                hermet_build::CONFIG_RS
            );
            println!(
                "  delete the Preview, then make it again: hermet preview delete{}",
                d1::target_options(&format!(" --name {}", d1::shell_word(&shown)), None, &dir)
            );
            return Ok(ExitCode::from(1));
        }
    }

    println!(
        "{} the Preview {shown}",
        if updates { "Updated" } else { "Created" }
    );
    if key.is_some() {
        println!(
            "  session key: made for this Preview. Updates keep it, and production's is not used"
        );
    }
    for (what, urls) in [
        ("the latest deployment", preview.urls),
        ("this deployment", urls(&deployment)),
    ] {
        for url in urls {
            println!("  {what}: {}", address(&url, &me.base_path));
        }
    }
    // A Preview that had no deployment starts with what the Previews Base was when the Preview was made, and the base may
    // have another secret by now. The answer says what the deployment has
    let now = bindings(&deployment).unwrap_or(plan.before);
    let has = |name: &String| {
        own.iter().any(|(own, _)| own == name)
            || now
                .iter()
                .any(|(before, binding)| before == name && is_secret(binding))
    };
    match &plan.production_secrets {
        None => println!("  secrets: the names of production's could not be read, so whether this Preview lacks one is not known"),
        Some(names) => {
            let missing: Vec<&str> = names.iter().filter(|n| !has(n)).map(String::as_str).collect();
            if !missing.is_empty() {
                println!("  secrets that production has and this Preview does not: {}", missing.join(", "));
                println!("    for this Preview: {}", put_command("<KEY>", Some(&name), &dir));
                println!("    for the Previews made from now on: {}", put_command("<KEY>", None, &dir));
            }
        }
    }
    if paths.is_some_and(|paths| paths.access) {
        println!("  cloudflare_access: what has it answers 403 here, unless the same Access application protects this Preview's host");
    }
    let idle: Vec<&str> = [
        (!production.crons()?.is_empty(), "cron triggers"),
        (!production.queue_consumers().is_empty(), "queue consumers"),
    ]
    .into_iter()
    .filter_map(|(declared, what)| declared.then_some(what))
    .collect();
    if !idle.is_empty() {
        println!("  {} do not run in a Preview", idle.join(" and "));
    }
    if !every_file {
        println!("  noindex: _headers has no room for one more rule, so public files that no rule of it is for do not have X-Robots-Tag: noindex on a custom domain");
    }
    Ok(ExitCode::SUCCESS)
}

/// Makes the Worker, without a version, with the addresses a first `hermet deploy` would give it. `base`: one more field
/// of the request, with a comma before it.
fn make_worker(
    api: &Api,
    production: &Resolved,
    worker: &str,
    base: &str,
) -> Result<Reply, String> {
    let Addresses {
        workers_dev,
        preview_urls,
    } = production.addresses(None);
    let body = format!(
        "{{\"name\":{},\"subdomain\":{{\"enabled\":{workers_dev},\"previews_enabled\":{preview_urls}}}{base}}}",
        json_string(worker)
    );
    api.call("POST", "/workers/workers", &[], Body::Json(&body))
}

fn made(worker: &str) -> String {
    format!(
        "Worker {worker}: made, without a version. Production is first published by hermet deploy"
    )
}

/// The command that makes or updates this Preview.
fn preview_command(name: &str, dir: &Path) -> String {
    let name = format!(" --name {}", d1::shell_word(&display_text(name)));
    format!("hermet preview{}", d1::target_options(&name, None, dir))
}

/// The command that sets a secret for one Preview (`name`), or for those made from now on.
fn put_command(key: &str, name: Option<&str>, dir: &Path) -> String {
    let name = name
        .map(|name| format!(" --name {}", d1::shell_word(&display_text(name))))
        .unwrap_or_default();
    format!(
        "hermet secret put {key}{}",
        d1::target_options(&format!(" --preview{name}"), None, dir)
    )
}

/// `hermet secret put <KEY> --preview [--name <name>]`. Without a name, the secret goes into the Worker's Previews Base: a
/// Preview takes over what is there when it is made, and those that exist do not change. With one, it goes into a new
/// deployment of that Preview, which has the code and everything else of the one before.
///
/// Both requests are merged into what is there (checked on Cloudflare, 2027-01-01), so the other secrets and the Preview's
/// session key are not sent. No message of the API is shown, as one can repeat the value.
pub(crate) fn put_secret(
    key: &str,
    name: Option<&str>,
    dir: &Path,
    input: Option<TokenInput>,
) -> Result<ExitCode, String> {
    const NOTHING_SET: &str = "Nothing was written";
    if name.is_some_and(|name| name.trim().is_empty()) {
        return Err("secret put: --name is empty".to_string());
    }
    let auth = Authentication::prepare(dir, input)?;
    let Some(Checked {
        me,
        production: Some(production),
        words,
        ..
    }) = deploy::guard_preview(dir, false, deploy::NO_API)?
    else {
        return Ok(ExitCode::from(1));
    };
    let worker_name = deploy::worker_name(&me)?;
    if me.sent_bindings().iter().any(|(own, _)| own == key) {
        return Err(format!("{key} is the name of a binding or variable that {} gives Previews, and hermet preview would put that in the secret's place. Give the secret another name", hermet_build::CONFIG_RS));
    }
    let again = put_command(key, name, dir);
    let Some((api, value)) = deploy::prepare_and_connect(auth, &me, &words, || {
        let value = deploy::secret_value(&again)?;
        // The Previews Base takes a larger one, and then no Preview that is made with it can be deployed
        if value.len() > codes::KB5_HIGH {
            return Err(format!("the value has {} bytes, and Cloudflare takes up to 5 KB ({} bytes) for a secret. {NOTHING_SET}", value.len(), codes::KB5_HIGH));
        }
        Ok(Some(value))
    })?
    else {
        return Ok(ExitCode::from(1));
    };
    let env = format!(
        "\"env\":{{{}:{{\"type\":\"secret_text\",\"text\":{}}}}}",
        json_string(key),
        json_string(&value)
    );

    // What has the secrets, what it has now, and the answer to the request
    let (of, before, reply) = match name {
        Some(name) => {
            let shown = display_text(name);
            let of = format!("the Preview {shown} of the Worker {worker_name}");
            let found = match find_preview(&api, &worker_name, name) {
                Ok(found) => found,
                Err(why) => return failed("the list of Previews", &why, NOTHING_SET),
            };
            let Some(preview) = found else {
                println!(
                    "Failed: the Worker {worker_name} has no Preview named {shown}. {NOTHING_SET}"
                );
                println!(
                    "  the names: hermet preview list{}",
                    d1::target_options("", None, dir)
                );
                // Not the command without a name: it would give the secret to every Preview made later
                println!("  to make it: {}", preview_command(name, dir));
                return Ok(ExitCode::from(1));
            };
            match preview.deployed {
                Deployed::At(_) => {}
                Deployed::Never => {
                    println!("Failed: {of} has no deployment yet, and a secret is set on one. {NOTHING_SET}");
                    println!(
                        "  deploy it, then run secret put again: {}",
                        preview_command(name, dir)
                    );
                    return Ok(ExitCode::from(1));
                }
                Deployed::Unknown => {
                    return failed(
                        "the Preview",
                        &unexpected("whether it was deployed"),
                        NOTHING_SET,
                    )
                }
            }
            let path = latest_path(&worker_name, &preview.id);
            let before = match last_bindings(&api, &path) {
                Ok(before) => before,
                Err(why) => return failed("the Preview's last deployment", &why, NOTHING_SET),
            };
            if let Some(why) = taken(&before, key) {
                return failed(&of, &why, NOTHING_SET);
            }
            let reply = api.call("PATCH", &path, &[], Body::Json(&format!("{{{env}}}")))?;
            (of, before, reply)
        }
        None => {
            let of = format!("the Previews Base of the Worker {worker_name}");
            let base = format!("\"previews_base_config\":{{{env}}}");
            match worker(&api, &worker_name) {
                Err(why) => return failed("the Worker", &why, NOTHING_SET),
                Ok(Some(worker)) => {
                    if let Some(why) = taken(&worker.base, key) {
                        return failed(&of, &why, NOTHING_SET);
                    }
                    let path = format!("/workers/workers/{worker_name}");
                    let reply =
                        api.call("PATCH", &path, &[], Body::Json(&format!("{{{base}}}")))?;
                    (of, worker.base, reply)
                }
                Ok(None) => {
                    let reply = make_worker(&api, &production, &worker_name, &format!(",{base}"))?;
                    if reply.ok() {
                        println!("{}", made(&worker_name));
                    }
                    (of, Vec::new(), reply)
                }
            }
        }
    };
    if !reply.ok() {
        println!("Failed: setting the secret ({})", reply.describe_codes());
        println!("  the API's message is not shown by this command, because a message can repeat the value that was sent");
        // `hermet preview` changes that Preview, and nothing of the Previews Base
        let room = match name {
            Some(name) => format!("Take out a variable in {} and run {}, or delete a secret this Preview no longer uses", hermet_build::CONFIG_RS, preview_command(name, dir)),
            None => "Delete a variable or secret that new Previews no longer need from the Previews Base (in the Cloudflare dashboard, in the Worker's settings)".to_string(),
        };
        for line in codes::secret(&reply.codes(), &of, &room, &again) {
            println!("  {line}");
        }
        return Ok(ExitCode::from(1));
    }
    let after = reply.result().and_then(|result| match name {
        Some(_) => bindings(result),
        None => bindings(result.get("previews_base_config")?),
    });
    let lost = not_there(&before, key, after.as_deref());
    if !lost.is_empty() {
        println!(
            "Failed: Cloudflare took the secret {key}, and its answer does not show that {of} has: {}",
            lost.join(", ")
        );
        return Ok(ExitCode::from(1));
    }
    println!("Set secret {key} on {of}");
    if name.is_some() {
        println!("  only this Preview gets it, and later runs of hermet preview keep it. Its other secrets stay");
        return Ok(ExitCode::SUCCESS);
    }
    println!("  every Preview made from now on starts with it. Production does not get it");
    match previews(&api, &worker_name) {
        Err(_) => println!("  the Previews that exist do not change. Their list could not be read"),
        Ok(previews) if previews.is_empty() => {}
        Ok(previews) => {
            println!("  the Previews that exist do not change. To set it there too:");
            for preview in previews {
                println!("    {}", put_command(key, Some(&preview.name), dir));
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Why a secret cannot have this name: something that is no secret has it.
fn taken(before: &[(String, Json)], key: &str) -> Option<String> {
    before
        .iter()
        .any(|(name, binding)| name == key && !is_secret(binding))
        .then(|| {
            format!(
                "{key} is the name of a binding or variable there. Give the secret another name"
            )
        })
}

/// What the answer to a secret that was set does not show: the secret, or a binding that was there before, as
/// what it was (its type).
fn not_there(
    before: &[(String, Json)],
    key: &str,
    after: Option<&[(String, Json)]>,
) -> Vec<String> {
    let after = after.unwrap_or_default();
    let set = after
        .iter()
        .any(|(name, binding)| name == key && is_secret(binding));
    let stays = |(name, binding): &(String, Json)| {
        after
            .iter()
            .any(|(after, now)| after == name && now.get("type") == binding.get("type"))
    };
    (!set)
        .then(|| key.to_string())
        .into_iter()
        .chain(
            before
                .iter()
                .filter(|binding| binding.0 != key && !stays(binding))
                .map(|(name, _)| name.clone()),
        )
        .collect()
}

fn latest_path(worker: &str, preview: &str) -> String {
    format!("/workers/workers/{worker}/previews/{preview}/deployments/latest")
}

/// What the last deployment of a Preview connects to.
fn last_bindings(api: &Api, path: &str) -> Result<Vec<(String, Json)>, String> {
    let reply = api.call("GET", path, &[], Body::None)?;
    bindings(ok(&reply)?).ok_or_else(|| unexpected("its bindings"))
}

/// What an upload says about the bindings that `cloudflare.rs` does not give.
struct Secrets {
    /// The Preview gets a session key of its own with this deployment
    needs_key: bool,
    /// The secrets taken over from the Preview's last deployment
    kept: Vec<String>,
    /// What the Preview is not to have
    removed: Vec<String>,
}

impl Secrets {
    /// `before`: the bindings of the Preview's last deployment (`updates`), or of the Previews Base. `own`: what
    /// `cloudflare.rs` gives.
    fn of(
        before: &[(String, Json)],
        updates: bool,
        sessions: bool,
        own: &[(String, Json)],
    ) -> Secrets {
        // A key of the Previews Base is the key of every Preview that starts with it, so it is never taken over, also not
        // by a site without sessions: an update that adds them would take it for the Preview's own
        let own_key = |(name, binding): &&(String, Json)| {
            updates
                && hermet_syntax::session_key_number(name).is_some()
                && binding.get("type").and_then(Json::str) == Some("secret_text")
        };
        let needs_key = sessions && !before.iter().any(|b| own_key(&b));
        let sent = hermet_syntax::session_key_name(1);
        let (mut kept, mut removed) = (Vec::new(), Vec::new());
        for binding in before {
            let name = &binding.0;
            if own.iter().any(|(own, _)| own == name) || (needs_key && *name == sent) {
                continue;
            }
            let keep = match hermet_syntax::session_key_number(name) {
                Some(_) => own_key(&binding),
                None => is_secret(&binding.1),
            };
            match (keep, updates) {
                (false, _) => removed.push(name.clone()),
                // An update has to name each secret it keeps: Cloudflare drops the others, unless the Preview was made
                // while the Worker had a Previews Base. They come from the last deployment, never from production
                (true, true) => kept.push(name.clone()),
                // A first deployment starts with those of the Previews Base by itself
                (true, false) => {}
            }
        }
        Secrets {
            needs_key,
            kept,
            removed,
        }
    }
}

/// Whether Cloudflare refused the deployment for naming a binding to remove, and for nothing else. The code alone does not
/// say it: a Worker that does not start has the same one.
fn refuses_removal(answer: Option<&Json>, removed: &[String]) -> bool {
    let errors = answer
        .and_then(|json| json.get("errors"))
        .map(Json::list)
        .unwrap_or_default();
    !errors.is_empty()
        && errors.iter().all(|error| {
            let message = error.get("message").and_then(Json::str);
            error.get("code").and_then(Json::number) == Some(codes::STARTUP_FAILED as f64)
                && removed
                    .iter()
                    .any(|name| message == Some(format!("'env.{name}' must be an object").as_str()))
        })
}

/// Where the site is at an address of Cloudflare's answer: under its base path.
fn address(url: &str, base_path: &str) -> String {
    match base_path {
        "" => url.to_string(),
        base => format!("{}{base}/", url.trim_end_matches('/')),
    }
}

/// A connection to the account and the Worker's name, for a command that builds nothing.
fn connected(options: Options) -> Result<Option<(Api, String)>, String> {
    let auth = Authentication::prepare(&options.dir, options.input)?;
    let Some(Checked { me, words, .. }) =
        deploy::guard(&options.dir, Some("default"), false, false, deploy::NO_API)?
    else {
        return Ok(None);
    };
    let name = deploy::worker_name(&me)?;
    Ok(deploy::connect(auth.acquire(me.account_id())?, &me, &words).map(|api| (api, name)))
}

fn list(args: &[String]) -> Result<ExitCode, String> {
    let mut rest = Vec::new();
    let (name, options) = options(args, &mut rest, "preview list")?;
    if name.is_some() {
        return Err("preview list: unknown argument: --name".to_string());
    }
    let Some((api, worker)) = connected(options)? else {
        return Ok(ExitCode::from(1));
    };
    let previews = match previews(&api, &worker) {
        Ok(previews) => previews,
        Err(why) => return failed("the list of Previews", &why, "Nothing was changed"),
    };
    // The addresses as Cloudflare gives them: the base path of this checkout need not be the one of each Preview
    println!("Previews of the Worker {worker}: {}", previews.len());
    for preview in previews {
        println!(
            "  {} ({})",
            display_text(&preview.name),
            match &preview.deployed {
                Deployed::At(at) => format!("deployed {at}"),
                Deployed::Never => "no deployment".to_string(),
                Deployed::Unknown => "Cloudflare does not say whether it was deployed".to_string(),
            }
        );
        for url in preview.urls {
            println!("    {url}");
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn delete(args: &[String]) -> Result<ExitCode, String> {
    let mut rest = Vec::new();
    let (name, options) = options(args, &mut rest, "preview delete")?;
    // Not taken from the branch: what is deleted is said
    let name = name
        .ok_or("preview delete: --name <name> is missing (hermet preview list shows the names)")?;
    let shown = display_text(name);
    let Some((api, worker)) = connected(options)? else {
        return Ok(ExitCode::from(1));
    };
    const NOTHING: &str = "Nothing was deleted";
    let found = match find_preview(&api, &worker, name) {
        Ok(found) => found,
        Err(why) => return failed("the list of Previews", &why, NOTHING),
    };
    let Some(preview) = found else {
        println!("Failed: the Worker {worker} has no Preview named {shown}. {NOTHING}");
        println!("  the names: hermet preview list");
        return Ok(ExitCode::from(1));
    };
    let path = format!("/workers/workers/{worker}/previews/{}", preview.id);
    let reply = api.call("DELETE", &path, &[], Body::None)?;
    if !reply.ok() {
        let why = access::described(&reply, access::WORKERS_EDIT);
        return failed("deleting the Preview", &why, NOTHING);
    }
    println!("Deleted the Preview {shown} of the Worker {worker}. The databases, buckets and other storage it was given in cloudflare.rs are still there");
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::deploy::tests::MockServer;

    /// A configuration of the mode default: what follows the compatibility date in Wrangler's settings.
    fn config(settings: &str) -> Resolved {
        let text = format!(
            r#"{{"mode":"default","wrangler":{{"name":"shop","main":"build/index.js","compatibility_date":"2026-11-13"{settings}}}}}"#
        );
        Resolved::from_config_json(&text, true).unwrap()
    }

    fn good(result: &str) -> (u16, String) {
        (
            200,
            format!("{{\"success\":true,\"errors\":[],\"result\":{result}}}"),
        )
    }

    fn bad(code: u32) -> (u16, String) {
        (
            404,
            format!("{{\"success\":false,\"errors\":[{{\"code\":{code},\"message\":\"x\"}}],\"result\":null}}"),
        )
    }

    type Answers<'a> = &'a [(&'a str, (u16, String))];

    /// Runs [`plan`] for the Preview `fix/A`. `answers`: by the address after the account, for its first match. Anything else
    /// is an error, and so is a request that is not a read. Also returns what was asked.
    #[allow(clippy::type_complexity)]
    fn planned(
        me: &Resolved,
        production: &Resolved,
        answers: Answers,
    ) -> (
        Result<Plan, (&'static str, String, Vec<String>)>,
        Vec<String>,
    ) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        let answers: Vec<(String, (u16, String))> = answers
            .iter()
            .map(|(path, answer)| (path.to_string(), answer.clone()))
            .collect();
        let server = MockServer::start(move |method, path| {
            assert_eq!(method, "GET", "nothing is written before the comparison");
            let path = path.trim_start_matches("/accounts/acc").to_string();
            log.lock().unwrap().push(path.clone());
            answers
                .iter()
                .find(|(of, _)| *of == path)
                .map(|(_, answer)| answer.clone())
                .unwrap_or_else(|| bad(7003))
        });
        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let result = plan(&api, me, production, "shop", "fix/A");
        let asked = asked.lock().unwrap().clone();
        (result, asked)
    }

    const WORKER: &str = "/workers/workers/shop";
    const DOMAINS: &str = "/workers/domains?service=shop";
    const PREVIEWS: &str = "/workers/workers/shop/previews?page=1&per_page=100";
    const DEPLOYMENTS: &str = "/workers/scripts/shop/deployments";
    const V1: &str = "/workers/scripts/shop/versions/a1";
    const V2: &str = "/workers/scripts/shop/versions/b2";
    const SECRETS: &str = "/workers/scripts/shop/secrets";
    const QUEUES: &str = "/queues?page=1&per_page=100";

    fn on(previews_enabled: bool) -> (u16, String) {
        good(&format!(
            r#"{{"subdomain":{{"enabled":false,"previews_enabled":{previews_enabled}}},"deployed_on":"2027-01-01T00:00:00Z","previews_base_config":null}}"#
        ))
    }

    /// The address: where there is none, what to write, and nothing else is read.
    #[test]
    fn a_preview_needs_an_address() {
        let site = config("");
        let domain = |previews: bool| {
            good(&format!(
                r#"[{{"hostname":"example.com","enabled":true,"previews_enabled":{previews}}}]"#
            ))
        };
        for answers in [
            &[(WORKER, on(false)), (DOMAINS, domain(false))][..],
            &[(WORKER, on(false)), (DOMAINS, good("[]"))],
        ] {
            let (result, asked) = planned(&site, &site, answers);
            let (step, _, lines) = result.err().unwrap();
            assert_eq!(step, "no address for Previews");
            assert!(
                lines[0].contains(".preview_domain(") && lines[1].contains(".preview_urls(true)")
            );
            assert_eq!(asked, [WORKER, DOMAINS]);
        }
        let secrets = (SECRETS, good("[]"));
        for (answers, prefix) in [
            (
                &[
                    (WORKER, on(false)),
                    (DOMAINS, domain(true)),
                    (PREVIEWS, good("[]")),
                    secrets.clone(),
                ][..],
                &[WORKER, DOMAINS][..],
            ),
            (
                &[(WORKER, on(true)), (PREVIEWS, good("[]")), secrets],
                &[WORKER][..],
            ),
        ] {
            let (result, asked) = planned(&site, &site, answers);
            assert!(result.is_ok());
            // A site without storage: nothing about storage is asked
            assert_eq!(&asked[..prefix.len()], prefix);
            let mut tail = asked[prefix.len()..].to_vec();
            tail.sort();
            let mut expected_tail = vec![PREVIEWS.to_string(), SECRETS.to_string()];
            expected_tail.sort();
            assert_eq!(tail, expected_tail);
        }
        // What is not known is not "no address"
        for answers in [
            &[(WORKER, bad(10000))][..],
            &[(WORKER, good("{}"))],
            &[(WORKER, on(false)), (DOMAINS, bad(10000))],
        ] {
            let (result, _) = planned(&site, &site, answers);
            let (step, ..) = result.err().unwrap();
            assert!(step.starts_with("the Worker"), "{step}");
        }

        // Before the first deploy: what a deploy would give the Worker decides
        let none = [(WORKER, bad(10007))];
        assert!(planned(&site, &site, &none).0.unwrap().worker.is_none());
        let domains = config(r#","routes":[{"pattern":"example.com","custom_domain":true}]"#);
        let (_, _, lines) = planned(&site, &domains, &none).0.err().unwrap();
        assert!(lines[0].contains("once production has been deployed"));
    }

    /// Each kind of storage against what production has: in any deployed version, under any name.
    #[test]
    fn nothing_is_shared_with_production() {
        const D1: &str = "aaaaaaaa-2222-3333-4444-555555555555";
        const KV: &str = "abcdef0123456789abcdef0123456789";
        let deployments = good(
            r#"{"deployments":[{"versions":[{"version_id":"a1"},{"version_id":"b2"}]},{"versions":[{"version_id":"c3"}]}]}"#,
        );
        let version = |bindings: &str| {
            good(&format!(
                r#"{{"resources":{{"bindings":[{{"type":"ai","name":"AI"}}{bindings}]}}}}"#
            ))
        };
        let site = config("");
        let d1 = format!(r#","d1_databases":[{{"binding":"MY","database_id":"{D1}"}}]"#);
        let kv = format!(r#","kv_namespaces":[{{"binding":"MY","id":"{KV}"}}]"#);
        let r2 = r#","r2_buckets":[{"binding":"MY","bucket_name":"files"}]"#;
        let eu = r#","r2_buckets":[{"binding":"MY","bucket_name":"files","jurisdiction":"eu"}]"#;
        let limit =
            r#","ratelimits":[{"name":"MY","namespace_id":"7","simple":{"limit":1,"period":60}}]"#;
        let queue = r#","queues":{"producers":[{"binding":"MY","queue":"jobs"}]}"#;
        let d1_live = format!(
            r#",{{"type":"d1","name":"OLD","id":"{}"}}"#,
            D1.to_uppercase()
        );
        let kv_live = format!(r#",{{"type":"kv_namespace","name":"OLD","namespace_id":"{KV}"}}"#);
        let run = |mine: &str, live: &str, queues: &str| {
            let answers = [
                (WORKER, on(true)),
                (DEPLOYMENTS, deployments.clone()),
                (V1, version("")),
                (V2, version(live)),
                (QUEUES, good(queues)),
                (PREVIEWS, good("[]")),
                (SECRETS, good("[]")),
            ];
            planned(&config(mine), &site, &answers)
        };
        let r2_live = r#",{"type":"r2_bucket","name":"OLD","bucket_name":"files"}"#;
        let eu_live =
            r#",{"type":"r2_bucket","name":"OLD","bucket_name":"files","jurisdiction":"eu"}"#;
        for (mine, live) in [
            (d1.as_str(), d1_live.as_str()),
            (&kv, &kv_live),
            (r2, r2_live),
            (
                r2,
                r#",{"type":"r2_bucket","name":"OLD","bucket_name":"files","jurisdiction":"default"}"#,
            ),
            (eu, eu_live),
            (
                limit,
                r#",{"type":"ratelimit","name":"OLD","namespace_id":"7","simple":{"limit":9,"period":10}}"#,
            ),
            (
                queue,
                r#",{"type":"queue","name":"OLD","queue_name":"jobs"}"#,
            ),
        ] {
            let (result, asked) = run(mine, live, "[]");
            let (step, _, lines) = result.err().unwrap();
            assert_eq!(step, "comparison with production");
            assert!(
                lines.len() == 1
                    && lines[0].starts_with("MY in Site::preview is the ")
                    && lines[0].ends_with("the deployed Worker shop binds to OLD"),
                "{lines:?}"
            );
            assert!(!asked.iter().any(|path| path == PREVIEWS));
            // The queues of the account are read for a queue alone
            assert_eq!(asked.iter().any(|path| path == QUEUES), mine == queue);
        }
        // Another one of the kind, the same text in another kind, and a bucket of another jurisdiction
        for (mine, live) in [
            (
                d1.as_str(),
                r#",{"type":"d1","name":"MY","id":"bbbbbbbb-2222-3333-4444-555555555555"}"#,
            ),
            (
                limit,
                r#",{"type":"kv_namespace","name":"MY","namespace_id":"7"}"#,
            ),
            (r2, eu_live),
            (eu, r2_live),
        ] {
            assert!(run(mine, live, "[]").0.is_ok(), "{mine} {live}");
        }
        // What production receives from, and where its failed messages go. Another Worker's queues are not production's
        let consumer = |queue: &str, worker: &str, dead: &str| {
            format!(
                r#"[{{"queue_id":"q","queue_name":"{queue}","consumers_total_count":1,"consumers":[{{"consumer_id":"c","type":"worker","script":"{worker}"{dead}}}]}}]"#
            )
        };
        let dead = r#","dead_letter_queue":"jobs""#;
        for (queues, said) in [
            (consumer("jobs", "shop", ""), Some("receives from")),
            (
                consumer("mail", "shop", dead),
                Some("the dead letter queue of mail"),
            ),
            (consumer("jobs", "other", ""), None),
            (consumer("mail", "other", dead), None),
            (consumer("mail", "shop", ""), None),
        ] {
            match (run(queue, "", &queues).0, said) {
                (Ok(_), None) => {}
                (Err((_, _, lines)), Some(said)) => assert!(lines[0].contains(said), "{lines:?}"),
                (result, _) => panic!("{queues}: {}", result.is_ok()),
            }
        }
        // A consumer that is read by half could be production's
        let all =
            |consumers: &str| format!(r#"[{{"queue_id":"q","queue_name":"mail"{consumers}}}]"#);
        for consumers in [
            "",
            r#","consumers":null"#,
            r#","consumers_total_count":1,"consumers":[]"#,
            r#","consumers":[]"#,
            r#","consumers_total_count":null,"consumers":[]"#,
            r#","consumers_total_count":"0","consumers":[]"#,
            r#","consumers_total_count":1,"consumers":[{"consumer_id":"c","script":"other"}]"#,
            r#","consumers_total_count":1,"consumers":[{"consumer_id":"c","type":"worker"}]"#,
            r#","consumers_total_count":1,"consumers":[{"type":"","script":"other"}]"#,
            r#","consumers_total_count":1,"consumers":[{"type":"worker","script":""}]"#,
            r#","consumers_total_count":1,"consumers":[{"type":"worker","script":7}]"#,
            r#","consumers_total_count":1,"consumers":[{"type":"worker","script":"other","dead_letter_queue":{}}]"#,
            r#","consumers_total_count":1,"consumers":[{"type":"worker","script":"other","dead_letter_queue":""}]"#,
        ] {
            let (_, why, lines) = run(queue, "", &all(consumers)).0.err().unwrap();
            assert!(
                why.contains("is not known")
                    && why.contains("the consumers of the queue mail")
                    && lines.is_empty(),
                "{why}"
            );
        }
        // Without an ID it is read all the same, and one that is pulled over HTTP is no Worker
        let (result, _) = run(
            queue,
            "",
            &all(
                r#","consumers_total_count":1,"consumers":[{"type":"worker","script":"shop","dead_letter_queue":"jobs"}]"#,
            ),
        );
        assert!(result.err().unwrap().2[0].contains("the dead letter queue of mail"));
        for consumers in [
            r#","consumers_total_count":0,"consumers":[]"#,
            r#","consumers_total_count":1,"consumers":[{"type":"http_pull","dead_letter_queue":"jobs"}]"#,
        ] {
            assert!(run(queue, "", &all(consumers)).0.is_ok(), "{consumers}");
        }
        // Not known is not "no"
        for (mine, live) in [
            (d1.as_str(), r#",{"type":"d1","name":"OLD"}"#),
            (&d1, r#",{"type":"","name":"OLD"}"#),
            (
                &kv,
                r#",{"type":"kv_namespace","name":"OLD","namespace_id":""}"#,
            ),
            (r2, r#",{"type":"r2_bucket","name":"OLD"}"#),
            (
                r2,
                r#",{"type":"r2_bucket","name":"OLD","bucket_name":"files","jurisdiction":""}"#,
            ),
            (
                r2,
                r#",{"type":"r2_bucket","name":"OLD","bucket_name":"files","jurisdiction":1}"#,
            ),
            (limit, r#",{"type":"ratelimit","name":"OLD","simple":{}}"#),
            (queue, r#",{"type":"queue","name":"OLD"}"#),
        ] {
            let (_, why, lines) = run(mine, live, "[]").0.err().unwrap();
            assert!(why.contains("is not known") && lines.is_empty(), "{why}");
        }
        for answers in [
            &[(WORKER, on(true))][..],
            &[
                (WORKER, on(true)),
                (DEPLOYMENTS, deployments.clone()),
                (V1, version("")),
            ],
            &[
                (WORKER, on(true)),
                (DEPLOYMENTS, deployments.clone()),
                (V1, version("")),
                (V2, version("")),
            ],
        ] {
            let (_, why, _) = planned(&config(queue), &site, answers).0.err().unwrap();
            assert!(why.contains("is not known"), "{why}");
        }
    }

    /// The Preview is found by its whole name, on any page, and its last deployment says what it has.
    #[test]
    fn the_preview_of_a_name_is_that_one() {
        let site = config("");
        let base = r#"{"subdomain":{"previews_enabled":true},"deployed_on":null,"previews_base_config":{"env":{"OLD":{"type":"kv_namespace"},"TOKEN":{"type":"secret_text"}}}}"#;
        let one = |id: &str, name: &str, slug: &str, deployed: &str| {
            format!(
                r#"{{"id":"{id}","name":"{name}","slug":"{slug}","urls":["https://{slug}-shop.x.workers.dev"],"deployed_on":{deployed}}}"#
            )
        };
        let page = |items: &[String]| good(&format!("[{}]", items.join(",")));
        let filler: Vec<String> = (0..100)
            .map(|i| one(&format!("f{i}"), &format!("f{i}"), "f", "null"))
            .collect();
        let second = "/workers/workers/shop/previews?page=2&per_page=100";
        let latest = "/workers/workers/shop/previews/p2/deployments/latest";
        let deployed = one("p2", "fix/A", "fix-a-x1", "\"2027-01-01T00:00:00Z\"");
        let names = |plan: &Plan| -> Vec<String> {
            plan.before.iter().map(|(name, _)| name.clone()).collect()
        };
        // `fix-a` is another Preview, whose address looks like this name
        let other = one("p1", "fix-a", "fix-a", "\"2027-01-01T00:00:00Z\"");
        let (result, _) = planned(
            &site,
            &site,
            &[(WORKER, good(base)), (PREVIEWS, page(&[other.clone()]))],
        );
        let plan = result.ok().unwrap();
        assert!(plan.preview.is_none());
        assert_eq!(names(&plan), ["OLD", "TOKEN"]);
        // Production was never deployed, so it has no secrets
        assert_eq!(plan.production_secrets, Some(Vec::new()));

        let (result, asked) = planned(
            &site,
            &site,
            &[
                (WORKER, good(base)),
                (PREVIEWS, page(&filler)),
                (second, page(&[other, deployed.clone()])),
                (
                    latest,
                    good(r#"{"env":{"HERMET_SESSION_KEY_1":{"type":"secret_text"}}}"#),
                ),
            ],
        );
        let plan = result.ok().unwrap();
        assert_eq!(plan.preview.as_ref().unwrap().id, "p2");
        assert_eq!(names(&plan), ["HERMET_SESSION_KEY_1"]);
        assert_eq!(asked, [WORKER, PREVIEWS, second, latest]);

        // Without its bindings a new session key could take the place of the one it has
        for answer in [bad(10025), good("{}")] {
            let (result, _) = planned(
                &site,
                &site,
                &[
                    (WORKER, good(base)),
                    (PREVIEWS, page(&[deployed.clone()])),
                    (latest, answer),
                ],
            );
            assert_eq!(result.err().unwrap().0, "the Preview's last deployment");
        }
        // A binding whose type is not said could be a secret, and only `null` says that there was no deployment
        let fix_a = |deployed: &str| {
            format!(r#"{{"id":"p2","name":"fix/A","slug":"fix-a","urls":[]{deployed}}}"#)
        };
        for (preview, step) in [
            (fix_a(""), "the Preview"),
            (fix_a(r#","deployed_on":"""#), "the Preview"),
            (fix_a(r#","deployed_on":true"#), "the Preview"),
        ] {
            let answers = [(WORKER, good(base)), (PREVIEWS, page(&[preview]))];
            let (result, _) = planned(&site, &site, &answers);
            assert_eq!(result.err().unwrap().0, step);
        }
        for binding in ["{}", r#"{"type":""}"#, r#"{"type":1}"#] {
            let answers = [
                (WORKER, good(base)),
                (PREVIEWS, page(std::slice::from_ref(&deployed))),
                (
                    latest,
                    good(&format!(
                        r#"{{"env":{{"HERMET_SESSION_KEY_1":{binding}}}}}"#
                    )),
                ),
            ];
            let (result, _) = planned(&site, &site, &answers);
            assert_eq!(result.err().unwrap().0, "the Preview's last deployment");
        }
        // Another Preview that is not read whole is not in the way
        let answers = [
            (WORKER, good(base)),
            (PREVIEWS, page(&[r#"{"id":"p3","name":"b"}"#.to_string()])),
        ];
        assert!(planned(&site, &site, &answers).0.is_ok());
        assert_eq!(
            planned(
                &site,
                &site,
                &[(WORKER, good(base)), (PREVIEWS, good("{}"))]
            )
            .0
            .err()
            .unwrap()
            .0,
            "the Worker's Previews"
        );
        // The same for the Worker and its Previews Base
        let worker = |rest: &str| {
            good(&format!(
                r#"{{"subdomain":{{"previews_enabled":true}}{rest}}}"#
            ))
        };
        let never = r#","deployed_on":null"#;
        for (rest, read) in [
            (never.to_string(), true),
            (format!(r#"{never},"previews_base_config":{{}}"#), true),
            (String::new(), false),
            (r#","deployed_on":1"#.to_string(), false),
            (format!(r#"{never},"previews_base_config":[]"#), false),
            (
                format!(r#"{never},"previews_base_config":{{"env":null}}"#),
                false,
            ),
            (
                format!(r#"{never},"previews_base_config":{{"env":{{"KEY":{{}}}}}}"#),
                false,
            ),
            (
                format!(r#"{never},"previews_base_config":{{"env":{{"KEY":{{"type":""}}}}}}"#),
                false,
            ),
        ] {
            let answers = [(WORKER, worker(&rest)), (PREVIEWS, good("[]"))];
            let (result, _) = planned(&site, &site, &answers);
            assert_eq!(result.is_ok(), read, "{rest}");
        }
        // Made before, and its deployment failed: it starts with the Previews Base, as a new one
        let (result, _) = planned(
            &site,
            &site,
            &[
                (WORKER, good(base)),
                (PREVIEWS, page(&[one("p2", "fix/A", "fix-a", "null")])),
            ],
        );
        let plan = result.ok().unwrap();
        assert!(plan.preview.is_some());
        assert_eq!(names(&plan), ["OLD", "TOKEN"]);
    }

    /// The secrets production has are names, without its session keys. Not being able to read them stops nothing.
    #[test]
    fn production_secrets_are_read_for_their_names() {
        let site = config("");
        for (answer, names) in [
            (
                good(r#"[{"name":"STRIPE_KEY"},{"name":"HERMET_SESSION_KEY_2"}]"#),
                Some(vec!["STRIPE_KEY".to_string()]),
            ),
            (bad(10000), None),
        ] {
            let answers = [
                (WORKER, on(true)),
                (PREVIEWS, good("[]")),
                (SECRETS, answer),
            ];
            let plan = planned(&site, &site, &answers).0.ok().unwrap();
            assert_eq!(plan.production_secrets, names);
        }
    }

    /// A secret was set when the answer shows it, and everything that was there before as what it was.
    #[test]
    fn a_secret_that_was_set_changes_nothing_else() {
        let env = |text: &str| bindings(&Json::parse(&format!(r#"{{"env":{text}}}"#)).unwrap());
        const KEY: &str = r#""HERMET_SESSION_KEY_1":{"type":"secret_text"}"#;
        const DB: &str = r#""DB":{"type":"d1","id":"x"}"#;
        const TOKEN: &str = r#""TOKEN":{"type":"secret_text"}"#;
        let before = env(&format!("{{{KEY},{DB}}}")).unwrap();
        let lost = |after: &str| not_there(&before, "TOKEN", env(after).as_deref());
        assert!(lost(&format!("{{{DB},{KEY},{TOKEN}}}")).is_empty());
        assert_eq!(lost(&format!("{{{KEY},{TOKEN}}}")), ["DB"]);
        // The same name, and something else
        let key = r#""HERMET_SESSION_KEY_1":{"type":"plain_text","text":"x"}"#;
        assert_eq!(
            lost(&format!("{{{key},{DB},{TOKEN}}}")),
            ["HERMET_SESSION_KEY_1"]
        );
        let token = r#""TOKEN":{"type":"plain_text","text":"x"}"#;
        assert_eq!(lost(&format!("{{{KEY},{DB},{token}}}")), ["TOKEN"]);
        // An answer that cannot be read shows nothing
        for after in [
            "null",
            r#"{"HERMET_SESSION_KEY_1":{},"DB":{"type":"d1"},"TOKEN":{"type":"secret_text"}}"#,
        ] {
            assert_eq!(lost(after), ["TOKEN", "HERMET_SESSION_KEY_1", "DB"]);
        }
        // A secret that was there is replaced
        let again = env(&format!("{{{TOKEN}}}")).unwrap();
        assert!(not_there(&again, "TOKEN", Some(&again)).is_empty());
    }

    /// What an upload says about secrets and about bindings that are gone. A key of the Previews Base is never taken over.
    #[test]
    fn a_session_key_is_one_of_the_preview_alone() {
        const KEY: &str = "HERMET_SESSION_KEY_1";
        let env = |names: &[(&str, &str)]| -> Vec<(String, Json)> {
            names
                .iter()
                .map(|(name, kind)| {
                    let binding = Json::parse(&format!("{{\"type\":\"{kind}\"}}")).unwrap();
                    (name.to_string(), binding)
                })
                .collect()
        };
        let base = env(&[
            (KEY, "secret_text"),
            ("HERMET_SESSION_KEY_2", "secret_text"),
            ("TOKEN", "secret_text"),
            ("OLD", "d1"),
            ("DB", "d1"),
        ]);
        let own = env(&[("DB", "d1")]);
        let said = |before: &[(String, Json)], updates, sessions| {
            let s = Secrets::of(before, updates, sessions, &own);
            (s.needs_key, s.kept.join(" "), s.removed.join(" "))
        };
        let of = |key, kept: &str, removed: &str| (key, kept.to_string(), removed.to_string());
        // Made from the base: without sessions the keys are taken off, and with them one of its own is sent in the place
        assert_eq!(
            said(&base, false, false),
            of(false, "", "HERMET_SESSION_KEY_1 HERMET_SESSION_KEY_2 OLD")
        );
        assert_eq!(
            said(&base, false, true),
            of(true, "", "HERMET_SESSION_KEY_2 OLD")
        );
        // Sessions are added later: the last deployment has no key
        let without = env(&[("TOKEN", "secret_text"), ("DB", "d1")]);
        assert_eq!(said(&without, true, true), of(true, "TOKEN", ""));
        // An update keeps its key, and a site that has no sessions for a while too
        let with = env(&[(KEY, "secret_text"), ("TOKEN", "secret_text"), ("DB", "d1")]);
        for sessions in [true, false] {
            assert_eq!(
                said(&with, true, sessions),
                of(false, "HERMET_SESSION_KEY_1 TOKEN", "")
            );
        }
        // The name alone is no key
        for kind in ["plain_text", "secrets_store_secret"] {
            let named = env(&[(KEY, kind)]);
            assert_eq!(said(&named, true, true), of(true, "", ""));
            assert_eq!(said(&named, true, false), of(false, "", KEY));
        }
    }

    /// Sent again only when what was refused is the removal.
    #[test]
    fn a_refused_removal_is_told_apart() {
        let removed = ["OLD".to_string()];
        let reply =
            |errors: &str| Json::parse(&format!("{{\"success\":false,\"errors\":[{errors}]}}"));
        let refusal = r#"{"code":10021,"message":"'env.OLD' must be an object"}"#;
        assert!(refuses_removal(reply(refusal).as_ref(), &removed));
        assert!(!refuses_removal(reply(refusal).as_ref(), &[]));
        for other in [
            "",
            r#"{"code":10021,"message":"Script startup exceeded CPU time limit."}"#,
            r#"{"code":10021,"message":"'env.DB' must be an object"}"#,
            r#"{"code":10021,"message":"Uncaught Error: 'env.OLD' must be an object"}"#,
            r#"{"code":10000,"message":"'env.OLD' must be an object"}"#,
            r#"{"code":10021}"#,
            &format!(r#"{refusal},{{"code":10021,"message":"x"}}"#),
        ] {
            assert!(!refuses_removal(reply(other).as_ref(), &removed), "{other}");
        }
    }

    #[test]
    fn an_address_has_the_base_path() {
        assert_eq!(
            address("https://a.example.com", ""),
            "https://a.example.com"
        );
        assert_eq!(
            address("https://a.example.com", "/blog"),
            "https://a.example.com/blog/"
        );
    }

    fn preview_item_json(id: &str, name: &str) -> String {
        format!(
            r#"{{"id":"{id}","name":"{name}","slug":"{id}","urls":["https://{id}-shop.x.workers.dev"],"deployed_on":null}}"#
        )
    }

    #[test]
    fn plan_overlaps_preview_lookup_and_production_secrets() {
        use crate::overlap::Overlap;

        let site = config("");
        let overlap = Arc::new(Overlap::new(2));
        let overlap_srv = Arc::clone(&overlap);

        let server = MockServer::start(move |method, path| {
            assert_eq!(method, "GET");
            let path = path.trim_start_matches("/accounts/acc");
            match path {
                WORKER => on(true),
                PREVIEWS => overlap_srv.call(|| good("[]")),
                SECRETS => overlap_srv.call(|| good(r#"[{"name":"STRIPE_KEY"}]"#)),
                other => panic!("unexpected path: {other}"),
            }
        });

        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let planned_ok = plan(&api, &site, &site, "shop", "fix/A").ok().unwrap();
        assert_eq!(
            planned_ok.production_secrets,
            Some(vec!["STRIPE_KEY".to_string()])
        );
        assert_eq!(overlap.peak(), 2);
        assert!(overlap.kept());

        // Fail-fast: no address skips both PREVIEWS and SECRETS.
        let (res, asked) = planned(&site, &site, &[(WORKER, on(false)), (DOMAINS, good("[]"))]);
        assert_eq!(res.err().unwrap().0, "no address for Previews");
        assert!(!asked.iter().any(|p| p == PREVIEWS || p == SECRETS));

        // Fail-fast: production sharing storage skips both PREVIEWS and SECRETS.
        const D1: &str = "aaaaaaaa-2222-3333-4444-555555555555";
        let d1_cfg = config(&format!(
            r#","d1_databases":[{{"binding":"DB","database_id":"{D1}"}}]"#
        ));
        let (res, asked) = planned(
            &d1_cfg,
            &site,
            &[
                (WORKER, on(true)),
                (
                    DEPLOYMENTS,
                    good(r#"{"deployments":[{"versions":[{"version_id":"a1"}]}]}"#),
                ),
                (
                    V1,
                    good(&format!(
                        r#"{{"resources":{{"bindings":[{{"type":"d1","name":"DB","id":"{D1}"}}]}}}}"#
                    )),
                ),
            ],
        );
        assert_eq!(res.err().unwrap().0, "comparison with production");
        assert!(!asked.iter().any(|p| p == PREVIEWS || p == SECRETS));
    }

    #[test]
    fn find_preview_exits_early_on_page_one_and_scans_page_two() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        // Case 1: target on page 1 of a 6-page list with result_info -> 1 request total.
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = Arc::clone(&hits);
        let server = MockServer::start(move |method, path| {
            assert_eq!(method, "GET");
            hits_srv.fetch_add(1, Ordering::SeqCst);
            assert!(
                path.contains("page=1&per_page=100"),
                "should not fetch beyond page 1: {path}"
            );
            let mut items: Vec<String> = (0..99)
                .map(|i| preview_item_json(&format!("p{i}"), &format!("p-{i}")))
                .collect();
            items.push(preview_item_json("target", "fix/A"));
            (
                200,
                format!(
                    r#"{{"success":true,"errors":[],"result":[{}],"result_info":{{"page":1,"per_page":100,"total_count":600,"total_pages":6}}}}"#,
                    items.join(",")
                ),
            )
        });
        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let found = find_preview(&api, "shop", "fix/A").unwrap().unwrap();
        assert_eq!(found.id, "target");
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        // Case 2: full page 1 without result_info, target on page 1 -> 1 request total.
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = Arc::clone(&hits);
        let server = MockServer::start(move |_method, path| {
            hits_srv.fetch_add(1, Ordering::SeqCst);
            assert!(path.contains("page=1&per_page=100"), "{path}");
            let mut items: Vec<String> = (0..99)
                .map(|i| preview_item_json(&format!("p{i}"), &format!("p-{i}")))
                .collect();
            items.push(preview_item_json("target", "fix/A"));
            good(&format!("[{}]", items.join(",")))
        });
        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let found = find_preview(&api, "shop", "fix/A").unwrap().unwrap();
        assert_eq!(found.id, "target");
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        // Case 3: page 1 full with result_info (6 pages), target on page 2 -> stops before page 6.
        let server = MockServer::start(move |_method, path| {
            let page: usize = path
                .split("page=")
                .nth(1)
                .and_then(|s| s.split('&').next())
                .and_then(|s| s.parse().ok())
                .unwrap();
            assert!(
                page <= 5,
                "should stop after first chunk [2..=5], got page {page}"
            );
            let items: Vec<String> = if page == 2 {
                let mut v: Vec<String> = (0..99)
                    .map(|i| preview_item_json(&format!("p2-{i}"), &format!("p2-{i}")))
                    .collect();
                v.push(preview_item_json("target2", "fix/A"));
                v
            } else {
                (0..100)
                    .map(|i| preview_item_json(&format!("p{page}-{i}"), &format!("p{page}-{i}")))
                    .collect()
            };
            (
                200,
                format!(
                    r#"{{"success":true,"errors":[],"result":[{}],"result_info":{{"page":{page},"per_page":100,"total_count":600,"total_pages":6}}}}"#,
                    items.join(",")
                ),
            )
        });
        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let found = find_preview(&api, "shop", "fix/A").unwrap().unwrap();
        assert_eq!(found.id, "target2");

        // Case 4: page 1 full without result_info, target on full page 2 -> stops at page 2 (2 requests).
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = Arc::clone(&hits);
        let server = MockServer::start(move |_method, path| {
            hits_srv.fetch_add(1, Ordering::SeqCst);
            let page: usize = path
                .split("page=")
                .nth(1)
                .and_then(|s| s.split('&').next())
                .and_then(|s| s.parse().ok())
                .unwrap();
            assert!(page <= 2, "should stop at page 2, got page {page}");
            let items: Vec<String> = if page == 2 {
                let mut v: Vec<String> = (0..99)
                    .map(|i| preview_item_json(&format!("q{i}"), &format!("q-{i}")))
                    .collect();
                v.push(preview_item_json("target2", "fix/A"));
                v
            } else {
                (0..100)
                    .map(|i| preview_item_json(&format!("f{i}"), &format!("f-{i}")))
                    .collect()
            };
            good(&format!("[{}]", items.join(",")))
        });
        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let found = find_preview(&api, "shop", "fix/A").unwrap().unwrap();
        assert_eq!(found.id, "target2");
        assert_eq!(hits.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn previews_paginates_with_result_info_and_bounded_concurrency() {
        use crate::overlap::Overlap;

        // 6 pages (520 previews): page 1 runs first, then pages 2..=6 run via run_bounded with
        // MAX_API_CONCURRENCY (4) in flight at once. Page 2 finishes after 3 others, proving order is preserved.
        let overlap = Arc::new(Overlap::new(deploy::MAX_API_CONCURRENCY));
        let overlap_srv = Arc::clone(&overlap);

        let server = MockServer::start(move |method, path| {
            assert_eq!(method, "GET");
            let page: usize = path
                .split("page=")
                .nth(1)
                .and_then(|s| s.split('&').next())
                .and_then(|s| s.parse().ok())
                .unwrap();
            let start = (page - 1) * 100;
            let count = (520usize.saturating_sub(start)).min(100);
            let items: Vec<String> = (start..start + count)
                .map(|i| preview_item_json(&format!("id-{i}"), &format!("name-{i}")))
                .collect();
            let body = format!(
                r#"{{"success":true,"errors":[],"result":[{}],"result_info":{{"page":{page},"per_page":100,"total_count":520,"total_pages":6}}}}"#,
                items.join(",")
            );
            if page == 1 {
                return (200, body);
            }
            overlap_srv.call(|| {
                if page == 2 {
                    overlap_srv.wait_done(deploy::MAX_API_CONCURRENCY - 1);
                }
                (200, body)
            })
        });

        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let all = previews(&api, "shop").expect("multi-page preview list succeeds");
        assert_eq!(all.len(), 520);
        for (i, preview) in all.iter().enumerate() {
            assert_eq!(preview.id, format!("id-{i}"));
            assert_eq!(preview.name, format!("name-{i}"));
        }
        assert_eq!(overlap.peak(), deploy::MAX_API_CONCURRENCY);
        assert!(overlap.kept());
    }

    #[test]
    fn preview_plan_benchmark_confirms_concurrency_and_early_exit() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::{Duration, Instant};

        const DELAY: Duration = Duration::from_millis(50);
        const VERSIONS: usize = 8;
        const PREVIEW_PAGES: usize = 6;
        // Sequential baseline: WORKER (1) + DEPLOYMENTS (1) + 8 versions + 1 queue page + 6 preview pages + SECRETS (1) = 18.
        const BASELINE_REQUESTS: usize = 1 + 1 + VERSIONS + 1 + PREVIEW_PAGES + 1;
        // Post-fix: early exit skips pages 2..=6 (5 fewer requests) -> 13 requests in 5 RTTs (~250ms vs ~900ms).
        const EXPECTED_REQUESTS: usize = BASELINE_REQUESTS - (PREVIEW_PAGES - 1);

        let site = config("");
        let me = config(r#","queues":{"producers":[{"binding":"JOBS","queue":"jobs"}]}"#);
        let version_entries: Vec<String> = (0..VERSIONS)
            .map(|i| format!(r#"{{"version_id":"a{i}"}}"#))
            .collect();
        let deployments_resp = good(&format!(
            r#"{{"deployments":[{{"versions":[{}]}}]}}"#,
            version_entries.join(",")
        ));
        let empty_version = good(r#"{"resources":{"bindings":[]}}"#);

        let requests = Arc::new(AtomicUsize::new(0));
        let requests_srv = Arc::clone(&requests);

        let server = MockServer::start(move |method, path| {
            assert_eq!(method, "GET");
            requests_srv.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(DELAY);
            let path = path.trim_start_matches("/accounts/acc");
            if path == WORKER {
                return on(true);
            }
            if path == DEPLOYMENTS {
                return deployments_resp.clone();
            }
            if path.starts_with("/workers/scripts/shop/versions/") {
                return empty_version.clone();
            }
            if path == QUEUES {
                return good("[]");
            }
            if path == SECRETS {
                return good("[]");
            }
            if path.starts_with("/workers/workers/shop/previews?") {
                let page: usize = path
                    .split("page=")
                    .nth(1)
                    .and_then(|s| s.split('&').next())
                    .and_then(|s| s.parse().ok())
                    .unwrap();
                let mut items: Vec<String> = (0..99)
                    .map(|i| preview_item_json(&format!("p{page}-{i}"), &format!("p{page}-{i}")))
                    .collect();
                if page == 1 {
                    items.push(preview_item_json("p-target", "fix/A"));
                } else {
                    items.push(preview_item_json(
                        &format!("p{page}-99"),
                        &format!("p{page}-99"),
                    ));
                }
                return (
                    200,
                    format!(
                        r#"{{"success":true,"errors":[],"result":[{}],"result_info":{{"page":{page},"per_page":100,"total_count":{},"total_pages":{PREVIEW_PAGES}}}}}"#,
                        items.join(","),
                        PREVIEW_PAGES * 100
                    ),
                );
            }
            panic!("unexpected path: {path}");
        });

        let api = Api::for_test(server.base.clone(), "acc", "tok");
        let started = Instant::now();
        let planned_ok = plan(&api, &me, &site, "shop", "fix/A").ok().unwrap();
        let elapsed = started.elapsed();
        let reqs = requests.load(Ordering::SeqCst);

        assert_eq!(planned_ok.preview.as_ref().unwrap().id, "p-target");
        eprintln!(
            "preview::plan benchmark (50ms/req, {VERSIONS} versions, {PREVIEW_PAGES} preview pages, 1 queue page): \
             baseline={BASELINE_REQUESTS} reqs (~{}ms), post-fix={reqs} reqs ({}ms)",
            DELAY.as_millis() * BASELINE_REQUESTS as u128,
            elapsed.as_millis()
        );
        assert_eq!(
            reqs, EXPECTED_REQUESTS,
            "early exit must stop after preview page 1 (expected {EXPECTED_REQUESTS} requests, got {reqs})"
        );
        // Sequential execution of 13 requests at 50ms each takes >= 650ms; parallel execution takes ~250ms (5 RTTs).
        assert!(
            elapsed < DELAY * 10,
            "expected concurrent preview::plan to finish well under sequential time (< {}ms), took {}ms",
            (DELAY * 10).as_millis(),
            elapsed.as_millis()
        );
    }
}
