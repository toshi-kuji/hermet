//! A test site, not a sample (Issue #302, part 5): the cache and the purges of a page in languages, checked on
//! `hermet dev` by `tests/local.mjs`. The sample of a site in languages is `examples/languages`.
//!
//! A note's text is in KV, one key per language (`<id>:<tag>`), so that a write changes the text without a deploy and
//! a cached copy shows the text it was rendered with:
//! - `/en/checks/notes/{id}`, `/ja/checks/notes/{id}`: the note in the language of the page, cached in each language
//!   with one policy for all; a 404 while it has no text in that language, cached as one;
//! - `/en/checks/kept/{id}`, `/ja/checks/kept/{id}`: the same, kept across deploys;
//! - both say the languages the note has a text in (`ctx.set_available_languages`, Issue #515), so each copy names them
//!   with `hreflang`. An empty text takes the note out of that language;
//! - `/checks/plain/{id}`: at its path only (`.unlocalized()`), one entry in the cache (`<id>:plain`).
//!
//! The contact form (`POST /checks/contact`, Issue #302 part 6) takes the language of the page it was sent from
//! (`context::Form<Lang>`, `{hermet:lang-field}`):
//! - `/en/checks/contact`, `/ja/checks/contact`: the form, a part its `load` renders itself (`Markup::of`), and a Server
//!   Island (`where`) that shows its language and has a form of its own; each writes the field in the page's language;
//! - a name that is accepted goes to `/en/checks/thanks` or `/ja/checks/thanks`, in the form's language;
//! - one that is not shows the page again (422) in the form's language, with the reasons in it (`FormState::worded` with
//!   `ctx.locale()`; Hermet's English for a reason the site does not word);
//! - a field that is missing, empty, sent twice, or not a language of the site is a 400.
//!
//! `POST /checks/mixed` always shows a page again whose second Island takes another language type than the form's
//! (`other::Lang`). The Gate answers 500 before either Island runs: `GET /checks/island-calls` counts the calls of both
//! Islands in the Gate's isolate, and stays at 0.
//!
//! `POST /checks/no-language` is a form without the language (`context::Form`), so its handler writes `{hermet:lang-field}`
//! where no language is known (written as nothing, and logged), by what `show` asks:
//! - `page`: a page again whose form has the field (`again`): 500, as the page would have a form that is refused;
//! - `redirect`: a part with the field, then a redirect: the 303 is left as it is (the handler may have written
//!   something);
//! - `island`: a page again whose Server Island (`bare`) writes the field: the Island fails, and its placeholder is kept.
//!
//! `GET /checks/no-language` is an API that renders the part: its 200 is left as it is.
//!
//! The login by a code sent by email (Issue #302 part 6-b), on `/checks/login` and `/checks/login/code`, declared
//! `.with_locale::<Lang>()`: a guest who opens `/ja/checks/account` (for members) is sent to `/ja/checks/login`; the
//! page shown again for an address or a code, the email, the code page and the page after the login are in the
//! language of the form that was sent (the code form's for the last), and `next` is kept as it was sent. A second flow on
//! `/checks/plain-login`, without `with_locale`, is in the default language from its first form on, whatever the
//! language of the page it was sent from. `/checks/help` is for members, at its path only (`.unlocalized()`), and
//! `POST /checks/members` is a form for members: a guest is sent to the login page in the language of the page the form
//! was sent from.
//!
//! `GET /checks/up` answers once the site is up (the probe of `scripts/with-hermet-dev.sh`), at its path only, as an API is.
//!
//! The form (`POST /checks/notes`) and the queue's consumer (`TRANSLATED`) write a text and purge the note's pages in
//! that language alone (a translation changed), in every language (one added or removed, with `Lang::purges`), or not
//! at all (so that a test can see a cached copy keep the text it had).

use hermet::{
    context, App, Cache, CodeRefused, Deps, EmailLogin, Form, FormData, FormInput, FormState,
    InvalidPage, LocalUrl, LoggedIn, LoginCode, LoginMessage, Markup, Member, Page, Purge,
    PurgeOutcome, Reason, Redirect, Reject, Result, Retry, Sessions, Url, User, WithPage,
};
use serde::Deserialize;

