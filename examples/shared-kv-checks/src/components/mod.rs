//! The Server Islands: they run in the Gate. One shows what it gets from the shared-data KV, the other the login link
//! it is given.

/// What the Island renders: a fragment without placeholders.
pub struct GateProbe {
    pub direct: String,
    pub shared: String,
}
hermet::template!(GateProbe, "components/gate_probe.html");

#[cfg(target_arch = "wasm32")]
pub async fn gate_probe(deps: hermet::GetDeps, _session: Option<hermet::Session>, _params: hermet::RouteParams) -> hermet::Result<GateProbe> {
    let p = crate::gate::probe(deps.bindings(), &deps.shared()).await;
    Ok(GateProbe { direct: p.direct, shared: p.shared })
}

/// The login link the Island is given (`GetDeps::login_url`), or `NONE`.
pub struct LoginLink {
    pub link: String,
}
hermet::template!(LoginLink, "components/login_link.html");

#[cfg(target_arch = "wasm32")]
pub async fn login_link(deps: hermet::GetDeps, _session: Option<hermet::Session>, _params: hermet::RouteParams) -> hermet::Result<LoginLink> {
    Ok(LoginLink { link: deps.login_url().map_or_else(|| "NONE".to_string(), |url| url.as_str().to_string()) })
}
