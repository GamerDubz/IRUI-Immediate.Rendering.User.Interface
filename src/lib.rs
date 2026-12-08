//! # IRUI — immediate-mode UI that sleeps when nothing changes
//!
//! IRUI renders on CPU or GPU from one scene. It takes one defining idea from
//! each of five Rust GUI frameworks (it does not run apps written for them):
//!
//! | From | What IRUI takes |
//! |------|-------------------|
//! | **GPUI** (Zed) | Retained arena tree, elements → batched scene, GPU-ready draw batches, damage-tracked repaint, hybrid immediate+retained model |
//! | **egui** | Immediate-mode `Ui` (`ui.button(...)`, `ui.checkbox(...)`), painter-style scene building, hover/press handled in the view |
//! | **Iced** | Elm architecture: `Program { Model, Msg, update, view }`, messages drained through `update` |
//! | **Slint** | Reactive `Signal<T>` properties with dependency tracking — change a signal, only dependents repaint |
//! | **CPUI** | A software CPU rasterizer consuming the same scene, so the UI runs with no GPU/windowing stack at all |
//!
//! Performance machinery on top of those ideas: slab-arena nodes with
//! sibling linked lists (zero per-node allocation), string interning, a
//! structural-hash layout cache, pooled scene buffers, signal-version frame
//! skipping, and sub-rectangle damage repaint on both renderers.
//!
//! ```rust,no_run
//! use irui::*;
//!
//! struct Counter { count: i32 }
//! #[derive(Clone)]
//! enum Msg { Inc }
//! struct CounterApp;
//! impl Program for CounterApp {
//!     type Model = Counter;
//!     type Msg = Msg;
//!     fn update(m: &mut Counter, msg: Msg) { match msg { Msg::Inc => m.count += 1 } }
//!     fn view(m: &mut Counter, ui: &mut Ui<'_, Msg>) {
//!         ui.column(Style::default().padding_all(16.0).gap(8.0), |ui| {
//!             ui.label(&format!("count: {}", m.count));
//!             ui.button_msg("+", Msg::Inc);
//!         });
//!     }
//! }
//!
//! fn main() {
//!     let mut app = App::<CounterApp>::new(Counter { count: 0 }, Size::new(400.0, 300.0));
//!     app.frame(&FrameInput::default());
//!     app.write_ppm("frame.ppm").unwrap();
//! }
//! ```

/// Crate version (for future CLI/MCP tooling and diagnostics; see PLAN.md M9).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Optional features compiled into this build (for tooling/diagnostics).
pub fn compiled_features() -> Vec<&'static str> {
    let mut v = Vec::new();
    if cfg!(feature = "window") {
        v.push("window");
    }
    if cfg!(feature = "shaped-text") {
        v.push("shaped-text");
    }
    if cfg!(feature = "mcp") {
        v.push("mcp");
    }
    if cfg!(feature = "png-output") {
        v.push("png-output");
    }
    if cfg!(feature = "svg-icons") {
        v.push("svg-icons");
    }
    if cfg!(feature = "clipboard") {
        v.push("clipboard");
    }
    if cfg!(feature = "accesskit") {
        v.push("accesskit");
    }
    if cfg!(feature = "accesskit-winit") {
        v.push("accesskit-winit");
    }
    if cfg!(feature = "rope") {
        v.push("rope");
    }
    if cfg!(feature = "ui-events") {
        v.push("ui-events");
    }
    if cfg!(feature = "parley-text") {
        v.push("parley-text");
    }
    if cfg!(feature = "vello-cpu") {
        v.push("vello-cpu");
    }
    if cfg!(feature = "vello") {
        v.push("vello");
    }
    if cfg!(feature = "tiny-skia") {
        v.push("tiny-skia");
    }
    if cfg!(feature = "ui-events-winit") {
        v.push("ui-events-winit");
    }
    if cfg!(feature = "taffy-layout") {
        v.push("taffy-layout");
    }
    if cfg!(feature = "softbuffer") {
        v.push("softbuffer");
    }
    if cfg!(feature = "persistent-arena") {
        v.push("persistent-arena");
    }
    if cfg!(feature = "file-dialog") {
        v.push("file-dialog");
    }
    v
}

#[cfg(feature = "clipboard")]
pub mod clipboard;
#[cfg(feature = "file-dialog")]
pub mod file_dialog;
#[cfg(feature = "svg-icons")]
pub mod svg;
#[cfg(feature = "tiny-skia")]
pub use irui_backend_cpu::tiny_skia_backend;

// Layer 2 (ROADMAP P1.1 slice 1): moved to the `irui-core` workspace
// member, re-exported here so every public path is unchanged.
pub use irui_core::{anim, core, executor, geom};
pub mod render {
    pub use irui_backend_tui::TerminalDevice;
    pub use irui_core::render::*;
}

// Layer 1 (ROADMAP P1.1 slice 3): immediate/Elm front-end in
// `irui-frontends` (`input` carries the FrameInput cycle with it).
#[cfg(feature = "ui-events")]
pub use irui_frontends::input;
pub use irui_frontends::{extend, ui};

