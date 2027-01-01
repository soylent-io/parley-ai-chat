//! The chat in the app, with a real store and a fake provider.

mod attachments;
mod downloads;
mod editing;
mod formulas;
mod header;
mod matches;
mod pane;
mod requests;
mod resources;
mod servers;
mod tools;
mod updates;

use std::collections::VecDeque;
use std::sync::Mutex;

use futures::channel::mpsc::{UnboundedSender, unbounded};
use futures::stream::SelectAll;
use iced::clipboard::{Content, Error as ClipboardError};
use iced::window;
use iced_test::runtime::{
    Action as RuntimeAction, clipboard as runtime_clipboard, task::into_stream,
    window as runtime_window,
};
use parley_core::clock::{FakeClock, SystemClock};
use parley_core::dirs::AppDirs;
use parley_core::domain::{MessagePart, Usage};
use parley_core::endpoint::{EndpointId, PresetId, Protocol};
use parley_core::llm::{
    ApiKey, Capabilities, ChatMessage as RequestMessage, ChatProtocol, ChatRequest, ErrorKind,
    ModelInfo, ProviderError, StopReason,
};
use parley_core::store::SessionFilter;
use parley_core::tools::FakeToolRegistry;
use parley_platform::clipboard::FakeClipboard;
use parley_platform::dialogs::FakeFileDialog;
use parley_platform::opener::RecordingOpener;
use parley_platform::secrets::{MemorySecretStore, SecretError, SecretStore};
use parley_providers::find_model;

use super::*;
use crate::app::{self, App, Deps, WindowKind};
use crate::services::{Backend, SignInEvent};
use crate::sidebar;
use crate::testing::first_message;
use crate::ui::confirm::Choice;
use crate::ui::icons;
use crate::updates::tests::FakeUpdater;

type Answer = Result<ChatEvent, ProviderError>;

type Listed = Result<Vec<ModelInfo>, ProviderError>;

/// Records the requests; the test sends the answers.
#[derive(Clone, Default)]
struct FakeProvider {
    sent: Arc<Mutex<Vec<Sent>>>,
    /// Of the models that are not listed.
    unlisted: Arc<Mutex<Capabilities>>,
    /// What the model list requests get; then empty lists.
    lists: Arc<Mutex<VecDeque<Listed>>>,
    /// How many model lists were requested.
    listings: Arc<Mutex<usize>>,
}

struct Sent {
    endpoint: EndpointId,
    request: ChatRequest,
    answer: UnboundedSender<Answer>,
}

struct FakeProtocol {
    endpoint: Endpoint,
    listed: Option<Vec<ModelInfo>>,
    provider: FakeProvider,
}

impl Backend for FakeProvider {
    fn protocol(
        &self,
        endpoint: &Endpoint,
        _key: Option<ApiKey>,
        listed: Option<Vec<ModelInfo>>,
    ) -> Arc<dyn ChatProtocol> {
        Arc::new(FakeProtocol {
            endpoint: endpoint.clone(),
            listed,
            provider: self.clone(),
        })
    }

    fn sign_in(&self) -> BoxStream<'static, SignInEvent> {
        stream::empty().boxed()
    }
}

#[async_trait::async_trait]
impl ChatProtocol for FakeProtocol {
    fn capabilities(&self, model: &str) -> Capabilities {
        let listed = self.listed.as_deref().unwrap_or_default();
        let listed = find_model(listed, model).and_then(|listed| listed.capabilities.clone());
        listed.unwrap_or_else(|| self.provider.unlisted.lock().unwrap().clone())
    }

    async fn verify(&self) -> Result<(), ProviderError> {
        Ok(())
    }

    async fn models(&self) -> Listed {
        *self.provider.listings.lock().unwrap() += 1;
        let list = self.provider.lists.lock().unwrap().pop_front();
        list.unwrap_or(Ok(vec![]))
    }

    fn stream(&self, request: ChatRequest) -> BoxStream<'static, Answer> {
        let (answer, answers) = unbounded();
        self.provider.sent.lock().unwrap().push(Sent {
            endpoint: self.endpoint.id.clone(),
            request,
            answer,
        });
        answers.boxed()
    }
}

fn endpoint(id: &str) -> Endpoint {
    Endpoint {
        id: id.into(),
        name: id.to_uppercase(),
        protocol: Protocol::Ollama,
        preset: PresetId::Ollama,
        base_url: "http://localhost:11434".into(),
        default_model: Some(format!("{id}-1")),
        needs_key: false,
    }
}

