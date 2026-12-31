//! The member type, the email that carries a code, and who an address is.

use hermet::{LoginCode, LoginMessage, Member};

/// Someone who logged in. The site has one member type
pub const MEMBER: Member = Member::new("member");

/// The session value that holds the address, shown on the account page
pub const ADDRESS: &str = "address";

/// The email that carries the code: plain text, with the code on a line of its own.
pub fn message(code: &LoginCode) -> LoginMessage {
    LoginMessage::new(
        "Your login code",
        format!(
            "Your code to log in to the Hermet login sample:\n\n{}\n\nIt can be used once, for {} minutes. If you did not ask for it, ignore this email: nobody can log in without the code.\n",
            code.digits(),
            code.minutes()
        ),
    )
}

/// Who an address is, asked once the code sent to it was typed. Anyone may join: an address that is new gets a member
/// row, and one that came before gets its own row back. One statement does both, so two logins of a new address at
/// once make one member.
#[cfg(target_arch = "wasm32")]
pub async fn of(deps: hermet::Deps, address: String) -> Result<hermet::LoggedIn, hermet::Reject> {
    use hermet::{LoggedIn, Reject, User};
    use worker::wasm_bindgen::JsValue;

    #[derive(serde::Deserialize)]
    struct Row {
        id: u32,
    }
    let now = (worker::Date::now().as_millis() / 1000) as f64;
    let row: Option<Row> = deps
        .bindings()
        .d1(crate::bindings::DB)?
        .prepare("INSERT INTO members (address, joined) VALUES (?1, ?2) ON CONFLICT (address) DO UPDATE SET address = excluded.address RETURNING id")
        .bind(&[JsValue::from(address.as_str()), JsValue::from(now)])?
        .first(None)
        .await?;
    let row = row.ok_or_else(|| {
        Reject::Internal(worker::Error::RustError(
            "the member row did not come back".to_string(),
        ))
    })?;
    Ok(LoggedIn::new(
        User {
            id: format!("member-{}", row.id),
        },
        MEMBER,
    )
    .value(ADDRESS, &address))
}

/// `POST /logout`: ends the session and sends the browser to the top page.
#[cfg(target_arch = "wasm32")]
pub async fn logout(
    ctx: hermet::context::Form,
    _form: hermet::FormData,
) -> Result<hermet::Redirect, hermet::Reject> {
    let cookie = ctx.sessions().end().await?;
    Ok(
        hermet::Redirect::to(hermet::LocalUrl::new("/").ok_or(hermet::Reject::BadRequest)?)
            .set_cookie(cookie),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_email_has_the_code_on_a_line_of_its_own_and_says_how_long_it_lasts() {
        let message = message(&LoginCode::new("012345".to_string(), 10));
        assert_eq!(message.subject, "Your login code");
        assert!(message.text.contains("\n\n012345\n\n"), "{}", message.text);
        assert!(message.text.contains("for 10 minutes"), "{}", message.text);
    }

    #[test]
    fn the_migrations_make_the_tables_hermet_needs() {
        let limits = include_str!("../db/migrations/DB/0002_hermet_limits.sql");
        assert!(limits.contains(hermet::LIMITS_TABLE_SQL.trim()), "{limits}");
        let logins: String = [
            include_str!("../db/migrations/DB/0003_hermet_logins.sql"),
            include_str!("../db/migrations/DB/0004_hermet_logins_expires.sql"),
        ]
        .into_iter()
        .flat_map(|sql| {
            sql.lines()
                .filter(|line| !line.trim_start().starts_with("--"))
        })
        .collect::<Vec<_>>()
        .join("\n");
        assert!(logins.contains(hermet::LOGIN_TABLES_SQL.trim()), "{logins}");
    }
}
