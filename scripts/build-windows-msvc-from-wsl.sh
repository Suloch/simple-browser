#!/usr/bin/env bash
# Cross-compile the native Windows (x86_64-pc-windows-msvc) binary from WSL.
#
# This is M0 "path A". It uses cargo-xwin, which downloads the MSVC CRT/Windows
# SDK from Microsoft. Details and known caveats are in specs/m0-findings.md.
#
# Prerequisites (one-time):
#   rustup target add x86_64-pc-windows-msvc
#   cargo install cargo-xwin --locked
#
# LLVM: clang/llvm-ar/llvm-rc/llvm-lib and a link-mode LLD must be reachable.
# The script creates thin shims in $SHIM_DIR for the tools that Ubuntu names
# with version suffixes. rust-lld (shipped with Rust) is used as lld-link when a
# standalone lld-link is not installed.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
XWIN_VERSION="${XWIN_VERSION:-17}"
SHIM_DIR="${SHIM_DIR:-$HOME/.local/bin}"
XWIN_CACHE="${XWIN_CACHE_DIR:-$HOME/.cache/cargo-xwin}"

mkdir -p "$SHIM_DIR"
export PATH="$SHIM_DIR:$PATH"

# --- LLVM tool shims -------------------------------------------------------
shim() {
    local name="$1"; shift
    if command -v "$name" >/dev/null 2>&1; then
        return 0
    fi
    local candidate
    for candidate in "$@"; do
        if command -v "$candidate" >/dev/null 2>&1; then
            ln -sf "$(command -v "$candidate")" "$SHIM_DIR/$name"
            return 0
        fi
    done
    echo "error: could not find $name (tried: $*)" >&2
    return 1
}

shim clang-cl clang-cl clang-18 clang
shim llvm-ar llvm-ar llvm-ar-18 llvm-ar-19 llvm-ar-20
shim llvm-ranlib llvm-ranlib llvm-ranlib-18 llvm-ranlib-19 llvm-ranlib-20
shim llvm-rc llvm-rc llvm-rc-18 llvm-rc-19 llvm-rc-20
shim llvm-lib llvm-lib llvm-lib-18 llvm-lib-19 llvm-lib-20
shim llvm-dlltool llvm-dlltool llvm-dlltool-18 llvm-dlltool-19 llvm-dlltool-20

if ! command -v lld-link >/dev/null 2>&1; then
    host="$(rustc -vV | sed -n 's/^host: //p')"
    rust_lld="$(rustc --print sysroot)/lib/rustlib/$host/bin/rust-lld"
    if [ ! -x "$rust_lld" ]; then
        echo "error: no lld-link on PATH and rust-lld not found at $rust_lld" >&2
        exit 1
    fi
    ln -sf "$rust_lld" "$SHIM_DIR/lld-link"
fi

# --- Rust target / cargo-xwin ---------------------------------------------
rustup target list --installed | grep -qx x86_64-pc-windows-msvc \
    || rustup target add x86_64-pc-windows-msvc

if ! command -v cargo-xwin >/dev/null 2>&1; then
    echo "error: cargo-xwin missing; run: cargo install cargo-xwin --locked" >&2
    exit 1
fi

# --- Populate the xwin CRT/SDK --------------------------------------------
cargo xwin cache xwin --xwin-version "$XWIN_VERSION" --xwin-arch x86_64

# --- Local workarounds -----------------------------------------------------
# 1. The VS2022 CRT headers require Clang >= 19. Ubuntu 24.04 ships Clang 18,
#    which compiles fine for our dependency set once the assertion is disabled.
#    With Clang >= 19 this is unnecessary and the script leaves the header alone.
clang_major="$(clang -dumpversion | cut -d. -f1)"
yvals="$XWIN_CACHE/xwin/crt/include/yvals_core.h"
if [ "${clang_major:-0}" -lt 19 ] && [ -f "$yvals" ] \
    && grep -q '^#if __clang_major__ < 19$' "$yvals"; then
    sed -i 's/^#if __clang_major__ < 19$/#if 0 \/\/ simple-browser M0: allow clang < 19/' "$yvals"
fi

# 2. mozjs asks the linker for `Dbghelp.lib`; the SDK ships lowercase
#    `dbghelp.lib`. Windows is case-insensitive, Linux is not.
sdk_lib="$XWIN_CACHE/xwin/sdk/lib/um/x86_64"
if [ -f "$sdk_lib/dbghelp.lib" ]; then
    ln -sf "$sdk_lib/dbghelp.lib" "$sdk_lib/Dbghelp.lib"
fi

# --- Build -----------------------------------------------------------------
cd "$ROOT"
exec cargo xwin build --release --target x86_64-pc-windows-msvc \
    --xwin-version "$XWIN_VERSION" --xwin-arch x86_64 "$@"
