//! The settings of a Worker that a deploy keeps: CPU and subrequest limits, Observability, Logpush, Placement and Tail
//! Workers.
//!
//! An upload of a Worker (`PUT /workers/scripts/<name>`) removes each of them that it leaves out. They can be set in the
//! Cloudflare dashboard, and `cloudflare.rs` has methods only for the CPU limit and Observability. So `hermet deploy`
//! reads them, and sends back what `cloudflare.rs` does not set. These five only: other settings are not sent back.
//!
//! The limits and Placement belong to a version of the Worker. They are read from the versions that serve production and
//! not from `/settings`, which answers with those of the last version uploaded, deployed or not (checked on Cloudflare,
//! 2027-01-02). The other three belong to the Worker itself (`/script-settings`).
//!
//! What was read is sent back as it is. Where that is not known to keep the setting, the deploy stops.

use hermet_build::{target::CpuLimit, CONFIG_RS};
use hermet_syntax::display_text;

use crate::{
    access::NO_SUCH_WORKER,
    api::{Api, Reply},
    deploy::run_bounded,
    json::Json,
    production::{of_worker, serving, unexpected},
};

/// Why a deploy cannot go on, and what to do about it. Without `hint`, the same command can be run again.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Stop {
    pub(crate) why: String,
    pub(crate) hint: Option<String>,
}

impl From<String> for Stop {
    fn from(why: String) -> Stop {
        Stop { why, hint: None }
    }
}

/// The settings as they were read. Each is `None` when it is not set.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Settings {
    /// The versions that serve production, more than one during a gradual deployment. Empty when the Worker does not
    /// exist, and when it has no version yet (a first deploy that stopped before its upload)
    versions: Vec<Version>,
    /// `None`: there is no such Worker
    worker: Option<WorkerSettings>,
}

#[derive(Debug, Clone, PartialEq)]
struct Version {
    id: String,
    limits: Option<Json>,
    placement: Option<Json>,
}

#[derive(Debug, Clone, PartialEq, Default)]
struct WorkerSettings {
    observability: Option<Json>,
    logpush: bool,
    tail_consumers: Option<Json>,
}

/// Reads the settings. `before`: what an earlier read of the same deploy gave; a version it has is not read again, as a
/// version does not change.
pub(crate) fn read(api: &Api, name: &str, before: Option<&Settings>) -> Result<Settings, String> {
    let (versions, worker) = std::thread::scope(|s| {
        let worker = s.spawn(|| worker_settings(api, name));
        let versions = versions(api, name, before.map_or(&[], |b| &b.versions));
        (versions, worker.join().expect("a request does not panic"))
    });
    let (versions, worker) = (versions?, worker?);
    if !agree(before, versions.as_deref(), worker.as_ref()) {
        return Err("Cloudflare's answers do not agree on whether the Worker exists and has a deployed version".to_string());
    }
    Ok(Settings {
        versions: versions.unwrap_or_default(),
        worker,
    })
}

/// Whether the answers about the versions and about the Worker's settings (`None`: there is no such Worker) can be true
/// together, and after what an earlier read of the same deploy gave. If not, something to keep could go unseen.
fn agree(
    before: Option<&Settings>,
    versions: Option<&[Version]>,
    worker: Option<&WorkerSettings>,
) -> bool {
    let same_state = versions.is_some() == worker.is_some();
    let no_version = versions.is_none_or(<[Version]>::is_empty);
    match before {
        None => same_state,
        // There was no Worker, so there was nothing to keep. The session for the public files makes one without a
        // version, and one of the two answers can be from before that
        Some(before) if before.worker.is_none() => same_state || no_version,
        // A Worker that was there, and a version it had, are still there
        Some(before) => {
            same_state && worker.is_some() && (before.versions.is_empty() || !no_version)
        }
    }
}

/// `None`: there is no such Worker.
fn get(api: &Api, path: &str) -> Result<Option<Reply>, String> {
    of_worker(api.get_with_retries(path)?)
}

/// `None`: there is no such Worker.
fn versions(api: &Api, name: &str, known: &[Version]) -> Result<Option<Vec<Version>>, String> {
    let Some(reply) = get(api, &format!("/workers/scripts/{name}/deployments"))? else {
        return Ok(None);
    };
    let ids = serving(&reply)?;
    run_bounded(&ids, |id| {
        if let Some(version) = known.iter().find(|v| v.id == *id) {
            return Ok(version.clone());
        }
        let reply = get(api, &format!("/workers/scripts/{name}/versions/{id}"))?;
        version_of(id, reply.as_ref().and_then(Reply::result))
    })
    .map(Some)
}

