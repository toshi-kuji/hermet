//! The App manifest (plan 5.4): entry points (pages, forms, APIs), member definitions, and routing.
//! It does not know page contents (Load and Islands); each page's page() decides those.

use hermet::{Api, App, Cache, Form, Page, Sessions};

use crate::{
    api,
    members::{REGULAR, VIP},
    pages, session,
};

pub fn app() -> App {
    let app = App::new(hermet::generated!())
        // The shop's one D1, declared so that pages' Loads may read it (SELECT only, through Shared). Forms, the API and
        // Server Islands read and write the same database through bindings() (plan chapter 13)
        .shared_d1(crate::catalog::DB)
        // The purge queue (a table of the same D1). The scheduled job purges what was refused by the rate limit and what external tools queued
        .purge_queue(crate::catalog::DB)
        // Sessions: the cookie holds only the ID; the contents are in KV (plan 7.3, D9)
        .sessions(Sessions::kv(session::KV).ttl_days(7).members([REGULAR, VIP]))
        // Guests who open an only_for page get a 302 to here (with the original page in ?next=)
        .guest_redirect("/login")
        // Changes only on deploy (Q3 of the tree in plan chapter 4). Only pages whose Load does not take Shared can choose this
        .page(Page::at("/about", pages::about::page()).until_deploy())
        .page(Page::at("/login", pages::login::page()).until_deploy())
        // Where the middleware redirects during maintenance (middleware cannot render pages)
        .page(Page::at("/maintenance", pages::maintenance::page()).until_deploy())
        // A check page: Island timeout (plan 8.1). One fast Island and one Island that deliberately never returns
        .page(Page::at("/checks/island-timeout", pages::island_timeout::page()).until_deploy())
        // Check pages: a load function registered as it is (no PageBody). Its view is a whole document. A None is a 404,
        // and a load that takes Member is rendered per member type and needs only_for before the cache is chosen
        .page(Page::at("/checks/direct/{id}", pages::direct_check::by_id).cache(Cache::Ttl(60)))
        .page(Page::at("/checks/direct-member", pages::direct_check::for_member).only_for([REGULAR, VIP]).cache(Cache::Ttl(60)))
        .page(Page::at("/checks/direct-member-shared", pages::direct_check::for_member_with_shared).only_for([REGULAR, VIP]).cache(Cache::Ttl(60)))
        // A load registered directly whose view has a Server Island wired in its template (prototype): the manifest still
        // gets only the load
        .page(Page::at("/checks/direct-island", pages::direct_check::with_island).until_deploy())
        // A check page: the cart Island registered with .island under a const name, while the product page wires the same
        // name in its template (prototype). A name belongs to a page, so both are fine
        // A check page: a Load that returns plain data (not a template), turned into a whole document with .map
        .page(Page::at("/checks/plain-data", pages::direct_check::plain_data_page()).until_deploy())
        // The same with one context value (hermet::context), beside the functions above
        .page(Page::at("/checks/context/{id}", pages::direct_check::context_page).cache(Cache::Ttl(60)))
        .page(Page::at("/checks/context-bundled/{id}", pages::direct_check::context_bundled).until_deploy())
        .page(Page::at("/checks/context-member", pages::direct_check::context_member).only_for([REGULAR, VIP]).cache(Cache::Ttl(60)))
        .page(Page::at("/checks/context-bundled-member", pages::direct_check::context_bundled_member).only_for([REGULAR, VIP]).until_deploy())
        .page(Page::at("/checks/context-islands/{id}", pages::direct_check::context_islands).until_deploy())
        // Cart page: the frame is shared until the next deploy; a Server Island streams the per-user contents
        .page(Page::at("/cart", pages::cart::page()).until_deploy())
        // Declares which member types may enter (plan 7.3). There is one Renderer, shared by everyone allowed in
        .page(Page::at("/members", pages::members::members_page()).cache(Cache::Ttl(600)).only_for([REGULAR, VIP]))
        .page(Page::at("/vip", pages::members::vip_page()).cache(Cache::Ttl(600)).only_for([VIP]))
        // One Renderer per member type (the page is per_member). There is one cache entry per member type
        .page(
            Page::at("/offers", pages::offers::page())
                .only_for([REGULAR, VIP]) // a per_member page cannot call .cache() without only_for
                .cache(Cache::Ttl(600))
                .tags(|_| vec!["offers".to_string()]),
        )
        // The acceptable staleness fits a TTL (Q4). After updating products, purge with the catalog tag
        .page(
            Page::at("/products", pages::product_list::page())
                .cache(Cache::Ttl(300))
                // The three lists (/products, /products/all, /products/in-stock) are cached separately, so they get a tag to purge them together
                .tags(|_| vec!["catalog".to_string(), "product-list".to_string()])
                // Redirect by user preference before the cache (plan 5.7, D30). The target is a public page; no personal data enters the Renderer
                .redirect_with(pages::product_list::prefer_list),
        )
        .page(Page::at("/products/in-stock", pages::product_list::in_stock_page()).cache(Cache::Ttl(300)).tags(|_| vec!["catalog".to_string(), "product-list".to_string()]))
        // The dedicated path of the full list. It has no redirect_with, so users redirected by their setting can still see every product here (plan 5.7, D30)
        .page(Page::at("/products/all", pages::product_list::page()).cache(Cache::Ttl(300)).tags(|_| vec!["catalog".to_string(), "product-list".to_string()]))
        .page(
            Page::at("/products/{id}", pages::product::page())
                .cache(Cache::Ttl(300))
                // Tags for purging in bulk (Hermet always adds the path:/products/1 tag)
                .tags(|p| vec![format!("product-{}", p.get("id").unwrap_or_default()), "catalog".to_string()])
                .not_found_ttl(60),
        )
        // Members-only product page (follow-up to plan V12, comparison with Vinext; 2026-11-20). Same content as /products/{id}; the Gate checks membership, then
        // all allowed members use one shared cache entry (only_for). The per-user parts (cart, recommendations, recently viewed) stream in the same response
        .page(
            Page::at("/members/products/{id}", pages::product::page())
                .cache(Cache::Ttl(300))
                .only_for([REGULAR, VIP])
                .tags(|p| vec![format!("product-{}", p.get("id").unwrap_or_default()), "catalog".to_string()])
                .not_found_ttl(60),
        )
        // Entry points that change state. All run in the Gate and are called only after the Origin check passes (plan chapter 12)
        .form(Form::at("/cart/add", api::cart::add))
        .form(Form::at("/cart/remove", api::cart::remove))
        .form(Form::at("/cart/clear", api::cart::clear))
        .api(Api::post("/api/cart", api::cart::add_json))
        .form(Form::at("/login", api::auth::login))
        .form(Form::at("/logout", api::auth::logout))
        .form(Form::at("/settings/list", api::settings::list))
        // Administrator only: purge the Renderer cache (plan 7.4)
        .form(Form::at("/admin/purge", api::admin::purge));
    local_checks(app)
}

/// A check page broken on purpose: "recent" wired by two documents composed with .map(first).map(second) (tests/islands.cjs). Stopped after the access decision, before
/// any Island runs. Registered only in the Worker for local tests (feature local-checks): production builds do not include it
#[cfg(feature = "local-checks")]
fn local_checks(app: App) -> App {
    app.page(Page::at("/checks/island-twice/{id}", pages::island_twice::page()).cache(Cache::None).only_for([VIP]))
}

#[cfg(not(feature = "local-checks"))]
fn local_checks(app: App) -> App {
    app
}
