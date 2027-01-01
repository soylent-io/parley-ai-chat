//! Formulas in replies, with a fake renderer.

use iced::{Point, Theme, mouse};
use iced_test::simulator::Simulator;
use parley_core::settings::ThemePreference;
use parley_typst::math::{FormulaStyle, MathError, MathRenderer, RenderedFormula};

use super::pane::{copied, drag_and_copy, with_messages};
use super::*;
use crate::geometry::DEFAULT_SIZE;

/// LaTeX and a colour.
type Rendered = (String, [u8; 3]);

/// Draws a rectangle in the colour asked for. Fails for "bad" and panics for "panic".
#[derive(Clone, Default)]
pub struct FakeMath {
    rendered: Arc<Mutex<Vec<Rendered>>>,
    /// How many renderers were made.
    made: Arc<Mutex<usize>>,
}

impl FakeMath {
    pub fn factory(&self) -> MakeRenderer {
        let math = self.clone();
        Arc::new(move || {
            *math.made.lock().unwrap() += 1;
            Box::new(math.clone())
        })
    }

    fn take(&self) -> Vec<Rendered> {
        std::mem::take(&mut self.rendered.lock().unwrap())
    }

    fn is_used(&self) -> bool {
        *self.made.lock().unwrap() > 0
    }
}

impl MathRenderer for FakeMath {
    fn render(&mut self, latex: &str, style: FormulaStyle) -> Result<RenderedFormula, MathError> {
        let rendered = (latex.to_owned(), style.color);
        self.rendered.lock().unwrap().push(rendered);
        assert_ne!(latex, "panic");
        if latex == "bad" {
            return Err(MathError::Unsupported);
        }
        let width = if latex == "wide" { 2000 } else { 100 };
        let [r, g, b] = style.color;
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="40"><rect width="{width}" height="40" fill="rgb({r},{g},{b})"/></svg>"#
        );
        Ok(RenderedFormula {
            svg,
            width,
            height: 40,
        })
    }
}

impl Fixture {
    fn formulas(&self) -> Vec<&Formula> {
        let messages = self.open().messages.iter();
        messages.flat_map(|view| &view.formulas).collect()
    }

    fn picture(&self, index: usize) -> Option<&Picture> {
        self.app.chat().formulas.picture(self.formulas()[index])
    }

    /// This formula of the last message comes into view.
    fn formula_shown(&mut self, index: usize) {
        let message = self.last().message.id;
        self.send(Message::ChatEvent(Event::FormulaShown(message, index)));
    }

    async fn all_known(&mut self) {
        self.until(|f| f.formulas().iter().all(|formula| formula.known.is_some()))
            .await;
    }
}

const TEXT: &str = "before\n\n$$E = mc^2$$\n\nafter";

#[tokio::test]
async fn formulas_are_found_while_streaming() {
    let text = "Costs $5. With $x^2$ and\n\n$$\na + b\n$$\n\n1. one \\[c\\]\n2. `$d$`\n";
    let mut f = Fixture::chat().await;
    f.ask("Is $$x$$ math?").await;
    let mut sent = String::new();
    let mut was_open = false;
    for character in text.chars() {
        sent.push(character);
        f.answer_text(&character.to_string());
        f.until(|f| f.texts().last() == Some(&sent)).await;
        was_open |= f.last().open_formula.as_deref() == Some("a + b") && f.finds("a + b");
    }
    assert!(was_open, "its source is shown");
    f.answer_done();
    f.until(|f| *f.status() == MessageStatus::Complete).await;
    assert_eq!(f.last().message.text(), text, "for Copy and the store");
    f.all_known().await;
    let sources: Vec<_> = f.formulas().iter().map(|f| f.source.to_string()).collect();
    assert_eq!(sources, ["a + b", "c"]);
    assert_eq!(f.last().formulas[0].raw, "$$\na + b\n$$");
    assert_eq!(f.math.take().len(), 2, "each only once");
    assert!(f.finds("Costs $5. With x² and") && f.finds("one") && f.finds("$d$"));
    assert!(f.finds("Is $$x$$ math?"), "as typed");
    f.assert_stored().await;
}

