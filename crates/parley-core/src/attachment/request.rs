//! Attachments in a request to a model.

use std::collections::BTreeMap;
use std::{fs, io};

use tokio::task::spawn_blocking;

use crate::Redacted;
use crate::domain::{Attachment, AttachmentId, AttachmentKind, Message};
use crate::llm::{Capabilities, ChatProtocol, Part, ResolvedAttachment};
use crate::store::{Store, StoreError};

/// The attachments of a conversation as the model gets them.
#[derive(Debug, Default)]
pub struct Resolved {
    pub parts: BTreeMap<AttachmentId, Part>,
    /// Tells the user what was left out.
    pub notice: Option<String>,
}

/// What the model does not accept, if this is such an attachment.
fn unaccepted(kind: AttachmentKind, capabilities: &Capabilities) -> Option<&'static str> {
    match kind {
        AttachmentKind::Image if !capabilities.images => Some("images"),
        AttachmentKind::Pdf if !capabilities.pdf => Some("PDFs"),
        _ => None,
    }
}

/// Sentences for the user that name the attachments the model does not accept;
/// `None` if it accepts all.
pub fn refusals(
    model: &str,
    capabilities: &Capabilities,
    attachments: &[Attachment],
) -> Option<String> {
    let mut sentences = Vec::new();
    for (kind, advice) in [
        (AttachmentKind::Image, ""),
        (
            AttachmentKind::Pdf,
            " Use a provider that does, such as Gemini.",
        ),
    ] {
        let refused = attachments.iter().filter(|a| a.kind == kind);
        let names: Vec<_> = refused.map(|a| a.file_name.as_str()).collect();
        if let Some(what) = unaccepted(kind, capabilities)
            && !names.is_empty()
        {
            let names = names.join(", ");
            sentences.push(format!("{model} does not accept {what}: {names}.{advice}"));
        }
    }
    (!sentences.is_empty()).then(|| sentences.join(" "))
}

/// Loads the attachments of these messages. Those the model does not accept or
/// that cannot be read become notes for it.
pub async fn load(
    store: &Store,
    protocol: &dyn ChatProtocol,
    model: &str,
    history: &[Message],
) -> Result<Resolved, StoreError> {
    let Some(session) = history
        .iter()
        .find(|message| !message.attachments.is_empty())
        .map(|message| message.session_id)
    else {
        return Ok(Resolved::default());
    };
    let stored = store.list_attachments(session).await?;
    let mut stored: BTreeMap<_, _> = stored.into_iter().map(|a| (a.id, a)).collect();
    let ids = history.iter().flat_map(|message| &message.attachments);
    let attachments: Vec<_> = ids.filter_map(|id| stored.remove(id)).collect();
    // The provider may have to be asked.
    let capabilities = if attachments.iter().all(|a| a.kind == AttachmentKind::Text) {
        protocol.capabilities(model)
    } else {
        protocol.attachment_support(model).await
    };
    let (store, model) = (store.clone(), model.to_owned());
    let resolve = move || {
        resolve(attachments, &model, &capabilities, |attachment| {
            fs::read(store.attachment_path(attachment))
        })
    };
    let resolved = spawn_blocking(resolve).await;
    resolved.map_err(|error| StoreError::Io(error.into()))
}

