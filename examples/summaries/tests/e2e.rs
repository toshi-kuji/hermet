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
fn a_post_gets_its_summary_or_is_given_up() {
    let Ok(url) = std::env::var("HERMET_DEV_URL") else {
        panic!("HERMET_DEV_URL is not set: this test needs the site running. Run it with:\n  {RUN_WITH}");
    };
    let site = Site::at(&url);
    assert_eq!(posts(), [], "the local storage is not empty. Run the test with --fresh:\n  {RUN_WITH}");

    // Refused before the queue and the model
    assert_eq!(site.send(" ").0, 400);
    assert_eq!(site.send(&"a".repeat(2001)).0, 400);

    // The form answers at once with a redirect, and the summary is saved afterwards. The model is asked once
    const SUMMARY: &str = "A summary written in dev/ai.json, with <b>HTML</b> in it.";
    assert_eq!(site.send("Hello, <i>world</i>."), (303, Some("/".to_string())));
    wait_for_posts(&[post(1, "done", 1, Some(SUMMARY))]);
    // What the visitor and the model wrote is text on the page
    let page = site.page();
    let shown = r#"<article class="card" data-state="done"><p class="summary">A summary written in dev/ai.json, with &lt;b&gt;HTML&lt;/b&gt; in it.</p><p class="post">Hello, &lt;i&gt;world&lt;/i&gt;.</p><p class="state">Summarized (asked once)</p></article>"#;
    assert!(page.contains(shown), "the page does not show {shown}\n{page}");

    // A model that fails, and one that writes nothing: asked 3 times (max_retries(2)), then given up through the dead
    // letter queue. dev/ai.json tells these calls by the text of the post
    assert_eq!(site.send("The model is busy today.").0, 303);
    assert_eq!(site.send("The model says nothing.").0, 303);
    let all = [post(1, "done", 1, Some(SUMMARY)), post(2, "given up", 3, None), post(3, "given up", 3, None)];
    wait_for_posts(&all);

    // A second delivery of a finished message is no second call
    let (status, output) = hermet_dev(&["queue", "SUMMARIZE", r#"{"id":1}"#]);
    assert_eq!(status, 0, "{output}");
    assert_eq!(posts(), all);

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
        let config = ureq::Agent::config_builder().max_redirects(0).http_status_as_error(false).proxy(None).timeout_global(Some(Duration::from_secs(30)));
        Site { url: url.to_string(), http: config.build().into() }
    }

    /// Sends the form as a browser does: the status, and where the answer leads.
    fn send(&self, text: &str) -> (u16, Option<String>) {
        let answer = self.http.post(format!("{}/", self.url)).header("origin", &self.url).send_form([("text", text)]).unwrap();
        (answer.status().as_u16(), answer.headers().get("location").map(|value| value.to_str().unwrap().to_string()))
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
    Post { id, state: state.to_string(), asked, summary: summary.map(str::to_string) }
}

/// The table `posts`, read with `hermet dev d1`.
fn posts() -> Vec<Post> {
    let (status, output) = hermet_dev(&["d1", "POSTS", "SELECT id, state, asked, summary FROM posts ORDER BY id"]);
    assert_eq!(status, 0, "{output}");
    let results: serde_json::Value = serde_json::from_str(&output).unwrap_or_else(|e| panic!("{e}: {output}"));
    let rows = results[0]["results"].as_array().unwrap_or_else(|| panic!("no rows: {output}"));
    rows.iter().map(|row| post(row["id"].as_u64().unwrap(), row["state"].as_str().unwrap(), row["asked"].as_u64().unwrap(), row["summary"].as_str())).collect()
}

/// The consumers run after the form's answer, so the table is read until it says what is expected.
fn wait_for_posts(expected: &[Post]) {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let now = posts();
        if now == expected {
            return;
        }
        assert!(Instant::now() < end, "after 30 seconds the posts are\n{now:#?}\nand not\n{expected:#?}");
        sleep(Duration::from_millis(200));
    }
}

/// `hermet dev <args>` on the running site. Cargo runs a test in the folder of its package, which is the site's.
fn hermet_dev(args: &[&str]) -> (i32, String) {
    let output = Command::new("hermet").arg("dev").args(args).args(["--mode", "local"]).output().expect("cannot run hermet");
    let text = [output.stdout, output.stderr].concat();
    (output.status.code().unwrap_or(-1), String::from_utf8_lossy(&text).into_owned())
}
