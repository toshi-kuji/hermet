//! The build record of a site configured in Rust (`cloudflare.rs`): what `hermet build` (and the build inside `hermet deploy`)
//! writes when everything it builds is in place, and what `hermet deploy --no-build` checks before it calls any API.
//!
//! `--no-build` sends artifacts that are already in the site folder. Nothing else says which mode they were built for, or
//! that the Worker and the public files come from the same build: a Worker built for `dev` could be sent to `default`'s
//! target, and after a failed static generation a new Worker sits beside the previous pages. The record ties them together:
//!
//! - `sessions`: whether the completed manifest needs a session key (assumed true for older builds)
//! - `development`: `true` when `hermet dev` made the Worker without optimizing it. `hermet dev --no-build` takes such a
//!   record and a deploy does not. It is written as version 3, which a `hermet` from before it refuses as well
//! - `mode`: the mode the build evaluated
//! - `config`: a hash of that mode's resolved configuration (keys in a fixed order). The configuration itself is not copied
//!   into the record: values read with `ctx.require_env` stay out of it
//! - `worker`: every file of the Worker (the main module and what it imports), by name, with a hash of its contents
//! - `public`: every public file by path with its hash and size, and `_headers` / `_redirects` with a hash of their contents;
//!   `null` when the site has no public files
//!
//! The record is one file in `.hermet/` (outside the public directory, so it is never served). A build job passes it on
//! together with the Worker's folder and the public directory. A build removes it when it starts and writes it only when the
//! build, the static generation and the checks of their output have all passed, so a failed build leaves no record.
//! `--no-build` stops when there is no record or anything in it differs from what it is about to send.

use std::{collections::BTreeMap, fs, path::Path};

use hermet_build::{diag::json_string, json::Json, target::Resolved};

use crate::assets::Entry;

/// Where the record is, relative to the site folder.
pub(crate) const FILE: &str = ".hermet/build-record.json";

/// 2: the build also checked the manifest of the Worker it made (#398). A record of version 1 says nothing of that, and
/// is not taken: the build that wrote it may have made a Worker whose manifest stops at its first request.
const VERSION: i64 = 2;

/// The version of a record of a development build (`hermet dev`; Issue #565). A version of its own, because a `hermet`
/// that knows only version 2 would pass over a field it does not know, and deploy the build.
const DEVELOPMENT_VERSION: i64 = 3;

/// What the record says of a build beside what [`Record`] compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Facts {
    /// The completed manifest needs a session key
    pub(crate) sessions: bool,
    /// The Worker is a development build of `hermet dev`: not one to deploy
    pub(crate) development: bool,
}

/// What a deploy sends, as the record describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Record {
    mode: String,
    config: String,
    worker: BTreeMap<String, String>,
    public: Option<BTreeMap<String, String>>,
}

