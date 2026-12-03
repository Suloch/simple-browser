# M0 Spike — Findings & Status

Date: 2026-12-03 · Related: [`v0-plan.md`](./v0-plan.md) §3 (M0)

> **Note (M1, 2026-12-03):** the two-pane spike in `src/main.rs` was replaced by
> the modular M1 application. The M0 findings below remain the record of the
> architecture validation and the Windows cross-compile workarounds.

## Status

**Implementation complete and building. Runtime gate pending** — the app must be
run on a native Linux and native Windows target (§2 of the plan); WSL is
build/dev-only and was not used to run it.

- Linux release build: ✅ `cargo build --release` succeeds; 160 MB ELF binary, all
  shared libraries resolve.
- Windows cross-compile, path A: ✅ `scripts/build-windows-msvc-from-wsl.sh`
  produces a 116 MB `PE32+` x86-64 executable at
  `target/x86_64-pc-windows-msvc/release/simple-browser.exe`.
- Windows GNU target: ❌ not viable — SpiderMonkey's configure maps mingw to
  `windows-msvc` and requires Visual C++ (see below).
- Runtime checks on Windows (two live pages, JS result, input): ⏳ pending a run
  on a native Windows machine. The binary is compiled but not executed.

## What was implemented

`src/main.rs` is a self-contained spike:

- winit 0.30 `ApplicationHandler` with a Servo `EventLoopWaker` bridged through
  `EventLoopProxy`.
- One OS window + one `WindowRenderingContext`.
- **Two panes**, each with its own `OffscreenRenderingContext` sized to its rect
  in physical pixels, each hosting a `WebView` (`example.com`, `servo.org`).
- egui status bar plus per-pane `egui::PaintCallback`s that blit each pane's
  framebuffer into its rect via `OffscreenRenderingContext::render_to_parent_callback`.
- Async `evaluate_javascript` probe on load complete, displaying the page title,
  link/editables counts and viewport size in the status bar.
- Basic forwarding: keyboard, mouse move/button (click focuses a pane), wheel.
- `F1` / `F2` hide/show a pane via `WebView::hide()` / `show()` (the hidden pane
  stops painting but keeps running).
- Window resize relayouts panes and resizes both the offscreen targets and the
  WebViews.

## Pinned versions

