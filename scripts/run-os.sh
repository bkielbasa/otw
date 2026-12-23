#!/usr/bin/env bash
# Boot target/os/otw.img (or target/os/otw-aarch64.img with ARCH=aarch64) in
# QEMU with UEFI, as a real machine would. The kernel logs to the serial port
# (VM_SERIAL).
# Settings: ARCH (this machine's by default: x86_64 or aarch64), OS_IMAGE, VM_CPUS (8), VM_MEMORY (8G),
# VM_DISK (nvme; sata; usb: a USB stick on xHCI, the only disk; uas: that stick,
# which the firmware starts from (OVMF's USB disk driver speaks bulk-only and
# CBI only), and VM_UAS, an image, as a UAS disk beside it: SuperSpeed, with
# streams, or with VM_UAS_SPEED=high on a second xHCI without USB 3 ports),
# VM_DISPLAY (cocoa on macOS, gtk on Linux; none),
# VM_NIC (virtio-net-pci; e1000, e1000e, igb), VM_MONITOR, VM_QMP, VM_SERIAL,
# VM_DISK2 (VM_DISK2_FORMAT, raw by default), VM_HOSTFWD, VM_GUESTFWD (an
# address in the NAT served from the host, e.g.
# "tcp:10.0.2.100:80-cmd:python3 portal.py", a process per connection
# speaking on stdin/stdout; a tcp: target is connected once, so only the
# guest's first connection reaches it; several separated by ";"),
# VM_RESTRICT (1: nothing outside the NAT but VM_GUESTFWD's: no internet),
# VM_PCAP, VM_PIDFILE,
# VM_VARS, VM_USB (on xHCI: kbd, mouse, tablet, hub, optional @port; defaults
# to kbd,tablet on aarch64), VM_PS2 (off on x86_64 disables i8042), VM_VGA
# (aarch64: bochs by default, so the kernel can set 1920x1200 itself; or
# ramfb, whose firmware only offers up to 1024x768), VM_S3 (x86_64: 1 enables
# S3), VM_AUDIO, VM_DHCP_OPTIONS (options added to the NAT's DHCP replies,
# which it cannot send itself: "252=http://10.0.2.2:8123/wpad.dat;15=corp.example";
# scripts/dhcp-options.py does it, between the NAT and the guest, and
# answers a DHCPINFORM with them).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ARCH="${ARCH:-$(uname -m)}"
[[ "$ARCH" == arm64 ]] && ARCH=aarch64

find_first_file() {
  local p
  for p in "$@"; do
    if [[ -n "$p" && -f "$p" ]]; then
      printf "%s" "$p"
      return 0
    fi
  done
  return 1
}

display="${VM_DISPLAY:-}"
if [[ -z "$display" ]]; then
  if [[ "$(uname -s)" == Darwin ]]; then
    display=cocoa
  elif [[ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]]; then
    display=gtk
  else
    display=vnc=127.0.0.1:1
    echo "no desktop session here: the screen is at vnc://127.0.0.1:5901 (VM_DISPLAY=gtk or sdl to choose)" >&2
  fi
fi
display_args=(-display "$display")
args=()
# VM_DISK=uas: the stick the firmware starts from, and the UAS disk.
uas_args=()
if [[ "${VM_DISK:-nvme}" == uas ]]; then
  uas_bus=xhci
  [[ "${VM_UAS_SPEED:-super}" == high ]] && uas_bus=xhci2 && uas_args+=(-device qemu-xhci,id=xhci2,p3=0)
  uas_args+=(-drive "file=${VM_UAS:?VM_DISK=uas needs VM_UAS, an image for the UAS disk},if=none,id=uasdisk,format=raw"
             -device "usb-uas,id=uas,bus=$uas_bus.0" -device scsi-hd,bus=uas.0,scsi-id=0,lun=0,drive=uasdisk)
fi

