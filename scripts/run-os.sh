#!/usr/bin/env bash
# Boot target/os/otw.img (scripts/build-os-image.sh) in QEMU with UEFI, as a
# real machine would: the PC's own PS/2 keyboard and mouse (or USB ones,
# VM_USB), a plain VGA card. The kernel logs to the serial port (VM_SERIAL).
# Settings: OS_IMAGE, VM_CPUS (8), VM_MEMORY (8G), VM_DISK (nvme; sata),
# VM_DISPLAY (gtk; none), VM_NIC (virtio-net-pci; e1000, e1000e, igb),
# VM_MONITOR (unix socket for the QEMU monitor), VM_QMP (unix socket for
# QMP), VM_SERIAL (serial log file), VM_DISK2 (an image attached as a
# second disk: an NTFS volume, say; VM_DISK2_FORMAT, raw by default, or
# qcow2 for an overlay), VM_HOSTFWD (ports of this computer forwarded to
# the VM's: "tcp::18080-:8080,udp::15353-:5353"), VM_PCAP (a file the
# VM's network traffic is written to), VM_PIDFILE, VM_VARS (the UEFI
# variables file, target/os/efivars.fd by default), VM_USB (USB devices on
# an xHCI controller, comma-separated: kbd, mouse, tablet, hub, each with
# @port to choose where; e.g. VM_USB=kbd,tablet or
# VM_USB=hub@1,kbd@1.1,tablet@1.2), VM_PS2 (off: no PS/2 controller at all, so that
# keyboard and mouse input can only come from USB), VM_S3 (1: the machine
# can sleep, S3; QMP system_wakeup wakes it), VM_AUDIO (an Intel HD Audio
# card with a duplex codec: wav=FILE writes what it plays to a WAV file,
# none plays to nothing, any other value names QEMU's audio driver: pa,
# pipewire, alsa, sdl...).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
IMAGE="${OS_IMAGE:-$ROOT/target/os/otw.img}"
OVMF_CODE="${OVMF_CODE:-/usr/share/OVMF/OVMF_CODE_4M.fd}"
OVMF_VARS="${OVMF_VARS:-/usr/share/OVMF/OVMF_VARS_4M.fd}"
VARS="${VM_VARS:-$ROOT/target/os/efivars.fd}"

if [[ ! -f "$IMAGE" ]]; then
  echo "no image at $IMAGE: build it with 'make image'" >&2
  exit 1
fi
# The firmware writes its variables: the copy must be writable even when the
# template is read-only (as in the Nix store).
if [[ ! -f "$VARS" ]]; then
  cp "$OVMF_VARS" "$VARS"
  chmod u+w "$VARS"
fi

# The disk: NVMe (VM_DISK=nvme, as in most new PCs) or SATA (VM_DISK=sata).
case "${VM_DISK:-nvme}" in
  sata) disk_args=(-device ide-hd,drive=disk,bus=ide.0,bootindex=0) ;;
  *) disk_args=(-device nvme,drive=disk,serial=OTW0001,bootindex=0) ;;
esac
# KVM where this user may use it; emulated (slower) otherwise.
if [[ -r /dev/kvm && -w /dev/kvm ]]; then
  machine=q35,accel=kvm
  cpu_args=(-cpu "${VM_CPU:-host}")
else
  echo "no access to /dev/kvm: emulating the CPU (slow)" >&2
  machine=q35,accel=tcg
  cpu_args=(-cpu max)
fi
[[ "${VM_PS2:-on}" == off ]] && machine+=,i8042=off
cpu_args=(-machine "$machine" "${cpu_args[@]}")
# A window where there is a desktop to show it on (GTK, else SDL); a VNC
# server (vnc://localhost:5901) otherwise.
display="${VM_DISPLAY:-}"
if [[ -z "$display" ]]; then
  if [[ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]]; then
    display=gtk
  else
    display=vnc=127.0.0.1:1
    echo "no desktop session here: the screen is at vnc://127.0.0.1:5901 (VM_DISPLAY=gtk or sdl to choose)" >&2
  fi
fi
display_args=(-display "$display")
args=()
# The network: QEMU's user-mode NAT, with VM_HOSTFWD's forwarded ports.
netdev="user,id=net0"
if [[ -n "${VM_HOSTFWD:-}" ]]; then
  IFS=, read -ra forwards <<< "$VM_HOSTFWD"
  for forward in "${forwards[@]}"; do
    netdev+=",hostfwd=$forward"
  done
fi
args+=(-netdev "$netdev" -device "${VM_NIC:-virtio-net-pci},netdev=net0")
[[ -n "${VM_PCAP:-}" ]] && args+=(-object "filter-dump,id=dump0,netdev=net0,file=$VM_PCAP")
[[ -n "${VM_DISK2:-}" ]] && args+=(-drive "file=$VM_DISK2,if=none,id=disk2,format=${VM_DISK2_FORMAT:-raw}" -device nvme,drive=disk2,serial=OTW0002)
# USB devices: each on the xHCI controller, with an id (usb-kbd, ...) that
# QMP's input-send-event can name.
if [[ -n "${VM_USB:-}" ]]; then
  args+=(-device qemu-xhci,id=xhci)
  IFS=, read -ra usb_devices <<< "$VM_USB"
  for device in "${usb_devices[@]}"; do
    # device@port: on that port ("hub@1,kbd@1.1": a keyboard behind a hub).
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
[[ "${VM_S3:-0}" == 1 ]] && args+=(-global ICH9-LPC.disable_s3=0)
[[ -n "${VM_MONITOR:-}" ]] && args+=(-monitor "unix:$VM_MONITOR,server,nowait")
[[ -n "${VM_QMP:-}" ]] && args+=(-qmp "unix:$VM_QMP,server,nowait")
[[ -n "${VM_PIDFILE:-}" ]] && args+=(-pidfile "$VM_PIDFILE")
[[ -n "${VM_SERIAL:-}" ]] && args+=(-serial "file:$VM_SERIAL")

exec qemu-system-x86_64 \
  -name OTW \
  "${cpu_args[@]}" \
  -smp "${VM_CPUS:-8}" \
  -m "${VM_MEMORY:-8G}" \
  -drive "if=pflash,format=raw,readonly=on,file=$OVMF_CODE" \
  -drive "if=pflash,format=raw,file=$VARS" \
  -drive "file=$IMAGE,if=none,id=disk,format=raw" \
  "${disk_args[@]}" \
  -vga std \
  "${display_args[@]}" \
  "${args[@]}"
