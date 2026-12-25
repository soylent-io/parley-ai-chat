//! Settings → New chats.

use iced::Element;
use parley_core::chat::Target;

use super::{STYLE, section};
use crate::app::Message;
use crate::models::Place;
use crate::ui::{MainView, models, params};

/// Nothing without an endpoint: the section below asks for one.
pub fn view<'a>(view: &MainView<'a>) -> Option<Element<'a, Message>> {
    let settings = view.settings;
    let endpoint = settings.default_endpoint()?;
    let model = endpoint.default_model.as_deref();
    let target = Target { endpoint, model };
    let picker = models::picker(
        view.models,
        Place::NewChats,
        settings,
        Some(target),
        Message::NewChats,
    );
    let section = section("New chats")
        .push(picker)
        .push(models::status(view.models, Some(target)))
        .push(params::view(
            view.models,
            target,
            settings.new_session,
            Message::NewChats,
        ));
    Some(section.max_width(40.0 * STYLE.text_size).into())
}
