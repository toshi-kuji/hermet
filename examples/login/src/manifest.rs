//! The manifest: the top page, the login flow (two pages and the form behind each), the page for members and the form
//! that logs out.

use hermet::{App, EmailLogin, Form, Limit, Page, Per, Sessions};

use crate::{
    bindings::{BRAKE, DB, MAIL, SESSIONS},
    members::{self, MEMBER},
    pages,
};

pub fn app() -> App {
    App::new(hermet::generated!())
        .sessions(Sessions::kv(SESSIONS).ttl_days(30).members([MEMBER]))
        // A guest who opens a page for members is sent here, with the page in ?next=
        .guest_redirect("/login")
        // The pages show the same HTML to everyone, so they stay cached until the next deploy
        .page(Page::at("/", pages::home::load).until_deploy())
        // Logging in with a code sent by email: a set of routes. The site gives the two pages (GET /login and
        // GET /login/code) with the page shown again for input that is not accepted, the email's text, and who an
        // address is. Hermet adds the form behind each page (POST /login, POST /login/code) and runs them: the
        // request and its code in D1, the email, the count of wrong codes, the session
        .email_login(
            EmailLogin::new(DB, MAIL)
                .secret("LOGIN_KEY")
                .from_var("LOGIN_FROM")
                .ask(
                    Page::at("/login", pages::login::load).until_deploy(),
                    pages::login::refused,
                )
                .code(
                    Page::at("/login/code", pages::code::load).until_deploy(),
                    pages::code::refused,
                )
                .message(members::message)
                .member(members::of)
                .then("/account")
                .send_limits(20, 30)
                // Per client: a client that floods a form gets 429 before the body is read and before D1 is asked
                .limit(Limit::brake(BRAKE).per_client())
                // Count the two forms separately. Asking for codes across many addresses uses one
                // hourly allowance and leaves the code verification allowance available.
                .limit(Limit::exact(DB, 30, Per::Hour).per_client()),
        )
        // For members only. Who is logged in is shown by a Server Island, per request
        .page(
            Page::at("/account", pages::account::load)
                .until_deploy()
                .only_for([MEMBER]),
        )
        .form(Form::at("/logout", members::logout))
}
