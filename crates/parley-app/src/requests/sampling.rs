//! A server's request for the reply of a model, as the user sees and edits it.

use iced::widget::image::Handle;
use iced::widget::text_editor;
use parley_core::domain::{Role, SessionId};
use parley_core::endpoint::EndpointId;
use parley_core::llm::StopReason;
use parley_core::mcp::{McpServer, SamplingPolicy};
use parley_core::text::visible;
use parley_mcp::sampling::{
    Candidate, Choice, Priorities, SamplingMessage, SamplingPart, SamplingRequest, select_model,
};

use super::Context;
use crate::models::offered;

/// A text in a field.
pub struct Text {
    /// Sent unless the user edits it: the field may change line endings.
    original: String,
    pub content: text_editor::Content,
    is_edited: bool,
    /// It has characters that the field cannot show.
    has_hidden: bool,
}

impl Text {
    pub fn new(text: String) -> Self {
        Self {
            content: text_editor::Content::with_text(&text),
            has_hidden: has_hidden(&text),
            original: text,
            is_edited: false,
        }
    }

    pub fn perform(&mut self, action: text_editor::Action) {
        let is_edit = action.is_edit();
        self.content.perform(action);
        if is_edit {
            self.is_edited = true;
            self.has_hidden = has_hidden(&self.content.text());
        }
    }

    pub fn text(&self) -> String {
        if self.is_edited {
            self.content.text()
        } else {
            self.original.clone()
        }
    }
}

fn has_hidden(text: &str) -> bool {
    visible(text) != text
}

pub struct Message {
    pub role: Role,
    pub parts: Vec<Part>,
}

pub enum Part {
    Text(Text),
    Image {
        part: SamplingPart,
        /// Once it is decoded.
        thumbnail: Option<Handle>,
    },
}

/// Which text of the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    System,
    /// Part of a message.
    Part(usize, usize),
    /// What the model answered.
    Reply,
}

pub struct Sampling {
    pub system: Option<Text>,
    pub messages: Vec<Message>,
    /// As it is typed.
    pub max_tokens: String,
    /// The user cannot go beyond it.
    pub token_limit: u32,
    pub temperature: Option<f32>,
    pub priorities: Priorities,
    pub endpoint: Option<EndpointId>,
    pub model: String,
    pub step: Step,
    /// Why it did not work.
    pub error: Option<String>,
}

pub enum Step {
    Review,
    Running {
        /// The server gets the reply without a review.
        is_allowed: bool,
        /// Dropping it ends the request.
        work: Option<iced::task::Handle>,
    },
    Replied {
        text: Text,
        model: String,
        stop_reason: StopReason,
    },
}

impl Sampling {
    pub fn new(request: SamplingRequest, server: &McpServer, choice: Option<Choice>) -> Self {
        let token_limit = request.max_tokens.min(server.sampling_max_tokens);
        let messages = request.messages.into_iter().map(|message| Message {
            role: message.role,
            parts: message.parts.into_iter().map(part).collect(),
        });
        let (endpoint, model) =
            choice.map_or_default(|choice| (Some(choice.endpoint), choice.model));
        Self {
            system: request.system.map(Text::new),
            messages: messages.collect(),
            max_tokens: token_limit.to_string(),
            token_limit,
            temperature: request.temperature,
            priorities: request.priorities,
            endpoint,
            model,
            step: Step::Review,
            error: None,
        }
    }

    pub fn field_mut(&mut self, field: Field) -> Option<&mut Text> {
        match field {
            Field::System => self.system.as_mut(),
            Field::Part(message, part) => {
                match self.messages.get_mut(message)?.parts.get_mut(part)? {
                    Part::Text(text) => Some(text),
                    Part::Image { .. } => None,
                }
            }
            // It belongs to the step.
            Field::Reply => None,
        }
    }

