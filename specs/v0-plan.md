# simple-browser — Implementation Plan (v0)

Derived from [`v0.md`](./v0.md) (Draft · 2026-12-02).
Scope, behavior, and acceptance criteria are defined there; this file is the
**sequencing plan, technical checklist, and risk gates**.

Status legend: `[ ]` not started · `[~]` in progress · `[x]` done · `[!]` blocked

---

## 0. How to use this plan

- The spec is the source of truth for *what*. This plan is the source of truth for *when* and *how*.
- Work milestone by milestone. Each milestone has a **gate** (exit criterion); do not start the next one until the gate is green.
- Deviations from the spec discovered during implementation get recorded in §7 (Decisions) and, if behavioral, patched into `v0.md`.
- Every milestone ends with: `cargo fmt`, `cargo clippy`, `cargo test`, and a manual pass over its acceptance criteria.
- **WSL is the development environment only.** Editing, building, and automated tests happen there; the app is never run from WSL. Manual acceptance passes happen on the native Linux and native Windows targets (§2).

---

## 1. Ground rules

1. **Pin Servo to one exact git rev** (or release) in `Cargo.toml` before writing any integration code. Record the rev in the README. Never float on `main`.
2. **Version-match the windowing stack to servoshell** at that rev: `winit`, `egui`, `egui-winit`, `egui_glow`, `glow`. Mismatched `winit`/`raw-window-handle` versions are the most likely early build failure.
3. **All Servo calls live in `browser.rs` / `render.rs`.** Everything else (`layout`, `keymap`, `hints`, `commands`) stays Servo-free.
4. **Test-first for pure modules.** `layout.rs`, `keymap.rs`, `hints.rs`, `commands.rs` should be fully unit-tested without a display.
5. **Design for the spec's non-goals:** no config file (single `Config` struct), no session restore, no mouse layout manipulation.
6. **Runtime targets are native Linux and native Windows only.** WSL/WSLg is never a run target. The Linux build runs in WSL; the Windows build is cross-compiled from WSL if the M0 spike proves it feasible, otherwise built on Windows (see §2).

### Recommended structure decision (confirm before M1)

The spec puts the pure modules under `src/` in a single crate. Because `servo`
is a dependency of that crate, **every `cargo test` would rebuild/link Servo**,
making the "pure, fast unit tests" goal painful.

**Recommendation:** a small workspace:

```
crates/core/src/    layout.rs  keymap.rs  hints.rs  commands.rs  config.rs
src/                main.rs app.rs browser.rs render.rs ui.rs
resources/          start.html hints.js
```

`core` depends only on `std` (+ optionally `serde_json` types for hint payloads). The app crate depends on `core` + Servo.
Trade-off: one more `use` path; big win in test iteration speed and in keeping Servo out of the pure modules by construction.
If the user prefers to match §8.1 exactly, use a single crate and accept the test-build cost.

---

## 2. Environment & build targets

**Development happens in WSL. The app is never run from WSL/WSLg** — WSL is the
editing, building, and unit-testing environment only. Two native binaries are
produced:

| Target | Build path (decided in M0) | Runs / tested on |
|---|---|---|
| Native Linux x86_64 | In-WSL Rust toolchain (always) | Native Linux |
| Native Windows x86_64 | **(A)** cross-compiled from WSL if the M0 spike proves it feasible; otherwise **(B)** built on Windows with the native MSVC toolchain | Native Windows |

The Windows path is chosen in M0 by a **time-boxed cross-compilation spike**.
Path B is fully specified now as the guaranteed fallback, so the project never
blocks on cross-compilation research.

There is no supported WSL/WSLg run target and no acceptance testing there.

### 2.1 Linux build (from WSL)

- [ ] Rust toolchain per Servo's build docs at the pinned rev (`rust-toolchain.toml`).
- [ ] System deps: clang, cmake, pkg-config, python3, GStreamer if required by the rev, fontconfig.
- [ ] `scripts/build-linux.sh` → `cargo build --release`; build only, run the artifact on native Linux.

### 2.2 Windows path A — cross-compile from WSL (attempted in M0)

