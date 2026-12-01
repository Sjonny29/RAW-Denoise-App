# RAW denoise — Windows desktop

A native Windows 11 rebuild of `raw_denoise.html`. The Rust engine performs the
same three-stage pipeline as the browser version — hot/stuck pixel rejection,
noise-model-driven chroma denoising and optional luminance grain removal — on DNG
Bayer data or ordinary photos. The UI is a Fluent-styled WebView2 shell with a
custom caption bar.

## Requirements

- Windows 11 (WebView2 runtime is preinstalled)
- Rust stable with the MSVC toolchain (`rustup default stable-x86_64-pc-windows-msvc`)
- Visual Studio 2022 Build Tools with the C++ workload

## Build

```powershell
cd raw-denoise-app\src-tauri
cargo build --release
```

The standalone executable lands at:

```
raw-denoise-app\src-tauri\target\release\raw-denoise.exe
```

It is a single file; the frontend assets are embedded at compile time. Copy it
anywhere and run it. No installer, Node.js or npm is required.

To produce an installer instead:

```powershell
cargo tauri build
```

(This downloads the NSIS tooling on first use.)

## Parity check

`examples/parity.rs` runs the real engine headlessly and writes PNGs that can be
diffed against `raw_denoise.html`:

```powershell
cargo run --release --example parity -- photo.dng out\raw
cargo run --release --example parity -- --photo photo.png out\photo
```

The current build matches the browser engine to within ±1 LSB on almost every
pixel; the remaining differences come from `f32` versus JavaScript's `f64`
intermediates at rounding boundaries.

## Layout

```
src/                      HTML/CSS/ES-module frontend (embedded into the exe)
  css/tokens.css          Fluent color + type tokens
  css/shell.css           caption bar, buttons, toast
  css/layout.css          workspace grid, viewport, split view, overlays
  css/panels.css          cards, switches, sliders, stat lines
  js/main.js              app wiring, render loop, drag & drop, window chrome
  js/controls.js          parameter model and control binding
  js/viewer.js            split compare, pan/zoom, canvas painting
  js/ipc.js               Tauri invoke wrappers and binary frame decoder
src-tauri/src/
  main.rs                 Tauri builder + command registration
  window.rs               Mica backdrop and window show
  commands.rs             pick/load/render/export commands
  state.rs                shared engine handle
  engine/
    params.rs             parameter structs, defaults, cache keys, specs
    planes.rs             planar u8 image, linear f32 working set, YCbCr view
    color.rs              Rec.709, XYZ and Bradford matrices
    pipeline.rs           cache-aware render orchestration
    sample.rs             synthetic ISO-12800 test scene
    raw/dng.rs            TIFF/EP DNG parser, lossless-JPEG decoder, NoiseProfile
    raw/develop.rs        normalize -> WB -> demosaic -> matrix (linear), then encode
    stages/hot_pixel.rs   CFA and RGB defect detection
    stages/chroma_denoise.rs  linear guided-filter chroma denoise + noise model
    stages/luma_denoise.rs    edge-preserving luma smoothing
```

## Pipeline notes

- RAW order is preserved exactly: parse → normalize CFA → hot pixels → white
  balance → demosaic → colour matrix/tone curve → 8-bit planes → chroma → luma.
- `Params::develop_key()` deliberately excludes the chroma and luma settings so
  dragging their sliders never re-runs the demosaic.
- Develop planes quantize with `(v + 0.5) | 0`; final RGBA output uses
  `Uint8ClampedArray` semantics (round half to even).
- The RGB hot-pixel pass only repairs isolated peaks, keeping stars, wires and
  specular highlights intact.
- Frames cross the IPC boundary as `u32 header length | JSON header | RGBA`,
  plus an optional original RGBA plane when the develop settings changed.

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| Ctrl+O | Open a RAW or photo |
| Ctrl+S | Export the denoised PNG |
| Ctrl+R | Reset all parameters |
| Ctrl+0 | Fit the image to the viewport |

Mouse: drag the centre seam to compare, scroll to zoom, drag the image to pan.