    /// The images that are not decoded, with their places.
    pub fn images(&self) -> Vec<(usize, usize, std::sync::Arc<Vec<u8>>)> {
        let mut images = Vec::new();
        for (message, m) in self.messages.iter().enumerate() {
            for (part, p) in m.parts.iter().enumerate() {
                if let Part::Image {
                    part: SamplingPart::Image { bytes, .. },
                    thumbnail: None,
                } = p
                {
                    images.push((message, part, bytes.clone()));
                }
            }
        }
        images
    }

    pub fn show_image(&mut self, message: usize, part: usize, image: Handle) {
        let message = self.messages.get_mut(message);
        if let Some(Part::Image { thumbnail, .. }) = message.and_then(|m| m.parts.get_mut(part)) {
            *thumbnail = Some(image);
        }
    }

    /// `None` if it is not a number in the limit.
    pub fn tokens(&self) -> Option<u32> {
        let tokens = self.max_tokens.trim().parse().ok();
        tokens.filter(|tokens| (1..=self.token_limit).contains(tokens))
    }

    pub fn can_run(&self) -> bool {
        self.endpoint.is_some() && !self.model.trim().is_empty() && self.tokens().is_some()
    }

    pub fn has_hidden_characters(&self) -> bool {
        let parts = self.messages.iter().flat_map(|message| &message.parts);
        let texts = parts.filter_map(|part| match part {
            Part::Text(text) => Some(text),
            Part::Image { .. } => None,
        });
        self.system.iter().chain(texts).any(|text| text.has_hidden)
    }

    /// As the user left it.
    pub fn request(&self) -> Option<SamplingRequest> {
        let messages = self.messages.iter().map(|message| SamplingMessage {
            role: message.role,
            parts: message
                .parts
                .iter()
                .map(|part| match part {
                    Part::Text(text) => SamplingPart::Text(text.text()),
                    Part::Image { part, .. } => part.clone(),
                })
                .collect(),
        });
        Some(SamplingRequest {
            system: self.system.as_ref().map(Text::text),
            messages: messages.collect(),
            max_tokens: self.tokens()?,
            temperature: self.temperature,
            hints: vec![],
            priorities: self.priorities,
        })
    }
}

fn part(part: SamplingPart) -> Part {
    match part {
        SamplingPart::Text(text) => Part::Text(Text::new(text)),
        image @ SamplingPart::Image { .. } => Part::Image {
            part: image,
            thumbnail: None,
        },
    }
}

/// The model to begin with; see [`select_model`]. `chat`: where the server was
/// called; else the open one counts. Hints count only if the user sees the choice:
/// the model could cost more, or send the text to another provider.
pub fn propose(
    request: &SamplingRequest,
    server: &McpServer,
    chat: Option<SessionId>,
    context: &Context<'_>,
) -> Option<Choice> {
    let Context {
        settings, models, ..
    } = context;
    let candidates: Vec<_> = settings
        .endpoints
        .iter()
        .map(|endpoint| {
            let listed = offered(models.list(&endpoint.id), models.free_only);
            let mut ids: Vec<_> = listed.map(|model| model.id.as_str()).collect();
            if ids.is_empty() {
                ids.extend(endpoint.default_model.as_deref());
            }
            Candidate {
                endpoint: endpoint.id.clone(),
                models: ids,
            }
        })
        .collect();
    let of_chat = if let Some(chat) = chat {
        context.chat.replying(chat)
    } else {
        let open = context.chat.open_chat();
        let target = open.and_then(|open| open.target(settings));
        target.and_then(|target| Some((target.endpoint, target.model?)))
    };
    let of_chat = of_chat.map(|(endpoint, model)| Choice {
        endpoint: endpoint.id.clone(),
        model: model.to_owned(),
    });
    let default = settings.default_endpoint().and_then(|endpoint| {
        Some(Choice {
            endpoint: endpoint.id.clone(),
            model: endpoint.default_model.clone()?,
        })
    });
    let hints = match server.sampling {
        SamplingPolicy::AlwaysAllow => &[],
        SamplingPolicy::Ask | SamplingPolicy::Off => &request.hints[..],
    };
    select_model(&server.sampling_model, hints, &candidates, of_chat, default)
}
