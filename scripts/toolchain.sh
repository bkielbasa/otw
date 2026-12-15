#!/usr/bin/env bash
# Shared host-toolchain helpers for macOS (Darwin), Linux and Git Bash on
# Windows:
#   ensure_llvm_mingw   locates or downloads mstorsjo/llvm-mingw into
#                       $OTW_TOOLCHAIN_DIR and exports MINGW and PATH.
#   ensure_cmake_ninja  locates or downloads portable CMake and Ninja into
#                       $OTW_TOOLCHAIN_DIR/bin and exports PATH.
#
# Set OTW_LLVM_MINGW to use a specific llvm-mingw checkout, OTW_TOOLCHAIN_DIR
# to relocate the cache (default ~/.local/share/otw-toolchain), or
# OTW_NO_FETCH=1 to forbid network downloads (returns 2 when missing).
# OTW_LLVM_MINGW_URL fetches llvm-mingw from that URL (a .zip or .tar.xz)
# instead of the latest release.

OTW_TOOLCHAIN_DIR="${OTW_TOOLCHAIN_DIR:-$HOME/.local/share/otw-toolchain}"

otw_prepend_path() {
  local dir="$1"
  [[ -d "$dir" ]] || return 0
  case ":$PATH:" in
    *":$dir:"*) ;;
    *) export PATH="$dir:$PATH" ;;
  esac
}

# otw_unzip ZIP DIR: extract ZIP into DIR with whatever the host has. Git
# for Windows ships no unzip (#331): there Windows' own tar.exe (bsdtar,
# which reads zips) does it, else Python's zipfile.
otw_unzip() {
  local zip="$1" dir="$2" tar_exe=""
  if command -v unzip >/dev/null 2>&1; then
    unzip -q -o "$zip" -d "$dir"
    return
  fi
  if [[ -n "${SYSTEMROOT:-}" ]]; then
    tar_exe="$(cygpath -u "$SYSTEMROOT" 2>/dev/null || printf '%s' "$SYSTEMROOT")/System32/tar.exe"
  fi
  if [[ -n "$tar_exe" && -f "$tar_exe" ]]; then
    "$tar_exe" -xf "$zip" -C "$dir"
    return
  fi
  local py
  for py in python3 python; do
    if command -v "$py" >/dev/null 2>&1 && "$py" -c 'import zipfile' >/dev/null 2>&1; then
      "$py" -I -c 'import sys, zipfile; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])' "$zip" "$dir"
      return
    fi
  done
  echo "no unzip, tar.exe or Python to extract $zip" >&2
  return 2
}

find_llvm_mingw() {
  if [[ -n "${OTW_LLVM_MINGW:-}" ]]; then
    printf '%s\n' "$OTW_LLVM_MINGW"
    return 0
  fi
  local found="" candidate
  for candidate in "$OTW_TOOLCHAIN_DIR"/llvm-mingw-*; do
    if [[ -d "$candidate" ]]; then
      found="$candidate"
    fi
  done
  if [[ -n "$found" ]]; then
    printf '%s\n' "$found"
  fi
}

llvm_mingw_asset_suffix() {
  local os arch
  os="$(uname -s)"
  arch="$(uname -m)"
  case "$os:$arch" in
    Darwin:*)
      printf '%s\n' "ucrt-macos-universal.tar.xz"
      ;;
    Linux:aarch64 | Linux:arm64)
      printf '%s\n' "ucrt-ubuntu-22.04-aarch64.tar.xz"
      ;;
    Linux:x86_64)
      printf '%s\n' "ucrt-ubuntu-22.04-x86_64.tar.xz"
      ;;
    MINGW*:aarch64 | MSYS*:aarch64 | CYGWIN*:aarch64 | MINGW*:arm64 | MSYS*:arm64)
      # Git Bash on Windows: llvm-mingw's Windows builds come as zips.
      printf '%s\n' "ucrt-aarch64.zip"
      ;;
    MINGW*:* | MSYS*:* | CYGWIN*:*)
      printf '%s\n' "ucrt-x86_64.zip"
      ;;
    *)
      echo "unsupported host $os/$arch for llvm-mingw auto-fetch" >&2
      return 2
      ;;
  esac
}