fn hex(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

impl Record {
    /// The record of what was read from the site folder: the Worker's files (`modules`: name and contents) and the public files
    /// (`public`: the list, and the contents of `_headers` and `_redirects`), built for `mode` with the configuration `me`.
    pub(crate) fn of(
        mode: &str,
        me: &Resolved,
        modules: &BTreeMap<String, crate::deploy::Module>,
        public: Option<(&[Entry], Option<&str>, Option<&str>)>,
    ) -> Record {
        // The Worker's contents are the ones already read (and the ones a deploy sends); no file is read here
        let worker = modules
            .iter()
            .map(|(name, module)| (name.clone(), hex(&module.bytes)))
            .collect();
        let public = public.map(|(entries, headers, redirects)| {
            // Public files are listed by their URL path (starting with /); the two rule files by their bare name
            let mut files: BTreeMap<String, String> = entries
                .iter()
                .map(|e| (e.path.clone(), format!("{}:{}", e.hash, e.size)))
                .collect();
            for (name, text) in [("_headers", headers), ("_redirects", redirects)] {
                if let Some(text) = text {
                    files.insert(name.to_string(), hex(text.as_bytes()));
                }
            }
            files
        });
        Record {
            mode: mode.to_string(),
            config: hex(config_text(me).as_bytes()),
            worker,
            public,
        }
    }

    fn to_json(&self, facts: Facts) -> String {
        let Facts {
            sessions,
            development,
        } = facts;
        let (version, development) = if development {
            (DEVELOPMENT_VERSION, ",\"development\":true")
        } else {
            (VERSION, "")
        };
        let map = |m: &BTreeMap<String, String>| {
            format!(
                "{{{}}}",
                m.iter()
                    .map(|(k, v)| format!("{}:{}", json_string(k), json_string(v)))
                    .collect::<Vec<_>>()
                    .join(",")
            )
        };
        let public = self
            .public
            .as_ref()
            .map(map)
            .unwrap_or_else(|| "null".to_string());
        format!("{{\"version\":{version},\"mode\":{},\"config\":{},\"worker\":{},\"public\":{public},\"sessions\":{sessions}{development}}}\n", json_string(&self.mode), json_string(&self.config), map(&self.worker))
    }

    fn from_json(text: &str) -> Result<(Record, Facts), String> {
        let json = Json::parse(text.trim_end()).ok_or("it is not JSON")?;
        let development = match json.get("version") {
            Some(Json::Int(VERSION)) => false,
            Some(Json::Int(DEVELOPMENT_VERSION)) => true,
            Some(Json::Int(1)) => return Err("it was written by an earlier hermet, whose build did not check the manifest of the Worker it made".to_string()),
            _ => return Err(format!("it is not a version {VERSION} record")),
        };
        let text_of = |key: &str| {
            json.get(key)
                .and_then(|v| v.str())
                .map(str::to_string)
                .ok_or(format!("it has no {key}"))
        };
        let map = |value: &Json, key: &str| -> Result<BTreeMap<String, String>, String> {
            let Json::Obj(fields) = value else {
                return Err(format!("{key} is not an object"));
            };
            fields
                .iter()
                .map(|(k, v)| {
                    v.str()
                        .map(|v| (k.clone(), v.to_string()))
                        .ok_or(format!("{key} holds something other than text"))
                })
                .collect()
        };
        let worker = map(json.get("worker").ok_or("it has no worker")?, "worker")?;
        let public = match json.get("public") {
            None => return Err("it has no public".to_string()),
            Some(Json::Null) => None,
            Some(files) => Some(map(files, "public")?),
        };
        let sessions = match json.get("sessions") {
            Some(Json::Bool(value)) => *value,
            None => true, // Version 2 records written before #583.
            _ => return Err("sessions is not a boolean".to_string()),
        };
        Ok((
            Record {
                mode: text_of("mode")?,
                config: text_of("config")?,
                worker,
                public,
            },
            Facts {
                sessions,
                development,
            },
        ))
    }

    /// The first difference between what was built (`self`) and what is about to be sent (`now`), in words; `None` if there is none.
    fn difference(&self, now: &Record) -> Option<String> {
        if self.mode != now.mode {
            return Some(format!(
                "the artifacts were built for mode {}, and this deploy is for mode {}",
                self.mode, now.mode
            ));
        }
        if self.config != now.config {
            return Some(format!("the configuration of mode {} is not the one the artifacts were built with (cloudflare.rs, or an environment variable it reads, changed since the build)", now.mode));
        }
        let files = |what: &str,
                     built: &BTreeMap<String, String>,
                     now: &BTreeMap<String, String>|
         -> Option<String> {
            if let Some(name) = built
                .iter()
                .find(|(k, v)| now.get(*k).is_some_and(|n| n != *v))
                .map(|(k, _)| k)
            {
                return Some(format!("{what} {name} is not the one that was built (its contents changed since the build)"));
            }
            if let Some(name) = now.keys().find(|k| !built.contains_key(*k)) {
                return Some(format!(
                    "{what} {name} was not there when the build finished"
                ));
            }
            built
                .keys()
                .find(|k| !now.contains_key(*k))
                .map(|name| format!("{what} {name} was built and is no longer there"))
        };
        if let Some(d) = files("the Worker file", &self.worker, &now.worker) {
            return Some(d);
        }
        match (&self.public, &now.public) {
            (None, None) => None,
            (Some(built), Some(now)) => files("the public file", built, now),
            (None, Some(_)) => {
                Some("the site has public files now, and had none when it was built".to_string())
            }
            (Some(_), None) => {
                Some("the site was built with public files, and has none now".to_string())
            }
        }
    }

    /// Writes the record into the site folder `dir`.
    pub(crate) fn write(&self, dir: &Path, facts: Facts) -> Result<(), String> {
        let file = dir.join(FILE);
        fs::create_dir_all(file.parent().unwrap())
            .and_then(|_| fs::write(&file, self.to_json(facts)))
            .map_err(|e| format!("cannot write {}: {e}", file.display()))
    }

    /// Checks that `self` (what is about to be sent) is what the record in `dir` says was built. `Err` says why not.
    /// On success, returns what else the record says of the build.
    fn check(&self, dir: &Path) -> Result<Facts, String> {
        let file = dir.join(FILE);
        let text = match fs::read_to_string(&file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(format!("there is no build record ({FILE}). It is written when a build has finished completely; a build that failed, or artifacts made some other way, have none"))
            }
            Err(e) => return Err(format!("cannot read the build record {FILE}: {e}")),
        };
        let (built, facts) = Record::from_json(&text)
            .map_err(|e| format!("cannot use the build record {FILE}: {e}"))?;
        match built.difference(self) {
            Some(d) => Err(format!(
                "the artifacts in place do not match the build record ({FILE}): {d}"
            )),
            None => Ok(facts),
        }
    }

    /// [`Record::check`] for `hermet dev --no-build`, which also takes a development build.
    pub(crate) fn check_for_dev(&self, dir: &Path) -> Result<Facts, String> {
        self.check(dir)
    }

    /// [`Record::check`] for a deploy, which does not take a development build. Returns whether the checked manifest
    /// needs a session key.
    pub(crate) fn check_for_deploy(&self, dir: &Path) -> Result<bool, String> {
        match self.check(dir)? {
            Facts { development: true, .. } => Err("the artifacts in place are a development build of hermet dev (the Worker is not optimized), which is not deployed".to_string()),
            Facts { sessions, .. } => Ok(sessions),
        }
    }
}

