#!/usr/bin/env bash
# Which DLLs (and functions) each real-program test calls (#399).
#
# The real-program tests are the eight pre-release checks (#893, `make
# test-release`: firefox_start, firefox32_start, firefox_setup, vlc_play,
# libreoffice_setup, notepadpp_unicode, dotnet_winforms, dotnet_ilspy);
# this is a by-hand tool to refresh their rows of tests/real-test-dlls.tsv.
#
# Runs every #[ignore] test of tests/*.rs on its own with OTW_TRACE_API=1
# (the CPU loop logs each call into the subsystem as `api DLL!Name ...`,
# COM methods and GetProcAddress thunks resolved to their DLL) and keeps,
# per test, how often each DLL!Name was called. The trace is counted in a
# pipe, never written out whole (Firefox makes millions of calls).
#
# usage: scripts/test-dlls.sh [OUT_DIR] [FILTER]
#   OUT_DIR (default target/test-dlls): one `<test-file>__<test>.calls`
#   per test ("count DLL!Name" lines) and summary.tsv
#   (test, status, seconds, dll, calls, functions);
#   `scripts/module-deps.py --test-dlls OUT_DIR` maps the calls to crates.
#   At the end the traced tests' rows of tests/real-test-dlls.tsv (which
#   scripts/affected-tests.py reads to pick the real-program tests a
#   change can affect, #406) are replaced with what they called now.
#   FILTER: only test files whose name contains it.
# Env: TEST_TIMEOUT (default 15m), JOBS (default 3). GNU xargs and awk
# (mini2; not the Mac's BSD ones). Like verify.sh it
# needs binaries/apps and the OTW_FIREFOX_* / OTW_VLC_SETUP variables.
# Pass/fail does not matter here (the trace slows the programs down); a
# test that timed out still lists the calls it made.
set -uo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT=${1:-$ROOT/target/test-dlls}
FILTER=${2:-}
mkdir -p "$OUT"
cd "$ROOT"
scripts/cargo.sh test --no-run --message-format=json 2>/dev/null | python3 -c '
import sys, json
for l in sys.stdin:
    try: m = json.loads(l)
    except ValueError: continue
    if m.get("reason") == "compiler-artifact" and m.get("profile", {}).get("test") and m.get("executable"):
        print(m["target"]["src_path"] + "\t" + m["executable"])
' > "$OUT/bins"
: > "$OUT/jobs"
while IFS="$(printf '\t')" read -r src exe; do
  case "$src" in */tests/*) ;; *) continue;; esac
  base=$(basename "$src" .rs)
  [ -n "$FILTER" ] && case "$base" in *"$FILTER"*) ;; *) continue;; esac
  "$exe" --ignored --list 2>/dev/null | sed -n 's/: test$//p' | while read -r t; do
    printf '%s\t%s\t%s\n' "$base" "$exe" "$t" >> "$OUT/jobs"
  done
done < "$OUT/bins"
run_one() {
  base=$1 exe=$2 t=$3
  key="${base}__${t//::/_}"
  start=$(date +%s)
  OTW_TRACE_API=1 timeout "${TEST_TIMEOUT:-15m}" "$exe" --ignored --exact "$t" --nocapture --test-threads=1 2>&1 \
    | awk '/^api [^ ]*!/ { c[$2]++ } /^test result: / { r = ($3 == "ok.") ? "ok" : "FAILED" } /skipping/ { s = 1 }
           END { for (k in c) print c[k], k; print (s ? "SKIPPED" : (r ? r : "TIMEOUT")) > "/dev/stderr" }' \
    > "$OUT/$key.calls" 2> "$OUT/$key.status"
  echo "$base $t $(cat "$OUT/$key.status") $(( $(date +%s) - start ))s" >&2
  echo "$(( $(date +%s) - start ))" > "$OUT/$key.seconds"
}
export -f run_one
export OUT
# Longest (Firefox, VLC, LibreOffice's installer) first.
sort -t"$(printf '\t')" -k1,1 "$OUT/jobs" | awk -F'\t' '{ p = ($1 ~ /firefox|vlc|libreoffice/) ? 0 : 1; print p "\t" $0 }' \
  | sort -s -n -k1,1 | cut -f2- \
  | xargs -d '\n' -P "${JOBS:-3}" -n 1 bash -c 'IFS="$(printf "\t")" read -r b e t <<< "$0"; run_one "$b" "$e" "$t"'
# summary.tsv: per test and DLL, the calls and distinct functions.
for f in "$OUT"/*.calls; do
  key=$(basename "$f" .calls)
  awk -v key="$key" -v st="$(cat "$OUT/$key.status" 2>/dev/null)" -v sec="$(cat "$OUT/$key.seconds" 2>/dev/null)" '
    { split($2, a, "!"); d = tolower(a[1]); calls[d] += $1; fns[d]++; any = 1 }
    END { if (!any) print key "\t" st "\t" sec "\t-\t0\t0"; for (d in calls) print key "\t" st "\t" sec "\t" d "\t" calls[d] "\t" fns[d] }' "$f"
done | sort > "$OUT/summary.tsv"
# Tests that run the otw-vm binary send its stderr (and so the trace) to
# a log of their own in target/tmp: counted the same way, as log__NAME.
for log in "$ROOT"/target/tmp/*.log; do
  [ -f "$log" ] || continue
  awk '/^api [^ ]*!/ { c[$2]++ } END { for (k in c) print c[k], k }' "$log" > "$OUT/log__$(basename "$log" .log).calls"
done
echo "summary: $OUT/summary.tsv ($(cut -f1 "$OUT/summary.tsv" | sort -u | wc -l) tests)"
# The committed table (#406): the traced tests' rows, the others kept.
python3 -I scripts/affected-tests.py --update-table "$OUT"