otw_llvm_mingw_complete() {
  [[ -n "$1" && -x "$1/bin/aarch64-w64-mingw32-clang" && -x "$1/bin/x86_64-w64-mingw32-clang" ]]
}

# otw_fetch_llvm_mingw URL: download and unpack llvm-mingw into
# $OTW_TOOLCHAIN_DIR, one process at a time. Several builds may ask at once
# (the ARM64 guests' and the App Center's, from tests running in parallel):
# they used to download into the same file and unpack over each other,
# which Windows refuses ("Can't unlink already-existing object", #331).
# The first takes a lock and unpacks into a hidden folder of its own, then
# moves the result into place; the others wait for the lock and find it
# there.
#
# The lock is a file created by bash itself with noclobber (O_CREAT|O_EXCL,
# atomic on Linux, macOS and Git Bash), not `mkdir`: uutils' mkdir, the
# default coreutils from Ubuntu 25.10 on, looks first and then creates, and
# takes "it exists" from the create as success, so two processes racing to
# make the same directory can both succeed (#430: 83 of 500 rounds of four
# racing `mkdir`s had two or more winners on Ubuntu 26.04).
otw_take_lock() {
  (set -C && : >"$1") 2>/dev/null
}

otw_fetch_llvm_mingw() {
  local url="$1" lock="$OTW_TOOLCHAIN_DIR/.fetch.lock" waited=0 status=0
  mkdir -p "$OTW_TOOLCHAIN_DIR"
  until otw_take_lock "$lock"; do
    if ((waited >= ${OTW_FETCH_WAIT:-1800})); then
      echo "taking over $lock, held for ${waited}s" >&2
      # (An older version's lock was a directory.)
      rm -rf "$lock"
      otw_take_lock "$lock" || true
      break
    fi
    sleep 1
    waited=$((waited + 1))
  done
  if ! otw_llvm_mingw_complete "$(find_llvm_mingw)"; then
    otw_unpack_llvm_mingw "$url" || status=2
  fi
  rm -f "$lock"
  return "$status"
}

otw_unpack_llvm_mingw() {
  local url="$1" staging extracted name
  staging="$(mktemp -d "$OTW_TOOLCHAIN_DIR/.fetch.XXXXXX")" || return 2
  echo "==> fetching $url" >&2
  if [[ "$url" == *.zip ]]; then
    curl -fL -o "$staging/llvm-mingw.zip" "$url" &&
      otw_unzip "$staging/llvm-mingw.zip" "$staging" &&
      rm -f "$staging/llvm-mingw.zip" || { rm -rf "$staging"; return 2; }
  else
    curl -fL "$url" | tar -xJ -C "$staging" || { rm -rf "$staging"; return 2; }
  fi
  for extracted in "$staging"/llvm-mingw-*; do
    [[ -d "$extracted" ]] || continue
    name="${extracted##*/}"
    # An incomplete one left by an older, unlocked fetch makes way.
    rm -rf "${OTW_TOOLCHAIN_DIR:?}/$name"
    mv "$extracted" "$OTW_TOOLCHAIN_DIR/$name" || { rm -rf "$staging"; return 2; }
  done
  rm -rf "$staging"
}

ensure_llvm_mingw() {
  MINGW="$(find_llvm_mingw)"
  if ! otw_llvm_mingw_complete "$MINGW"; then
    if [[ "${OTW_NO_FETCH:-0}" == 1 ]]; then
      echo "llvm-mingw not found in $OTW_TOOLCHAIN_DIR (unset OTW_NO_FETCH to download it)" >&2
      return 2
    fi
    local suffix api_json="" url="${OTW_LLVM_MINGW_URL:-}" fallback_tag
    suffix="$(llvm_mingw_asset_suffix)" || return 2
    [[ -n "$url" ]] || api_json="$(curl -fsSL https://api.github.com/repos/mstorsjo/llvm-mingw/releases/latest 2>/dev/null || true)"
    if [[ -n "$api_json" ]]; then
      url="$(printf '%s\n' "$api_json" |
        grep -o "\"browser_download_url\": *\"[^\"]*${suffix}\"" |
        head -n 1 |
        sed 's/.*"browser_download_url": *"//;s/"$//' || true)"
    fi
    if [[ -z "$url" ]]; then
      fallback_tag="${OTW_LLVM_MINGW_TAG:-20261202}"
      url="https://github.com/mstorsjo/llvm-mingw/releases/download/${fallback_tag}/llvm-mingw-${fallback_tag}-${suffix}"
    fi
    otw_fetch_llvm_mingw "$url" || return 2
    MINGW="$(find_llvm_mingw)"
  fi
  if [[ -z "$MINGW" || ! -d "$MINGW/bin" ]]; then
    echo "llvm-mingw installation in $OTW_TOOLCHAIN_DIR is incomplete" >&2
    return 2
  fi
  otw_prepend_path "$MINGW/bin"
  export MINGW
}

