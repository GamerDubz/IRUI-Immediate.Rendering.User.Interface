# IRUI architecture

IRUI runs an immediate-mode view when input, a signal, or a timer wakes the
host. It draws through a common scene on CPU and GPU. The
[project index](PROJECT_INDEX.md) credits the projects that informed the design.

## Design decisions

| Decision | Rationale |
| --- | --- |
| Run the view before deciding whether to lay out or paint | Immediate responses can run even when the rendered output is identical. [ADR 0001](docs/adr/0001-structural-hash-skip-gate.md) |
| Derive widget identity from its position or explicit key | Editable content and changing labels must preserve focus and pointer capture. [ADR 0002](docs/adr/0002-identity-excludes-dynamic-text.md) |
| Extend at the app, widget, and backend seams | IRUI shares its own semantics across frontends. [ADR 0003](docs/adr/0003-three-seams-not-semantic-adapters.md) |
| Cache layout by subtree and diff paint by node and rectangle | A changed label can move siblings without changing their own contents. [ADR 0004](docs/adr/0004-own-hash-diffing.md) |
| Return side effects from `update` as a `Command` and run them without an async runtime | Apps can do I/O and timers while an idle app still schedules no frames. [`effect.rs`](crates/irui-frontends/src/effect.rs) |
| Keep native controls, DOM and FFI above the core | Targets can own their platform dependencies while sharing the arena and scene contracts. [ADR 0006](docs/adr/0006-layers-above-core-host-dom-native-and-ffi.md) |

The frame ordering contract is defined on [`Program`](crates/irui-frontends/src/ui.rs).
The backend boundary is defined by [`IRUIBackend`](crates/irui-core/src/backend.rs).
See [the guide](GUIDE.md) for extending a UI and
[dependency triage](docs/dependency-triage.md)
for the reason behind native dependency pins.
