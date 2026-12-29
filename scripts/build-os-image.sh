#!/usr/bin/env bash
# Build target/os/otw.img (or target/os/otw-aarch64.img with ARCH=aarch64):
# a bootable (UEFI) disk image of OTW running on the machine by itself
# (baremetal/: no other operating system underneath).
# Drive C: is a second partition (OTW-C) filled from OTW_DRIVE_C (default
# ~/.otw/C); OTW_DRIVE_C= (empty) leaves it out. It has OTW_DRIVE_C_FREE MiB
# (default 2048) free for what is saved and downloaded there: the kernel
# writes it to the disk.
# Built again over an existing image, the image keeps its drive C:: the
# kernel's partition is made again, OTW's own files on C: (C:\OTW, the
# fonts) are brought up to date, and files from OTW_DRIVE_C that are not
# on C: yet are added; nothing saved, downloaded or installed there is
# lost. OTW_FRESH=1 makes the whole image anew instead. What that takes of
# C:'s free space is worked out first: if it does not fit, the update says
# how much is missing and stops with the image untouched.
# OTW_SCALE=<per cent> sets the screen's scale (\EFI\OTW\SCALE.TXT, #23).
# OTW_ESP_MIB=<MiB> sizes a new image's boot partition (ESP; default 256,
# #1782; 40 builds one as images before 0.6.0 had, for testing updates on
# it). The kernel on it is packed (baremetal/boot), and otw-disk
# kernel-room stops the build when two kernels would not fit.
# OTW_DRIVE_C_GROW=<MiB> makes drive C: that much larger on this update
# (the image file, its partition and the FAT32 volume in it; once per run:
# don't leave it set). The grown image is written beside the old one and
# checked before it replaces it, so it needs room on the host for a copy.
# Or by itself: target/debug/otw-disk grow IMAGE OTW-C <MiB>.
# Write it to a USB stick or disk for a real machine
# (sudo dd if=target/os/otw.img of=/dev/sdX bs=4M conv=fsync status=progress)
# and boot it with UEFI and Secure Boot off; or try it with `make os`.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="$ROOT/target/os"
ESP="$OUT/esp"

ARCH="${ARCH:-$(uname -m)}"
[[ "$ARCH" == arm64 ]] && ARCH=aarch64
case "$ARCH" in
  x86_64)
    UEFI_TARGET=x86_64-unknown-uefi
    # The kernel's own target: UEFI with SSE (#289). Rust's
    # x86_64-unknown-uefi is soft-float, and every f32 operation of the
    # graphics code (Direct3D's shaders, OpenGL, GDI's blending) was a call.
    KERNEL_TARGET="$ROOT/baremetal/x86_64-otw-uefi.json"
    APP_TARGET=x86_64-pc-windows-gnullvm
    EFI_BOOT=BOOTX64.EFI
    IMAGE="${OS_IMAGE:-$OUT/otw.img}"
    default_app_center=1
    ;;
  aarch64)
    UEFI_TARGET=aarch64-unknown-uefi
    APP_TARGET=aarch64-pc-windows-gnullvm
    EFI_BOOT=BOOTAA64.EFI
    IMAGE="${OS_IMAGE:-$OUT/otw-aarch64.img}"
    default_app_center=1
    ;;
  *)
    echo "unsupported ARCH=$ARCH (expected x86_64 or aarch64)" >&2
    exit 1
    ;;
esac

extra_cargo_flags=()
if [[ -n "${CARGO_BUILD_FLAGS:-}" ]]; then
  read -ra extra_cargo_flags <<<"$CARGO_BUILD_FLAGS"
fi

echo "==> building the kernel ($ARCH)"
sysroot="$(rustc --print sysroot)"
kernel_dir="$UEFI_TARGET"
if [[ -n "${KERNEL_TARGET:-}" ]]; then
  # A target of its own: core and alloc built from source (rust-src).
  kernel_dir="$(basename "$KERNEL_TARGET" .json)"
  (cd "$ROOT/baremetal" && RUSTC_BOOTSTRAP=1 cargo build --release \
    -Z build-std=core,alloc,compiler_builtins \
    -Z build-std-features=compiler-builtins-mem \
    -Z json-target-spec \
    --target "$KERNEL_TARGET" \
    ${extra_cargo_flags[@]+"${extra_cargo_flags[@]}"})