Time-box: 1–2 days. This is a spike, not a commitment.

**Result (M0):** feasible for `x86_64-pc-windows-msvc` via cargo-xwin; reproduce
with `scripts/build-windows-msvc-from-wsl.sh`. The GNU target is not viable.
See [`m0-findings.md`](./m0-findings.md) for the five workarounds.

- [ ] `rustup target add x86_64-pc-windows-msvc` and `x86_64-pc-windows-gnu`.
- [ ] MSVC target: install `cargo-xwin` (or otherwise supply the Windows SDK/CRT) so the target links from Linux; `cargo build --target x86_64-pc-windows-msvc`.
- [ ] GNU target: install `mingw-w64`; try `x86_64-pc-windows-gnu` (often the easier C/C++ story for SpiderMonkey).
- [ ] Build order: bare winit+egui skeleton first, then the `servo` dependency, then servoshell at the pinned rev.
- [ ] **Stop criteria** — fall back to path B at the first hard blocker:
      - SpiderMonkey/mozjs's build script requires a Windows host or host-only tooling;
      - Servo's build scripts ignore `--target` or target-specific `CC`/`CXX`/`AR`/linker settings;
      - the Windows SDK/CRT cannot be supplied from Linux for our dependency set;
      - it builds but the binary crashes or renders incorrectly on Windows.
- [ ] Record the attempted commands and exact failure point here; update D6.

### 2.3 Windows path B — native build on Windows (guaranteed fallback)

- [ ] On Windows: Rust MSVC toolchain (`x86_64-pc-windows-msvc`), Visual Studio Build Tools (C++ workload), Windows SDK, Python 3, CMake, and Servo's Windows prerequisites at the pinned rev.
- [ ] Checkout on a Windows drive (`C:\src\simple-browser`); build with `scripts\build-windows.ps1` → `cargo build --release`.
- [ ] The build runs **on Windows**. Driving it from WSL via `powershell.exe` is optional convenience only; it is not the build path.
- [ ] **Filesystem layout:** each build stays on its native filesystem. Windows sources on `C:\...` (visible in WSL as `/mnt/c/...`); Linux sources in the WSL filesystem (`~/...`). Cross-filesystem I/O is slow and trips toolchains. Build scripts take the checkout path as an argument.

### 2.4 Shared setup

- [x] Pin the same Servo version (`=0.8.0`, crates.io) and dependency versions for both targets.
- [ ] Clone Servo at the pinned rev and keep `ports/servoshell` open as the reference (v0.8.0 checkout used for M0).
- [ ] Read at the pinned rev: `ports/servoshell` — window setup, `WindowRenderingContext`, offscreen context creation, `PaintCallback` blit, delegates, `EventLoopWaker`, input forwarding. Note file/line pointers in this doc.
- [ ] Smoke test: build servoshell for Linux from WSL, and for Windows via path A or B (whichever M0 selects), at the pinned rev to confirm each toolchain works **before** writing our own code.

---

## 3. Milestone plan

Sizing: S ≈ a day, M ≈ a few days, L ≈ a week+. Estimates assume a working Servo build.

### M0 — Spike (L, highest risk) — **GO/NO-GO**

Goal: prove the architecture, not build product features. Code is edited in WSL and built for Linux there; the Windows build follows path A (the spike) or path B (§2). The spike is **executed on the native Linux and native Windows targets**, never from WSL.

**Status (2026-12-03):** implemented and building on Linux; runtime gate pending. See [`m0-findings.md`](./m0-findings.md).

