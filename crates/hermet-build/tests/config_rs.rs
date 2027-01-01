//! The site configuration in Rust (cloudflare.rs) through the path the CLI and the build take: evaluated, written in
//! Wrangler's shape, and read back as one resolved environment. The prototype's site (tests/fixtures/config_rs_site.rs)
//! and the samples' configurations are evaluated as the Rust they are.

#[path = "fixtures/config_rs_site.rs"]
mod site;
// The samples' configurations (declared here, not inside `mod samples`: a path attribute inside an inline module is resolved
// from a folder named after the module, which does not exist)
#[path = "../../../examples/contact/cloudflare.rs"]
mod sample_contact;
#[path = "../../../examples/counter/cloudflare.rs"]
mod sample_counter;
#[path = "../../../examples/guide/cloudflare.rs"]
mod sample_guide;
#[path = "../../../examples/images/cloudflare.rs"]
mod sample_images;
#[path = "../../../examples/knowledge-base/cloudflare.rs"]
mod sample_knowledge_base;
#[path = "../../../examples/law/cloudflare.rs"]
mod sample_law;
#[path = "../../../examples/login/cloudflare.rs"]
mod sample_login;
#[path = "../../../examples/min-form/cloudflare.rs"]
mod sample_min_form;
#[path = "../../../examples/prerender-worker/cloudflare.rs"]
mod sample_prerender_worker;
#[path = "../../../examples/queue/cloudflare.rs"]
mod sample_queue;
#[path = "../../../examples/rooms/cloudflare.rs"]
mod sample_rooms;
#[path = "../../../examples/shop/cloudflare.rs"]
mod sample_shop;
#[path = "../../../examples/status/cloudflare.rs"]
mod sample_status;
#[path = "../../../examples/summaries/cloudflare.rs"]
mod sample_summaries;
// A test site, not a sample: one mode per state of the WebSocket routes
#[path = "../../../examples/websocket-checks/cloudflare.rs"]
mod websocket_checks;

use hermet_build::target::{AssetsUpload, Resolved};
use hermet_config::{bindings, check_same_bindings, evaluate, shared_worker_names, Ctx, Site};

/// The path the CLI and the build take: evaluate the mode, write it in Wrangler's shape, and read that as one resolved environment.
/// Everything compared below comes out of this, so a value the writer dropped (a KV ID, say) fails the comparison.
fn through_the_config(site: &Site, ctx: &Ctx, public_files: bool) -> Resolved {
    let resolved = evaluate(ctx, site).unwrap_or_else(|e| panic!("mode {}: {e}", ctx.mode()));
    Resolved::from_config_json(&resolved.to_json(), public_files).unwrap()
}

