//! The context types (`hermet::context`) as a site writes them. This file is a
//! promise to the sites that write them: a later change to Hermet (the languages of a site among them) keeps it
//! compiling as it is. A change that needs to edit this file changes what sites have written.
//!
//! What does not compile is in the documentation of `hermet::context` (`compile_fail`).

use hermet::{
    bundled, context, logged_in, only_for, per_member, per_member_bundled, shared, Answer, Api,
    ApiBody, App, BodyLimit, Cache, Callers, ClosedConnection, Connection, Consumer, Deps, File,
    FileKind, Form, FormData, Generated, Json, Limit, LocalUrl, Member, Page, PageBody, PageMain,
    PageMarkup, ProgramApi, Redirect, Reject, Result, Retry, Room, RouteParams, Session, Shared,
    Template, Text, Verify, WebSocketRoute, Webhook, WebhookBody,
};

static GENERATED: Generated = Generated {
    head: "",
    csp: "default-src 'none'",
    form_redirects: &[],
    fixed_files: &[],
    public_origin: None,
    base_path: "",
    page_scripts: &[],
    files: &[],
    html_key: "",
    websocket_classes: None,
    page_styles: &[],
    lazy_head: None,
};

const REGULAR: Member = Member::new("regular");

pub struct PageView {
    text: String,
}
hermet::template!(PageView, "testdata/context/Page.html", islands {
    "context": island_with_context,
    "context-query": island_with_context_and_query with query("sort", "page"),
});

pub struct Fragment {
    text: String,
}
hermet::template!(Fragment, "testdata/context/Fragment.html");

// The four contexts of a page's load

async fn page(ctx: context::Page) -> Result<Option<PageView>> {
    let _: &Shared = ctx.shared();
    Ok(Some(PageView {
        text: format!("page {}", ctx.params().require("id")?),
    }))
}

async fn bundled_page(ctx: context::BundledPage) -> Result<PageView> {
    Ok(PageView {
        text: format!("bundled {}", ctx.params().get("slug").unwrap_or("index")),
    })
}

async fn member_page(ctx: context::MemberPage) -> Result<PageView> {
    let _: &Shared = ctx.shared();
    let _: &RouteParams = ctx.params();
    Ok(PageView {
        text: format!("member {}", ctx.member().name()),
    })
}

async fn bundled_member(ctx: context::BundledMemberPage) -> Result<Option<PageView>> {
    let _: &RouteParams = ctx.params();
    Ok(Some(PageView {
        text: format!("bundled member {}", ctx.member().name()),
    }))
}

// The four contexts again, for pages put in the site's layout with `.layout(f)`: their view is a fragment

pub struct Frame {
    main: PageMarkup,
}
hermet::template!(Frame, "testdata/context/Frame.html");

fn frame<V: Template>(main: PageMain<V>) -> Frame {
    Frame {
        main: main.into_markup(),
    }
}

async fn page_in_layout(ctx: context::Page) -> Result<Option<Fragment>> {
    let _: &Shared = ctx.shared();
    Ok(Some(Fragment {
        text: format!("page {}", ctx.params().require("id")?),
    }))
}

async fn bundled_in_layout(ctx: context::BundledPage) -> Result<Fragment> {
    Ok(Fragment {
        text: format!("bundled {}", ctx.params().get("slug").unwrap_or("index")),
    })
}

async fn member_page_in_layout(ctx: context::MemberPage) -> Result<Fragment> {
    let _: &Shared = ctx.shared();
    Ok(Fragment {
        text: format!("member {}", ctx.member().name()),
    })
}

async fn bundled_member_in_layout(ctx: context::BundledMemberPage) -> Result<Option<Fragment>> {
    Ok(Some(Fragment {
        text: format!("bundled member {}", ctx.member().name()),
    }))
}

// A page that needs nothing of what a context has: a `load` without arguments

async fn without_arguments() -> Result<PageView> {
    Ok(PageView {
        text: "nothing".to_string(),
    })
}

