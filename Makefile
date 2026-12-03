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

.PHONY: all build run qemu image os test test-real fmt clean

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

test:
	$(CARGO) test $(if $(strip $(FEATURES)),--features "$(strip $(FEATURES))")

# The real installers (Notepad++, IE5, IrfanView) under the emulated CPU: slow,
# for confirming a change against real software, not for every run. The fonts
# of scripts/fonts.manifest are fetched into target/fonts first (the font
# tests skip without them).
test-real:
	-python3 -I $(ROOT)scripts/fetch-fonts.py --quiet
	$(CARGO) test $(if $(strip $(FEATURES)),--features "$(strip $(FEATURES))") -- --ignored

fmt:
	$(CARGO) fmt

clean:
	$(CARGO) clean