fn version_of(id: &str, result: Option<&Json>) -> Result<Version, String> {
    let unexpected = || unexpected(&format!("the version {id}"));
    let resources = object(result.and_then(|r| r.get("resources")))
        .ok()
        .flatten()
        .ok_or_else(unexpected)?;
    let part = |of: &str, key: &str| match object(resources.get(of)) {
        Ok(part) => object(part.and_then(|p| p.get(key))).map_err(|()| unexpected()),
        Err(()) => Err(unexpected()),
    };
    Ok(Version {
        id: id.to_string(),
        limits: part("script_runtime", "limits")?.cloned(),
        placement: part("script", "placement")?.cloned(),
    })
}

/// The object of a setting. `Ok(None)`: left out, `null` or `{}`, which all say that it is not set.
fn object(value: Option<&Json>) -> Result<Option<&Json>, ()> {
    match value {
        None | Some(Json::Null) => Ok(None),
        Some(Json::Obj(fields)) if fields.is_empty() => Ok(None),
        Some(value @ Json::Obj(_)) => Ok(Some(value)),
        Some(_) => Err(()),
    }
}

/// `None`: there is no such Worker.
fn worker_settings(api: &Api, name: &str) -> Result<Option<WorkerSettings>, String> {
    match get(api, &format!("/workers/scripts/{name}/script-settings"))? {
        Some(reply) => worker_settings_of(reply.result()).map(Some),
        None => Ok(None),
    }
}

fn worker_settings_of(result: Option<&Json>) -> Result<WorkerSettings, String> {
    let unexpected = |what: &str| unexpected(&format!("the Worker's {what}"));
    let result = match result {
        Some(result @ Json::Obj(_)) => result,
        _ => return Err(unexpected("settings")),
    };
    Ok(WorkerSettings {
        observability: object(result.get("observability"))
            .map_err(|()| unexpected("observability"))?
            .cloned(),
        logpush: match result.get("logpush") {
            None | Some(Json::Null) => false,
            Some(Json::Bool(on)) => *on,
            Some(_) => return Err(unexpected("logpush")),
        },
        tail_consumers: match result.get("tail_consumers") {
            None | Some(Json::Null) => None,
            Some(Json::Arr(list)) if list.is_empty() => None,
            Some(list @ Json::Arr(_)) => Some(list.clone()),
            Some(_) => return Err(unexpected("tail_consumers")),
        },
    })
}

/// What an upload sends back, with the CPU limit that `cloudflare.rs` sets in its place among the limits.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Kept {
    /// The fields of its metadata: the name of each and its JSON text
    pub(crate) fields: Vec<(&'static str, String)>,
    /// What is kept, in words, one line for each setting, and what the CPU limit in `cloudflare.rs` changes
    pub(crate) lines: Vec<String>,
}

