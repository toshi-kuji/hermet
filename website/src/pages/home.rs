//! The landing page (static generation). Everything on it is the same for every visitor, so the whole page is shared
//! HTML; what moves is done by Client Islands in the browser. `home.html` holds the layout, and the words are here, by
//! language.

use hermet::{context, Markup, Result, Url};

use crate::components::{CodeCheck, FontPreload, IslandDemo, IslandNote, PlayButton, SiteHeader, StartCommands, Terminal};
use crate::manifest::Lang;

pub struct Home {
    font_preload: Markup,
    header: Markup,
    island_demo: Markup,
    terminal: Markup,
    code_check: Markup,
    start_commands: Markup,
    path: String,
    guide: Url,
    guide_what: Url,
    security_url: Url,
    title: &'static str,
    description: &'static str,
    og_locale: &'static str,
    og_alt: &'static str,
    // The three headlines
    shared_line: &'static str,
    shared_mark: &'static str,
    rust_before: &'static str,
    rust_mark: &'static str,
    rust_after: &'static str,
    ai_before: &'static str,
    ai_mark: &'static str,
    ai_after: &'static str,
    lead: &'static str,
    shared_what: &'static str,
    rust_what: &'static str,
    ai_what: &'static str,
    get_started: &'static str,
    view_github: &'static str,
    // 01 to 03: the links under the hero, and the sections they lead to
    features_label: &'static str,
    cache_title: &'static str,
    cache_text: &'static str,
    cache_lede: &'static str,
    rust_title: &'static str,
    rust_text: &'static str,
    rust_lede: &'static str,
    rust_lede_end: &'static str,
    no: &'static str,
    no_stop: &'static str,
    no_end: &'static str,
    ai_nav_title: &'static str,
    ai_text: &'static str,
    ai_title: &'static str,
    ai_lede: &'static str,
    // The four roles, and where data belongs
    roles_title: &'static str,
    gate_text: &'static str,
    renderer_text: &'static str,
    server_text: &'static str,
    client_text: &'static str,
    data_title: &'static str,
    shared_html: &'static str,
    shared_data: &'static str,
    shared_how: &'static str,
    shared_examples: &'static str,
    server_data: &'static str,
    server_how: &'static str,
    server_examples: &'static str,
    client_data: &'static str,
    client_how: &'static str,
    client_how_end: &'static str,
    client_examples: &'static str,
    sum_shared: &'static str,
    sum_server: &'static str,
    sum_client: &'static str,
    rule: &'static str,
    rule_end: &'static str,
    rule_link: &'static str,
    rule_stop: &'static str,
    // The closing band and the footer
    close_line1: &'static str,
    close_line2: &'static str,
    close_none: &'static str,
    close_uses: &'static str,
    read_guide: &'static str,
    samples: &'static str,
    foot_note: &'static str,
    foot_label: &'static str,
    security: &'static str,
    source: &'static str,
}
hermet::template!(Home, "pages/home.html");

