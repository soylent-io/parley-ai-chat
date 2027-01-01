//! Displayed formulas: a thread typesets them, and the pictures are kept while there is
//! room for them.

use std::collections::hash_map::Entry as MapEntry;
use std::collections::{HashMap, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use futures::StreamExt;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::stream::{self, BoxStream};
use iced::widget::svg::Handle;
use parley_core::math::DisplayFormula;
use parley_typst::math::{FormulaStyle, MathError, MathRenderer, RenderedFormula};

use crate::ui::style::STYLE;

const MAX_ENTRIES: usize = 256;
/// Of SVG text.
const MAX_BYTES: usize = 4 * 1024 * 1024;
/// Answers of this time are shown together: each time, all messages are laid out.
const COLLECT_TIME: Duration = Duration::from_millis(50);
/// After this time without formulas, fonts and caches are freed.
const REST_AFTER: Duration = Duration::from_secs(5);

/// Red, green and blue.
pub type Rgb = [u8; 3];

/// Which picture. The size of the text is always the same.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FormulaKey {
    /// LaTeX without delimiters.
    pub source: Arc<str>,
    pub color: Rgb,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub svg: Handle,
    /// In logical pixels.
    pub size: (u32, u32),
    /// How long the SVG is.
    bytes: usize,
}

impl From<RenderedFormula> for Picture {
    fn from(formula: RenderedFormula) -> Self {
        Self {
            bytes: formula.svg.len(),
            size: (formula.width, formula.height),
            svg: Handle::from_memory(formula.svg.into_bytes()),
        }
    }
}

/// The size of a picture, or why there is none.
pub type Known = Result<(u32, u32), MathError>;

fn known(result: &Result<Picture, MathError>) -> Known {
    result
        .as_ref()
        .map(|picture| picture.size)
        .map_err(|error| *error)
}

pub type Answer = (FormulaKey, Result<Picture, MathError>);

/// A displayed formula of a message.
#[derive(Debug, Clone)]
pub struct Formula {
    pub source: Arc<str>,
    /// As it is in the reply.
    pub raw: String,
    /// The size of its picture, which may no longer be kept, or why there is none.
    pub known: Option<Known>,
    /// Asked for, to know its size before it is in view.
    asked: bool,
}

impl Formula {
    pub fn new(formula: DisplayFormula) -> Self {
        Self {
            source: formula.source.into(),
            raw: formula.raw,
            known: None,
            asked: false,
        }
    }

    pub fn is(&self, formula: &DisplayFormula) -> bool {
        self.raw == formula.raw
    }

    fn key(&self, color: Rgb) -> FormulaKey {
        let source = self.source.clone();
        FormulaKey { source, color }
    }
}

/// Keeps the pictures that were shown last.
#[derive(Default)]
struct Cache {
    entries: HashMap<FormulaKey, Entry>,
    bytes: usize,
    /// Of the entry used last, and of the one that goes first.
    newest: i64,
    oldest: i64,
}

struct Entry {
    result: Result<Picture, MathError>,
    used: i64,
}

impl Entry {
    fn bytes(&self) -> usize {
        self.result.as_ref().map_or(0, |picture| picture.bytes)
    }
}

impl Cache {
    fn get(&self, key: &FormulaKey) -> Option<&Result<Picture, MathError>> {
        self.entries.get(key).map(|entry| &entry.result)
    }

    /// It is shown. False if it is not there.
    fn touch(&mut self, key: &FormulaKey) -> bool {
        let Some(entry) = self.entries.get_mut(key) else {
            return false;
        };
        self.newest += 1;
        entry.used = self.newest;
        true
    }

    /// One that is not shown must not take the place of another that was: it is the
    /// first to go.
    fn insert(&mut self, answer: Answer, is_shown: bool) {
        let (key, result) = answer;
        let used = if is_shown {
            self.newest += 1;
            self.newest
        } else {
            self.oldest -= 1;
            self.oldest
        };
        let entry = Entry { result, used };
        self.bytes += entry.bytes();
        match self.entries.entry(key) {
            MapEntry::Occupied(mut old) => {
                // It may have been asked for twice.
                let used = old.get().used.max(used);
                self.bytes -= old.insert(Entry { used, ..entry }).bytes();
            }
            MapEntry::Vacant(place) => {
                place.insert(entry);
            }
        }
        while self.entries.len() > MAX_ENTRIES || self.bytes > MAX_BYTES {
            let first = self.entries.iter().min_by_key(|(_, entry)| entry.used);
            let Some(first) = first.map(|(key, _)| key.clone()) else {
                break;
            };
            if let Some(entry) = self.entries.remove(&first) {
                self.bytes -= entry.bytes();
            }
        }
    }
}

