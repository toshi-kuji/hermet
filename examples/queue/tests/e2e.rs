//! The whole flow of the site, tested against `hermet dev`. Nothing reaches Cloudflare.
//!
//! ```sh
//! hermet dev exec --mode local --fresh -- cargo test --test e2e -- --ignored
//! ```
//!
//! `hermet dev exec` builds and starts the site, runs the command after `--` once the site answers, stops the site, and
//! ends with the command's exit status. The test finds the site's address in `HERMET_DEV_URL`.
//!
//! The site is a `cdylib` alone, so a file here cannot `use` it. The test sees what is outside: the answers over HTTP, the
//! rows of the local D1 (`hermet dev d1`), and how a message ended (`hermet dev queue`).
//!
//! It is one test because its steps share the site's database: each step starts from the rows the one before left.

use std::{
    process::Command,
    thread::sleep,
    time::{Duration, Instant},
};

const RUN_WITH: &str = "hermet dev exec --mode local --fresh -- cargo test --test e2e -- --ignored";

#[test]
#[ignore = "needs the site running: hermet dev exec --mode local --fresh -- cargo test --test e2e -- --ignored"]
fn jobs_go_through_the_queue_and_the_dead_letter_queue() {
    let Ok(url) = std::env::var("HERMET_DEV_URL") else {
        panic!("HERMET_DEV_URL is not set: this test needs the site running. Run it with:\n  {RUN_WITH}");
    };
    let site = Site::at(&url);
    assert_eq!(
        jobs(),
        [],
        "the local storage is not empty. Run the test with --fresh:\n  {RUN_WITH}"
    );

    // The form answers at once with a redirect. The consumers run afterwards
    let answer = site.send("both", &url);
    assert_eq!(
        (answer.status, answer.location.as_deref()),
        (303, Some("/"))
    );

    // One batch, one job that succeeds and one that fails: only the second is delivered again (max_retries(2): 3 deliveries),
    // then it is moved to the dead letter queue, where the second consumer gives it up
    let both = [
        job(1, "succeeds", "done", 1),
        job(2, "fails", "given up", 3),
    ];
    wait_for_jobs(&both);
    let page = site.page();
    let shown = [
        r#"<tr data-state="given up"><td>2</td><td>fails</td><td><span class="state">Given up</span></td><td>3</td></tr>"#,
        r#"<tr data-state="done"><td>1</td><td>succeeds</td><td><span class="state">Done</span></td><td>1</td></tr>"#,
    ];
    let at = shown.map(|row| {
        page.find(row)
            .unwrap_or_else(|| panic!("the page does not show {row}\n{page}"))
    });
    assert!(at[0] < at[1], "the latest job is not first\n{page}");
    assert_eq!(page.matches("<tr data-state=").count(), 2, "{page}");
    assert!(
        page.contains(r#"<div class="card" role="region" aria-label="Latest jobs" tabindex="0">"#),
        "{page}"
    );

    // What the form does not send, and a POST from another site: refused, and no job is added
    assert_eq!(site.send("all", &url).status, 400);
    assert_eq!(site.send("both", "https://other.example").status, 403);
    assert_eq!(jobs(), both);

    // A message put in by hand. The command waits until the message is finished, and its exit status says how
    let (status, output) = put_message("RUN", r#"{"id":1}"#);
    assert_eq!(status, 0, "{output}");
    assert!(
        output.starts_with("Done: RUN finished the message (1 delivery; queue hermet-queue-jobs,"),
        "{output}"
    );
    let (status, output) = put_message("RUN", r#"{"id":2}"#);
    assert_eq!(status, 1, "{output}");
    assert!(output.contains("RUN did not finish the message in 3 deliveries: moved to the dead letter queue hermet-queue-dead"), "{output}");
    wait_for_jobs(&[
        job(1, "succeeds", "done", 2),
        job(2, "fails", "given up", 6),
    ]);

    // A message that does not fit the consumer's type is retried, then moved too
    let (status, output) = put_message("RUN", r#"{"id":"seven"}"#);
    assert_eq!(status, 1, "{output}");
    assert!(
        output.contains("in 3 deliveries: moved to the dead letter queue"),
        "{output}"
    );
    // The consumer of the dead letter queue takes a message as well
    let (status, output) = put_message("GIVEN_UP", r#"{"id":1}"#);
    assert_eq!(status, 0, "{output}");
    assert!(output.contains("GIVEN_UP finished the message"), "{output}");
    wait_for_jobs(&[
        job(1, "succeeds", "given up", 2),
        job(2, "fails", "given up", 6),
    ]);

    // Refused before anything is sent: a name that is not a consumer, a message that is not JSON
    let (status, output) = put_message("NOTIFY", r#"{"id":1}"#);
    assert_eq!(status, 1, "{output}");
    assert!(
        output.contains(r#""NOTIFY" is not a consumer of this mode (RUN, GIVEN_UP)"#),
        "{output}"
    );
    let (status, output) = put_message("RUN", "id=1");
    assert_eq!(status, 2, "{output}");
    assert!(
        output.contains("dev queue: the message is not JSON: id=1"),
        "{output}"
    );

    // The table keeps the latest 20 jobs: 19 more sends add 20, and every one of them is run
    for _ in 0..18 {
        assert_eq!(site.send("succeeds", &url).status, 303);
    }
    assert_eq!(site.send("both", &url).status, 303);
    let mut latest: Vec<Job> = (3..=21).map(|id| job(id, "succeeds", "done", 1)).collect();
    latest.push(job(22, "fails", "given up", 3));
    wait_for_jobs(&latest);
}

/// The site over HTTP.
struct Site {
    url: String,
    http: ureq::Agent,
}

struct Answer {
    status: u16,
    location: Option<String>,
}

impl Site {
    /// Redirects are not followed and a status such as 400 is not an error: the test looks at both itself. A proxy of the
    /// environment is not used: the site is on this machine.
    fn at(url: &str) -> Site {
        let config = ureq::Agent::config_builder()
            .max_redirects(0)
            .http_status_as_error(false)
            .proxy(None)
            .timeout_global(Some(Duration::from_secs(30)));
        Site {
            url: url.to_string(),
            http: config.build().into(),
        }
    }

    /// Sends the form as a browser on a page of `origin` does.
    fn send(&self, choice: &str, origin: &str) -> Answer {
        let answer = self
            .http
            .post(format!("{}/", self.url))
            .header("origin", origin)
            .send_form([("jobs", choice)])
            .unwrap();
        let location = answer
            .headers()
            .get("location")
            .map(|value| value.to_str().unwrap().to_string());
        Answer {
            status: answer.status().as_u16(),
            location,
        }
    }

    fn page(&self) -> String {
        let mut answer = self.http.get(format!("{}/", self.url)).call().unwrap();
        assert_eq!(answer.status(), 200);
        answer.body_mut().read_to_string().unwrap()
    }
}

/// A row of the table `jobs`.
#[derive(Debug, PartialEq)]
struct Job {
    id: u64,
    kind: String,
    state: String,
    deliveries: u64,
}

fn job(id: u64, kind: &str, state: &str, deliveries: u64) -> Job {
    Job {
        id,
        kind: kind.to_string(),
        state: state.to_string(),
        deliveries,
    }
}

/// The table `jobs`, read with `hermet dev d1`.
fn jobs() -> Vec<Job> {
    let (status, output) = hermet_dev(&[
        "d1",
        "LOG",
        "SELECT id, kind, state, deliveries FROM jobs ORDER BY id",
    ]);
    assert_eq!(status, 0, "{output}");
    let results: serde_json::Value =
        serde_json::from_str(&output).unwrap_or_else(|e| panic!("{e}: {output}"));
    let rows = results[0]["results"]
        .as_array()
        .unwrap_or_else(|| panic!("no rows: {output}"));
    rows.iter()
        .map(|row| {
            job(
                row["id"].as_u64().unwrap(),
                row["kind"].as_str().unwrap(),
                row["state"].as_str().unwrap(),
                row["deliveries"].as_u64().unwrap(),
            )
        })
        .collect()
}

/// The consumers run after the form's answer, so the table is read until it says what is expected.
fn wait_for_jobs(expected: &[Job]) {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let now = jobs();
        if now == expected {
            return;
        }
        assert!(
            Instant::now() < end,
            "after 30 seconds the jobs are\n{now:#?}\nand not\n{expected:#?}"
        );
        sleep(Duration::from_millis(200));
    }
}

/// Puts one message into the queue of a consumer: the exit status and the output of `hermet dev queue`.
fn put_message(consumer: &str, message: &str) -> (i32, String) {
    hermet_dev(&["queue", consumer, message])
}

/// `hermet dev <args>` on the running site. Cargo runs a test in the folder of its package, which is the site's.
fn hermet_dev(args: &[&str]) -> (i32, String) {
    let output = Command::new("hermet")
        .arg("dev")
        .args(args)
        .args(["--mode", "local"])
        .output()
        .expect("cannot run hermet");
    let text = [output.stdout, output.stderr].concat();
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&text).into_owned(),
    )
}
