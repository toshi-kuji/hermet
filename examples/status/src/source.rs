//! Cloudflare's public status data (`https://www.cloudflarestatus.com/api/v2/summary.json`) and what the demo keeps of it.
//! Plain Rust with no Worker in it, so the tests run natively on a saved copy (`tests/fixtures/`).

use serde::{Deserialize, Serialize};

/// Where the job reads the data
pub const SUMMARY_URL: &str = "https://www.cloudflarestatus.com/api/v2/summary.json";

/// The services the demo shows, in this order: the ones a Hermet site runs on. (The page lists about 480 components,
/// most of them single data centers.)
pub const SERVICES: [&str; 7] = [
    "Workers",
    "Workers KV",
    "D1",
    "R2",
    "Workers Assets",
    "CDN/Cache",
    "CDN Cache Purge",
];

/// How many snapshots are kept: run number n goes in slot n % KEPT, so run KEPT + 1 overwrites the first
pub const KEPT: u32 = 10;

/// The part of the summary the demo reads (the rest of the JSON is skipped)
#[derive(Deserialize)]
pub struct Summary {
    pub page: Page,
    pub status: Overall,
    pub components: Vec<Component>,
    pub incidents: Vec<Incident>,
}

#[derive(Deserialize)]
pub struct Page {
    pub updated_at: String,
}

#[derive(Deserialize)]
pub struct Overall {
    /// none, minor, major or critical
    pub indicator: String,
    pub description: String,
}

#[derive(Deserialize)]
pub struct Component {
    pub name: String,
    /// operational, degraded_performance, partial_outage, major_outage or under_maintenance
    pub status: String,
}

#[derive(Deserialize)]
pub struct Incident {
    pub name: String,
    pub status: String,
    pub impact: String,
    pub shortlink: Option<String>,
    #[serde(default)]
    pub components: Vec<Named>,
    #[serde(default)]
    pub incident_updates: Vec<Update>,
}

#[derive(Deserialize)]
pub struct Named {
    pub name: String,
}

#[derive(Deserialize)]
pub struct Update {
    pub body: String,
}

/// What one run of the job keeps: the overall state and the shown services' states go to D1, the incidents to KV.
pub struct Snapshot {
    pub source_updated_at: String,
    pub indicator: String,
    pub description: String,
    /// The shown services, in `SERVICES` order. A service the page no longer lists is `not_listed`
    pub services: Vec<(&'static str, String)>,
    pub incidents: Vec<Notice>,
}

/// An open incident that touches one of the shown services, as the KV keeps it (JSON)
#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct Notice {
    pub name: String,
    pub status: String,
    pub impact: String,
    /// The shown services it touches
    pub services: Vec<String>,
    /// Its latest update (the summary lists the newest first)
    pub latest: String,
    /// Its page on cloudflarestatus.com, when given
    pub link: Option<String>,
}

pub fn snapshot(summary: Summary) -> Snapshot {
    let services = SERVICES
        .iter()
        .map(|&name| {
            (
                name,
                summary
                    .components
                    .iter()
                    .find(|c| c.name == name)
                    .map_or_else(|| "not_listed".to_string(), |c| c.status.clone()),
            )
        })
        .collect();
    let incidents = summary
        .incidents
        .into_iter()
        .filter_map(|i| {
            let touched: Vec<String> = i
                .components
                .iter()
                .filter(|c| SERVICES.contains(&c.name.as_str()))
                .map(|c| c.name.clone())
                .collect();
            (!touched.is_empty()).then(|| Notice {
                latest: i
                    .incident_updates
                    .first()
                    .map(|u| u.body.clone())
                    .unwrap_or_default(),
                link: i.shortlink.filter(|l| l.starts_with("https://")),
                name: i.name,
                status: i.status,
                impact: i.impact,
                services: touched,
            })
        })
        .collect();
    Snapshot {
        source_updated_at: summary.page.updated_at,
        indicator: summary.status.indicator,
        description: summary.status.description,
        services,
        incidents,
    }
}

/// The slot of run number `run` (1, 2, …): runs KEPT apart share a slot, so the newest overwrites the oldest
// Only the test below calls it. The render program reads the site as modules of its own, where `pub` does not
// make an item used, so it would warn here
#[allow(dead_code)]
pub fn slot(run: u32) -> u32 {
    run % KEPT
}

/// One row of the join the status pages read: a snapshot, and one of its states (none if the snapshot has no states)
#[derive(Deserialize)]
pub struct JoinedRow {
    pub run: u32,
    pub taken_at: String,
    pub description: String,
    pub name: Option<String>,
    pub status: Option<String>,
}

/// The statement the status pages read with: snapshots and their states in one SELECT, so they are from one moment of the
/// table. (Read in two statements and matched by slot, a run of the job in between would pair a snapshot with the states
/// of the run that reused its slot: run 1's time with run 11's states.)
pub const SNAPSHOTS_SQL: &str = "SELECT s.run, s.taken_at, s.description, v.name, v.status \
     FROM snapshots s LEFT JOIN snapshot_services v ON v.slot = s.slot ORDER BY s.run DESC, v.position";