/// The typed names of cloudflare.rs (`NOTES: hermet::Kv`, `TRANSLATED: hermet::Consumer<Translation>`)
pub mod bindings {
    hermet::bindings! {
        TRANSLATED: Consumer<crate::Translation>,
    }
}

use bindings::{DB, MAIL, NOTES, SESSIONS, TRANSLATED};

/// The site's languages: a prefix on each (`/en/…`, `/ja/…`)
#[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
#[locale(prefix = "all")]
pub enum Lang {
    #[locale(default)]
    En,
    Ja,
}

pub fn app() -> App<Lang> {
    let site = App::new(hermet::generated!()).locales::<Lang>();
    let routes = site.routes();
    site.shared_kv(NOTES)
        // One cache policy for every language; one entry per language
        .page(Page::at("/checks/notes/{id}", note).cache(Cache::Ttl(3600)))
        .page(
            Page::at("/checks/kept/{id}", note)
                .cache(Cache::Ttl(3600))
                .keep_across_deploys(1),
        )
        .page(
            Page::at("/checks/plain/{id}", plain)
                .cache(Cache::Ttl(3600))
                .unlocalized(),
        )
        .form(Form::at("/checks/notes", write))
        .page(Page::at("/checks/contact", contact).until_deploy())
        .page(Page::at("/checks/thanks", thanks).until_deploy())
        .form(Form::at("/checks/contact", send))
        // A closure that reads the language names no type: its path is from the site's routes
        .form(Form::at(
            routes.form("/checks/mixed"),
            |ctx, _form| async move { Err(Reject::Invalid(ctx.invalid_page(&Mixed))) },
        ))
        .api(hermet::Api::get("/checks/island-calls", island_calls))
        .form(Form::at("/checks/no-language", no_language))
        .api(hermet::Api::get("/checks/no-language", no_language_api))
        .consumer(TRANSLATED, translated)
        .api(hermet::Api::get("/checks/up", up))
        .sessions(Sessions::kv(SESSIONS).members([MEMBER]))
        .guest_redirect("/checks/login")
        .email_login(login_in_languages())
        .email_login(login_in_the_default_language())
        .page(
            Page::at("/checks/account", account)
                .only_for([MEMBER])
                .until_deploy(),
        )
        .page(
            Page::at("/checks/help", help)
                .only_for([MEMBER])
                .until_deploy()
                .unlocalized(),
        )
        .form(Form::at("/checks/members", members).only_for([MEMBER]))
}

/// Someone who logged in
pub const MEMBER: Member = Member::new("member");

/// A login page: what it says (its language, or why the input was not accepted), and what was typed
pub struct LoginView {
    said: String,
    typed: String,
    next: String,
}
hermet::template!(LoginView, "pages/login.html");

/// The code page
pub struct CodeView {
    said: String,
}
hermet::template!(CodeView, "pages/code.html");

/// The pages of the flow without a language: their forms have no field of the language
pub struct PlainLoginView {
    said: String,
    typed: String,
}
hermet::template!(PlainLoginView, "pages/plain-login.html");

pub struct PlainCodeView {
    said: String,
}
hermet::template!(PlainCodeView, "pages/plain-code.html");

/// The flow in the visitor's language. The closures need no types: the language type is given once
fn login_in_languages() -> EmailLogin<WithPage, WithPage, Lang> {
    EmailLogin::new(DB, MAIL)
        .with_locale::<Lang>()
        .secret("LOGIN_KEY")
        .from_var("LOGIN_FROM")
        .ask(
            Page::at("/checks/login", login_page).until_deploy(),
            |ctx, typed, next| {
                let view = LoginView {
                    said: format!("not an address {}", ctx.locale().tag()),
                    typed: typed.to_string(),
                    next: next.map(|n| n.as_str().to_string()).unwrap_or_default(),
                };
                ctx.invalid_page(&view)
            },
        )
        .code(
            Page::at("/checks/login/code", code_page).until_deploy(),
            |ctx, why| {
                let why = match why {
                    CodeRefused::Wrong => "wrong",
                    CodeRefused::Gone => "gone",
                };
                ctx.invalid_page(&CodeView {
                    said: format!("{why} {}", ctx.locale().tag()),
                })
            },
        )
        .message(|ctx, code| {
            LoginMessage::new(
                format!("code {}", ctx.locale().tag()),
                format!("{}\n", code.digits()),
            )
        })
        .member(member)
        .then("/checks/account")
}

