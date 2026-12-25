//! The search field and what was found.

use parley_core::domain::{MessageId, SessionId};
use parley_core::search::Query;
use parley_core::store::{SearchHit, SessionSummary};

use super::Direction;

#[derive(Debug, Default)]
pub struct Search {
    text: String,
    /// Of the text; `None` if there is nothing to search for.
    query: Option<Query>,
    /// Counts the changes of the text: an answer for an earlier one is ignored.
    generation: u64,
    /// The search for the text has begun.
    is_running: bool,
    results: Option<Results>,
    /// A result was opened.
    opened: bool,
}

/// As they were found, perhaps for an earlier text.
#[derive(Debug)]
pub struct Results {
    generation: u64,
    pub text: String,
    /// The query has words too short to be found in messages.
    pub titles_only: bool,
    pub hits: Vec<SearchHit>,
    /// The result that Enter opens.
    pub highlighted: usize,
}

impl Search {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn results(&self) -> Option<&Results> {
        self.results.as_ref()
    }

    /// Something to search for is entered: the results replace the list.
    pub fn is_active(&self) -> bool {
        self.query.is_some()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Returns what the results for the text will be known by.
    pub fn set_text(&mut self, text: String) -> u64 {
        self.query = Query::new(&text);
        self.text = text;
        self.generation += 1;
        self.is_running = false;
        if self.query.is_none() {
            self.results = None;
        }
        self.generation
    }

    /// Back to the list. True if a result was opened.
    pub fn end(&mut self) -> bool {
        self.set_text(String::new());
        std::mem::take(&mut self.opened)
    }

    fn is_current(&self, generation: u64) -> bool {
        self.is_active() && generation == self.generation
    }

    /// The results are not for an earlier text.
    pub fn is_done(&self) -> bool {
        let results = self.results.as_ref();
        results.is_some_and(|results| results.generation == self.generation)
    }

    /// What to search for, if the text is still the same and this has not begun.
    pub fn begin(&mut self, generation: u64) -> Option<Query> {
        if !self.is_current(generation) || self.is_done() || self.is_running {
            return None;
        }
        self.is_running = true;
        self.query.clone()
    }

    /// Lets it begin again. False if the text has changed since.
    pub fn failed(&mut self, generation: u64) -> bool {
        let is_current = self.is_current(generation);
        if is_current {
            self.is_running = false;
        }
        is_current
    }

    /// False if the text has changed since.
    pub fn found(&mut self, generation: u64, hits: Vec<SearchHit>) -> bool {
        let Some(query) = self.query.as_ref().filter(|_| self.is_current(generation)) else {
            return false;
        };
        self.is_running = false;
        self.results = Some(Results {
            generation,
            text: self.text.trim().to_owned(),
            titles_only: query.titles_only(),
            hits,
            highlighted: 0,
        });
        true
    }

    /// Highlights the next or previous result, if there is one.
    pub fn step(&mut self, direction: Direction) {
        if let Some(results) = &mut self.results {
            let last = results.hits.len().saturating_sub(1);
            results.highlighted = match direction {
                Direction::Previous => results.highlighted.saturating_sub(1),
                Direction::Next => (results.highlighted + 1).min(last),
            };
        }
    }

    /// False if there is no such result any more.
    pub fn highlight(&mut self, id: SessionId) -> bool {
        if let Some(results) = &mut self.results
            && let Some(index) = results.hits.iter().position(|hit| hit.session.id == id)
        {
            results.highlighted = index;
            return true;
        }
        false
    }

    /// Opens the highlighted result: the session, and the message that matches.
    pub fn open(&mut self) -> Option<(SessionSummary, Option<MessageId>)> {
        let results = self.results.as_ref()?;
        let hit = results.hits.get(results.highlighted)?;
        let message = hit.message.as_ref().map(|(id, _)| *id);
        let opened = (hit.session.clone(), message);
        self.opened = true;
        Some(opened)
    }

    /// The session was deleted.
    pub fn remove(&mut self, id: SessionId) {
        if let Some(results) = &mut self.results {
            results.hits.retain(|hit| hit.session.id != id);
            let last = results.hits.len().saturating_sub(1);
            results.highlighted = results.highlighted.min(last);
        }
    }
}