elif [[ -d "$sysroot/lib/rustlib/$UEFI_TARGET" ]]; then
  (cd "$ROOT/baremetal" && cargo build --release --target "$UEFI_TARGET" ${extra_cargo_flags[@]+"${extra_cargo_flags[@]}"})
else
  target_upper="$(printf "%s" "$UEFI_TARGET" | tr "[:lower:]-" "[:upper:]_")"
  linker_var="CARGO_TARGET_${target_upper}_LINKER"
  host_triple="$(rustc -vV | sed -n "s/^host: //p")"
  if [[ -z "${!linker_var:-}" ]] && ! command -v rust-lld >/dev/null 2>&1 && [[ ! -x "$sysroot/lib/rustlib/$host_triple/bin/rust-lld" ]]; then
    for candidate in \
      "$(command -v lld-link 2>/dev/null || true)" \
      /opt/homebrew/opt/lld/bin/lld-link \
      /opt/homebrew/opt/llvm/bin/lld-link \
      /usr/local/opt/lld/bin/lld-link \
      /usr/local/opt/llvm/bin/lld-link; do
      if [[ -n "$candidate" && -x "$candidate" ]]; then
        export "$linker_var=$candidate"
        break
      fi
    done
  fi
  (cd "$ROOT/baremetal" && RUSTC_BOOTSTRAP=1 cargo build --release \
    -Z build-std=core,alloc,compiler_builtins \
    -Z build-std-features=compiler-builtins-mem \
    --target "$UEFI_TARGET" \
    ${extra_cargo_flags[@]+"${extra_cargo_flags[@]}"})
fi

KERNEL_EFI="$ROOT/baremetal/target/$kernel_dir/release/otw-kernel.efi"

# The boot stub (#1782): the kernel on the ESP is packed into it, a third its
# size, so that an update fits beside it (pack-kernel.py compresses it,
# otw-disk pack-kernel puts it in, below).
echo "==> building the boot stub ($ARCH)"
if [[ -d "$sysroot/lib/rustlib/$UEFI_TARGET" ]]; then
  (cd "$ROOT/baremetal/boot" && cargo build --release --target "$UEFI_TARGET" ${extra_cargo_flags[@]+"${extra_cargo_flags[@]}"})
else
  (cd "$ROOT/baremetal/boot" && RUSTC_BOOTSTRAP=1 cargo build --release \
    -Z build-std=core,compiler_builtins \
    -Z build-std-features=compiler-builtins-mem \
    --target "$UEFI_TARGET" \
    ${extra_cargo_flags[@]+"${extra_cargo_flags[@]}"})
fi
STUB_EFI="$ROOT/baremetal/boot/target/$UEFI_TARGET/release/otw-boot.efi"
# The packed kernel: EFI\BOOT on the ESP, and the release's otw-kernel.efi.
PACKED_EFI="$ROOT/baremetal/target/$kernel_dir/release/otw-kernel-packed.efi"

rm -rf "$ESP"
mkdir -p "$ESP/EFI/BOOT"

