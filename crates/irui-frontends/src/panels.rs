//! Desktop layout panels and draggable split panes.
//!
//! These containers eliminate hand-rolled flexbox `Style` trees for standard
//! desktop application shells:
//!
//! ```
//! # use irui_frontends::{panels::*, ui::Ui};
//! # fn view(ui: &mut Ui<'_, ()>) {
//! TopBottomPanel::top("toolbar").show(ui, |ui| {
//!     ui.label("Toolbar");
//! });
//! ui.fill_row(|ui| {
//!     SidePanel::left("sidebar").resizable(true).show(ui, |ui| {
//!         ui.label("Sidebar");
//!     });
//!     CentralPanel::default().show(ui, |ui| {
//!         ui.label("Main content");
//!     });
//! });
//! TopBottomPanel::bottom("status").show(ui, |ui| {
//!     ui.label("Ready");
//! });
//! # }
//! ```

use std::ops::RangeInclusive;

use irui_core::core::{
    fnv1a, mix_u64, Align, CursorIcon, Direction, Edges, Justify, NodeId, Style,
};
use irui_core::tree::Kind;

use crate::ui::Ui;

const PANEL_SEED: u64 = 0x5041_4e45_4c5f_4944;
const HANDLE_SALT: u64 = 0x4841_4e44_4c45_0001;
const FIRST_PANE_SALT: u64 = 0x5041_4e45_0001;
const SECOND_PANE_SALT: u64 = 0x5041_4e45_0002;

