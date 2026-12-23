#!/usr/bin/env bash
# Stress loop for threads held suspended on a CPU of their own (#1572):
# runs `otw-vm --run` of the suspend guests (SUSPEND.EXE, SUSPEND32.EXE,
# SUSPENDA.EXE with "spin", OTW_PARALLEL_THREADS=1, as tests/suspend_vm.rs
# does) PAR copies at once, RUNS times each, and prints how many crashed.
# A race on the runner's shared state shows here as glibc heap aborts or
# SIGSEGV in a few of 90 runs; it is not a test (it needs many runs).
# usage: scripts/stress-suspend-vm.sh [PAR] [RUNS]   (from the repo root)
#   GDB=1 runs each under gdb and keeps all threads' backtraces of a crash
#   in target/stress-suspend/crash-*.txt.
set -u
par=${1:-6}
runs=${2:-15}
out=target/stress-suspend
rm -rf "$out"; mkdir -p "$out"
scripts/cargo.sh build -p otw-vm --bin otw-vm 2>&1 | grep -E "^error" -A12 | head -40
exe=$PWD/target/debug/otw-vm
[ -x "$exe" ] || { echo "no otw-vm built"; exit 1; }
one() {
    local tag=$1 program=$2 drive=$out/drive-$1
    rm -rf "$drive"; mkdir -p "$drive/OTW"
    cp "binaries/guests/$program" "$drive/OTW/"
    local cmd=("$exe" --run "$drive/OTW/$program" --args spin)
    if [ "${GDB:-0}" = 1 ]; then
        OTW_DRIVE_C=$drive OTW_HOST_CLIPBOARD=0 OTW_PARALLEL_THREADS=1 \
            gdb -q -batch -ex run -ex 'info signal' -ex 'thread apply all bt 30' --args "${cmd[@]}" > "$out/$tag.txt" 2>&1
        if grep -qE "received signal SIG(ABRT|SEGV|BUS)" "$out/$tag.txt"; then
            mv "$out/$tag.txt" "$out/crash-$tag.txt"; echo "fail $tag"
        fi
    else
        OTW_DRIVE_C=$drive OTW_HOST_CLIPBOARD=0 OTW_PARALLEL_THREADS=1 \
            "${cmd[@]}" > "$out/$tag.txt" 2>&1
        local status=$?
        # (glibc's heap checks often abort a thread as the process
        # exits, its status still 0: their message counts too.)
        if [ $status -ne 0 ] || ! grep -q "guest exited with status 0x00000000 " "$out/$tag.txt" \
            || grep -q -E "tcache|corrupted|double free|free\(\)|malloc|Segmentation" "$out/$tag.txt"; then
            mv "$out/$tag.txt" "$out/crash-$tag.txt"; echo "fail $tag (status $status)"
        fi
    fi
    rm -rf "$drive"
}
for i in $(seq 1 "$par"); do
    (
        for j in $(seq 1 "$runs"); do
            for program in SUSPEND.EXE SUSPEND32.EXE SUSPENDA.EXE; do
                one "$i-$j-$program" "$program"
            done
        done
    ) &
done
wait
total=$((par * runs))
failed=$(ls "$out" | grep -c '^crash-' || true)
echo "failed: $failed of $((total * 3)) runs ($total rounds of the 3 programs)"