/// The pictures, and which ones are on their way.
#[derive(Default)]
pub struct Formulas {
    cache: Cache,
    /// Whether they are shown, and not only asked for ahead.
    pending: HashMap<FormulaKey, bool>,
    color: Rgb,
    /// Before the theme changed.
    last_color: Option<Rgb>,
}

impl Formulas {
    /// In the colour of the theme, or in the last one's until it is there.
    pub fn picture(&self, formula: &Formula) -> Option<&Picture> {
        let colors = [Some(self.color), self.last_color];
        let mut colors = colors.into_iter().flatten();
        colors.find_map(|color| self.cache.get(&formula.key(color))?.as_ref().ok())
    }

    pub fn color(&self) -> Rgb {
        self.color
    }

    /// Those of these formulas that were never asked for.
    pub fn ahead<'a>(
        &mut self,
        formulas: impl Iterator<Item = &'a mut Formula>,
        color: Rgb,
    ) -> Vec<FormulaKey> {
        if self.color != color {
            self.last_color = Some(std::mem::replace(&mut self.color, color));
        }
        let mut wanted = Vec::new();
        for formula in formulas {
            if std::mem::replace(&mut formula.asked, true) {
                continue;
            }
            let key = formula.key(color);
            if let Some(result) = self.cache.get(&key) {
                formula.known = Some(known(result));
            } else if !self.pending.contains_key(&key) {
                self.pending.insert(key.clone(), false);
                wanted.push(key);
            }
        }
        wanted
    }

    /// The formula is or will soon be in view. Returns what to ask for first.
    pub fn shown(&mut self, formula: &Formula) -> Option<FormulaKey> {
        let key = formula.key(self.color);
        let is_there = self.cache.touch(&key) || matches!(formula.known, Some(Err(_)));
        if is_there || self.pending.insert(key.clone(), true) == Some(true) {
            return None;
        }
        Some(key)
    }

    /// Returns what is known now of the formulas with these sources.
    pub fn rendered(&mut self, answers: Vec<Answer>) -> HashMap<Arc<str>, Known> {
        let mut sizes = HashMap::new();
        for (key, result) in answers {
            sizes.insert(key.source.clone(), known(&result));
            let is_shown = self.pending.remove(&key) == Some(true);
            self.cache.insert((key, result), is_shown);
        }
        sizes
    }

    /// All that were asked for are there.
    #[cfg(test)]
    pub fn is_idle(&self) -> bool {
        self.pending.is_empty()
    }

    /// Nothing that was asked for is needed. False if nothing was.
    pub fn stop(&mut self) -> bool {
        let is_any = !self.pending.is_empty();
        self.pending.clear();
        is_any
    }
}

/// Makes the renderer on the thread that uses it.
pub type MakeRenderer = Arc<dyn Fn() -> Box<dyn MathRenderer> + Send + Sync>;

struct Job {
    key: FormulaKey,
    answer: UnboundedSender<Answer>,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    is_closed: bool,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    changed: Condvar,
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits for the next job; `None` once closed. `rest` runs if that takes long.
    fn next(&self, rest: impl FnOnce()) -> Option<Job> {
        let mut rest = Some(rest);
        let mut queue = self.queue();
        loop {
            if queue.is_closed {
                return None;
            }
            if let Some(job) = queue.jobs.pop_front() {
                return Some(job);
            }
            if rest.is_none() {
                let waited = self.changed.wait(queue);
                queue = waited.unwrap_or_else(PoisonError::into_inner);
                continue;
            }
            let waited = self.changed.wait_timeout(queue, REST_AFTER);
            let (waiting, time) = waited.unwrap_or_else(PoisonError::into_inner);
            queue = waiting;
            if time.timed_out()
                && queue.jobs.is_empty()
                && let Some(rest) = rest.take()
            {
                drop(queue);
                rest();
                queue = self.queue();
            }
        }
    }
}

/// The thread that typesets. It starts with the first formula: until then no fonts are
/// loaded.
pub struct MathWorker {
    make: MakeRenderer,
    shared: Arc<Shared>,
    is_running: bool,
}

impl MathWorker {
    pub fn new(make: MakeRenderer) -> Self {
        Self {
            make,
            shared: Arc::default(),
            is_running: false,
        }
    }

