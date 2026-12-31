//! The App manifest (plan 5.4): the pages, the forms, the search API and the logged-in user's posts as CSV.

use hermet::{logged_in, Api, App, Cache, Form, Limit, Page, Sessions};

use crate::{api, articles, members::WRITER, pages, session};

/// The Gate checks the same path for the posting limit before dispatch.
pub const POST_PATH: &str = "/posts/new";

/// Its limit counts by connecting IP before the Gate (`src/lib.rs`).
pub const LOGIN_PATH: &str = "/login";

/// How long article pages stay in the Shared Renderer cache (seconds). Publishing (stage 2) purges by the tag instead of waiting
const ARTICLE_TTL: u32 = 3600;

fn article_tags(p: &hermet::RouteParams) -> Vec<String> {
    vec![
        articles::TAG.to_string(),
        format!("article-{}", p.get("slug").unwrap_or_default()),
    ]
}

pub fn app() -> App {
    let app = App::new(hermet::generated!())
        // The site's one database, declared so that pages' Loads may read it (SELECT only). The articles and the posts
        // are tables in it; the search API, the CSV file and the forms use it through bindings()
        .shared_d1(articles::DB)
        // The purge queue, a table of the same database: a purge the approval could not do at once (the rate limit, a
        // failure) is done by the scheduled job
        .purge_queue(articles::DB)
        // Sessions: the cookie holds only the ID; the contents are in KV (plan 7.3, D9)
        .sessions(Sessions::kv(session::KV).ttl_days(7).members(members()))
        .guest_redirect("/login")
        // The same HTML for everyone, cached; the header (login state) is a Server Island in the layout
        .page(
            Page::at("/", pages::home::page())
                .cache(Cache::Ttl(ARTICLE_TTL))
                .tags(|_| vec![articles::TAG.to_string()]),
        )
        .page(
            Page::at("/articles/{slug}", pages::article::page())
                .cache(Cache::Ttl(ARTICLE_TTL))
                .tags(article_tags)
                .not_found_ttl(60),
        )
        // A tag's articles. The cached HTML is the default view; ?sort= and ?page= reach only the page's Server Island
        .page(
            Page::at("/tags/{tag}", pages::tag::page())
                .cache(Cache::Ttl(ARTICLE_TTL))
                .tags(|_| vec![articles::TAG.to_string()])
                .not_found_ttl(60),
        )
        .page(Page::at("/login", pages::login::page()).until_deploy())
        .form(Form::at(LOGIN_PATH, api::auth::login))
        .form(Form::at("/logout", api::auth::logout))
        // The keyword search: it receives the query (?q=), so it is an API, not a page. Never cached
        .api(
            Api::get("/api/search", api::search::search)
                .limit(Limit::brake(crate::bindings::SEARCH_BRAKE).per_client()),
        )
        // The logged-in user's posts as a CSV file. Without a session: 401, and the handler is not called
        .api(Api::get(logged_in("/my/posts.csv"), api::posts::csv));
    local_checks(posting(app))
}

/// Writers (a browser's own author ID), the read-only sample authors, and the editor
fn members() -> Vec<hermet::Member> {
    vec![WRITER, crate::members::DEMO, crate::members::EDITOR]
}

/// Posting, review and publishing (stage 2). Writers get the form and its pages, the editor the review page and both
/// decision forms; for anyone else the pages and the forms send a guest to log in and answer 403, without calling
/// the handler. The approval form publishes at once: it writes the article and marks the post in one
/// transaction, then purges the "articles" tag.
fn posting(app: App) -> App {
    use crate::members::EDITOR;
    app.page(
        Page::at(POST_PATH, pages::post_new::page())
            .until_deploy()
            .only_for([WRITER]),
    )
    .page(
        Page::at("/posts/saved", pages::post_saved::page())
            .until_deploy()
            .only_for([WRITER]),
    )
    .form(Form::at(POST_PATH, api::posting::save).only_for([WRITER]))
    .page(
        Page::at("/review", pages::review::page())
            .until_deploy()
            .only_for([EDITOR]),
    )
    .form(Form::at("/review/approve", api::review::approve).only_for([EDITOR]))
    .form(Form::at("/review/reject", api::review::reject).only_for([EDITOR]))
}

/// For checks, only in the build for checks (feature local-checks): the production build has none of these routes.
/// - A page whose load requires a name its route does not have, so it always answers 500 (`RouteParams::require`;
///   tests/reading.mjs with KB_CHECKS=1)
/// - A POST API and a GET API for the editor alone (`only_for(…)`), a POST API for any logged-in user (`logged_in(…)`), and
///   the count of their handlers' calls (tests/only-for.mjs)
/// - GET APIs whose path says who gets the answer (`logged_in(…)`, `only_for(…)`), with a text and a file; and
///   what a handler that returns `None` answers, for JSON, a text and a file (tests/only-for.mjs)
/// - A POST API whose handler returns `Reject::Invalid` with a page: an API answers a bare 422, never the page
#[cfg(feature = "local-checks")]
fn local_checks(app: App) -> App {
    use crate::{api::only_for_check, members::EDITOR};
    use hermet::{only_for, shared};
    app.page(Page::at("/checks/route-param/{id}", pages::route_check::page()).until_deploy())
        .api(Api::post(
            only_for([EDITOR], "/checks/only-for/post"),
            only_for_check::post,
        ))
        .api(Api::get(
            only_for([EDITOR], "/checks/only-for/get"),
            only_for_check::get,
        ))
        .api(Api::post(
            logged_in("/checks/logged-in/post"),
            only_for_check::mine,
        ))
        .api(Api::get("/checks/only-for/calls", only_for_check::count))
        .api(Api::get(
            logged_in("/checks/logged-in/{name}/text"),
            only_for_check::text,
        ))
        .api(Api::get(
            logged_in("/checks/logged-in/{name}/file"),
            only_for_check::file,
        ))
        .api(Api::get(
            only_for([EDITOR], "/checks/editor/{name}/text"),
            only_for_check::text,
        ))
        .api(Api::get(
            only_for([EDITOR], "/checks/editor/{name}/file"),
            only_for_check::file,
        ))
        .api(Api::get("/checks/none/json", |_ctx| async {
            Ok(None::<u32>)
        }))
        .api(
            Api::get(shared("/checks/none/text"), |_ctx| async {
                Ok(None::<hermet::Text>)
            })
            .cache(Cache::None),
        )
        .api(
            Api::get(shared("/checks/none/file"), |_ctx| async {
                Ok(None::<hermet::File>)
            })
            .cache(Cache::None),
        )
        .api(Api::post(
            "/checks/invalid-from-api",
            only_for_check::invalid,
        ))
}

#[cfg(not(feature = "local-checks"))]
fn local_checks(app: App) -> App {
    app
}