fn with_endpoints(ids: &[&str]) -> Settings {
    Settings {
        endpoints: ids.iter().map(|id| endpoint(id)).collect(),
        ..Settings::default()
    }
}

struct Fixture {
    /// Boxed: it is large for the futures of the tests.
    app: Box<App>,
    /// Stands still unless a test advances it.
    clock: Arc<FakeClock>,
    /// Without tools at first.
    tools: Arc<FakeToolRegistry>,
    window: window::Id,
    store: Store,
    provider: FakeProvider,
    opener: Arc<RecordingOpener>,
    dialogs: Arc<FakeFileDialog>,
    clipboard: Arc<FakeClipboard>,
    pdf: Arc<downloads::FakeRenderer>,
    math: formulas::FakeMath,
    copied_text: Option<String>,
    running: SelectAll<BoxStream<'static, RuntimeAction<Message>>>,
    /// Since the last [`Self::take_effects`].
    effects: Vec<Effect>,
    /// Those of the requests of servers.
    request_effects: Vec<crate::requests::Effect>,
    /// How often the app asked for the user's attention, and in which window.
    attention: Vec<Option<window::Id>>,
    dir: tempfile::TempDir,
}

impl Fixture {
    /// With the sessions made by `prepare`; the latest one is open and loaded.
    async fn new(settings: Settings, prepare: impl AsyncFnOnce(&Store)) -> Self {
        Self::with(settings, Arc::new(MemorySecretStore::default()), prepare).await
    }

    async fn with(
        settings: Settings,
        secrets: Arc<dyn SecretStore>,
        prepare: impl AsyncFnOnce(&Store),
    ) -> Self {
        Self::with_registry(settings, secrets, false, prepare).await
    }

    /// `has_mcp`: with the tools of the MCP servers, not the fake ones.
    async fn with_registry(
        settings: Settings,
        secrets: Arc<dyn SecretStore>,
        has_mcp: bool,
        prepare: impl AsyncFnOnce(&Store),
    ) -> Self {
        // Shared by all tests: they must not change while one measures text.
        static FONTS: std::sync::Once = std::sync::Once::new();
        FONTS
            .call_once(|| crate::ui::fonts::apply(&parley_core::settings::FontSettings::default()));
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        prepare(&store).await;
        let sessions = store.list_sessions(SessionFilter::Active, None, 1);
        let opens_one = !sessions.await.unwrap().sessions.is_empty();
        let provider = FakeProvider::default();
        let opener = Arc::new(RecordingOpener::default());
        let mut services = Services::new(
            secrets,
            Arc::new(provider.clone()),
            opener.clone(),
            parley_mcp::SearchPath::Process,
        );
        let dialogs = Arc::new(FakeFileDialog::default());
        services.dialogs = dialogs.clone();
        let clipboard = Arc::new(FakeClipboard::default());
        services.clipboard = clipboard.clone();
        let pdf = Arc::new(downloads::FakeRenderer::default());
        services.pdf = pdf.clone();
        let math = formulas::FakeMath::default();
        services.math = math.factory();
        let tools = Arc::new(FakeToolRegistry::default());
        if !has_mcp {
            services.tools = tools.clone();
        }
        let clock = Arc::new(FakeClock::new(SystemClock.now()));
        let mut fixture = Self {
            app: Box::new(App::new(Deps {
                settings,
                services,
                clock: clock.clone(),
                updater: Some(Arc::new(FakeUpdater::default())),
                ..Deps::new(&AppDirs::in_profile(dir.path()))
            })),
            clock,
            tools,
            window: window::Id::unique(),
            store: store.clone(),
            provider,
            opener,
            dialogs,
            clipboard,
            pdf,
            math,
            copied_text: None,
            running: SelectAll::new(),
            effects: vec![],
            request_effects: vec![],
            attention: vec![],
            dir,
        };
        fixture.send(Message::WindowOpened(WindowKind::Main, fixture.window));
        fixture.send(Message::ChatsOpened(Ok(store)));
        fixture
            .until(|f| f.app.sidebar().archived_count().is_some())
            .await;
        if opens_one {
            fixture.loaded().await;
        }
        fixture
    }

    /// An empty chat with endpoint "a".
    async fn chat() -> Self {
        let mut f = Self::new(with_endpoints(&["a"]), async |_| {}).await;
        f.new_chat().await;
        f
    }