# The EFI system partition: room for the kernel, the one before it and an
# update staged beside them, each with its symbols, for years of growth
# (#1782; 256 MiB is FAT32 with 2 KiB clusters, over the 65 525 clusters
# FAT32 needs). Images before #1782 had 40 MiB, which OTW_ESP_MIB=40
# makes again, to try updating one. An image built again over an
# existing one keeps its ESP's size.
ESP_MIB="${OTW_ESP_MIB:-256}"
partitions=("esp:OTW:$ESP_MIB:$ESP")
# OTW's own test programs, in C:\OTW.
EXTRA="$OUT/extra"
rm -rf "$EXTRA"
mkdir -p "$EXTRA/OTW"
if [[ "$ARCH" == aarch64 ]]; then
  echo "==> building ARM64 guest programs"
  "$ROOT/scripts/build-arm64-guests.sh" "$OUT/guests-aarch64"
  cp "$OUT/guests-aarch64"/*.EXE "$EXTRA/OTW/"
else
  cp "$ROOT"/binaries/guests/*.EXE "$EXTRA/OTW/"
fi
# The pinned set of free fonts standing in for Windows' (scripts/fonts.manifest,
# docs/fonts.md) in C:\WINDOWS\FONTS, their licenses in its LICENSES folder:
# committed in fonts/ (scripts/fetch-fonts.py re-creates it from the manifest).
echo "==> fonts"
mkdir -p "$EXTRA/WINDOWS/FONTS"
cp -R "$ROOT/fonts/." "$EXTRA/WINDOWS/FONTS/"
# OTW_IMAGE_EXTRA_FONT_DIRS (colon-separated): more .ttf and .otf files to add.
if [[ -n "${OTW_IMAGE_EXTRA_FONT_DIRS:-}" ]]; then
  IFS=: read -ra font_dirs <<<"$OTW_IMAGE_EXTRA_FONT_DIRS"
  for dir in ${font_dirs[@]+"${font_dirs[@]}"}; do
    if [[ -d "$dir" ]]; then
      cp "$dir"/*.ttf "$EXTRA/WINDOWS/FONTS/" 2>/dev/null || true
      cp "$dir"/*.TTF "$EXTRA/WINDOWS/FONTS/" 2>/dev/null || true
      cp "$dir"/*.otf "$EXTRA/WINDOWS/FONTS/" 2>/dev/null || true
      cp "$dir"/*.OTF "$EXTRA/WINDOWS/FONTS/" 2>/dev/null || true
    fi
  done
fi
# The App Center (apps/app-center), built for Windows with llvm-mingw
# (scripts/build-app-center.sh fetches it automatically), in
# C:\Program Files\App Center with a shortcut on the desktop and in the
# Start menu. OTW_APP_CENTER=0 leaves it out.
(cd "$ROOT" && scripts/cargo.sh build --quiet --no-default-features --features std ${extra_cargo_flags[@]+"${extra_cargo_flags[@]}"} --bin otw-disk)
echo "==> packing the kernel"
python3 "$ROOT/scripts/pack-kernel.py" "$KERNEL_EFI" "$KERNEL_EFI.section"
"$ROOT/target/debug/otw-disk" pack-kernel "$STUB_EFI" "$KERNEL_EFI" "$KERNEL_EFI.section" "$PACKED_EFI"
rm "$KERNEL_EFI.section"
cp "$PACKED_EFI" "$ESP/EFI/BOOT/$EFI_BOOT"
# The kernel's function names for its crash screen (#28): from the map the
# linker wrote with it (baremetal/.cargo/config.toml asks for one), the
# newest, in EFI\OTW\KERNEL.SYM.
kernel_map=
while IFS= read -r -d '' map; do
  [[ -z "$kernel_map" || "$map" -nt "$kernel_map" ]] && kernel_map="$map"
done < <(find "$ROOT/baremetal/target/$kernel_dir/release" -name otw_kernel.map -print0 2>/dev/null)
if [[ -n "$kernel_map" ]]; then
  mkdir -p "$ESP/EFI/OTW"
  "$ROOT/target/debug/otw-disk" symbols "$kernel_map" "$ESP/EFI/OTW/KERNEL.SYM"
else
  echo "    (no linker map: the crash screen gives addresses only)"
fi
# The kernel's update must fit the ESP, of new images and of the 40 MiB
# ones installed before #1782, OTW 0.5.0's: rehearsed with OTW's own FAT32
# and staging code, and the build stops when it does not.
kernel_room=("$PACKED_EFI")
[[ -f "$ESP/EFI/OTW/KERNEL.SYM" ]] && kernel_room+=("$ESP/EFI/OTW/KERNEL.SYM")
"$ROOT/target/debug/otw-disk" kernel-room --esp-mib "$ESP_MIB" --arch "$ARCH" "${kernel_room[@]}"
# OTW_SCALE=125 (100, 125, 150, 175, 200): the machine's screen scale, over
# the one the panel's size recommends (#23; QEMU reports no size).
rm -f "$ESP/EFI/OTW/SCALE.TXT"
if [[ -n "${OTW_SCALE:-}" ]]; then
  mkdir -p "$ESP/EFI/OTW"
  printf '%s\n' "$OTW_SCALE" > "$ESP/EFI/OTW/SCALE.TXT"
fi
# OTW_BRIDGE_SECRET_FILE=<file> switches the test bridge on for a test
# image (\EFI\OTW\BRIDGE.TXT, #1787, docs/test-bridge.md); never a release.
rm -f "$ESP/EFI/OTW/BRIDGE.TXT"
if [[ -n "${OTW_BRIDGE_SECRET_FILE:-}" ]]; then
  mkdir -p "$ESP/EFI/OTW"
  install -m 600 "$OTW_BRIDGE_SECRET_FILE" "$ESP/EFI/OTW/BRIDGE.TXT"
fi
APPS="$ROOT/apps/app-center/target/$APP_TARGET/release"
if [[ "${OTW_APP_CENTER:-$default_app_center}" != 0 ]] && ARCH="$ARCH" "$ROOT/scripts/build-app-center.sh" >/dev/null; then
  # The shortcuts go where every user sees them (the public desktop, the
  # all-users Start Menu), and where a drive without accounts has them.
  SHARED_DESKTOP="$EXTRA/Users/Public/Desktop"
  SHARED_PROGRAMS="$EXTRA/ProgramData/Microsoft/Windows/Start Menu/Programs"
  mkdir -p "$EXTRA/Program Files/App Center" "$EXTRA/WINDOWS/Desktop" "$EXTRA/WINDOWS/Start Menu/Programs" "$SHARED_DESKTOP" "$SHARED_PROGRAMS"
  cp "$APPS"/*.exe "$APPS"/*.dll "$EXTRA/Program Files/App Center/"
  if [[ -f "$APPS/app-center-gui.exe" ]]; then
    for at in "$EXTRA/WINDOWS/Desktop" "$EXTRA/WINDOWS/Start Menu/Programs" "$SHARED_DESKTOP" "$SHARED_PROGRAMS"; do
      "$ROOT/target/debug/otw-disk" link "$at/App Center.lnk" 'C:\Program Files\App Center\app-center-gui.exe' "App Center" >/dev/null
    done
  fi
else
  echo "==> the App Center is left out"
fi
DRIVE_C="${OTW_DRIVE_C-$HOME/.otw/C}"
FREE="${OTW_DRIVE_C_FREE:-2048}"

# An image with a drive C: already: keep it.
if [[ "${OTW_FRESH:-0}" != 1 && -f "$IMAGE" ]] && grep -qa "O.T.W.-.C" <(head -c 32768 "$IMAGE"); then
  # Not while a VM has it open (QEMU locks its disk images).
  if ! python3 -I -c 'import fcntl, sys
f = open(sys.argv[1], "r+b")
try:
    fcntl.lockf(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
except OSError:
    sys.exit(1)' "$IMAGE"; then
    echo "$IMAGE is in use (a VM is running on it): stop it first" >&2
    exit 1
  fi
  echo "==> updating $IMAGE (drive C: is kept; OTW_FRESH=1 to start anew)"
  DISK="$ROOT/target/debug/otw-disk"
  # OTW's own files replace those on C:; OTW_DRIVE_C's are added.
  groups=(--replace "$EXTRA")
  if [[ -n "$DRIVE_C" && -d "$DRIVE_C" ]]; then
    groups+=("$DRIVE_C")
  fi
  grow=()
  if [[ -n "${OTW_DRIVE_C_GROW:-}" ]]; then
    grow=(--grow "$OTW_DRIVE_C_GROW")
  fi
  # Whether it fits on drive C: (grown by OTW_DRIVE_C_GROW MiB), before
  # anything is changed: if not, it says how much is missing and stops
  # with the image as it was, the ESP too.
  "$DISK" space "$IMAGE" OTW-C ${grow[@]+"${grow[@]}"} "${groups[@]}"
  if [[ -n "${OTW_DRIVE_C_GROW:-}" ]]; then
    "$DISK" grow "$IMAGE" OTW-C "$OTW_DRIVE_C_GROW"
  fi
  python3 -I "$ROOT/scripts/make-disk.py" --update "$IMAGE" "${partitions[0]}"
  "$DISK" sync "$IMAGE" OTW-C "${groups[@]}"
  exit 0
fi

if [[ -n "$DRIVE_C" && -d "$DRIVE_C" ]]; then
  partitions+=("data:OTW-C:auto+$FREE:$DRIVE_C+$EXTRA")
else
  partitions+=("data:OTW-C:auto+$FREE:$EXTRA")
fi
echo "==> making the disk ($IMAGE)"
python3 -I "$ROOT/scripts/make-disk.py" "$IMAGE" "${partitions[@]}"
