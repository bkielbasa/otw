#!/usr/bin/env bash
# Build the App Center (apps/app-center) as Windows programs for OTW:
# apps/app-center/target/{x86_64,aarch64}-pc-windows-gnullvm/release/*.exe.
#
# ARCH defaults to the host architecture (x86_64 or aarch64). Uses
# scripts/toolchain.sh to locate or auto-fetch llvm-mingw unless --no-fetch
# or OTW_NO_FETCH=1 is set. Builds with an installed rustup target when
# present, or -Z build-std=std,panic_unwind when rust-src is installed
# (e.g. Homebrew Rust). Exits 2 when the toolchain is unavailable.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"

ARCH="${ARCH:-$(uname -m)}"
[[ "$ARCH" == arm64 ]] && ARCH=aarch64
case "$ARCH" in
  x86_64)
    TARGET=x86_64-pc-windows-gnullvm
    TRIPLE=x86_64-w64-mingw32
    TARGET_UPPER=X86_64_PC_WINDOWS_GNULLVM
    ;;
  aarch64)
    TARGET=aarch64-pc-windows-gnullvm
    TRIPLE=aarch64-w64-mingw32
    TARGET_UPPER=AARCH64_PC_WINDOWS_GNULLVM
    ;;
  *)
    echo "unsupported ARCH=$ARCH (expected x86_64 or aarch64)" >&2
    exit 1
    ;;
esac

while [[ $# -gt 0 ]]; do
  case "$1" in
    --fetch)
      OTW_NO_FETCH=0
      shift
      ;;
    --no-fetch)
      OTW_NO_FETCH=1
      shift
      ;;
    *)
      break
      ;;
  esac
done

if ! ensure_llvm_mingw || [[ ! -x "$MINGW/bin/${TRIPLE}-clang" ]]; then
  echo "no Windows llvm-mingw toolchain for $ARCH App Center" >&2
  exit 2
fi

extra_cargo_flags=()
if [[ -n "${CARGO_BUILD_FLAGS:-}" ]]; then
  read -ra extra_cargo_flags <<<"$CARGO_BUILD_FLAGS"
fi

target_underscores="${TARGET//-/_}"
export "CARGO_TARGET_${TARGET_UPPER}_LINKER=${TRIPLE}-clang"
export "CC_${target_underscores}=${TRIPLE}-clang"
export "AR_${target_underscores}=llvm-ar"
export WINDRES="${WINDRES:-${TRIPLE}-windres}"

sysroot="$(rustc --print sysroot)"
if [[ ! -d "$sysroot/lib/rustlib/$TARGET" ]] && command -v rustup >/dev/null 2>&1 && [[ "${OTW_NO_FETCH:-0}" != 1 ]]; then
  rustup target list --installed | grep -qx "$TARGET" || rustup target add "$TARGET" || true
fi

cd "$ROOT/apps/app-center"
if [[ -d "$sysroot/lib/rustlib/$TARGET" ]]; then
  cargo build --release --target "$TARGET" --bins ${extra_cargo_flags[@]+"${extra_cargo_flags[@]}"} "$@"
elif [[ -d "$sysroot/lib/rustlib/src/rust/library" ]]; then
  RUSTC_BOOTSTRAP=1 cargo build --release \
    -Z build-std=std,panic_unwind \
    --target "$TARGET" \
    --bins \
    ${extra_cargo_flags[@]+"${extra_cargo_flags[@]}"} "$@"
else
  echo "no Rust target $TARGET or rust-src for the App Center" >&2
  exit 2
fi

# Rust's unwinding (panics) uses llvm-mingw's libunwind.dll alongside the binaries.
cp "$MINGW/$TRIPLE/bin/libunwind.dll" "$ROOT/apps/app-center/target/$TARGET/release/"
ls "$ROOT/apps/app-center/target/$TARGET/release/"*.exe