    /// Typesets these before all others, the first one first.
    pub fn render(&mut self, keys: Vec<FormulaKey>) -> BoxStream<'static, Vec<Answer>> {
        self.start();
        let (answer, answers) = unbounded();
        if self.is_running {
            let mut queue = self.shared.queue();
            queue.jobs.retain(|job| !keys.contains(&job.key));
            for key in keys.into_iter().rev() {
                let answer = answer.clone();
                queue.jobs.push_front(Job { key, answer });
            }
            self.shared.changed.notify_one();
        } else {
            for key in keys {
                let _ = answer.unbounded_send((key, Err(MathError::Typesetting)));
            }
        }
        stream::unfold(answers, collected).boxed()
    }

    /// Forgets what is waiting.
    pub fn stop(&self) {
        self.shared.queue().jobs.clear();
    }

    fn start(&mut self) {
        if self.is_running {
            return;
        }
        let (make, shared) = (self.make.clone(), self.shared.clone());
        let thread = thread::Builder::new()
            .name("math".into())
            .stack_size(parley_typst::STACK_SIZE)
            .spawn(move || work(&make, &shared));
        match thread {
            Ok(_) => self.is_running = true,
            Err(error) => tracing::warn!(%error, "cannot start the thread for formulas"),
        }
    }
}

impl Drop for MathWorker {
    fn drop(&mut self) {
        self.shared.queue().is_closed = true;
        self.shared.changed.notify_one();
    }
}

async fn collected(
    mut answers: UnboundedReceiver<Answer>,
) -> Option<(Vec<Answer>, UnboundedReceiver<Answer>)> {
    let mut together = vec![answers.next().await?];
    let _ = tokio::time::timeout(COLLECT_TIME, async {
        while let Some(answer) = answers.next().await {
            together.push(answer);
        }
    })
    .await;
    Some((together, answers))
}

