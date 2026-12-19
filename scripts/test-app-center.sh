#!/usr/bin/env bash
# The App Center's tests (#1026). apps/app-center is a Cargo workspace of
# its own (it builds for Windows with its own lock file), so `cargo test`
# at the root, with or without --workspace, never runs them: they run
# here, from `make test`, CI and the per-batch check.
#
# usage: scripts/test-app-center.sh [cargo test arguments...]
# e.g.   scripts/test-app-center.sh --no-fail-fast -- --test-threads=4
#
# Offline: the tests that use the real CDN are #[ignore]d.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
exec cargo test --locked --manifest-path "$ROOT/apps/app-center/Cargo.toml" "$@"
