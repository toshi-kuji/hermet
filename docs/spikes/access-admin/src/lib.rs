use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use worker::{
    js_sys::{Function, Promise, Reflect},
    *,
};

fn field(obj: &JsValue, name: &str) -> Option<JsValue> {
    Reflect::get(obj, &name.into())
        .ok()
        .filter(|v| !v.is_null() && !v.is_undefined())
}

// Synthetic browser fixture only. Never return or log identity values.
async fn admitted(ctx: &Context) -> Option<bool> {
    let access = field(ctx.as_ref().as_ref(), "access")?;
    if field(&access, "aud")?.as_string()? != "test-aud" {
        return Some(false);
    }
    let get = field(&access, "getIdentity")?.dyn_into::<Function>().ok()?;
    let value = get.call0(&access).ok()?;
    let id = JsFuture::from(Promise::resolve(&value)).await.ok()?;
    Some(field(&id, "email")?.as_string()? == "reader@example.invalid")
}

#[event(fetch)]
async fn main(_req: Request, env: Env, ctx: Context) -> Result<Response> {
    if admitted(&ctx).await != Some(true) {
        return Response::error("denied", 403);
    }
    env.service("OPERATIONS")?
        .fetch("https://probe.invalid/", None)
        .await
}

#[event(fetch, entrypoint = "Operations")]
async fn operation(_req: Request, _env: Env, _ctx: Context) -> Result<Response> {
    Response::ok("named-fetch")
}

// Only the JWT probe calls this export. No request header carries the verified
// fields into Rust. Return a presence flag without retaining any personal data.
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn inspect_person(subject: &str, email: &str) -> bool {
    !subject.trim().is_empty() && !email.trim().is_empty()
}
