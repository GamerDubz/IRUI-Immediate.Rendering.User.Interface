#![cfg(feature = "svg-icons")]

use irui::{
    svg::{SvgIcon, SvgIconError},
    App, Color, CustomWidget, DisplayItem, FrameInput, Program, Rect, Size, Style, Ui,
};

const ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8">
  <rect x="0" y="0" width="4" height="8" fill="red" fill-opacity="0.5"/>
  <rect x="4" y="0" width="4" height="4" fill="blue"/>
</svg>"#;

struct Fixture;

impl Program for Fixture {
    type Model = SvgIcon;
    type Msg = ();

    fn update(_: &mut SvgIcon, _: ()) {}

    fn view(icon: &mut SvgIcon, ui: &mut Ui<'_, ()>) {
        ui.column(Style::default().size(8.0, 8.0).bg(Color::WHITE), |ui| {
            _ = ui.custom(Box::new(icon.clone()), Style::default())
        });
    }
}

#[test]
fn renders_alpha_and_damage_through_the_ui() {
    let icon = SvgIcon::new(ICON, 8, 8).unwrap();
    let mut app = App::<Fixture>::new(icon.clone(), Size::new(8.0, 8.0));
    let input = FrameInput::default();
    app.frame(&input);
    let alpha = app.renderer.pixel(1, 1);
    assert_eq!(alpha.r, 255);
    assert!(alpha.g.abs_diff(127) <= 1);
    assert_eq!(alpha.g, alpha.b);
    assert_eq!(app.renderer.pixel(5, 1), Color::rgb(0, 0, 255));
    assert_eq!(app.renderer.pixel(5, 5), Color::WHITE);

    let first = app.renderer.fb.clone();
    app.model = icon.clone();
    app.frame(&input);
    assert_eq!(app.renderer.fb, first);
    assert!(app.last_damage_rects().is_empty());

    app.model = SvgIcon::new(&ICON.replace("blue", "lime"), 8, 8).unwrap();
    app.frame(&input);
    assert_eq!(app.renderer.pixel(5, 1), Color::rgb(0, 255, 0));
    assert_eq!(app.renderer.pixel(1, 1), alpha);

    app.model = SvgIcon::new(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"/>"#,
        8,
        8,
    )
    .unwrap();
    app.frame(&input);
    assert_eq!(app.renderer.pixel(5, 1), Color::WHITE);
    assert_eq!(app.renderer.pixel(1, 1), Color::WHITE);
}

#[test]
fn preserves_aspect_ratio_and_groups_runs() {
    let icon = SvgIcon::new(ICON, 16, 8).unwrap();
    let mut scene = Vec::new();
    icon.paint(Rect::new(0.0, 0.0, 16.0, 8.0), &mut scene);
    assert_eq!(scene.len(), 12);
    match scene[0] {
        DisplayItem::Rect { rect, color, .. } => {
            assert_eq!(rect, Rect::new(4.0, 0.0, 4.0, 1.0));
            assert_eq!(color, Color::rgba(255, 0, 0, 128));
        }
        _ => panic!("expected a rectangle run"),
    }
}

#[test]
fn rejects_invalid_input_and_ignores_image_references() {
    for width in [0, 65, u32::MAX] {
        assert!(matches!(
            SvgIcon::new(ICON, width, 8),
            Err(SvgIconError::InvalidSize)
        ));
    }
    assert!(matches!(
        SvgIcon::new(&" ".repeat(65_537), 8, 8),
        Err(SvgIconError::SourceTooLarge)
    ));
    assert!(matches!(
        SvgIcon::new("<not-svg/>", 8, 8),
        Err(SvgIconError::Parse(_))
    ));
    let with_image = concat!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8">"#,
        r#"<image width="8" height="8" href="file:///private.png"/>"#,
        r#"<image width="8" height="8" href="data:image/svg+xml,"#,
        "%3Csvg%20xmlns='http://www.w3.org/2000/svg'%20viewBox='0%200%201%201'%3E",
        "%3Crect%20width='1'%20height='1'%20fill='red'/%3E%3C/svg%3E",
        r#""/></svg>"#,
    );
    let icon = SvgIcon::new(with_image, 8, 8).unwrap();
    let mut scene = Vec::new();
    icon.paint(Rect::new(0.0, 0.0, 8.0, 8.0), &mut scene);
    assert!(scene.is_empty());
}
