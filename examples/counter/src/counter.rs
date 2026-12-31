//! The counter: the Durable Object class that keeps one number, and the two handlers that call it.
//!
//! A Durable Object is one instance of the class, found by a name, with storage of its own. Cloudflare runs one
//! instance per name and hands it its requests in order: two forms sent at the same moment are two calls to the same
//! object, and the second sees the number the first one left. No lock and no database transaction is written here.

/// The two requests the class answers: the path of the URL a handler calls it with
pub const READ: &str = "/";
pub const ADD: &str = "/add";

/// The name of the one object this site uses. Another name would be another object, with a number of its own
/// (a counter per page, per room, per member).
pub const OBJECT: &str = "home";

/// What a call asks for
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Ask {
    Read,
    Add,
}

/// The request of a path. `None` for a path the class does not answer.
pub fn asked(path: &str) -> Option<Ask> {
    match path {
        READ => Some(Ask::Read),
        ADD => Some(Ask::Add),
        _ => None,
    }
}

/// The URL of a call. Only the path matters: the request goes to the object the handler picked, not to the network.
pub fn url(path: &str) -> String {
    format!("https://counter{path}")
}

#[cfg(target_arch = "wasm32")]
mod class {
    use worker::*;

    use super::{asked, Ask};

    /// The class. `#[durable_object]` has the Worker export it under this name, which is the name `cloudflare.rs`
    /// declares (`exports::durable_object("Counter")`) and binds (`.export_name("Counter")`).
    #[durable_object]
    pub struct Counter {
        state: State,
    }

    impl DurableObject for Counter {
        fn new(state: State, _env: Env) -> Self {
            Self { state }
        }

        /// Answers with the number, as text; `ADD` adds one first. The number is in the object's own storage, so it
        /// is still there after the object was put to sleep, and after a deploy.
        async fn fetch(&self, req: Request) -> Result<Response> {
            let Some(ask) = asked(&req.path()) else {
                return Response::error("the counter answers / and /add", 404);
            };
            let storage = self.state.storage();
            let mut count: u32 = storage.get("count").await?.unwrap_or(0);
            if ask == Ask::Add {
                count = count.saturating_add(1);
                storage.put("count", count).await?;
            }
            Response::ok(count.to_string())
        }
    }
}

/// Calls the one object and reads the number from its answer.
async fn call(bindings: &hermet::Bindings, path: &str) -> hermet::Result<u32> {
    // The namespace of the class's objects (workers-rs's `ObjectNamespace`), then the one object, then its `fetch`
    let counters = bindings.durable_object(crate::bindings::COUNTER)?;
    let mut reply = counters
        .get_by_name(OBJECT)?
        .fetch_with_str(&url(path))
        .await?;
    let text = reply.text().await?;
    match (reply.status_code(), text.parse()) {
        (200, Ok(count)) => Ok(count),
        (status, _) => Err(format!("the counter answered {status}: {text}").into()),
    }
}

/// `POST /`: adds one and sends the browser back to the page (303).
#[cfg(target_arch = "wasm32")]
pub async fn add(
    ctx: hermet::context::Form,
    _form: hermet::FormData,
) -> Result<hermet::Redirect, hermet::Reject> {
    call(ctx.bindings(), ADD).await?;
    Ok(hermet::Redirect::to(
        hermet::LocalUrl::new("/").ok_or(hermet::Reject::BadRequest)?,
    ))
}

/// The number now, for the page's Server Island. A GET only reads.
pub async fn read(ctx: &hermet::context::ServerIsland) -> hermet::Result<u32> {
    call(ctx.bindings(), READ).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_class_answers_the_two_paths_the_handlers_call() {
        assert_eq!((asked(READ), asked(ADD)), (Some(Ask::Read), Some(Ask::Add)));
        assert_eq!((asked("/reset"), asked("")), (None, None));
        assert_eq!(url(ADD), "https://counter/add");
    }
}