case "$ARCH" in
  x86_64)
    IMAGE="${OS_IMAGE:-$ROOT/target/os/otw.img}"
    VARS="${VM_VARS:-$ROOT/target/os/efivars.fd}"
    if [[ ! -f "$IMAGE" ]]; then
      echo "no image at $IMAGE: build it with 'make image'" >&2
      exit 1
    fi
    OVMF_CODE="$(find_first_file \
      "${OVMF_CODE:-}" \
      /usr/share/OVMF/OVMF_CODE_4M.fd \
      /usr/share/OVMF/OVMF_CODE.fd \
      /usr/share/edk2/x64/OVMF_CODE.4m.fd \
      /opt/homebrew/share/qemu/edk2-x86_64-code.fd \
      /usr/local/share/qemu/edk2-x86_64-code.fd)" || {
      echo "no OVMF_CODE firmware found; set OVMF_CODE=/path/to/OVMF_CODE.fd" >&2
      exit 1
    }
    if [[ ! -f "$VARS" ]]; then
      OVMF_VARS="$(find_first_file \
        "${OVMF_VARS:-}" \
        /usr/share/OVMF/OVMF_VARS_4M.fd \
        /usr/share/OVMF/OVMF_VARS.fd \
        /usr/share/edk2/x64/OVMF_VARS.4m.fd \
        /opt/homebrew/share/qemu/edk2-i386-vars.fd \
        /usr/local/share/qemu/edk2-i386-vars.fd)" || {
        echo "no OVMF_VARS template found; set OVMF_VARS=/path/to/OVMF_VARS.fd" >&2
        exit 1
      }
      mkdir -p "$(dirname "$VARS")"
      cp "$OVMF_VARS" "$VARS"
      chmod u+w "$VARS"
    fi
    case "${VM_DISK:-nvme}" in
      sata) disk_args=(-device ide-hd,drive=disk,bus=ide.0,bootindex=0) ;;
      usb) disk_args=(-device qemu-xhci,id=xhci -device usb-storage,drive=disk,bus=xhci.0,bootindex=0) ;;
      uas) disk_args=(-device qemu-xhci,id=xhci -device usb-storage,drive=disk,bus=xhci.0,bootindex=0 "${uas_args[@]}") ;;
      *) disk_args=(-device nvme,drive=disk,serial=OTW0001,bootindex=0) ;;
    esac
    if [[ "$(uname -m)" == x86_64 && -r /dev/kvm && -w /dev/kvm ]]; then
      machine=q35,accel=kvm
      cpu_args=(-cpu "${VM_CPU:-host}")
    elif [[ "$(uname -s)" == Darwin && "$(uname -m)" == x86_64 ]]; then
      machine=q35,accel=hvf
      cpu_args=(-cpu "${VM_CPU:-host}")
    else
      echo "no hardware virtualization for x86_64 here: emulating the CPU (slow)" >&2
      machine=q35,accel=tcg
      cpu_args=(-cpu "${VM_CPU:-max}")
    fi
    [[ "${VM_PS2:-on}" == off ]] && machine+=,i8042=off
    cpu_args=(-machine "$machine" "${cpu_args[@]}")
    firmware_code="$OVMF_CODE"
    video_args=(-vga std)
    usb_spec="${VM_USB:-}"
    [[ "${VM_S3:-0}" == 1 ]] && args+=(-global ICH9-LPC.disable_s3=0)
    qemu_bin=qemu-system-x86_64
    ;;

  aarch64)
    IMAGE="${OS_IMAGE:-$ROOT/target/os/otw-aarch64.img}"
    VARS="${VM_VARS:-$ROOT/target/os/efivars-aarch64.fd}"
    if [[ ! -f "$IMAGE" ]]; then
      echo "no image at $IMAGE: build it with 'make image ARCH=aarch64'" >&2
      exit 1
    fi
    AAVMF_CODE="$(find_first_file \
      "${AAVMF_CODE:-}" \
      /opt/homebrew/share/qemu/edk2-aarch64-code.fd \
      /usr/local/share/qemu/edk2-aarch64-code.fd \
      /usr/share/AAVMF/AAVMF_CODE.fd \
      /usr/share/AAVMF/AAVMF_CODE.ms.fd \
      /usr/share/qemu-efi-aarch64/QEMU_EFI.fd \
      /usr/share/edk2/aarch64/QEMU_EFI-pflash.raw \
      /usr/share/edk2-ovmf/aarch64/QEMU_EFI.fd)" || {
      echo "no AAVMF/QEMU_EFI firmware found; set AAVMF_CODE=/path/to/edk2-aarch64-code.fd" >&2
      exit 1
    }
    code_size="$(python3 -I -c 'import os, sys; print(os.path.getsize(sys.argv[1]))' "$AAVMF_CODE")"
    if [[ "$code_size" != 67108864 ]]; then
      padded_code="$ROOT/target/os/edk2-aarch64-code-64m.fd"
      mkdir -p "$(dirname "$padded_code")"
      python3 -I -c 'import sys