/// The state a mode writes for the site's WebSocket routes (`Worker::websockets`), from `cloudflare.rs` to the upload:
/// Hermet's two classes and their bindings, the state itself, the `cfg` the build script sets, and no constant of
/// the two bindings in the site's code. Four of the modes of examples/websocket-checks are one state each; the fifth
/// has the record of revocations without the routes (`Worker::revocation_record`).
#[test]
fn the_state_of_the_websocket_routes_reaches_the_upload_and_the_build() {
    use hermet_build::target::{ObjectClass, ObjectClassState, WebSockets};
    let site = websocket_checks::site();
    let through = |mode: &str| through_the_config(&site, &Ctx::with_env(mode, []), false);
    let class = |name: &str, state| ObjectClass {
        name: name.to_string(),
        state,
    };
    let live = || ObjectClassState::Live {
        storage: "sqlite".to_string(),
    };
    const SET: &str = "cargo:rustc-cfg=hermet_websocket_classes";
    const DECLARED: [&str; 2] = [
        "cargo:rustc-check-cfg=cfg(hermet_websocket_classes)",
        "cargo:rustc-check-cfg=cfg(hermet_revocation_record)",
    ];
    let cfg =
        |me: &Resolved| hermet_build::hermet_classes_cfg(me.websockets, me.revocation_record());

    // On, and stopped with the data kept: the Worker exports the two classes, and Hermet has a binding to each in
    // both (a stopped mode still closes the connections of a session that ends). Which of the two states it is, the
    // variable beside them says
    for (mode, state) in [
        ("default", WebSockets::Enabled),
        ("stopped", WebSockets::DisabledKeepData),
    ] {
        let me = through(mode);
        assert_eq!(me.websockets, Some(state), "{mode}");
        assert_eq!(
            me.durable_object_classes(),
            [
                class("HermetWebSocketRegistry", live()),
                class("HermetWebSocketRoom", live())
            ],
            "{mode}"
        );
        let metadata = me.upload_metadata("index.js", None);
        assert!(
            metadata.contains(concat!(
                r#""exports":{"HermetWebSocketRegistry":{"storage":"sqlite","type":"durable-object"},"HermetWebSocketRoom":{"storage":"sqlite","type":"durable-object"},"#,
                r#""SharedRenderer":{"cache":{"enabled":true},"type":"worker"},"default":{"cache":{"enabled":false},"type":"worker"}}"#
            )),
            "{mode}: {metadata}"
        );
        let bound = metadata.contains(concat!(
            r#"{"name":"HERMET_WEBSOCKET_ROOM","type":"durable_object_namespace","class_name":"HermetWebSocketRoom"},"#,
            r#"{"name":"HERMET_WEBSOCKET_REGISTRY","type":"durable_object_namespace","class_name":"HermetWebSocketRegistry"}"#
        ));
        assert!(bound, "{mode}: {metadata}");
        assert!(
            metadata.contains(&format!(
                r#"{{"name":"HERMET_WEBSOCKET_STATE","type":"plain_text","text":"{}"}}"#,
                state.as_str()
            )),
            "{mode}: {metadata}"
        );
        // The two bindings are Hermet's to call: the site's code gets no constant for them
        assert!(
            !hermet_build::bindings_code(&me).contains("WEBSOCKET"),
            "{mode}: {}",
            hermet_build::bindings_code(&me)
        );
        assert_eq!(cfg(&me), [DECLARED[0], DECLARED[1], SET], "{mode}");
        // The routes have the record: no setting of the record's own shows, and the function of one argument
        // (the build script of 0.11.0) gives the same lines
        assert_eq!(
            (me.hermet_classes(), me.revocation_record()),
            ([Some(true), Some(true)], None),
            "{mode}"
        );
        assert_eq!(
            hermet_build::websocket_classes_cfg(me.websockets),
            cfg(&me),
            "{mode}"
        );
    }
    // The data is deleted: the two classes as deleted entries, no binding, and the site's code without the classes
    let me = through("deleted");
    assert_eq!(me.websockets, Some(WebSockets::DeleteData));
    assert_eq!(
        me.durable_object_classes(),
        [
            class("HermetWebSocketRegistry", ObjectClassState::Deleted),
            class("HermetWebSocketRoom", ObjectClassState::Deleted)
        ]
    );
    let metadata = me.upload_metadata("index.js", None);
    assert!(metadata.contains(r#""exports":{"HermetWebSocketRegistry":{"state":"deleted","type":"durable-object"},"HermetWebSocketRoom":{"state":"deleted","type":"durable-object"},"SharedRenderer":"#), "{metadata}");
    assert!(
        !metadata.contains("durable_object_namespace") && me.durable_object_bindings().is_empty(),
        "{metadata}"
    );
    assert_eq!(cfg(&me), DECLARED);
    assert_eq!(
        (me.hermet_classes(), me.revocation_record()),
        ([Some(false), Some(false)], None)
    );
    assert_eq!(hermet_build::websocket_classes_cfg(me.websockets), DECLARED);
    // Nothing said: the Worker of a site without WebSocket routes
    let me = through("unsaid");
    assert_eq!(me.websockets, None);
    assert!(
        me.durable_object_classes().is_empty()
            && me.durable_object_bindings().is_empty()
            && !me.upload_metadata("index.js", None).contains("durable")
    );
    assert_eq!(cfg(&me), DECLARED);
    assert_eq!(
        (me.hermet_classes(), me.revocation_record()),
        ([None, None], None)
    );
    assert_eq!(hermet_build::websocket_classes_cfg(None), DECLARED);

    // The record of revocations without the routes: the record's class alone with its binding, no variable of the
    // routes' state, and the `cfg` that has the site's code write the one class
    let me = through("record");
    // The setting is read from the record's class among the mode's settings: the resolved environment has no field
    // of its own for it
    assert_eq!(
        (me.websockets, me.hermet_classes(), me.revocation_record()),
        (
            None,
            [None, Some(true)],
            Some(hermet_build::target::RevocationRecord::Enabled)
        )
    );
    assert_eq!(
        me.durable_object_classes(),
        [class("HermetWebSocketRegistry", live())]
    );
    assert_eq!(
        me.durable_object_bindings(),
        [(
            "HERMET_WEBSOCKET_REGISTRY".to_string(),
            "HermetWebSocketRegistry".to_string()
        )]
    );
    let metadata = me.upload_metadata("index.js", None);
    assert!(metadata.contains(r#""exports":{"HermetWebSocketRegistry":{"storage":"sqlite","type":"durable-object"},"SharedRenderer":"#), "{metadata}");
    assert!(metadata.contains(r#"{"name":"HERMET_WEBSOCKET_REGISTRY","type":"durable_object_namespace","class_name":"HermetWebSocketRegistry"}"#), "{metadata}");
    assert!(
        !metadata.contains("HermetWebSocketRoom") && !metadata.contains("HERMET_WEBSOCKET_STATE"),
        "{metadata}"
    );
    assert!(
        !hermet_build::bindings_code(&me).contains("WEBSOCKET"),
        "{}",
        hermet_build::bindings_code(&me)
    );
    assert_eq!(
        cfg(&me),
        [
            DECLARED[0],
            DECLARED[1],
            "cargo:rustc-cfg=hermet_revocation_record"
        ]
    );

    // The five modes are one site: the two classes are not among what every mode must declare alike
    let all: Vec<_> = site
        .mode_names()
        .unwrap()
        .iter()
        .map(|mode| evaluate(&Ctx::with_env(mode, []), &site).unwrap())
        .collect();
    assert_eq!(all.len(), 5);
    assert_eq!(check_same_bindings(&all), Ok(()));
    assert!(shared_worker_names(&all).is_empty());

    // A state Hermet does not know stops the reading of the resolved configuration
    let json = evaluate(&Ctx::with_env("default", []), &site)
        .unwrap()
        .to_json();
    let unknown = json.replace(r#""websockets":"enabled""#, r#""websockets":"paused""#);
    assert_ne!(unknown, json);
    assert_eq!(
        Resolved::from_config_json(&unknown, false).unwrap_err(),
        "the resolved configuration's websockets is not a state Hermet knows"
    );
    assert_eq!(
        Resolved::from_config_json(
            &json.replace(r#""websockets":"enabled""#, r#""websockets":true"#),
            false
        )
        .unwrap_err(),
        "the resolved configuration's websockets is not a string"
    );
}

#[test]
fn every_mode_has_the_same_bindings() {
    let env = [
        ("PARITY_DEV_NAME", "alice"),
        ("PARITY_DEV_D1_ID", "d"),
        ("PARITY_DEV_KV_ID", "k"),
    ];
    let site = site::site();
    assert_eq!(site.mode_names().unwrap(), ["default", "wr", "hm", "dev"]);
    let all: Vec<_> = site
        .mode_names()
        .unwrap()
        .iter()
        .map(|m| evaluate(&Ctx::with_env(m, env), &site).unwrap())
        .collect();
    assert_eq!(check_same_bindings(&all), Ok(()));
    assert_eq!(all.last().unwrap().worker_name(), "hermet-parity-dev-alice");
    // Four modes, four Worker names
    assert!(shared_worker_names(&all).is_empty());
}

#[test]
fn the_entry_refuses_what_is_not_a_resolved_configuration() {
    for (text, why) in [
        ("", "cannot read the resolved configuration as JSON"),
        ("{}", "the resolved configuration has no mode"),
        (r#"{"mode":"default"}"#, "the resolved configuration has no wrangler settings"),
        (r#"{"mode":"default","wrangler":{}}"#, "the resolved configuration has no Worker name"),
        (r#"{"mode":"default","wrangler":{"name":"w","assets":{"directory":"dist"}}}"#, "the resolved configuration must not set assets itself (Hermet adds the public directory)"),
        // The directory is refused in the settings of the public files too
        (r#"{"mode":"default","wrangler":{"name":"w"},"assets":{"directory":"dist"}}"#, "the resolved configuration must not set the assets directory (Hermet serves the public files from its own directory)"),
        // A null would be dropped silently by the structure behind this entry, changing the value
        (r#"{"mode":"default","wrangler":{"name":"w","vars":{"A":{"k":null}}}}"#, "the resolved configuration contains null, which cannot be represented"),
        (r#"{"mode":"default","wrangler":{"name":"w","vars":{"A":[1,null,2]}}}"#, "the resolved configuration contains null, which cannot be represented"),
        // A key twice: the second value would replace the first
        (r#"{"mode":"default","wrangler":{"name":"w","vars":{"A":{"k":1,"k":2}}}}"#, "the resolved configuration has the key \"k\" twice in one object"),
        (r#"{"mode":"default","wrangler":{"name":"w","name":"x"}}"#, "the resolved configuration has the key \"name\" twice in one object"),
    ] {
        // Whether or not the site has public files
        for public_files in [false, true] {
            assert_eq!(Resolved::from_config_json(text, public_files).unwrap_err(), why, "{text}");
        }
    }
}

/// A var's integers arrive in the upload metadata exactly as written, above 2^53 too (a float would round them).
#[test]
fn integers_in_vars_are_not_rounded() {
    use hermet_config::{Config, ConfigError, Json, Worker};
    fn big(_: &Ctx) -> Result<Config, ConfigError> {
        let limits = Json::obj([
            ("big", Json::Int(9007199254740993)),
            ("min", Json::Int(i64::MIN)),
            ("max", Json::Int(i64::MAX)),
            ("list", Json::arr([-9007199254740993_i64, 3])),
        ]);
        Ok(Config::new().worker(
            Worker::new("w")
                .compatibility_date("2026-11-13")
                .env("LIMITS", bindings::json(limits)),
        ))
    }
    let metadata = through_the_config(&Site::new(big), &Ctx::with_env("default", []), false)
        .upload_metadata("index.js", None);
    assert!(
        metadata.contains(r#"{"name":"LIMITS","type":"json","json":{"big":9007199254740993,"list":[-9007199254740993,3],"max":9223372036854775807,"min":-9223372036854775808}}"#),
        "{metadata}"
    );
}

/// Public files: the directory is Hermet's and is set only when the site has public files; the site's settings go beside it.
#[test]
fn the_public_directory_is_added_only_when_the_site_has_public_files() {
    use hermet_config::{Assets, Config, ConfigError, Worker};
    fn with_settings(_: &Ctx) -> Result<Config, ConfigError> {
        Ok(Config::new().worker(
            Worker::new("w")
                .compatibility_date("2026-11-13")
                .assets(Assets::new().not_found_handling("404-page"))
                .env("ASSETS", bindings::assets()),
        ))
    }
    let site = Site::new(with_settings);
    let ctx = Ctx::with_env("default", []);
    let without = through_the_config(&site, &ctx, false);
    assert!(!without.has_assets());
    assert!(!without.wrangler_json().contains("assets"));
    let with = through_the_config(&site, &ctx, true);
    assert!(with.has_assets());
    assert!(with.wrangler_json().contains(r#""assets":{"binding":"ASSETS","directory":".hermet/public","not_found_handling":"404-page"}"#), "{}", with.wrangler_json());
    // The binding reaches the upload metadata only together with an upload
    let uploaded = AssetsUpload {
        jwt: "token".into(),
        headers: None,
        redirects: None,
    };
    assert!(with
        .upload_metadata("index.js", Some(&uploaded))
        .contains(r#"{"name":"ASSETS","type":"assets"}"#));
}

/// An R2 jurisdiction reaches the upload metadata when set, and is left out otherwise.
#[test]
fn an_r2_jurisdiction_reaches_the_upload_metadata() {
    use hermet_config::{Config, ConfigError, Worker, R2};
    const BUCKET: R2 = R2::binding("BUCKET");
    fn eu(_: &Ctx) -> Result<Config, ConfigError> {
        Ok(Config::new().worker(
            Worker::new("w")
                .compatibility_date("2026-11-13")
                .env(BUCKET, bindings::r2().name("data").jurisdiction("eu")),
        ))
    }
    fn plain(_: &Ctx) -> Result<Config, ConfigError> {
        Ok(Config::new().worker(
            Worker::new("w")
                .compatibility_date("2026-11-13")
                .env(BUCKET, bindings::r2().name("data")),
        ))
    }
    let ctx = Ctx::with_env("default", []);
    let metadata =
        through_the_config(&Site::new(eu), &ctx, false).upload_metadata("index.js", None);
    assert!(
        metadata.contains(
            r#"{"name":"BUCKET","type":"r2_bucket","bucket_name":"data","jurisdiction":"eu"}"#
        ),
        "{metadata}"
    );
    let metadata =
        through_the_config(&Site::new(plain), &ctx, false).upload_metadata("index.js", None);
    assert!(
        metadata.contains(r#"{"name":"BUCKET","type":"r2_bucket","bucket_name":"data"}"#),
        "{metadata}"
    );
    assert!(!metadata.contains("jurisdiction"), "{metadata}");
}

/// The samples: every mode of each one's cloudflare.rs evaluates, has public files' room in the upload, declares the same
/// bindings as the other modes, and has its own Worker name.
mod samples {
    use super::through_the_config;
    use super::{
        sample_contact as contact, sample_counter as counter, sample_guide as guide,
        sample_images as images, sample_knowledge_base as knowledge_base, sample_law as law,
        sample_login as login, sample_min_form as min_form,
        sample_prerender_worker as prerender_worker, sample_queue as queue, sample_rooms as rooms,
        sample_shop as shop, sample_status as status, sample_summaries as summaries,
    };
    use hermet_config::{check_same_bindings, evaluate, shared_worker_names, Ctx, Site};

    fn modes<const N: usize>(sample: &str, site: Site, env: [(&str, &str); N]) {
        let mut all = Vec::new();
        for mode in site.mode_names().unwrap() {
            let ctx = Ctx::with_env(&mode, env);
            // Every sample has public files (Client Island JS, static/, or generated pages)
            assert!(
                through_the_config(&site, &ctx, true).has_assets(),
                "{sample} {mode}"
            );
            all.push(evaluate(&ctx, &site).unwrap_or_else(|e| panic!("{sample} {mode}: {e}")));
        }
        assert_eq!(check_same_bindings(&all), Ok(()), "{sample}");
        assert!(shared_worker_names(&all).is_empty(), "{sample}");
    }

    #[test]
    fn shop() {
        modes(
            "shop",
            shop::site(),
            [
                ("SHOP_DEV_NAME", "alice"),
                ("SHOP_DEV_DB_ID", "dev-db-id"),
                ("SHOP_DEV_SESSIONS_ID", "dev-sessions-id"),
            ],
        );
    }

    #[test]
    fn law() {
        modes("law", law::site(), []);
    }

    #[test]
    fn guide() {
        modes("guide", guide::site(), []);
    }

    #[test]
    fn prerender_worker() {
        modes("prerender-worker", prerender_worker::site(), []);
    }

    #[test]
    fn status() {
        modes("status", status::site(), []);
    }

    #[test]
    fn min_form() {
        // The review step is a Client Island, so the site has public files (its JS)
        modes("min-form", min_form::site(), []);
    }

    #[test]
    fn knowledge_base() {
        // The search and the login's return page are Client Islands, so the site has public files (their JS)
        modes("knowledge-base", knowledge_base::site(), []);
    }

    #[test]
    fn contact() {
        // The public files are those of public/ (the icon, robots.txt). Both modes restrict the email binding to the two addresses
        // and have the brake at the form's entrance
        let env = [
            ("CONTACT_FROM", "contact@example.com"),
            ("CONTACT_TO", "owner@example.com"),
            ("CONTACT_LIMITS_ID", "limits-id"),
        ];
        modes("contact", contact::site(), env);
        let json = evaluate(&Ctx::with_env("default", env), &contact::site())
            .unwrap()
            .wrangler_json();
        assert!(json.contains(r#""send_email":[{"name":"MAIL","destination_address":"owner@example.com","allowed_sender_addresses":["contact@example.com"]}]"#), "{json}");
        assert!(json.contains(r#""ratelimits":[{"name":"BRAKE","namespace_id":"1001","simple":{"limit":30,"period":60}}]"#), "{json}");
    }

    #[test]
    fn login() {
        // The email binding may send to any address (a member can have any), from the site's sender only
        let env = [
            ("LOGIN_FROM", "login@example.com"),
            ("LOGIN_DB_ID", "db-id"),
            ("LOGIN_SESSIONS_ID", "sessions-id"),
        ];
        modes("login", login::site(), env);
        let json = evaluate(&Ctx::with_env("default", env), &login::site())
            .unwrap()
            .wrangler_json();
        assert!(
            json.contains(
                r#""send_email":[{"name":"MAIL","allowed_sender_addresses":["login@example.com"]}]"#
            ),
            "{json}"
        );
        // The key of the codes is a secret of the deployed Worker, not in its configuration
        assert!(!json.contains("LOGIN_KEY"), "{json}");
    }

    #[test]
    fn queue() {
        // The binding that sends, and the two queues the site receives from: the jobs' queue with its retries and its
        // dead letter queue, and that dead letter queue itself. Both modes declare the same consumers
        let env = [("QUEUE_LOG_ID", "log-id")];
        modes("queue", queue::site(), env);
        for mode in ["default", "local"] {
            let json = evaluate(&Ctx::with_env(mode, env), &queue::site())
                .unwrap()
                .wrangler_json();
            assert!(json.contains(r#""queues":{"producers":[{"binding":"JOBS","queue":"hermet-queue-jobs"}],"consumers":[{"consumer":"RUN","queue":"hermet-queue-jobs","max_retries":2,"dead_letter_queue":"hermet-queue-dead"},{"consumer":"GIVEN_UP","queue":"hermet-queue-dead"}]}"#), "{mode}: {json}");
        }
    }

    #[test]
    fn summaries() {
        // The Workers AI binding beside the queue that calls it. A failed call waits a minute before it is made again
        let env = [("SUMMARIES_POSTS_ID", "posts-id")];
        modes("summaries", summaries::site(), env);
        for mode in ["default", "local"] {
            let ctx = Ctx::with_env(mode, env);
            let json = evaluate(&ctx, &summaries::site()).unwrap().wrangler_json();
            assert!(json.contains(r#""ai":{"binding":"AI"}"#), "{mode}: {json}");
            assert!(json.contains(r#""retry_delay":60"#), "{mode}: {json}");
            let metadata = through_the_config(&summaries::site(), &ctx, true)
                .upload_metadata("index.js", None);
            assert!(
                metadata.contains(r#"{"name":"AI","type":"ai"}"#),
                "{mode}: {metadata}"
            );
        }
    }

    #[test]
    fn images() {
        // The Images binding, the bucket of the originals, and the public files as a binding
        modes("images", images::site(), []);
        let ctx = Ctx::with_env("default", []);
        let json = evaluate(&ctx, &images::site()).unwrap().wrangler_json();
        assert!(json.contains(r#""images":{"binding":"IMAGES"}"#), "{json}");
        let metadata =
            through_the_config(&images::site(), &ctx, true).upload_metadata("index.js", None);
        assert!(
            metadata.contains(r#"{"name":"IMAGES","type":"images"}"#),
            "{metadata}"
        );
    }

    #[test]
    fn rooms() {
        // The routes are on: Hermet's two classes and the bindings Hermet calls them through go into the upload
        modes("rooms", rooms::site(), []);
        let ctx = Ctx::with_env("default", []);
        let metadata =
            through_the_config(&rooms::site(), &ctx, true).upload_metadata("index.js", None);
        assert!(metadata.contains(r#"{"name":"HERMET_WEBSOCKET_ROOM","type":"durable_object_namespace","class_name":"HermetWebSocketRoom"},{"name":"HERMET_WEBSOCKET_REGISTRY","type":"durable_object_namespace","class_name":"HermetWebSocketRegistry"}"#), "{metadata}");
        assert!(metadata.contains(r#""exports":{"HermetWebSocketRegistry":{"storage":"sqlite","type":"durable-object"},"HermetWebSocketRoom":{"storage":"sqlite","type":"durable-object"},"SharedRenderer":"#), "{metadata}");
    }

    #[test]
    fn counter() {
        // The class with its storage, beside the Gate and the Shared Renderer, and the binding that names it; both go into
        // the upload as written
        modes("counter", counter::site(), []);
        let ctx = Ctx::with_env("default", []);
        let json = evaluate(&ctx, &counter::site()).unwrap().wrangler_json();
        assert!(
            json.contains(r#""Counter":{"type":"durable-object","storage":"sqlite"}"#)
                && json.contains(
                    r#""durable_objects":{"bindings":[{"name":"COUNTER","class_name":"Counter"}]}"#
                ),
            "{json}"
        );
        let metadata =
            through_the_config(&counter::site(), &ctx, true).upload_metadata("index.js", None);
        assert!(
            metadata.contains(
                r#"{"name":"COUNTER","type":"durable_object_namespace","class_name":"Counter"}"#
            ),
            "{metadata}"
        );
        assert!(metadata.contains(r#""exports":{"Counter":{"storage":"sqlite","type":"durable-object"},"SharedRenderer":{"cache":{"enabled":true},"type":"worker"},"default":{"cache":{"enabled":false},"type":"worker"}}"#), "{metadata}");
    }
}