    async fn new_chat(&mut self) {
        self.send(Message::Sidebar(sidebar::Action::NewChat));
        // Of the session that was open.
        self.until(|f| matches!(f.effects.last(), Some(Effect::FocusComposer)))
            .await;
        self.loaded().await;
    }

    /// Updates the app and starts the effects of the chat, the sidebar and
    /// the downloads.
    fn send(&mut self, message: Message) {
        for effect in self.app.update(message) {
            match &effect {
                app::Effect::Chat(chat) => {
                    self.effects.push(chat.clone());
                    // The tests send `SaveDue`.
                    if matches!(chat, Effect::SaveLater(..)) {
                        continue;
                    }
                }
                app::Effect::Requests(request) => self.request_effects.push(request.clone()),
                app::Effect::RequestAttention(window) => {
                    self.attention.push(*window);
                    continue;
                }
                app::Effect::Sidebar(_)
                | app::Effect::Models(_)
                | app::Effect::Downloads(_)
                | app::Effect::Servers(_) => {}
                _ => continue,
            }
            if let Some(actions) = into_stream(self.app.perform(vec![effect])) {
                self.running.push(actions);
            }
        }
    }

    fn act(&mut self, action: Action) {
        self.send(Message::Chat(action));
    }

    fn type_text(&mut self, text: &str) {
        let text = Arc::new(text.to_owned());
        self.act(Action::Edit(text_editor::Action::Edit(
            text_editor::Edit::Paste(text),
        )));
    }

    /// Handles the results of the running effects until the condition holds.
    async fn until(&mut self, condition: impl Fn(&Self) -> bool) {
        let start = std::time::Instant::now();
        while !condition(self) {
            let waited = start.elapsed();
            assert!(waited.as_secs() < 10, "the condition never holds");
            // An effect may do its work without a message.
            let action = tokio::time::timeout(Duration::from_millis(20), self.running.next());
            let Ok(action) = action.await else {
                continue;
            };
            match action {
                Some(RuntimeAction::Output(message)) => self.send(message),
                Some(RuntimeAction::Window(runtime_window::Action::Run(_, run))) => {
                    run(&window::Headless);
                }
                Some(RuntimeAction::Clipboard(runtime_clipboard::Action::Read {
                    channel, ..
                })) => {
                    let text = self
                        .copied_text
                        .clone()
                        .ok_or(ClipboardError::ContentNotAvailable);
                    let text = text.map(Content::Text);
                    channel.send(text).unwrap();
                }
                Some(_) => {}
                // The last effect may have ended without a message.
                None => assert!(condition(self), "nothing is running"),
            }
        }
    }

    /// Opens the session below in the sidebar.
    async fn next_session(&mut self) {
        let before = self.open().id;
        self.send(Message::Sidebar(sidebar::Action::Step(
            sidebar::Direction::Next,
        )));
        self.until(|f| f.app.chat().open_chat().is_some_and(|o| o.id != before))
            .await;
        self.loaded().await;
    }

    /// Opens a session and waits until it is loaded.
    async fn show(&mut self, session: SessionId) {
        self.select(session);
        self.until(|f| {
            f.app
                .chat()
                .open_chat()
                .is_some_and(|open| open.id == session)
        })
        .await;
        self.loaded().await;
    }

    async fn loaded(&mut self) {
        self.until(|f| {
            f.app
                .chat()
                .open_chat()
                .is_some_and(|open| open.settings.is_some())
        })
        .await;
    }

    /// Sends a message and waits for the request.
    async fn ask(&mut self, text: &str) {
        self.type_text(text);
        self.act(Action::Send);
        self.requested().await;
    }

    async fn requested(&mut self) {
        let count = self.provider.sent.lock().unwrap().len();
        self.until(|f| f.provider.sent.lock().unwrap().len() > count)
            .await;
    }

    /// From the provider, to its last request.
    fn answer(&self, answer: Answer) {
        let sent = self.provider.sent.lock().unwrap();
        sent.last().unwrap().answer.unbounded_send(answer).unwrap();
    }

    fn answer_text(&self, text: &str) {
        self.answer(Ok(ChatEvent::TextDelta(text.into())));
    }

    fn answer_done(&self) {
        self.answer(Ok(ChatEvent::Done {
            stop_reason: StopReason::EndTurn,
        }));
    }

