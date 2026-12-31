//! The posts and their translations. A post is not in every language: `b` is in English only, `c` in Japanese only.

use hermet::Url;

use crate::lang::Lang;

pub struct Post {
    pub slug: &'static str,
    /// The title and the text in each language the post is written in
    pub texts: &'static [(Lang, &'static str, &'static str)],
}

pub const POSTS: &[Post] = &[
    Post {
        slug: "a",
        texts: &[
            (Lang::En, "Hello", "The first post, in both languages."),
            (
                Lang::Ja,
                "こんにちは",
                "最初の投稿です。両方の言語にあります。",
            ),
        ],
    },
    Post {
        slug: "b",
        texts: &[(
            Lang::En,
            "Only in English",
            "This post has no Japanese translation.",
        )],
    },
    Post {
        slug: "c",
        texts: &[(Lang::Ja, "日本語だけ", "この投稿には英語の訳がありません。")],
    },
];

/// The title and the text of the post `slug` in `lang`, if it is written in that language.
pub fn text(slug: &str, lang: Lang) -> Option<(&'static str, &'static str)> {
    let post = POSTS.iter().find(|post| post.slug == slug)?;
    post.texts
        .iter()
        .find(|(l, _, _)| *l == lang)
        .map(|(_, title, body)| (*title, *body))
}

/// The URL of the post `slug` in `lang` (`/ja/posts/a`), made from the declaration of the languages.
pub fn url(slug: &str, lang: Lang) -> Url {
    lang.url(&Lang::path(&format!("/posts/{slug}")).expect("a path without a language"))
}

/// The URLs to generate: each post in each language it is written in. A post with no translation is not listed in
/// that language, so its URL there is a 404, and its path without a language is never redirected there.
pub fn urls() -> Vec<String> {
    POSTS
        .iter()
        .flat_map(|post| {
            post.texts
                .iter()
                .map(|(lang, _, _)| url(post.slug, *lang).as_str().to_string())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_post_is_listed_in_its_languages() {
        assert_eq!(
            urls(),
            ["/en/posts/a", "/ja/posts/a", "/en/posts/b", "/ja/posts/c"]
        );
        assert!(text("b", Lang::Ja).is_none() && text("c", Lang::En).is_none());
    }
}