async fn without_arguments_or_404() -> Result<Option<Fragment>> {
    Ok(None)
}

// The four contexts in a `PageBody`: its `load` returns an `Option`

async fn bundled_body(ctx: context::BundledPage) -> Result<Option<Fragment>> {
    Ok(ctx.params().get("slug").map(|slug| Fragment {
        text: slug.to_string(),
    }))
}

async fn member_body(ctx: context::MemberPage) -> Result<Option<Fragment>> {
    let _: (&Shared, &RouteParams) = (ctx.shared(), ctx.params());
    Ok(Some(Fragment {
        text: ctx.member().name().to_string(),
    }))
}

// Server Islands, in one template

async fn island_with_context(ctx: context::ServerIsland) -> Result<Fragment> {
    let _: &Shared = ctx.shared();
    let _ = (
        ctx.bindings(),
        ctx.cookie("cart"),
        ctx.login_url(),
        ctx.params(),
    );
    let who = match ctx.session() {
        Some(session) => session.member.name().to_string(),
        None => "guest".to_string(),
    };
    Ok(Fragment { text: who })
}

async fn island_with_context_and_query(
    ctx: context::ServerIslandWithQuery,
) -> Result<Option<Fragment>> {
    let _: &Shared = ctx.shared();
    let _ = (
        ctx.session(),
        ctx.params(),
        ctx.bindings(),
        ctx.cookie("cart"),
        ctx.login_url(),
    );
    Ok(ctx.query().get("page").map(|page| Fragment {
        text: page.to_string(),
    }))
}

// An API takes its context, and what was sent beside it

async fn api_get(ctx: context::ApiGet) -> std::result::Result<String, Reject> {
    let _: &Shared = ctx.shared();
    let _ = (ctx.bindings(), ctx.cookie("cart"));
    let session = ctx.session().ok_or(Reject::Login)?;
    Ok(format!(
        "{} {}",
        session.user.id,
        ctx.query().get("q").unwrap_or_default()
    ))
}

/// A function of the site's that takes `&Deps` is called with a POST API's context
async fn count(_deps: &Deps, _user: &str) -> std::result::Result<u32, Reject> {
    Ok(1)
}

async fn api_post(ctx: context::ApiPost, body: ApiBody) -> std::result::Result<Json<u32>, Reject> {
    let _: &Shared = ctx.shared();
    let _ = (ctx.bindings(), ctx.sessions(), ctx.cookie("cart"));
    let session = ctx.session().ok_or(Reject::Login)?;
    let more: u32 = body.json()?;
    Ok(Json::new(count(&ctx, &session.user.id).await? + more))
}

async fn form(ctx: context::Form, form: FormData) -> std::result::Result<Redirect, Reject> {
    let _: &Shared = ctx.shared();
    let _ = (
        ctx.bindings(),
        ctx.sessions(),
        ctx.cookie("cart"),
        form.get("name"),
    );
    let session = ctx.session().ok_or(Reject::Login)?;
    // A function of the site's that takes `&Deps` is called with a form's context too
    let _ = count(&ctx, &session.user.id).await?;
    Ok(Redirect::to(LocalUrl::new("/thanks").expect("a path")))
}

async fn my_api_post(
    ctx: context::LoggedInApiPost,
    body: ApiBody,
) -> std::result::Result<Json<u32>, Reject> {
    let _: &Deps = &ctx;
    let _: &Session = ctx.session();
    let _: &Shared = ctx.shared();
    Ok(Json::new(body.json::<u32>()?))
}

async fn my_file(ctx: context::LoggedInApiGet) -> std::result::Result<Option<File>, Reject> {
    let _: (&Shared, &RouteParams, Option<&str>) =
        (ctx.shared(), ctx.params(), ctx.query().get("month"));
    let _ = (ctx.bindings(), ctx.cookie("cart"));
    // Not an `Option`: a guest is answered before the handler
    let session: &Session = ctx.session();
    Ok(Some(File::bytes(
        FileKind::Csv,
        session.user.id.clone().into_bytes(),
    )))
}