fn panel_key(tag: u64, id: &str) -> u64 {
    fnv1a(mix_u64(PANEL_SEED, tag), id.as_bytes())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TopBottomEdge {
    Top,
    Bottom,
}

/// A full-width top toolbar or bottom status bar panel.
#[must_use = "call `.show(ui, |ui| ...)` to render the panel"]
pub struct TopBottomPanel {
    id_key: u64,
    edge: TopBottomEdge,
    exact_height: Option<f32>,
    padding: Option<Edges>,
    gap: Option<f32>,
    show_separator: bool,
    style: Option<Style>,
}

impl TopBottomPanel {
    /// A top bar panel (renders a separator along its bottom edge by default).
    pub fn top(id: impl AsRef<str>) -> Self {
        Self::new(TopBottomEdge::Top, id.as_ref())
    }

    /// A bottom status bar panel (renders a separator along its top edge by default).
    pub fn bottom(id: impl AsRef<str>) -> Self {
        Self::new(TopBottomEdge::Bottom, id.as_ref())
    }

    fn new(edge: TopBottomEdge, id: &str) -> Self {
        let tag = match edge {
            TopBottomEdge::Top => 1,
            TopBottomEdge::Bottom => 2,
        };
        Self {
            id_key: panel_key(tag, id),
            edge,
            exact_height: None,
            padding: None,
            gap: None,
            show_separator: true,
            style: None,
        }
    }

    /// Fixes the bar's height in logical pixels.
    pub fn exact_height(mut self, height: f32) -> Self {
        self.exact_height = Some(height.max(0.0));
        self
    }

    /// Sets inner padding around the bar's children.
    pub fn padding(mut self, padding: Edges) -> Self {
        self.padding = Some(padding);
        self
    }

    /// Sets horizontal spacing between children inside the bar.
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = Some(gap.max(0.0));
        self
    }

    /// Toggles the 1px themed separator line along the panel's inner edge.
    pub fn show_separator(mut self, show: bool) -> Self {
        self.show_separator = show;
        self
    }

    /// Overrides the bar's base [`Style`].
    pub fn style(mut self, style: Style) -> Self {
        self.style = Some(style);
        self
    }

    /// Renders the bar and returns the value produced by `f`.
    #[track_caller]
    pub fn show<M, R>(self, ui: &mut Ui<'_, M>, f: impl FnOnce(&mut Ui<'_, M>) -> R) -> R {
        let t = *ui.theme();
        let mut bar_style = self.style.unwrap_or_else(|| {
            Style::default()
                .row()
                .align(Align::Center)
                .bg(t.surface)
                .padding(Edges::symmetric(t.space_md, t.space_sm))
                .gap(t.space_md)
        });
        if let Some(p) = self.padding {
            bar_style = bar_style.padding(p);
        }
        if let Some(g) = self.gap {
            bar_style = bar_style.gap(g);
        }
        if let Some(h) = self.exact_height {
            bar_style = bar_style.height(h);
        }
        let mut out = None;
        ui.key(self.id_key);
        ui.column(Style::default(), |ui| {
            if self.show_separator && self.edge == TopBottomEdge::Bottom {
                ui.spacer(Style::default().height(1.0).bg(t.border));
            }
            ui.container(bar_style, |ui| {
                out = Some(f(ui));
            });
            if self.show_separator && self.edge == TopBottomEdge::Top {
                ui.spacer(Style::default().height(1.0).bg(t.border));
            }
        });
        out.expect("TopBottomPanel runs its closure")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SideEdge {
    Left,
    Right,
}

/// A left or right sidebar panel with optional drag-to-resize and auto-persisted width.
#[must_use = "call `.show(ui, |ui| ...)` to render the side panel"]
pub struct SidePanel {
    id_key: u64,
    edge: SideEdge,
    default_width: f32,
    width_range: RangeInclusive<f32>,
    resizable: bool,
    padding: Option<Edges>,
    gap: Option<f32>,
    show_separator: bool,
    style: Option<Style>,
}

impl SidePanel {
    /// A left-side panel (resize handle and separator on the right edge).
    pub fn left(id: impl AsRef<str>) -> Self {
        Self::new(SideEdge::Left, id.as_ref())
    }

    /// A right-side panel (resize handle and separator on the left edge).
    pub fn right(id: impl AsRef<str>) -> Self {
        Self::new(SideEdge::Right, id.as_ref())
    }

    fn new(edge: SideEdge, id: &str) -> Self {
        let tag = match edge {
            SideEdge::Left => 3,
            SideEdge::Right => 4,
        };
        Self {
            id_key: panel_key(tag, id),
            edge,
            default_width: 220.0,
            width_range: 120.0..=500.0,
            resizable: false,
            padding: None,
            gap: None,
            show_separator: true,
            style: None,
        }
    }

    /// Initial width in logical pixels before any user resize.
    pub fn default_width(mut self, width: f32) -> Self {
        if width.is_finite() {
            self.default_width = width.max(1.0);
        }
        self
    }

    /// Allowed width range when [`resizable`](Self::resizable) is enabled.
    pub fn width_range(mut self, range: RangeInclusive<f32>) -> Self {
        self.width_range = range;
        self
    }

    /// Enables a draggable inner-edge resize handle.
    pub fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    /// Sets inner padding inside the sidebar.
    pub fn padding(mut self, padding: Edges) -> Self {
        self.padding = Some(padding);
        self
    }

    /// Sets vertical spacing between children inside the sidebar.
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = Some(gap.max(0.0));
        self
    }

    /// Toggles the 1px separator line along the inner edge (when not resizable,
    /// or as the visual stroke of the resize handle).
    pub fn show_separator(mut self, show: bool) -> Self {
        self.show_separator = show;
        self
    }

    /// Overrides the panel's base [`Style`].
    pub fn style(mut self, style: Style) -> Self {
        self.style = Some(style);
        self
    }

    fn sanitized_range(&self) -> (f32, f32) {
        let raw_lo = *self.width_range.start();
        let raw_hi = *self.width_range.end();
        let lo = if raw_lo.is_finite() {
            raw_lo.max(1.0)
        } else {
            120.0
        };
        let hi = if raw_hi.is_finite() {
            raw_hi.max(lo)
        } else {
            500.0_f32.max(lo)
        };
        (lo, hi)
    }

    /// Renders the panel, persisting its width automatically in IRUI's widget
    /// memory keyed by the panel's scoped node identity.
    #[track_caller]
    pub fn show<M, R>(self, ui: &mut Ui<'_, M>, f: impl FnOnce(&mut Ui<'_, M>) -> R) -> R {
        let (lo, hi) = self.sanitized_range();
        ui.key(self.id_key);
        let outer_id = ui.node_id_peek(Kind::Container);
        let mut width = ui
            .ext
            .panel_sizes
            .get(&outer_id)
            .copied()
            .filter(|w| w.is_finite())
            .unwrap_or(self.default_width)
            .clamp(lo, hi);
        let out = self.show_with_width(ui, &mut width, f);
        ui.ext.panel_sizes.insert(outer_id, width);
        out
    }

    /// Renders the panel using a caller-owned `width` variable.
    #[track_caller]
    pub fn show_with_width<M, R>(
        self,
        ui: &mut Ui<'_, M>,
        width: &mut f32,
        f: impl FnOnce(&mut Ui<'_, M>) -> R,
    ) -> R {
        let t = *ui.theme();
        let (lo, hi) = self.sanitized_range();
        let current = if width.is_finite() {
            *width
        } else {
            self.default_width
        };
        *width = current.clamp(lo, hi);

        ui.key(self.id_key);
        let outer_id = ui.node_id_peek(Kind::Container);
        let handle_key = mix_u64(self.id_key, HANDLE_SALT);
        let handle_id = child_keyed_id(outer_id, handle_key);

        if self.resizable {
            let prev_handle = ui.prev_rect(handle_id);
            let prev_outer = ui.prev_rect(outer_id);
            if let (Some((m, _)), Some(or)) = (ui.pointer_drag(handle_id, prev_handle), prev_outer) {
                let raw = match self.edge {
                    SideEdge::Left => m.x - or.x,
                    SideEdge::Right => or.right() - m.x,
                };
                if raw.is_finite() {
                    *width = raw.clamp(lo, hi);
                }
            }
            ui.release_capture(handle_id);
        } else if *ui.capture == Some(handle_id) {
            *ui.capture = None;
        }

        let mut body_style = self.style.unwrap_or_else(|| {
            Style::default()
                .bg(t.surface)
                .padding(Edges::all(t.space_md))
                .gap(t.space_md)
        });
        if let Some(p) = self.padding {
            body_style = body_style.padding(p);
        }
        if let Some(g) = self.gap {
            body_style = body_style.gap(g);
        }
        body_style = body_style.width(*width).clip();

        let dragging = *ui.capture == Some(handle_id);
        let handle_line_color = if dragging { t.accent } else { t.border };

        let mut out = None;
        let show_handle = self.resizable || self.show_separator;
        let draw_handle = |ui: &mut Ui<'_, M>| {
            if self.resizable {
                ui.key(handle_key);
                ui.row(
                    Style::default()
                        .width(6.0)
                        .justify(Justify::Center)
                        .align(Align::Stretch)
                        .cursor(CursorIcon::EwResize),
                    |ui| {
                        ui.spacer(Style::default().width(1.0).bg(handle_line_color));
                    },
                );
            } else if self.show_separator {
                ui.spacer(Style::default().width(1.0).bg(t.border));
            }
        };

        ui.row(Style::default().align(Align::Stretch), |ui| {
            if show_handle && self.edge == SideEdge::Right {
                draw_handle(ui);
            }
            ui.container(body_style, |ui| {
                out = Some(f(ui));
            });
            if show_handle && self.edge == SideEdge::Left {
                draw_handle(ui);
            }
        });
        out.expect("SidePanel runs its closure")
    }
}