impl Settings {
    /// What to send back. `cpu`: what `cloudflare.rs` says of the CPU limit, which then takes the place of the one the
    /// Worker has; the other limits stay. `sets_observability`: the same for the whole of Observability.
    pub(crate) fn kept(
        &self,
        cpu: Option<CpuLimit>,
        sets_observability: bool,
    ) -> Result<Kept, Stop> {
        // The form of each version's Placement first: another form stops the deploy whichever version has it
        for placement in self.versions.iter().filter_map(|v| v.placement.as_ref()) {
            if placement_words(placement).is_none() {
                return Err(Stop {
                    why: format!("Placement is set in a form that this version of Hermet does not know how to keep: {}. A deploy would remove it or change it", display_text(&placement.to_string())),
                    hint: Some("deploy with a newer version of Hermet that knows this form, or turn Placement off in the Worker's settings in the Cloudflare dashboard and deploy again".to_string()),
                });
            }
        }
        self.versions_agree(cpu.is_some())?;
        let mut kept = Kept::default();
        kept.lines.extend(cpu.and_then(|cpu| self.cpu_change(cpu)));
        let mut keep = |name, value: &Json, lines: Vec<String>| {
            kept.fields.push((name, value.to_string()));
            kept.lines
                .extend(lines.into_iter().map(|line| format!("{line} (preserved)")));
        };
        let mut limits = match self.versions.first().map(|v| &v.limits) {
            Some(Some(Json::Obj(fields))) => fields.clone(),
            _ => Vec::new(),
        };
        if cpu.is_some() {
            limits.retain(|(key, _)| key != CPU_MS);
        }
        let lines = limits
            .iter()
            .filter(|(_, value)| *value != Json::Null)
            .map(|(key, value)| format!("{}: {}", limit_name(key), limit(key, Some(value))))
            .collect();
        if let Some(CpuLimit::Ms(ms)) = cpu {
            limits.insert(0, (CPU_MS.to_string(), Json::Int(ms)));
        }
        if !limits.is_empty() {
            keep("limits", &Json::Obj(limits), lines);
        }
        if let Some(version) = self.versions.first() {
            let placement = version.placement.as_ref();
            if let Some((placement, words)) = placement.zip(placement.and_then(placement_words)) {
                keep("placement", placement, vec![format!("Placement: {words}")]);
            }
        }
        let worker = self.worker.as_ref();
        if let (Some(observability), false) = (self.observability(), sets_observability) {
            let lines = PARTS
                .iter()
                .filter(|(key, _)| part_on(Some(observability), key))
                .map(|(_, label)| format!("{label}: enabled"))
                .collect();
            keep("observability", observability, lines);
        }
        if worker.is_some_and(|w| w.logpush) {
            keep(
                "logpush",
                &Json::Bool(true),
                vec!["Logpush: enabled".to_string()],
            );
        }
        if let Some(tail) = worker.and_then(|w| w.tail_consumers.as_ref()) {
            let names: Vec<String> = tail
                .list()
                .iter()
                .map(|t| match t.get("service").and_then(Json::str) {
                    Some(service) => display_text(service).into_owned(),
                    None => display_text(&t.to_string()).into_owned(),
                })
                .collect();
            keep(
                "tail_consumers",
                tail,
                vec![format!("Tail Workers: {}", names.join(", "))],
            );
        }
        Ok(kept)
    }

    /// One upload can keep one value of a setting. During a gradual deployment the versions can have different ones, and
    /// which is meant to stay is not guessed from their share of the traffic. `sets_cpu`: `cloudflare.rs` says what the
    /// CPU limit is, so it does not have to be the same.
    fn versions_agree(&self, sets_cpu: bool) -> Result<(), Stop> {
        let Some((first, others)) = self.versions.split_first() else {
            return Ok(());
        };
        let mut differ = Vec::new();
        let mut compare = |name: &str, value: &dyn Fn(&Version) -> Option<Json>, show: Show| {
            let mine = value(first);
            if others
                .iter()
                .all(|v| same(value(v).as_ref(), mine.as_ref()))
            {
                return;
            }
            let each: Vec<String> = self
                .versions
                .iter()
                .map(|v| format!("{} in {}", show(value(v).as_ref()), v.id))
                .collect();
            differ.push(format!("{name}: {}", each.join(", ")));
        };
        let mut limits: Vec<&str> = Vec::new();
        for version in &self.versions {
            if let Some(Json::Obj(fields)) = &version.limits {
                for (key, _) in fields {
                    if !limits.contains(&key.as_str()) {
                        limits.push(key);
                    }
                }
            }
        }
        for key in limits {
            if sets_cpu && key == CPU_MS {
                continue;
            }
            compare(
                &limit_name(key),
                &|v| v.limits.as_ref().and_then(|l| l.get(key)).cloned(),
                &|value| limit(key, value),
            );
        }
        compare("Placement", &|v| v.placement.clone(), &|value| {
            value
                .and_then(placement_words)
                .unwrap_or_else(|| "not set".to_string())
        });
        if differ.is_empty() {
            return Ok(());
        }
        let mut hint = "finish the gradual deployment first, so that one version gets 100% of the traffic, and deploy again".to_string();
        if differ.len() == 1 && differ[0].starts_with(&limit_name(CPU_MS)) {
            hint.push_str(&format!(". Or write the CPU limit on the Worker in {CONFIG_RS}, and deploy again: .cpu_ms(…) sets it, and .cpu_ms_default() goes back to Cloudflare's default"));
        }
        Err(Stop {
            why: format!("the versions that are deployed now do not have the same settings, so which to keep is not known. {}", differ.join("; ")),
            hint: Some(hint),
        })
    }