async fn feed(ctx: context::SharedApiGet) -> Result<Option<Text>> {
    let _: (&Shared, &RouteParams) = (ctx.shared(), ctx.params());
    Ok(ctx
        .shared()
        .kv_text("CATALOG", "feed")
        .await?
        .map(Text::rss))
}

async fn public_file(ctx: context::SharedApiGet) -> Result<Option<File>> {
    Ok(Some(File::r2(
        FileKind::Mpeg,
        "AUDIO",
        ctx.params().require("name")?,
    )))
}

async fn robots(_ctx: context::BundledApiGet) -> Result<Text> {
    Ok(Text::plain("User-agent: *\n"))
}

const CHAT: WebSocketRoute<String, String, String> = WebSocketRoute::new("context-types-chat");
const LOBBY: WebSocketRoute<String, String, String> = WebSocketRoute::new("context-types-lobby");

async fn room(ctx: context::WebSocket) -> std::result::Result<Room, Reject> {
    let _: &Shared = ctx.shared();
    let _ = (ctx.bindings(), ctx.cookie("cart"));
    let _ = ctx.session().ok_or(Reject::Login)?;
    Ok(Room::named(ctx.params().require("room")?))
}

// What nobody is logged in for: a webhook, a queue's consumer, the scheduled job and the callbacks of a room

async fn webhook(ctx: context::Webhook, body: WebhookBody) -> std::result::Result<(), Reject> {
    let _: &Shared = ctx.shared();
    let _ = (ctx.bindings(), ctx.purge(&[]).await?);
    body.json::<u32>().map(|_| ())
}

async fn program(ctx: context::ProgramApi, body: ApiBody) -> std::result::Result<Answer, Reject> {
    let _: &Shared = ctx.shared();
    let _ = (ctx.bindings(), ctx.purge(&[]).await?);
    ctx.limit("BRAKE", "key").await?;
    let _: hermet::QueueSender<u32> = ctx.queue(hermet::Queue::<u32>::binding("JOBS"))?;
    body.json::<u32>().map(|n| Answer::json(200, &n))
}

const NOTIFY: Consumer<String> = Consumer::of("NOTIFY", "context-types-jobs");
const RESIZE: Consumer<String> = Consumer::of("RESIZE", "context-types-images");
const SHORT: Consumer<u32> = Consumer::of("SHORT", "context-types-short");

/// One handler serves both ways to register a consumer
async fn consumer(ctx: context::Queue, job: String) -> std::result::Result<(), Retry> {
    let _: &Shared = ctx.shared();
    let _ = (ctx.bindings(), ctx.purge(&[]).await?);
    if job.is_empty() {
        Err(Retry::because("an empty job"))
    } else {
        Ok(())
    }
}

async fn incoming_email(
    ctx: context::IncomingEmail,
    message: worker::ForwardableEmailMessage,
) -> std::result::Result<(), Retry> {
    let _: &Shared = ctx.shared();
    let _: worker::Bucket = ctx.bindings().r2("MAIL")?;
    ctx.limit("BRAKE", &message.from()).await?;
    // The errors of workers-rs's own calls become a Retry too
    message.forward("owner@example.com").await?;
    let _ = ctx.purge(&[]).await?;
    ctx.queue(hermet::Queue::<u32>::binding("JOBS"))?
        .send(&1)
        .await?;
    message.set_reject("no");
    Ok(())
}

async fn cron(ctx: context::Cron) -> Result<()> {
    let _ = (
        ctx.bindings(),
        ctx.shared_d1("DB")?,
        ctx.shared_kv("NOTICES")?,
    );
    ctx.purge_later(&[]).await
}

async fn opened(ctx: context::Room<String>, connection: Connection<String>) -> Result<()> {
    Ok(connection
        .reply(&format!("{} {}", ctx.route_id(), ctx.room_name()))
        .await?)
}