/// The page's Load. `home.html` is a whole document and the page has no Server Island, so the manifest registers this
/// function as it is. At build time the render program calls it once for each language of the page (`.prerender()` in
/// the manifest); it takes no `Shared`, so it uses only what is deployed with the code.
pub async fn load(ctx: context::BundledPage<Lang>) -> Result<Option<Home>> {
    let lang = ctx.locale();
    // Each demo has its own play button: the same component, rendered once per demo with its label
    let play = |en, ja| Markup::of(&PlayButton::new(lang, lang.pick(en, ja)));
    let font_preload = FontPreload::markup();
    let header = SiteHeader::markup(lang, "/");
    let terminal = Markup::of(&Terminal::new(lang, play("CLI workflow demo", "CLI操作のデモ")));
    let code_check = Markup::of(&CodeCheck::new(lang, play("Compiler check demo", "コンパイラによるチェックのデモ")));
    let start_commands = Markup::of(&StartCommands::new(lang));
    let path = ctx.url().as_str().to_string();
    let guide = lang.link("/guide");
    let guide_what = crate::pages::guide::chapter_url(lang, "what");
    let security_url = lang.link("/security");
    let og_locale = lang.og_locale();
    let og_alt = lang.og_alt();
    let get_started = lang.pick("Get started", "はじめる");
    let view_github = lang.pick("View on GitHub", "GitHubで見る");
    let features_label = lang.pick("What Hermet is about", "Hermetの特徴");
    let read_guide = lang.pick("Read the guide", "ガイドを読む");
    let samples = lang.pick("Browse the samples", "サンプルを見る");
    let foot_label = lang.pick("Footer", "フッター");
    let security = lang.pick("Security", "セキュリティ");
    let source = lang.pick("This site's source", "このサイトのソースコード");
    let play_islands = play("Server Islands demo", "Server Islandsのデモ");
    Ok(Some(match lang {
        Lang::En => Home {
            font_preload, header, terminal, code_check, start_commands, path, guide, guide_what, security_url,
            og_locale, og_alt, get_started, view_github, features_label, read_guide, samples, foot_label, security,
            source,
            island_demo: Markup::of(&IslandDemo::new(lang, play_islands, IslandNote {
                before: "A reproduction in your browser, delayed on purpose so you can watch the islands arrive. The ",
                link: "shop sample",
                after: " streams real ones.",
            })),
            title: "Hermet: SSR. Islands. Rust.",
            description: "Hermet is a Rust web framework for Cloudflare Workers. Shared HTML is cached, personal islands are streamed apart from it, and the boundary between them is enforced by types, builds and CI.",
            shared_line: "Shared HTML.",
            shared_mark: "Personal islands.",
            rust_before: "Rust ",
            rust_mark: "end to end.",
            rust_after: "",
            ai_before: "Built for ",
            ai_mark: "AI-assisted",
            ai_after: " development.",
            lead: "A Rust web framework for Cloudflare Workers.",
            shared_what: "Cache what's shared. Isolate what's personal. By design, not by discipline.",
            rust_what: "No Node.js. No npm. No Wrangler.",
            ai_what: "Architecture enforced by types, builds, and CI.",
            cache_title: "Cache by design.",
            cache_text: "Shared HTML is cached. Personal parts are streamed apart from it.",
            cache_lede: "One page, one HTTP response. The shared HTML comes from Workers Cache. Each Server Island is rendered for the visitor and streamed after it.",
            rust_title: "Rust end to end.",
            rust_text: "No Node.js and no Wrangler, from the first build to the deploy.",
            rust_lede: "One CLI takes a site from a new folder to a deployed Worker. The configuration is Rust too: ",
            rust_lede_end: ".",
            no: "No ",
            no_stop: ".",
            no_end: "",
            ai_nav_title: "AI-assisted development.",
            ai_text: "Mistakes that cross a boundary stop in the compiler and in CI.",
            ai_title: "Give AI guardrails.",
            ai_lede: "Don't just instruct AI. A mistake that crosses one of Hermet's boundaries does not build, whoever wrote it.",
            roles_title: "Four roles.",
            gate_text: "Authenticate and authorize requests.",
            renderer_text: "Render shared HTML and cache it at the edge.",
            server_text: "Render and stream personalized content.",
            client_text: "Add JavaScript with custom elements.",
            data_title: "Where does your data belong?",
            shared_html: "Shared HTML",
            shared_data: "Data everyone can share.",
            shared_how: "Render public content once and share it across requests.",
            shared_examples: "Product descriptions, blog posts, navigation, public information.",
            server_data: "Personal data and authoritative state.",
            server_how: "Render personalized content and data that must reflect the server's source of truth. Stream it to the browser without putting it in shared HTML.",
            server_examples: "Logged-in user information, shopping cart contents, account balances, order status.",
            client_data: "Local and ephemeral UI state.",
            client_how: "Keep temporary UI state in ",
            client_how_end: " attributes on custom elements. Add JavaScript only where interaction requires it.",
            client_examples: "Selected tabs, expanded menus, unsaved quantity changes, temporary filters, loading states.",
            sum_shared: "Share public content.",
            sum_server: "Stream personalized content.",
            sum_client: "Keep ephemeral state in the DOM.",
            rule: "Keep authoritative data on the server. Use custom elements and ",
            rule_end: " attributes for local UI state. ",
            rule_link: "Read more in the guide",
            rule_stop: ".",
            close_line1: "Less to manage.",
            close_line2: "More to build.",
            close_none: "No hydration. No client state store. No configuration language. No Node.js.",
            close_uses: "Rust. HTML. Web standards.",
            foot_note: "For server-led sites: content, member sites, stores, admin screens. Cloudflare Workers only. Hermet is under active development and its API will change.",
        },
        // Not translated yet. The manifest gives the page no URL in Japanese, and None stops the build if it does
        Lang::Ja => return Ok(None),
    }))
}