| Crate | Version |
|---|---|
| `servo` (crates.io) | `=0.8.0` |
| Rust | 1.99.1 (same as Servo's `rust-toolchain.toml`) |
| `winit` | 0.30.13 |
| `egui`, `egui-winit`, `egui_glow` | 0.34.3 |
| `glow` | 0.17.0 |
| `rustls` | 0.23 (`aws-lc-rs`) |

Servo is published on crates.io at `0.8.0`, so no git rev pin is needed for M0.

## M0 gate questions (§3 of the plan)

Answers below are from the v0.8.0 source/API and our successful build. They are
**not** a substitute for the runtime gate.

1. **One offscreen context per WebView?** Yes.
   `WindowRenderingContext::offscreen_context(size)` creates an independent
   framebuffer per call. `WebView::paint()` binds it through
   `RenderingContext::prepare_for_rendering()`, and
   `render_to_parent_callback()` yields a `Send + Sync` blit closure. The spike
   implements exactly this.
2. **WebView creation without its own window?**
   `WebViewBuilder::new(&Servo, Rc<dyn RenderingContext>).url(...)
   .hidpi_scale_factor(...).delegate(...).build()`.
3. **Input forwarding?** `WebView::notify_input_event(InputEvent::…)`; points are
   `WebViewPoint::Page(CSS px)` or `WebViewPoint::Device(device px)`.
4. **JS callback timing/ordering?** `WebView::evaluate_javascript(script, FnOnce)`;
   callbacks are delivered on the main thread while `Servo::spin_event_loop()`
   runs. Correlate with pane id (the spike maps via `WebViewId`).
5. **GL blit inside egui_glow?** Build an `egui_glow::CallbackFn` and add an
   `egui::PaintCallback` to the painter; derive the target rect from
   `PaintCallbackInfo::viewport_in_pixels()` (`left_px`, `from_bottom_px`,
   `width_px`, `height_px`) and pass it to the offscreen context's
   `render_to_parent_callback`.
6. **Platform differences (Linux vs Windows)?** Unverified — needs a native run
   on each target.
7. **Windows cross-compile from Linux?** **Yes, for `x86_64-pc-windows-msvc`,
   with documented workarounds.** `scripts/build-windows-msvc-from-wsl.sh`
   produces a native `.exe` using cargo-xwin. The GNU target is not viable.
   Details below. Runtime behavior on Windows is still unverified.

## Windows cross-compile (path A) — result

**GNU target (`x86_64-pc-windows-gnu`): not viable.** mingw-w64 and the Rust
target were already installed and cross-linking a trivial crate worked, but
`mozjs_sys` failed: SpiderMonkey's configure maps `x86_64-pc-mingw32` to
`x86_64-pc-windows-msvc` and then errors with *"Cannot find a Visual C++ install
for e.g. ATL headers."* There is also no prebuilt mozjs archive for the GNU
triple (the release assets include `x86_64-pc-windows-msvc` and
`aarch64-pc-windows-msvc` only).

**MSVC target (`x86_64-pc-windows-msvc`): works.** Reproduce with:

```sh
./scripts/build-windows-msvc-from-wsl.sh
# or directly:
PATH="$HOME/.local/bin:$PATH" cargo xwin build --release \
  --target x86_64-pc-windows-msvc --xwin-version 17 --xwin-arch x86_64
```

Five issues had to be resolved (all applied by the script):

1. **Prebuilt SpiderMonkey is msvc-only.** `mozjs_sys` downloads a prebuilt
   archive from `servo/mozjs` releases; only the msvc triple exists. This is
   what makes the MSVC path viable at all — it avoids building SpiderMonkey
   with a cross toolchain.
2. **cbindgen's nested `cargo metadata` inherits cross rustflags.**
   `mozjs_*_glue` build scripts call `cbindgen`, which runs `cargo metadata`.
   Cargo exports `CARGO_ENCODED_RUSTFLAGS` to build scripts; the nested cargo
   applies those to a host `rustc` probe, which rejects `-C linker-flavor=lld-link`.
   Workaround: a local vendored cbindgen (`vendor/cbindgen`) removes
   `CARGO_ENCODED_RUSTFLAGS`/`RUSTFLAGS` from that nested command. Enabled via
   `[patch.crates-io]`.
3. **Clang 18 vs the VS2022 CRT.** The latest MSVC STL headers assert that
   Clang is ≥ 19. Ubuntu 24.04 ships Clang 18. The prebuilt mozjs archive needs
   the VS2022 CRT (it references `__std_min_4u`, absent from the VS2019 CRT),
   so falling back to VS2019 is not an option. The script disables that single
   assertion in the cached `yvals_core.h` when local Clang is < 19. Installing
   Clang ≥ 19 removes the need for this patch.
4. **`Dbghelp.lib` case mismatch.** mozjs emits
   `cargo:rustc-link-lib=Dbghelp`; the SDK ships `dbghelp.lib`. Windows is
   case-insensitive, Linux is not. The script adds the exact-case symlink.
5. **`mozangle` build script assumes a Windows host.** Servo's `no-wgl` feature
   (used by servoshell on Windows) pulls mozangle, whose build script passes
   clang-cl `/Fo<dir>\` and other cl.exe-only forms; it fails on Linux. The spike
   therefore builds Windows **without `no-wgl`** and uses Servo's WGL path. This
   is a deliberate deviation to be revisited for production (ANGLE/WebRender
   reliability); patching mozangle or building on Windows (path B) are the
   options.

Tooling used: `cargo-xwin 0.24.2`, mingw not needed for MSVC, Rust `1.99.1`,
VS2022 CRT/SDK via `--xwin-version 17`, `rust-lld` symlinked as `lld-link`
(LLD 23.1.1), Clang 18.1.3.

## Notable findings

- Servo 0.8.0 publishes the full embedding stack to crates.io; the plan's
  "pin an exact git rev" can be replaced by `servo = "=0.8.0"` plus the
  servoshell-matched windowing versions.
- The first full build (SpiderMonkey included) took roughly 10 minutes on 16
  cores in WSL; an incremental rebuild of the app took under 3 minutes. `m4` and
  `lld` were not required.
- `winit::window::Window` is not `Clone`, so async callbacks (JS results) must
  wake the event loop through an `EventLoopProxy` and request a redraw there.
- `EguiGlow::run` takes `FnMut`, so per-frame blit closures must be created
  *inside* the UI closure (they are not `Clone`).
- The spike uses minimal physical-key (`code`) mapping; M1's `keymap.rs` will own
  a complete winit → `keyboard-types` conversion.

## Remaining M0 work

1. Run on native Linux and native Windows; confirm:
   - both panes paint independently and stay live after resize,
   - the status bar shows a JSON probe result for each pane,
   - clicks focus a pane and scroll/keys reach it.
2. Decide whether to keep the generated-binary workarounds or replace them:
   install Clang ≥ 19 (removes the CRT header patch) and revisit `no-wgl`/ANGLE
   for Windows rendering quality (requires a mozangle fix or path B).
3. Measure 2- and 4-pane performance on both targets.
