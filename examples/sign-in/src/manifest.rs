//! The manifest: the top page, the sign-in flow (two pages and the form behind each), the page for members and the form
//! that signs out.

use hermet::{App, EmailSignIn, Form, Limit, Page, Sessions};

use crate::{
    bindings::{BRAKE, DB, MAIL, SESSIONS},
    members::{self, MEMBER},
    pages,
};

pub fn app() -> App {
    App::new(hermet::generated!())
        .sessions(Sessions::kv(SESSIONS).ttl_days(30).members([MEMBER]))
        // A guest who opens a page for members is sent here, with the page in ?next=
        .login("/signin")
        // The pages show the same HTML to everyone, so they stay cached until the next deploy
        .page(Page::at("/", pages::home::load).until_deploy())
        // Signing in with a code sent by email: a set of routes. The site gives the two pages (GET /signin and
        // GET /signin/code) with the page shown again for input that is not accepted, the email's text, and who an
        // address is. Hermet adds the form behind each page (POST /signin, POST /signin/code) and runs them: the
        // request and its code in D1, the email, the count of wrong codes, the session
        .sign_in(
            EmailSignIn::new(DB, MAIL)
                .secret("SIGN_IN_KEY")
                .from_var("SIGN_IN_FROM")
                .ask(Page::at("/signin", pages::signin::load).until_deploy(), pages::signin::refused)
                .code(Page::at("/signin/code", pages::code::load).until_deploy(), pages::code::refused)
                .message(members::message)
                .member(members::of)
                .then("/account")
                // Per client: a client that floods a form gets 429 before the body is read and before D1 is asked
                .limit(Limit::brake(BRAKE).per_client()),
        )
        // For members only. Who is signed in is shown by a Server Island, per request
        .page(Page::at("/account", pages::account::load).until_deploy().only_for([MEMBER]))
        .form(Form::at("/signout", members::sign_out))
}
