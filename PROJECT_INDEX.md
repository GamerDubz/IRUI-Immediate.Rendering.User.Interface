# Prior art and dependencies

IRUI builds on proven ideas across the Rust UI ecosystem. See
[Architecture](ARCHITECTURE.md) and the [ADRs](docs/adr) for design rationale.

## Design influences

| Project | What informed IRUI |
| --- | --- |
| [GPUI](https://github.com/zed-industries/gpui) | Retained scene, instanced GPU quad batching, and high-throughput element trees. |
| [egui](https://github.com/emilk/egui) | Direct immediate-mode ergonomics and inline widget responses. |
| [Iced](https://github.com/iced-rs/iced) | Elm-style `Program` (`Model`, `Msg`, `update`, `view`), `Task`, and `Subscription`. |
| [Slint](https://github.com/slint-ui/slint) | Reactive signals with no-op equal writes and low-RAM strip rendering for microcontrollers. |
| [Xilem](https://github.com/linebender/xilem) / Masonry | Headless widget testing, accessibility-first architecture, and declarative reconciliation patterns. |
| [Floem](https://github.com/lapce/floem) | Fine-grained signals and spring/easing animations. |
| [CPUI](https://cpui.io/guides/performance/) | Damage-scoped software rasterization sharing the same scene as the GPU backend. |

## Core optional dependencies

| Crate | Purpose |
| --- | --- |
| `wgpu` / `winit` | Cross-platform GPU rendering, windowing, HiDPI, and IME. |
| `cosmic-text` / `swash` | Text shaping, system font fallback, and glyph rasterization. |
| `softbuffer` | Zero-GPU CPU framebuffer presentation. |
| `accesskit` / `accesskit_winit` | Native platform accessibility trees (UI Automation, NSAccessibility, AT-SPI). |
| `taffy` | Optional CSS Flexbox/Grid layout engine behind IRUI's `Style`. |
| `ropey` / `unicode-segmentation` | Rope-backed large text documents and grapheme-cluster editing. |
| `arboard` / `rfd` | OS clipboard and native file dialogs. |
