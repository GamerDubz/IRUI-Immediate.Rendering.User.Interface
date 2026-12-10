# Switching to IRUI

IRUI borrows its programming models from the libraries below, so most of what
you know carries over. Pick the guide for the library you know:

- [Coming from egui](from-egui.md): `impl ImmediateApp { fn ui(&mut self, ui) }`,
  `ui.add(Slider::new(&mut v, 0..=120))`, `ui.button("x")`.
- [Coming from Iced](from-iced.md): `irui::application(boot, update, view)`,
  `button("+").on_press(Msg::Inc)`, the same `Message`/`update`.

The same three app shapes work for the rest of IRUI's [prior art](../../PROJECT_INDEX.md):

| You know | Use in IRUI |
| --- | --- |
| Elm, Iced, libcosmic, Relm | `Program` (`Model`, `Msg`, `update`, `view`) or `irui::application(..)` |
| egui, imgui, microui, CPUI | `ImmediateApp` + `Immediate<T>`, widgets answering inline |
| Xilem | `extend::ViewProgram` (`view(&State, ui)` + `event(&mut State, msg)`) |
| Slint, Floem, Leptos, SolidJS signals | `Signal<T>`: reading it in a view subscribes, and `set` repaints only what read it. See the [guide](../../GUIDE.md#4-reactive-signals). |
| Masonry / egui_kittest / iced_test | `TestHarness`: headless clicks, typing, accessibility queries. See [Testing](../../TESTING.md). |
