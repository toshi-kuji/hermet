//! Server Island "favorites in this statute": lists the current user's favorite articles on the statute's contents page.
use hermet::{context, Markup, Result, Url};

use crate::components::LinkRow;

struct List {
    rows: Markup,
}
hermet::template!(List, "components/my_favorites/list.html");

struct Note {
    text: &'static str,
}
hermet::template!(Note, "components/my_favorites/note.html");

pub async fn render(ctx: context::ServerIsland) -> Result<Markup> {
    let Some(s) = ctx.session() else {
        return Ok(Markup::of(&Note {
            text: "Log in to see your favorite articles here.",
        }));
    };
    let slug = ctx.params().require("slug")?;
    let nums = crate::api::favorites::nums(ctx.bindings(), &s.user.id, slug).await?;
    let titles = crate::laws::titles(ctx.shared(), slug, &nums).await?;
    if titles.is_empty() {
        return Ok(Markup::of(&Note {
            text: "No favorites in this statute yet.",
        }));
    }
    let rows = titles.into_iter().map(|t| LinkRow {
        url: Url::local(&format!("/law/{slug}/{}", t.num)).expect("a same-site path"),
        label: t.title,
        note: String::new(),
    });
    Ok(Markup::of(&List {
        rows: Markup::each(rows),
    }))
}
