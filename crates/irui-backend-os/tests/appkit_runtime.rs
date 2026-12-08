#[cfg(target_os = "macos")]
fn main() {
    objc2::rc::autoreleasepool(|_| tests::run());
}

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
mod tests {
    use irui_backend_os::{apple_host::AppKitHost, NativeHost};
    use irui_core::core::{Rect, Style};
    use irui_core::tree::{Kind, NodeSnapshot};
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSButton, NSSlider, NSTextField};
    use objc2_foundation::NSString;

    pub fn run() {
        projects_widgets_and_focus();
        routes_native_actions();
        routes_menu_commands_and_removes_the_menu_on_drop();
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

    fn projects_widgets_and_focus() {
        let mut host = AppKitHost::new("IRUI projector test", 320, 200);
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
            .downcast::<NSTextField>()
            .unwrap();
        assert_eq!(view.stringValue().to_string(), "hello");

        label.text = "bye".into();
        label.rect.w = 120.0;
        host.upsert(&label);
        assert_eq!(view.stringValue().to_string(), "bye");
        host.remove(2);
        assert!(host.view_of(2).is_none());

        host.upsert(&snapshot(
            3,
            Some(1),
            Kind::TextInput,
            "",
            Rect::new(8.0, 40.0, 100.0, 24.0),
        ));
        let entry = host
            .view_of(3)
            .unwrap()
            .clone()
            .downcast::<NSTextField>()
            .unwrap();
        let window = entry.window().unwrap();
        assert!(!window.isReleasedWhenClosed());
        host.set_text_input_value(3, "initial").unwrap();
        unsafe { entry.selectText(None) };
        assert_eq!(host.focused_node(), Some(3));
        entry
            .currentEditor()
            .unwrap()
            .setString(&NSString::from_str("updated"));
        assert!(window.makeFirstResponder(None));
        assert_eq!(host.next_text_edit(), Some((3, "updated".into())));
        assert_eq!(host.next_text_edit(), None);
    }

    fn routes_native_actions() {
        let mut host = AppKitHost::new("Actions test", 320, 200);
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
            .downcast::<NSButton>()
            .unwrap();
        unsafe { button.performClick(None) };
        assert_eq!(host.next_button_click(), Some(1));
        assert_eq!(host.next_button_click(), None);

        let slider = host
            .view_of(2)
            .unwrap()
            .clone()
            .downcast::<NSSlider>()
            .unwrap();
        slider.setDoubleValue(80.0);
        unsafe { slider.sendAction_to(slider.action(), slider.target().as_deref()) };
        assert_eq!(host.next_slider_value(), Some((2, 0.8)));
        assert_eq!(host.next_slider_value(), None);
    }

    fn routes_menu_commands_and_removes_the_menu_on_drop() {
        let marker = MainThreadMarker::new().expect("AppKit tests must run on the main thread");
        let app = NSApplication::sharedApplication(marker);
        let mut host = AppKitHost::new("Menu test", 320, 200);
        assert!(host
            .install_menu("File", &[(7, "One"), (7, "Two")])
            .is_err());
        assert!(host.install_menu("File", &[(0, "Invalid")]).is_err());
        assert!(host.install_menu("File", &[(7, "bad\0label")]).is_err());
        host.install_menu("IRUI Test", &[(7, "Open"), (9, "Exit")])
            .unwrap();
        assert!(host.install_menu("Replacement", &[(1, "X")]).is_err());

        let bar = app.mainMenu().unwrap();
        let title = NSString::from_str("IRUI Test");
        let menu = bar.itemWithTitle(&title).unwrap().submenu().unwrap();
        menu.performActionForItemAtIndex(menu.indexOfItemWithTag(9));
        assert_eq!(host.next_menu_command(), Some(9));
        assert_eq!(host.next_menu_command(), None);

        drop(host);
        assert!(bar.itemWithTitle(&title).is_none());
    }
}
