//! Who may see which page (plan 7.3). It also runs outside Workers, so it is tested natively.
//!
//! - `User`: who the person is. Server Islands and form and API handlers use it to handle personal data
//! - `Member`: which member type the person is. The site defines and names the types. The Gate uses it only for `only_for` checks
//! - `Session`: these two together, for a logged-in person. The site's session.rs builds it from the cookie
//!
//! A page declares which member types may enter with `only_for`. There is one Shared Renderer (HTML), and it does not vary by member type.
//! The Gate decides whether to serve the page before it calls the Shared Renderer.

use crate::Url;

/// A logged-in person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: String,
}

/// A member type. The site defines and names it.
///
/// ```
/// const REGULAR: hermet::Member = hermet::Member::new("regular");
/// ```
///
/// The site's session.rs decides which session has which member type.
/// Names are `&'static str` only, so only types written in code can exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Member {
    name: &'static str,
}

impl Member {
    pub const fn new(name: &'static str) -> Self {
        Member { name }
    }

    pub fn name(self) -> &'static str {
        self.name
    }
}

/// A logged-in person: who (`user`), which member type (`member`), and small settings (`values`). Exactly one member type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub user: User,
    pub member: Member,
    /// Small settings decided by the site (D28). Kept here so that opening a page does not add database reads
    pub values: Vec<(String, String)>,
}

impl Session {
    /// A setting value.
    pub fn value(&self, key: &str) -> Option<&str> {
        self.values
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

/// Whether to serve the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Serve it
    Allow,
    /// Not logged in. 302 if there is a login page, otherwise 401
    Login,
    /// Logged in, but the member type is not allowed. 403
    Forbidden,
}

/// The `only_for` check. `None` is a page that declares nothing (served to everyone).
pub fn decide(only_for: Option<&[Member]>, member: Option<Member>) -> Access {
    match (only_for, member) {
        (None, _) => Access::Allow,
        (Some(_), None) => Access::Login,
        (Some(allowed), Some(m)) if allowed.contains(&m) => Access::Allow,
        (Some(_), Some(_)) => Access::Forbidden,
    }
}

/// Whether a path can be used for `App::guest_redirect`. On top of the `LocalUrl` checks, it must not contain a query or `#` (Hermet appends `?next=` later).
///
/// Nor a `.` or `..` segment, written out or as `%2E`: a browser resolves them, so the page a guest lands on would have
/// another path than the one written here, and the Gate compares the two (a login page with `only_for` is refused by
/// that comparison; with `/account/../login` it was not, and the guest was redirected without end. 2026-11-30).
pub fn login_path_ok(path: &str) -> bool {
    let dot_segment = path.split('/').any(|seg| {
        matches!(
            seg.to_ascii_lowercase().replace("%2e", ".").as_str(),
            "." | ".."
        )
    });
    crate::LocalUrl::new(path).is_some() && !path.contains(['?', '#']) && !dot_segment
}

/// Where to send the visitor for login. The original page (path and query) goes into `next`.
pub fn login_location(login: &Url, next: &str) -> String {
    let mut encoded = String::new();
    for b in next.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            encoded.push(b as char);
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    format!("{}?next={encoded}", login.as_str())
}

/// Why an `only_for` can let no one in, if it cannot: a mistake in the manifest, not a refusal of this visitor. Pages,
/// forms and APIs all answer 500 with this in the log (2026-11-28).
/// - an empty list: no member type is allowed
/// - no `App::sessions`: every request is a guest
/// - none of the listed member types is in `Sessions::members`: no session can have one of them
///
/// `session_members`: the list given to `Sessions::members`, or `None` without `App::sessions`.
pub fn only_for_mistake(
    only_for: Option<&[Member]>,
    session_members: Option<&[Member]>,
) -> Option<&'static str> {
    let list = only_for?;
    if list.is_empty() {
        return Some("its list of member types is empty");
    }
    let Some(known) = session_members else {
        return Some("the manifest has no App::sessions");
    };
    if !list.iter().any(|m| known.contains(m)) {
        return Some("none of its member types is in Sessions::members");
    }
    None
}

/// The page a form was sent from, as the request's Referer says it: its path and query, when the Referer is this
/// site's (pages are served with `strict-origin-when-cross-origin`, so a form of this site carries it) and a path the
/// login handler would take as `next` (LocalUrl). `None` when the Referer does not say it:
///
/// - there is none, or it is another site's;
/// - it is the form's own address and no page answers there (`page_at_form` is false). The page a form shows again
///   for refused input is the answer to the POST, so the browser shows it at the form's address, and the next
///   submission from it carries that address: it names a place that answers 405 to a GET, not a page.
pub fn form_sent_from<'a>(
    referer: Option<&'a str>,
    self_origin: &str,
    form_path: &str,
    page_at_form: bool,
) -> Option<&'a str> {
    referer
        .and_then(|r| r.strip_prefix(self_origin))
        // The Referer is a URL as a browser has it, and next a path of the site
        .and_then(|rest| rest.strip_prefix(crate::__base_path()))
        .map(|rest| rest.split('#').next().unwrap_or(""))
        .filter(|path| crate::LocalUrl::new(path).is_some())
        .filter(|path| page_at_form || crate::page_path(path) != form_path)
}