fn work(make: &MakeRenderer, shared: &Shared) {
    let mut renderer: Option<Box<dyn MathRenderer>> = None;
    loop {
        let job = shared.next(|| {
            if let Some(renderer) = &mut renderer {
                renderer.rest();
            }
        });
        let Some(Job { key, answer }) = job else {
            return;
        };
        let style = style(key.color);
        let result = catch_unwind(AssertUnwindSafe(|| {
            let renderer = renderer.get_or_insert_with(|| make());
            renderer.render(&key.source, style)
        }));
        let result = result.unwrap_or_else(|_| {
            renderer = None;
            Err(MathError::Typesetting)
        });
        if let Err(error) = &result {
            tracing::debug!(%error, "a formula is shown as its source");
        }
        // The chat may have been closed.
        let _ = answer.unbounded_send((key, result.map(Picture::from)));
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn style(color: Rgb) -> FormulaStyle {
    FormulaStyle {
        size: STYLE.chat_text_size as u16,
        color,
        display: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLACK: Rgb = [0; 3];
    const WHITE: Rgb = [255; 3];

    fn key(source: &str) -> FormulaKey {
        FormulaKey {
            source: source.into(),
            color: BLACK,
        }
    }

    fn picture(bytes: usize) -> Picture {
        Picture {
            bytes,
            ..Picture::from(RenderedFormula {
                svg: String::new(),
                width: 8,
                height: 4,
            })
        }
    }

    fn formula(source: &str) -> Formula {
        Formula::new(DisplayFormula {
            source: source.into(),
            raw: format!("$${source}$$"),
        })
    }

    #[test]
    fn cache_keeps_what_was_shown_last() {
        let mut cache = Cache::default();
        for index in 0..MAX_ENTRIES {
            cache.insert((key(&index.to_string()), Ok(picture(1))), true);
        }
        assert!(cache.touch(&key("0")));
        cache.insert((key("new"), Err(MathError::Rejected)), true);
        assert_eq!(cache.entries.len(), MAX_ENTRIES);
        assert!(cache.get(&key("0")).is_some() && !cache.touch(&key("1")));
        assert_eq!(cache.get(&key("new")), Some(&Err(MathError::Rejected)));
        assert_eq!(cache.bytes, MAX_ENTRIES - 1);

        cache.insert((key("ahead"), Ok(picture(1))), false);
        assert!(cache.get(&key("ahead")).is_none(), "there is no room");
        assert!(cache.get(&key("2")).is_some());
    }

    #[test]
    fn cache_has_a_limit_of_bytes() {
        let mut cache = Cache::default();
        for source in ["a", "b", "c"] {
            cache.insert((key(source), Ok(picture(MAX_BYTES / 2))), true);
        }
        assert!(cache.get(&key("a")).is_none() && cache.get(&key("b")).is_some());
        cache.insert((key("c"), Ok(picture(1))), true);
        assert_eq!(cache.bytes, MAX_BYTES / 2 + 1, "replaced");
        cache.insert((key("c"), Ok(picture(1))), false);
        assert_eq!(cache.entries[&key("c")].used, cache.newest, "still shown");
        cache.insert((key("d"), Ok(picture(1))), false);
        cache.insert((key("e"), Ok(picture(MAX_BYTES / 2))), true);
        assert!(cache.get(&key("d")).is_none(), "the one ahead goes first");
        assert!(cache.get(&key("b")).is_none() && cache.get(&key("c")).is_some());
    }

    #[test]
    fn each_formula_is_asked_for_once_in_a_color() {
        let mut formulas = Formulas::default();
        let mut shown = [formula("a"), formula("b"), formula("a")];
        let wanted = formulas.ahead(shown.iter_mut(), BLACK);
        assert_eq!(wanted, [key("a"), key("b")]);
        assert_eq!(formulas.ahead(shown.iter_mut(), BLACK), []);
        // Those in view come first.
        assert_eq!(formulas.shown(&shown[1]), Some(key("b")));
        assert_eq!(formulas.shown(&shown[1]), None);

        let bad = Err(MathError::Unsupported);
        let known = formulas.rendered(vec![(key("a"), Ok(picture(1))), (key("b"), bad.clone())]);
        assert_eq!(known["a"], Ok((8, 4)));
        assert_eq!(known["b"], Err(MathError::Unsupported));
        shown[1].known = Some(known["b"]);
        assert!(formulas.picture(&shown[0]).is_some() && formulas.picture(&shown[1]).is_none());
        assert_eq!(formulas.shown(&shown[0]), None);
        let mut again = [formula("a")];
        assert_eq!(formulas.ahead(again.iter_mut(), BLACK), []);
        assert_eq!(again[0].known, Some(Ok((8, 4))));

        // In another colour only those in view are needed, and it does not help the
        // second one.
        let white = FormulaKey {
            color: WHITE,
            ..key("a")
        };
        assert_eq!(formulas.ahead(shown.iter_mut(), WHITE), []);
        assert_eq!(formulas.shown(&shown[0]), Some(white));
        assert!(formulas.picture(&shown[0]).is_some(), "the black one");
        assert_eq!(formulas.shown(&shown[1]), None);
    }

    #[test]
    fn evicted_formulas_are_asked_for_when_shown() {
        let mut formulas = Formulas::default();
        let mut shown = [formula("a")];
        formulas.ahead(shown.iter_mut(), BLACK);
        formulas.rendered(vec![(key("a"), Ok(picture(1)))]);
        for index in 0..MAX_ENTRIES {
            let other = key(&index.to_string());
            formulas.pending.insert(other.clone(), true);
            formulas.rendered(vec![(other, Ok(picture(1)))]);
        }
        assert!(formulas.picture(&shown[0]).is_none());
        assert_eq!(formulas.ahead(shown.iter_mut(), BLACK), []);
        assert_eq!(formulas.shown(&shown[0]), Some(key("a")));
    }

    /// Records the formulas; panics at "panic".
    struct Recorder(Arc<Mutex<Vec<String>>>);

    impl MathRenderer for Recorder {
        fn render(&mut self, latex: &str, _: FormulaStyle) -> Result<RenderedFormula, MathError> {
            self.0.lock().unwrap().push(latex.to_owned());
            assert_ne!(latex, "panic");
            Ok(RenderedFormula {
                svg: String::new(),
                width: 4,
                height: 4,
            })
        }
    }

    #[tokio::test]
    async fn worker_takes_the_latest_first_and_survives_a_panic() {
        let rendered = Arc::new(Mutex::new(Vec::new()));
        let (start, wait) = std::sync::mpsc::channel::<()>();
        let (recorded, wait) = (rendered.clone(), Mutex::new(wait));
        let mut worker = MathWorker::new(Arc::new(move || {
            let _ = wait.lock().unwrap().recv();
            Box::new(Recorder(recorded.clone()))
        }));
        assert!(!worker.is_running);
        let first = worker.render(vec![key("panic")]);
        while !worker.shared.queue().jobs.is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
        let old = worker.render(vec![key("a"), key("b"), key("c")]);
        let new = worker.render(vec![key("d"), key("c")]);
        start.send(()).unwrap();
        start.send(()).unwrap();
        let first: Vec<_> = first.concat().await;
        assert_eq!(first, [(key("panic"), Err(MathError::Typesetting))]);
        let sources = |answers: Vec<Answer>| {
            let answers = answers.into_iter().filter(|(_, result)| result.is_ok());
            answers.map(|(key, _)| key.source).collect::<Vec<_>>()
        };
        assert_eq!(sources(new.concat().await), ["d".into(), "c".into()]);
        assert_eq!(sources(old.concat().await), ["a".into(), "b".into()]);
        assert_eq!(*rendered.lock().unwrap(), ["panic", "d", "c", "a", "b"]);
    }
}
