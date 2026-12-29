#!/usr/bin/env python3
"""How much kernel stack each function of the x86_64 kernel takes (#2748).

Reads the unwind data (.pdata, .xdata) of the built kernel and the linker's
map beside it: exact numbers for the release build, no VM.

  kernel-frames.py KERNEL.efi KERNEL.map                the largest frames
  kernel-frames.py KERNEL.efi KERNEL.map NAME...        the functions named so
  kernel-frames.py KERNEL.efi KERNEL.map --path A B...  the calls from A to B
                                                        and on, the way that
                                                        takes the most stack
                                                        among the shortest

--path may be given more than once. Only direct calls are followed for --path: name the function on each side of
a call through a trait object as two paths. A frame counts its return
address.
"""

import re
import struct
import sys

# `call rel32` and `jmp rel32`, and the functions each function reaches by
# them, as found.
CALL = re.compile(rb"[\xe8\xe9]")
CALLS = {}


def sections(image):
    pe = struct.unpack_from("<I", image, 0x3C)[0]
    count, optional = struct.unpack_from("<H", image, pe + 6)[0], struct.unpack_from("<H", image, pe + 20)[0]
    for index in range(count):
        at = pe + 24 + optional + 40 * index
        size, va, raw_size, raw = struct.unpack_from("<IIII", image, at + 8)
        yield image[at : at + 8].rstrip(b"\0").decode(), va, max(size, raw_size), raw, raw_size


def frame_size(memory, info):
    """The bytes a function's prologue takes, from its UNWIND_INFO."""
    total = 0
    while True:
        flags, count = memory[info] >> 3, memory[info + 2]
        index = 0
        while index < count:
            at = info + 4 + 2 * index
            operation, value = memory[at + 1] & 15, memory[at + 1] >> 4
            index += 1
            if operation == 0:
                total += 8
            elif operation == 1 and value == 0:
                total += 8 * struct.unpack_from("<H", memory, at + 2)[0]
                index += 1
            elif operation == 1:
                total += struct.unpack_from("<I", memory, at + 2)[0]
                index += 2
            elif operation == 2:
                total += 8 * value + 8
            elif operation in (4, 8):
                index += 1
            elif operation in (5, 9):
                index += 2
        if not flags & 4:
            return total
        info = struct.unpack_from("<I", memory, info + 4 + 2 * ((count + 1) & ~1) + 8)[0]


def plain(name):
    """A mangled Rust name's identifiers, joined (either mangling)."""
    parts, at = [], 0
    if name.startswith("_R"):
        # Crates' hashes and back references: no part of a name.
        name = re.sub(r"Cs[0-9A-Za-z]+_|B[0-9A-Za-z]*_|s[0-9A-Za-z]*_(?=\d)", "", name)
    while match := re.compile(r"\d+").search(name, at):
        length, start = int(match[0]), match.end()
        if name.startswith("_R") and name[start : start + 1] == "_":
            start += 1
        part = name[start : start + length]
        at = start + length
        if len(part) == length and re.fullmatch(r"[A-Za-z_$.][\w$.]*", part) and not re.fullmatch(r"h[0-9a-f]{16}", part):
            parts.append(part)
        else:
            at = match.end()
    return "::".join(parts) or name


def load(efi, map_file):
    image = open(efi, "rb").read()
    listed = list(sections(image))
    memory = bytearray(max(va + size for _, va, size, _, _ in listed))
    for _, va, _, raw, raw_size in listed:
        memory[va : va + raw_size] = image[raw : raw + raw_size]
    base, names = 0, {}
    for line in open(map_file, errors="replace"):
        if match := re.search(r"Preferred load address is ([0-9a-f]+)", line, re.I):
            base = int(match[1], 16)
        elif match := re.match(r"\s*[0-9a-f]{4}:[0-9a-f]{8}\s+(\S+)\s+([0-9a-f]{16})\s", line, re.I):
            names.setdefault(int(match[2], 16) - base, match[1])
    functions = {}
    for name, va, size, _, _ in listed:
        if name != ".pdata":
            continue
        for at in range(va, va + size - 11, 12):
            start, end, info = struct.unpack_from("<III", memory, at)
            if start and start in names:
                functions[start] = (end, frame_size(memory, info) + 8, plain(names[start]))
    return memory, functions


def calls(memory, functions, start):
    """The functions `start` calls or jumps to directly."""
    if start not in CALLS:
        CALLS[start] = found = set()
        for match in CALL.finditer(memory, start, functions[start][0] - 4):
            at = match.start()
            target = at + 5 + struct.unpack_from("<i", memory, at + 1)[0]
            if target in functions and target != start:
                found.add(target)
    return CALLS[start]


def path(memory, functions, sources, goals):
    """The shortest chain of calls from one of `sources` to one of `goals`,
    the largest in bytes among those as short."""
    best = {source: (functions[source][1], None) for source in sources}
    level = list(sources)
    while level:
        reached = {}
        for at in level:
            for target in calls(memory, functions, at):
                size = best[at][0] + functions[target][1]
                if target not in best and size > reached.get(target, (0, None))[0]:
                    reached[target] = (size, at)
        best.update(reached)
        ends = [target for target in reached if target in goals]
        if ends:
            at, chain = max(ends, key=lambda target: reached[target][0]), []
            while at is not None:
                chain.append(at)
                at = best[at][1]
            return chain[::-1]
        level = list(reached)
    return None


def main(arguments):
    if len(arguments) < 2:
        sys.exit(__doc__)
    memory, functions = load(*arguments[:2])
    wanted = arguments[2:]

    def matching(name):
        return [at for at, (_, _, full) in functions.items() if full == name or full.endswith("::" + name)]

    if wanted[:1] == ["--path"]:
        for names in " ".join(wanted[1:]).split("--path"):
            first, *others = names.split()
            total, sources = 0, matching(first)
            for name in others:
                chain = path(memory, functions, sources, set(matching(name)))
                if not chain:
                    print(f"no direct calls lead to {name}")
                    break
                for at in chain if total == 0 else chain[1:]:
                    print(f"{functions[at][1]:8} {functions[at][2]}")
                    total += functions[at][1]
                sources = [chain[-1]]
            print(f"{total:8} together")
        return
    shown = [f for f in functions.values() if not wanted or any(name in f[2] for name in wanted)]
    for _, size, name in sorted(shown, key=lambda f: -f[1])[:60]:
        print(f"{size:8} {name}")


if __name__ == "__main__":
    main(sys.argv[1:])