/// The same flow without `with_locale`: the functions of a site without languages, in the default language
fn login_in_the_default_language() -> EmailLogin<WithPage, WithPage> {
    EmailLogin::new(DB, MAIL)
        .secret("LOGIN_KEY")
        .from_var("LOGIN_FROM")
        .ask(
            Page::at("/checks/plain-login", plain_login_page).until_deploy(),
            plain_refused,
        )
        .code(
            Page::at("/checks/plain-login/code", plain_code_page).until_deploy(),
            |_why| {
                InvalidPage::of(&PlainCodeView {
                    said: "refused".to_string(),
                })
            },
        )
        .message(|code: &LoginCode| LoginMessage::new("code plain", format!("{}\n", code.digits())))
        .member(member)
        .then("/checks/account")
}

fn plain_refused(typed: &str, _next: Option<&LocalUrl>) -> InvalidPage {
    InvalidPage::of(&PlainLoginView {
        said: "not an address".to_string(),
        typed: typed.to_string(),
    })
}

async fn login_page(ctx: context::BundledPage<Lang>) -> Result<LoginView> {
    Ok(LoginView {
        said: format!("login {}", ctx.locale().tag()),
        typed: String::new(),
        next: String::new(),
    })
}

async fn code_page(ctx: context::BundledPage<Lang>) -> Result<CodeView> {
    Ok(CodeView {
        said: format!("code {}", ctx.locale().tag()),
    })
}

/// The pages of a flow without a language read none: they are in every language of the site all the same, and write
/// the language of their URL (`{hermet:lang}`)
async fn plain_login_page() -> Result<PlainLoginView> {
    Ok(PlainLoginView {
        said: "login".to_string(),
        typed: String::new(),
    })
}

async fn plain_code_page() -> Result<PlainCodeView> {
    Ok(PlainCodeView {
        said: "code".to_string(),
    })
}

/// Anyone may log in: the address is the member
async fn member(_deps: Deps, address: String) -> std::result::Result<LoggedIn, Reject> {
    Ok(LoggedIn::new(User { id: address }, MEMBER))
}

/// For members, in the language of the page
async fn account(ctx: context::BundledMemberPage<Lang>) -> Result<Note> {
    Ok(Note {
        text: format!("account {}", ctx.locale().tag()),
    })
}

/// For members, at its path only
async fn help(_ctx: context::BundledMemberPage) -> Result<Note> {
    Ok(Note {
        text: "help".to_string(),
    })
}

/// `POST /checks/members`: a form for members
async fn members(_ctx: context::Form, _form: FormData) -> std::result::Result<Redirect, Reject> {
    Ok(Redirect::to(
        LocalUrl::new("/checks/up").ok_or(Reject::BadRequest)?,
    ))
}

async fn up(_ctx: context::ApiGet) -> std::result::Result<&'static str, Reject> {
    Ok("up")
}

/// A note in one language
pub struct Note {
    text: String,
}
hermet::template!(Note, "pages/note.html");

/// The note in the language of the page; a 404 while it has no text there. It is available in the languages it has a
/// text in
async fn note(ctx: context::Page<Lang>) -> Result<Option<Note>> {
    let id = ctx.params().require("id")?;
    let mut here = None;
    let mut available = Vec::new();
    for lang in Lang::ALL {
        if let Some(text) = ctx
            .shared()
            .kv_text(NOTES, &format!("{id}:{}", lang.tag()))
            .await?
        {
            available.push(*lang);
            if *lang == ctx.locale() {
                here = Some(Note { text });
            }
        }
    }
    ctx.set_available_languages(&available);
    Ok(here)
}

/// At its path only
async fn plain(ctx: context::Page<Lang>) -> Result<Option<Note>> {
    let key = format!("{}:plain", ctx.params().require("id")?);
    Ok(ctx
        .shared()
        .kv_text(NOTES, &key)
        .await?
        .map(|text| Note { text }))
}

/// Which pages a write purges
#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Purged {
    /// The note's pages in the language written: one translation changed
    One,
    /// The note's pages in every language: a translation added or removed, which each language's copy names, and the 404
    /// cached where it was missing
    Every,
    /// None: the cached copies keep the text they were rendered with
    None,
}

