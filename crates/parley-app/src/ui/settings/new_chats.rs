//! Settings → New chats.

use iced::{Element, Length, Widget};
use parley_core::chat::Target;

use super::{STYLE, SettingsView, section};
use crate::app::Message;
use crate::ui::{models, params};

/// Nothing without an endpoint: the section below asks for one.
pub fn view<'a>(view: &SettingsView<'a>) -> Option<Element<'a, Message>> {
    let settings = view.settings;
    let endpoint = settings.default_endpoint()?;
    let model = endpoint.default_model.as_deref();
    let target = Target { endpoint, model };
    let picker = models::picker(view.models, settings, target, Message::NewChats);
    let section = section("New chats")
        .push(picker.boxed())
        .push(models::status(view.models, Some(target), false))
        .push(params::view(
            view.models,
            target,
            settings.new_session,
            Message::NewChats,
        ));
    Some(
        section
            .width(Length::Fill.max(40.0 * STYLE.text_size))
            .boxed(),
    )
}
