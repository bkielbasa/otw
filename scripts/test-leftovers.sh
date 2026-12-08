#!/usr/bin/env bash
# Run the test suite with a temporary folder of its own and list what the
# tests left in it (#190). Every test removes the drives and folders it
# makes, pass or fail; anything still there afterwards is a leak.
#
# usage: scripts/test-leftovers.sh [cargo test arguments...]
# e.g.   scripts/test-leftovers.sh                 (the default suite)
#        scripts/test-leftovers.sh --lib           (the unit tests only)
#        scripts/test-leftovers.sh -- --ignored    (the real-program tests)
#
# Exits 1 if anything was left behind, with the test's exit code otherwise.
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CARGO="${CARGO:-$ROOT/scripts/cargo.sh}"

# Build first, with the usual TMPDIR: rustc and build scripts use it too.
"$CARGO" test --no-run "$@" || exit $?

scratch="$(mktemp -d "${TMPDIR:-/tmp}/otw-leftovers-XXXXXX")"
TMPDIR="$scratch" "$CARGO" test --no-fail-fast "$@"
status=$?

left="$(find "$scratch" -mindepth 1 -maxdepth 1 -printf '%f\n' | sort)"
if [[ -n "$left" ]]; then
  echo "the tests left $(wc -l <<<"$left") entries in $scratch:"
  sed 's/^/  /' <<<"$left"
  exit 1
fi
rmdir "$scratch"
echo "the tests left nothing behind"
exit "$status"
