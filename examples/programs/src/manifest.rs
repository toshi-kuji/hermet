use hermet::{App, BodyLimit, Callers, Limit, Page, ProgramApi};

use crate::{bindings::BRAKE, jobs, mcp, status};

pub fn app() -> App {
    App::new(hermet::generated!())
        .page(Page::at("/", hermet::html!("pages/home.html")).until_deploy())
        .program_api(
            ProgramApi::at("/api/jobs", Callers::checked(jobs::customer), jobs::add)
                .reads_headers(["idempotency-key"])
                .answers([202, 400, 409])
                .body_limit(BodyLimit::kib(256)),
        )
        .program_api(
            ProgramApi::at(
                "/api/status",
                Callers::bearer("STATUS_TOKEN").or("STATUS_TOKEN_OLD"),
                status::status,
            )
            .limit(Limit::brake(BRAKE).per_client()),
        )
        .program_api(
            ProgramApi::at("/mcp", Callers::anyone(), mcp::answer)
                .reads_headers(["mcp-protocol-version", "mcp-method", "mcp-name"])
                .answers([200, 202, 400, 404]),
        )
}
