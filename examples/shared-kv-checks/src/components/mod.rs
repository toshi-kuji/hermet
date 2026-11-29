//! The Server Island: runs in the Gate and shows what it gets from the shared-data KV.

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
