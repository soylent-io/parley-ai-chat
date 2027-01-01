//! [`ChatProtocol`] for all presets.

use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, SystemTime};

use futures::StreamExt;
use futures::stream::{self, BoxStream};
use genai::ServiceTarget;
use genai::chat::{ChatOptions, ChatRequest as GenaiRequest};
use parley_core::endpoint::{Endpoint, Protocol};
use parley_core::llm::{
    ApiKey, Capabilities, ChatEvent, ChatMessage, ChatProtocol, ChatRequest, ErrorKind, ModelInfo,
    NetworkError, Params, ProviderError, Role,
};

use crate::anthropic::{self, layout::Layout, thinking};
use crate::errors::{Failure, classify, is_empty_chunk};
use crate::events::{EventMapper, NoteFrame, Step};
use crate::http::Api;
use crate::options::{chat_options, service_target, to_genai_request};
use crate::preset::{self, PresetInfo, unlisted_capabilities};
use crate::{Shared, find_model, models};

/// For the first words of a test chat; without it a local server may take long.
const VERIFY_TIMEOUT: Duration = Duration::from_mins(1);
/// For the model list that says what a model accepts.
const LIST_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_RETRIES: u32 = 2;

pub(crate) struct GenaiProtocol {
    connection: Arc<Connection>,
    /// The last model list, if there is one.
    listed: RwLock<Option<Vec<ModelInfo>>>,
}

/// Outlives the protocol in running replies.
struct Connection {
    /// Its base URL ends with `/`.
    endpoint: Endpoint,
    preset: &'static PresetInfo,
    key: Option<ApiKey>,
    shared: Shared,
}

impl GenaiProtocol {
    pub(crate) fn new(
        mut endpoint: Endpoint,
        key: Option<ApiKey>,
        listed: Option<Vec<ModelInfo>>,
        shared: &Shared,
    ) -> Self {
        endpoint.base_url = normalized(&endpoint.base_url);
        if endpoint.protocol == Protocol::Anthropic {
            endpoint.base_url = anthropic::api_url(&endpoint.base_url);
        }
        Self {
            connection: Arc::new(Connection {
                preset: preset::info(endpoint.preset),
                endpoint,
                key,
                shared: shared.clone(),
            }),
            listed: listed.into(),
        }
    }

    /// `None` if the provider was not asked for its models.
    fn is_listed(&self, model: &str) -> Option<bool> {
        let listed = self.listed.read().unwrap_or_else(PoisonError::into_inner);
        let found = find_model(listed.as_deref()?, model);
        Some(found.is_some_and(|found| found.capabilities.is_some()))
    }

    fn call(&self, request: ChatRequest) -> Result<Call, ProviderError> {
        let connection = &self.connection;
        let Connection {
            endpoint, preset, ..
        } = &**connection;
        connection.check_key()?;
        let capabilities = self.capabilities(&request.model);
        let options = chat_options(&request, &capabilities, preset);
        let model = request.model.clone();
        let (request, turn_start) = to_genai_request(request, &capabilities, preset)?;
        let key = connection.key.as_ref();
        Ok(Call {
            target: service_target(preset, &endpoint.base_url, key, &model),
            options,
            request,
            turn_start,
            connection: connection.clone(),
            max_retries: MAX_RETRIES,
        })
    }
}

impl Connection {
    fn api(&self) -> Api<'_> {
        Api {
            http: &self.shared.clients(&self.endpoint.base_url).http,
            preset: self.preset,
            base_url: &self.endpoint.base_url,
            key: self.key.as_ref(),
        }
    }

    fn check_key(&self) -> Result<(), ProviderError> {
        if self.endpoint.needs_key && self.key.is_none() {
            return Err(ErrorKind::Auth.into());
        }
        Ok(())
    }

    /// Logs a failure, without the provider's words, and hides the key in it.
    fn finish(&self, mut failure: Failure) -> ProviderError {
        let request_id = failure.request_id.take();
        let error = failure.presentable(self.key.as_ref());
        tracing::warn!(
            endpoint = %self.endpoint.id,
            preset = ?self.endpoint.preset,
            kind = ?error.kind,
            status = error.status,
            request_id,
            "provider request failed"
        );
        error
    }
}