    fn request(&self, index: usize) -> ChatRequest {
        self.provider.sent.lock().unwrap()[index].request.clone()
    }

    fn is_connected(&self) -> bool {
        let sent = self.provider.sent.lock().unwrap();
        !sent.last().unwrap().answer.is_closed()
    }

    fn open(&self) -> &OpenChat {
        self.app.chat().open_chat().unwrap()
    }

    fn last(&self) -> &MessageView {
        self.open().messages.last().unwrap()
    }

    fn texts(&self) -> Vec<String> {
        let messages = self.open().messages.iter();
        messages
            .map(|view| view.message.text().into_owned())
            .collect()
    }

    fn status(&self) -> &MessageStatus {
        &self.last().message.status
    }

    async fn stored(&self, session: SessionId) -> Vec<ChatMessage> {
        self.store.list_messages(session).await.unwrap()
    }

    /// The store has what is shown.
    async fn assert_stored(&self) {
        let shown = self.open().stored();
        let stored = self.stored(self.open().id).await;
        assert_eq!(shown.cloned().collect::<Vec<_>>(), stored);
    }

    /// The effects are those of opening it.
    fn reopen_window(&mut self) {
        self.send(Message::WindowClosed(self.window));
        self.take_effects();
        self.send(Message::WindowOpened(WindowKind::Main, self.window));
    }

    /// The fixture then shows and clicks the Settings window instead of the
    /// main one, whose id is returned.
    fn open_settings(&mut self) -> window::Id {
        self.send(Message::ShowWindow(WindowKind::Settings));
        let settings = window::Id::unique();
        self.send(Message::WindowOpened(WindowKind::Settings, settings));
        std::mem::replace(&mut self.window, settings)
    }

    fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    fn title(&self) -> Option<&str> {
        self.app.sidebar().selected()?.title.as_deref()
    }

    fn select(&mut self, session: SessionId) {
        self.send(Message::Sidebar(sidebar::Action::Select(session)));
    }
}

fn user(text: &str) -> NewMessage {
    NewMessage::text(Role::User, text)
}

fn reply(text: &str) -> NewMessage {
    NewMessage {
        model: Some("m".into()),
        ..NewMessage::text(Role::Assistant, text)
    }
}

/// A session with these messages.
async fn add_session(store: &Store, messages: Vec<NewMessage>) -> SessionId {
    let session = store.create_session(SessionSettings::default()).await;
    let id = session.unwrap().id;
    for message in messages {
        store.append_message(id, message).await.unwrap();
    }
    id
}

#[tokio::test]
async fn reply_is_streamed_and_stored() {
    let mut f = Fixture::chat().await;
    f.type_text("Hello\nthere");
    f.act(Action::Send);
    assert_eq!(f.title(), None);
    assert!(f.open().composer.is_empty());
    assert!(f.app.chat().is_replying(f.open().id));
    f.requested().await;
    assert_eq!(f.texts(), ["Hello\nthere", ""]);

    f.answer(Ok(ChatEvent::ThinkingDelta("Hm".into())));
    f.until(|f| f.last().message.thinking() == "Hm").await;
    assert_eq!(f.last().thought_for, None);
    f.answer_text("Hi");
    f.until(|f| f.last().message.text() == "Hi").await;
    assert!(f.last().thought_for.is_some());
    assert_eq!(*f.status(), MessageStatus::Streaming);
    f.answer_text(" you");
    f.answer(Ok(ChatEvent::Usage(parley_core::llm::Usage {
        input_tokens: Some(1234),
        output_tokens: Some(340),
        reasoning_tokens: None,
    })));
    f.answer_done();
    f.until(|f| *f.status() == MessageStatus::Complete).await;
    let message = &f.last().message;
    assert_eq!(message.text(), "Hi you");
    assert_eq!(message.model.as_deref(), Some("a-1"));
    let usage = Usage {
        input_tokens: Some(1234),
        output_tokens: Some(340),
    };
    assert_eq!(message.usage, usage);
    assert!(!f.app.chat().is_replying(f.open().id));
    f.assert_stored().await;
    assert_eq!(
        f.request(0),
        ChatRequest {
            model: "a-1".into(),
            messages: vec![RequestMessage::text(Role::User, "Hello\nthere")],
            ..ChatRequest::default()
        }
    );
    f.until(|f| f.title() == Some("Hello")).await;
    f.until(|f| !f.is_connected()).await;

    f.ask("And?").await;
    assert_eq!(f.request(1).messages.len(), 3);
    assert_eq!(f.texts(), ["Hello\nthere", "Hi you", "And?", ""]);
}