/// The main content area panel that fills all remaining space without
/// pushing sibling bars or side panels off-screen.
#[must_use = "call `.show(ui, |ui| ...)` to render the central panel"]
#[derive(Default)]
pub struct CentralPanel {
    padding: Option<Edges>,
    gap: Option<f32>,
    style: Option<Style>,
}

impl CentralPanel {
    /// Sets inner padding around the central content.
    pub fn padding(mut self, padding: Edges) -> Self {
        self.padding = Some(padding);
        self
    }

    /// Sets vertical spacing between children.
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = Some(gap.max(0.0));
        self
    }

    /// Overrides the central panel's base [`Style`].
    pub fn style(mut self, style: Style) -> Self {
        self.style = Some(style);
        self
    }

    /// Renders the central panel and returns the value produced by `f`.
    #[track_caller]
    pub fn show<M, R>(self, ui: &mut Ui<'_, M>, f: impl FnOnce(&mut Ui<'_, M>) -> R) -> R {
        let t = *ui.theme();
        let mut s = self.style.unwrap_or_else(|| {
            Style::default()
                .bg(t.background)
                .padding(Edges::all(t.space_md))
                .gap(t.space_md)
        });
        if let Some(p) = self.padding {
            s = s.padding(p);
        }
        if let Some(g) = self.gap {
            s = s.gap(g);
        }
        let s = ui.fill_style(s);
        let mut out = None;
        ui.container(s, |ui| {
            out = Some(f(ui));
        });
        out.expect("CentralPanel runs its closure")
    }
}