#[async_trait::async_trait]
impl ChatProtocol for GenaiProtocol {
    fn capabilities(&self, model: &str) -> Capabilities {
        let listed = self.listed.read().unwrap_or_else(PoisonError::into_inner);
        let listed = listed.as_deref().unwrap_or_default();
        models::capabilities(self.connection.preset.id, listed, model)
    }

    async fn attachment_support(&self, model: &str) -> Capabilities {
        let Some(assumed) = unlisted_capabilities(self.connection.preset.id, model) else {
            return self.capabilities(model);
        };
        if self.is_listed(model).is_none() {
            // A failure is logged.
            let _ = tokio::time::timeout(LIST_TIMEOUT, self.models()).await;
        }
        if self.is_listed(model) == Some(true) {
            self.capabilities(model)
        } else {
            assumed
        }
    }

    async fn verify(&self) -> Result<(), ProviderError> {
        let connection = &self.connection;
        connection.check_key()?;
        let verified = models::verify(&connection.api()).await;
        if verified.map_err(|f| connection.finish(f))? {
            return Ok(());
        }
        let Some(model) = &connection.endpoint.default_model else {
            return Err(connection.finish(ErrorKind::ModelNotFound.into()));
        };
        let mut call = self.call(ChatRequest {
            model: model.clone(),
            messages: vec![ChatMessage::text(Role::User, "Hi")],
            params: Params {
                max_tokens: Some(1),
                ..Params::default()
            },
            ..ChatRequest::default()
        })?;
        call.max_retries = 0;
        let mut reply = call.stream();
        let Ok(first) = tokio::time::timeout(VERIFY_TIMEOUT, reply.next()).await else {
            return Err(connection.finish(Failure::network(NetworkError::Timeout)));
        };
        first.transpose().map(drop)
    }

    async fn models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        let connection = &self.connection;
        connection.check_key()?;
        let models = models::list(&connection.api()).await;
        let models = models.map_err(|f| connection.finish(f))?;
        self.listed
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .replace(models.clone());
        Ok(models)
    }

    fn stream(&self, request: ChatRequest) -> BoxStream<'static, Result<ChatEvent, ProviderError>> {
        match self.call(request) {
            Ok(call) => call.stream(),
            Err(error) => stream::iter([Err(error)]).boxed(),
        }
    }
}

/// One reply, possibly after several attempts.
struct Call {
    connection: Arc<Connection>,
    target: ServiceTarget,
    request: GenaiRequest,
    /// Index of its first message after the last one of the user.
    turn_start: usize,
    options: ChatOptions,
    max_retries: u32,
}

impl Call {
    fn stream(self) -> BoxStream<'static, Result<ChatEvent, ProviderError>> {
        let Self {
            connection,
            target,
            request,
            mut turn_start,
            options,
            max_retries,
        } = self;
        async_stream::stream! {
            // Kept for another attempt only: a long conversation is large.
            let mut request = Some(request);
            let mut retries = 0;
            let is_anthropic = connection.preset.protocol == Protocol::Anthropic;
            loop {
                let may_lack_thinking = is_anthropic
                    && request.as_ref().is_some_and(|r| thinking::has_thinking(&r.messages));
                let sent = if retries < max_retries || may_lack_thinking {
                    request.clone()
                } else {
                    request.take()
                };
                let Some(sent) = sent else { return };
                let mut attempt = connection.attempt(target.clone(), sent, options.clone());
                let mut failure = Failure::network(NetworkError::Closed);
                while let Some(step) = attempt.next().await {
                    match step {
                        Step::Nothing => {}
                        Step::Event(event) => {
                            // Text must not arrive twice.
                            request = None;
                            yield Ok(event);
                        }
                        Step::End(events) => {
                            drop(attempt);
                            for event in events {
                                yield Ok(event);
                            }
                            return;
                        }
                        Step::Failed(reason) => {
                            failure = reason;
                            break;
                        }
                    }
                }
                drop(attempt);
                if may_lack_thinking
                    && let Some(request) = &mut request
                    && thinking::remove_rejected(&failure.error, &mut request.messages, &mut turn_start)
                {
                    tracing::info!(
                        endpoint = %connection.endpoint.id,
                        "sending a chat request again without its rejected thinking"
                    );
                    continue;
                }
                if request.is_none() || retries >= max_retries || !failure.is_retryable() {
                    yield Err(connection.finish(failure));
                    return;
                }
                let wait = failure.error.retry_after.unwrap_or_else(|| backoff(retries));
                retries += 1;
                tracing::info!(
                    endpoint = %connection.endpoint.id,
                    status = failure.error.status,
                    retries,
                    ?wait,
                    "retrying a chat request"
                );
                (connection.shared.sleep)(wait).await;
            }
        }
        .boxed()
    }
}

