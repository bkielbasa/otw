#!/usr/bin/env bash
# Run cargo with the host backend's build-time toolchain configured.
#
# Unicorn's bindings need libclang, and its CMake build uses cmake and ninja.
# When a Python environment with `libclang` (and optionally `cmake`/`ninja`)
# is available, use it; otherwise ensure_cmake_ninja provides portable copies
# from $OTW_TOOLCHAIN_DIR/bin. Callers can still override PATH, LIBCLANG_PATH,
# and BINDGEN_EXTRA_CLANG_ARGS themselves.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

# The unit tests run thousands of tests side by side in one process, many of
# them holding host files open: macOS's soft limit of 256 open files was
# reached, and a test's CreateFile failed with ERROR_GEN_FAILURE (EMFILE) or
# its DuplicateHandle of a file with ERROR_INVALID_HANDLE (dup failed), now
# one test, now another. Raised where the hard limit lets it.
if [[ "$(ulimit -Sn)" != unlimited && "$(ulimit -Sn)" -lt 8192 ]]; then
  ulimit -Sn 8192 2>/dev/null || ulimit -Sn "$(ulimit -Hn)" 2>/dev/null || true
fi
# shellcheck source=scripts/toolchain.sh
source "$ROOT/scripts/toolchain.sh"

# A previous build may have configured Unicorn's CMake with tools from a
# temporary Python environment. If that environment disappears, the cached
# CMAKE_MAKE_PROGRAM/CMAKE_COMMAND paths remain and CMake fails before it can
# regenerate them. Drop those stale build directories so cargo can reconfigure.
for cache in "$ROOT"/target/*/build/unicorn-engine-sys-*/out/build/CMakeCache.txt; do
  [[ -f "$cache" ]] || continue
  stale=0
  while IFS= read -r line; do
    case "$line" in
      CMAKE_MAKE_PROGRAM:FILEPATH=* | CMAKE_COMMAND:INTERNAL=*)
        tool="${line#*=}"
        [[ -x "$tool" ]] || stale=1
        ;;
    esac
  done < "$cache"
  if [[ "$stale" -eq 1 ]]; then
    rm -rf "$(dirname "$(dirname "$(dirname "$cache")")")"
  fi
done

python=""
for candidate in "${OTW_PYTHON:-}" python3 /tmp/opencode/pyenv/bin/python; do
  if [[ -n "$candidate" ]] && command -v "$candidate" >/dev/null 2>&1 \
      && "$candidate" -c 'import clang.cindex' >/dev/null 2>&1; then
    python="$candidate"
    break
  fi
done

export BINDGEN_EXTRA_CLANG_ARGS="${BINDGEN_EXTRA_CLANG_ARGS:--I$ROOT/.cargo/clang-include}"

if [[ -n "$python" ]]; then
  python_bin="$(cd "$(dirname "$python")" && pwd)"
  case ":$PATH:" in
    *":$python_bin:"*) ;;
    *) export PATH="$python_bin:$PATH" ;;
  esac

  if [[ -z "${LIBCLANG_PATH:-}" ]]; then
    LIBCLANG_PATH="$("$python" -c 'import pathlib, clang.cindex; print(pathlib.Path(clang.cindex.__file__).parent / "native")')"
    export LIBCLANG_PATH
  fi
fi

ensure_cmake_ninja || true

# macOS ships LibreSSL at /usr/bin/openssl, which lacks Ed25519 genpkey for
# tests/update_release.rs; prefer Homebrew's keg-only OpenSSL 3 when installed.
if openssl version 2>/dev/null | grep -q '^LibreSSL'; then
  for ssl_bin in /opt/homebrew/opt/openssl@3/bin /usr/local/opt/openssl@3/bin; do
    if [[ -x "$ssl_bin/openssl" ]]; then
      otw_prepend_path "$ssl_bin"
      break
    fi
  done
fi

if [[ -z "${LIBCLANG_PATH:-}" ]]; then
  for clang_lib in \
    /opt/homebrew/opt/llvm/lib \
    /usr/local/opt/llvm/lib \
    /Library/Developer/CommandLineTools/usr/lib \
    /Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib; do
    if [[ -f "$clang_lib/libclang.dylib" || -f "$clang_lib/libclang.so" ]]; then
      export LIBCLANG_PATH="$clang_lib"
      break
    fi
  done
fi

# Every run reads OTW's own fonts (fonts/, what bare metal has), whatever
# the host is: mini2's nix shell names DejaVu and Liberation only in
# OTW_FONT_DIRS, and menus and dialogs laid out in those had their items in
# other places than on the Mac and bare metal (#389). A test that wants
# other fonts sets OTW_FONT_DIRS itself; OTW_HOST_FONT_DIRS=1 keeps the
# caller's.
if [[ "${OTW_HOST_FONT_DIRS:-}" != 1 ]]; then
  unset OTW_FONT_DIRS
fi

cd "$ROOT"
exec cargo "$@"