    /// What the CPU limit in `cloudflare.rs` changes on a Worker with a version, in words. `None`: nothing.
    fn cpu_change(&self, cpu: CpuLimit) -> Option<String> {
        let (to, by) = match cpu {
            CpuLimit::Ms(ms) => (Some(Json::Int(ms)), ".cpu_ms"),
            CpuLimit::Default => (None, ".cpu_ms_default"),
        };
        let of = |v: &Version| v.limits.as_ref().and_then(|l| l.get(CPU_MS)).cloned();
        let show = |value: Option<&Json>| match value {
            None | Some(Json::Null) => "Cloudflare's default".to_string(),
            value => limit(CPU_MS, value),
        };
        let first = of(self.versions.first()?);
        let was = |v: &Version, value: Option<&Json>| same(of(v).as_ref(), value);
        if self.versions.iter().all(|v| was(v, to.as_ref())) {
            return None;
        }
        let before = if self.versions.iter().all(|v| was(v, first.as_ref())) {
            show(first.as_ref())
        } else {
            let each = self.versions.iter();
            let each: Vec<String> = each
                .map(|v| format!("{} in {}", show(of(v).as_ref()), v.id))
                .collect();
            each.join(", ")
        };
        Some(format!(
            "{}: {before} → {} ({by} in {CONFIG_RS})",
            limit_name(CPU_MS),
            show(to.as_ref())
        ))
    }

    /// Whether the Worker has an Observability setting.
    pub(crate) fn has_observability(&self) -> bool {
        self.observability().is_some()
    }

    fn observability(&self) -> Option<&Json> {
        self.worker.as_ref()?.observability.as_ref()
    }

    /// What changed in Observability when the upload put the one in `cloudflare.rs` (`declared`) in its place: read from
    /// Cloudflare, as it fills in what is left out.
    pub(crate) fn observability_changes(
        &self,
        api: &Api,
        name: &str,
        declared: &str,
    ) -> Result<Vec<String>, String> {
        let after = worker_settings(api, name)?.ok_or_else(|| {
            format!("Cloudflare says that the Worker does not exist ({NO_SUCH_WORKER})")
        })?;
        Ok(changes(
            self.observability(),
            after.observability.as_ref(),
            &Json::parse(declared).unwrap_or(Json::Null),
        ))
    }
}

type Show<'a> = &'a dyn Fn(Option<&Json>) -> String;

/// The name of the CPU limit among the limits.
const CPU_MS: &str = "cpu_ms";

fn limit_name(key: &str) -> String {
    match key {
        CPU_MS => "CPU limit".to_string(),
        "subrequests" => "subrequest limit".to_string(),
        other => format!("limit {}", display_text(other)),
    }
}

fn limit(key: &str, value: Option<&Json>) -> String {
    match value {
        None | Some(Json::Null) => "not set".to_string(),
        Some(value) if key == CPU_MS => format!("{value} ms"),
        Some(value) => display_text(&value.to_string()).into_owned(),
    }
}

/// Placement in words, for the forms that stay as they are when they are sent back (checked on Cloudflare, 2027-01-02).
/// `None`: another form.
fn placement_words(placement: &Json) -> Option<String> {
    let Json::Obj(fields) = placement else {
        return None;
    };
    let text = |key: &str| placement.get(key).and_then(Json::str);
    match (text("mode")?, fields.len()) {
        ("smart", 1) => Some("Smart".to_string()),
        ("targeted", 2) => {
            let [target @ Json::Obj(parts)] = placement.get("target")?.list() else {
                return None;
            };
            let (key, words) = match target.get("type")?.str()? {
                "region" => ("region", "region"),
                "http" => ("hostname", "near the HTTP host"),
                "tcp" => ("host", "near the TCP host"),
                _ => return None,
            };
            let value = target.get(key)?.str()?;
            (parts.len() == 2).then(|| format!("{words} {}", display_text(value)))
        }
        _ => None,
    }
}

/// Whether two values are the same, whatever the order of the fields of an object. `null` is a field that is left out.
fn same(a: Option<&Json>, b: Option<&Json>) -> bool {
    match (a.unwrap_or(&Json::Null), b.unwrap_or(&Json::Null)) {
        (Json::Obj(x), Json::Obj(y)) => x
            .iter()
            .chain(y)
            .all(|(key, _)| same(a.and_then(|a| a.get(key)), b.and_then(|b| b.get(key)))),
        (Json::Arr(x), Json::Arr(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(Some(x), Some(y)))
        }
        (x, y) => x == y || x.number().is_some_and(|n| y.number() == Some(n)),
    }
}

/// The parts of Observability that are turned on and off by themselves.
const PARTS: [(&str, &str); 4] = [
    ("logs", "Workers Logs"),
    ("traces", "Workers Traces"),
    ("issues", "Workers Issues"),
    ("agents", "Agents observability"),
];

/// Whether a part is on, in an answer of Cloudflare (which names each part that is on).
fn part_on(observability: Option<&Json>, part: &str) -> bool {
    observability
        .and_then(|o| o.get(part)?.get("enabled"))
        .is_some_and(|on| *on == Json::Bool(true))
}

