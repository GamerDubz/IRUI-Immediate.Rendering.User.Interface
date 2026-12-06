# ADR 0006 — Layers above the core may host DOM, native-OS, FFI and wasm backends

Status: accepted (2026-12-07, ROADMAP Phase 3 gate P3.1)

## Context

`ARCHITECTURE.md` ("Rejected / out of scope") and `PLAN.md` ("Non-goals")
blanket-excluded HTML/CSS DOM engines, OS-native widget bindings as a
rendering model, JS/FFI shells, wasm/DOM frameworks and hot reload. The
Master Architecture in `ROADMAP.md` deliberately reintroduces all of
them — as Layer 1 front-ends (HTML/CSS parsing, LiveView, FFI) and
Layer 4 backends (native OS projector, wasm/LiveView DOM) across its
8 archetypes. Left unamended, the roadmap, the architecture doc and the
plan contradicted each other, and every Phase 2/3 item started blocked
on a decision nobody had recorded.

## Decision

The exclusions are rescoped to `fusion-core` — today the
dependency-free default build, tomorrow `crates/fusion-core`
(`no_std` + `alloc`, ROADMAP P1.2):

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
  frame loop unchanged, and is sequenced by `ROADMAP.md` (P2.3, P3.2–
  P3.6). This ADR adds no dependency and no code by itself.

## Consequences

- `ARCHITECTURE.md`'s rejected list and `PLAN.md`'s non-goals are
  rewritten to this scope in the same change; ROADMAP P3.1 is done and
  P2.3's DOM work is no longer ADR-blocked (still sequenced after P1).
- Invariant 1 (dependency-free core) and the three seams (ADR 0003)
  are unchanged — a native-OS projector is a backend behind the
  existing seam, exactly as the old text already allowed for
  `GpuDevice`/windowing; this ADR extends that to DOM/FFI front-ends
  and the remaining backends.
- Archetypes 2, 3 and 8 can now be built without re-litigating scope;
  their remaining gates are the per-item dependency verification and
  sequencing in `ROADMAP.md`, not architecture permission.

## Alternatives considered

- **Keep the blanket bans** (rejected: the Master Architecture's
  archetypes 2, 3 and 8 are the point of the roadmap; a permanent ban
  makes the roadmap dead letter).
- **Allow these everywhere, core included** (rejected: breaks
  invariant 1 — the dependency-free, auditable core every backend
  shares — for no benefit; nothing above the core needs core changes
  to host them).
