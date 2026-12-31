//! Redirects based on user settings, before the cache (plan 5.7, D30). It also runs outside Workers, so it is tested natively.
//!
//! When a page declaration has `.redirect_with(f)`, the Gate calls `f` before it calls the Shared Renderer.
//! `f` receives only `Option<&Session>` and the path values, not `Deps`.
//! Settings are kept in the session so that opening a page does not read the database (D28).
//! It can only return "continue" or "302 to the same site"; it cannot return a body.

use crate::normalize_path;

/// What a `redirect_with` function returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Go {
    /// Serve this page as is
    Stay,
    /// 302 to a same-site path (starts with `/`; a query is allowed)
    To(String),
}

impl Go {
    /// Redirect to a same-site path. An invalid path (`//host`, a path that is not normalized, etc.) is logged and ignored by the Gate.
    pub fn to(path: impl Into<String>) -> Go {
        Go::To(path.into())
    }
}

/// The maximum number of hops to follow. Beyond this, it is treated as a loop.
pub const REDIRECT_MAX_HOPS: usize = 4;

/// The result of what the Gate followed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolved {
    /// No redirect. Serve this page
    Stay,
    /// Return one 302 to here
    To(String),
    /// Came back to a path already visited, or exceeded the hop limit. Serve this page without redirecting (logged)
    Loop(Vec<String>),
    /// The function returned an invalid destination. Serve this page without redirecting (logged)
    Invalid(String),
}

/// The path part of a destination (before the query and `#`). `None` unless it is in the form the Gate routes on (normalized, no trailing `/`).
fn route_path(to: &str) -> Option<&str> {
    // The same LocalUrl check as Redirect::to (printable ASCII only. Aligned on 2026-11-20 after review)
    crate::LocalUrl::new(to)?;
    let path = to.split(['?', '#']).next().unwrap_or("");
    let trailing = path.len() > 1 && path.ends_with('/');
    (normalize_path(path) == path && !trailing).then_some(path)
}

/// Decides where to redirect when the function of the `start` page returns `first`.
///
/// If the destination page also has `redirect_with`, it is called right there with `next(path)`, with the same session.
/// The function's inputs (the session and the path values) are the same, so the answer is the same, and the result matches what the browser would actually follow.
/// `next` returns `Go::Stay` when the destination has no page, cannot be entered (only_for), or has no `redirect_with`.
pub fn resolve(start: &str, first: Go, mut next: impl FnMut(&str) -> Go) -> Resolved {
    let mut visited = vec![start.to_string()];
    let mut go = first;
    let mut last: Option<String> = None;
    for _ in 0..REDIRECT_MAX_HOPS {
        let to = match go {
            Go::Stay => return last.map_or(Resolved::Stay, Resolved::To),
            Go::To(to) => to,
        };
        let Some(path) = route_path(&to) else {
            return Resolved::Invalid(to);
        };
        let path = path.to_string();
        if visited.contains(&path) {
            visited.push(path);
            return Resolved::Loop(visited);
        }
        visited.push(path.clone());
        go = next(&path);
        last = Some(to);
    }
    match go {
        Go::Stay => last.map_or(Resolved::Stay, Resolved::To),
        Go::To(to) => {
            visited.push(to);
            Resolved::Loop(visited)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table<'a>(routes: &'a [(&'a str, &'a str)]) -> impl FnMut(&str) -> Go + 'a {
        move |path| {
            routes
                .iter()
                .find(|(from, _)| *from == path)
                .map_or(Go::Stay, |(_, to)| Go::to(*to))
        }
    }

    #[test]
    fn stay_and_one_hop() {
        assert_eq!(resolve("/a", Go::Stay, table(&[])), Resolved::Stay);
        assert_eq!(
            resolve("/a", Go::to("/b"), table(&[])),
            Resolved::To("/b".into())
        );
        // The destination may include a query. Routing looks only at the path
        assert_eq!(
            resolve("/a", Go::to("/b?x=1"), table(&[])),
            Resolved::To("/b?x=1".into())
        );
    }

    #[test]
    fn follows_chain_to_the_end() {
        // /a → /b → /c. A single 302 to the final destination
        assert_eq!(
            resolve("/a", Go::to("/b"), table(&[("/b", "/c")])),
            Resolved::To("/c".into())
        );
        assert_eq!(
            resolve(
                "/a",
                Go::to("/b"),
                table(&[("/b", "/c"), ("/c", "/d"), ("/d", "/e")])
            ),
            Resolved::To("/e".into())
        );
    }

    #[test]
    fn loops_stay() {
        // Itself
        assert!(matches!(
            resolve("/a", Go::to("/a"), table(&[])),
            Resolved::Loop(_)
        ));
        // Differing only in the query is still a loop, because the function does not see the query
        assert!(matches!(
            resolve("/a", Go::to("/a?x=1"), table(&[])),
            Resolved::Loop(_)
        ));
        // A → B → A
        assert_eq!(
            resolve("/a", Go::to("/b"), table(&[("/b", "/a")])),
            Resolved::Loop(vec!["/a".into(), "/b".into(), "/a".into()])
        );
        // A → B → C → B
        assert!(matches!(
            resolve("/a", Go::to("/b"), table(&[("/b", "/c"), ("/c", "/b")])),
            Resolved::Loop(_)
        ));
        // Exceeds the hop limit (/a → /b → /c → /d → /e → /f)
        let long = [("/b", "/c"), ("/c", "/d"), ("/d", "/e"), ("/e", "/f")];
        assert!(matches!(
            resolve("/a", Go::to("/b"), table(&long)),
            Resolved::Loop(_)
        ));
    }

    #[test]
    fn invalid_targets_stay() {
        for bad in [
            "https://evil.example/",
            "//evil.example",
            "/\\evil",
            "b",
            "",
            "/products/",
            "/a%2fb",
            "/x\n",
            "/日本",
            "/a b",
        ] {
            assert_eq!(
                resolve("/a", Go::to(bad), table(&[])),
                Resolved::Invalid(bad.into()),
                "{bad:?}"
            );
        }
        // An invalid destination at an intermediate hop also means no redirect
        assert_eq!(
            resolve("/a", Go::to("/b"), table(&[("/b", "//evil")])),
            Resolved::Invalid("//evil".into())
        );
    }
}
