# Native dependency pins

The [workspace manifest](../Cargo.toml) pins a Cosmic Text revision to pick
up a compatible HarfRust fix. Check shaped glyph rendering when updating it.

The local [Wayland scanner](../vendor/wayland-scanner) backport applies
upstream commit `8de49ccb` to retain the winit-era generator API while using
the updated XML parser. The [sctk-adwaita](../vendor/sctk-adwaita) backport
uses the newer Skrifa title renderer behind the winit 0.30 interface. Revisit
both pins when compatible upstream releases provide those fixes.

The [comparison](../compare-bench/Cargo.toml) and
[standalone GPUI harness](../compare-bench/gpui-list/README.md) use separate
dependency graphs. Check each affected graph before attributing a scanner
finding or claiming that an update resolves it.
