# Manual Acceptance Checklist (v0)

Run on **native Linux** and **native Windows**. WSL is the development/build
environment only; the app is never run there.

The Windows build is a console-subsystem app, so launching it also opens a
console window (useful for logs).

## Core

- [ ] With no arguments the start page appears (`about:start`, tab `0:…*`);
      a CLI URL opens directly.
- [ ] Prompt basics: `:`, `o example.com`, `O`, `go`, `:quit`;
      Backspace / `Ctrl-u` / Left / Right edit the prompt.
- [ ] `j`/`k` scroll by 60 px, `h`/`l` scroll horizontally, `d`/`u` scroll half
      a page, `gg`/`G` jump to top/bottom, `H`/`L` navigate history, `r`
      reloads.
- [ ] Type `g` alone: `g` appears in the status bar, then disappears after ~1 s
      without doing anything.
- [ ] Press `` ` ``: mode shows `PREFIX`; waiting ~2 s returns to `NORMAL`.
      `` ` `` again, then `` ` ``, sends a literal backtick to the page.
- [ ] `` `c `` opens a new tab on the start page and focuses it.
- [ ] `` `n `` / `` `p `` switch to the next/previous tab (wrapping);
      `` `0 ``–`` `9 `` jump to a tab by index; `` `& `` closes the current tab
      (closing the last tab exits).
- [ ] `?` opens the page-navigation help; `Esc` or `?` closes it; other keys do
      nothing while it is open. `` `? `` opens the window-management help.
- [ ] On a page with an input (e.g. DuckDuckGo), clicking the field switches to
      `INSERT`; typing reaches the page (including Space); `Esc` returns to
      `NORMAL` and blurs.
- [ ] `gi` focuses the first visible input and enters `INSERT` (message if none).
- [ ] `i` enters `INSERT`; `Esc` returns to `NORMAL`.
- [ ] Unmapped Normal keys are swallowed: `x` does nothing on the page, while
      `Esc` still reaches it.
- [ ] Mouse wheel scrolls the pane under the cursor; clicking focuses it.

## Hints

- [ ] `f` on the start page labels the links and inputs; typing a label follows
      the link (same tab) and the labels disappear.
- [ ] Typing a partial label filters the visible labels; Backspace widens the
      match again; Esc cancels.
- [ ] When only one label matches the typed prefix it activates immediately.
- [ ] Hinting an input focuses it and enters `INSERT`.
- [ ] `f` on a page with no interactive elements shows "no hints" for ~2 s.
- [ ] Clicking or scrolling while hints are shown cancels them.
- [ ] A `target=_blank` link opens in a new active tab (tab list grows and
      switches to it).
- [ ] `;t` labels links only; activating one opens it in a new active tab.
- [ ] `;T` labels links only; activating one opens a background tab — the
      current tab stays active, and the new tab appears in the tab list.
- [ ] A page calling `window.close` closes its tab (closing the last tab exits).

## Tiled panes

- [ ] `` `% `` splits the focused pane side by side; `` `" `` splits it stacked.
      `%` then `"` gives three live panes.
- [ ] `` `h/j/k/l `` (or arrows) moves focus to the adjacent pane; the accent
      border follows, and keys go only to the focused pane; no wrap at edges.
- [ ] `` `o `` cycles pane focus; `` `x `` closes the focused pane and its
      sibling expands into the space; closing the last pane exits.
- [ ] `` `z `` zooms the focused pane (`[Z]` in the status bar); directional
      focus, split and resize unzoom first.
- [ ] `` `r `` enters `RESIZE`; `h/l/j/k` move the nearest matching border by
      5%, `H/L/J/K` by 1%; Esc/Enter returns to `NORMAL`. Panes re-render at the
      new size, and the ratios survive a window resize.
- [ ] `F` hints links and opens the chosen link in a new split along the pane's
      longer side (falls back to the other axis, then to a new tab).
      `;v`/`;s` force a side-by-side/stacked split.
- [ ] `:split <url>` and `:vsplit <url>` load the URL in a new stacked/side-by-
      side pane.
- [ ] Splitting a pane that is too small shows a refusal message.

## Floating panes

- [ ] `` `f `` creates a centered tab floating pane with a title strip; it
      disappears when switching tabs. `` `g `` creates a global floating pane
      that stays visible on every tab and shows `◆` with a distinct border.
- [ ] `` `F `` floats the focused tiled pane; again re-tiles it by splitting the
      MRU tiled pane. `` `G `` moves a float between tab and global.
- [ ] `` `W `` hides/shows all floats; if a float was focused, focus falls back
      to the MRU tiled pane. Creating a float re-shows the layer.
- [ ] `` `m `` Move mode moves a float by 5% (`H/J/K/L` 1%), clamped inside the
      content area; Resize mode adjusts floating width/height.
- [ ] Clicking overlapping floats targets the topmost one and raises it.
- [ ] `;w`/`;g` hint links into a new tab/global floating pane.
- [ ] Closing a global float that another tab had focused repairs that tab's
      focus (and removes tabs left without their own panes).

## Passthrough sites

Add a host to `passthrough_sites` in `src/config.rs` (e.g. `&["example.com"]`),
rebuild, visit it, and check that the status shows `NORMAL·PASS` and unmapped
keys reach the page.
