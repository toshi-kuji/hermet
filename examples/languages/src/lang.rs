//! The site's languages, declared once. Every language has a prefix (`/en/…`, `/ja/…`): a path without one (`/`,
//! `/posts/a`) is redirected to the visitor's language among those the page is in.

#[derive(Debug, Clone, Copy, PartialEq, Eq, hermet::Locale)]
#[locale(prefix = "all")]
pub enum Lang {
    #[locale(default)]
    En,
    Ja,
}
