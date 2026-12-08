#[cfg(any(target_os = "ios", target_os = "tvos"))]
fn main() {
    objc2::rc::autoreleasepool(|_| tests::run());
}

#[cfg(not(any(target_os = "ios", target_os = "tvos")))]
fn main() {}

#[cfg(any(target_os = "ios", target_os = "tvos"))]
mod tests {
    use irui_backend_os::{uikit_host::UIKitHost, NativeHost};
    use irui_core::core::{Rect, Style};
    use irui_core::tree::{Kind, NodeSnapshot};
    use objc2_ui_kit::{UIButton, UIControlEvents, UILabel, UISlider};

    pub fn run() {
        projects_widgets();
        routes_native_actions();
    }

    fn snapshot(id: u64, parent: Option<u64>, kind: Kind, text: &str, rect: Rect) -> NodeSnapshot {
        NodeSnapshot {
            id,
            parent,
            sibling_index: 0,
            kind,
            text: text.to_owned(),
            rect,
            style: Style::default(),
            value: 0.0,
            checked: false,
        }
    }

    fn projects_widgets() {
        let mut host = UIKitHost::new("IRUI projector test", 320, 200);
        let root = snapshot(
            1,
            None,
            Kind::Container,
            "",
            Rect::new(0.0, 0.0, 300.0, 150.0),
        );
        let mut label = snapshot(
            2,
            Some(1),
            Kind::Label,
            "hello",
            Rect::new(8.0, 8.0, 100.0, 20.0),
        );
        host.upsert(&root);
        host.upsert(&label);
        assert!(host.set_text_input_value(1, "not a text input").is_err());
        let view = host
            .view_of(2)
            .unwrap()
            .clone()
            .downcast::<UILabel>()
            .unwrap();
        assert_eq!(view.text().unwrap().to_string(), "hello");

        label.text = "bye".into();
        label.rect.w = 120.0;
        host.upsert(&label);
        assert_eq!(view.text().unwrap().to_string(), "bye");
        host.remove(2);
        assert!(host.view_of(2).is_none());
    }

    fn routes_native_actions() {
        let mut host = UIKitHost::new("Actions test", 320, 200);
        host.upsert(&snapshot(
            1,
            None,
            Kind::Button,
            "Click",
            Rect::new(8.0, 8.0, 100.0, 20.0),
        ));
        let mut slider = snapshot(2, None, Kind::Slider, "", Rect::new(8.0, 40.0, 100.0, 20.0));
        slider.value = 0.5;
        host.upsert(&slider);
        assert_eq!(host.next_slider_value(), None);

        let button = host
            .view_of(1)
            .unwrap()
            .clone()
            .downcast::<UIButton>()
            .unwrap();
        button.sendActionsForControlEvents(UIControlEvents::TouchUpInside);
        assert_eq!(host.next_button_click(), Some(1));
        assert_eq!(host.next_button_click(), None);

        let slider = host
            .view_of(2)
            .unwrap()
            .clone()
            .downcast::<UISlider>()
            .unwrap();
        slider.setValue(80.0);
        slider.sendActionsForControlEvents(UIControlEvents::ValueChanged);
        assert_eq!(host.next_slider_value(), Some((2, 0.8)));
        assert_eq!(host.next_slider_value(), None);
    }
}
