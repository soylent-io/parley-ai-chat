//! Search in titles and messages. The index of the messages is kept current by
//! triggers (`0003_search.sql`).

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use rusqlite::params;

use super::StoreInner;
use crate::clock::UnixMillis;
use crate::domain::{MessageId, SessionId};
use crate::search::{Query, Span};
use crate::store::{Result, SearchHit};

/// Enough sessions to rank: words found in more of them are too common for the
/// rank to say much.
const MAX_SESSIONS: usize = 200;
/// As above. Fewer than would take noticeable time.
const MAX_MESSAGES: usize = 2000;
/// Limits the time for words whose parts are frequent although they are not.
const MAX_CANDIDATES: usize = 20_000;

/// Messages that may match, the latest first. `CROSS JOIN` keeps the index first.
pub(super) const CANDIDATES: &str = "
    SELECT t.session_id, t.message_id, t.text, s.updated_at
    FROM search_index CROSS JOIN search_texts t ON t.id = search_index.rowid
        CROSS JOIN sessions s ON s.id = t.session_id
    WHERE search_index MATCH ?1 ORDER BY search_index.rowid DESC LIMIT ?2";

struct Found {
    score: f64,
    updated_at: UnixMillis,
    message: MessageId,
    text: String,
}

impl StoreInner {
    pub fn search(&self, query: &Query, limit: usize) -> Result<Vec<SearchHit>> {
        let mut hits = self.search_titles(query, limit)?;
        if query.titles_only() || hits.len() >= limit {
            return Ok(hits);
        }
        let titled = hits.iter().map(|hit| hit.session.id).collect();
        let mut found = Vec::from_iter(self.search_messages(query, &titled)?);
        found.sort_by(|(_, a), (_, b)| {
            let by_score = b.score.total_cmp(&a.score);
            by_score.then_with(|| b.updated_at.cmp(&a.updated_at))
        });
        for (session, found) in found.into_iter().take(limit - hits.len()) {
            let message = (found.message, query.excerpt(&found.text));
            hits.push(self.hit(query, session, Some(message))?);
        }
        Ok(hits)
    }

    /// Reads all titles, which takes a few milliseconds for 10,000.
    fn search_titles(&self, query: &Query, limit: usize) -> Result<Vec<SearchHit>> {
        let mut titles = self.conn.prepare_cached(
            "SELECT id, title FROM sessions WHERE title IS NOT NULL
             ORDER BY updated_at DESC, id DESC",
        )?;
        let mut rows = titles.query([])?;
        let mut hits = Vec::new();
        while hits.len() < limit
            && let Some(row) = rows.next()?
        {
            let title: String = row.get(1)?;
            if query.score(&title).is_some() {
                hits.push(self.hit(query, row.get(0)?, None)?);
            }
        }
        Ok(hits)
    }

    /// The best match of each session, except for these.
    fn search_messages(
        &self,
        query: &Query,
        except: &HashSet<SessionId>,
    ) -> Result<HashMap<SessionId, Found>> {
        let mut candidates = self.conn.prepare_cached(CANDIDATES)?;
        let mut rows = candidates.query(params![query.candidates(), MAX_CANDIDATES])?;
        let mut sessions: HashMap<_, Found> = HashMap::new();
        let mut messages = 0;
        while messages < MAX_MESSAGES
            && sessions.len() < MAX_SESSIONS
            && let Some(row) = rows.next()?
        {
            let session = row.get(0)?;
            if except.contains(&session) {
                continue;
            }
            let text: String = row.get(2)?;
            let Some(score) = query.score(&text) else {
                continue;
            };
            messages += 1;
            match sessions.entry(session) {
                Entry::Occupied(best) if best.get().score >= score => {}
                entry => {
                    entry.insert_entry(Found {
                        score,
                        updated_at: row.get(3)?,
                        message: row.get(1)?,
                        text,
                    });
                }
            }
        }
        Ok(sessions)
    }

    fn hit(
        &self,
        query: &Query,
        id: SessionId,
        message: Option<(MessageId, Vec<Span>)>,
    ) -> Result<SearchHit> {
        let session = self.session_summary(id)?;
        let title = query.highlight(session.title.as_deref().unwrap_or_default());
        Ok(SearchHit {
            session,
            title,
            message,
        })
    }
}
