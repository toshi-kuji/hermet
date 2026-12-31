//! Public text (plan 12.1, D32 stage 2): `/robots.txt` and `/sitemap.xml`. Both are cached by the Shared Renderer.
use hermet::{context, escape_text, Result, Text};
use serde::Deserialize;

use crate::laws;

/// The site's URL. The sitemap and robots.txt contain URLs that include the host.
/// Hermet does not pass the request's host to handlers (the Shared Renderer cache does not distinguish hosts, so if the content
/// changed with the Host header, URLs of another host could stay in the cache). So the site keeps its own URL.
pub const SITE_URL: &str = "https://hermet-law.zushi323.workers.dev";

/// `/robots.txt`. Deployed together with the code, so it is cached until the next deploy.
pub async fn robots(_ctx: context::BundledApiGet) -> Result<Option<Text>> {
    Ok(Some(Text::plain(format!(
        "User-agent: *\nAllow: /\nDisallow: /login\nDisallow: /api/\nDisallow: /checks/\nDisallow: /webhooks/\n\nSitemap: {SITE_URL}/sitemap.xml\n"
    ))))
}

#[derive(Deserialize)]
struct ArticleRef {
    slug: String,
    num: String,
}

/// `/sitemap.xml`. Built from D1: the list of statutes, each statute's contents page, and the articles.
pub async fn sitemap(ctx: context::SharedApiGet) -> Result<Option<Text>> {
    let shared = ctx.shared();
    let laws = laws::all(shared).await?;
    let articles: Vec<ArticleRef> = shared
        .all(
            laws::DB,
            "SELECT slug, num FROM articles ORDER BY slug, seq",
            &[],
        )
        .await?;
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n");
    let mut url = |path: &str| {
        xml.push_str("<url><loc>");
        escape_text(&format!("{SITE_URL}{path}"), &mut xml);
        xml.push_str("</loc></url>\n");
    };
    url("/laws");
    for law in &laws {
        url(&format!("/law/{}", law.slug));
    }
    for a in &articles {
        url(&format!("/law/{}/{}", a.slug, a.num));
    }
    xml.push_str("</urlset>\n");
    Ok(Some(Text::xml(xml)))
}

/// An XML document for checks (tests/text.cjs). It deliberately contains a <script> in the XHTML namespace.
/// When opened directly in a browser, the CSP Hermet adds (default-src 'none'; sandbox) must keep it from running.
pub async fn xml_script_check(_ctx: context::BundledApiGet) -> Result<Option<Text>> {
    Ok(Some(Text::xml(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<check xmlns=\"urn:hermet:check\">\n<script xmlns=\"http://www.w3.org/1999/xhtml\">document.documentElement.setAttribute(\"data-ran\", \"1\");</script>\n</check>\n",
    )))
}

/// Public text for checks (tests/text.cjs): `/checks/{name}`. Fixed paths at the same depth
/// (the page `/checks/route-page`, and `/checks/xml-script.xml`) win regardless of registration order.
pub async fn route_check(ctx: context::BundledApiGet) -> Result<Option<Text>> {
    Ok(Some(Text::plain(format!(
        "checks/{{name}}: {}\n",
        ctx.params().require("name")?
    ))))
}
