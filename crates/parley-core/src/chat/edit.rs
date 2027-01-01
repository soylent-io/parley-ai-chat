//! What editing a message or asking for another reply replaces.
//!
//! The reply to a user message is everything up to the next user message; it is
//! always replaced as a whole. Nothing can be replaced while a reply streams.

use crate::domain::{Message, MessageId, MessageStatus, Role};
use crate::store::MessageEdit;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditPlan {
    /// The message after the edited one; it and those after it are deleted.
    pub delete_from: Option<MessageId>,
    /// Ask first: this many messages are deleted, more than the message's own
    /// reply. Without tool messages, which are not shown as messages.
    pub confirm: Option<usize>,
}

/// Replaces a user message and what follows it. `None` if it cannot be edited
/// now or nothing would be left of it.
pub fn plan_edit<'a>(
    messages: impl IntoIterator<Item = &'a Message>,
    edit: &MessageEdit,
) -> Option<EditPlan> {
    if edit.text.trim().is_empty() && edit.attachments.is_empty() {
        return None;
    }
    let mut messages = messages.into_iter().skip_while(|m| m.id != edit.id);
    messages.next().filter(|m| m.role == Role::User)?;
    let mut delete_from = None;
    let mut deleted = 0;
    let mut has_question = false;
    for message in messages {
        if message.status == MessageStatus::Streaming {
            return None;
        }
        delete_from.get_or_insert(message.id);
        deleted += usize::from(message.role != Role::Tool);
        has_question |= message.role == Role::User;
    }
    Some(EditPlan {
        delete_from,
        confirm: has_question.then_some(deleted),
    })
}

/// The first message of the reply at the end, which another one can replace, or
/// its last step if that failed: the steps before it stay. `None` if there is none
/// or it still streams.
pub fn plan_regenerate<'a>(
    messages: impl DoubleEndedIterator<Item = &'a Message>,
) -> Option<MessageId> {
    let mut first = None;
    for message in messages.rev() {
        if first.is_none() && matches!(message.status, MessageStatus::Failed { .. }) {
            return Some(message.id);
        }
        if message.role == Role::User {
            return first;
        }
        if message.status == MessageStatus::Streaming {
            return None;
        }
        first = Some(message.id);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::tests::{message as message_with, text};
    use crate::domain::AttachmentId;

    fn message(role: Role, status: MessageStatus) -> Message {
        message_with(role, status, vec![text("old")])
    }

    fn user() -> Message {
        message(Role::User, MessageStatus::Complete)
    }

    fn reply(status: MessageStatus) -> Message {
        message(Role::Assistant, status)
    }

    fn edit(message: &Message, text: &str, attachments: &[AttachmentId]) -> MessageEdit {
        MessageEdit {
            id: message.id,
            text: text.into(),
            attachments: attachments.to_vec(),
        }
    }

    #[test]
    fn edit_deletes_what_follows() {
        use MessageStatus::{Complete, Stopped};
        let messages = [
            user(),
            reply(Complete),
            user(),
            message(Role::Assistant, Complete),
            message(Role::Tool, Complete),
            reply(Stopped),
            user(),
            reply(MessageStatus::Failed { error: "e".into() }),
        ];
        for (case, count, index, confirm) in [
            ("first", 8, 0, Some(6)),
            ("middle", 8, 2, Some(4)),
            ("last", 8, 6, None),
            ("last, with a reply of several messages", 6, 2, None),
            ("last, without a reply", 7, 6, None),
            ("followed by a message without a reply", 3, 0, Some(2)),
        ] {
            let messages = &messages[..count];
            for text in ["new", "old"] {
                let expected = EditPlan {
                    delete_from: messages.get(index + 1).map(|m| m.id),
                    confirm,
                };
                let edit = edit(&messages[index], text, &[]);
                assert_eq!(plan_edit(messages, &edit), Some(expected), "{case}");
            }
        }
    }

    #[test]
    fn something_must_be_left() {
        let message = user();
        for (text, attachments, expected) in [
            ("", &[AttachmentId::generate()][..], true),
            ("a", &[], true),
            (" \n", &[], false),
        ] {
            let plan = plan_edit([&message], &edit(&message, text, attachments));
            assert_eq!(plan.is_some(), expected, "{text:?}");
        }
    }

    #[test]
    fn edit_is_refused() {
        let messages = [user(), reply(MessageStatus::Complete), user()];
        let streaming = [user(), reply(MessageStatus::Streaming)];
        for (case, messages, edited) in [
            ("a reply", &messages[..], &messages[1]),
            ("not there", &messages[..], &user()),
            ("streaming", &streaming[..], &streaming[0]),
        ] {
            assert_eq!(
                plan_edit(messages, &edit(edited, "new", &[])),
                None,
                "{case}"
            );
        }
    }

    #[test]
    fn regenerate_replaces_the_last_reply() {
        use MessageStatus::{Complete, Stopped, Streaming};
        let failed = MessageStatus::Failed { error: "e".into() };
        for (case, messages, expected) in [
            ("complete", vec![user(), reply(Complete)], Some(1)),
            ("stopped", vec![user(), reply(Stopped)], Some(1)),
            ("failed", vec![user(), reply(failed)], Some(1)),
            ("streaming", vec![user(), reply(Streaming)], None),
            ("no reply", vec![user(), reply(Complete), user()], None),
            ("no question", vec![reply(Complete)], None),
            ("empty", vec![], None),
            (
                "two tool steps, stopped",
                vec![
                    user(),
                    reply(Complete),
                    message(Role::Tool, Complete),
                    reply(Complete),
                    message(Role::Tool, Complete),
                ],
                Some(1),
            ),
            (
                "failed after a tool step",
                vec![
                    user(),
                    reply(Complete),
                    message(Role::Tool, Complete),
                    reply(MessageStatus::Failed { error: "e".into() }),
                ],
                Some(3),
            ),
            (
                "several messages",
                vec![
                    user(),
                    reply(Complete),
                    user(),
                    reply(Complete),
                    message(Role::Tool, Complete),
                    reply(Complete),
                ],
                Some(3),
            ),
        ] {
            let expected = expected.map(|index: usize| messages[index].id);
            assert_eq!(plan_regenerate(messages.iter()), expected, "{case}");
        }
    }
}