/// A note's text in a language (`en`, `ja`, or `plain` for the page at its path only), and the pages to purge
#[derive(Deserialize)]
pub struct Translation {
    id: String,
    lang: String,
    text: String,
    purge: Purged,
}

impl Translation {
    /// The key of the text in KV, and the pages to purge. `None` for an id or a language the site does not have
    pub fn plan(&self) -> Option<(String, Vec<Purge>)> {
        if self.id.is_empty() || !self.id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
        if self.lang == "plain" {
            let purges = match self.purge {
                Purged::None => Vec::new(),
                _ => vec![Purge::Page(Url::local(&format!(
                    "/checks/plain/{}",
                    self.id
                ))?)],
            };
            return Some((format!("{}:plain", self.id), purges));
        }
        let lang = Lang::from_tag(&self.lang)?;
        let mut purges = Vec::new();
        for page in ["notes", "kept"] {
            let path = Lang::path(&format!("/checks/{page}/{}", self.id)).ok()?;
            match self.purge {
                Purged::One => purges.push(Purge::Page(lang.url(&path))),
                Purged::Every => purges.extend(Lang::purges(&path)),
                Purged::None => {}
            }
        }
        Some((format!("{}:{}", self.id, lang.tag()), purges))
    }
}

/// `POST /checks/notes`: writes the text and purges, then goes to a page of the site (303)
async fn write(ctx: context::Form, form: FormData) -> std::result::Result<Redirect, Reject> {
    let purge = match form.get("purge") {
        Some("one") => Purged::One,
        Some("every") => Purged::Every,
        Some("none") => Purged::None,
        _ => return Err(Reject::BadRequest),
    };
    let field = |name| form.get(name).unwrap_or_default().to_string();
    let translation = Translation {
        id: field("id"),
        lang: field("lang"),
        text: field("text"),
        purge,
    };
    let (key, purges) = translation.plan().ok_or(Reject::BadRequest)?;
    put(&ctx.bindings().kv(NOTES)?, &key, &translation.text).await?;
    match ctx.purge(&purges).await? {
        PurgeOutcome::Done => {}
        // Not purged now: the checks are to see that it was, so the answer says it
        other => {
            return Err(Reject::Internal(worker::Error::RustError(format!(
                "the purge was not done: {other:?}"
            ))))
        }
    }
    Ok(Redirect::to(
        LocalUrl::new("/checks/up").ok_or(Reject::BadRequest)?,
    ))
}

/// The consumer of the queue TRANSLATED: the same as the form, for a translation that arrives by a queue
async fn translated(
    ctx: context::Queue,
    translation: Translation,
) -> std::result::Result<(), Retry> {
    let (key, purges) = translation.plan().ok_or_else(|| {
        Retry::because("a translation of an id or a language the site does not have")
    })?;
    put(&ctx.bindings().kv(NOTES)?, &key, &translation.text).await?;
    match ctx.purge(&purges).await? {
        PurgeOutcome::Done => Ok(()),
        other => Err(Retry::because(format!("the purge was not done: {other:?}"))),
    }
}

/// Writes a text; an empty one is deleted
async fn put(kv: &worker::kv::KvStore, key: &str, text: &str) -> Result<()> {
    match text {
        "" => kv.delete(key).await?,
        text => kv.put(key, text)?.execute().await?,
    }
    Ok(())
}

/// What the contact form sends
#[derive(hermet::FormInput, Debug, PartialEq)]
pub struct Contact {
    #[field(required, max = 20)]
    pub name: String,
}

/// The reasons in the form's language: Japanese words for two of them, and Hermet's English for the rest
pub fn wording(lang: Lang) -> impl Fn(&str, &Reason) -> Option<String> {
    move |field, reason| match (lang, field, reason) {
        (Lang::Ja, "name", Reason::Missing) => Some("お名前を入力してください。".to_string()),
        (Lang::Ja, _, Reason::TooLong { max }) => {
            Some(format!("{max}文字以内で入力してください。"))
        }
        _ => None,
    }
}