- [x] Cargo project skeleton with pinned deps (Servo `=0.8.0` from crates.io; the planned Servo-less skeleton step was unnecessary).
- [x] Run the Windows cross-compilation spike (§2.2): **MSVC path works** via cargo-xwin + documented workarounds (116 MB `.exe`); GNU target is not viable. See [`m0-findings.md`](./m0-findings.md).
- [x] Stand up both build entry points: `scripts/build-linux.sh` and `scripts/build-windows-msvc-from-wsl.sh` produce binaries.
- [x] Add Servo: one OS window, two `WebView`s, each rendered into an egui rect via its own offscreen context and `PaintCallback`.
- [~] Two `WebView`s visible in two rects, both live — implemented; needs a native run.
- [~] One `evaluate_javascript` round trip returning a JSON string; callback delivered to the app — implemented; needs a native run.
- [~] Verify: resize both webviews, hide/show one, forward a key and a click to the focused webview, wheel scroll — implemented; needs a native run.
- [ ] Measure performance with 2 and 4 live panes on **both native targets** (Linux and Windows).

**Gate questions (must all be answered in writing here):**
1. Does the rev's embedding API support **one offscreen rendering context per WebView**? If not → adopt the shared-offscreen fallback (risk table §11) and re-plan `render.rs`.
2. How is a `WebView` created without it opening its own window (builder + delegate shapes)?
3. Input forwarding API and its coordinate space (`notify_input_event`).
4. JS callback timing/ordering and how to correlate results to a request.
5. How to get the GL framebuffer/texture and blit it inside `egui_glow`'s callback.
6. Platform differences between native Linux and native Windows in offscreen-target support, GL behavior, or hi-dpi handling.
7. Does the pinned rev's Servo/mozjs build system accept a Windows target from a Linux host (path A), or does it require a Windows build host (path B)?

**Gate:** two live pages on screen + JS result received, and a recorded decision on the Windows build path (A or B). If no-go and the fallback is also unworkable, stop and revisit the stack with the user.

---

### M1 — Shell, config, status bar, prompt, URL open, start page — (M)

Spec refs: §5, §6, §7.5, §7.7, §8.3. AC 1, 2 (except tab navigation).

**Status (2026-12-03):** implemented; Linux and Windows-MSVC release builds green; 21 unit tests pass. AC 1–2 still need a native run.

- [x] `config.rs`: `Config` struct with v0 defaults (`prefix = `` ` ``, status top, `hint_chars`, `scroll_step_px`, `start_page`, `search_url`, `min_pane_size`, empty `passthrough_sites`).
- [x] `app.rs`: `App` state, `ApplicationHandler` impl, tab/pane lifecycle, action dispatch.
- [x] `browser.rs`: Servo setup, `EventLoopWaker` → `WakerEvent` via `EventLoopProxy`; `spin_event_loop` on wake.
- [x] Delegate plumbing: title / URL / load-status → `Pane` → status bar.
- [x] `ui.rs`: top status bar (tab list, mode indicator, load indicator, truncated URL), command prompt, focus border.
- [x] Command mode: text entry in the status line; Backspace, `Ctrl-u`, Left/Right, Enter, Esc; `:`, `o`, `O`, `go` open it.
- [x] `commands.rs`: `Action` enum, prompt parser (`open`, `o`, `tabopen`, `t`, `split`, `vsplit`, `float`, `gfloat`, `quit`, `q`); URL normalization (`about:start`, scheme passthrough, dot/localhost → `https://`, else search URL). **Unit tests.**
- [x] Start page: `resources/start.html` via `include_str!`, loaded as a `data:text/html` URL (fallback path); status bar shows `about:start`.
- [x] Startup: CLI arg → that URL, else start page.
- [x] Introduce the `Tab` container now with one tiled leaf per tab (no splits yet) so `tabopen`/`O` really opens a tab; new tabs become active. Tab switching keys land in M4.

**Deviations for M1:** unmapped Normal-mode keys are forwarded to the page until M2 implements the swallow/passthrough rules; the `g` prefix has no timeout yet (M2); split/float prompt commands report "not implemented until M5/M6".

**Gate:** AC 1 and AC 2 manual pass (prompt, URL normalization, `O` creates a tab).

---

### M2 — Normal-mode navigation, Insert mode, passthrough — (M)

Spec refs: §5 (help overlay), §7.1, §7.3, §7.7. AC 3, 5, 5a, 14.

**Status (2026-12-03):** implemented; Linux and Windows-MSVC release builds green; 27 unit tests pass. AC 3/5/5a/14 still need a native run.