fn resolve(
    attachments: Vec<Attachment>,
    model: &str,
    capabilities: &Capabilities,
    read: impl Fn(&Attachment) -> io::Result<Vec<u8>>,
) -> Resolved {
    let refused = refusals(model, capabilities, &attachments);
    let refused = refused.map(|refused| format!("Earlier attachments were left out. {refused}"));
    let mut missing = Vec::new();
    let mut parts = BTreeMap::new();
    for attachment in attachments {
        let name = &attachment.file_name;
        let part = if let Some(what) = unaccepted(attachment.kind, capabilities) {
            omitted(name, &format!("model does not accept {what}"))
        } else {
            match read(&attachment) {
                Ok(bytes) => Part::Attachment(ResolvedAttachment {
                    file_name: name.clone(),
                    media_type: attachment.media_type.clone(),
                    kind: attachment.kind,
                    data: Redacted::new(bytes.into()),
                }),
                Err(error) => {
                    tracing::warn!(id = %attachment.id, %error, "attachment not readable");
                    missing.push(name.clone());
                    omitted(name, "file cannot be read")
                }
            }
        };
        parts.insert(attachment.id, part);
    }
    let missing = (!missing.is_empty()).then(|| {
        let names = missing.join(", ");
        format!("Left out because they cannot be read: {names}.")
    });
    let notices: Vec<_> = refused.into_iter().chain(missing).collect();
    Resolved {
        parts,
        notice: (!notices.is_empty()).then(|| notices.join(" ")),
    }
}

fn omitted(name: &str, reason: &str) -> Part {
    Part::Text(format!("[Attachment \"{name}\" omitted: {reason}]"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attachment(name: &str, kind: AttachmentKind) -> Attachment {
        Attachment {
            id: AttachmentId::generate(),
            sha256: String::new(),
            file_name: name.into(),
            media_type: "m/t".into(),
            byte_size: 1,
            kind,
        }
    }

    fn accepting(images: bool, pdf: bool) -> Capabilities {
        Capabilities {
            images,
            pdf,
            ..Capabilities::default()
        }
    }

    #[test]
    fn refused_attachments_are_named() {
        let all = [
            attachment("a.png", AttachmentKind::Image),
            attachment("b.pdf", AttachmentKind::Pdf),
            attachment("c.rs", AttachmentKind::Text),
            attachment("d.png", AttachmentKind::Image),
        ];
        let images = "m does not accept images: a.png, d.png.";
        let pdfs = "m does not accept PDFs: b.pdf. Use a provider that does, such as Gemini.";
        for (capabilities, expected) in [
            (accepting(true, true), None),
            (accepting(false, true), Some(images.into())),
            (accepting(true, false), Some(pdfs.into())),
            (accepting(false, false), Some(format!("{images} {pdfs}"))),
        ] {
            assert_eq!(refusals("m", &capabilities, &all), expected);
        }
    }

    #[test]
    fn unusable_attachments_become_notes() {
        let image = attachment("a.png", AttachmentKind::Image);
        let text = attachment("b.rs", AttachmentKind::Text);
        let gone = attachment("c.rs", AttachmentKind::Text);
        let all = vec![image.clone(), text.clone(), gone.clone()];
        let read = |a: &Attachment| match a.file_name.as_str() {
            "c.rs" => Err(io::ErrorKind::NotFound.into()),
            _ => Ok(b"x".to_vec()),
        };
        let resolved = resolve(all, "m", &accepting(false, false), read);
        let note = |text: &str| Part::Text(text.into());
        assert_eq!(
            resolved.parts[&image.id],
            note("[Attachment \"a.png\" omitted: model does not accept images]")
        );
        assert_eq!(
            resolved.parts[&gone.id],
            note("[Attachment \"c.rs\" omitted: file cannot be read]")
        );
        assert_eq!(
            resolved.parts[&text.id],
            Part::Attachment(ResolvedAttachment {
                file_name: "b.rs".into(),
                media_type: "m/t".into(),
                kind: AttachmentKind::Text,
                data: Redacted::new(b"x".to_vec().into()),
            })
        );
        assert_eq!(
            resolved.notice.unwrap(),
            "Earlier attachments were left out. m does not accept images: a.png. \
             Left out because they cannot be read: c.rs."
        );
        let resolved = resolve(vec![image], "m", &accepting(true, false), read);
        assert!(matches!(
            resolved.parts.values().next(),
            Some(Part::Attachment(_))
        ));
        assert_eq!(resolved.notice, None);
    }
}
