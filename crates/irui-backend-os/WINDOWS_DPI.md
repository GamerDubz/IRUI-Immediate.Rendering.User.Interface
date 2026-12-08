# Win32 projector DPI checks

The projector places native controls in its window's Win32 coordinate space.
It does not set DPI awareness, rescale a snapshot, or handle monitor changes.
In a Per-Monitor V2 app, pass client-pixel layout at the current DPI.

## Automated regression (Windows)

```powershell
cargo test --locked -p irui-backend-os --features windows reprojecting_scaled_client_rects
```

The test submits 100% → 150% → 100% client-pixel geometry to live HWNDs on
one Windows desktop. It checks nested edit bounds, HWND identity, focus, and
bound text. It does not change the real display DPI.

## Manual mixed-monitor check (Windows 10/11)

1. In Display settings, set two monitors to **100% (96 DPI)** and **150% (144
   DPI)**. Use a Per-Monitor V2 app embedding the projector, with a native
   text input and a button inside an offset container. Confirm the embedding
   app opts into that awareness before creating its first window.
2. Launch on the 100% monitor. Type into the field, select part of the value,
   and verify Tab navigates between the controls. Return focus to the field.
3. Drag the window fully to the 150% monitor, then back. Log the effective
   window DPI and verify it is 96 → 144 → 96. On each transition, the app should
   apply the [suggested window bounds from `WM_DPICHANGED`](https://learn.microsoft.com/en-us/windows/win32/hidpi/wm-dpichanged)
   and reproject fresh client-pixel geometry. A relative 20 × 16 px offset
   at 96 DPI should be 30 × 24 px at 144 DPI (with normal rounding).
4. On both monitors check for clipping or misaligned pointer hits, unchanged
   control IDs, retained text/selection/focus, and working Tab/Shift+Tab and
   button activation. Resize there and repeat the crossing in reverse to
   catch stale geometry and double scaling.

Record the Windows build, display scales, window DPI values, and observed
results. Passing the automated test alone does not verify this checklist.
