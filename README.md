# simple-browser

A keyboard-driven web browser with a tmux-style pane and tab manager, built on
[Servo](https://servo.org/) for the web engine, [winit](https://github.com/rust-windowing/winit)
for windowing and input, and [egui](https://github.com/emilk/egui) for the UI chrome.

Every page runs in a **pane**. Panes tile inside **tabs**, can be split, zoomed,
resized, and popped out as **tab-local** or **global floating panes**. Vim keys
navigate pages; a backtick (`` ` ``) prefix drives window management.

**Status:** v0 is feature-complete. Linux and Windows-MSVC builds are green,
55 unit tests pass and Clippy is clean. The remaining work is the manual
acceptance pass (AC 1–14) on native Linux and Windows.

> WSL is the development and build environment only. The app is never run from
> WSL/WSLg; it runs as a native Linux or native Windows binary.

## Features

- One Servo `WebView` per pane, each rendered into its own offscreen framebuffer
  and composited through egui.
- Vim-style page navigation: `j/k/h/l`, `d/u`, `gg/G`, history, reload.
- Insert mode, auto-insert when clicking an editable element, `gi`, Esc-blur.
- Link hints (`f`) with filtering and single-match activation; link hints into
  new tabs (`;t`/`;T`), splits (`F`/`;v`/`;s`) and floating panes (`;w`/`;g`).
- Tabs: new/close/next/previous/go-to-index.
- Tiled splits with directional focus, cycling, zoom, and keyboard resize.
- Tab-local and global floating panes with normalized geometry, z-order,
  title strips, float↔tile and tab↔global conversion, Move mode, hide/show.
- Focus repair when panes/tabs/global floats close, including cross-tab cases.
- Top status bar with tab list, mode, load indicator, URL, pending keys and `[Z]`.
- Command prompt with URL normalization and search fallback.
- Built-in start page (`about:start`), passthrough-site support.
- Cross-compilation of a native Windows executable from WSL.

## Requirements

### Common

- Rust **1.99.1** (the version Servo's own toolchain file pins; newer/older
  compilers may work but are untested).
- A C/C++ toolchain: `clang`/`clang++`, `cmake`, `pkg-config`, Python 3, `make`.
- Linux build dependencies for Servo and the windowing stack: OpenGL/EGL,
  X11/XCB, Wayland and xkbcommon development packages.
- Patience and disk space: the first build compiles SpiderMonkey and takes
  roughly 10 minutes on 16 cores (longer on smaller machines).

### Windows cross-build from WSL

- `rustup target add x86_64-pc-windows-msvc`
- [`cargo-xwin`](https://github.com/rust-cross/cargo-xwin) (`cargo install cargo-xwin --locked`)
- LLVM/Clang tools on `PATH` (`clang`, `llvm-ar`, `llvm-rc`, `llvm-lib`,
  `llvm-dlltool`); the build script creates versioned shims automatically and
  uses Rust's bundled `lld-link` if no standalone one is installed.
- No Visual Studio installation is needed on the Linux side; cargo-xwin fetches
  the MSVC CRT and Windows SDK.

### Native Windows build (fallback)

- Rust MSVC toolchain, Visual Studio Build Tools (C++ workload), Windows SDK,
  Python 3, CMake and Servo's Windows prerequisites.

## Build

### Linux (native, from WSL)

```sh
./scripts/build-linux.sh
# -> target/release/simple-browser
```

### Windows (cross-compile from WSL)

```sh
rustup target add x86_64-pc-windows-msvc
cargo install cargo-xwin --locked
./scripts/build-windows-msvc-from-wsl.sh
# -> target/x86_64-pc-windows-msvc/release/simple-browser.exe
```

The Windows binary is a console-subsystem app; launching it also opens a
console window for logs.

### Windows (build on Windows)

Build on a Windows-side checkout with the MSVC toolchain:

```powershell
cargo build --release
```

The cross-compile workarounds (vendored cbindgen patch, CRT/Clang compatibility,
`Dbghelp.lib` case shim, and the `no-wgl`/ANGLE deviation) are documented in
[`specs/m0-findings.md`](specs/m0-findings.md). Servo's GNU Windows target is
not viable; use MSVC.

### Pinned versions

| Component | Version |
|---|---|
| Servo (`servo` crate) | `=0.8.0` (crates.io) |
| winit | `0.30.13` |
| egui / egui-winit / egui_glow | `0.34.3` |
| glow | `0.17.0` |
| Rust | `1.99.1` |
| cargo-xwin | `0.24.2` |

## Run

On a **native Linux or native Windows** machine:

```sh
cargo run --release
```

Pass a URL to open it at startup:

```sh
cargo run --release -- https://servo.org
```

With no argument, the bundled start page opens.

## Keyboard reference

### Normal mode (page navigation)

| Key | Action |
|---|---|
| `j` / `k` / `h` / `l` | Scroll down / up / left / right |
| `d` / `u` | Half page down / up |
| `gg` / `G` | Scroll to top / bottom |
| `f` | Link hints (follow) |
| `F` | Hint: open link in a new split (auto axis) |
| `;t` / `;T` | Hint: open link in a new focused / background tab |
| `;v` / `;s` | Hint: open link in a side-by-side / stacked split |
| `;w` / `;g` | Hint: open link in a tab / global floating pane |
| `gi` | Focus first visible editable element, Insert mode |
| `H` / `L` | History back / forward |
| `r` | Reload |
| `o` / `O` | Command prompt: `open` / `tabopen` |
| `go` | Command prompt: edit the current URL |
| `i` | Insert mode |
| `:` | Command prompt |
| `?` | Page-navigation help |
| `Esc` | Forward to the page (also clears pending keys) |

### Prefix mode (`` ` `` then key)

| Key | Action |
|---|---|
| `c` / `n` / `p` / `0–9` / `&` | New tab / next / previous / go to index / close tab |
| `%` / `"` | Split side by side / stacked |
| `h` `j` `k` `l` (or arrows) | Focus pane left / down / up / right |
| `o` | Cycle pane focus (tiled → tab floats → global floats) |
| `x` | Close focused pane |
| `z` | Toggle zoom |
| `r` | Resize mode (`h/l/j/k` 5%, `H/L/J/K` 1%; Esc/Enter exits) |
| `f` / `g` | New tab floating / global floating pane |
| `F` | Float focused tiled pane / re-tile a floating pane |
| `G` | Move a floating pane between tab and global |
| `W` | Show/hide all floating panes |
| `m` | Move mode for a floating pane (`h/j/k/l` 5%, `H/L/J/K` 1%) |
| `?` | Window-management help |
| `` ` `` | Send a literal backtick to the page |

### Command prompt

| Command | Effect |
|---|---|
| `open <url>` / `o` | Load in the focused pane (no URL → start page) |
| `tabopen <url>` / `t` | Open in a new tab |
| `split <url>` / `vsplit <url>` | Load in a stacked / side-by-side split |
| `float <url>` / `gfloat <url>` | Load in a tab / global floating pane |
| `quit` / `q` | Exit |

## Tests and quality checks

```sh
cargo test --release
cargo clippy --release --all-targets
```

The plan's native acceptance checklist is in
[`specs/acceptance-checklist.md`](specs/acceptance-checklist.md).

## Project layout

```
src/
  main.rs       entry point / CLI argument
  app.rs        application state, winit handler, tabs/panes/focus, action dispatch
  layout.rs     pure tiled/floating layout model and geometry (unit-tested)
  keymap.rs     pure modal key state machine (unit-tested)
  commands.rs   actions, command-line parser, URL normalization (unit-tested)
  hints.rs      hint label generation/filtering/mapping (unit-tested)
  browser.rs    Servo setup, WebViews, delegates, input forwarding, JS helpers
  render.rs     window/offscreen GL contexts, egui frame, pane blitting
  ui.rs         status bar, command prompt, help, hints, floating chrome
resources/      start.html, hints.js
scripts/        Linux and Windows cross-build scripts
specs/          product spec, implementation plan, M0 findings, acceptance checklist
vendor/cbindgen locally patched cbindgen used by the Windows cross-build
```

## Known limitations (v0, per spec)

- No config file; tunables live in `src/config.rs`.
- No session persistence, multiple OS windows, bookmarks/history UI, downloads
  UI, password manager or devtools.
- No mouse-driven layout (drag to resize/move).
- Page hints ignore cross-origin iframe contents.
- Servo web-compatibility gaps may affect some pages.
- The Windows build uses Servo's WGL path (the `no-wgl`/ANGLE path is blocked by
  mozangle's Windows-host build assumptions); Windows runtime verification is
  still pending.

## Documentation

- Product spec: [`specs/v0.md`](specs/v0.md)
- Implementation plan: [`specs/v0-plan.md`](specs/v0-plan.md)
- M0 spike findings and cross-compile notes: [`specs/m0-findings.md`](specs/m0-findings.md)
- Manual acceptance checklist: [`specs/acceptance-checklist.md`](specs/acceptance-checklist.md)