data = open(sys.argv[1], "rb").read()
assert len(data) <= 67108864, "AAVMF_CODE larger than 64 MiB"
with open(sys.argv[2], "wb") as f:
    f.write(data)
    f.truncate(67108864)' "$AAVMF_CODE" "$padded_code"
      AAVMF_CODE="$padded_code"
    fi
    if [[ ! -f "$VARS" ]]; then
      AAVMF_VARS="$(find_first_file \
        "${AAVMF_VARS:-}" \
        /opt/homebrew/share/qemu/edk2-arm-vars.fd \
        /usr/local/share/qemu/edk2-arm-vars.fd \
        /usr/share/AAVMF/AAVMF_VARS.fd \
        /usr/share/edk2/aarch64/vars-template-pflash.raw || true)"
      mkdir -p "$(dirname "$VARS")"
      python3 -I -c 'import os, sys
src, dst = sys.argv[1], sys.argv[2]
data = open(src, "rb").read() if src and os.path.isfile(src) else b""
assert len(data) <= 67108864, "AAVMF_VARS larger than 64 MiB"
with open(dst, "wb") as f:
    if data:
        f.write(data)
    f.truncate(67108864)
os.chmod(dst, 0o644)' "$AAVMF_VARS" "$VARS"
    fi
    case "${VM_DISK:-nvme}" in
      sata) disk_args=(-device ich9-ahci,id=ahci -device ide-hd,drive=disk,bus=ahci.0,bootindex=0) ;;
      usb) disk_args=(-device qemu-xhci,id=xhci -device usb-storage,drive=disk,bus=xhci.0,bootindex=0) ;;
      uas) disk_args=(-device qemu-xhci,id=xhci -device usb-storage,drive=disk,bus=xhci.0,bootindex=0 "${uas_args[@]}") ;;
      *) disk_args=(-device nvme,drive=disk,serial=OTW0001,bootindex=0) ;;
    esac
    if [[ "$(uname -s)" == Darwin && "$(uname -m)" == arm64 ]]; then
      machine=virt,gic-version=max,accel=hvf
      cpu_args=(-cpu "${VM_CPU:-host}")
    elif [[ "$(uname -s)" == Linux && "$(uname -m)" == aarch64 && -r /dev/kvm && -w /dev/kvm ]]; then
      machine=virt,gic-version=max,accel=kvm
      cpu_args=(-cpu "${VM_CPU:-host}")
    else
      echo "no hardware virtualization for aarch64 here: emulating the CPU (slow)" >&2
      machine=virt,gic-version=max,accel=tcg
      cpu_args=(-cpu "${VM_CPU:-max}")
    fi
    cpu_args=(-machine "$machine" "${cpu_args[@]}")
    firmware_code="$AAVMF_CODE"
    # ramfb's firmware offers only 640x480, 800x600 and 1024x768, and QEMU
    # opens its window at exactly that many pixels. bochs-display has no
    # firmware driver here; the kernel drives it and picks up to 1920x1200.
    case "${VM_VGA:-bochs}" in
      ramfb) video_args=(-device ramfb) ;;
      bochs) video_args=(-device bochs-display) ;;
      *)
        echo "unsupported VM_VGA=$VM_VGA (expected bochs or ramfb)" >&2
        exit 1
        ;;
    esac
    usb_spec="${VM_USB-kbd,tablet}"
    qemu_bin=qemu-system-aarch64
    ;;

  *)
    echo "unsupported ARCH=$ARCH (expected x86_64 or aarch64)" >&2
    exit 1
    ;;
esac

# The network: QEMU's user-mode NAT, with VM_HOSTFWD's forwarded ports.
netdev="user,id=net0"
if [[ -n "${VM_HOSTFWD:-}" ]]; then
  IFS=, read -ra forwards <<< "$VM_HOSTFWD"
  for forward in ${forwards[@]+"${forwards[@]}"}; do
    netdev+=",hostfwd=$forward"
  done
fi
# A guest address served by the host (several separated by ";").
if [[ -n "${VM_GUESTFWD:-}" ]]; then
  IFS=';' read -ra guestforwards <<< "$VM_GUESTFWD"
  for forward in ${guestforwards[@]+"${guestforwards[@]}"}; do
    netdev+=",guestfwd=$forward"
  done
