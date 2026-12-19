ROOT := $(dir $(abspath $(lastword $(MAKEFILE_LIST))))

# Use the wrapper because Unicorn's build needs the configured libclang/ninja tools.
CARGO ?= $(ROOT)scripts/cargo.sh

# Default to the small guest that exits cleanly. TARGET may be a path to any
# PE32 guest, or another main.rs selector such as --hello, --boot or --kernel.
TARGET ?= --hello
ARGS ?= --run
FEATURES ?=

HOST_ARCH := $(patsubst arm64,aarch64,$(shell uname -m))
ARCH ?= $(HOST_ARCH)
QEMU ?= qemu-system-i386
QEMU_DISPLAY ?= vnc=:1

.PHONY: all build run qemu image os test test-release test-real fmt clean

all: build

build:
	$(CARGO) build $(if $(strip $(FEATURES)),--features "$(strip $(FEATURES))")

run:
	$(CARGO) run $(if $(strip $(FEATURES)),--features "$(strip $(FEATURES))") -- $(if $(strip $(TARGET)),"$(strip $(TARGET))") $(ARGS)

qemu:
	QEMU='$(QEMU)' QEMU_DISPLAY='$(QEMU_DISPLAY)' $(ROOT)scripts/run-qemu.sh

# OTW on bare metal: a bootable UEFI disk image of the kernel in baremetal/
# (real machines, or QEMU with `make os`).
image:
	ARCH='$(ARCH)' $(ROOT)scripts/build-os-image.sh

os:
	ARCH='$(ARCH)' $(ROOT)scripts/run-os.sh

# The App Center (apps/app-center) is a Cargo workspace of its own: its
# tests run apart (#1026).
test:
	$(CARGO) test $(if $(strip $(FEATURES)),--features "$(strip $(FEATURES))")
	$(ROOT)scripts/test-app-center.sh

# The pre-release check (#893): the eight whole-program tests that stayed
# (Firefox starting, 64- and 32-bit, its installer, VLC playing, LibreOffice's installer, Notepad++, a .NET
# WinForms program, ILSpy) under the emulated CPU. Slow: run before a release,
# not for every change; what each needs is pinned by unit tests.
test-release:
	$(CARGO) test $(if $(strip $(FEATURES)),--features "$(strip $(FEATURES))") -- --ignored

test-real: test-release

fmt:
	$(CARGO) fmt

clean:
	$(CARGO) clean
