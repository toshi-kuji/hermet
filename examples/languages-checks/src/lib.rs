//! A test site, not a sample (Issue #302, part 5): the cache and the purges of a page in languages, checked on
//! `hermet dev` by `tests/local.py`. The sample of a site in languages is `examples/languages`.
//!
//! A note's text is in KV, one key per language (`<id>:<tag>`), so that a write changes the text without a deploy and
//! a cached copy shows the text it was rendered with:
//! - `/en/checks/notes/{id}`, `/ja/checks/notes/{id}`: the note in the language of the page, cached in each language
//!   with one policy for all; a 404 while it has no text in that language, cached as one;
//! - `/en/checks/kept/{id}`, `/ja/checks/kept/{id}`: the same, kept across deploys;
//! - `/checks/plain/{id}`: at its path only (`.unlocalized()`), one entry in the cache (`<id>:plain`).
//!
//! `GET /checks/up` answers once the site is up (the probe of `scripts/with-hermet-dev.sh`), at its path only, as an API is.
//!
//! The form (`POST /checks/notes`) and the queue's consumer (`TRANSLATED`) write a text and purge the note's pages in
//! that language alone (a translation changed), in every language (a translation added, with `Lang::purges`), or not
//! at all (so that a test can see a cached copy keep the text it had).

use hermet::{context, App, Cache, Deps, Form, FormData, LocalUrl, Page, Purge, PurgeOutcome, QueueDeps, Redirect, Reject, Result, Retry, Session, Url};
use serde::Deserialize;

/// The typed names of cloudflare.rs (`NOTES: hermet::Kv`, `TRANSLATED: hermet::Consumer`)
pub mod bindings {
    hermet::bindings!();
}

use bindings::{NOTES, TRANSLATED};

/// The site's languages: a prefix on each (`/en/…`, `/ja/…`)
#[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
#[locale(prefix = "all")]
pub enum Lang {
    #[locale(default)]
    En,
    Ja,
}

pub fn app() -> App<Lang> {
    App::new(hermet::generated!())
        .locales()
        .shared_kv(NOTES)
        // One cache policy for every language; one entry per language
        .page(Page::at("/checks/notes/{id}", note).cache(Cache::Ttl(3600)))
        .page(Page::at("/checks/kept/{id}", note).cache(Cache::Ttl(3600)).keep_across_deploys(1))
        .page(Page::at("/checks/plain/{id}", plain).cache(Cache::Ttl(3600)).unlocalized())
        .form(Form::at("/checks/notes", write))
        .consumer(TRANSLATED, translated)
        .api(hermet::Api::get("/checks/up", up))
}

async fn up(_deps: hermet::GetDeps, _session: Option<Session>, _query: hermet::Query) -> std::result::Result<&'static str, Reject> {
    Ok("up")
}

/// A note in one language
pub struct Note {
    text: String,
}
hermet::template!(Note, "pages/note.html");

/// The note in the language of the page; a 404 while it has no text there
async fn note(ctx: context::Page<Lang>) -> Result<Option<Note>> {
    let key = format!("{}:{}", ctx.params().require("id")?, ctx.locale().tag());
    Ok(ctx.shared().kv_text(NOTES, &key).await?.map(|text| Note { text }))
}

/// At its path only
async fn plain(ctx: context::Page<Lang>) -> Result<Option<Note>> {
    let key = format!("{}:plain", ctx.params().require("id")?);
    Ok(ctx.shared().kv_text(NOTES, &key).await?.map(|text| Note { text }))
}

/// Which pages a write purges
#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Purged {
    /// The note's pages in the language written: one translation changed
    One,
    /// The note's pages in every language: a translation added, which each language's copy may link to, and the 404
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
                _ => vec![Purge::Page(Url::local(&format!("/checks/plain/{}", self.id))?)],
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
async fn write(deps: Deps, _session: Option<Session>, form: FormData) -> std::result::Result<Redirect, Reject> {
    let purge = match form.get("purge") {
        Some("one") => Purged::One,
        Some("every") => Purged::Every,
        Some("none") => Purged::None,
        _ => return Err(Reject::BadRequest),
    };
    let field = |name| form.get(name).unwrap_or_default().to_string();
    let translation = Translation { id: field("id"), lang: field("lang"), text: field("text"), purge };
    let (key, purges) = translation.plan().ok_or(Reject::BadRequest)?;
    put(&deps.bindings().kv(NOTES)?, &key, &translation.text).await?;
    match deps.purge(&purges).await? {
        PurgeOutcome::Done => {}
        // Not purged now: the checks are to see that it was, so the answer says it
        other => return Err(Reject::Internal(worker::Error::RustError(format!("the purge was not done: {other:?}")))),
    }
    Ok(Redirect::to(LocalUrl::new("/checks/up").ok_or(Reject::BadRequest)?))
}

/// The consumer of the queue TRANSLATED: the same as the form, for a translation that arrives by a queue
async fn translated(translation: Translation, deps: QueueDeps) -> std::result::Result<(), Retry> {
    let (key, purges) = translation.plan().ok_or_else(|| Retry::because("a translation of an id or a language the site does not have"))?;
    put(&deps.bindings().kv(NOTES)?, &key, &translation.text).await?;
    match deps.purge(&purges).await? {
        PurgeOutcome::Done => Ok(()),
        other => Err(Retry::because(format!("the purge was not done: {other:?}"))),
    }
}

async fn put(kv: &worker::kv::KvStore, key: &str, text: &str) -> Result<()> {
    kv.put(key, text)?.execute().await?;
    Ok(())
}

#[cfg(target_arch = "wasm32")]
mod worker_entry {
    use worker::*;

    /// Gate: cache disabled. Calls the Renderer for a page
    #[event(fetch)]
    async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::gate(hermet::cached_app!(crate::app), req, env, ctx).await
    }

    /// Renderer: cache enabled (hermet dev's stand-in here)
    #[event(fetch, entrypoint = "Renderer")]
    async fn renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::renderer(hermet::cached_app!(crate::app), req, env, ctx).await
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
        Translation { id: id.into(), lang: lang.into(), text: "text".into(), purge }
    }

    fn pages(purges: &[Purge]) -> Vec<&str> {
        purges.iter().map(|p| if let Purge::Page(url) = p { url.as_str() } else { "" }).collect()
    }

    #[test]
    fn a_write_purges_the_pages_of_its_language_or_of_every_language() {
        let (key, purges) = translation("1", "ja", Purged::One).plan().unwrap();
        assert_eq!((key.as_str(), pages(&purges)), ("1:ja", vec!["/ja/checks/notes/1", "/ja/checks/kept/1"]));
        let (_, purges) = translation("1", "ja", Purged::Every).plan().unwrap();
        assert_eq!(pages(&purges), ["/en/checks/notes/1", "/ja/checks/notes/1", "/en/checks/kept/1", "/ja/checks/kept/1"]);
        assert!(translation("1", "en", Purged::None).plan().unwrap().1.is_empty());
        let (key, purges) = translation("1", "plain", Purged::One).plan().unwrap();
        assert_eq!((key.as_str(), pages(&purges)), ("1:plain", vec!["/checks/plain/1"]));
        // What the site does not have
        for (id, lang) in [("", "en"), ("a/b", "en"), ("1", "fr")] {
            assert!(translation(id, lang, Purged::One).plan().is_none(), "{id} {lang}");
        }
    }
}
