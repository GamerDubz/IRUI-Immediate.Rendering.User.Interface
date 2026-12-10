#![allow(dead_code, unused_macros)]

use irui::*;

#[macro_export]
macro_rules! view_app {
    ($name:ident, $model:ty, |$m:pat_param, $ui:ident| $body:expr) => {
        struct $name;
        impl ::irui::Program for $name {
            type Model = $model;
            type Msg = ();
            fn update(_: &mut $model, _: ()) -> ::irui::Task<()> {
                ::irui::Task::none()
            }
            fn view($m: &mut $model, $ui: &mut ::irui::Ui<'_, ()>) {
                $body
            }
        }
    };
}

pub const SHIFT: KeyMods = KeyMods {
    shift: true,
    word: false,
};
pub const WORD: KeyMods = KeyMods {
    shift: false,
    word: true,
};
pub const SHIFT_WORD: KeyMods = KeyMods {
    shift: true,
    word: true,
};

pub fn center(r: Rect) -> Point {
    Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0)
}

pub fn fi_click(p: Point) -> FrameInput {
    FrameInput {
        mouse: Some(p),
        click_edge: true,
        ..Default::default()
    }
}

pub fn fi_text(s: &str) -> FrameInput {
    FrameInput {
        text: s.into(),
        ..Default::default()
    }
}

pub fn fi_key(k: KeyAction) -> FrameInput {
    FrameInput {
        key: Some(k),
        ..Default::default()
    }
}
