//! The built-in solver, independent of the optional Taffy backend.
#![cfg(not(feature = "taffy-layout"))]

use irui::{App, Color, FrameInput, Program, Size, Style, Ui};

struct Model {
    text: &'static str,
    style: Style,
}

struct Demo;

impl Program for Demo {
    type Model = Model;
    type Msg = ();

    fn update(_: &mut Model, _: ()) {}

    fn view(model: &mut Model, ui: &mut Ui<'_, ()>) {
        ui.label_styled(model.text, model.style.clone());
        ui.label_styled("Neighbor", Style::default().height(24.0));
    }
}

#[test]
fn paint_change_on_a_fixed_size_label_does_not_measure_again() {
    let viewport = Size::new(180., 80.);
    let mut app = App::<Demo>::new(
        Model {
            text: "Status",
            style: Style::default().size(120.0, 24.0).fg(Color::WHITE),
        },
        viewport,
    );
    let input = FrameInput::default();
    app.frame(&input);
    let label = app.find_rect("Status").unwrap();
    let neighbor = app.find_rect("Neighbor").unwrap();
    let before = app.renderer.fb.clone();

    app.model.style = app.model.style.clone().fg(Color::rgb(239, 81, 75));
    let recolor = app.frame(&input);
    assert!(!recolor.skipped);
    assert_eq!(recolor.layout_misses, 0);
    assert_eq!(app.find_rect("Status"), Some(label));
    assert_eq!(app.find_rect("Neighbor"), Some(neighbor));
    let changed: Vec<_> = before
        .iter()
        .zip(&app.renderer.fb)
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .map(|(i, _)| i)
        .collect();
    assert!(!changed.is_empty());
    assert!(changed.into_iter().all(|i| {
        let x = (i % 180) as f32;
        let y = (i / 180) as f32;
        x >= label.x && x < label.right() && y >= label.y && y < label.bottom()
    }));
    let mut fresh = App::<Demo>::new(
        Model {
            text: app.model.text,
            style: app.model.style.clone(),
        },
        viewport,
    );
    fresh.frame(&input);
    assert_eq!(app.renderer.fb, fresh.renderer.fb);

    // A fixed width change still updates the geometry; making the height
    // intrinsic restores measurement, including padding, font and text.
    app.model.style.width = Some(140.0);
    app.frame(&input);
    assert_eq!(app.find_rect("Status").unwrap().w, 140.0);
    app.model.style.height = None;
    assert!(app.frame(&input).layout_misses > 0);
    let auto_height = app.find_rect("Status").unwrap().h;
    app.model.style.font_size = 18.0;
    app.model.style.padding = irui::Edges::all(4.0);
    assert!(app.frame(&input).layout_misses > 0);
    let padded_height = app.find_rect("Status").unwrap().h;
    assert!(padded_height > auto_height);
    app.model.text = "A longer set of words that wraps";
    assert!(app.frame(&input).layout_misses > 0);
    assert!(app.find_rect(app.model.text).unwrap().h > padded_height);

    assert!(app.frame(&input).skipped);
}
