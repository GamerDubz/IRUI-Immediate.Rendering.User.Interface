#[path = "../trial.rs"]
mod trial;

use gpui::{
    App, Bounds, Context, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
};
use trial::Trial;

impl Render for Trial {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.record_frame();
        window.request_animation_frame();
        let [red, green, blue] = self.background().map(u32::from);
        let viewport = div()
            .size_full()
            .bg(rgb((red << 16) | (green << 8) | blue))
            .text_color(rgb(0xf0f0f0));
        if self.table {
            return viewport
                .child(
                    div()
                        .flex()
                        .child(div().w(px(160.)).child("Service"))
                        .child("Status"),
                )
                .children(self.visible_rows().map(|row| {
                    div()
                        .flex()
                        .h(px(26.))
                        .child(div().w(px(160.)).child(format!("Service {row:05}")))
                        .child("Ready")
                }));
        }
        viewport
            .child(format!("Frame {}", self.frame))
            .children((0..15).map(|line| {
                div().flex().gap(px(6.)).children((0..4).map(move |item| {
                    let row = line * 4 + item;
                    div()
                        .flex()
                        .gap(px(5.))
                        .child(format!("Service {row:02}"))
                        .child(
                            div()
                                .id(row)
                                .bg(rgb(0x58667c))
                                .child("Details")
                                .on_click(|_, _, _| {}),
                        )
                }))
            }))
    }
}

fn main() {
    gpui_platform::application().run(|app: &mut App| {
        let bounds = Bounds::centered(None, size(px(900.), px(700.)), app);
        app.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, context| context.new(|_| Trial::new()),
        )
        .detach_and_log_err(app);
        app.activate(true);
    });
}