/// A two-pane container with a draggable divider and auto-persisted split ratio.
#[must_use = "call `.show(ui, first, second)` to render the split pane"]
pub struct SplitPane {
    id_key: u64,
    direction: Direction,
    default_ratio: f32,
    ratio_range: RangeInclusive<f32>,
    divider_width: f32,
    style: Option<Style>,
}

impl SplitPane {
    /// A left-right split pane with a vertical draggable divider.
    pub fn horizontal(id: impl AsRef<str>) -> Self {
        Self::new(Direction::Row, id.as_ref())
    }

    /// A top-bottom split pane with a horizontal draggable divider.
    pub fn vertical(id: impl AsRef<str>) -> Self {
        Self::new(Direction::Column, id.as_ref())
    }

    fn new(direction: Direction, id: &str) -> Self {
        let tag = match direction {
            Direction::Row => 5,
            Direction::Column => 6,
        };
        Self {
            id_key: panel_key(tag, id),
            direction,
            default_ratio: 0.5,
            ratio_range: 0.15..=0.85,
            divider_width: 6.0,
            style: None,
        }
    }

    /// Initial fraction (`0.0..=1.0`) given to the first pane before any drag.
    pub fn default_ratio(mut self, ratio: f32) -> Self {
        if ratio.is_finite() {
            self.default_ratio = ratio;
        }
        self
    }

    /// Allowed fraction range for the first pane.
    pub fn ratio_range(mut self, range: RangeInclusive<f32>) -> Self {
        self.ratio_range = range;
        self
    }

    /// Hit-target thickness of the draggable divider in logical pixels.
    pub fn divider_width(mut self, width: f32) -> Self {
        if width.is_finite() {
            self.divider_width = width.max(2.0);
        }
        self
    }

    fn sanitized_range(&self) -> (f32, f32) {
        let raw_lo = *self.ratio_range.start();
        let raw_hi = *self.ratio_range.end();
        let lo = if raw_lo.is_finite() {
            raw_lo.clamp(0.05, 0.95)
        } else {
            0.15
        };
        let hi = if raw_hi.is_finite() {
            raw_hi.clamp(lo, 0.95)
        } else {
            0.85_f32.max(lo)
        };
        (lo, hi)
    }

    /// Overrides the outer container's base [`Style`].
    pub fn style(mut self, style: Style) -> Self {
        self.style = Some(style);
        self
    }