#[tokio::test]
async fn nothing_is_sent_twice_or_without_text() {
    let mut f = Fixture::chat().await;
    for text in ["", "  \n\t"] {
        f.type_text(text);
        f.act(Action::Send);
        assert!(!f.app.chat().is_replying(f.open().id));
    }
    f.ask("one").await;
    f.type_text("two");
    f.act(Action::Send);
    assert_eq!(f.open().composer.text(), "two");
    assert_eq!(f.texts().len(), 2);
}

#[tokio::test]
async fn stop_keeps_the_partial_text() {
    let mut f = Fixture::chat().await;
    f.ask("Hello").await;
    f.answer_text("Hi th");
    f.until(|f| f.last().message.text() == "Hi th").await;
    f.act(Action::Stop);
    assert_eq!(*f.status(), MessageStatus::Stopped);
    f.until(|f| !f.is_connected()).await;
    assert_eq!(f.last().message.text(), "Hi th");
    f.assert_stored().await;
    // It is part of the conversation.
    f.ask("Go on").await;
    let texts = f.request(1).messages;
    assert_eq!(texts[1], RequestMessage::text(Role::Assistant, "Hi th"));
}

#[tokio::test]
async fn stop_before_the_request_is_sent() {
    let mut f = Fixture::chat().await;
    f.type_text("Hello");
    f.act(Action::Send);
    f.act(Action::Stop);
    f.until(|f| !f.open().messages.is_empty()).await;
    assert_eq!(*f.status(), MessageStatus::Stopped);
    assert!(f.provider.sent.lock().unwrap().is_empty());
    assert!(!f.app.chat().is_replying(f.open().id));
    f.assert_stored().await;
}

