## Appendix M — A bookstore in two languages

What happens if you publish your opening hours in English today and finish the Japanese translation tomorrow? Let’s build the site twice and compare the pages. You can try this after Chapter 9. Keep your bookstore project as it is.

### Start with two Markdown pages

Stop any running server. From the `bookshop` directory you made in Chapter 2, run the following commands. The `docs` template gives us two articles and a working build.

```sh
hermet new shelfdocs --template docs --hermet-path ./hermet
cd shelfdocs
mkdir content/en
mkdir content/ja
mv content/index.md content/en/index.md
mv content/about.md content/en/about.md
```

In `Cargo.toml`, find the `hermet` line under `[dependencies]`. Change only `features = ["markdown"]` to `features = ["markdown", "locales"]`. Keep the path. This enables the language tools. The site declares the languages it uses in `src/manifest.rs`. Replace that file with the following code.

```rust
use hermet::App;

#[derive(Clone, Copy, Debug, PartialEq, Eq, hermet::Locale)]
pub enum Lang {
    #[locale(default)]
    En,
    Ja,
}

pub fn app() -> App<Lang> {
    App::new(hermet::generated!())
        .locales()
        .markdown(hermet::markdown!("content").at("/"), hermet::markdown::page)
}
```

The default language is English. With this declaration the English pages keep their original URLs. Japanese pages start with `/ja/`. Use the exact language tags for the folder names. Each pair of files with the same path inside those folders represents one article.

Replace the two English files and create the Japanese home page. Type the headings and links as shown.

**`content/en/index.md`**

```markdown
+++
title = "Hidamari Books"
description = "Our book of the month"
order = 1
+++

# Hidamari Books

Our book of the month is *A Walk Under the Stars*.

[About the shop](about.md)
```

**`content/en/about.md`**

```markdown
+++
title = "About the shop"
description = "Opening hours at Hidamari Books"
order = 2
+++

# About the shop

We open at 10 a.m. every day.
```

**`content/ja/index.md`**

```markdown
+++
title = "ひだまり書店"
description = "今月の一冊を紹介します"
order = 1
+++

# ひだまり書店

今月の一冊は『星空の散歩』です。
```

### Build before the translation is ready

```sh
hermet check --full
hermet build
```

Look for `rendered 3 page(s)` and a warning naming `content/ja` and `about.md`. Compare the files under `.hermet/public/` with the table.

| File | URL | First build |
|---|---|---|
| `en/index.md` | `/` | English home |
| `en/about.md` | `/about/` | Opening hours |
| `ja/index.md` | `/ja/` | Japanese home |
| `ja/about.md` | `/ja/about/` | Missing (404) |

Hermet only publishes articles you write. It leaves the missing page out of the Japanese navigation. If you add the relative link `[お店について](about.md)` now, the build will fail because it looks for that file in `ja/`. Add the page first.

**`content/ja/about.md`**

```markdown
+++
title = "お店について"
description = "ひだまり書店の営業時間"
order = 2
+++

# お店について

毎朝10時に開店します。
```

Leave a blank line at the end of `content/ja/index.md` and add the link.

```markdown
[お店について](about.md)
```

```sh
hermet build
hermet dev
```

This time look for four pages. Open `/ja/` at the address printed after `Ready:` and follow the link. You should see `/ja/about/` and the opening time in Japanese. View the source and find `lang="ja"` and `dir="ltr"` on the `html` element. Try the English link from `/` too. Stop the server with **Ctrl+C**.

If every article must be available in every language before publication, add `.require_all_languages()` immediately after `.at("/")`. A missing translation or one still marked as a draft now stops the build.

### Who writes “Next article”?

The standard page chooses the articles in the current language. Its navigation labels, including “Next”, are in English. For your own labels, use a page function like the one in [`examples/markdown/src/pages/doc.rs`](../../../../examples/markdown/src/pages/doc.rs) in the Hermet checkout. Give its argument the type `&MarkdownPage<Lang>`. Inside that function you can choose the text yourself.

```rust
let next_label = match page.locale() {
    Lang::En => "Next article",
    Lang::Ja => "次の記事",
};
```

Pass `next_label` to your HTML template as a field. Show it with a link only when `page.next()` returns an article. For a language switch, `page.url_in(Lang::Ja)` gives the Japanese URL or `None` if the translation is missing. Try predicting its result for the opening hours on each build.

### When you add a form or a members’ page

You can come back to this section after Chapters 14 and 25. Open [`examples/languages-checks/src/pages/contact.html`](../../../../examples/languages-checks/src/pages/contact.html) and [`examples/languages-checks/src/lib.rs`](../../../../examples/languages-checks/src/lib.rs) in your Hermet checkout. Follow a Japanese message from the contact form to the page that shows an input error.

1. Find `{hermet:lang-field}` inside the POST form. It writes one hidden field, `hermet-lang`. For this page the value is `ja`.
2. Look for `.form(Form::at("/checks/contact", send))` and the handler named `send`. If the field is missing, empty, repeated, or names an undeclared language, Hermet returns 400 before calling the handler. A visitor can change the field to another declared language. Use it for display only. Check membership and permissions separately.
3. Find `state.worded(wording(ctx.locale()))`. The site supplies the words for each error. With `ctx.invalid_page`, the visitor sees the form again in that language, with status 422.

Now search the same Rust file for `.with_locale::<Lang>()`. The email login uses the language of the address form for the email. If login began on a members’ page, a validated `next` takes the reader back to that page, even if the language of the code form changed.

**Does reading one translation put the other in the cache?** For a page rendered on demand, each language has its own URL. Reading the English version alone leaves the Japanese version unrequested. `Lang::purges(&path)` lets you ask to remove the cached copies across languages. The Markdown pages you made here are static files. To update them, edit the article and rebuild, then deploy the new files when you’re ready to publish.
