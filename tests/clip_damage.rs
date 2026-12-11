#[macro_use]
mod common;
use irui::*;

view_app!(Clipped, (bool, usize), |model, ui| {
    let style = Style::default().size(90.0, 48.0);
    ui.column(if model.0 { style.clip() } else { style }, |ui| {
        ui.column(Style::default().size(78.0, 70.0).clip(), |ui| {
            let color = if model.1.is_multiple_of(2) {
                Color::WHITE
            } else {
                Color::BLACK
            };
            ui.label_styled(
                "Clipped status",
                Style::default().size(170.0, 28.0).bg(color),
            );
            ui.label_styled("Overflow", Style::default().size(140.0, 80.0).bg(color));
        });
    });
});

#[test]
fn clipped_updates_match_full_paint_and_remain_local_until_clip_changes() {
    let viewport = Size::new(400.0, 300.0);
    let mut incremental = App::<Clipped>::new((true, 0), viewport);
    let mut reference = App::<Clipped>::new((true, 0), viewport);
    for state in [(true, 0), (true, 1), (false, 2), (true, 3), (true, 4)] {
        incremental.model = state;
        reference.model = state;
        let stats = incremental.frame(&FrameInput::default());
        reference.request_repaint(ROOT_ID);
        reference.frame(&FrameInput::default());
        assert!(
            incremental.renderer.fb == reference.renderer.fb,
            "frame {state:?}"
        );
        if matches!(state.1, 1 | 4) {
            assert!(stats.damage_area > 0.0 && stats.damage_area < viewport.w * viewport.h);
        }
    }
}
