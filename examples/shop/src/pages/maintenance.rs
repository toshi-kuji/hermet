//! The maintenance notice. Middleware cannot render pages, so this is an ordinary page that the middleware redirects to (plan 5.6).

use hermet::{BundledPageBody, PageBody, Result, RouteParams};

use crate::components::{framed, PageView};

pub struct MaintenanceView;
hermet::template!(MaintenanceView, "pages/maintenance.html");

impl PageView for MaintenanceView {
    fn title(&self) -> String {
        "Maintenance".to_string()
    }
}

pub fn page() -> BundledPageBody {
    framed(PageBody::bundled(load))
}

pub async fn load(_params: RouteParams) -> Result<Option<MaintenanceView>> {
    Ok(Some(MaintenanceView))
}
