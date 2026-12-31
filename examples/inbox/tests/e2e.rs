//! Email that arrives, tested against `hermet dev`. Nothing reaches Cloudflare, and no email is sent or received.
//!
//! ```sh
//! hermet dev exec --fresh -- cargo test --test e2e -- --ignored
//! ```
//!
//! `hermet dev exec` builds and starts the site, runs the command after `--` once the site answers, stops the site, and
//! ends with the command's exit status. The test hands messages to the site with `hermet dev email`, and looks at what
//! the site kept with `hermet dev d1` and `hermet dev r2`.
//!
//! It is one test because its steps share the site's database: each step starts from the rows the one before left.

use std::{
    path::PathBuf,
    process::Command,
    thread::sleep,
    time::{Duration, Instant},
};

const RUN_WITH: &str = "hermet dev exec --fresh -- cargo test --test e2e -- --ignored";
const INBOX: &str = "inbox@example.com";

#[test]
#[ignore = "needs the site running: hermet dev exec --fresh -- cargo test --test e2e -- --ignored"]
fn email_is_stored_once_and_read_afterwards() {
    let Ok(url) = std::env::var("HERMET_DEV_URL") else {
        panic!("HERMET_DEV_URL is not set: this test needs the site running. Run it with:\n  {RUN_WITH}");
    };
    assert_eq!(
        rows(),
        [],
        "the local storage is not empty. Run the test with --fresh:\n  {RUN_WITH}"
    );

    // A message with every byte in it, larger than one piece of the stream: it is in R2 as it was sent
    let mut first = b"Message-ID: <1@visitor.example>\r\nSubject: Hello\r\n\r\n".to_vec();
    first.extend((0..300_000u32).map(|i| (i % 256) as u8));
    let (status, output) = email(&first, "a@visitor.example", INBOX);
    assert_eq!(status, 0, "{output}");
    assert!(
        output.contains(
            "Done: the site accepted the message (from a@visitor.example, to inbox@example.com)"
        ),
        "{output}"
    );
    wait_for(&[row(1, first.len(), "read")]);
    assert!(
        stored(1) == first,
        "the message in R2 is not the one that was sent"
    );

    // The same message again: accepted, and nothing is stored a second time. The address is the same in other letters
    let (status, output) = email(&first, "a@visitor.example", "Inbox@Example.com");
    assert_eq!(status, 0, "{output}");
    assert_eq!(rows(), [row(1, first.len(), "read")]);

    // A message whose first delivery ended before it was stored: the next one finishes it, under the same number. Its bytes
    // are not the same (a server on the way added a header), and the row has the size of what is in R2
    let again = [b"Received: from relay.example\r\n", &first[..]].concat();
    let (status, output) = hermet_dev(&[
        "d1",
        "DB",
        "UPDATE messages SET state = 'arriving' WHERE id = 1",
    ]);
    assert_eq!(status, 0, "{output}");
    assert_eq!(hermet_dev(&["r2", "MAIL", "delete", "messages/1.eml"]).0, 0);
    let (status, output) = email(&again, "a@visitor.example", INBOX);
    assert_eq!(status, 0, "{output}");
    wait_for(&[row(1, again.len(), "read")]);
    assert!(stored(1) == again);
    // Once it is stored, a delivery with other bytes changes nothing
    let (status, output) = email(&first, "a@visitor.example", INBOX);
    assert_eq!(status, 0, "{output}");
    assert_eq!(rows(), [row(1, again.len(), "read")]);
    assert!(stored(1) == again);

    // The same Message-ID from another sender is another message. Without a Message-ID, every message is a new one
    // (The numbers 2 to 4 are passed over: SQLite counts on for an INSERT that finds its row there)
    let bare = b"Subject: No ID\n\nHello\n";
    for (message, from) in [
        (&first[..], "b@visitor.example"),
        (bare, "c@visitor.example"),
        (bare, "c@visitor.example"),
    ] {
        let (status, output) = email(message, from, INBOX);
        assert_eq!(status, 0, "{output}");
    }
    let four = [
        row(1, again.len(), "read"),
        row(5, first.len(), "read"),
        row(6, bare.len(), "read"),
        row(7, bare.len(), "read"),
    ];
    wait_for(&four);

    // Another address: rejected for good, with the reason the sender is told
    let (status, output) = email(bare, "a@visitor.example", "other@example.com");
    assert_eq!(status, 1, "{output}");
    assert!(
        output.contains("the site rejected the message for good: There is no such address here"),
        "{output}"
    );
    assert_eq!(rows(), four);

    // The page shows the number, the size and the state, and nothing that a message says
    let mut answer = ureq::Agent::from(ureq::Agent::config_builder().proxy(None).build())
        .get(format!("{url}/"))
        .call()
        .unwrap();
    let page = answer.body_mut().read_to_string().unwrap();
    assert!(page.contains(&format!(r#"<tr data-state="read"><td>1</td><td>{}</td><td><span class="state">Read</span></td></tr>"#, again.len())), "{page}");
    assert!(
        !page.contains("Hello") && !page.contains("visitor.example"),
        "{page}"
    );

    // The brake: ten a minute from one address. A message over it is a temporary failure and leaves no row. The minute
    // can turn once meanwhile, so 21 messages are sent: one of them is over the limit in either case
    let mut accepted = 0;
    let refused = (0..21).find_map(|_| match email(bare, "many@visitor.example", INBOX) {
        (0, _) => {
            accepted += 1;
            None
        }
        refused => Some(refused),
    });
    let (status, output) = refused.expect("21 messages in a row were accepted");
    assert_eq!(status, 1, "{output}");
    assert!(
        output.contains("the site did not accept the message for now (a temporary failure"),
        "{output}"
    );
    assert_eq!(rows().len(), four.len() + accepted);
}

/// Hands one message to the site: the exit status and the output of `hermet dev email`.
fn email(message: &[u8], from: &str, to: &str) -> (i32, String) {
    let file = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("message.eml");
    std::fs::write(&file, message).unwrap();
    hermet_dev(&["email", file.to_str().unwrap(), "--from", from, "--to", to])
}

/// A message as it is in the local R2.
fn stored(id: u64) -> Vec<u8> {
    let output = Command::new("hermet")
        .args(["dev", "r2", "MAIL", "get", &format!("messages/{id}.eml")])
        .output()
        .expect("cannot run hermet");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    output.stdout
}

/// A row of the table `messages`.
#[derive(Debug, PartialEq)]
struct Row {
    id: u64,
    size: usize,
    state: String,
}

fn row(id: u64, size: usize, state: &str) -> Row {
    Row {
        id,
        size,
        state: state.to_string(),
    }
}

/// The table `messages`, read with `hermet dev d1`.
fn rows() -> Vec<Row> {
    let (status, output) = hermet_dev(&[
        "d1",
        "DB",
        "SELECT id, size, state FROM messages ORDER BY id",
    ]);
    assert_eq!(status, 0, "{output}");
    let results: serde_json::Value =
        serde_json::from_str(&output).unwrap_or_else(|e| panic!("{e}: {output}"));
    let rows = results[0]["results"]
        .as_array()
        .unwrap_or_else(|| panic!("no rows: {output}"));
    rows.iter()
        .map(|r| {
            row(
                r["id"].as_u64().unwrap(),
                r["size"].as_u64().unwrap() as usize,
                r["state"].as_str().unwrap(),
            )
        })
        .collect()
}

/// The consumer runs after the message is accepted, so the table is read until it says what is expected.
fn wait_for(expected: &[Row]) {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let now = rows();
        if now == expected {
            return;
        }
        assert!(
            Instant::now() < end,
            "after 30 seconds the messages are\n{now:#?}\nand not\n{expected:#?}"
        );
        sleep(Duration::from_millis(200));
    }
}

/// `hermet dev <args>` on the running site. Cargo runs a test in the folder of its package, which is the site's.
fn hermet_dev(args: &[&str]) -> (i32, String) {
    let output = Command::new("hermet")
        .arg("dev")
        .args(args)
        .output()
        .expect("cannot run hermet");
    let text = [output.stdout, output.stderr].concat();
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&text).into_owned(),
    )
}
