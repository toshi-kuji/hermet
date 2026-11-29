//! A check page: Island timeout (`App::island_timeout`; plan 8.1).
//! It has one fast Island and one Island that deliberately never returns. tests/island-timeout.cjs checks that the fast one
//! arrives first, only the slow one times out with "Could not load.", and the response arrives in full.

use std::time::Duration;

use hermet::{BundledPageBody, GetDeps, PageBody, Result, RouteParams, Session};

use crate::components::{framed, PageView};

pub struct IslandTimeoutView;
// Both Islands are wired to their placeholders in island_timeout.html; `framed` (.layout) brings them with the view
hermet::template!(IslandTimeoutView, "pages/island_timeout.html", islands { "check-fast": fast, "check-slow": slow });

impl PageView for IslandTimeoutView {
    fn title(&self) -> String {
        "Island timeout check".to_string()
    }
}

pub struct CheckFast;
hermet::template!(CheckFast, "components/check_fast.html");

pub struct CheckSlow;
hermet::template!(CheckSlow, "components/check_slow.html");

/// How long the slow Island waits. Well beyond the default island_timeout (5 seconds)
const SLOW: Duration = Duration::from_secs(20);

/// The page body: the Load, put in the common frame. The two Islands come with `IslandTimeoutView` (its `islands { … }`),
/// which `framed` wires with `.layout`, so the test also checks that the page's Islands survive the frame.
pub fn page() -> BundledPageBody {
    framed(PageBody::bundled(load))
}

pub async fn load(_params: RouteParams) -> Result<Option<IslandTimeoutView>> {
    Ok(Some(IslandTimeoutView))
}

async fn fast(_deps: GetDeps, _session: Option<Session>, _params: RouteParams) -> Result<CheckFast> {
    Ok(CheckFast)
}

async fn slow(_deps: GetDeps, _session: Option<Session>, _params: RouteParams) -> Result<CheckSlow> {
    worker::Delay::from(SLOW).await;
    Ok(CheckSlow)
}