/// The text the record's `config` is the hash of: everything of the mode's configuration that a build depends on.
///
/// Wrangler's settings, written with their keys in order (a sorted table), so the same configuration gives the same
/// text; then the settings that are Hermet's own and are kept beside them. `web_analytics` is one: it changes the pages'
/// Content Security Policy, which is written at build time, so artifacts built without it must not pass for a
/// configuration that has it, nor the other way round (2026-11-30, found in review: only Wrangler's settings were
/// hashed, and `deploy --no-build` took the earlier build). A setting that is off adds nothing, so a record made before
/// the setting existed still matches.
fn config_text(me: &Resolved) -> String {
    let mut text = me.wrangler_json();
    if me.web_analytics {
        text.push_str("\nweb_analytics=true");
    }
    // The public origin is written into the pages (rel="canonical") and the sitemap at build time
    if let Some(origin) = &me.public_origin {
        text.push_str(&format!("\npublic_origin={origin}"));
    }
    // The base path is in every URL of the pages, the CSS and the JS, and in the Worker
    if !me.base_path.is_empty() {
        text.push_str(&format!("\nbase_path={}", me.base_path));
    }
    // The Service Worker is written into every page (its registration and the policy) and into /sw.js at build time
    match &me.service_worker {
        None => {}
        Some(hermet_build::target::ServiceWorker::Scope(scope)) => {
            text.push_str(&format!("\nservice_worker={scope}"))
        }
        Some(hermet_build::target::ServiceWorker::Removed) => {
            text.push_str("\nservice_worker removed")
        }
    }
    // Not in the build's output. A deploy takes the Worker's CPU limit away with it and keeps the limit without it, so
    // deploy --no-build tells the two apart, as it does a limit in milliseconds (one of Wrangler's settings, above)
    if me.cpu_ms_default {
        text.push_str("\ncpu_ms_default=true");
    }
    text
}