- [x] `keymap.rs` pure engine: `InputState` (`Mode`, `pending`, prompt, help, prefix previous), `KeyEvent → Action | Forward | Consumed`; app drives the 1 s sequence and 2 s prefix timers; prefix-twice → literal backtick.
- [x] Help overlays: `?` (Normal) and `` `? `` (Prefix) show page-navigation / window-management tables; both set Normal mode; `?`/`Esc` closes and other keys/mouse events are swallowed. **Unit-tested.**
- [x] Normal keymap: `j/k/h/l/d/u/gg/G` scroll (synthesized wheel at pane center; `window.scrollTo` via JS for `gg`/`G`), `H/L` history, `r` reload, `i` Insert, `gi` focus first editable.
- [x] Insert mode: forward everything except prefix/Esc; Esc → Normal + `document.activeElement.blur()`.
- [x] Auto-insert: on mouse press/release, query active-element editability via JS; enter Insert if editable. Page loads never auto-insert.
- [x] `passthrough_sites` matcher (exact host + `*.` wildcard) + `NORMAL·PASS` indicator. **Unit-tested.**
- [x] Click/wheel coordinate translation to pane-local; focusing a pane on click (raise floats deferred to M6).
- [x] Mode reset to Normal on focus/tab change; only forwarded key-downs receive key-ups.
- [x] **Pulled forward from M4:** prefix tab commands `c` (new tab, start page), `n`/`p` (wrap), `0`–`9` (go to tab), `&` (close tab; last tab exits), plus tab switching resets.

**Gate:** AC 3, AC 5, AC 5a, AC 14 manual pass; keymap unit tests green.

---

### M3 — Link hints: `f` — (M)

Spec refs: §7.4 (steps 1–7, `f` only). AC 4 (`f` part).

**Status (2026-12-03):** implemented; Linux and Windows-MSVC release builds green; 35 unit tests pass. AC 4 (`f`) still needs a native run. `target=_blank` activation still waits for M4 (new-window requests).

- [x] `resources/hints.js`: collect candidates (selector list), filter rendered+in-viewport, store in `window.__sbHints`, return JSON `{index, rect, kind, href?}`.
- [x] `hints.rs`: label generation (equal length, prefix-free), typed-prefix filtering, CSS-px → pane-logical mapping (hidpi/page zoom aware). **Unit tests.**
- [x] JS request/response correlation: request id + pane id; stale results dropped on navigation/focus/resize.
- [x] egui overlay for labels (no DOM mutation); matched-prefix highlighted.
- [~] Activation: editable → focus + Insert; everything else → `click()`. `target=_blank` → new tab follows with M4's new-window handling.
- [x] Cancellation: Esc/Backspace, single-match auto-activate, pane navigation/focus/resize, click/scroll, zero candidates → "no hints".

**Gate:** AC 4 (`f` part) manual pass; hints unit tests green.

---

### M4 — Tabs — (M)

Spec refs: §6, §7.2 (tabs), §7.7. AC 6, 10.

**Status (2026-12-03):** complete. Linux and Windows-MSVC release builds green;
36 unit tests pass. AC 6/10 still need a native run.

- [x] Tab lifecycle: `TabId`, Vec order, active tab index, remove-empty-tab, last-tab exit behavior.
- [x] Prefix keys `c`, `n`/`p`, `0–9`, `&` (pulled forward into M2).
- [x] Tab list rendering with active marker and title = focused pane title.
- [x] `target=_blank` / `window.open` via Servo's `request_create_new` → new active tab; `window.close` → close pane.
- [x] Hint variants `;t` / `;T` (links only, focused / background tab).

**Gate:** AC 6, AC 10 manual pass.

---

### M5 — Tiled splits, focus, zoom, resize — (L)

Spec refs: §6 (layout), §7.2 (tiled), §7.6 (tiled), §8.2. AC 4 (split variants), 7, 8, 9, 12.

**Status (2026-12-03):** implemented; Linux and Windows-MSVC release builds green; 47 unit tests pass. AC 4 (split part), 7, 8, 9, 12 still need a native run.

- [x] `layout.rs`: `Node` split/close (collapse into sibling)/compute_layout + invariants. **Unit tests.**
- [x] Split ops with `min_pane_size` refusal + status message.
- [x] Directional focus (adjacent, max perpendicular overlap, MRU tie-break→top/left), `o` cycle among tiled, no wrap.
- [x] Resize mode (nearest matching ancestor; 5% / 1% variants; clamped by min size).
- [x] Zoom (tiled only; unzoom-then-act for focus/split/resize; `[Z]` indicator).
- [x] Rendering: per-pane offscreen targets, blit in draw order, 1 px gaps + focused accent.
- [x] `webview.resize()` when sizes change; hide/show invisible panes (inactive tabs and zoom-hidden).
- [x] Prefix keys `%`, `"`, `h/j/k/l`, arrows, `o`, `x`, `z`, `r`; prompt `split`/`vsplit`.
- [x] Hint variants `F` (auto axis + both-fail → new tab), `;v`, `;s`.
- [x] Full-pane close semantics: collapse into sibling, MRU focus fallback, last-pane exits.

