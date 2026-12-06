# ADR 0003 — Three thin seams instead of per-framework semantic adapters

Status: accepted (M0, extended M4)

## Context

Hosting egui, Iced, Slint, Xilem, Floem, CPUI and GPUI applications would
naively require an adapter per framework, each translating layout, event
bubbling, focus and accessibility semantics. Full semantic adapters
converge on a lowest-common-denominator core and cost more to build than
the renderer itself.

## Decision

Provide exactly three seams, each a shape converter rather than an
emulator:

1. **App shape** — `Program` (Elm), `ImmediateApp`
   (egui/CPUI `ui(&mut self)`), `ViewProgram` (Xilem pure view + event).
   Floem maps onto core types (signals, closures, responses).
2. **Widget** — built-ins plus `CustomWidget { measure, paint, on_event,
   damage_key, accessibility }` hosted via `ui.custom(..)` with pointer
   capture. Foreign widgets paint into Fusion's scene directly.
3. **Backend** — `TextSystem` (measure/raster), `GpuDevice` (render),
   `FrameInput` producer (windowing; winit runner included).

## Consequences

- An egui/CPUI-shaped app runs via a ~20-line wrapper but gets Fusion's
  layout/paint, not egui's — documented, accepted.
- New frameworks need to fit one seam (usually app shape) to be hostable;
  new renderers/shapers fit backend seams without core changes.
- Widget-level protocols (repaint requests via `damage_key`, capture,
  accessibility) live on the widget seam, where toolkit differences
  actually are, instead of in the core.

## Alternatives considered

- Full per-framework adapters (rejected: cost + LCD abstraction).
- Single canonical model only (rejected: excludes whole classes of apps
  we explicitly want to host, e.g. CPUI `App::ui` shape).
