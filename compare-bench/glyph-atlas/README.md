# Glyph atlas packing comparison

```sh
cargo run --release --locked --manifest-path compare-bench/glyph-atlas/Cargo.toml
cargo test --release --locked --manifest-path compare-bench/glyph-atlas/Cargo.toml
```

The standalone benchmark compares the **production IRUI shelf allocator** with
`etagere::AtlasAllocator` 0.3.1. It changes no production dependencies and
uses no GPU or system fonts. Both packers replay the same request order, with
the same 1024 × 1024 R8 texture, reserved bitmap rows, one-texel trailing
padding, 128 px mask limit, 4,096 cached slots (including misses), and at most
one current-frame repack under pressure after the cold frame. The replay
checks bounds, mask ownership and padding overlap. It models one dirty
bounding-rectangle upload per final frame when pixels change; bytes are
logical R8 texels, not actual transfer traffic. The fixed initial bitmap
upload is excluded from both sides.

The fixtures are deterministic, synthetic traces of Latin, Greek, Cyrillic,
Hebrew, Arabic and CJK requests at several sizes: a static page, a scrolling
window of requests, and a stress case too large for a frame. A fourth trace
uses unsupported CJK glyphs to exercise the negative-cache limit alone.
These are scalar/size requests, not real font rasters or shaped text.

| Trace | Repacks IRUI → etagere | Capacity fallback requests | Dirty uploads | Dirty R8 bytes |
|---|---:|---:|---:|---:|
| Steady | 0 → 0 | 0 → 0 | 1 → 1 | 69,292 → 63,364 |
| Scrolling | 15 → 9 | 0 → 0 | 120 → 120 | 21,812,281 → 55,193,022 |
| Oversubscribed | 47 → 47 | 7,707 → 970 | 48 → 48 | 49,676,194 → 49,238,145 |
| Entry cap | 1 → 1 | 1,808 → 1,808 | 0 → 0 | 0 → 0 |

Missing-glyph and capacity-fallback columns in the CSV count **requests**,
including repeated requests, from the final attempt of each frame. Failed
first-attempt writes are not counted as uploads.

**Keep the current allocator.** Etagere repacked less often on scrolling but
spread new glyphs over larger dirty rectangles. It resolved more requests in
the oversubscribed fixture, so that case does not have visual parity by
design. This benchmark does not prove rendered pixel parity or speed. A
renderer change would still need real raster traces, GPU readback comparisons
and hardware timing.