**Gate:** AC 4 (split part), 7, 8, 9, 12 manual pass; all layout tests green.

---

### M6 — Floating panes (tab + global) — (L)

Spec refs: §6, §7.2 (floating), §7.6 (floating). AC 4 (float variants), 11.

**Status (2026-12-03):** implemented; Linux and Windows-MSVC release builds green; 55 unit tests pass. AC 4 (float part) / 11 still need a native run.

- [x] `FloatingPane` normalized rects; tab list + global list; z-order (last = top); global drawn above tab floats.
- [x] `layout.rs` ops: float↔tile, tab↔global, raise on focus, `W` show/hide, window-resize scaling, min size + clamping. **Unit tests.**
- [x] UI: title strips, shadow, `◆` for global, distinct border.
- [x] Prefix keys `f`, `g`, `F`, `G`, `W`, `m`; Move mode (5% / 1% steps, clamped inside content area).
- [x] Focus repair: closing a global float referenced by other tabs; hiding the focused float; tab switch fallback; close-tab cleanup; global→tab moves repair all tabs.
- [x] Hint variants `;w`, `;g`.
- [x] Focus cycling `o` and directional focus across the combined floating layer; click hit-testing is topmost-first.

**Gate:** AC 4 (float part), AC 11 manual pass; float/focus-repair tests green.

---

### M7 — Hardening & verification — (M)

Spec refs: §11 (risks), AC 13.

**Status (2026-12-03):** hardening code is in; 55 unit tests pass. Native
acceptance/performance runs remain for the user.

- [x] HiDPI: update every pane's scale factor on `ScaleFactorChanged`, then relayout.
- [~] Edge-case sweep: implemented paths for closing a focused global float from any tab, closing a zoomed pane, tiny windows, min-size split refusal, zero/thousands of links, and resize-cancels-hints. Native no-panic verification pending.
- [x] Performance: invisible panes are hidden; WebView resizes are deferred to `draw` and coalesced to at most one per pane per frame.
- [ ] Sweep all AC 1–14 into a verification table (below) on **both native targets** (Linux and Windows).
- [x] `cargo clippy --release --all-targets` clean; build prerequisites + pinned versions documented in README.

**Gate:** AC 1–14 all checked on both native targets; no panics from the AC 13 list.

---

## 4. Cross-cutting technical notes

- **Single dispatch point.** `keymap` returns `Action`; `app.rs` dispatches every action (prefix keys, hints, prompt commands all funnel here). Keeps `browser.rs` dumb.
- **Coordinate spaces.** Track explicitly: CSS px (page) → pane logical px → window logical px → device px. All four appear (§7.4, §8.2); write conversion helpers in `hints.rs`/`ui.rs` with tests.
- **Async JS.** Every evaluation gets `{request_id, pane_id, kind}`; results ignored if pane changed/navigated/resized (§8.3).
- **Rendering order** (§8.2): tiled → tiled borders → tab floats → global floats (+title strips) → hints → status bar.
- **Event loop.** Wake → `spin_event_loop()` → drain delegate callbacks → maybe `request_redraw()`; redraw = paint visible panes + egui frame + present.
- **Input routing.** Browser decides before Servo sees it: `Forward` converts to a Servo `KeyboardEvent` on the focused webview; `Consumed` swallows, including matching key releases (§7.1).

