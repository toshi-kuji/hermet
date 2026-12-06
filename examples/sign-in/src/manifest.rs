//! The manifest: four pages, the sign-in flow and the form that signs out.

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
        .page(Page::at("/signin", pages::signin::load).until_deploy())
        .page(Page::at("/signin/code", pages::code::load).until_deploy())
        // For members only. Who is signed in is shown by a Server Island, per request
        .page(Page::at("/account", pages::account::load).until_deploy().only_for([MEMBER]))
        // Signing in with a code sent by email. Hermet adds the two forms (POST /signin, POST /signin/code) and runs
        // them: the request and its code in D1, the email, the count of wrong codes, the session. The site gives the
        // pages shown again for input that is not accepted, the email's text, and who an address is
        .sign_in(
            EmailSignIn::new(DB, MAIL)
                .secret("SIGN_IN_KEY")
                .from_var("SIGN_IN_FROM")
                .ask_at("/signin", pages::signin::refused)
                .code_at("/signin/code", pages::code::refused)
                .message(members::message)
                .member(members::of)
                .then("/account")
                // Per client: a client that floods a form gets 429 before the body is read and before D1 is asked
                .limit(Limit::brake(BRAKE).per_client()),
        )
        .form(Form::at("/signout", members::sign_out))
}
