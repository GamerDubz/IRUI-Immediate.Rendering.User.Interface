mod trial;

use iced::widget::{Column, Row, button, container, text};
use iced::{Element, Length, Size, Subscription, Task, Theme, window};
use trial::Trial;

#[derive(Clone, Copy, Debug)]
struct Tick;

fn update(trial: &mut Trial, _: Tick) -> Task<Tick> {
    trial.record_frame();
    Task::none()
}

fn subscription(_: &Trial) -> Subscription<Tick> {
    window::frames().map(|_| Tick)
}

fn view(trial: &Trial) -> Element<'_, Tick> {
    let mut rows = Column::new().spacing(6);
    if trial.table {
        rows = rows.push(
            Row::new()
                .push(text("Service").width(160.0))
                .push(text("Status")),
        );
        for row in trial.visible_rows() {
            rows = rows.push(
                Row::new()
                    .push(text(format!("Service {row:05}")).width(160.0))
                    .push(text("Ready")),
            );
        }
    } else {
        rows = rows.push(text(format!("Frame {}", trial.frame)));
        for line in 0..15 {
            let mut group = Row::new().spacing(6);
            for item in 0..4 {
                let row = line * 4 + item;
                group = group.push(
                    Row::new()
                        .spacing(5)
                        .push(text(format!("Service {row:02}")))
                        .push(button("Details").on_press(Tick)),
                );
            }
            rows = rows.push(group);
        }
    }
    container(rows)
        .style(move |_: &Theme| {
            let [red, green, blue] = trial.background();
            container::background(iced::Color::from_rgb8(red, green, blue))
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn main() -> iced::Result {
    iced::application(Trial::new, update, view)
        .title("GPU comparison (Iced)")
        .theme(Theme::Dark)
        .window_size(Size::new(900.0, 700.0))
        .subscription(subscription)
        .run()
}
