# Native GPU comparison fixture

The Windows runs use a 900 × 700 window, 300 warm-up frames and 600 measured
intervals per process. They exercise a changing label above 60 controls, the
same scene with an alternating background, and a moving window of rows from
the same 100,000-row data space. IRUI uses `Table`. The comparison fixtures
build the 26 visible rows directly. The timings include native event-loop
and presentation pacing. Memory is peak process working set.

Build the IRUI executable from the repository root and strip a copy before
recording its size. Build both wgpu comparison executables with the same
Windows GNU target.

```powershell
cargo build --locked --release --target x86_64-pc-windows-gnu --no-default-features --features window,shaped-text --example bench_native
Copy-Item target/x86_64-pc-windows-gnu/release/examples/bench_native.exe target/irui-gpu-bench.exe
llvm-strip --strip-all target/irui-gpu-bench.exe
cargo build --locked --release --target x86_64-pc-windows-gnu --manifest-path docs/benchmarks/native-gpu/Cargo.toml --features egui,iced
python docs/benchmarks/native-gpu/measure.py target/native-gpu.tsv `
  irui=target/irui-gpu-bench.exe `
  egui=docs/benchmarks/native-gpu/target/x86_64-pc-windows-gnu/release/egui.exe `
  iced=docs/benchmarks/native-gpu/target/x86_64-pc-windows-gnu/release/iced.exe `
  --trials 3
```

GPUI `0.3.16` uses Direct3D 11 on Windows. Build its fixture with Rust
1.100.1 and the Windows SDK shader compiler, then pass `gpui=path/to/gpui.exe`
to the same rotation. This run used Windows GNU and compiled the upstream
shader entry points with the system Direct3D compiler and `/O3` equivalents.
The supplied helper can prepare the same `.cso` files on a Windows host
without `fxc.exe`. Pass their directory to Cargo as `GPUI_SHADERS_DIR`.

```powershell
python docs/benchmarks/native-gpu/gpui/compile_shaders.py `
  path/to/gpui-pre-d3d11-0.3.16/src/shaders.hlsl target/gpui-shaders
$env:GPUI_SHADERS_DIR = (Resolve-Path target/gpui-shaders).Path
cargo +1.100.1-x86_64-pc-windows-gnu build --locked --release --target x86_64-pc-windows-gnu --manifest-path docs/benchmarks/native-gpu/gpui/Cargo.toml
```
