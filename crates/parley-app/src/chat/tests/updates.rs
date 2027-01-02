//! The update banner, and what a restart waits for.

use parley_core::mcp::{McpServer, OAuthClient, Transport};
use parley_core::settings::SaveMode;
use parley_update::install::{InstallKind, Installed};
use serde_json::json;

use super::*;
use crate::chat::tools::TOO_EARLY;
use crate::servers;
use crate::ui::updates as ui;
use crate::updates::tests::{after_quit, checked, update};
use crate::updates::{Checked, Hold, Message as UpdateMessage, Phase};

pub const REPLY: &str = "Parley restarts when all replies are finished. One may wait for you to allow a tool call, to sign in or to answer a server.";
const UNSENT: &str = "Restarting loses what you wrote and did not send or save.";

impl Fixture {
    fn update_sends(&mut self, message: UpdateMessage) {
        self.send(Message::Updates(message));
    }

    /// The download ends after "Install and restart".
    pub fn download_update(&mut self) {
        self.update_sends(checked("99.1.0"));
        self.press_button(ui::INSTALL);
        self.update_sends(UpdateMessage::Downloaded(1, Ok("file".into())));
    }

    fn installed(&mut self) {
        self.update_sends(UpdateMessage::Installed(Ok(Installed::Quit(after_quit()))));
    }

    pub fn is_installing(&self) -> bool {
        matches!(self.app.updates().phase(), Phase::Installing(_))
    }

    fn has_quit(&self) -> bool {
        self.app.window(WindowKind::Main) == app::WindowState::Closed
    }
}

#[tokio::test]
async fn the_banner_offers_a_newer_version() {
    let mut f = Fixture::chat().await;
    assert!(!f.finds(ui::INSTALL));
    f.update_sends(checked("99.1.0"));
    assert!(f.finds("Parley 99.1.0 is available"));
    for button in [ui::INSTALL, ui::NOTES, ui::LATER, ui::SKIP] {
        assert!(f.finds(button), "{button}");
    }
    f.press_button(ui::LATER);
    assert!(!f.finds("Parley 99.1.0 is available"));
    f.update_sends(checked("99.1.0"));
    f.press_button(ui::SKIP);
    let skipped = f.app.settings().skipped_version;
    assert_eq!(skipped, Some("99.1.0".parse().unwrap()));
}

#[tokio::test]
async fn packages_get_no_install_button() {
    let mut f = Fixture::chat().await;
    let newer = Checked::Newer(update("99.1.0", InstallKind::Rpm));
    f.update_sends(UpdateMessage::Checked(Box::new(Ok(newer))));
    assert!(f.finds(ui::OPEN_PAGE) && !f.finds(ui::INSTALL));
    f.update_sends(UpdateMessage::PageNotOpened);
    assert!(f.finds("The browser could not be opened."));
}

#[tokio::test]
async fn without_unfinished_work_it_restarts_at_once() {
    let mut f = Fixture::chat().await;
    f.download_update();
    assert!(f.is_installing());
    assert!(f.finds("Installing Parley 99.1.0…"));
    f.installed();
    assert!(f.has_quit());
}

#[tokio::test]
async fn a_reply_delays_the_install() {
    let mut f = Fixture::chat().await;
    f.ask("Hello").await;
    f.answer_text("Hi");
    f.download_update();
    assert!(f.finds(REPLY) && f.finds(ui::CANCEL) && !f.finds(ui::RESTART_NOW));
    f.update_sends(UpdateMessage::RestartNow);
    assert!(!f.is_installing());
    f.answer_done();
    f.until(Fixture::is_installing).await;
    assert_eq!(f.status(), &MessageStatus::Complete);
}

#[tokio::test]
async fn a_reply_in_another_chat_delays_it_too() {
    let mut f = Fixture::chat().await;
    f.ask("Hello").await;
    f.new_chat().await;
    f.download_update();
    assert!(f.finds(REPLY));
    f.answer_done();
    f.until(Fixture::is_installing).await;
}

#[tokio::test]
async fn a_stopped_reply_lets_it_go_on() {
    let mut f = Fixture::chat().await;
    f.ask("Hello").await;
    f.download_update();
    f.act(Action::Stop);
    assert!(f.is_installing());
}

#[tokio::test]
async fn a_reply_started_during_the_install_delays_the_restart() {
    let mut f = Fixture::chat().await;
    f.download_update();
    f.ask("Hello").await;
    f.installed();
    assert!(!f.has_quit());
    assert!(f.finds("Parley 99.1.0 is ready to start") && f.finds(REPLY));
    assert!(!f.finds(ui::CANCEL));
    f.answer_done();
    f.until(Fixture::has_quit).await;
}

#[tokio::test]
async fn a_tool_call_delays_it_until_the_turn_ends() {
    let mut f = Fixture::chat().await;
    f.tools.offer(&["find"]);
    f.ask("Hello").await;
    f.answer_calls(&[("find", json!({}))]);
    f.until(|f| f.finds("Waiting for approval")).await;
    f.download_update();
    assert!(f.finds(REPLY));
    f.clock.advance(TOO_EARLY);
    f.press_button("Allow once");
    assert!(!f.is_installing());
    // The result goes to the model, which replies.
    f.requested().await;
    assert!(!f.is_installing());
    f.answer_done();
    f.until(Fixture::is_installing).await;
}

