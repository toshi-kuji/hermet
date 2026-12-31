//! The whole flow of the site, tested against `hermet dev`: a summary, a model that fails every time, and one that writes
//! nothing. No model is called and nothing reaches Cloudflare: the answers are those of `dev/ai.json`.
//!
//! ```sh
//! hermet dev exec --mode local --fresh -- cargo test --test e2e -- --ignored
//! ```
//!
//! `hermet dev exec` builds and starts the site, runs the command after `--` once the site answers, stops the site, and
//! ends with the command's exit status. The test finds the site's address in `HERMET_DEV_URL`.
//!
//! The site is a `cdylib` alone, so a file here cannot `use` it. Apart from the SQL of `src/claim.rs`, the test sees what is outside: the answers over HTTP, the
//! rows of the local D1 (`hermet dev d1`), and how a message ended (`hermet dev queue`).
//!
//! It is one test because its steps share the site's database: each step starts from the rows the one before left.

use std::{
    process::Command,
    thread::sleep,
    time::{Duration, Instant},
};

/// The SQL of the consumer. The file has nothing else, so it can be compiled here too
#[path = "../src/claim.rs"]
mod claim;

const RUN_WITH: &str = "hermet dev exec --mode local --fresh -- cargo test --test e2e -- --ignored";

#[test]
#[ignore = "needs the site running: hermet dev exec --mode local --fresh -- cargo test --test e2e -- --ignored"]
fn a_post_gets_its_summary_or_is_given_up() {
    let Ok(url) = std::env::var("HERMET_DEV_URL") else {
        panic!("HERMET_DEV_URL is not set: this test needs the site running. Run it with:\n  {RUN_WITH}");
    };
    let site = Site::at(&url);
    assert_eq!(
        posts(),
        [],
        "the local storage is not empty. Run the test with --fresh:\n  {RUN_WITH}"
    );

    // Refused before the queue and the model: re-renders the form (422) with preserved input and inline error
    let (status, _, body) = site.send(" ");
    assert_eq!(status, 422);
    assert!(
        body.contains(r#"aria-invalid="true" aria-describedby="text-error"> </textarea>"#),
        "{body}"
    );
    assert!(body.contains(r#"<p class="field-error" id="text-error" role="alert">Enter a post (spaces alone do not count).</p>"#), "{body}");

    let too_long = "a".repeat(2001);
    let (status, _, body) = site.send(&too_long);
    assert_eq!(status, 422);
    assert!(
        body.contains(&format!(
            r#"aria-invalid="true" aria-describedby="text-error">{too_long}</textarea>"#
        )),
        "{body}"
    );
    assert!(body.contains(r#"<p class="field-error" id="text-error" role="alert">The post is too long: shorten it to 2000 characters or fewer.</p>"#), "{body}");

    // The form answers at once with a redirect, and the summary is saved afterwards. The model is asked once
    const SUMMARY: &str = "A summary written in dev/ai.json, with <b>HTML</b> in it.";
    let (status, location, _) = site.send("Hello, <i>world</i>.");
    assert_eq!((status, location), (303, Some("/".to_string())));
    wait_for_posts(&[post(1, "done", 1, Some(SUMMARY))]);
    // What the visitor and the model wrote is text on the page
    let page = site.page();
    assert!(
        page.contains(r#"aria-invalid="false" aria-describedby="""#),
        "{page}"
    );
    assert!(!page.contains(r#"role="alert""#), "{page}");
    let shown = r#"<article class="card" data-state="done"><p class="summary">A summary written in dev/ai.json, with &lt;b&gt;HTML&lt;/b&gt; in it.</p><p class="post">Hello, &lt;i&gt;world&lt;/i&gt;.</p><p class="state">Summarized (asked once)</p></article>"#;
    assert!(
        page.contains(shown),
        "the page does not show {shown}\n{page}"
    );

    // A model that fails, and one that writes nothing: asked 3 times (max_retries(2)), then given up through the dead
    // letter queue. dev/ai.json tells these calls by the text of the post
    assert_eq!(site.send("The model is busy today.").0, 303);
    assert_eq!(site.send("The model says nothing.").0, 303);
    let all = [
        post(1, "done", 1, Some(SUMMARY)),
        post(2, "given up", 3, None),
        post(3, "given up", 3, None),
    ];
    wait_for_posts(&all);

    // A second delivery of a finished message is no second call
    let (status, output) = hermet_dev(&["queue", "SUMMARIZE", r#"{"id":1}"#]);
    assert_eq!(status, 0, "{output}");
    assert_eq!(posts(), all);

    // Two deliveries that overlap. While one attempt holds a post, another delivery does not ask the model: it is tried
    // again (3 times at once here, a minute apart on Cloudflare), and the count stays at the one attempt
    sql(
        "INSERT INTO posts (id, text) VALUES (4, 'Asked for twice.')",
        &[],
    );
    assert_eq!(
        sql(claim::TAKE, &["4", &claim::SECONDS.to_string()])[0]["asked"],
        1
    );
    let (status, output) = hermet_dev(&["queue", "SUMMARIZE", r#"{"id":4}"#]);
    assert_eq!(status, 1, "{output}");
    wait_for_posts_from(4, &[post(4, "given up", 1, None)]);
    // The attempt that holds it can still save its summary
    sql(claim::SAVE, &["4", "1", "'late'"]);
    assert_eq!(posts_from(4), [post(4, "done", 1, Some("late"))]);

    // An attempt that was stopped, or takes too long, holds the post no longer than its time. The next one takes it, and
    // from then on the first can neither save its answer nor release the post
    sql("INSERT INTO posts (id, text) VALUES (5, 'Slow.')", &[]);
    assert_eq!(sql(claim::TAKE, &["5", "0"])[0]["asked"], 1);
    assert_eq!(sql(claim::TAKE, &["5", "60"])[0]["asked"], 2);
    sql(claim::SAVE, &["5", "1", "'old'"]);
    sql(claim::RELEASE, &["5", "1"]);
    assert_eq!(posts_from(5), [post(5, "waiting", 2, None)]);
    assert!(sql(claim::TAKE, &["5", "60"]).is_empty());
    assert_eq!(sql(claim::WAITS, &["5"]).len(), 1);
    // The second released it, so a delivery asks the model at once
    sql(claim::RELEASE, &["5", "2"]);
    assert_eq!(hermet_dev(&["queue", "SUMMARIZE", r#"{"id":5}"#]).0, 0);
    assert_eq!(posts_from(5), [post(5, "done", 3, Some(SUMMARY))]);

    // The brake: 5 posts a minute for one client (the two refused ones counted), so a sixth within a minute is refused.
    // The count starts again with each minute of the clock, so it may take a few more
    assert!((0..12).any(|_| site.send(" ").0 == 429));
}

/// The site over HTTP.
struct Site {
    url: String,
    http: ureq::Agent,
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

    /// Sends the form as a browser does: the status, where the answer leads, and the response body.
    fn send(&self, text: &str) -> (u16, Option<String>, String) {
        let mut answer = self
            .http
            .post(format!("{}/", self.url))
            .header("origin", &self.url)
            .send_form([("text", text)])
            .unwrap();
        let status = answer.status().as_u16();
        let location = answer
            .headers()
            .get("location")
            .map(|value| value.to_str().unwrap().to_string());
        let body = answer.body_mut().read_to_string().unwrap();
        (status, location, body)
    }

    fn page(&self) -> String {
        let mut answer = self.http.get(format!("{}/", self.url)).call().unwrap();
        assert_eq!(answer.status(), 200);
        answer.body_mut().read_to_string().unwrap()
    }
}

/// A row of the table `posts`, without its text.
#[derive(Debug, PartialEq)]
struct Post {
    id: u64,
    state: String,
    asked: u64,
    summary: Option<String>,
}

fn post(id: u64, state: &str, asked: u64, summary: Option<&str>) -> Post {
    Post {
        id,
        state: state.to_string(),
        asked,
        summary: summary.map(str::to_string),
    }
}

/// Runs one statement on the local D1 with `hermet dev d1`, with the values written in the place of `?1`, `?2`, …
fn sql(statement: &str, values: &[&str]) -> Vec<serde_json::Value> {
    let statement = values
        .iter()
        .enumerate()
        .fold(statement.to_string(), |s, (i, value)| {
            s.replace(&format!("?{}", i + 1), value)
        });
    let (status, output) = hermet_dev(&["d1", "POSTS", &statement]);
    assert_eq!(status, 0, "{output}");
    let results: serde_json::Value =
        serde_json::from_str(&output).unwrap_or_else(|e| panic!("{e}: {output}"));
    results[0]["results"]
        .as_array()
        .unwrap_or_else(|| panic!("no rows: {output}"))
        .clone()
}

/// The table `posts`.
fn posts() -> Vec<Post> {
    posts_from(1)
}

/// The rows of the table `posts` from this number on.
fn posts_from(id: u64) -> Vec<Post> {
    let rows = sql(
        "SELECT id, state, asked, summary FROM posts WHERE id >= ?1 ORDER BY id",
        &[&id.to_string()],
    );
    rows.iter()
        .map(|row| {
            post(
                row["id"].as_u64().unwrap(),
                row["state"].as_str().unwrap(),
                row["asked"].as_u64().unwrap(),
                row["summary"].as_str(),
            )
        })
        .collect()
}

/// The consumers run after the form's answer, so the table is read until it says what is expected.
fn wait_for_posts(expected: &[Post]) {
    wait_for_posts_from(1, expected);
}

fn wait_for_posts_from(id: u64, expected: &[Post]) {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let now = posts_from(id);
        if now == expected {
            return;
        }
        assert!(
            Instant::now() < end,
            "after 30 seconds the posts are\n{now:#?}\nand not\n{expected:#?}"
        );
        sleep(Duration::from_millis(200));
    }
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
