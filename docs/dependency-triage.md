# Dependency triage

The default Fusion UI library has no dependencies. The optional clipboard
adapter only reads and writes text, so the unused arboard image feature is
disabled. This removes moxcms and weezl from the main lockfile. Updating the
optional file dialog to rfd 0.18 removes its old rand path; the optional
backend now requires Rust 1.92 or newer. The separate
benchmark uses Iced's headless widgets and renderer directly. This
removes the old rand and Wayland scanner quick-xml paths from the
benchmark without changing its view, layout, or render workload.

Remaining findings are not marked resolved:

| Package | Dependency path and next step |
|---|---|
| moxcms, weezl | Slint's image dependency and its resvg/GIF stack still resolve the older APIs. Wait for compatible parent releases and rerun the same benchmarks. |
| quick-xml | The affected version remains in the main lockfile via the Wayland build-time scanner for protocol XML. Update the scanner when its compatible fix is published. |
| harfrust | Main: optional cosmic-text shaping. Benchmark: Iced's separate text stack. Their current released versions constrain the HarfRust versions; update through the parents and verify shaped glyphs before landing. |
| ttf-parser, bincode | Maintenance flags, not evidence of an exploitable issue in Fusion. The former is active in text stacks; the latter was lockfile-only in the tested Linux benchmark dependency tree. Track replacements upstream. |

Do not infer a clean scanner report from removing some lockfile entries.