/// The contact page: the form, a part its `load` renders, and an Island
pub struct ContactView {
    name: String,
    error: String,
    part: Markup,
}
hermet::template!(ContactView, "pages/contact.html", islands { "where": where_island });

/// A form the `load` (or the form's handler) renders itself
struct Part;
hermet::template!(Part, "pages/part.html");

/// What the Island shows: its language, and a form of its own
pub struct Where {
    tag: &'static str,
}
hermet::template!(Where, "pages/where.html");

impl ContactView {
    fn of(state: &FormState) -> Self {
        ContactView {
            name: state.value("name"),
            error: state.message("name").unwrap_or_default().to_string(),
            part: Markup::of(&Part),
        }
    }
}

async fn contact(_ctx: context::BundledPage<Lang>) -> Result<ContactView> {
    Ok(ContactView::of(&Contact::blank()))
}

async fn where_island(ctx: context::ServerIsland<Lang>) -> Result<Where> {
    Ok(Where {
        tag: ctx.locale().tag(),
    })
}

async fn thanks(ctx: context::BundledPage<Lang>) -> Result<Note> {
    let text = match ctx.locale() {
        Lang::En => "Sent",
        Lang::Ja => "送信しました",
    };
    Ok(Note {
        text: text.to_string(),
    })
}

/// `POST /checks/contact`: to the thanks page in the form's language, or the page again (422) in it
async fn send(ctx: context::Form<Lang>, form: FormData) -> std::result::Result<Redirect, Reject> {
    match form.read::<Contact>()? {
        Ok(_contact) => {
            let thanks = ctx.locale().url(&Lang::path("/checks/thanks")?);
            Ok(Redirect::to(
                LocalUrl::new(thanks.as_str()).ok_or(Reject::BadRequest)?,
            ))
        }
        Err(state) => Err(Reject::Invalid(
            ctx.invalid_page(&ContactView::of(&state.worded(wording(ctx.locale())))),
        )),
    }
}

/// Another language type, with the same languages as the site's
pub mod other {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
    #[locale(prefix = "all")]
    pub enum Lang {
        #[locale(default)]
        En,
        Ja,
    }
}

/// A page a form shows again whose first Island takes the form's language type, and whose second takes another
pub struct Mixed;
hermet::template!(Mixed, "pages/mixed.html", islands { "first": first_island, "second": second_island });

/// The calls of the Islands of `Mixed`, in this isolate
static ISLAND_CALLS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

async fn first_island(ctx: context::ServerIsland<Lang>) -> Result<Where> {
    ISLAND_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Ok(Where {
        tag: ctx.locale().tag(),
    })
}

async fn second_island(ctx: context::ServerIsland<other::Lang>) -> Result<Where> {
    ISLAND_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Ok(Where {
        tag: ctx.locale().tag(),
    })
}

/// `GET /checks/island-calls`: how many times the Islands of `Mixed` were called
async fn island_calls(_ctx: context::ApiGet) -> std::result::Result<u32, Reject> {
    Ok(ISLAND_CALLS.load(std::sync::atomic::Ordering::Relaxed))
}

/// A page a form without the language shows again, whose form writes the field
pub struct Again;
hermet::template!(Again, "pages/again.html");

/// A page a form without the language shows again, with an Island that takes no language and writes the field
pub struct Bare;
hermet::template!(Bare, "pages/bare.html", islands { "bare": bare_island });

async fn bare_island(_ctx: context::ServerIsland) -> Result<Where> {
    Ok(Where { tag: "none" })
}

/// `POST /checks/no-language`: a form's handler that does not take the language (`context::Form`)
async fn no_language(_ctx: context::Form, form: FormData) -> std::result::Result<Redirect, Reject> {
    match form.get("show") {
        Some("page") => Err(Reject::Invalid(hermet::InvalidPage::of(&Again))),
        Some("redirect") => {
            let _part = Markup::of(&Part);
            Ok(Redirect::to(
                LocalUrl::new("/en/checks/thanks").ok_or(Reject::BadRequest)?,
            ))
        }
        Some("island") => Err(Reject::Invalid(hermet::InvalidPage::of(&Bare))),
        _ => Err(Reject::BadRequest),
    }
}

/// `GET /checks/no-language`: an API that renders the part, with the field where no language is known
async fn no_language_api(_ctx: context::ApiGet) -> std::result::Result<String, Reject> {
    Ok(hermet::Template::to_html(&Part))
}