#[tokio::test]
async fn a_banner_that_appears_protects_the_tool_cards() {
    let mut f = Fixture::chat().await;
    f.tools.offer(&["find"]);
    f.ask("Hello").await;
    f.answer_calls(&[("find", json!({}))]);
    f.until(|f| f.finds("Waiting for approval")).await;
    f.clock.advance(TOO_EARLY);
    f.update_sends(checked("99.1.0"));
    f.press_button("Allow once");
    assert!(f.finds("Waiting for approval"), "meant for something else");
    f.clock.advance(TOO_EARLY);
    // Ticks and progress move nothing.
    f.update_sends(UpdateMessage::Tick);
    f.press_button("Allow once");
    assert!(!f.finds("Waiting for approval"));
}

#[tokio::test]
async fn unsent_text_is_lost_only_if_the_user_wants_it() {
    let mut f = Fixture::chat().await;
    f.type_text("Draft");
    f.download_update();
    assert!(!f.is_installing());
    assert!(f.finds(UNSENT) && f.finds(ui::RESTART_NOW));
    f.press_button(ui::CANCEL);
    assert!(f.finds(ui::INSTALL) && !f.is_installing());

    f.press_button(ui::INSTALL);
    f.update_sends(UpdateMessage::Downloaded(2, Ok("file".into())));
    f.press_button(ui::RESTART_NOW);
    assert!(f.is_installing());
    f.installed();
    assert!(f.has_quit());
}

#[tokio::test]
async fn a_sign_in_in_the_browser_delays_the_restart() {
    let mut settings = with_endpoints(&["a"]);
    let transport = Transport::Http {
        url: "http://127.0.0.1:9/mcp".into(),
        headers: vec![],
        client: OAuthClient::default(),
    };
    settings.mcp_servers = vec![McpServer::new("Files", transport)];
    let id = settings.mcp_servers[0].id.clone();
    let mut f = Fixture::new(settings, async |_| {}).await;
    // The effect does not run, so that it stays.
    let sign_in = servers::Message::SignIn(id.clone(), servers::Place::Settings);
    f.app.update(Message::Servers(sign_in));
    f.download_update();
    assert_eq!(f.app.updates().hold(), Some(Hold::SignIn));
    assert!(!f.is_installing());
    let cancel = servers::Message::CancelSignIn(id, None);
    f.send(Message::Servers(cancel));
    assert!(f.is_installing());
}

#[tokio::test]
async fn drafts_of_other_chats_and_edits_count() {
    let mut f = Fixture::chat().await;
    f.type_text("Draft");
    f.new_chat().await;
    f.download_update();
    assert_eq!(f.app.updates().hold(), Some(Hold::Unsent));

    let mut f = Fixture::new(with_endpoints(&["a"]), async |store| {
        add_session(store, vec![user("Hello"), reply("Hi")]).await;
    })
    .await;
    let id = f.open().messages[0].message.id;
    f.act(Action::EditMessage(id));
    f.download_update();
    assert_eq!(f.app.updates().hold(), Some(Hold::Unsent));
    f.act(Action::CancelEdit);
    assert!(f.is_installing());
}

#[tokio::test]
async fn a_file_being_saved_delays_it() {
    let mut settings = with_endpoints(&["a"]);
    settings.downloads.mode = SaveMode::Folder;
    let mut f = Fixture::new(settings, async |_| {}).await;
    f.new_chat().await;
    let subject = crate::downloads::Subject::Code {
        session: f.open().id,
        language: None,
        code: "x".into(),
    };
    f.send(crate::downloads::save_message(subject));
    f.download_update();
    assert!(f.finds("Parley restarts when the file is saved."));
    f.until(Fixture::is_installing).await;
}

#[tokio::test]
async fn settings_check_and_show_the_result() {
    let mut f = Fixture::chat().await;
    let main = f.open_settings();
    f.press_button(ui::AUTO_CHECK);
    assert!(!f.app.settings().auto_update_check);
    f.press_button(ui::CHECK);
    assert!(f.finds("Checking for updates…"));
    f.update_sends(UpdateMessage::Checked(Box::new(Ok(Checked::UpToDate))));
    assert!(f.finds("Parley is up to date"));
    let settings = std::mem::replace(&mut f.window, main);
    assert!(!f.finds("Parley is up to date"));
    f.update_sends(UpdateMessage::Check);
    f.update_sends(checked("99.1.0"));
    assert!(f.finds(ui::INSTALL));
    f.window = settings;
    assert!(f.finds(ui::INSTALL), "also without the main window");
    f.press_button(ui::INSTALL);
    f.update_sends(UpdateMessage::Progress(1, 42));
    assert!(f.finds("Downloading Parley 99.1.0… 42%"));
}

#[tokio::test]
async fn a_form_in_settings_counts_as_unsent() {
    let mut f = Fixture::chat().await;
    let add = crate::providers::Message::Edit(f.app.settings().endpoints[0].id.clone());
    f.send(Message::Providers(add));
    f.download_update();
    assert_eq!(f.app.updates().hold(), Some(Hold::Unsent));
}
