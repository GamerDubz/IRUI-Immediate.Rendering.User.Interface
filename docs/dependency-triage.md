# Dependency triage

The default Fusion UI library has no dependencies. The optional clipboard
adapter only reads and writes text, so the unused arboard image feature is
disabled. This removes moxcms and weezl from the main lockfile. Updating the
optional file dialog to rfd 0.18 removes its old rand path. The separate
benchmark drops Iced's unused tester feature, which removes its rand path
without changing the benchmark's view, layout, or render code.

Remaining findings are not marked resolved:

| Package | Dependency path and next step |
|---|---|
| moxcms, weezl | The benchmark's image and GIF/TIFF stacks still resolve the older APIs. Wait for compatible parent releases and rerun the same benchmarks. |
| quick-xml | The affected version is used by the Wayland build-time scanner for protocol XML. Update the scanner when its compatible fix is published. |
| harfrust | Main: optional cosmic-text shaping. Benchmark: Iced's separate text stack. Their current released versions constrain the HarfRust versions; update through the parents and verify shaped glyphs before landing. |
| ttf-parser, bincode | Maintenance flags, not evidence of an exploitable issue in Fusion. Track replacement upstream in the font and Slint build stacks rather than substituting semver-incompatible packages. |

Do not infer a clean scanner report from removing some lockfile entries.
