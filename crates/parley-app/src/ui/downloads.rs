//! How saving goes, and its settings.

use std::path::Path;

use iced::Widget;
use iced::widget::{Row, button, column, container, opaque, pick_list, row, text};
use iced::{Alignment, Element, Length};
use parley_core::os::Os;
use parley_core::settings::SaveMode;
use parley_pdf::Progress;
use parley_platform::opener::reveal_label;

use super::map_events::without_wheel;
use super::style::{STYLE, body, secondary, small, small_button};
use crate::app;
use crate::downloads::{Downloads, JobId, Message, Status};

/// What the user is told about saves, if there is something.
pub fn notices(downloads: &Downloads) -> Option<Element<'_, app::Message>> {
    let boxes: Vec<_> = downloads
        .jobs()
        .filter_map(|(job, status)| notice(job, status))
        .collect();
    (!boxes.is_empty()).then(|| {
        column(boxes)
            .align_x(Alignment::Center)
            .spacing(STYLE.spacing)
            .boxed()
    })
}

fn notice(job: JobId, status: &Status) -> Option<Element<'_, app::Message>> {
    let hide = || action("×", Message::Hide(job));
    let content = match status {
        Status::Running { progress, .. } => {
            let text = match (*progress)? {
                Progress::Messages { done, total } => format!("Exporting PDF… {done} / {total}"),
                Progress::Typesetting => "Exporting PDF… typesetting".into(),
            };
            row![small(text), action("Cancel", Message::Cancel(job))]
        }
        Status::Failed(error) => row![small(error).style(text::danger), hide()],
        Status::Saved(saved) => {
            let name = saved.path.file_name().unwrap_or_default();
            let name = small(format!("Saved {}", name.to_string_lossy()));
            let warning = saved.has_missing_characters.then(|| {
                small("Some characters could not be shown; install a font for them.")
                    .style(text::warning)
            });
            let reveal = action(reveal_label(Os::current()), Message::Reveal(job));
            row![column![name, warning], reveal, hide()]
        }
    };
    Some(boxed(content))
}

fn action(label: &str, message: Message) -> button::Button<'_, app::Message, text::Text<'_>> {
    small_button(label)
        .style(button::text)
        .on_press(app::Message::Downloads(message))
}

fn boxed(content: Row<Element<'_, app::Message>>) -> Element<'_, app::Message> {
    let content = content.spacing(STYLE.spacing).align_y(Alignment::Center);
    // Below a long text, or it would leave no room for the buttons.
    let content = content.wrap();
    opaque(
        container(content)
            .padding([6.0, 10.0])
            .style(container::bordered_box),
    )
    .boxed()
}

/// The setting.
pub fn settings<'a>(mode: SaveMode, folder: &Path) -> Element<'a, app::Message> {
    let modes = pick_list(Some(mode), SaveMode::ALL, SaveMode::to_string)
        .on_select(|mode| app::Message::Downloads(Message::ModeChanged(mode)))
        .text_size(STYLE.text_size);
    let choose = button(body("Choose folder…"))
        .style(secondary)
        .on_press(app::Message::Downloads(Message::PickFolder));
    let folder = small(folder.to_string_lossy().into_owned()).width(Length::Fill);
    column![
        without_wheel(modes),
        row![choose, folder]
            .spacing(STYLE.spacing)
            .align_y(Alignment::Center),
    ]
    .spacing(STYLE.spacing)
    .boxed()
}

#[cfg(test)]
mod tests {
    use iced::Size;
    use iced_test::Simulator;

    use super::*;

    #[test]
    fn a_long_text_leaves_room_for_the_buttons() {
        let status = Status::Failed("The process cannot access the file. ".repeat(4));
        let mut ui = Simulator::with_size(
            iced::Settings::default(),
            Size::new(450.0, 300.0),
            notice(1, &status).unwrap(),
        );
        let button = ui.find("×").unwrap().visible_bounds().unwrap();
        assert!(button.width > 5.0 && button.height < 20.0, "{button:?}");
        ui.click("×").unwrap();
        assert_eq!(ui.into_messages().count(), 1);
    }
}