/// A snapshot as the pages show it
#[derive(Debug, PartialEq)]
pub struct Shown {
    pub run: u32,
    pub taken_at: String,
    pub description: String,
    pub services: Vec<(String, String)>,
}

/// Groups the joined rows by run, newest first (the rows come ordered by run, then position)
pub fn group(rows: Vec<JoinedRow>) -> Vec<Shown> {
    let mut out: Vec<Shown> = Vec::new();
    for r in rows {
        if out.last().map(|s| s.run) != Some(r.run) {
            out.push(Shown {
                run: r.run,
                taken_at: r.taken_at,
                description: r.description,
                services: Vec::new(),
            });
        }
        if let (Some(name), Some(status), Some(last)) = (r.name, r.status, out.last_mut()) {
            last.services.push((name, status));
        }
    }
    out
}

/// How a component status reads on the page
pub fn label(status: &str) -> &'static str {
    match status {
        "operational" => "Operational",
        "degraded_performance" => "Degraded performance",
        "partial_outage" => "Partial outage",
        "major_outage" => "Major outage",
        "under_maintenance" => "Under maintenance",
        "not_listed" => "Not listed",
        _ => "Unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved() -> Summary {
        serde_json::from_str(include_str!("../tests/fixtures/summary-2026-11-27.json")).unwrap()
    }

    #[test]
    fn a_saved_summary_gives_the_shown_services_in_order() {
        let s = snapshot(saved());
        assert_eq!(s.indicator, "minor");
        assert_eq!(s.description, "Partially Degraded Service");
        assert_eq!(s.source_updated_at, "2026-11-27T18:39:14.895Z");
        let names: Vec<&str> = s.services.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, SERVICES);
        assert_eq!(
            s.services[0],
            ("Workers", "degraded_performance".to_string())
        );
        assert!(
            s.services[1..].iter().all(|(_, st)| st == "operational"),
            "{:?}",
            s.services
        );
    }

    #[test]
    fn only_incidents_that_touch_a_shown_service_are_kept_with_their_latest_update() {
        let s = snapshot(saved());
        assert_eq!(s.incidents.len(), 1);
        let i = &s.incidents[0];
        assert_eq!(
            i.name,
            "Changes to Cloudflare Workers are not producing Event Subscription events"
        );
        assert_eq!(i.services, ["Workers"], "Queues is not a shown service");
        assert_eq!(
            i.latest,
            "The issue has been identified and a fix is being implemented."
        );
        assert!(i
            .link
            .as_deref()
            .unwrap_or_default()
            .starts_with("https://"));
        // An incident on services the demo does not show is left out
        let mut other = saved();
        other.incidents[0].components.retain(|c| c.name == "Queues");
        assert!(snapshot(other).incidents.is_empty());
    }

    #[test]
    fn a_service_the_page_no_longer_lists_is_not_listed() {
        let mut s = saved();
        s.components.retain(|c| c.name != "D1");
        assert_eq!(snapshot(s).services[2], ("D1", "not_listed".to_string()));
        assert_eq!(label("not_listed"), "Not listed");
        assert_eq!(label("something_new"), "Unknown");
    }

    #[test]
    fn joined_rows_are_grouped_by_run_with_their_own_states() {
        let row = |run, at: &str, name: Option<&str>, status: Option<&str>| JoinedRow {
            run,
            taken_at: at.to_string(),
            description: format!("d{run}"),
            name: name.map(str::to_string),
            status: status.map(str::to_string),
        };
        // Run 11 reused run 1's slot: in one statement, run 1 is simply gone, never paired with run 11's states
        let shown = group(vec![
            row(11, "t11", Some("Workers"), Some("major_outage")),
            row(11, "t11", Some("D1"), Some("operational")),
            row(2, "t2", Some("Workers"), Some("operational")),
            row(2, "t2", Some("D1"), Some("operational")),
            row(3, "t3", None, None),
        ]);
        assert_eq!(
            shown
                .iter()
                .map(|s| (s.run, s.taken_at.as_str(), s.services.len()))
                .collect::<Vec<_>>(),
            [(11, "t11", 2), (2, "t2", 2), (3, "t3", 0)]
        );
        assert_eq!(
            shown[0].services[0],
            ("Workers".to_string(), "major_outage".to_string())
        );
        assert_eq!(shown[0].description, "d11");
        assert!(group(Vec::new()).is_empty());
    }

    #[test]
    fn the_eleventh_run_overwrites_the_first() {
        let slots: Vec<u32> = (1..=12).map(slot).collect();
        assert_eq!(slots, [1, 2, 3, 4, 5, 6, 7, 8, 9, 0, 1, 2]);
        assert_eq!(slot(1), slot(1 + KEPT));
        let distinct: std::collections::BTreeSet<u32> = (1..=100).map(slot).collect();
        assert_eq!(
            distinct.len() as u32,
            KEPT,
            "never more than {KEPT} snapshots"
        );
    }
}
