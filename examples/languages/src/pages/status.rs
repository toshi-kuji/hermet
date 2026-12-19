//! One page at its path only (`/status`), in no language's path: what a program reads.

use hermet::Result;

pub struct Status;
hermet::template!(Status, "pages/status.html");

pub async fn load() -> Result<Status> {
    Ok(Status)
}