#[tokio::test]
async fn an_open_formula_ends_as_code() {
    let mut f = Fixture::chat().await;
    f.ask("Hi").await;
    f.answer_text("$$x^2");
    f.until(|f| f.last().open_formula.is_some()).await;
    assert!(f.finds("x^2") && !f.finds("$$x^2"));
    f.act(Action::Stop);
    f.until(|f| *f.status() == MessageStatus::Stopped).await;
    assert!(f.last().open_formula.is_none() && f.finds("x^2"));
    assert!(!f.math.is_used());
}

#[tokio::test]
async fn nothing_is_loaded_without_a_displayed_formula_or_a_window() {
    let mut f = with_messages(vec![user("$$x$$"), reply("$x$, $5, `$$y$$`")]).await;
    assert!(f.finds("x, $5, $$y$$"));
    assert!(!f.math.is_used());

    f.send(Message::WindowClosed(f.window));
    f.ask("more").await;
    f.answer_text("$$a$$ ");
    f.until(|f| f.last().formulas.len() == 1).await;
    f.take_effects();
    assert!(!f.math.is_used());
    f.send(Message::WindowOpened(WindowKind::Main, f.window));
    f.all_known().await;
    assert!(f.math.is_used());
}

#[tokio::test]
async fn the_latest_formulas_come_first_and_stay_in_place() {
    let first = reply("$$a$$\n\n$$b$$");
    let mut f = with_messages(vec![first, user("more"), reply("$$c$$ $$a$$")]).await;
    f.all_known().await;
    let rendered: Vec<_> = f.math.take().into_iter().map(|(latex, _)| latex).collect();
    assert_eq!(rendered, ["a", "c", "b"]);
    let effects = f.take_effects();
    let is_last = |effect: Option<&Effect>| matches!(effect, Some(Effect::ScrollToEnd));
    assert!(is_last(effects.last()), "follows: {effects:?}");

    // They are known when the chat is loaded again.
    let id = f.open().id;
    f.send(Message::SessionOpened(Some(id)));
    f.loaded().await;
    f.all_known().await;
    assert_eq!(f.math.take(), []);
}

#[tokio::test]
async fn formulas_follow_the_theme() {
    let mut f = with_messages(vec![reply(TEXT)]).await;
    f.send(Message::ThemeChanged(ThemePreference::Light));
    f.until(|f| f.picture(0).is_some()).await;
    let light = f.picture(0).cloned();
    f.math.take();
    f.take_effects();
    f.send(Message::ThemeChanged(ThemePreference::Dark));
    assert_eq!(f.picture(0).cloned(), light, "until the other is there");
    f.formula_shown(0);
    f.until(|f| f.picture(0).cloned() != light).await;
    let text = Theme::Dark.palette().background.base.text.into_rgba8();
    let [red, green, blue, _] = text;
    assert_eq!(f.math.take(), [("E = mc^2".into(), [red, green, blue])]);
    f.send(Message::ThemeChanged(ThemePreference::Light));
    assert_eq!(f.picture(0).cloned(), light);
}

#[tokio::test]
async fn one_bad_formula_does_not_affect_others() {
    let mut f = with_messages(vec![reply("$$bad$$\n\n$$panic$$\n\n$$good$$\n\nend")]).await;
    f.all_known().await;
    let known: Vec<_> = f.formulas().iter().map(|f| f.known.unwrap()).collect();
    assert_eq!(
        known,
        [
            Err(MathError::Unsupported),
            Err(MathError::Typesetting),
            Ok((100, 40))
        ]
    );
    for text in ["bad", "panic", "!", "end"] {
        assert!(f.finds(text), "{text}");
    }
}

