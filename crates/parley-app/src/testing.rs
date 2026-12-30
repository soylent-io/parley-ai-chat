//! Helpers for the tests of several modules.

use std::time::Duration;

use iced::advanced::renderer::Headless;
use iced::advanced::shell;
use iced::futures::StreamExt;
use iced::{Event, Task, mouse, window};
use iced_test::runtime::user_interface::{Cache, UserInterface};
use iced_test::runtime::{Action, task};

use crate::app::{App, Message};

/// Draws without a window.
pub async fn renderer() -> iced::Renderer {
    let settings = iced::advanced::renderer::Settings::default();
    let renderer = <iced::Renderer as Headless>::new(settings, Some("vello-cpu"));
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

/// Unlike the simulator, keeps the state of the widgets from view to view.
pub struct Screen {
    renderer: iced::Renderer,
    cache: Cache,
}

impl Screen {
    pub async fn new() -> Self {
        Self {
            renderer: renderer().await,
            cache: Cache::default(),
        }
    }

    /// Draws the app, runs the operation and sends the events.
    pub fn show(
        &mut self,
        app: &App,
        window: window::Id,
        operation: Option<&mut dyn iced::advanced::widget::Operation>,
        cursor: mouse::Cursor,
        events: impl IntoIterator<Item = Event>,
    ) -> Vec<Message> {
        let mut ui = UserInterface::build(
            app.view(window),
            crate::geometry::DEFAULT_SIZE,
            std::mem::take(&mut self.cache),
            &mut self.renderer,
        );
        if let Some(operation) = operation {
            ui.operate(&self.renderer, operation);
        }
        let redraw = window::Event::RedrawRequested(std::time::Instant::now());
        let events: Vec<_> = std::iter::once(Event::Window(redraw))
            .chain(events)
            .collect();
        let mut messages = shell::Bus::new();
        let _ = ui.update(
            &window::Headless,
            &shell::Waker::noop(),
            &events,
            cursor,
            &mut self.renderer,
            &mut messages,
        );
        self.cache = ui.into_cache();
        messages.drain().map(|(message, _)| message).collect()
    }
}
