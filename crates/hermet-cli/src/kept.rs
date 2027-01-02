//! The settings of a Worker that a deploy keeps: CPU and subrequest limits, Observability, Logpush, Placement and Tail
//! Workers.
//!
//! An upload of a Worker (`PUT /workers/scripts/<name>`) removes each of them that it leaves out. They can be set in the
//! Cloudflare dashboard, and `cloudflare.rs` has a method only for Observability. So `hermet deploy` reads them, and sends
//! back what `cloudflare.rs` does not set. These five only: other settings are not sent back.
//!
//! The limits and Placement belong to a version of the Worker. They are read from the versions that serve production and
//! not from `/settings`, which answers with those of the last version uploaded, deployed or not (checked on Cloudflare,
//! 2027-01-02). The other three belong to the Worker itself (`/script-settings`).
//!
//! What was read is sent back as it is. Where that is not known to keep the setting, the deploy stops.

use hermet_build::CONFIG_RS;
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
    worker: WorkerSettings,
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
    // The two answers must be about the same state. Only between the reads of one deploy can a Worker without a version
    // appear: the session for its public files makes it
    let (had_versions, first) = match before {
        Some(before) => (!before.versions.is_empty(), false),
        None => (false, true),
    };
    let agree = match (&versions, &worker) {
        (Some(versions), Some(_)) => !(versions.is_empty() && had_versions),
        (Some(versions), None) => versions.is_empty() && !had_versions,
        (None, Some(_)) => !first && !had_versions,
        (None, None) => !had_versions,
    };
    if !agree {
        return Err(
            "Cloudflare's answers do not agree on whether the Worker has a deployed version"
                .to_string(),
        );
    }
    Ok(Settings {
        versions: versions.unwrap_or_default(),
        worker: worker.unwrap_or_default(),
    })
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

/// What an upload sends back.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Kept {
    /// The fields of its metadata: the name of each and its JSON text
    pub(crate) fields: Vec<(&'static str, String)>,
    /// What is kept, in words, one line for each setting
    pub(crate) lines: Vec<String>,
}

impl Settings {
    /// What to send back. `sets_observability`: `cloudflare.rs` sets Observability, which then takes the place of what
    /// the Worker has.
    pub(crate) fn kept(&self, sets_observability: bool) -> Result<Kept, Stop> {
        self.versions_agree()?;
        let mut kept = Kept::default();
        let mut keep = |name, value: &Json, lines: Vec<String>| {
            kept.fields.push((name, value.to_string()));
            kept.lines
                .extend(lines.into_iter().map(|line| format!("{line} (preserved)")));
        };
        if let Some(version) = self.versions.first() {
            if let Some(limits @ Json::Obj(fields)) = &version.limits {
                let lines = fields
                    .iter()
                    .filter(|(_, value)| *value != Json::Null)
                    .map(|(key, value)| format!("{}: {}", limit_name(key), limit(key, Some(value))))
                    .collect();
                keep("limits", limits, lines);
            }
            if let Some(placement) = &version.placement {
                let words = placement_words(placement).ok_or_else(|| Stop {
                    why: format!("Placement is set in a form that this version of Hermet does not know how to keep: {}. A deploy would remove it or change it", display_text(&placement.to_string())),
                    hint: Some("deploy with a newer version of Hermet that knows this form, or turn Placement off in the Worker's settings in the Cloudflare dashboard and deploy again".to_string()),
                })?;
                keep("placement", placement, vec![format!("Placement: {words}")]);
            }
        }
        if let (Some(observability), false) = (&self.worker.observability, sets_observability) {
            let lines = PARTS
                .iter()
                .filter(|(key, _)| part_on(Some(observability), key))
                .map(|(_, label)| format!("{label}: enabled"))
                .collect();
            keep("observability", observability, lines);
        }
        if self.worker.logpush {
            keep(
                "logpush",
                &Json::Bool(true),
                vec!["Logpush: enabled".to_string()],
            );
        }
        if let Some(tail) = &self.worker.tail_consumers {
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
    /// which is meant to stay is not guessed from their share of the traffic.
    fn versions_agree(&self) -> Result<(), Stop> {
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
            compare(
                &limit_name(key),
                &|v| v.limits.as_ref().and_then(|l| l.get(key)).cloned(),
                &|value| limit(key, value),
            );
        }
        compare(
            "Placement",
            &|v| v.placement.clone(),
            &|value| match value {
                None => "not set".to_string(),
                Some(p) => {
                    placement_words(p).unwrap_or_else(|| display_text(&p.to_string()).into_owned())
                }
            },
        );
        if differ.is_empty() {
            return Ok(());
        }
        Err(Stop {
            why: format!("the versions that are deployed now do not have the same settings, so which to keep is not known. {}", differ.join("; ")),
            hint: Some("finish the gradual deployment first, so that one version gets 100% of the traffic, and deploy again".to_string()),
        })
    }

    /// Whether the Worker has an Observability setting.
    pub(crate) fn has_observability(&self) -> bool {
        self.worker.observability.is_some()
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
            self.worker.observability.as_ref(),
            after.observability.as_ref(),
            &Json::parse(declared).unwrap_or(Json::Null),
        ))
    }
}

type Show<'a> = &'a dyn Fn(Option<&Json>) -> String;

fn limit_name(key: &str) -> String {
    match key {
        "cpu_ms" => "CPU limit".to_string(),
        "subrequests" => "subrequest limit".to_string(),
        other => format!("limit {}", display_text(other)),
    }
}

fn limit(key: &str, value: Option<&Json>) -> String {
    match value {
        None | Some(Json::Null) => "not set".to_string(),
        Some(value) if key == "cpu_ms" => format!("{value} ms"),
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
            worker: worker_settings_of(Some(&json(worker))).unwrap(),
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
        let kept = settings.kept(false).unwrap();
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
            .kept(true)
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
            assert_eq!(settings.kept(false).unwrap(), Kept::default());
        }
        // A Worker without a version can have the other three
        let kept = with(vec![], r#"{"logpush":true}"#).kept(false).unwrap();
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
                .kept(false)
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
                .kept(false)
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
        assert_eq!(same.kept(false).unwrap().fields.len(), 1);
        let cpu = with(
            vec![
                limits("a1", r#"{"cpu_ms":50,"subrequests":40}"#),
                limits("b2", r#"{"cpu_ms":200,"subrequests":40}"#),
            ],
            UNSET,
        );
        let why = cpu.kept(false).unwrap_err().why;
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
        let why = both.kept(false).unwrap_err().why;
        assert!(
            why.ends_with(
                "subrequest limit: 40 in a1, not set in b2; Placement: not set in a1, Smart in b2"
            ),
            "{why}"
        );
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