ensure_cmake_ninja() {
  otw_prepend_path "$OTW_TOOLCHAIN_DIR/bin"
  if command -v cmake >/dev/null 2>&1 && command -v ninja >/dev/null 2>&1; then
    return 0
  fi
  if [[ "${OTW_NO_FETCH:-0}" == 1 ]]; then
    echo "cmake/ninja not found (unset OTW_NO_FETCH to download portable copies)" >&2
    return 2
  fi

  local os arch
  os="$(uname -s)"
  arch="$(uname -m)"
  [[ "$arch" == arm64 ]] && arch=aarch64
  mkdir -p "$OTW_TOOLCHAIN_DIR/bin"

  if ! command -v cmake >/dev/null 2>&1; then
    local cmake_ver="${OTW_CMAKE_VERSION:-3.31.6}" cmake_dir="" cmake_bin=""
    case "$os:$arch" in
      Darwin:*)
        cmake_dir="cmake-${cmake_ver}-macos-universal"
        cmake_bin="$OTW_TOOLCHAIN_DIR/$cmake_dir/CMake.app/Contents/bin/cmake"
        ;;
      Linux:aarch64)
        cmake_dir="cmake-${cmake_ver}-linux-aarch64"
        cmake_bin="$OTW_TOOLCHAIN_DIR/$cmake_dir/bin/cmake"
        ;;
      Linux:x86_64)
        cmake_dir="cmake-${cmake_ver}-linux-x86_64"
        cmake_bin="$OTW_TOOLCHAIN_DIR/$cmake_dir/bin/cmake"
        ;;
      *)
        echo "unsupported host $os/$arch for portable CMake" >&2
        return 2
        ;;
    esac
    if [[ ! -x "$cmake_bin" ]]; then
      local cmake_url="https://github.com/Kitware/CMake/releases/download/v${cmake_ver}/${cmake_dir}.tar.gz"
      echo "==> fetching $cmake_url" >&2
      curl -fL "$cmake_url" | tar -xz -C "$OTW_TOOLCHAIN_DIR"
    fi
    ln -sf "$cmake_bin" "$OTW_TOOLCHAIN_DIR/bin/cmake"
  fi

  if ! command -v ninja >/dev/null 2>&1; then
    local ninja_ver="${OTW_NINJA_VERSION:-1.12.1}" ninja_zip=""
    case "$os:$arch" in
      Darwin:*) ninja_zip="ninja-mac.zip" ;;
      Linux:aarch64) ninja_zip="ninja-linux-aarch64.zip" ;;
      Linux:x86_64) ninja_zip="ninja-linux.zip" ;;
      *)
        echo "unsupported host $os/$arch for portable Ninja" >&2
        return 2
        ;;
    esac
    local ninja_url="https://github.com/ninja-build/ninja/releases/download/v${ninja_ver}/${ninja_zip}"
    local tmp_zip
    tmp_zip="$(mktemp "${TMPDIR:-/tmp}/otw-ninja.XXXXXX")"
    echo "==> fetching $ninja_url" >&2
    curl -fL "$ninja_url" -o "$tmp_zip"
    python3 -I -c '
import os, sys, zipfile
with zipfile.ZipFile(sys.argv[1]) as zf:
    data = zf.read("ninja")
out = sys.argv[2]
with open(out, "wb") as fh:
    fh.write(data)
os.chmod(out, 0o755)
' "$tmp_zip" "$OTW_TOOLCHAIN_DIR/bin/ninja"
    rm -f "$tmp_zip"
  fi

  otw_prepend_path "$OTW_TOOLCHAIN_DIR/bin"
}