/// Removes the record (a build is starting: until it finishes, what is in the site folder is not one build's output).
pub(crate) fn remove(dir: &Path) -> Result<(), String> {
    match fs::remove_file(dir.join(FILE)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("cannot remove the build record {FILE}: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(
        mode: &str,
        config: &str,
        worker: &[(&str, &str)],
        public: Option<&[(&str, &str)]>,
    ) -> Record {
        let map = |m: &[(&str, &str)]| {
            m.iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        Record {
            mode: mode.to_string(),
            config: config.to_string(),
            worker: map(worker),
            public: public.map(map),
        }
    }

    /// What a build depends on is in the hash: Wrangler's settings, and Hermet's own beside them (web_analytics).
    #[test]
    fn the_configuration_hash_covers_hermets_own_settings() {
        let of = |extra: &str| {
            let json = format!("{{\"mode\":\"default\",\"wrangler\":{{\"name\":\"x\",\"main\":\"build/index.js\"}},\"assets\":{{}}{extra}}}");
            let me = Resolved::from_config_json(&json, false).unwrap();
            Record::of("default", &me, &BTreeMap::new(), None).config
        };
        let (off, on) = (of(""), of(",\"web_analytics\":true"));
        assert_ne!(
            off, on,
            "a build without web_analytics must not pass for a configuration with it"
        );
        // Off, written or not, is the same configuration: records made before the setting existed still match
        assert_eq!(off, of(",\"web_analytics\":false"));
        // The public origin is written into the pages at build time: another origin is another build
        let (a, b) = (
            of(",\"public_origin\":\"https://a.example\""),
            of(",\"public_origin\":\"https://b.example\""),
        );
        assert!(off != a && a != b);
        let (built_off, now_on) = (
            record("default", &off, &[], None),
            record("default", &on, &[], None),
        );
        assert!(built_off
            .difference(&now_on)
            .is_some_and(|why| why.contains("configuration of mode default")));
        assert!(now_on.difference(&built_off).is_some());
    }

    /// What cloudflare.rs says of the CPU limit decides what a deploy does to the Worker's, so a build made with one of the
    /// three states is not deployed with another.
    #[test]
    fn a_build_is_not_deployed_with_another_cpu_limit() {
        let of = |limits: &str, extra: &str| {
            let json = format!("{{\"mode\":\"default\",\"wrangler\":{{\"name\":\"x\",\"main\":\"build/index.js\"{limits}}},\"assets\":{{}}{extra}}}");
            let me = Resolved::from_config_json(&json, false).unwrap();
            Record::of("default", &me, &BTreeMap::new(), None)
        };
        let states = [
            of("", ""),
            of(",\"limits\":{\"cpu_ms\":50}", ""),
            of("", ",\"cpu_ms_default\":true"),
        ];
        let dir = std::env::temp_dir().join(format!("hermet-record-cpu-{}", std::process::id()));
        fs::create_dir_all(dir.join(".hermet")).unwrap();
        for (i, built) in states.iter().enumerate() {
            built.write(&dir, BUILT).unwrap();
            for (j, now) in states.iter().enumerate() {
                let checked = now.check_for_deploy(&dir);
                assert_eq!(checked.is_ok(), i == j, "{i} {j}: {checked:?}");
                if let Err(why) = checked {
                    assert!(why.contains("configuration of mode default"), "{why}");
                }
            }
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    const BUILT: Facts = Facts {
        sessions: false,
        development: false,
    };

    /// A development build matches its record and is still not deployed. Its version is not 2, so a hermet from before
    /// development builds, which takes version 2 alone, refuses it too; the record of hermet build stays version 2.
    #[test]
    fn a_development_build_is_for_hermet_dev_alone() {
        let now = record("dev", "c", &[("index.js", "1")], None);
        let dir =
            std::env::temp_dir().join(format!("hermet-record-development-{}", std::process::id()));
        let development = Facts {
            sessions: true,
            development: true,
        };
        now.write(&dir, development).unwrap();
        let text = fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(text.contains("\"version\":3,"), "{text}");
        assert_eq!(now.check_for_dev(&dir), Ok(development));
        let why = now.check_for_deploy(&dir).unwrap_err();
        assert!(why.contains("a development build of hermet dev"), "{why}");
        now.write(&dir, BUILT).unwrap();
        let text = fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(
            text.contains("\"version\":2,") && !text.contains("development"),
            "{text}"
        );
        assert_eq!(
            (now.check_for_dev(&dir), now.check_for_deploy(&dir)),
            (Ok(BUILT), Ok(false))
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_record_reads_back_as_written() {
        for r in [
            record(
                "dev",
                "c",
                &[("index.js", "1"), ("a\"b.wasm", "2")],
                Some(&[("/x.html", "h:3"), ("_headers", "4")]),
            ),
            record("default", "c", &[("index.js", "1")], None),
        ] {
            for (sessions, development) in
                [(true, false), (false, false), (true, true), (false, true)]
            {
                let facts = Facts {
                    sessions,
                    development,
                };
                assert_eq!(
                    Record::from_json(&r.to_json(facts)).unwrap(),
                    (r.clone(), facts)
                );
            }
            let legacy = r.to_json(BUILT).replace(",\"sessions\":false", "");
            assert_eq!(
                Record::from_json(&legacy).unwrap(),
                (
                    r.clone(),
                    Facts {
                        sessions: true,
                        development: false
                    }
                )
            );
            assert!(Record::from_json(&r.to_json(BUILT).replace("false", "0")).is_err());
        }
        for bad in [
            "",
            "[]",
            "{\"version\":4,\"mode\":\"a\",\"config\":\"c\",\"worker\":{},\"public\":null}",
            "{\"version\":2,\"mode\":\"a\",\"config\":\"c\",\"worker\":{}}",
            "{\"version\":2,\"mode\":\"a\",\"config\":\"c\",\"worker\":{\"x\":1},\"public\":null}",
        ] {
            assert!(Record::from_json(bad).is_err(), "{bad}");
        }
    }

    /// A record of version 1 was written by a build that did not check the manifest (#398): it is not taken, and the
    /// reason says so, even when everything else in it matches
    #[test]
    fn a_record_from_before_the_check_of_the_manifest_is_refused() {
        let now = record("dev", "c", &[("index.js", "1")], None);
        let old = now.to_json(BUILT).replace("\"version\":2", "\"version\":1");
        assert!(old.contains("\"version\":1"));
        let why = Record::from_json(&old).unwrap_err();
        assert!(
            why.contains("earlier hermet") && why.contains("manifest"),
            "{why}"
        );
        let dir = std::env::temp_dir().join(format!("hermet-record-v1-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".hermet")).unwrap();
        std::fs::write(dir.join(FILE), &old).unwrap();
        let why = now.check(&dir).unwrap_err();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(
            why.contains("cannot use the build record")
                && why.contains("did not check the manifest"),
            "{why}"
        );
    }

    #[test]
    fn every_kind_of_difference_is_found() {
        let built = record(
            "dev",
            "c",
            &[("index.js", "1"), ("index.wasm", "2")],
            Some(&[("/a.html", "h:1"), ("_headers", "9")]),
        );
        assert_eq!(built.difference(&built.clone()), None);
        let cases: [(Record, &str); 9] = [
            (
                record(
                    "default",
                    "c",
                    &[("index.js", "1"), ("index.wasm", "2")],
                    Some(&[("/a.html", "h:1"), ("_headers", "9")]),
                ),
                "built for mode dev",
            ),
            (
                record(
                    "dev",
                    "d",
                    &[("index.js", "1"), ("index.wasm", "2")],
                    Some(&[("/a.html", "h:1"), ("_headers", "9")]),
                ),
                "configuration of mode dev",
            ),
            (
                record(
                    "dev",
                    "c",
                    &[("index.js", "1"), ("index.wasm", "3")],
                    Some(&[("/a.html", "h:1"), ("_headers", "9")]),
                ),
                "the Worker file index.wasm is not the one",
            ),
            (
                record(
                    "dev",
                    "c",
                    &[("index.js", "1"), ("index.wasm", "2"), ("x.js", "1")],
                    Some(&[("/a.html", "h:1"), ("_headers", "9")]),
                ),
                "the Worker file x.js was not there",
            ),
            (
                record(
                    "dev",
                    "c",
                    &[("index.js", "1")],
                    Some(&[("/a.html", "h:1"), ("_headers", "9")]),
                ),
                "the Worker file index.wasm was built and is no longer there",
            ),
            (
                record(
                    "dev",
                    "c",
                    &[("index.js", "1"), ("index.wasm", "2")],
                    Some(&[("/a.html", "h:2"), ("_headers", "9")]),
                ),
                "the public file /a.html is not the one",
            ),
            (
                record(
                    "dev",
                    "c",
                    &[("index.js", "1"), ("index.wasm", "2")],
                    Some(&[("/a.html", "h:1"), ("_headers", "8")]),
                ),
                "the public file _headers is not the one",
            ),
            (
                record(
                    "dev",
                    "c",
                    &[("index.js", "1"), ("index.wasm", "2")],
                    Some(&[("/a.html", "h:1")]),
                ),
                "the public file _headers was built and is no longer there",
            ),
            (
                record("dev", "c", &[("index.js", "1"), ("index.wasm", "2")], None),
                "has none now",
            ),
        ];
        for (now, expected) in cases {
            let d = built.difference(&now).unwrap_or_default();
            assert!(d.contains(expected), "{expected}: {d}");
        }
    }
}