#[tokio::test]
async fn failed_reply_can_be_retried() {
    let mut f = Fixture::chat().await;
    f.ask("Hello").await;
    f.answer_text("Hi");
    let error = ProviderError::from(ErrorKind::Overloaded).with_message("busy: 503");
    f.answer(Err(error));
    f.until(|f| f.last().has_failed()).await;
    let error = "A is overloaded; try again in a moment.\nbusy: 503";
    assert_eq!(
        *f.status(),
        MessageStatus::Failed {
            error: error.into()
        }
    );
    assert_eq!(f.last().message.text(), "Hi");
    let failed = f.last().message.id;

    f.act(Action::Retry);
    f.act(Action::Retry);
    f.requested().await;
    assert_eq!(f.request(1), f.request(0));
    assert_eq!(f.texts(), ["Hello", ""]);
    assert_ne!(f.last().message.id, failed);
    f.answer_text("Hi!");
    f.answer_done();
    f.until(|f| *f.status() == MessageStatus::Complete).await;
    f.assert_stored().await;
    assert_eq!(f.provider.sent.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn unreadable_keychain_fails_the_reply() {
    let mut settings = with_endpoints(&["a"]);
    settings.endpoints[0].needs_key = true;
    let keychain = MemorySecretStore::failing(SecretError::Other("locked".into()));
    let mut f = Fixture::with(settings, Arc::new(keychain), async |_| {}).await;
    f.new_chat().await;
    f.type_text("Hello");
    f.act(Action::Send);
    f.until(|f| {
        f.open()
            .messages
            .last()
            .is_some_and(MessageView::has_failed)
    })
    .await;
    let expected = SecretError::Other("locked".into()).to_string();
    assert_eq!(*f.status(), MessageStatus::Failed { error: expected });
}

#[tokio::test]
async fn reply_continues_in_another_session() {
    let mut f = Fixture::chat().await;
    f.ask("Hello").await;
    let first = f.open().id;
    f.answer_text("one");
    f.until(|f| f.texts()[1] == "one").await;
    f.new_chat().await;
    let second = f.open().id;
    assert_ne!(first, second);
    assert_eq!(f.texts(), [""; 0]);

    f.answer_text(" two");
    let text = |f: &Fixture| match &f.app.chat().replies[&first].state {
        State::Streaming(streaming) => streaming.message.text().into_owned(),
        State::Starting { .. } | State::Calling(_) => String::new(),
    };
    f.until(|f| text(f) == "one two").await;
    assert_eq!(f.texts(), [""; 0]);
    // The store is behind.
    assert_eq!(f.stored(first).await[1].text(), "");
    f.show(first).await;
    assert_eq!(f.texts(), ["Hello", "one two"]);
    assert_eq!(*f.status(), MessageStatus::Streaming);

    // Ends while the other one is shown.
    f.show(second).await;
    f.answer_text(" three");
    f.answer_done();
    f.until(|f| !f.app.chat().is_replying(first)).await;
    f.show(first).await;
    assert_eq!(f.texts(), ["Hello", "one two three"]);
    assert_eq!(*f.status(), MessageStatus::Complete);
    f.assert_stored().await;
}

#[tokio::test]
async fn reply_ends_while_its_session_loads() {
    let mut f = Fixture::chat().await;
    f.ask("Hello").await;
    let (id, reply) = (f.open().id, f.last().message.id);
    f.send(Message::SessionOpened(Some(id)));
    // Before the messages, which have the old state, arrive.
    let batch = Batch {
        events: vec![
            ChatEvent::TextDelta("Hi".into()),
            ChatEvent::Done {
                stop_reason: StopReason::EndTurn,
            },
        ],
        error: None,
    };
    f.send(Message::ChatEvent(Event::Reply(id, reply, batch)));
    f.loaded().await;
    assert_eq!(f.texts(), ["Hello", "Hi"]);
    assert_eq!(*f.status(), MessageStatus::Complete);
}

#[tokio::test]
async fn reply_is_saved_while_it_streams() {
    let mut f = Fixture::chat().await;
    f.ask("Hello").await;
    let (session, reply) = (f.open().id, f.last().message.id);
    f.take_effects();
    let save_later = Effect::SaveLater(session, reply);
    for (text, all) in [("a", "a"), ("b", "ab")] {
        f.answer_text(text);
        f.until(|f| f.last().message.text() == all).await;
    }
    let effects = f.take_effects();
    assert_eq!(effects.iter().filter(|e| **e == save_later).count(), 1);

    f.send(Message::ChatEvent(Event::SaveDue(session, reply)));
    let saved = f.stored(session).await.pop().unwrap();
    assert_eq!(saved.text(), "ab");
    assert_eq!(saved.status, MessageStatus::Streaming);
    f.take_effects();
    f.answer_text("c");
    f.until(|f| f.last().message.text() == "abc").await;
    assert!(f.take_effects().contains(&save_later));

    f.answer_done();
    f.until(|f| *f.status() == MessageStatus::Complete).await;
    f.take_effects();
    f.send(Message::ChatEvent(Event::SaveDue(session, reply)));
    assert_eq!(f.take_effects(), []);
    f.assert_stored().await;
}

fn no_models() -> Models {
    let clock = Arc::new(parley_core::clock::SystemClock);
    Models::new(clock, jiff::tz::TimeZone::system)
}

#[tokio::test(start_paused = true)]
async fn save_is_due_after_three_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let (session, reply) = (SessionId::generate(), MessageId::generate());
    let effect = Effect::SaveLater(session, reply);
    let task = perform(effect, &store, &Services::in_memory(), &no_models());
    let (message, time) = first_message(task).await;
    assert_eq!(time.as_secs(), 3);
    assert!(matches!(
        message,
        Message::ChatEvent(Event::SaveDue(s, r)) if (s, r) == (session, reply)
    ));
}

#[tokio::test]
async fn quit_saves_what_was_streamed() {
    let mut f = Fixture::chat().await;
    f.ask("Hello").await;
    f.answer_text("Hi th");
    f.until(|f| f.last().message.text() == "Hi th").await;
    let id = f.open().id;
    f.send(Message::Quit);
    let saved = f.stored(id).await.pop().unwrap();
    assert_eq!(saved.text(), "Hi th");
    assert_eq!(saved.status, MessageStatus::Stopped);
    f.until(|f| !f.is_connected()).await;
}

#[tokio::test]
async fn deleting_a_session_ends_its_reply() {
    let mut f = Fixture::chat().await;
    f.ask("Hello").await;
    let id = f.open().id;
    f.send(Message::Sidebar(sidebar::Action::ConfirmDelete(id)));
    f.until(|f| f.app.sidebar().selected().is_none()).await;
    assert!(f.app.chat().open_chat().is_none());
    assert!(!f.app.chat().is_replying(id));
    f.until(|f| !f.is_connected()).await;
}

#[tokio::test]
async fn only_the_first_message_titles_a_chat() {
    let mut f = Fixture::chat().await;
    f.ask("How do I **sort** a list?").await;
    f.until(|f| f.title().is_some()).await;
    assert_eq!(f.title(), Some("How do I sort a list?"));
    f.answer_done();
    f.until(|f| *f.status() == MessageStatus::Complete).await;
    f.ask("Other").await;
    let session = f.store.session(f.open().id).await.unwrap();
    assert_eq!(session.title.as_deref(), Some("How do I sort a list?"));

    f.new_chat().await;
    let id = f.open().id;
    f.send(Message::Sidebar(sidebar::Action::StartRename(id)));
    f.send(Message::Sidebar(sidebar::Action::RenameInput(
        "Mine".into(),
    )));
    f.send(Message::Sidebar(sidebar::Action::RenameSubmit));
    f.ask("Hello").await;
    let session = f.store.session(id).await.unwrap();
    assert_eq!(session.title.as_deref(), Some("Mine"));
}

#[tokio::test]
async fn deleted_endpoint_is_replaced_by_the_default() {
    let mut f = Fixture::new(with_endpoints(&["a", "b"]), async |store| {
        let id = add_session(store, vec![user("one"), reply("two")]).await;
        let settings = SessionSettings {
            endpoint_id: Some("gone".into()),
            model: Some("gone-1".into()),
            system_prompt: Some("Be brief.".into()),
            ..SessionSettings::default()
        };
        store.update_session_settings(id, settings).await.unwrap();
    })
    .await;
    assert_eq!(f.texts(), ["one", "two"]);
    f.ask("three").await;
    assert_eq!(f.provider.sent.lock().unwrap()[0].endpoint, "a".into());
    assert_eq!(f.request(0).model, "a-1");
    assert_eq!(f.request(0).system.as_deref(), Some("Be brief."));
    let session = f.store.session(f.open().id).await.unwrap();
    let expected = SessionSettings {
        endpoint_id: Some("a".into()),
        model: Some("a-1".into()),
        system_prompt: Some("Be brief.".into()),
        ..SessionSettings::default()
    };
    assert_eq!(session.settings, expected);
}

#[tokio::test]
async fn new_chats_use_the_default_endpoint() {
    let mut f = Fixture::new(with_endpoints(&["a", "b"]), async |_| {}).await;
    f.new_chat().await;
    let first = f.open().id;
    assert_eq!(
        f.open().settings.as_ref().unwrap().model.as_deref(),
        Some("a-1")
    );
    let make_default = crate::providers::Message::MakeDefault("b".into());
    f.send(Message::Providers(make_default));
    f.take_effects();
    f.type_text("draft");
    // The empty chat is used again, for the new default.
    f.new_chat().await;
    assert_eq!(f.open().id, first);
    assert_eq!(
        f.open().settings.as_ref().unwrap().model.as_deref(),
        Some("b-1")
    );
    assert_eq!(f.open().composer.text(), "draft");
}

#[tokio::test]
async fn sending_needs_an_endpoint_with_a_model() {
    let mut f = Fixture::new(Settings::default(), async |_| {}).await;
    f.new_chat().await;
    f.type_text("Hello");
    f.act(Action::Send);
    assert!(!f.app.chat().is_replying(f.open().id));
    assert_eq!(f.open().readiness(f.app.settings()), Readiness::NoEndpoint);

    let mut settings = with_endpoints(&["a"]);
    settings.endpoints[0].default_model = None;
    let readiness = f.open().readiness(&settings);
    assert_eq!(readiness, Readiness::NoModel);
}

#[tokio::test]
async fn unsent_text_comes_back() {
    for (newer, expected) in [("", "Hello"), ("And", "Hello\n\nAnd")] {
        for is_open in [true, false] {
            let mut f = Fixture::chat().await;
            f.type_text("Hello");
            f.act(Action::Send);
            f.type_text(newer);
            let session = f.open().id;
            if !is_open {
                f.send(Message::SessionOpened(None));
            }
            let not_started = Event::NotStarted(session, "disk full".into());
            f.send(Message::ChatEvent(not_started));
            assert!(!f.app.chat().is_replying(session));
            if is_open {
                assert_eq!(f.open().error.as_deref(), Some("disk full"));
            } else {
                f.send(Message::SessionOpened(Some(session)));
            }
            assert_eq!(f.open().composer.text(), expected);
        }
    }
}

#[tokio::test]
async fn each_session_keeps_its_draft() {
    let mut f = Fixture::new(with_endpoints(&["a"]), async |store| {
        add_session(store, vec![user("one")]).await;
        add_session(store, vec![user("two")]).await;
    })
    .await;
    let latest = f.open().id;
    f.type_text("draft");
    f.next_session().await;
    assert_eq!(f.texts(), ["one"]);
    assert_eq!(f.open().composer.text(), "");
    f.select(latest);
    f.until(|f| f.open().id == latest).await;
    assert_eq!(f.open().composer.text(), "draft");
}

fn at(offset: f32, content_height: f32) -> Message {
    Message::ChatEvent(Event::Scrolled(Position {
        offset,
        height: 100.0,
        content_height,
    }))
}

#[tokio::test]
async fn list_follows_the_reply_unless_scrolled_up() {
    let mut f = Fixture::chat().await;
    f.ask("Hello").await;
    f.send(at(200.0, 300.0));
    f.take_effects();
    f.answer_text("a");
    f.until(|f| f.texts()[1] == "a").await;
    assert!(f.take_effects().contains(&Effect::ScrollToEnd));

    f.send(at(100.0, 300.0));
    assert!(f.open().scroll.is_away());
    f.answer_text("b");
    f.until(|f| f.texts()[1] == "ab").await;
    assert!(!f.take_effects().contains(&Effect::ScrollToEnd));

    f.act(Action::JumpToLatest);
    assert_eq!(f.take_effects(), [Effect::ScrollToEnd]);
    assert!(!f.open().scroll.is_away());
    f.send(at(100.0, 300.0));
    f.answer_text("c");
    f.until(|f| f.texts()[1] == "abc").await;
    assert!(f.take_effects().contains(&Effect::ScrollToEnd));
}

#[tokio::test]
async fn place_is_kept_while_the_window_is_closed() {
    let mut f = Fixture::chat().await;
    f.ask("Hello").await;
    f.send(at(200.0, 300.0));
    f.send(at(50.0, 300.0));
    f.reopen_window();
    assert_eq!(
        f.take_effects(),
        [Effect::ScrollTo(50.0), Effect::FocusComposer]
    );
    f.act(Action::JumpToLatest);
    f.reopen_window();
    assert_eq!(
        f.take_effects(),
        [Effect::ScrollToEnd, Effect::FocusComposer]
    );
}

#[tokio::test]
async fn composer_leaves_the_focus_to_dialogs_and_titles() {
    let mut f = Fixture::new(with_endpoints(&["a"]), async |store| {
        add_session(store, vec![user("one")]).await;
    })
    .await;
    let id = f.open().id;
    f.take_effects();
    f.send(Message::Sidebar(sidebar::Action::Delete(id)));
    f.send(Message::SessionOpened(Some(id)));
    assert!(matches!(f.take_effects()[..], [Effect::Load(..)]));
    f.act(Action::Send);
    f.send(Message::DialogChoice(Choice::Cancel));
    f.send(Message::Sidebar(sidebar::Action::StartRename(id)));
    f.send(Message::SessionOpened(Some(id)));
    assert!(matches!(f.take_effects()[..], [Effect::Load(..)]));
}

#[tokio::test]
async fn only_web_and_mail_links_open() {
    let mut f = Fixture::chat().await;
    f.take_effects();
    for url in ["file:///etc/passwd", "javascript:alert(1)", "x"] {
        f.act(Action::OpenLink(url.into()));
    }
    assert_eq!(f.take_effects(), []);
    for url in [
        "https://a.example",
        "http://a.example",
        "mailto:a@b.example",
    ] {
        f.act(Action::OpenLink(url.into()));
        f.until(|f| f.opener.opened.lock().unwrap().iter().any(|u| u == url))
            .await;
    }
    f.send(Message::ChatEvent(Event::Failed(
        f.open().id,
        "Cannot open x".into(),
    )));
    assert_eq!(f.open().error.as_deref(), Some("Cannot open x"));
}

#[tokio::test]
async fn interrupted_reply_is_shown_as_stopped() {
    let f = Fixture::new(with_endpoints(&["a"]), async |store| {
        let partial = NewMessage {
            status: MessageStatus::Streaming,
            ..reply("par")
        };
        add_session(store, vec![user("one"), partial]).await;
    })
    .await;
    assert_eq!(*f.status(), MessageStatus::Stopped);
}
