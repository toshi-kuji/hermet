//! The Server Islands: they run in the Gate. One shows what it gets from the shared-data KV, the other the login link
//! it is given.

/// What the Island renders: a fragment without placeholders.
pub struct GateProbe {
    pub direct: String,
    pub shared: String,
}
hermet::template!(GateProbe, "components/gate_probe.html");

pub async fn gate_probe(ctx: hermet::context::ServerIsland) -> hermet::Result<GateProbe> {
    let p = crate::gate::probe(ctx.bindings(), ctx.shared()).await;
    Ok(GateProbe {
        direct: p.direct,
        shared: p.shared,
    })
}

/// The login link the Island is given (`ctx.login_url()`), or `NONE`.
pub struct LoginLink {
    pub link: String,
}
hermet::template!(LoginLink, "components/login_link.html");

pub async fn login_link(ctx: hermet::context::ServerIsland) -> hermet::Result<LoginLink> {
    Ok(LoginLink {
        link: ctx
            .login_url()
            .map_or_else(|| "NONE".to_string(), |url| url.as_str().to_string()),
    })
}
