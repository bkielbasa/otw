#!/usr/bin/env python3
"""Make files of the ACPI tables a kernel built with
OTW_KERNEL_ENV=OTW_ACPI_DUMP=1 wrote to its log (lines
"[acpi-dump] SIG ADDRESS OFFSET HEX").

    scripts/acpi-tables.py SERIAL.LOG OUT_DIR

Each table goes to OUT_DIR/SIG.aml (SSDT-2.aml, ... for more than one of a
kind): what the AML interpreter's tests (crates/otw-fs/src/acpi) read, and what `iasl -d`
disassembles.
"""
import os
import sys


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    log, out = sys.argv[1], sys.argv[2]
    tables = {}  # (sig, address) -> {offset: bytes}
    order = []
    with open(log, errors="replace") as f:
        for line in f:
            at = line.find("[acpi-dump] ")
            if at < 0:
                continue
            parts = line[at:].split()
            if len(parts) != 5:
                continue
            _, sig, address, offset, data = parts
            key = (sig, address)
            if key not in tables:
                tables[key] = {}
                order.append(key)
            tables[key][int(offset, 16)] = bytes.fromhex(data)
    os.makedirs(out, exist_ok=True)
    seen = {}
    for sig, address in order:
        chunks = tables[(sig, address)]
        data = b"".join(chunks[o] for o in sorted(chunks))
        seen[sig] = seen.get(sig, 0) + 1
        name = sig if seen[sig] == 1 else f"{sig}-{seen[sig]}"
        path = os.path.join(out, name + ".aml")
        with open(path, "wb") as f:
            f.write(data)
        print(f"{path}: {len(data)} bytes (from {address})")


if __name__ == "__main__":
    main()
