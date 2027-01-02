#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../../apps/zgx"
reason="Zeron Jcode uses native macOS APIs and synthetic local peers"
case "${1:-}" in
  rust)
    justrust check --local="$reason" --locked --all-targets
    exec justrust test --local="$reason" --locked --rerun --bin astra -- --skip desktop::acceptance ;;
  tests)
    exec justrust test --local="$reason" --locked --rerun --no-fail-fast --test '*' ;;
  ui)
    exec justrust test --local="$reason" --locked --rerun --bin astra desktop::acceptance -- --test-threads=2 ;;
  *) echo "usage: $0 rust | tests | ui" >&2; exit 2 ;;
esac