async fn message(
    ctx: context::Room<String>,
    _from: Connection<String>,
    text: String,
) -> Result<()> {
    ctx.storage().put("last", &text).await?;
    Ok(ctx.send_to_room(&text).await?)
}

async fn closed(ctx: context::Room<String>, connection: ClosedConnection) -> Result<()> {
    Ok(ctx.send_to_room(&connection.id().to_string()).await?)
}

async fn from_handler(ctx: context::Room<String>, text: String) -> Result<()> {
    Ok(ctx.send_to_room(&text).await?)
}

/// Every form in one manifest, as a site writes it.
fn manifest() -> App {
    App::new(&GENERATED)
        .page(Page::at("/pages/{id}", page).cache(Cache::Ttl(60)))
        .page(Page::at("/bundled/{slug}", bundled_page).until_deploy())
        .page(
            Page::at("/members", member_page)
                .only_for([REGULAR])
                .cache(Cache::Ttl(60)),
        )
        .page(
            Page::at("/bundled-members", bundled_member)
                .only_for([REGULAR])
                .until_deploy(),
        )
        .page(Page::at("/nothing", without_arguments).until_deploy())
        .page(
            Page::at("/laid-out/nothing", without_arguments_or_404)
                .layout(frame)
                .cache(Cache::Ttl(60)),
        )
        .page(
            Page::at(
                "/body/pages/{id}",
                PageBody::new(page_in_layout).layout(frame),
            )
            .cache(Cache::Ttl(60)),
        )
        .page(
            Page::at(
                "/body/bundled/{slug}",
                PageBody::bundled(bundled_body).layout(frame),
            )
            .until_deploy(),
        )
        .page(
            Page::at(
                "/body/members",
                PageBody::per_member(member_body).layout(frame),
            )
            .only_for([REGULAR])
            .cache(Cache::None),
        )
        .page(
            Page::at(
                "/body/bundled-members",
                PageBody::per_member_bundled(bundled_member_in_layout).layout(frame),
            )
            .only_for([REGULAR])
            .until_deploy(),
        )
        // The load of a `PageBody` has one form for each constructor, so a closure's argument needs no type
        .page(
            Page::at(
                "/body/closure/{slug}",
                PageBody::bundled(|ctx| async move {
                    Ok(ctx.params().get("slug").map(|slug| Fragment {
                        text: slug.to_string(),
                    }))
                })
                .layout(frame),
            )
            .until_deploy(),
        )
        .page(
            Page::at(
                "/body/closure-shared",
                PageBody::new(|ctx| async move {
                    let _ = ctx.shared();
                    Ok(Some(Fragment {
                        text: "shared".to_string(),
                    }))
                })
                .layout(frame),
            )
            .cache(Cache::None),
        )
        .page(
            Page::at(
                "/body/closure-members",
                PageBody::per_member(|ctx| async move {
                    let _ = ctx.shared();
                    Ok(Some(Fragment {
                        text: ctx.member().name().to_string(),
                    }))
                })
                .layout(frame),
            )
            .only_for([REGULAR])
            .cache(Cache::None),
        )
        .page(
            Page::at(
                "/body/closure-bundled-members",
                PageBody::per_member_bundled(|ctx| async move {
                    Ok(Some(Fragment {
                        text: ctx.member().name().to_string(),
                    }))
                })
                .layout(frame),
            )
            .only_for([REGULAR])
            .until_deploy(),
        )
        // In the site's layout: `.layout(f)` before the cache, and for a page per member type before or after `.only_for(…)`
        .page(
            Page::at("/laid-out/pages/{id}", page_in_layout)
                .layout(frame)
                .cache(Cache::Ttl(60)),
        )
        .page(
            Page::at("/laid-out/bundled/{slug}", bundled_in_layout)
                .layout(frame)
                .until_deploy(),
        )
        .page(
            Page::at("/laid-out/members", member_page_in_layout)
                .layout(frame)
                .only_for([REGULAR])
                .cache(Cache::None),
        )
        .page(
            Page::at("/laid-out/bundled-members", bundled_member_in_layout)
                .layout(frame)
                .only_for([REGULAR])
                .until_deploy(),
        )
        .page(
            Page::at("/laid-out/members-after", member_page_in_layout)
                .only_for([REGULAR])
                .layout(frame)
                .cache(Cache::Ttl(60)),
        )
        // The kind of page is on the path (#317): a closure calls what its context has, and names no type
        .page(
            Page::at(shared("/closure/shared/{id}"), |ctx| async move {
                let row = ctx
                    .shared()
                    .kv_text("CATALOG", ctx.params().require("id")?)
                    .await?;
                Ok(row.map(|text| PageView { text }))
            })
            .cache(Cache::Ttl(60)),
        )
        .page(
            Page::at(bundled("/closure/bundled/{slug}"), |ctx| async move {
                Ok(PageView {
                    text: ctx.params().require("slug")?.to_string(),
                })
            })
            .until_deploy(),
        )
        .page(
            Page::at(per_member("/closure/members"), |ctx| async move {
                let _ = (ctx.shared(), ctx.params());
                Ok(PageView {
                    text: ctx.member().name().to_string(),
                })
            })
            .only_for([REGULAR])
            .cache(Cache::Ttl(60)),
        )
        .page(
            Page::at(
                per_member_bundled("/closure/bundled-members"),
                |ctx| async move {
                    Ok(PageView {
                        text: ctx.member().name().to_string(),
                    })
                },
            )
            .only_for([REGULAR])
            .until_deploy(),
        )
        .page(
            Page::at(shared("/closure/laid-out"), |ctx| async move {
                let _ = ctx.shared();
                Ok(Fragment {
                    text: "closure".to_string(),
                })
            })
            .layout(frame)
            .cache(Cache::None),
        )
        .page(
            Page::at(per_member("/closure/laid-out-members"), |ctx| async move {
                Ok(Fragment {
                    text: ctx.member().name().to_string(),
                })
            })
            .only_for([REGULAR])
            .layout(frame)
            .cache(Cache::None),
        )
        // A named function that takes the context of the kind
        .page(Page::at(shared("/kind/pages/{id}"), page).cache(Cache::Ttl(60)))
        .page(
            Page::at(per_member("/kind/members"), member_page)
                .only_for([REGULAR])
                .cache(Cache::Ttl(60)),
        )
        // With the path alone, a closure that names its context's type
        .page(
            Page::at("/closure/typed", |ctx: context::BundledPage| async move {
                Ok(PageView {
                    text: format!("closure {}", ctx.params().get("x").is_none()),
                })
            })
            .until_deploy(),
        )
        .api(Api::get("/api/get", api_get))
        .api(Api::post("/api/post", api_post))
        // An API has one form of handler, so a closure's arguments need no types
        .api(Api::get("/api/closure", |ctx| async move {
            Ok(ctx.query().get("q").map(str::to_string))
        }))
        .form(Form::at("/form", form))
        // On a site without languages, a closure's arguments need no types; one that names its context's type stays
        .form(Form::at("/form-closure", |ctx, form| async move {
            let _ = (ctx.session().is_some(), form.get("name"));
            Err(Reject::BadRequest)
        }))
        .form(Form::at(
            "/form-closure/typed",
            |ctx: context::Form, form| async move {
                let _ = (ctx.session().is_some(), form.get("name"));
                Err(Reject::BadRequest)
            },
        ))
        .api(Api::get(logged_in("/files/{name}"), my_file))
        .api(
            Api::get(only_for([REGULAR], "/files-closure"), |ctx| async move {
                Ok(Some(File::bytes(
                    FileKind::Csv,
                    ctx.session().user.id.clone().into_bytes(),
                )))
            })
            .limit(Limit::brake("BRAKE").per_client()),
        )
        .api(
            Api::get(shared("/feed.xml"), feed)
                .cache(Cache::Ttl(60))
                .tags(|_| vec!["feed".to_string()]),
        )
        .api(
            Api::get(shared("/shared-files/{name}"), public_file)
                .cache(Cache::Ttl(60))
                .not_found_ttl(5),
        )
        .api(Api::get(bundled("/robots.txt"), robots).until_deploy())
        // Who gets the answer is on the path (#317), and what the handler returns says whether it is a text or a file: a
        // closure names neither. It may return the value or an `Option` of it, and leave early with `None`
        .api(
            Api::get(shared("/closure/{id}/data.json"), |ctx| async move {
                let id = ctx.params().require("id")?;
                if id == "none" {
                    return Ok(None);
                }
                Ok(Some(Text::json(
                    &ctx.shared().kv_text("CATALOG", id).await?,
                )?))
            })
            .cache(Cache::Ttl(60)),
        )
        .api(
            Api::get(shared("/closure/file.csv"), |ctx| async move {
                let _ = ctx.params();
                Ok(File::bytes(FileKind::Csv, Vec::new()))
            })
            .cache(Cache::None),
        )
        .api(
            Api::get(bundled("/closure/bundled-text/{topic}"), |ctx| async move {
                Ok(ctx.params().get("topic").map(Text::plain))
            })
            .until_deploy(),
        )
        .api(Api::get(logged_in("/closure/me.json"), |ctx| async move {
            Ok(Text::json(&(&ctx.session().user.id, ctx.query().get("q")))?)
        }))
        .api(Api::get(
            logged_in("/closure/me/{name}"),
            |ctx| async move {
                if ctx.params().get("name").is_none() {
                    return Ok(None);
                }
                Ok(Some(File::bytes(FileKind::Csv, Vec::new())))
            },
        ))
        .api(Api::get(
            only_for([REGULAR], "/closure/report.json"),
            |ctx| async move { Ok(Some(Text::json(&ctx.session().member.name())?)) },
        ))
        // A handler that returns nothing but `None` says which it would have been. At `bundled(…)` there is only `Text`
        .api(
            Api::get(shared("/closure/none"), |_ctx| async { Ok(None::<Text>) }).cache(Cache::None),
        )
        .api(Api::get(logged_in("/closure/none-private"), |_ctx| async {
            Ok(None::<File>)
        }))
        .api(Api::get(bundled("/closure/none-bundled"), |_ctx| async { Ok(None) }).until_deploy())
        .websocket(
            hermet::websocket_route!(CHAT, "/rooms/{room}/ws", room)
                .opened(opened)
                .message(message)
                .closed(closed)
                .from_handler(from_handler),
        )
        // The callbacks of a room have one form each, so a closure's arguments need no types
        .websocket(
            hermet::websocket_route!(LOBBY, "/lobby/ws", |ctx| async move {
                Ok(Room::named(ctx.session().map_or("guests", |_| "members")))
            })
            .opened(|ctx, connection| async move {
                Ok(connection.reply(&ctx.room_name().to_string()).await?)
            })
            .message(|ctx, _from, text| async move { Ok(ctx.send_to_room(&text).await?) })
            .closed(|ctx, connection| async move {
                Ok(ctx.send_to_room(&connection.id().to_string()).await?)
            })
            .from_handler(|ctx, text| async move { Ok(ctx.send_to_room(&text).await?) }),
        )
        .webhook(Webhook::at(
            "/webhooks/one",
            Verify::stripe("SECRET"),
            webhook,
        ))
        .webhook(Webhook::at(
            "/webhooks/closure",
            Verify::stripe("SECRET"),
            |ctx, body| async move {
                let _ = ctx.purge(&[]).await?;
                body.json::<u32>().map(|_| ())
            },
        ))
        .program_api(ProgramApi::at(
            "/programs/one",
            Callers::bearer("TOKEN").or("OLD_TOKEN"),
            program,
        ))
        // The closure's context has the caller its `Callers` finds
        .program_api(
            ProgramApi::at(
                "/programs/closure",
                Callers::checked(|ctx, token| async move {
                    let _ = (ctx.bindings(), ctx.shared());
                    Ok(Some(token.sha256()))
                }),
                |ctx, body| async move {
                    let _: &String = ctx.caller();
                    Ok(Answer::json(
                        201,
                        &(ctx.header("x-request-id")?, body.json::<u32>()?),
                    ))
                },
            )
            .reads_headers(["x-request-id"])
            .answers([201])
            .body_limit(BodyLimit::mib(1))
            .limit(Limit::brake("BRAKE").per_client()),
        )
        .program_api(ProgramApi::at("/programs/open", Callers::anyone(), program))
        .consumer(NOTIFY, consumer)
        .consumer_concurrent(RESIZE, 6, consumer)
        // The consumer's constant carries the type of the message, so a closure's arguments need no types
        .consumer(SHORT, |ctx, job| async move {
            let _ = (ctx.bindings(), job.leading_zeros());
            Ok(())
        })
        .incoming_email(incoming_email)
        .cron(cron)
        .api(Api::post(logged_in("/api/mine"), my_api_post))
        .api(
            Api::post(only_for([REGULAR], "/api/regular"), my_api_post)
                .limit(Limit::brake("BRAKE").per_client()),
        )
        .api(Api::post(
            logged_in("/api/closure/mine"),
            |ctx, body| async move {
                Ok(Json::new((
                    ctx.session().user.id.clone(),
                    body.json::<u32>()?,
                )))
            },
        ))
        .api(Api::post("/api/closure", |ctx, body| async move {
            Ok(Json::new((ctx.session().is_some(), body.json::<u32>()?)))
        }))
}