impl Connection {
    /// Sends the request once. Ends after `End` or `Failed`.
    fn attempt(
        &self,
        target: ServiceTarget,
        request: GenaiRequest,
        mut options: ChatOptions,
    ) -> BoxStream<'_, Step> {
        let preset = self.preset.id;
        async_stream::stream! {
            let note = NoteFrame::default();
            let mut layout = None;
            match self.preset.protocol {
                // genai reports the errors of the others itself.
                Protocol::Ollama | Protocol::Gemini => {
                    let sink = note.clone();
                    options = options.with_raw_frame_fn(move |_, frame| sink.offer(frame.data));
                }
                Protocol::Anthropic => {
                    let sink = layout.insert(Layout::default()).clone();
                    options = options.with_raw_frame_fn(move |_, frame| sink.offer(frame.data));
                }
                Protocol::OpenAiCompatible => {}
            }
            let has_tools = request.tools.is_some();
            let genai = &self.shared.clients(&self.endpoint.base_url).genai;
            let response = genai.exec_chat_stream(target, request, Some(&options)).await;
            let failure = match response {
                Err(error) => classify(&error, preset, SystemTime::now()),
                Ok(response) => {
                    let mut events = response.stream;
                    let mut mapper = EventMapper::new(preset, has_tools, layout.clone());
                    loop {
                        match events.next().await {
                            Some(Ok(event)) => match mapper.map(event) {
                                Step::Failed(failure) => break failure,
                                step => yield step,
                            },
                            // It may have only usage; the reply goes on.
                            Some(Err(error)) if is_empty_chunk(&error, preset) && note.is_empty() => {}
                            Some(Err(error)) => {
                                break classify(&error, preset, SystemTime::now());
                            }
                            None => break Failure::network(NetworkError::Closed),
                        }
                    }
                }
            };
            let mut failure = note.explain(failure, preset, SystemTime::now());
            // Hidden thinking is paid too and may have taken minutes.
            failure.no_retry |= layout.is_some_and(|layout| layout.has_started());
            yield Step::Failed(failure);
        }
        .boxed()
    }
}

/// 1 s, then 2 s, plus up to a quarter so that clients do not retry in step.
fn backoff(retries: u32) -> Duration {
    let base = Duration::from_secs(1 << retries);
    let random = getrandom::u32().unwrap_or_default();
    base + base / 4 * (random % 1000) / 1000
}

/// Relative paths are resolved against the base URL, so it must end with `/`.
fn normalized(base_url: &str) -> String {
    format!("{}/", base_url.trim().trim_end_matches('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_url_ends_with_one_slash() {
        for url in ["http://h/v1", "http://h/v1/", " http://h/v1// "] {
            assert_eq!(normalized(url), "http://h/v1/");
        }
    }

    #[test]
    fn backoff_doubles_with_jitter() {
        for (retries, secs) in [(0, 1), (1, 2)] {
            let base = Duration::from_secs(secs);
            assert!((base..=base * 5 / 4).contains(&backoff(retries)));
        }
    }
}