#[cfg(target_arch = "wasm32")]
mod worker_entry {
    use worker::*;

    /// Gate: cache disabled. Calls the Shared Renderer for a page
    #[event(fetch)]
    async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::gate(hermet::cached_app!(crate::app), req, env, ctx).await
    }

    /// Shared Renderer: cache enabled (hermet dev's stand-in here)
    #[event(fetch, entrypoint = "SharedRenderer")]
    async fn shared_renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::shared_renderer(hermet::cached_app!(crate::app), req, env, ctx).await
    }

    /// The queue: Hermet calls its consumer once per message (`translated`)
    #[event(queue)]
    async fn queue(batch: hermet::QueueBatch, env: Env, ctx: Context) -> Result<()> {
        hermet::queue(hermet::cached_app!(crate::app), batch, env, ctx).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn translation(id: &str, lang: &str, purge: Purged) -> Translation {
        Translation {
            id: id.into(),
            lang: lang.into(),
            text: "text".into(),
            purge,
        }
    }

    fn pages(purges: &[Purge]) -> Vec<&str> {
        purges
            .iter()
            .map(|p| {
                if let Purge::Page(url) = p {
                    url.as_str()
                } else {
                    ""
                }
            })
            .collect()
    }

    fn refused(lang: Lang, body: &str) -> FormState {
        FormData::parse(body)
            .unwrap()
            .read::<Contact>()
            .unwrap()
            .unwrap_err()
            .worded(wording(lang))
    }

    #[test]
    fn the_reasons_are_in_the_forms_language() {
        assert_eq!(
            refused(Lang::Ja, "name=").message("name"),
            Some("お名前を入力してください。")
        );
        assert_eq!(
            refused(Lang::Ja, &format!("name={}", "あ".repeat(21))).message("name"),
            Some("20文字以内で入力してください。")
        );
        // Hermet's English where the site words nothing: every reason in English, and a reason not worded in Japanese
        assert_eq!(
            refused(Lang::En, "name=").message("name"),
            Some(Reason::Missing.text().as_str())
        );
        assert_eq!(
            refused(Lang::En, &format!("name={}", "a".repeat(21))).message("name"),
            Some(Reason::TooLong { max: 20 }.text().as_str())
        );
        // What was sent is kept, whatever the language
        assert_eq!(
            refused(Lang::Ja, &format!("name={}", "あ".repeat(21))).value("name"),
            "あ".repeat(21)
        );
    }

    #[test]
    fn the_migrations_make_the_tables_of_the_login() {
        let limits = include_str!("../db/migrations/DB/0001_hermet_limits.sql");
        assert!(limits.contains(hermet::LIMITS_TABLE_SQL.trim()), "{limits}");
        let logins = include_str!("../db/migrations/DB/0002_hermet_logins.sql");
        assert!(logins.contains(hermet::LOGIN_TABLES_SQL.trim()), "{logins}");
    }

    #[test]
    fn a_write_purges_the_pages_of_its_language_or_of_every_language() {
        let (key, purges) = translation("1", "ja", Purged::One).plan().unwrap();
        assert_eq!(
            (key.as_str(), pages(&purges)),
            ("1:ja", vec!["/ja/checks/notes/1", "/ja/checks/kept/1"])
        );
        let (_, purges) = translation("1", "ja", Purged::Every).plan().unwrap();
        assert_eq!(
            pages(&purges),
            [
                "/en/checks/notes/1",
                "/ja/checks/notes/1",
                "/en/checks/kept/1",
                "/ja/checks/kept/1"
            ]
        );
        assert!(translation("1", "en", Purged::None)
            .plan()
            .unwrap()
            .1
            .is_empty());
        let (key, purges) = translation("1", "plain", Purged::One).plan().unwrap();
        assert_eq!(
            (key.as_str(), pages(&purges)),
            ("1:plain", vec!["/checks/plain/1"])
        );
        // What the site does not have
        for (id, lang) in [("", "en"), ("a/b", "en"), ("1", "fr")] {
            assert!(
                translation(id, lang, Purged::One).plan().is_none(),
                "{id} {lang}"
            );
        }
    }
}