fn changes(before: Option<&Json>, after: Option<&Json>, declared: &Json) -> Vec<String> {
    let source = |path: &[&str]| {
        let named = path
            .iter()
            .try_fold(declared, |at, key| at.get(key))
            .is_some();
        let set = if named { "set" } else { "not" };
        format!("({set} in .observability in {CONFIG_RS})")
    };
    let on = |is: bool| if is { "enabled" } else { "disabled" };
    let mut lines = Vec::new();
    // The values of what is on before and after; those of a part that was turned on or off say nothing more
    let mut compare = |path: &[&str], a: Option<&Json>, b: Option<&Json>| {
        if same(a, b) {
            return;
        }
        let show = |value: Option<&Json>| match value {
            None | Some(Json::Null) => "not set".to_string(),
            Some(value) => display_text(&value.to_string()).into_owned(),
        };
        lines.push(format!(
            "Observability {}: {} → {} {}",
            display_text(&path.join(".")),
            show(a),
            show(b),
            source(path)
        ));
    };
    let is_part = |key: &str| PARTS.iter().any(|(part, _)| *part == key);
    if let (Some(a), Some(b)) = (before, after) {
        for key in keys(Some(a), Some(b)) {
            if key != "enabled" && !is_part(key) {
                compare(&[key], a.get(key), b.get(key));
            }
        }
    }
    let mut switched = Vec::new();
    for (part, label) in PARTS {
        let (was, is) = (part_on(before, part), part_on(after, part));
        if was != is {
            // `enabled` turns them all off
            let all_off = !is && declared.get("enabled") == Some(&Json::Bool(false));
            let path = if all_off { "enabled" } else { part };
            switched.push(format!(
                "{label}: {} → {} {}",
                on(was),
                on(is),
                source(&[path])
            ));
        } else if is {
            let (a, b) = (
                before.and_then(|o| o.get(part)),
                after.and_then(|o| o.get(part)),
            );
            for key in keys(a, b) {
                compare(
                    &[part, key],
                    a.and_then(|a| a.get(key)),
                    b.and_then(|b| b.get(key)),
                );
            }
        }
    }
    switched.extend(lines);
    switched
}

