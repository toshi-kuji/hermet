//! What a handler sends to a queue with: the workers-rs queue, kept to the type of the queue's messages.

use std::marker::PhantomData;

use serde::Serialize;
use worker::{BatchSendMessage, Result, SendMessage};

/// What a queue that carries `T` can be sent: a `T` or a `&T`. The two are all there are; a site does not implement it.
#[diagnostic::on_unimplemented(
    message = "this queue carries `{T}`, and what is sent is `{Self}`",
    label = "not a message of this queue",
    note = "the type of a queue's messages is said once, in `hermet::bindings!`, and its consumer reads that type"
)]
pub trait MessageOf<T>: Serialize + sealed::Sealed<T> {}

impl<T: Serialize> MessageOf<T> for T {}
impl<T: Serialize> MessageOf<T> for &T {}

mod sealed {
    pub trait Sealed<T> {}
    impl<T> Sealed<T> for T {}
    impl<T> Sealed<T> for &T {}
}

/// Sends messages of the type `T` to a queue: what `ctx.queue(bindings::JOBS)?` returns.
///
/// The type is the one the site gave the queue in [`bindings!`](crate::bindings), and the queue's consumer
/// (`App::consumer`) reads the same one. Sending another type does not compile:
///
/// ```no_run
/// # #[derive(serde::Serialize)] struct Notify { post_id: u32 }
/// const JOBS: hermet::Queue<Notify> = hermet::Queue::binding("JOBS");
/// async fn tell(ctx: hermet::context::Webhook) -> hermet::Result<()> {
///     let jobs = ctx.queue(JOBS)?;
///     // One message, borrowed or owned
///     jobs.send(&Notify { post_id: 7 }).await?;
///     jobs.send(Notify { post_id: 7 }).await?;
///     // One that waits before its first delivery
///     jobs.send(worker::MessageBuilder::new(&Notify { post_id: 7 }).delay_seconds(60).build()).await?;
///     // Several at once, and a batch that waits
///     jobs.send_batch([Notify { post_id: 7 }, Notify { post_id: 8 }]).await?;
///     jobs.send_batch(&vec![Notify { post_id: 7 }]).await?;
///     jobs.send_batch(worker::BatchMessageBuilder::new().message(Notify { post_id: 7 }).delay_seconds(60).build()).await
/// }
/// ```
///
/// ```compile_fail,E0277
/// # #[derive(serde::Serialize)] struct Notify { post_id: u32 }
/// # #[derive(serde::Serialize)] struct Other { post_id: u32 }
/// # const JOBS: hermet::Queue<Notify> = hermet::Queue::binding("JOBS");
/// async fn tell(ctx: hermet::context::Webhook) -> hermet::Result<()> { ctx.queue(JOBS)?.send(&Other { post_id: 7 }).await }
/// ```
///
/// ```compile_fail,E0277
/// # #[derive(serde::Serialize)] struct Notify { post_id: u32 }
/// # #[derive(serde::Serialize)] struct Other { post_id: u32 }
/// # const JOBS: hermet::Queue<Notify> = hermet::Queue::binding("JOBS");
/// async fn tell(ctx: hermet::context::Webhook) -> hermet::Result<()> { ctx.queue(JOBS)?.send_batch([Other { post_id: 7 }]).await }
/// ```
///
/// ```compile_fail,E0277
/// # #[derive(serde::Serialize)] struct Notify { post_id: u32 }
/// # #[derive(serde::Serialize)] struct Other { post_id: u32 }
/// # const JOBS: hermet::Queue<Notify> = hermet::Queue::binding("JOBS");
/// // Nor with a delay
/// async fn tell(ctx: hermet::context::Webhook) -> hermet::Result<()> { ctx.queue(JOBS)?.send(worker::MessageBuilder::new(&Other { post_id: 7 }).delay_seconds(60).build()).await }
/// ```
///
/// ```compile_fail,E0308
/// // A plain name says nothing about the messages
/// fn tell(ctx: hermet::context::Webhook) { let _ = ctx.queue("JOBS"); }
/// ```
///
/// A consumer that takes another type does not compile either:
///
/// ```compile_fail,E0308
/// # #[derive(serde::Deserialize)] struct Notify { post_id: u32 }
/// # #[derive(serde::Deserialize)] struct Other { post_id: u32 }
/// const NOTIFY: hermet::Consumer<Notify> = hermet::Consumer::of("NOTIFY", "my-site-jobs");
/// async fn notify(_ctx: hermet::context::Queue, _job: Other) -> Result<(), hermet::Retry> { Ok(()) }
/// fn add(app: hermet::App) -> hermet::App { app.consumer(NOTIFY, notify) }
/// ```
pub struct QueueSender<T> {
    queue: worker::Queue,
    message: PhantomData<fn(T)>,
}

impl<T> QueueSender<T> {
    pub(crate) fn new(queue: worker::Queue) -> Self {
        QueueSender {
            queue,
            message: PhantomData,
        }
    }

    /// Sends one message as JSON: a `T`, a `&T`, or either in a `worker::MessageBuilder` (a delay before the first
    /// delivery).
    ///
    /// Leave the builder's `content_type` as it is: JSON is the one form a consumer reads.
    pub async fn send<M: MessageOf<T>>(&self, message: impl Into<SendMessage<M>>) -> Result<()> {
        self.queue.send(message).await
    }

    /// Sends several messages at once: whatever can be iterated over with items that [`QueueSender::send`] takes, or a
    /// batch made with `worker::BatchMessageBuilder` (a delay for all of them).
    pub async fn send_batch<M: MessageOf<T>>(
        &self,
        messages: impl Into<BatchSendMessage<M>>,
    ) -> Result<()> {
        self.queue.send_batch(messages).await
    }

    /// The workers-rs queue, with nothing checked: for its `metrics()`, and for `send_raw` and `send_raw_batch`, which
    /// send a JavaScript value.
    ///
    /// Those can send a value serialized with v8 (`QueueContentType::V8`), for what JSON cannot carry. That is outside
    /// what Hermet handles: a consumer reads the body through `JSON.stringify`, so a `Uint8Array` arrives as an object
    /// of indexes and a `Map` or a `Set` as `{}`, a `BigInt` is not read at all (the message is retried), and
    /// `hermet dev` refuses a v8 message when it is sent.
    pub fn untyped(self) -> worker::Queue {
        self.queue
    }
}