    /// Renders both panes, persisting the split ratio automatically by `id`,
    /// and returns the current split ratio.
    #[track_caller]
    pub fn show<M>(
        self,
        ui: &mut Ui<'_, M>,
        first: impl FnOnce(&mut Ui<'_, M>),
        second: impl FnOnce(&mut Ui<'_, M>),
    ) -> f32 {
        self.show_mut(ui, &mut (), |(), ui| first(ui), |(), ui| second(ui))
    }

    /// Renders both panes while threading a shared `&mut S` through the first
    /// pane and then the second pane, avoiding simultaneous mutable-borrow
    /// conflicts across the two closures.
    #[track_caller]
    pub fn show_mut<M, S>(
        self,
        ui: &mut Ui<'_, M>,
        state: &mut S,
        first: impl FnOnce(&mut S, &mut Ui<'_, M>),
        second: impl FnOnce(&mut S, &mut Ui<'_, M>),
    ) -> f32 {
        let (lo, hi) = self.sanitized_range();
        ui.key(self.id_key);
        let outer_id = ui.node_id_peek(Kind::Container);
        let mut ratio = ui
            .ext
            .panel_sizes
            .get(&outer_id)
            .copied()
            .filter(|r| r.is_finite())
            .unwrap_or(self.default_ratio)
            .clamp(lo, hi);
        self.show_with_ratio_mut(ui, &mut ratio, state, first, second);
        ui.ext.panel_sizes.insert(outer_id, ratio);
        ratio
    }

    /// Renders both panes using a caller-owned `ratio` (`0.0..=1.0`). Returns
    /// `true` when the user dragged the divider this frame.
    #[track_caller]
    pub fn show_with_ratio<M>(
        self,
        ui: &mut Ui<'_, M>,
        ratio: &mut f32,
        first: impl FnOnce(&mut Ui<'_, M>),
        second: impl FnOnce(&mut Ui<'_, M>),
    ) -> bool {
        self.show_with_ratio_mut(ui, ratio, &mut (), |(), ui| first(ui), |(), ui| second(ui))
    }

    /// Like [`show_with_ratio`](Self::show_with_ratio), threading `&mut S`
    /// sequentially through both pane closures.
    #[track_caller]
    pub fn show_with_ratio_mut<M, S>(
        self,
        ui: &mut Ui<'_, M>,
        ratio: &mut f32,
        state: &mut S,
        first: impl FnOnce(&mut S, &mut Ui<'_, M>),
        second: impl FnOnce(&mut S, &mut Ui<'_, M>),
    ) -> bool {
        let t = *ui.theme();
        let (lo, hi) = self.sanitized_range();
        let current = if ratio.is_finite() {
            *ratio
        } else {
            self.default_ratio
        };
        *ratio = current.clamp(lo, hi);

        ui.key(self.id_key);
        let outer_id = ui.node_id_peek(Kind::Container);
        let handle_key = mix_u64(self.id_key, HANDLE_SALT);
        let handle_id = child_keyed_id(outer_id, handle_key);

        let prev_outer = ui.prev_rect(outer_id);
        let prev_handle = ui.prev_rect(handle_id);
        let mut dragged = false;
        if let (Some((m, _)), Some(or)) = (ui.pointer_drag(handle_id, prev_handle), prev_outer) {
            let new_ratio = match self.direction {
                Direction::Row => {
                    let span = (or.w - self.divider_width).max(1.0);
                    ((m.x - or.x - self.divider_width * 0.5) / span).clamp(lo, hi)
                }
                Direction::Column => {
                    let span = (or.h - self.divider_width).max(1.0);
                    ((m.y - or.y - self.divider_width * 0.5) / span).clamp(lo, hi)
                }
            };
            if (new_ratio - *ratio).abs() > 1e-4 {
                *ratio = new_ratio;
                dragged = true;
            }
        }
        ui.release_capture(handle_id);

        let outer_base = self
            .style
            .unwrap_or_default()
            .direction(self.direction)
            .align(Align::Stretch);
        let outer_style = ui.fill_style(outer_base);

        let dragging = *ui.capture == Some(handle_id);
        let line_color = if dragging { t.accent } else { t.border };

        let first_style = match self.direction {
            Direction::Row => Style::default().width(0.0).grow(*ratio).clip(),
            Direction::Column => Style::default().height(0.0).grow(*ratio).clip(),
        };
        let second_style = match self.direction {
            Direction::Row => Style::default().width(0.0).grow(1.0 - *ratio).clip(),
            Direction::Column => Style::default().height(0.0).grow(1.0 - *ratio).clip(),
        };

        let first_key = mix_u64(self.id_key, FIRST_PANE_SALT);
        let second_key = mix_u64(self.id_key, SECOND_PANE_SALT);

        ui.container(outer_style, |ui| {
            ui.key(first_key);
            ui.container(first_style, |ui| first(state, ui));

            ui.key(handle_key);
            match self.direction {
                Direction::Row => {
                    ui.row(
                        Style::default()
                            .width(self.divider_width)
                            .justify(Justify::Center)
                            .align(Align::Stretch)
                            .cursor(CursorIcon::EwResize),
                        |ui| {
                            ui.spacer(Style::default().width(1.0).bg(line_color));
                        },
                    );
                }
                Direction::Column => {
                    ui.column(
                        Style::default()
                            .height(self.divider_width)
                            .justify(Justify::Center)
                            .align(Align::Stretch)
                            .cursor(CursorIcon::NsResize),
                        |ui| {
                            ui.spacer(Style::default().height(1.0).bg(line_color));
                        },
                    );
                }
            }

            ui.key(second_key);
            ui.container(second_style, |ui| second(state, ui));
        });

        dragged
    }
}

fn child_keyed_id(parent_id: NodeId, key: u64) -> NodeId {
    mix_u64(
        mix_u64(parent_id, Kind::Container as u64 + 1),
        key ^ 0x4b45_795f,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effect::Task;
    use crate::ui::{FrameInput, Program, ScrollAreaState, TestHarness};
    use crate::widget::ScrollArea;
    use irui_core::core::{Point, Size};

    #[test]
    fn desktop_shell_keeps_bars_bounded_and_resizes_sidebar_and_split() {
        #[derive(Default)]
        struct State {
            scroll: ScrollAreaState,
            split_ratio: f32,
        }
        struct Shell;
        impl Program for Shell {
            type Model = State;
            type Msg = ();
            fn update(_: &mut State, _: ()) -> Task<()> {
                Task::none()
            }
            fn view(m: &mut State, ui: &mut Ui<'_, ()>) {
                TopBottomPanel::top("toolbar")
                    .exact_height(36.0)
                    .show(ui, |ui| {
                        ui.label("Toolbar");
                    });
                ui.fill_row(|ui| {
                    SidePanel::left("nav")
                        .default_width(160.0)
                        .width_range(100.0..=300.0)
                        .resizable(true)
                        .show(ui, |ui| {
                            ui.label("Sidebar");
                        });
                    CentralPanel::default().show(ui, |ui| {
                        m.split_ratio = SplitPane::horizontal("main-split")
                            .default_ratio(0.5)
                            .show(
                                ui,
                                |ui| {
                                    let out = ScrollArea::vertical().show(ui, |ui| {
                                        for i in 0..40 {
                                            ui.label(format!("Line {i}"));
                                        }
                                    });
                                    m.scroll = out.state;
                                },
                                |ui| {
                                    ui.label("Inspector");
                                },
                            );
                    });
                });
                TopBottomPanel::bottom("status")
                    .exact_height(28.0)
                    .show(ui, |ui| {
                        ui.label("Status Ready");
                    });
            }
        }

        let mut h = TestHarness::<Shell>::new(State::default(), Size::new(800.0, 500.0));
        h.frame(&FrameInput::default());

        // Top and bottom bars both stay inside viewport.
        let top = h.app.find_rect("Toolbar").expect("toolbar");
        let status = h.app.find_rect("Status Ready").expect("status");
        assert!(top.y >= 0.0 && top.bottom() <= 40.0);
        assert!(
            status.bottom() <= 500.5 && status.y >= 460.0,
            "status bar pushed off-screen: {status:?}"
        );

        // ScrollArea inside CentralPanel/SplitPane is bounded and overflows vertically.
        assert!(
            h.app.model.scroll.viewport_size.h > 100.0
                && h.app.model.scroll.content_size.h > h.app.model.scroll.viewport_size.h,
            "scroll area did not bound cleanly: {:?}",
            h.app.model.scroll
        );

        // Drag sidebar handle from x=163 to x=240.
        let insp_before = h.app.find_rect("Inspector").unwrap();
        h.drag(Point::new(163.0, 200.0), Point::new(240.0, 200.0));
        h.frame(&FrameInput::default());
        let insp_after = h.app.find_rect("Inspector").unwrap();
        assert!(
            insp_after.x > insp_before.x + 20.0,
            "dragging sidebar should shift central panel right: before={insp_before:?}, after={insp_after:?}"
        );

        // Drag SplitPane divider toward the right to increase split_ratio.
        let ratio_before = h.app.model.split_ratio;
        let divider_x = insp_after.x - 3.0;
        h.drag(Point::new(divider_x, 200.0), Point::new(divider_x + 90.0, 200.0));
        h.frame(&FrameInput::default());
        assert!(
            h.app.model.split_ratio > ratio_before + 0.05,
            "split ratio should increase after dragging divider: before={ratio_before}, after={}",
            h.app.model.split_ratio
        );

        // Idle frame hits skip gate.
        h.frame(&FrameInput::default());
        let idle = h.frame(&FrameInput::default());
        assert!(idle.skipped);
    }

    #[test]
    fn vertical_split_pane_drags_and_clamps() {
        struct VSplit;
        impl Program for VSplit {
            type Model = f32;
            type Msg = ();
            fn update(_: &mut f32, _: ()) -> Task<()> {
                Task::none()
            }
            fn view(ratio: &mut f32, ui: &mut Ui<'_, ()>) {
                SplitPane::vertical("vsplit")
                    .ratio_range(0.2..=0.8)
                    .show_with_ratio(
                        ui,
                        ratio,
                        |ui| ui.label("Upper"),
                        |ui| ui.label("Lower"),
                    );
            }
        }

        let mut h = TestHarness::<VSplit>::new(0.5, Size::new(400.0, 400.0));
        h.frame(&FrameInput::default());
        h.drag(Point::new(200.0, 200.0), Point::new(200.0, 390.0));
        assert!(
            (h.app.model - 0.8).abs() < 0.02,
            "ratio should clamp at upper range 0.8, got {}",
            h.app.model
        );
    }
}
