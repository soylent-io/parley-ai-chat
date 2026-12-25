//! Helpers for the tests of several modules.

use std::time::Duration;

use iced::Task;
use iced::advanced::renderer::Headless;
use iced::futures::StreamExt;
use iced_test::runtime::{Action, task};

/// Draws without a window.
pub async fn renderer() -> iced::Renderer {
    let font = iced::Font::default();
    let renderer = <iced::Renderer as Headless>::new(font, iced::Pixels(14.0), Some("tiny-skia"));
    renderer.await.unwrap()
}

/// The first message of the task and when it came.
pub async fn first_message<T: Send + 'static>(task: Task<T>) -> (T, Duration) {
    let start = tokio::time::Instant::now();
    match task::into_stream(task).unwrap().next().await {
        Some(Action::Output(message)) => (message, start.elapsed()),
        _ => panic!("no message"),
    }
}