/// Those in view, or soon in view, are asked for again if they are no longer kept.
#[tokio::test]
async fn shown_formulas_are_asked_for_again() {
    let mut f = with_messages(vec![reply(TEXT)]).await;
    f.all_known().await;
    let mut screen = crate::testing::Screen::new().await;
    let outside = mouse::Cursor::Unavailable;
    let messages = screen.show(&f.app, f.window, None, outside, []);
    let shown = |m: &Message| matches!(m, Message::ChatEvent(Event::FormulaShown(_, 0)));
    assert_eq!(messages.iter().filter(|m| shown(m)).count(), 1);
    let again = screen.show(&f.app, f.window, None, outside, []);
    assert!(!again.iter().any(shown));
    f.send(Message::ThemeChanged(ThemePreference::Dark));
    let dark = screen.show(&f.app, f.window, None, outside, []);
    assert!(dark.iter().any(shown));

    f.app.chat_mut().formulas = Formulas::default();
    f.math.take();
    for message in messages.into_iter().filter(shown) {
        f.send(message);
    }
    f.until(|f| f.picture(0).is_some()).await;
    assert_eq!(f.math.take().len(), 1);
}

#[tokio::test]
async fn another_chat_forgets_what_is_waiting() {
    let mut f = Fixture::new(with_endpoints(&["a"]), async |store| {
        add_session(store, vec![reply("other")]).await;
        std::thread::sleep(Duration::from_millis(2));
        add_session(store, vec![reply(TEXT)]).await;
    })
    .await;
    f.all_known().await;
    f.take_effects();
    f.send(Message::ThemeChanged(ThemePreference::Dark));
    f.formula_shown(0);
    let wanted = f.take_effects();
    assert!(matches!(&wanted[..], [Effect::RenderFormulas(keys)] if keys.len() == 1));
    f.next_session().await;
    assert!(f.take_effects().contains(&Effect::StopFormulas));
}

/// The examples of `docs/chat.md`.
#[tokio::test]
async fn documented_examples() {
    let docs = include_str!("../../../../../docs/chat.md");
    for (source, shown, displayed) in [
        (r"$$\frac{a}{b}$$", "", 1),
        (r"\[\frac{a}{b}\]", "", 1),
        (r"$x^2 \le \alpha$", "x² ≤ α", 0),
        (r"\(x^2 \le \alpha\)", "x² ≤ α", 0),
        (
            r"$\begin{pmatrix} a \end{pmatrix}$",
            r"\begin{pmatrix} a \end{pmatrix}",
            0,
        ),
        ("It costs $5 and $10", "It costs $5 and $10", 0),
        ("`$HOME`", "$HOME", 0),
    ] {
        assert!(docs.contains(source), "{source}");
        let mut f = with_messages(vec![reply(source)]).await;
        f.all_known().await;
        assert_eq!(f.formulas().len(), displayed, "{source}");
        let shown = if displayed > 0 { source } else { shown };
        assert!(f.finds(shown), "{source}");
    }
}

#[tokio::test]
async fn copy_latex() {
    let mut f = with_messages(vec![reply("before\n\n$$ E = mc^2 $$\n\nafter")]).await;
    f.all_known().await;
    let mut ui = f.ui();
    let formula = ui.find("$$E = mc^2$$").unwrap().visible_bounds().unwrap();
    assert!((formula.width - 100.0).abs() < 0.1 && (formula.height - 40.0).abs() < 0.1);
    let sidebar = crate::ui::sidebar::width(None, DEFAULT_SIZE.width);
    let center = f32::midpoint(sidebar, DEFAULT_SIZE.width);
    assert!((formula.center_x() - center).abs() < 6.0, "{formula:?}");
    ui.point_at(formula.center());
    // The first of the two Copy icons; the other one is the message's.
    ui.click(icons::COPY).unwrap();
    assert_eq!(copied(ui).as_deref(), Some("E = mc^2"));
}