// Layer 3 (ROADMAP P1.1 slice 2): solver plugins in `irui-layout`.
#[cfg(feature = "parley-text")]
pub use irui_layout::parley_text;
#[cfg(feature = "rope")]
pub use irui_layout::rope_editor;
#[cfg(feature = "shaped-text")]
pub use irui_layout::shaping;

/// `tree` from `irui-core`, plus the taffy solver from `irui-layout`
/// (P1.1 slice 2) so `irui::tree::arrange_taffy` keeps its path.
pub mod tree {
    pub use irui_core::tree::*;
    #[cfg(feature = "taffy-layout")]
    pub use irui_layout::taffy_layout::arrange_taffy;
}
#[cfg(feature = "vello-cpu")]
pub use irui_backend_cpu::vello_backend;
#[cfg(feature = "vello")]
pub use irui_backend_gpu::vello_gpu_backend;

/// Automatic GPU→CPU fallback (P1.5): device-level composition and
/// the runtime-choice windowed runner. Items are individually gated.
#[cfg(feature = "window")]
pub mod fallback;
#[cfg(feature = "window")]
pub use fallback::run;
#[cfg(all(feature = "window", feature = "softbuffer"))]
pub use fallback::run_windowed_auto;
#[cfg(all(feature = "window", feature = "tiny-skia"))]
pub use fallback::FallbackDevice;

/// `gpu` shim (ROADMAP P1.1 slice 4): renderer + wgpu runner from
/// `irui-backend-gpu`, softbuffer CPU runner from `irui-backend-cpu`,
/// so `irui::gpu::*` keeps its path.
#[cfg(feature = "window")]
pub mod gpu {
    #[cfg(feature = "softbuffer")]
    pub use irui_backend_cpu::softbuffer_runner::run_windowed_cpu;
    pub use irui_backend_gpu::gpu::*;
    pub use irui_backend_gpu::runner::*;
}

#[cfg(feature = "clipboard")]
pub use clipboard::ArboardClipboard;
#[cfg(feature = "file-dialog")]
pub use file_dialog::RfdFileDialog;
#[cfg(feature = "softbuffer")]
pub use gpu::run_windowed_cpu;
#[cfg(feature = "window")]
#[allow(deprecated)]
pub use gpu::FusionWake;
#[cfg(feature = "window")]
pub use gpu::{run_windowed, IruiWake, WgpuRenderer};
#[cfg(feature = "tiny-skia")]
pub use irui_backend_cpu::tiny_skia_backend::TinySkiaDevice;
#[cfg(feature = "vello-cpu")]
pub use irui_backend_cpu::vello_backend::VelloCpuDevice;
#[cfg(feature = "vello")]
pub use irui_backend_gpu::vello_gpu_backend::VelloDevice;
#[cfg(feature = "tui")]
pub use irui_backend_tui::run_tui;
pub use irui_backend_tui::TerminalDevice;
pub use irui_core::anim::{Easing, Keyframes, Spring};
pub use irui_core::core::GlyphImage;
pub use irui_core::core::{
    char_advance, deps_changed, fnv1a, mix_u64, register_wakeup, shape_text, signal_version, track,
    visual_order, wrap_lines, Align, Arena, BuildFastHasher, Clipboard, Color, DefaultTextSystem,
    Direction, Edges, FastHasher, FastMap, FileDialog, GenHandle, Glyph, InternId, Interner,
    Justify, KeyAction, NodeId, OutlineCmd, Point, Rect, ShapedText, Signal, Size, Style,
    TextCache, TextEditor, TextSystem,
};
pub use irui_core::executor::{Executor, TaskId};
pub use irui_core::render::{
    batch, Batch, BatchKind, CpuRenderer, DisplayItem, GpuDevice, NullGpu, TextItem,
};
pub use irui_core::tree::{
    arrange_ex, build_scene_ex, capture_subtree, diff, hash_subtree, measure, measure_ex,
    AccessInfo, AccessNode, AccessRole, CustomWidget, Damage, Kind, LayoutCache, Node,
    NodeSnapshot, Retained, SpatialIndex, WidgetEvent, WidgetRegistry,
};
#[cfg(feature = "persistent-arena")]
pub use irui_core::tree::{build_scene_persistent, PrevScene};
#[cfg(feature = "accesskit")]
pub use irui_frontends::extend::{
    build_accesskit_tree, build_accesskit_tree_update, to_accesskit_node,
};
pub use irui_frontends::extend::{Immediate, ImmediateApp, NoMsg, ViewProgram, ViewProgramApp};
#[cfg(feature = "ui-events")]
pub use irui_frontends::input::UiEventsInput;
pub use irui_frontends::ui::{
    App, BoundValue, FlightRecord, FrameInput, FrameStats, Program, ScrollController, Stats,
    TestHarness, Ui, ROOT_ID,
};
#[cfg(feature = "parley-text")]
pub use irui_layout::parley_text::ParleyTextSystem;
#[cfg(feature = "rope")]
pub use irui_layout::rope_editor::RopeEditor;
#[cfg(feature = "shaped-text")]
pub use irui_layout::shaping::CosmicTextSystem;