/// The path is a `&str`, or a reference to what holds one, as before the kind of page could be on it.
#[test]
fn a_path_is_any_reference_to_a_text() {
    let owned = String::from("/owned");
    let boxed: Box<str> = "/boxed".into();
    let app = ["/one", "/two"]
        .iter()
        .fold(App::new(&GENERATED), |app, path| {
            app.page(Page::at(path, without_arguments).until_deploy())
        });
    let _ = app
        .page(Page::at(&owned, without_arguments).until_deploy())
        .page(Page::at(&boxed, without_arguments).until_deploy())
        .page(
            Page::at(bundled(&format!("{owned}/more")), |_ctx| async {
                Ok(PageView {
                    text: String::new(),
                })
            })
            .until_deploy(),
        );
}

#[test]
fn every_form_goes_in_one_manifest() {
    let _ = manifest();
    // Closures: the arguments have no type written, and `?` takes the errors of the bindings and of the message
    let _ = App::new(&GENERATED).incoming_email(|ctx, message| async move {
        ctx.bindings()
            .r2("MAIL")?
            .put(message.to(), message.raw_bytes().await?)
            .execute()
            .await?;
        Ok(())
    });
    let _ = App::new(&GENERATED)
        .purge_queue("DB")
        .cron(|ctx| async move { ctx.purge_later(&[]).await });
}

/// A view without Server Islands: a page generated at build time has none.
pub struct PlainView {
    text: String,
}
hermet::template!(PlainView, "testdata/context/Plain.html");

async fn generated(ctx: context::BundledPage) -> Result<PlainView> {
    Ok(PlainView {
        text: format!("generated {}", ctx.params().require("slug")?),
    })
}

#[test]
fn a_bundled_context_page_is_generated_with_its_route_values() {
    let dir = std::env::temp_dir().join(format!("hermet-context-types-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let app = App::new(&GENERATED).page(
        Page::at("/generated/{slug}", generated)
            .prerender_each(|| vec!["/generated/first".to_string()]),
    );
    assert_eq!(app.write_prerendered(&dir), Ok(1));
    let html =
        std::fs::read_to_string(dir.join("generated/first.html")).expect("the page is written");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(html.contains("<p>generated first</p>"), "{html}");
}
