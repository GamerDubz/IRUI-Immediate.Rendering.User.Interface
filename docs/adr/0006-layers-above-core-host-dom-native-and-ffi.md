# ADR 0006 — Layers above the core may host DOM, native-OS, FFI and wasm backends

Status: accepted (2026-12-07)

## Context

The original architecture excluded DOM engines, platform-native controls,
FFI shells, and hot reload. These integrations can sit behind the frontend
and backend seams without adding platform dependencies to the core.

## Decision

The exclusions apply to `irui-core`, which supports `no_std` with `alloc`.

- **In the core, still rejected:** WebView stacks, HTML/CSS DOM engines,
  JS/Lua runtimes and bridges, OS-native bindings as the rendering
  model, wasm/DOM frameworks as the core model, and hot-reload
  machinery. The core consumes only abstract `FrameInput` and emits
  arena + damage rects + the semantic tree; it gains no OS, GPU,
  windowing or DOM dependency in any phase.
- **Above the core, permitted:** Layer 1 front-ends may parse HTML/CSS
  (stylo/lightningcss), drive LiveView, or bridge FFI (uniFFI/Lua);
  Layer 4 backends may project the arena onto native OS controls
  (objc2/windows-rs/gtk4-rs), wasm DOM, terminal, MCU or GPU/CPU
  surfaces. Hot reload remains a dev-tooling layer above `Program`,
  never core machinery.
- **Conditions:** each such item lands behind its own feature/crate,
  compiles only where its target exists, leaves the core API and the
  frame loop unchanged.

## Consequences

- A native OS projector uses the existing backend seam. DOM and FFI
  frontends use the seams described in [ADR 0003](0003-three-seams-not-semantic-adapters.md).
- Each integration needs tests on its supported targets and review of its
  dependency and feature boundaries.

## Alternatives considered

- **Keep the blanket bans** would rule out hosts that can use the existing
  extension seams.
- **Allow these everywhere, core included** (rejected: breaks
  invariant 1 — the dependency-free, auditable core every backend
  shares — for no benefit; nothing above the core needs core changes
  to host them).