/// The names of the fields of two objects, each once.
fn keys<'a>(a: Option<&'a Json>, b: Option<&'a Json>) -> Vec<&'a str> {
    let mut keys: Vec<&str> = Vec::new();
    for object in [a, b].into_iter().flatten() {
        if let Json::Obj(fields) = object {
            for (key, _) in fields {
                if !keys.contains(&key.as_str()) {
                    keys.push(key);
                }
            }
        }
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(text: &str) -> Json {
        Json::parse(text).unwrap()
    }

    fn version(id: &str, runtime: &str, script: &str) -> Version {
        let result = json(&format!(
            r#"{{"id":"{id}","resources":{{"bindings":[],"script":{script},"script_runtime":{runtime}}}}}"#
        ));
        version_of(id, Some(&result)).unwrap()
    }

    fn with(versions: Vec<Version>, worker: &str) -> Settings {
        Settings {
            versions,
            worker: Some(worker_settings_of(Some(&json(worker))).unwrap()),
        }
    }

    const UNSET: &str =
        r#"{"logpush":false,"tags":["trial"],"tail_consumers":null,"observability":null}"#;
    /// As Cloudflare answered on 2027-01-02
    const OBSERVABILITY: &str = r#"{"enabled":true,"head_sampling_rate":1,"redact_query_string":false,"logs":{"enabled":true,"head_sampling_rate":1,"persist":true,"invocation_logs":true},"traces":{"enabled":false,"persist":true,"head_sampling_rate":1},"issues":{"enabled":true}}"#;

    #[test]
    fn all_five_settings_go_back_as_they_were_read() {
        let worker = format!(
            r#"{{"logpush":true,"tags":[],"tail_consumers":[{{"service":"log-reader"}}],"observability":{OBSERVABILITY}}}"#
        );
        let one = version(
            "a1",
            r#"{"limits":{"cpu_ms":50,"subrequests":40},"usage_model":"standard"}"#,
            r#"{"etag":"e","placement":{"mode":"smart"},"placement_mode":"smart"}"#,
        );
        let settings = with(vec![one], &worker);
        let kept = settings.kept(None, false).unwrap();
        assert_eq!(
            kept.fields,
            [
                ("limits", r#"{"cpu_ms":50,"subrequests":40}"#.to_string()),
                ("placement", r#"{"mode":"smart"}"#.to_string()),
                ("observability", OBSERVABILITY.to_string()),
                ("logpush", "true".to_string()),
                (
                    "tail_consumers",
                    r#"[{"service":"log-reader"}]"#.to_string()
                ),
            ]
        );
        assert_eq!(
            kept.lines,
            [
                "CPU limit: 50 ms (preserved)",
                "subrequest limit: 40 (preserved)",
                "Placement: Smart (preserved)",
                "Workers Logs: enabled (preserved)",
                "Workers Issues: enabled (preserved)",
                "Logpush: enabled (preserved)",
                "Tail Workers: log-reader (preserved)",
            ]
        );
        // The one in cloudflare.rs takes the place of the Worker's
        let names: Vec<&str> = settings
            .kept(None, true)
            .unwrap()
            .fields
            .iter()
            .map(|(name, _)| *name)
            .collect();
        assert_eq!(names, ["limits", "placement", "logpush", "tail_consumers"]);
    }

    #[test]
    fn nothing_is_sent_or_said_when_nothing_is_set() {
        for settings in [
            Settings::default(),
            with(vec![], UNSET),
            with(vec![version("a1", "{}", r#"{"etag":"e"}"#)], UNSET),
            with(
                vec![version("a1", r#"{"limits":{}}"#, r#"{"placement":null}"#)],
                r#"{"tail_consumers":[]}"#,
            ),
        ] {
            assert_eq!(settings.kept(None, false).unwrap(), Kept::default());
        }
        // A Worker without a version can have the other three
        let kept = with(vec![], r#"{"logpush":true}"#)
            .kept(None, false)
            .unwrap();
        assert_eq!(kept.fields, [("logpush", "true".to_string())]);
    }

    /// The API schema does not have `type`; the real answers do (2027-01-02).
    #[test]
    fn placement_is_kept_in_the_forms_cloudflare_answers_with() {
        for (placement, words) in [
            (r#"{"mode":"smart"}"#, "Smart"),
            (
                r#"{"mode":"targeted","target":[{"region":"aws:us-east-1","type":"region"}]}"#,
                "region aws:us-east-1",
            ),
            (
                r#"{"mode":"targeted","target":[{"hostname":"hermet-trial.test","type":"http"}]}"#,
                "near the HTTP host hermet-trial.test",
            ),
            (
                r#"{"mode":"targeted","target":[{"host":"hermet-trial.test:5432","type":"tcp"}]}"#,
                "near the TCP host hermet-trial.test:5432",
            ),
        ] {
            let script = format!(r#"{{"placement":{placement}}}"#);
            let kept = with(vec![version("a1", "{}", &script)], UNSET)
                .kept(None, false)
                .unwrap();
            assert_eq!(kept.fields, [("placement", placement.to_string())]);
            assert_eq!(kept.lines, [format!("Placement: {words} (preserved)")]);
        }
        for other in [
            r#"{"mode":"off"}"#,
            r#"{"mode":"smart","hint":"wnam"}"#,
            r#"{"region":"aws:us-east-1"}"#,
            r#"{"mode":"targeted","target":[]}"#,
            r#"{"mode":"targeted","target":[{"region":"aws:us-east-1"}]}"#,
            r#"{"mode":"targeted","target":[{"region":"aws:us-east-1","type":"zone"}]}"#,
            r#"{"mode":"targeted","target":[{"region":"aws:us-east-1","type":"http"}]}"#,
            r#"{"mode":"targeted","target":[{"region":"aws:us-east-1","type":"region","weight":1}]}"#,
            r#"{"mode":"targeted","target":[{"region":"a:b","type":"region"},{"region":"a:c","type":"region"}]}"#,
        ] {
            let script = format!(r#"{{"placement":{other}}}"#);
            let stop = with(vec![version("a1", "{}", &script)], UNSET)
                .kept(None, false)
                .unwrap_err();
            assert!(
                stop.why.contains("Placement") && stop.why.contains(other),
                "{stop:?}"
            );
            assert!(stop.hint.is_some());
        }
    }

    #[test]
    fn versions_that_differ_in_what_is_kept_stop_the_deploy() {
        let limits = |id: &str, limits: &str| {
            version(id, &format!(r#"{{"limits":{limits}}}"#), r#"{"etag":"e"}"#)
        };
        // The same values in another order
        let same = with(
            vec![
                limits("a1", r#"{"cpu_ms":50,"subrequests":40}"#),
                limits("b2", r#"{"subrequests":40,"cpu_ms":50}"#),
            ],
            UNSET,
        );
        assert_eq!(same.kept(None, false).unwrap().fields.len(), 1);
        let cpu = with(
            vec![
                limits("a1", r#"{"cpu_ms":50,"subrequests":40}"#),
                limits("b2", r#"{"cpu_ms":200,"subrequests":40}"#),
            ],
            UNSET,
        );
        let why = cpu.kept(None, false).unwrap_err().why;
        assert!(
            why.ends_with("CPU limit: 50 ms in a1, 200 ms in b2"),
            "{why}"
        );
        // One that has none differs from one that has a value
        let both = with(
            vec![
                limits("a1", r#"{"subrequests":40}"#),
                version("b2", "{}", r#"{"placement":{"mode":"smart"}}"#),
            ],
            UNSET,
        );
        let why = both.kept(None, false).unwrap_err().why;
        assert!(
            why.ends_with(
                "subrequest limit: 40 in a1, not set in b2; Placement: not set in a1, Smart in b2"
            ),
            "{why}"
        );
    }

    /// The CPU limit in `cloudflare.rs` takes the place of the Worker's, and the other limits stay.
    #[test]
    fn the_cpu_limit_in_cloudflare_rs_changes_that_limit_alone() {
        let limits = |id: &str, limits: &str| {
            version(id, &format!(r#"{{"limits":{limits}}}"#), r#"{"etag":"e"}"#)
        };
        let one = |text: &str| with(vec![limits("a1", text)], UNSET);
        let (ms, default) = (Some(CpuLimit::Ms(100)), Some(CpuLimit::Default));
        const SET: &str = "(.cpu_ms in cloudflare.rs)";
        const UNDONE: &str = "(.cpu_ms_default in cloudflare.rs)";
        let both = r#"{"subrequests":40,"cpu_ms":50}"#;
        for (settings, cpu, sent, lines) in [
            (
                one(both),
                ms,
                r#"{"cpu_ms":100,"subrequests":40}"#,
                vec![
                    format!("CPU limit: 50 ms → 100 ms {SET}"),
                    "subrequest limit: 40 (preserved)".to_string(),
                ],
            ),
            (
                one(both),
                default,
                r#"{"subrequests":40}"#,
                vec![
                    format!("CPU limit: 50 ms → Cloudflare's default {UNDONE}"),
                    "subrequest limit: 40 (preserved)".to_string(),
                ],
            ),
            (
                one(r#"{"cpu_ms":50}"#),
                default,
                "",
                vec![format!("CPU limit: 50 ms → Cloudflare's default {UNDONE}")],
            ),
            (
                one("{}"),
                ms,
                r#"{"cpu_ms":100}"#,
                vec![format!("CPU limit: Cloudflare's default → 100 ms {SET}")],
            ),
            // No change, and a Worker without a version: nothing to say
            (one(r#"{"cpu_ms":100}"#), ms, r#"{"cpu_ms":100}"#, vec![]),
            (one("{}"), default, "", vec![]),
            (Settings::default(), ms, r#"{"cpu_ms":100}"#, vec![]),
            (Settings::default(), default, "", vec![]),
        ] {
            let kept = settings.kept(cpu, false).unwrap();
            let fields: Vec<&str> = kept.fields.iter().map(|(_, json)| json.as_str()).collect();
            assert_eq!(fields.concat(), sent);
            assert_eq!(kept.lines, lines);
        }

        // Versions that differ in the CPU limit alone: cloudflare.rs decides, or the deploy stops and says that it can
        let gradual = |second: &str| with(vec![limits("a1", both), limits("b2", second)], UNSET);
        let cpu = gradual(r#"{"cpu_ms":200,"subrequests":40}"#);
        let hint = |settings: &Settings, cpu| settings.kept(cpu, false).unwrap_err().hint.unwrap();
        let said = hint(&cpu, None);
        assert!(
            said.contains("finish the gradual deployment first")
                && said.contains(".cpu_ms(…)")
                && said.contains(".cpu_ms_default()"),
            "{said}"
        );
        assert_eq!(
            cpu.kept(ms, false).unwrap().lines[0],
            format!("CPU limit: 50 ms in a1, 200 ms in b2 → 100 ms {SET}")
        );
        assert_eq!(
            cpu.kept(default, false).unwrap().fields,
            [("limits", r#"{"subrequests":40}"#.to_string())]
        );
        // What else differs still stops it
        let more = gradual(r#"{"cpu_ms":200,"subrequests":60}"#);
        assert!(!hint(&more, None).contains(".cpu_ms"));
        for says in [ms, default] {
            let why = more.kept(says, false).unwrap_err().why;
            assert!(
                why.contains("subrequest limit: 40 in a1, 60 in b2") && !why.contains("CPU limit"),
                "{why}"
            );
        }
    }

    /// Each is checked by itself, so the order Cloudflare lists them in does not matter.
    #[test]
    fn placement_in_another_form_stops_whichever_version_has_it() {
        let smart = version("a1", "{}", r#"{"placement":{"mode":"smart"}}"#);
        let other = version("b2", "{}", r#"{"placement":{"mode":"smart","hint":null}}"#);
        let stop = |versions| with(versions, UNSET).kept(None, false).unwrap_err();
        let first = stop(vec![other.clone(), smart.clone()]);
        assert!(first.why.contains("does not know how to keep"), "{first:?}");
        assert_eq!(first, stop(vec![smart, other]));
    }

    #[test]
    fn two_answers_that_are_not_about_the_same_worker_stop_the_deploy() {
        let none = Settings::default();
        let no_version = with(vec![], r#"{"logpush":true}"#);
        let deployed = with(vec![version("a1", "{}", "{}")], UNSET);
        // After each earlier read, the answers that let the deploy go on. The deployments say that there is no such Worker
        // (-), one without a version (0) or one with a version (1); the settings that there is none (-) or one (0)
        let cases: [(Option<&Settings>, &[&str]); 4] = [
            (None, &["--", "00", "10"]),
            // The session for the public files makes the Worker, and one of the two answers can be from before that
            (Some(&none), &["--", "-0", "0-", "00", "10"]),
            (Some(&no_version), &["00", "10"]),
            (Some(&deployed), &["10"]),
        ];
        for (before, go_on) in cases {
            for case in ["--", "-0", "0-", "00", "1-", "10"] {
                let versions = match &case[..1] {
                    "-" => None,
                    "0" => Some(Vec::new()),
                    _ => Some(deployed.versions.clone()),
                };
                let settings = case.ends_with('0').then(WorkerSettings::default);
                assert_eq!(
                    agree(before, versions.as_deref(), settings.as_ref()),
                    go_on.contains(&case),
                    "{case} after {before:?}"
                );
            }
        }
    }

    #[test]
    fn an_answer_in_another_form_is_not_taken_for_unset() {
        for result in [
            "{}",
            r#"{"resources":[]}"#,
            r#"{"resources":{"script_runtime":{"limits":[50]}}}"#,
            r#"{"resources":{"script_runtime":"standard"}}"#,
            r#"{"resources":{"script":{"placement":"smart"}}}"#,
        ] {
            assert!(version_of("a1", Some(&json(result))).is_err(), "{result}");
        }
        assert!(version_of("a1", None).is_err());
        for result in [
            "[]",
            r#"{"observability":true}"#,
            r#"{"logpush":"on"}"#,
            r#"{"tail_consumers":{"service":"a"}}"#,
        ] {
            assert!(worker_settings_of(Some(&json(result))).is_err(), "{result}");
        }
        assert!(worker_settings_of(None).is_err());
    }

    #[test]
    fn what_cloudflare_rs_changes_in_observability_is_said() {
        let before = json(OBSERVABILITY);
        let of = |after: Option<&str>, declared: &str| {
            changes(Some(&before), after.map(json).as_ref(), &json(declared))
        };
        assert!(of(Some(OBSERVABILITY), r#"{"enabled":true}"#).is_empty());
        // Issues is left out, and the sampling rate of the logs is another
        let after = r#"{"enabled":true,"head_sampling_rate":1,"redact_query_string":false,"logs":{"enabled":true,"head_sampling_rate":0.5,"persist":true,"invocation_logs":true}}"#;
        assert_eq!(
            of(
                Some(after),
                r#"{"enabled":true,"logs":{"enabled":true,"head_sampling_rate":0.5}}"#
            ),
            [
                "Workers Issues: enabled → disabled (not in .observability in cloudflare.rs)",
                "Observability logs.head_sampling_rate: 1 → 0.5 (set in .observability in cloudflare.rs)",
            ]
        );
        // `{"enabled": false}` removes the whole setting
        assert_eq!(
            of(None, r#"{"enabled":false}"#),
            [
                "Workers Logs: enabled → disabled (set in .observability in cloudflare.rs)",
                "Workers Issues: enabled → disabled (set in .observability in cloudflare.rs)",
            ]
        );
    }
}