#[tokio::test]
async fn selecting_across_a_formula_copies_its_source() {
    let text = "so $x^2$ holds\n\n$$\na\n= b\n$$\n\nafter";
    let mut f = with_messages(vec![reply(text)]).await;
    f.all_known().await;
    let mut ui = f.ui();
    let first = ui.find("so x² holds").unwrap().visible_bounds().unwrap();
    let last = ui.find("after").unwrap().visible_bounds().unwrap();
    let end = Point::new(last.x + last.width, last.center_y());
    drag_and_copy(&mut ui, first.position(), end);
    let expected = "so x² holds\n\n$$\na\n= b\n$$\n\nafter";
    assert_eq!(copied(ui).as_deref(), Some(expected));

    // From one half to the other, and not at all.
    let formula = |ui: &mut Simulator<'_, Message>| {
        let formula = ui.find("$$\na\n= b\n$$").unwrap();
        formula.visible_bounds().unwrap()
    };
    let mut ui = f.ui();
    let bounds = formula(&mut ui);
    let at = |x| Point::new(bounds.x + x, bounds.center_y());
    drag_and_copy(&mut ui, at(10.0), at(90.0));
    assert_eq!(copied(ui).as_deref(), Some("$$\na\n= b\n$$"));
    let mut ui = f.ui();
    drag_and_copy(&mut ui, at(10.0), at(40.0));
    assert_eq!(copied(ui), None);
}

/// Failed, not typeset yet, and no longer kept.
#[tokio::test]
async fn formulas_without_a_picture_are_copied_with_delimiters() {
    let copy_all = |f: &Fixture| {
        let mut ui = f.ui();
        let first = ui.find("before").unwrap().visible_bounds().unwrap();
        let last = ui.find("after").unwrap().visible_bounds().unwrap();
        let end = Point::new(last.x + last.width, last.center_y());
        drag_and_copy(&mut ui, first.position(), end);
        copied(ui)
    };
    let bad = "before\n\n$$bad$$\n\nafter";
    let mut f = with_messages(vec![reply(bad)]).await;
    f.all_known().await;
    assert_eq!(copy_all(&f).as_deref(), Some(bad));
    // A part is only that.
    let mut ui = f.ui();
    let bounds = ui.find("bad").unwrap().visible_bounds().unwrap();
    let middle = Point::new(bounds.center_x(), bounds.center_y());
    drag_and_copy(&mut ui, bounds.position(), middle);
    let part = copied(ui).unwrap();
    assert!(part.len() < 3 && "bad".starts_with(&part), "{part}");

    let mut f = with_messages(vec![reply(TEXT)]).await;
    f.all_known().await;
    f.app.chat_mut().formulas = Formulas::default();
    assert!(f.picture(0).is_none() && f.formulas()[0].known.is_some());
    assert_eq!(copy_all(&f).as_deref(), Some(TEXT));
    let open = f.app.chat_mut().open.as_mut().unwrap();
    open.messages.last_mut().unwrap().formulas[0].known = None;
    assert_eq!(copy_all(&f).as_deref(), Some(TEXT));
}

/// Each state is drawn in both themes.
#[tokio::test]
async fn formulas_are_drawn() {
    let text = "so $x^2$\n\n$$good$$\n\n- item $$wide$$\n\n$$bad$$";
    let mut f = with_messages(vec![reply(text)]).await;
    let dir = tempfile::tempdir().unwrap();
    for (preference, theme) in [
        (ThemePreference::Light, Theme::Light),
        (ThemePreference::Dark, Theme::Dark),
    ] {
        f.send(Message::ThemeChanged(preference));
        f.until(|f| f.picture(0).is_some() && f.app.chat().formulas.is_idle())
            .await;
        let image = f.ui().snapshot(&theme).unwrap();
        let name = dir.path().join("first");
        let is_first = preference == ThemePreference::Light;
        assert_eq!(image.matches_image(&name).unwrap(), is_first);
    }
}
