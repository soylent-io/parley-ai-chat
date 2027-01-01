//! Importing servers from the `mcpServers` JSON of other apps.

use iced::widget::text_editor::{self, Content};
use parley_core::Redacted;
use parley_core::mcp::{McpServer, ServerId};
use parley_core::settings::Settings;
use parley_mcp::{ImportEntry, Secrets, parse_import};

#[derive(Debug, Clone)]
pub enum ImportMessage {
    Edit(Redacted<text_editor::Action>),
    PickFile,
    /// `None`: cancelled.
    FileRead(Result<Option<Redacted<String>>, String>),
    /// Show what is in the text.
    Preview,
    Choose(usize, bool),
    /// To the text.
    Back,
    Add,
    Cancel,
}

#[derive(Default)]
pub struct Import {
    /// May contain secrets.
    pub text: Content,
    /// Read from the text, with whether the user wants them; `None`: not read yet.
    pub entries: Option<Vec<(ImportEntry, bool)>>,
    pub error: Option<String>,
    pub is_saving: bool,
}

impl Import {
    pub fn read(&mut self, settings: &Settings) {
        let names: Vec<&str> = settings
            .mcp_servers
            .iter()
            .map(|s| s.name.as_str())
            .collect();
        match parse_import(&self.text.text(), &names) {
            Ok(entries) => {
                let entries = entries.into_iter().map(|entry| {
                    let is_usable = entry.server.is_ok();
                    (entry, is_usable)
                });
                self.entries = Some(entries.collect());
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub fn choose(&mut self, index: usize, chosen: bool) {
        let entry = self.entries.as_mut().and_then(|all| all.get_mut(index));
        if let Some((entry, is_chosen)) = entry {
            *is_chosen = chosen && entry.server.is_ok();
        }
    }

    pub fn chosen(&self) -> impl Iterator<Item = &(McpServer, Secrets)> {
        let entries = self.entries.iter().flatten().filter(|(_, chosen)| *chosen);
        entries.filter_map(|(entry, _)| entry.server.as_ref().ok())
    }

    /// Adds the chosen servers. Returns the secrets to store.
    pub fn add(&self, settings: &mut Settings) -> Vec<(ServerId, Secrets)> {
        let mut all = vec![];
        for (server, secrets) in self.chosen() {
            settings.mcp_servers.push(server.clone());
            if !secrets.is_empty() {
                all.push((server.id.clone(), secrets.clone()));
            }
        }
        all
    }
}