/// Where a guest who sent an `only_for` form goes back to after logging in, from the Referer alone: the page the form
/// was sent from, or `/`. The Gate also leaves out a Referer that is the form's own address with no page there
/// ([`form_sent_from`]).
pub fn form_login_next(referer: Option<&str>, self_origin: &str) -> String {
    form_sent_from(referer, self_origin, "", true)
        .unwrap_or("/")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_a_form_was_sent_from_is_a_path_of_the_site() {
        crate::with_base_path("/blog", || {
            let from = |referer| form_login_next(Some(referer), "https://example.com");
            assert_eq!(from("https://example.com/blog/blog/a?b=1#c"), "/blog/a?b=1");
            assert_eq!(from("https://example.com/blog/"), "/");
            // Pages of the site around it
            assert_eq!(from("https://example.com/cart"), "/");
            assert_eq!(from("https://example.com/blogger/a"), "/");
        });
    }

    #[test]
    fn an_only_for_that_lets_no_one_in_is_a_mistake() {
        assert_eq!(
            only_for_mistake(None, None),
            None,
            "no only_for: nothing to check, with or without sessions"
        );
        assert_eq!(only_for_mistake(None, Some(&[A])), None);
        assert_eq!(only_for_mistake(Some(&[A]), Some(&[A, B])), None);
        assert_eq!(
            only_for_mistake(Some(&[A, B]), Some(&[B])),
            None,
            "one known member type is enough"
        );
        assert!(only_for_mistake(Some(&[A]), None)
            .unwrap()
            .contains("App::sessions"));
        assert!(only_for_mistake(Some(&[A]), Some(&[B]))
            .unwrap()
            .contains("Sessions::members"));
        assert!(only_for_mistake(Some(&[A]), Some(&[]))
            .unwrap()
            .contains("Sessions::members"));
        assert!(only_for_mistake(Some(&[]), Some(&[A]))
            .unwrap()
            .contains("empty"));
        // Both wrong: the empty list is named (it is wrong whatever else is declared)
        assert!(only_for_mistake(Some(&[]), None).unwrap().contains("empty"));
    }

    #[test]
    fn a_guest_goes_back_to_the_page_the_form_was_on() {
        let origin = "https://site.example";
        assert_eq!(
            form_login_next(Some("https://site.example/review?x=1"), origin),
            "/review?x=1"
        );
        assert_eq!(
            form_login_next(Some("https://site.example/posts/new#top"), origin),
            "/posts/new"
        );
        assert_eq!(form_login_next(Some("https://site.example/"), origin), "/");
        // No Referer, another site, a look-alike host, or a path that would leave the site: the top page
        assert_eq!(form_login_next(None, origin), "/");
        assert_eq!(
            form_login_next(Some("https://other.example/review"), origin),
            "/"
        );
        assert_eq!(
            form_login_next(Some("https://site.example.evil.test/review"), origin),
            "/"
        );
        assert_eq!(
            form_login_next(Some("https://site.example//evil.test"), origin),
            "/"
        );
        assert_eq!(form_login_next(Some("https://site.example"), origin), "/");
        // What LocalUrl refuses (a backslash, a space, a control character) is not passed on
        assert_eq!(
            form_login_next(Some("https://site.example/\\evil.test"), origin),
            "/"
        );
        assert_eq!(
            form_login_next(Some("https://site.example/a b"), origin),
            "/"
        );
        assert_eq!(
            form_login_next(Some("https://site.example/a\tb"), origin),
            "/"
        );
    }

    const A: Member = Member::new("a");
    const B: Member = Member::new("b");

    #[test]
    fn decide_table() {
        // (only_for, session member type, result)
        let cases: &[(Option<&[Member]>, Option<Member>, Access)] = &[
            (None, None, Access::Allow),
            (None, Some(A), Access::Allow),
            (Some(&[A]), None, Access::Login),
            (Some(&[A]), Some(A), Access::Allow),
            (Some(&[A]), Some(B), Access::Forbidden),
            (Some(&[A, B]), Some(B), Access::Allow),
            (Some(&[]), Some(A), Access::Forbidden),
            (Some(&[]), None, Access::Login),
        ];
        for &(only_for, member, want) in cases {
            assert_eq!(decide(only_for, member), want, "{only_for:?} {member:?}");
        }
        assert_eq!(A.name(), "a");
        assert_ne!(A, B);
    }

    #[test]
    fn login_path_is_plain_local_path() {
        for ok in ["/login", "/", "/members/login"] {
            assert!(login_path_ok(ok), "{ok}");
        }
        for bad in [
            "/login?x=1",
            "/login#a",
            "login",
            "//evil.example",
            "/\\evil",
            "https://evil.example/login",
            "/ログイン",
            "/a b",
            "",
            "/account/../login",
            "/./login",
            "/login/..",
            "/a/%2e%2e/login",
            "/a/%2E/login",
        ] {
            assert!(!login_path_ok(bad), "{bad:?}");
        }
    }

    #[test]
    fn login_location_encodes_next() {
        let login = Url::local("/login").unwrap();
        assert_eq!(login_location(&login, "/members"), "/login?next=/members");
        assert_eq!(
            login_location(&login, "/b-only/1?x=1&y=あ"),
            "/login?next=/b-only/1%3Fx%3D1%26y%3D%E3%81%82"
        );
    }
}
