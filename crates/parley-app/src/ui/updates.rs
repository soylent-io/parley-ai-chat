//! What the user is told about app updates: the banner in the chat pane and the
//! section in Settings.

use iced::widget::{button, checkbox, column, container, row, text};
use iced::{Alignment, Element, Length, Widget};
use parley_core::settings::Settings;

use super::about::VERSION;
use super::style::{STYLE, body, secondary, slot, small, small_button, weak_box};
use crate::app;
use crate::updates::{Hold, Message, Phase, Update, Updates};

pub const CHECK: &str = "Check for Updates…";
pub const AUTO_CHECK: &str = "Check for updates automatically";
pub const INSTALL: &str = "Install and restart";
pub const LATER: &str = "Later";
pub const SKIP: &str = "Skip this version";
pub const NOTES: &str = "Release notes";
pub const OPEN_PAGE: &str = "Open release page";
pub const CANCEL: &str = "Cancel";
pub const RESTART_NOW: &str = "Restart now";
pub const RETRY: &str = "Try again";
pub const CLOSE: &str = "Close";

const BY_HAND: &str = "Parley may not replace itself in its folder, so the disk image was opened. \
     Quit Parley, then drag the new version onto Applications.";

/// Always takes a place, so that what is below keeps its state.
pub fn banner(updates: &Updates) -> Element<'_, app::Message> {
    let shown = updates.has_banner().then(|| {
        container(status(updates))
            .width(Length::Fill)
            .padding([6.0, 10.0])
            .style(|theme| weak_box(theme, 6))
    });
    let margin = iced::Padding::new(STYLE.spacing).bottom(0);
    slot(shown.map(|shown| container(shown).padding(margin)), 0.0)
}

/// `None` if the app does not update itself.
pub fn settings<'a>(
    updates: &'a Updates,
    settings: &Settings,
) -> Option<Element<'a, app::Message>> {
    if !updates.is_offered() {
        return None;
    }
    let auto = checkbox(settings.auto_update_check)
        .label(AUTO_CHECK)
        .text_size(STYLE.text_size)
        .on_toggle(|is_on| app::Message::Updates(Message::AutoCheckChanged(is_on)));
    let check = updates
        .can_check()
        .then_some(app::Message::Updates(Message::Check));
    let check = button(body(CHECK)).style(secondary).on_press_maybe(check);
    let shown = (*updates.phase() != Phase::Idle).then(|| status(updates));
    Some(
        column![auto, check, slot(shown, 0.0)]
            .spacing(STYLE.spacing)
            .boxed(),
    )
}

/// The buttons go below where they do not fit.
fn status(updates: &Updates) -> Element<'_, app::Message> {
    let (title, details, actions) = content(updates);
    let page = updates
        .page_failed()
        .then(|| small("The browser could not be opened.").style(text::danger));
    let texts = column![body(title), details.map(small), page].spacing(2);
    let actions = actions.iter().map(|(label, message)| {
        let style = match message {
            Message::Install | Message::RestartNow => button::primary,
            _ => secondary,
        };
        small_button(*label)
            .style(style)
            .on_press(app::Message::Updates(message.clone()))
            .boxed()
    });
    let actions = iced::widget::Row::with_children(actions).spacing(STYLE.spacing);
    row![texts, actions.wrap()]
        .spacing(STYLE.spacing)
        .align_y(Alignment::Center)
        .wrap()
        .boxed()
}

type Content = (String, Option<String>, Vec<(&'static str, Message)>);

fn content(updates: &Updates) -> Content {
    let plain = |title: &str| (title.to_owned(), None, vec![]);
    let with = |title: &str, details: &str| (title.to_owned(), Some(details.to_owned()), vec![]);
    match updates.phase() {
        Phase::Idle => plain(""),
        Phase::Checking => plain("Checking for updates…"),
        Phase::UpToDate => with(
            "Parley is up to date",
            &format!("{VERSION} is the newest version."),
        ),
        Phase::Replaced => with(
            "A new version is installed",
            "Quit Parley and start it again to use it.",
        ),
        Phase::Unavailable => with(
            "Updates are not available",
            "This copy was not installed by Parley's installer, or was built without updates.",
        ),
        Phase::CheckFailed(error) => with("Checking for updates failed", error),
        Phase::Offer(update) => offer(update),
        Phase::Downloading(update, percent) => (
            format!("Downloading Parley {}… {percent}%", update.offer.version),
            None,
            vec![(CANCEL, Message::Cancel)],
        ),
        Phase::Ready(update, _) => {
            let (title, details, mut actions) = waiting(update, "install", updates.hold());
            actions.push((CANCEL, Message::Cancel));
            (title, details, actions)
        }
        Phase::Installing(update) => plain(&format!("Installing Parley {}…", update.offer.version)),
        Phase::Installed(update, _) => waiting(update, "start", updates.hold()),
        Phase::OpenedImage => (
            "Finish the update by hand".to_owned(),
            Some(BY_HAND.to_owned()),
            vec![(CLOSE, Message::Later)],
        ),
        Phase::Failed(_, error) => (
            "The update failed".to_owned(),
            Some(error.clone()),
            vec![(RETRY, Message::Install), (CLOSE, Message::Later)],
        ),
    }
}

fn offer(update: &Update) -> Content {
    let mut details = format!("You have {VERSION}.");
    let mut actions = if update.kind.is_package() {
        details.push_str(" Download the new package from the release page.");
        vec![(OPEN_PAGE, Message::OpenPage)]
    } else {
        vec![(INSTALL, Message::Install), (NOTES, Message::OpenPage)]
    };
    actions.extend([(LATER, Message::Later), (SKIP, Message::Skip)]);
    let title = format!("Parley {} is available", update.offer.version);
    (title, Some(details), actions)
}

fn waits_for(hold: Hold) -> String {
    match hold {
        Hold::Reply => {
            "Parley restarts when all replies are finished. One may wait for you to allow a tool call, to sign in or to answer a server."
        }
        Hold::Save => "Parley restarts when the file is saved.",
        Hold::SignIn => "Parley restarts when the sign-in in the browser is over.",
        Hold::Unsent => "Restarting loses what you wrote and did not send or save.",
    }
    .to_owned()
}

fn waiting(update: &Update, step: &str, hold: Option<Hold>) -> Content {
    let title = format!("Parley {} is ready to {step}", update.offer.version);
    let can_decide = hold == Some(Hold::Unsent);
    let restart = can_decide.then_some((RESTART_NOW, Message::RestartNow));
    (title, hold.map(waits_for), Vec::from_iter(restart))
}
