//! `target::QueueConsumer` as code outside Hermet uses it: the public API that 0.11.0 has (review of #306). A field
//! added to the struct would stop this file from compiling. The settings added after 0.11.0 are in
//! `QueueConsumerSettings`, which is `#[non_exhaustive]`: it is made with `default()` and its fields are set.

use hermet_build::target::{QueueConsumer, QueueConsumerSettings, Resolved};

#[test]
fn queue_consumer_keeps_the_fields_of_0_11() {
    // A struct literal with the six fields, and nothing else
    let c = QueueConsumer {
        consumer: "NOTIFY".to_string(),
        queue: "my-site-jobs".to_string(),
        max_batch_size: Some(25),
        max_batch_timeout: Some(2),
        max_retries: Some(3),
        dead_letter_queue: Some("my-site-jobs-dead".to_string()),
    };
    // An exhaustive pattern over the same six
    let QueueConsumer {
        consumer,
        queue,
        max_batch_size,
        max_batch_timeout,
        max_retries,
        dead_letter_queue,
    } = c.clone();
    assert_eq!(
        (
            consumer.as_str(),
            queue.as_str(),
            max_batch_size,
            max_batch_timeout,
            max_retries,
            dead_letter_queue.as_deref()
        ),
        (
            "NOTIFY",
            "my-site-jobs",
            Some(25),
            Some(2),
            Some(3),
            Some("my-site-jobs-dead")
        )
    );
    // The body of 0.11.0, with the settings QueueConsumer has
    assert_eq!(
        c.api_json("my-site"),
        r#"{"type":"worker","script_name":"my-site","settings":{"batch_size":25,"max_retries":3,"max_wait_time_ms":2000},"dead_letter_queue":"my-site-jobs-dead"}"#
    );
    // The signatures of 0.11.0
    let _: fn(&QueueConsumer, &str) -> String = QueueConsumer::api_json;
    let _: fn(&Resolved) -> Vec<QueueConsumer> = Resolved::queue_consumers;
}

#[test]
fn the_later_settings_go_with_the_body() {
    let c = QueueConsumer {
        consumer: "NOTIFY".to_string(),
        queue: "jobs".to_string(),
        max_batch_size: None,
        max_batch_timeout: None,
        max_retries: Some(2),
        dead_letter_queue: None,
    };
    let mut more = QueueConsumerSettings::default();
    more.max_concurrency = Some(1);
    more.retry_delay = Some(30);
    assert_eq!(
        c.api_json_with("my-site", &more),
        r#"{"type":"worker","script_name":"my-site","settings":{"max_retries":2,"max_concurrency":1,"retry_delay":30}}"#
    );
    // Without them, the same body as api_json
    assert_eq!(
        c.api_json_with("my-site", &QueueConsumerSettings::default()),
        c.api_json("my-site")
    );
}
