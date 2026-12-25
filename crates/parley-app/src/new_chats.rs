//! Settings → New chats: what a new chat starts with.

use parley_core::settings::Settings;

use crate::models::Pick;

pub fn apply(pick: Pick, settings: &mut Settings) {
    match pick {
        Pick::Endpoint(id) => settings.default_endpoint = Some(id),
        // Of the default endpoint.
        Pick::Model(model) => {
            let id = settings.default_endpoint().map(|e| e.id.clone());
            if let Some(endpoint) = id.and_then(|id| settings.endpoint_mut(&id)) {
                endpoint.default_model = Some(model);
            }
        }
        Pick::Params(params) => settings.new_session = params,
    }
}
