ROOT := $(dir $(abspath $(lastword $(MAKEFILE_LIST))))

# Use the wrapper because Unicorn's build needs the configured libclang/ninja tools.
CARGO ?= $(ROOT)scripts/cargo.sh

# Default to the small guest that exits cleanly. TARGET may be a path to any
# PE32 guest, or another main.rs selector such as --hello, --boot or --kernel.
TARGET ?= --hello
ARGS ?= --run
FEATURES ?=

QEMU ?= qemu-system-i386
QEMU_DISPLAY ?= vnc=:1

.PHONY: all build run qemu image os test fmt clean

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
	$(ROOT)scripts/build-os-image.sh

os:
	$(ROOT)scripts/run-os.sh

test:
	$(CARGO) test $(if $(strip $(FEATURES)),--features "$(strip $(FEATURES))")

fmt:
	$(CARGO) fmt

clean:
	$(CARGO) clean
