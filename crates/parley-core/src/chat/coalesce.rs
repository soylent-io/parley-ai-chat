//! Fewer, larger steps for the UI.

use std::time::Duration;

use futures::stream::BoxStream;
use futures::{FutureExt, Stream, StreamExt};
use tokio::time::Instant;

use crate::llm::{ChatEvent, ErrorKind, NetworkError, ProviderError};

/// At most one [`Batch`] per interval, so one redraw.
const UI_INTERVAL: Duration = Duration::from_millis(50);

/// What arrived since the last batch. Like the events it shows message text:
/// never log it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Batch {
    /// In order, with consecutive deltas of the same kind merged.
    pub events: Vec<ChatEvent>,
    /// Ended the stream, after `events`.
    pub error: Option<ProviderError>,
}

/// Groups the events of a reply. The first one is passed on at once. The last
/// batch, sent without delay, has [`ChatEvent::Done`] or an error.
pub fn coalesce(
    mut events: BoxStream<'static, Result<ChatEvent, ProviderError>>,
) -> impl Stream<Item = Batch> + Send + 'static {
    async_stream::stream! {
        let mut batch = Batch::default();
        let mut due = Instant::now();
        loop {
            let next = events.next().map(|event| {
                // Ending without `Done` is against the contract of `ChatProtocol`.
                event.unwrap_or_else(|| Err(ErrorKind::Network(NetworkError::Closed).into()))
            });
            let event = if batch.events.is_empty() {
                Some(next.await)
            } else {
                // `None` once the batch is due.
                tokio::time::timeout_at(due, next).await.ok()
            };
            match event {
                None => {}
                Some(Ok(event)) => {
                    let done = matches!(event, ChatEvent::Done { .. });
                    push(&mut batch.events, event);
                    if done {
                        yield batch;
                        return;
                    }
                }
                Some(Err(error)) => {
                    batch.error = Some(error);
                    yield batch;
                    return;
                }
            }
            let now = Instant::now();
            if now >= due {
                yield std::mem::take(&mut batch);
                due = now + UI_INTERVAL;
            }
        }
    }
}

fn push(events: &mut Vec<ChatEvent>, event: ChatEvent) {
    match (events.last_mut(), event) {
        (Some(ChatEvent::TextDelta(text)), ChatEvent::TextDelta(more))
        | (Some(ChatEvent::ThinkingDelta(text)), ChatEvent::ThinkingDelta(more)) => {
            text.push_str(&more);
        }
        (_, event) => events.push(event),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::StopReason;

    fn text(text: &str) -> ChatEvent {
        ChatEvent::TextDelta(text.into())
    }

    fn done() -> ChatEvent {
        ChatEvent::Done {
            stop_reason: StopReason::EndTurn,
        }
    }

    /// The batches and when they came, in ms, for events sent after a delay.
    async fn batches(
        events: Vec<(u64, Result<ChatEvent, ProviderError>)>,
    ) -> Vec<(u128, Vec<ChatEvent>, Option<ProviderError>)> {
        let start = Instant::now();
        let events = async_stream::stream! {
            for (delay, event) in events {
                tokio::time::sleep(Duration::from_millis(delay)).await;
                yield event;
            }
        };
        coalesce(events.boxed())
            .map(|batch| (start.elapsed().as_millis(), batch.events, batch.error))
            .collect()
            .await
    }

    #[tokio::test(start_paused = true)]
    async fn at_most_one_batch_per_interval() {
        let mut events: Vec<_> = ('a'..='t')
            .map(|c| (10, Ok(text(&c.to_string()))))
            .collect();
        events.push((10, Ok(done())));
        let batches = batches(events).await;
        assert_eq!(batches[0], (10, vec![text("a")], None));
        for pair in batches.windows(2) {
            let is_last = pair[1].1.contains(&done());
            assert!(is_last || pair[1].0 - pair[0].0 >= 50, "{batches:?}");
        }
        assert!(batches.len() <= 6, "{batches:?}");
        let all: String = batches
            .iter()
            .flat_map(|(_, events, _)| events)
            .filter_map(|event| match event {
                ChatEvent::TextDelta(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(all, "abcdefghijklmnopqrst");
    }

    #[tokio::test(start_paused = true)]
    async fn waiting_text_is_shown_when_nothing_follows() {
        let events = vec![(0, Ok(text("a"))), (10, Ok(text("b"))), (5000, Ok(done()))];
        assert_eq!(
            batches(events).await,
            [
                (0, vec![text("a")], None),
                (50, vec![text("b")], None),
                (5010, vec![done()], None),
            ]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn end_is_sent_at_once_with_what_is_left() {
        let error = ProviderError::from(ErrorKind::Overloaded);
        let closed = ErrorKind::Network(NetworkError::Closed);
        let thinking = ChatEvent::ThinkingDelta("t".into());
        for (end, last, expected) in [
            (Some(Ok(done())), vec![text("bc"), done()], None),
            (Some(Err(error.clone())), vec![text("bc")], Some(error)),
            (None, vec![text("bc")], Some(closed.into())),
        ] {
            let mut events = vec![
                (0, Ok(thinking.clone())),
                (1, Ok(text("b"))),
                (1, Ok(text("c"))),
            ];
            events.extend(end.map(|end| (1, end)));
            let batches = batches(events).await;
            assert_eq!(batches[0].1, std::slice::from_ref(&thinking));
            assert_eq!((&batches[1].1, &batches[1].2), (&last, &expected));
            assert!(batches[1].0 < 10);
            assert_eq!(batches.len(), 2);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn kinds_keep_their_order() {
        let thinking = |text: &str| ChatEvent::ThinkingDelta(text.into());
        let events = [
            text("0"),
            thinking("a"),
            thinking("b"),
            text("c"),
            thinking("d"),
            done(),
        ];
        let batches = batches(events.map(|event| (0, Ok(event))).into()).await;
        let all: Vec<_> = batches.into_iter().flat_map(|batch| batch.1).collect();
        assert_eq!(
            all,
            [text("0"), thinking("ab"), text("c"), thinking("d"), done()]
        );
    }
}
