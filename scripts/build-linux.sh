#!/usr/bin/env bash
# Build the native Linux binary from the WSL dev environment.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

exec cargo build --release "$@"
