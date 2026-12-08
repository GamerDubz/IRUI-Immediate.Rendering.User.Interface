# IRUI roadmap

The ordered backlog is below. ⏭ marks the next item. Its active scope and
verification live in [PLAN.md](PLAN.md#current-step).

When asked to do the next or a named item, start its plan in `PLAN.md`
before implementing it. Define scope and how to verify the result. Keep
the milestone open until those checks pass. Then mark it complete and
advance the next marker.

## Phase 1 — Workspace and desktop

| Item | Delivered |
| --- | --- |
| P1.1 | Workspace split with public facade paths preserved. |
| P1.2 | Dependency-free core with `no_std` and `alloc`. |
| P1.3 | Optional layout and text engines behind the built-in solver's seam. |
| P1.4 | Windowless GPU and windowed GPU paths behind the backend interface. |
| P1.5 | CPU devices and automatic fallback when GPU initialization fails. |
| P1.6 | Native app entry point and widget set. |
| P1.7 | Workspace and smoke verification. |

## Phase 2 — Tooling and terminal backends

| Item | Delivered |
| --- | --- |
| P2.1 | Headless layout and accessibility queries. |
| P2.2 | Terminal rendering and crossterm input alongside the CPU framebuffer path. |
| P2.3 | Binary arena patches and a WebAssembly compile check. |

## Phase 3 — Specialised shells (archetypes 2, 3, 4, 5, 6, 8)

P3.1 established which hosts can live above the core.
[ADR 0006](docs/adr/0006-layers-above-core-host-dom-native-and-ffi.md)

### ⏭ P3.2 — Native OS projector

Project changed arena properties onto Win32, AppKit/UIKit, and GTK4
controls. Keep each host behind its platform feature. Win32 projects controls
and delivers activations, slider and text values, menu commands, and keyboard focus.
The AppKit host type-checks for macOS in CI and runs its tests on a
macOS CI job; the GTK host likewise on a Linux (xvfb) CI job. Runtime
on end-user machines and physical IME/assistive technology remain
unverified.
Both deliver native menu commands like Win32, compile-checked only.
The UIKit host type-checks for iOS in CI (checkbox as UISwitch, no menu
surface); its runtime is unexercised.
Verify physical IME and assistive technology, and implement the other hosts.

Candidate dependencies include `windows-rs`, `objc2`, `muda`, and `rfd`.

### P3.3 — Bare-metal backend

Provide a fixed-buffer mode with a measured RAM budget and bounded input
queue. Evaluate embedded-graphics and fontdue for scanline painting.
First slice: `irui-backend-baremetal` fixed surface (caller-owned
framebuffer + strip scratch, exact `ram_bytes()`) and bounded input queue,
type-checked for thumbv7em in the gates. Damage-scoped row repaint landed
next. Painting evaluation measured (core 665 B/~0.33 ms vs
embedded-graphics 720 B vs fontdue 31 KB + parse-once; both engines
thumbv7em-clean) — core painter stays default. Runtime on real MCU
hardware remains open.

### P3.4 — HTML and CSS frontend

Evaluate Stylo and Lightning CSS for parsing markup and styles into the
same arena as the Rust frontend. Start with the existing GPU backend.
First slice: dependency-free HTML-subset parser + inline-style mapping
into the arena (feature `html`); Stylo/Lightning CSS deferred with the
evaluation recorded in PLAN.md. Stylesheet slice: `<style>` blocks with
tag/class/id cascade into inline precedence; combinators, specificity,
color/font-size inheritance, compound selectors (`div.hot`, `.a.b`),
and external sheets via an app loader hook landed next; sibling
combinators (`+`, `~`) followed, then `@media` width queries.

### P3.5 — Constraint solver and embedded CAD/docking

Evaluate kasuari alongside Taffy. Evaluate baseview when an embedding host
requires it. Consider glyphon and etagere if measurements justify changing
the current atlas. Measured: etagere packs +2.6% glyphs over the
current shelf allocator on identical demand — not justified; glyphon
measured (warm prepare ≈0.3–0.6 ms vs builtin first draw ≈1 ms, cold
≈10 ms) — not adopted, duplicates the cosmic-text DynamicAtlas path. First slice: kasuari per-container constraint solver
behind `kasuari-layout` (taffy precedence kept; built-in fallback for
grid/margins) — the full facade suite passes under it alone.

### P3.6 — Shader and XR engine

Evaluate custom WGSL rendering, OKLCH color tokens, animation drivers,
and spatial culling against the existing implementations. Keep hot reload
in development tooling. First slice: OKLCH token surface
(`to_oklch`/`from_oklch`/`parse_oklch`) over the existing OKLab
conversions, with CSS-reference round-trip tests. Spatial culling next:
`cull_to_viewport` prototype measured (paint work already damage-clipped;
win is iteration/batching); build-time pruning wired into the pipeline
against root ∪ damage bounds (overflow content inside damage survives).
Animation-driver evaluation: exact closed-form spring step prototyped
(`Spring::step_exact`, std-gated) — stable at dt=0.25 s where Euler
diverges, consistent under step splitting; `Ui::motion` now steps with
it at the same fixed 1/60 dt (measured agreement at steady rates).
WGSL evaluation: the existing custom WGSL (1,671 B, 56 B/instance
instanced SDF quads) now validates headlessly via naga in tests.
XR evaluation: stereo-pair prototype over the offscreen seams
(per-eye translated copies on CPU+GPU); session/pose/projection/3D path
recorded as missing, no XR dependency adopted.

### Trigger-based work

- Complete LiveView transport and DOM projection for a concrete remote UI
  use case. Evaluate C/Lua bindings when an application needs them.
- Evaluate grapheme-aware Left, Right, Backspace, and Delete for both
  editors, keeping segmentation dependencies above the core. Landed:
  `grapheme` feature (unicode-segmentation in `irui-layout`, trait over
  both editors, frontends dispatch opt-in, single-line Backspace pops
  whole clusters); facade suite gated under it.
  LiveView DOM projection landed (consumer session over the wire
  protocol projecting to HTML) plus client→server event encoding
  (click/input/toggle/slider/key wire round-trip) and patch
  sequencing (wire v2 sequence numbers, session gap/replay detection);
  real transport and C/Lua FFI evaluations remain trigger-based.

Candidate crates need a compatibility, maintenance, and license check
against the target. Keep the built-in solver, bitmap font and CPU renderer
available to the default build.