---

## 5. Testing strategy

- **Unit (fast, no display):** `layout` (split/close/collapse, resize clamping, directional focus, float↔tile, tab↔global, zoom, focus repair), `keymap` (transitions, sequences/timeouts, prefix timeout, literal prefix, passthrough matching), `hints` (label generation, filtering, coordinate mapping, auto-axis choice + fallbacks), `commands` (parser, URL normalization).
- **Invariant tests:** generate random layout operation sequences and assert §6 invariants (unique pane placement, ratio bounds, focused pane exists) hold.
- **Manual AC checklist:** run after each milestone on the native targets (never WSL); final full pass on both in M7.
- **Fixed test page set** for hints/scrolling/web-compat (record URLs in README).

### AC verification table (fill in M7)

| AC | Covers | M | Linux | Windows |
|---|---|---|---|---|
| 1 | startup URL, top status bar | M1 | ☐ | ☐ |
| 2 | `o`/`O`/`go` | M1 | ☐ | ☐ |
| 3 | vim nav + history/reload | M2 | ☐ | ☐ |
| 4 | hints `f`/`F`/`;v ;s ;t ;T ;w ;g` | M3–M6 | ☐ | ☐ |
| 5 | Insert mode, `` ` ``, `gi` | M2 | ☐ | ☐ |
| 5a | passthrough sites | M2 | ☐ | ☐ |
| 6 | `target=_blank` → new tab | M4 | ☐ | ☐ |
| 7 | three live panes, focus moves | M5 | ☐ | ☐ |
| 8 | resize + window resize | M5 | ☐ | ☐ |
| 9 | zoom | M5 | ☐ | ☐ |
| 10 | tabs | M4 | ☐ | ☐ |
| 11 | floating panes | M6 | ☐ | ☐ |
| 12 | last pane exit | M5 | ☐ | ☐ |
| 13 | no-panic edge cases | M7 | ☐ | ☐ |
| 14 | `?` / `` `? `` help overlays | M2 | ☐ | ☐ |

---

## 6. Milestone dependency graph

```
M0 (go/no-go)
 └─▶ M1 ─▶ M2 ─▶ M3
              └─▶ M4 ──┐
                       ├─▶ M5 ─▶ M6 ─▶ M7
```

M3 and M4 can overlap once M2's key engine exists (`;t`/`;T` need both hints and tabs).

---

## 7. Decisions to confirm / record

| # | Decision | Default | When |
|---|---|---|---|
| D1 | Workspace split `crates/core` vs single crate | split (§1) | before M1 |
| D2 | Servo rev + dependency versions | match servoshell at chosen rev | M0 |
| D3 | Per-webview offscreen vs shared fallback | per-webview if supported | M0 gate |
| D4 | Start page: custom scheme vs `data:` URL | custom scheme if API allows; else `data:` | M1 |
| D5 | Test page set for compatibility checks | small fixed list | M3 |
| D6 | Windows build path | **Path A works for MSVC** (`cargo-xwin` + local workarounds; GNU not viable). Runtime on Windows still unverified; path B remains the fallback. Workarounds: vendored cbindgen, Clang-18 CRT header patch, `Dbghelp.lib` symlink, and no `no-wgl`/ANGLE yet. | M0 |

Record outcomes here as they are decided.

---

## 8. Definition of done (v0)

- [ ] All AC 1–14 pass manually on **both native targets**: native Linux and native Windows. (WSL is dev/build-only; the app is never run there.)
- [ ] All unit/invariant tests green; `clippy` clean.
- [ ] No panic in the AC 13 scenarios.
- [ ] README: pinned Servo rev, build prerequisites, keybinding quick reference.
- [ ] Spec/plan deviations reconciled (both files updated).
