//! The status pages. `/status` (cached) and `/status/live` (never stale) show the same data with the same Load; only
//! their cache setting in the manifest differs.

use hermet::Markup;
use hermet::{context, Result, Shared, Url};

use crate::bindings::{NOTICES, STATUS_DB};
use crate::source::{group, label, JoinedRow, Notice, SNAPSHOTS_SQL};

pub struct Status {
    heading: &'static str,
    freshness: &'static str,
    taken_at: String,
    description: String,
    services: Markup,
    incidents: Markup,
    history: Markup,
}
hermet::template!(Status, "pages/status.html");

/// One service of the latest snapshot
pub struct ServiceRow {
    name: String,
    status: String,
    label: &'static str,
}
hermet::template!(ServiceRow, "pages/status_service.html");

/// One open incident (from KV)
pub struct IncidentItem {
    name: String,
    detail: String,
    latest: String,
}
hermet::template!(IncidentItem, "pages/status_incident.html");

/// The same, with its page on cloudflarestatus.com
pub struct IncidentLinked {
    name: String,
    detail: String,
    latest: String,
    link: hermet::Url,
}
hermet::template!(IncidentLinked, "pages/status_incident_linked.html");

/// One earlier snapshot
pub struct HistoryRow {
    run: u32,
    taken_at: String,
    description: String,
    affected: String,
}
hermet::template!(HistoryRow, "pages/status_history.html");

/// Reads the snapshots from D1 and the incident texts from KV. Both are shared data: the Load gets no Request, cookie or user.
async fn read(
    shared: &Shared,
    heading: &'static str,
    freshness: &'static str,
) -> Result<Option<Status>> {
    // One statement for the snapshots and their states (source::SNAPSHOTS_SQL says why), grouped by run
    let snapshots = group(
        shared
            .all::<JoinedRow>(STATUS_DB, SNAPSHOTS_SQL, &[])
            .await?,
    );
    // Before the job's first run there is no snapshot: the page says so (a 200, not a 404: the page exists)
    let Some(latest) = snapshots.first() else {
        let none = || Markup::each(std::iter::empty::<ServiceRow>());
        return Ok(Some(Status {
            heading,
            freshness,
            taken_at: "not yet (the job runs once a week)".to_string(),
            description: String::new(),
            services: none(),
            incidents: none(),
            history: none(),
        }));
    };
    let services = Markup::each(latest.services.iter().map(|(name, status)| ServiceRow {
        label: label(status),
        name: name.clone(),
        status: status.clone(),
    }));
    // A key that is not there is None: before the job's first run there are no texts
    let notices: Vec<Notice> = shared
        .kv_json(NOTICES, "incidents")
        .await?
        .unwrap_or_default();
    let incidents = if notices.is_empty() {
        Markup::of(&IncidentItem {
            name: "None".to_string(),
            detail: "No open incident touches the services shown here.".to_string(),
            latest: String::new(),
        })
    } else {
        Markup::each(notices.into_iter().map(|n| {
            let detail = format!(
                "{} · {} impact · {}",
                n.status,
                n.impact,
                n.services.join(", ")
            );
            match n.link.as_deref().and_then(Url::https) {
                Some(link) => Markup::of(&IncidentLinked {
                    name: n.name,
                    detail,
                    latest: n.latest,
                    link,
                }),
                None => Markup::of(&IncidentItem {
                    name: n.name,
                    detail,
                    latest: n.latest,
                }),
            }
        }))
    };
    let history = Markup::each(snapshots.iter().map(|s| {
        let affected: Vec<&str> = s
            .services
            .iter()
            .filter(|(_, status)| status != "operational")
            .map(|(name, _)| name.as_str())
            .collect();
        HistoryRow {
            run: s.run,
            taken_at: s.taken_at.clone(),
            description: s.description.clone(),
            affected: if affected.is_empty() {
                "None".to_string()
            } else {
                affected.join(", ")
            },
        }
    }));
    Ok(Some(Status {
        heading,
        freshness,
        taken_at: latest.taken_at.clone(),
        description: latest.description.clone(),
        services,
        incidents,
        history,
    }))
}

pub async fn load(ctx: context::Page) -> Result<Option<Status>> {
    read(
        ctx.shared(),
        "Weekly snapshot",
        "This page is cached for up to a day, and cleared when a new snapshot is taken.",
    )
    .await
}

pub async fn load_live(ctx: context::Page) -> Result<Option<Status>> {
    read(
        ctx.shared(),
        "Weekly snapshot (live)",
        "This page is checked with the database on every request.",
    )
    .await
}
