//! # IRUI: an immediate-mode UI that does no work when nothing changes

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const OPTIONAL_FEATURES: &[(&str, bool)] = &[
    ("window", cfg!(feature = "window")),
    ("shaped-text", cfg!(feature = "shaped-text")),
    ("mcp", cfg!(feature = "mcp")),
    ("png-output", cfg!(feature = "png-output")),
    ("svg-icons", cfg!(feature = "svg-icons")),
    ("clipboard", cfg!(feature = "clipboard")),
    ("accesskit", cfg!(feature = "accesskit")),
    ("accesskit-winit", cfg!(feature = "accesskit-winit")),
    ("rope", cfg!(feature = "rope")),
    ("ui-events", cfg!(feature = "ui-events")),
    ("parley-text", cfg!(feature = "parley-text")),
    ("vello-cpu", cfg!(feature = "vello-cpu")),
    ("vello", cfg!(feature = "vello")),
    ("tiny-skia", cfg!(feature = "tiny-skia")),
    ("ui-events-winit", cfg!(feature = "ui-events-winit")),
    ("taffy-layout", cfg!(feature = "taffy-layout")),
    ("softbuffer", cfg!(feature = "softbuffer")),
    ("persistent-arena", cfg!(feature = "persistent-arena")),
    ("file-dialog", cfg!(feature = "file-dialog")),
    ("win32", cfg!(feature = "win32")),
];

pub fn compiled_features() -> Vec<&'static str> {
    OPTIONAL_FEATURES
        .iter()
        .filter(|&&(_, on)| on)
        .map(|&(n, _)| n)
        .collect()
}

/// The native Win32 host (feature `win32`, Windows only).
#[cfg(all(feature = "win32", target_os = "windows"))]
pub use irui_backend_os::windows_host;
/// Run `P` with real Win32 controls in a native window until it is closed
/// (feature `win32`, Windows only). `size` is in logical pixels.
#[cfg(all(feature = "win32", target_os = "windows"))]
pub use irui_backend_os::windows_host::run as run_native;

#[cfg(feature = "clipboard")]
pub mod clipboard;
#[cfg(feature = "file-dialog")]
pub mod file_dialog;
#[cfg(feature = "svg-icons")]
pub mod svg;
#[cfg(feature = "tiny-skia")]
pub use irui_backend_cpu::tiny_skia_backend;
#[cfg(feature = "vello-cpu")]
pub use irui_backend_cpu::vello_backend;
#[cfg(feature = "vello")]
pub use irui_backend_gpu::vello_gpu_backend;
#[cfg(feature = "ui-events")]
pub use irui_frontends::input;
#[cfg(feature = "parley-text")]
pub use irui_layout::parley_text;
#[cfg(feature = "rope")]
pub use irui_layout::rope_editor;
#[cfg(feature = "shaped-text")]
pub use irui_layout::shaping;

pub use irui_core::{anim, core, executor, geom};
pub use irui_frontends::{extend, ui};

pub mod render {
    pub use irui_backend_tui::TerminalDevice;
    pub use irui_core::render::*;
}

pub mod tree {
    pub use irui_core::tree::*;
    #[cfg(feature = "taffy-layout")]
    pub use irui_layout::taffy_layout::arrange_taffy;
}

#[cfg(feature = "window")]
pub mod fallback;
#[cfg(feature = "window")]
pub use fallback::run;
#[cfg(all(feature = "window", feature = "softbuffer"))]
pub use fallback::run_windowed_auto;
#[cfg(all(feature = "window", feature = "tiny-skia"))]
pub use fallback::FallbackDevice;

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
pub use irui_core::core::{
    char_advance, deps_changed, fnv1a, mix_u64, register_wakeup, shape_text, signal_version, track,
    visual_order, wrap_lines, Align, Arena, BuildFastHasher, Clipboard, Color, DefaultTextSystem,
    Direction, Edges, FastHasher, FastMap, FileDialog, GenHandle, Glyph, GlyphImage, InternId,
    Interner, Justify, KeyAction, NodeId, OutlineCmd, Point, Rect, ShapedText, Signal, Size, Style,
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
    AccessValue, App, BoundValue, FlightRecord, FrameInput, FrameStats, Program, ScrollController,
    Stats, TestHarness, Ui, ROOT_ID,
};
#[cfg(feature = "parley-text")]
pub use irui_layout::parley_text::ParleyTextSystem;
#[cfg(feature = "rope")]
pub use irui_layout::rope_editor::RopeEditor;
#[cfg(feature = "shaped-text")]
pub use irui_layout::shaping::CosmicTextSystem;
