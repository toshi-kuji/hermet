//! The pages of one tag (`/tags/{tag}`), as plain Rust (tested natively): which tags exist as URLs, how the page's query
//! (`?sort=…&page=…`) is read, and how the links between a tag's pages are built.
//!
//! The first page in the default order is the page itself, rendered by the Shared Renderer and cached. Any other order or page
//! is rendered by the Server Island from the query, in the same response; the cached HTML does not change.

use hermet::Url;

/// Articles per page (small, so the sample data has a second page)
pub const PAGE_SIZE: u32 = 2;
/// No page beyond this is looked up
pub const PAGE_MAX: u32 = 1000;

/// A tag as it appears in a URL: lowercase letters, digits and `-`, up to 32 characters. Anything else is not a tag (404),
/// so the tag can go into a `LIKE` pattern as it is.
pub fn valid_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= 32
        && tag
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

/// The `tags` column of an article: valid tags joined by commas, nothing else (`cache,purge`). Both readers take it
/// literally: the article page splits on commas, and the tag's page looks for `,tag,` with a case-sensitive match. So
/// what is written there goes through this function: each piece trimmed, kept only if it is a tag, once each.
pub fn canonical(input: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for piece in input.split(',').map(str::trim) {
        if valid_tag(piece) && !out.contains(&piece) {
            out.push(piece);
        }
    }
    out.join(",")
}

/// The tags in a `tags` column, read literally (no trimming): a piece that is not a tag is not one on any page
pub fn of_column(column: &str) -> impl Iterator<Item = &str> {
    column.split(',').filter(|t| valid_tag(t))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Newest,
    Oldest,
}

impl Sort {
    pub fn name(self) -> &'static str {
        match self {
            Sort::Newest => "newest",
            Sort::Oldest => "oldest",
        }
    }
}

/// What a tag's page shows: the order and the page number
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    pub sort: Sort,
    pub page: u32,
}

impl View {
    /// The page as the Shared Renderer renders it: newest first, page 1
    pub const DEFAULT: View = View {
        sort: Sort::Newest,
        page: 1,
    };

    /// From the query's values. A value that is missing or not understood is the default (never an error: the page opens).
    pub fn from_query(sort: Option<&str>, page: Option<&str>) -> View {
        let sort = if sort == Some("oldest") {
            Sort::Oldest
        } else {
            Sort::Newest
        };
        let page = page
            .and_then(|p| p.parse::<u32>().ok())
            .filter(|p| (1..=PAGE_MAX).contains(p))
            .unwrap_or(1);
        View { sort, page }
    }

    /// Whether this view links to a next page: there are more articles, and the next page is one the query accepts (a
    /// link to page `PAGE_MAX + 1` would be read as page 1).
    pub fn links_next(self, more: bool) -> bool {
        more && self.page < PAGE_MAX
    }

    /// The link to this view of the tag: the default view is the plain path (the cached page, with no Island work), and a
    /// default value is left out of the query.
    pub fn url(self, tag: &str) -> Url {
        let base = Url::local(&format!("/tags/{tag}")).expect("a same-site path");
        let page = self.page.to_string();
        let mut pairs: Vec<(&str, &str)> = Vec::new();
        if self.sort != Sort::Newest {
            pairs.push(("sort", self.sort.name()));
        }
        if self.page != 1 {
            pairs.push(("page", &page));
        }
        base.with_query(&pairs).expect("the path has no query")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_is_lowercase_letters_digits_and_hyphens() {
        assert!(valid_tag("cache") && valid_tag("d1") && valid_tag("get-api"));
        for bad in [
            "",
            "Cache",
            "a b",
            "100%",
            "a_b",
            "タグ",
            "a/b",
            &"x".repeat(33),
        ] {
            assert!(!valid_tag(bad), "{bad}");
        }
    }

    #[test]
    fn the_tags_column_is_written_in_one_form_and_read_literally() {
        assert_eq!(canonical("islands, cache,basics"), "islands,cache,basics");
        // Pieces that are not tags are left out, not repaired: inner spaces, capitals, empty pieces, repeats
        assert_eq!(
            canonical(" cache ,\tpurge\n, get api, Cache, , cache"),
            "cache,purge"
        );
        assert_eq!(canonical(""), "");
        assert_eq!(
            of_column("cache,purge").collect::<Vec<_>>(),
            ["cache", "purge"]
        );
        // Read literally: what canonical() would not have written is not a tag here either
        assert_eq!(
            of_column("cache, purge,Cache,get api").collect::<Vec<_>>(),
            ["cache"]
        );
    }

    #[test]
    fn the_query_is_read_with_defaults_for_what_is_not_understood() {
        assert_eq!(View::from_query(None, None), View::DEFAULT);
        assert_eq!(
            View::from_query(Some("oldest"), Some("2")),
            View {
                sort: Sort::Oldest,
                page: 2
            }
        );
        assert_eq!(View::from_query(Some("newest"), Some("1")), View::DEFAULT);
        for (sort, page) in [
            (Some("OLDEST"), Some("0")),
            (Some("<script>"), Some("-1")),
            (Some(""), Some("two")),
            (None, Some("1001")),
            (None, Some("99999999999")),
        ] {
            assert_eq!(
                View::from_query(sort, page),
                View::DEFAULT,
                "{sort:?} {page:?}"
            );
        }
        assert_eq!(View::from_query(None, Some("1000")).page, PAGE_MAX);
    }

    #[test]
    fn every_link_to_a_next_page_is_a_page_the_query_accepts() {
        let at = |page| View {
            sort: Sort::Newest,
            page,
        };
        assert!(at(1).links_next(true) && !at(1).links_next(false));
        assert!(at(PAGE_MAX - 1).links_next(true));
        // At the last page there is no Next, even with more articles: page PAGE_MAX + 1 is read as page 1
        assert!(!at(PAGE_MAX).links_next(true));
        let next = (PAGE_MAX + 1).to_string();
        assert_eq!(View::from_query(None, Some(&next)).page, 1);
    }

    #[test]
    fn links_leave_defaults_out_and_the_default_view_is_the_plain_path() {
        assert_eq!(View::DEFAULT.url("cache").as_str(), "/tags/cache");
        assert_eq!(
            View {
                sort: Sort::Oldest,
                page: 1
            }
            .url("cache")
            .as_str(),
            "/tags/cache?sort=oldest"
        );
        assert_eq!(
            View {
                sort: Sort::Newest,
                page: 2
            }
            .url("cache")
            .as_str(),
            "/tags/cache?page=2"
        );
        assert_eq!(
            View {
                sort: Sort::Oldest,
                page: 3
            }
            .url("get-api")
            .as_str(),
            "/tags/get-api?sort=oldest&page=3"
        );
    }
}