fi
[[ "${VM_RESTRICT:-}" == 1 ]] && netdev+=",restrict=on"
args+=(-netdev "$netdev" -device "${VM_NIC:-virtio-net-pci},netdev=net0")
[[ -n "${VM_PCAP:-}" ]] && args+=(-object "filter-dump,id=dump0,netdev=net0,file=$VM_PCAP")
# DHCP options the NAT does not send (#528): every frame it sends the
# guest goes through dhcp-options.py (two chardevs QEMU listens on), which
# adds them to DHCP replies; every frame the guest sends goes through it
# too (two more), and it answers a DHCPINFORM itself (#638), which the NAT
# ignores. QEMU runs a netdev's filters in their order for what it sends
# (tx) and in reverse for what it receives (rx): each pair's redirector
# that puts frames back comes after the one that takes them in that
# order, or they would go round again.
if [[ -n "${VM_DHCP_OPTIONS:-}" ]]; then
  read -r dhcp_out dhcp_in dhcp_rx_out dhcp_rx_in < <(python3 -c 'import socket
s=[socket.socket() for _ in range(4)]
[x.bind(("127.0.0.1",0)) for x in s]
print(*[x.getsockname()[1] for x in s])')
  args+=(-chardev "socket,id=dhcpout,host=127.0.0.1,port=$dhcp_out,server=on,wait=off"
         -chardev "socket,id=dhcpin,host=127.0.0.1,port=$dhcp_in,server=on,wait=off"
         -chardev "socket,id=dhcprxout,host=127.0.0.1,port=$dhcp_rx_out,server=on,wait=off"
         -chardev "socket,id=dhcprxin,host=127.0.0.1,port=$dhcp_rx_in,server=on,wait=off"
         -object "filter-redirector,id=dhcpr0,netdev=net0,queue=tx,outdev=dhcpout"
         -object "filter-redirector,id=dhcpr1,netdev=net0,queue=tx,indev=dhcpin"
         -object "filter-redirector,id=dhcpr2,netdev=net0,queue=rx,indev=dhcprxin"
         -object "filter-redirector,id=dhcpr3,netdev=net0,queue=rx,outdev=dhcprxout")
  python3 "$ROOT/scripts/dhcp-options.py" "$dhcp_out" "$dhcp_in" "$dhcp_rx_out" "$dhcp_rx_in" "$VM_DHCP_OPTIONS" &
fi
[[ -n "${VM_DISK2:-}" ]] && args+=(-drive "file=$VM_DISK2,if=none,id=disk2,format=${VM_DISK2_FORMAT:-raw}" -device nvme,drive=disk2,serial=OTW0002)
# USB devices: each on the xHCI controller, with an id (usb-kbd, ...) that
# QMP's input-send-event can name.
if [[ -n "$usb_spec" ]]; then
  # (VM_DISK=usb has made the controller already.)
  [[ "${VM_DISK:-nvme}" == usb || "${VM_DISK:-nvme}" == uas ]] || args+=(-device qemu-xhci,id=xhci)
  IFS=, read -ra usb_devices <<< "$usb_spec"
  for device in ${usb_devices[@]+"${usb_devices[@]}"}; do
    if [[ "$device" == *@* ]]; then
      args+=(-device "usb-${device%@*},bus=xhci.0,port=${device#*@},id=usb-${device%@*}-${device#*@}")
    else
      args+=(-device "usb-$device,bus=xhci.0,id=usb-$device")
    fi
  done
fi
# Sound: QEMU's ICH6 HD Audio controller and its duplex codec.
if [[ -n "${VM_AUDIO:-}" ]]; then
  case "$VM_AUDIO" in
    wav=*) audiodev="wav,id=snd0,path=${VM_AUDIO#wav=}" ;;
    *) audiodev="$VM_AUDIO,id=snd0" ;;
  esac
  args+=(-audiodev "$audiodev" -device intel-hda -device hda-duplex,audiodev=snd0)
fi
if [[ -n "${VM_MONITOR:-}" ]]; then
  [[ "$VM_MONITOR" == stdio ]] && args+=(-monitor stdio) || args+=(-monitor "unix:$VM_MONITOR,server,nowait")
fi
if [[ -n "${VM_QMP:-}" ]]; then
  [[ "$VM_QMP" == stdio ]] && args+=(-qmp stdio) || args+=(-qmp "unix:$VM_QMP,server,nowait")
fi
[[ -n "${VM_PIDFILE:-}" ]] && args+=(-pidfile "$VM_PIDFILE")
[[ -n "${VM_SERIAL:-}" ]] && args+=(-serial "file:$VM_SERIAL")

exec "$qemu_bin" \
  -name OTW \
  "${cpu_args[@]}" \
  -smp "${VM_CPUS:-8}" \
  -m "${VM_MEMORY:-8G}" \
  -drive "if=pflash,format=raw,readonly=on,file=$firmware_code" \
  -drive "if=pflash,format=raw,file=$VARS" \
  -drive "file=$IMAGE,if=none,id=disk,format=raw" \
  "${disk_args[@]}" \
  "${video_args[@]}" \
  "${display_args[@]}" \
  ${args[@]+"${args[@]}"}
