//! Editing a message of the user in place.

use iced::widget::text_editor;
use parley_core::chat;
use parley_core::domain::{AttachmentId, MessageId, Role};
use parley_core::settings::Settings;
use parley_core::store::MessageEdit;

use super::{Chat, Effect, OpenChat, Sent, Turn, has_text, typed};

/// The message being edited. The stored one stays as it is until it is sent.
pub struct Editor {
    pub message: MessageId,
    pub text: text_editor::Content,
    /// Those not removed.
    pub attachments: Vec<AttachmentId>,
}

impl Editor {
    pub(super) fn new(edit: MessageEdit) -> Self {
        Self {
            message: edit.id,
            text: typed(&edit.text),
            attachments: edit.attachments,
        }
    }

    fn edit(&self) -> MessageEdit {
        MessageEdit {
            id: self.message,
            text: self.text.text(),
            attachments: self.attachments.clone(),
        }
    }
}

impl Chat {
    /// The editor in the open session.
    pub fn editor(&self, open: &OpenChat) -> Option<&Editor> {
        self.editors.get(&open.id)
    }

    pub fn can_save(&self, open: &OpenChat, editor: &Editor, settings: &Settings) -> bool {
        self.can_start(open, settings) && (has_text(&editor.text) || !editor.attachments.is_empty())
    }

    /// Opens the editor instead of the one that was open.
    pub(super) fn edit_message(&mut self, id: MessageId) -> Vec<Effect> {
        let Some(open) = &mut self.open else {
            return vec![];
        };
        if self.replies.contains_key(&open.id) {
            return vec![];
        }
        let Some(message) = open.stored().find(|m| m.id == id && m.role == Role::User) else {
            return vec![];
        };
        let editor = Editor::new(MessageEdit {
            id,
            text: message.text().into_owned(),
            attachments: message.attachments.clone(),
        });
        self.editors.insert(open.id, editor);
        // The editor has another height: the message stays in place, not the end.
        vec![Effect::ScrollTo(open.scroll.hold()), Effect::FocusEditor]
    }

    /// Sends the edited message, or asks first unless it is the `confirmed` one.
    pub(super) fn save_edit(
        &mut self,
        settings: &Settings,
        confirmed: Option<MessageId>,
    ) -> Vec<Effect> {
        let Some(open) = &self.open else {
            return vec![];
        };
        let id = open.id;
        let Some(editor) = self.editors.get(&id) else {
            return vec![];
        };
        if !self.can_save(open, editor, settings) || confirmed.is_some_and(|m| m != editor.message)
        {
            return vec![];
        }
        let edit = editor.edit();
        let Some(plan) = chat::plan_edit(open.stored(), &edit) else {
            return vec![];
        };
        if let Some(deleted) = plan.confirm
            && confirmed.is_none()
        {
            let edited = edit.id;
            return vec![Effect::AskResend { edited, deleted }];
        }
        self.editors.remove(&id);
        let turn = Turn {
            delete_from: plan.delete_from,
            sent: Some(Sent::Edit(edit)),
            ..Turn::default()
        };
        self.start_turn(settings, turn)
    }
}
