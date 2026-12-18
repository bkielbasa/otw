#!/usr/bin/env python3
"""Generate crates/otw-win32-core/src/win32/kbdlayout/tables.rs (#693, #701)
from Windows' keyboard layouts as MSKLC source (.klc) files and OTW's own
key names (scripts/kbdkeynames.py).

The .klc files are the ones kbdlayout.info exports for each of Windows'
KBD*.DLL ("KLC text file", https://kbdlayout.info/kbdgr/download/klc):
the DLL's own tables, written as Microsoft's Keyboard Layout Creator reads
them. For each layout this takes

* LAYOUT: each key's scan code, virtual key, Caps Lock attribute (CAPLOK 1,
  SGCAPS, CAPLOKALTGR 4) and what it types alone, with Shift, AltGr
  (Ctrl+Alt, shift state 6) and Shift+AltGr (7), dead keys marked '@'; an
  SGCAPS key's next line (`-1 -1`) is what Caps Lock makes of it; the
  keypad's decimal key (scan 0x53) is kept apart (`decimal`);
* DEADKEY: what each dead key makes of the next character;
* ATTRIBUTES: whether the right Alt key is AltGr.

That is all that comes from the .klc: the mappings. The .klc's KEYNAME,
KEYNAME_EXT and KEYNAME_DEAD sections (Windows' own key names) are
skipped. GetKeyNameText's names in the generated file are OTW's own,
written by hand in scripts/kbdkeynames.py (in the layout's language;
the keypad's decimal key named with the character the .klc says it
types, the right Alt as AltGr where the .klc says so, a name for each
dead key the .klc has).

The Ctrl columns (shift states 2 and 3: control characters) are left out:
OTW makes those itself.

usage: scripts/gen-kbdtables.py KLC_DIR > crates/otw-win32-core/src/win32/kbdlayout/tables.rs
(KLC_DIR holds kbdus.klc, kbdgr.klc, ... as downloaded, UTF-16.)
"""

import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import kbdkeynames  # noqa: E402 (OTW's own key names, next to this script)

# The DLLs, in the order the tables are written.
DLLS = ["kbdus", "kbduk", "kbdgr", "kbdfr", "kbdpl1", "kbdsp", "kbdit", "kbdsg", "kbdsf", "kbdda", "kbdno", "kbdsw", "kbdfi", "kbdcz", "kbdhu", "kbdpl", "kbdru", "kbdusx"]

VKS = {
    "SPACE": 0x20,
    "DECIMAL": 0x6E,
    "OEM_1": 0xBA,
    "OEM_PLUS": 0xBB,
    "OEM_COMMA": 0xBC,
    "OEM_MINUS": 0xBD,
    "OEM_PERIOD": 0xBE,
    "OEM_2": 0xBF,
    "OEM_3": 0xC0,
    "OEM_4": 0xDB,
    "OEM_5": 0xDC,
    "OEM_6": 0xDD,
    "OEM_7": 0xDE,
    "OEM_8": 0xDF,
    "OEM_102": 0xE2,
}

# Shift states to the four levels OTW keeps.
LEVELS = {0: 0, 1: 1, 6: 2, 7: 3}


def vk_of(name):
    if len(name) == 1 and (name.isdigit() or "A" <= name <= "Z"):
        return ord(name)
    return VKS[name]


def char_of(field):
    """A LAYOUT field: (character or None, dead)."""
    dead = field.endswith("@")
    field = field.rstrip("@")
    if field == "-1":
        return None, False
    if len(field) == 1:
        return field, dead
    return chr(int(field, 16)), dead


def rust_char(c):
    if c is None:
        return "'\\0'"
    o = ord(c)
    if c == "'":
        return "'\\''"
    if c == "\\":
        return "'\\\\'"
    if 0x20 <= o < 0x7F or (0xA0 < o and o not in (0xAD,) and not (0x300 <= o < 0x370) and o != 0x2007):
        return f"'{c}'"
    return f"'\\u{{{o:x}}}'"


def rust_str(s):
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def parse(path):
    text = open(path, encoding="utf-16").read().replace("\r", "")
    lines = [line.split("//")[0].rstrip() for line in text.split("\n")]
    out = {"keys": [], "dead": [], "altgr": False, "decimal": "."}
    section = None
    states = []
    dead = None
    for raw in lines:
        if not raw.strip():
            continue
        words = raw.split()
        head = words[0]
        if head in ("KBD", "COPYRIGHT", "COMPANY", "LOCALENAME", "LOCALEID", "VERSION", "ENDKBD"):
            section = None
            continue
        # (KEYNAME, KEYNAME_EXT and KEYNAME_DEAD, Windows' key names, are
        # skipped: the names are OTW's, kbdkeynames.py.)
        if head in ("ATTRIBUTES", "SHIFTSTATE", "LAYOUT", "KEYNAME", "KEYNAME_EXT", "KEYNAME_DEAD", "LIGATURE", "DESCRIPTIONS", "LANGUAGENAMES"):
            section = head
            continue
        if head == "DEADKEY":
            section = "DEADKEY"
            dead = (chr(int(words[1], 16)), [])
            out["dead"].append(dead)
            continue
        if section == "ATTRIBUTES":
            if head == "ALTGR":
                out["altgr"] = True
        elif section == "SHIFTSTATE":
            states.append(int(head))
        elif section == "LAYOUT":
            if head == "-1":
                # The SGCAPS key's characters with Caps Lock.
                key = out["keys"][-1]
                for i, field in enumerate(words[3:5]):
                    c, d = char_of(field)
                    key["sg"][i] = c
                    if d:
                        key["dead"] |= 1 << (4 + i)
                continue
            scan, vk, cap = int(head, 16), vk_of(words[1]), words[2]
            caps = 2 if cap == "SGCap" else int(cap)
            chars, deadbits = [None] * 4, 0
            for state, field in zip(states, words[3:]):
                if state not in LEVELS:
                    continue
                c, d = char_of(field)
                chars[LEVELS[state]] = c
                if d and c is not None:
                    deadbits |= 1 << LEVELS[state]
            if scan == 0x53:
                out["decimal"] = chars[0]
                continue
            out["keys"].append({"scan": scan, "vk": vk, "caps": caps, "chars": chars, "dead": deadbits, "sg": [None, None]})
        elif section == "DEADKEY":
            base, composed = words[0], words[1].rstrip("@")
            dead[1].append((chr(int(base, 16)), chr(int(composed, 16))))
    return out


def main():
    klc_dir = sys.argv[1]
    layouts = {dll: parse(os.path.join(klc_dir, dll + ".klc")) for dll in DLLS}
    for dll, t in layouts.items():
        t["names"], t["ext"], t["dead_names"] = kbdkeynames.names(dll, t["decimal"], t["altgr"], [accent for accent, _ in t["dead"]])
    print("//! Windows' keyboard layouts (#693, #701), generated by")
    print("//! scripts/gen-kbdtables.py from the KBD*.DLL tables as MSKLC source")
    print("//! (kbdlayout.info's .klc of each): each key's scan code, virtual key,")
    print("//! Caps Lock attribute and characters, and the dead keys' compositions.")
    print("//! GetKeyNameText's names are OTW's own (scripts/kbdkeynames.py), not")
    print("//! Windows'. Do not edit by hand.")
    print()
    print("use super::{Key, KeyNames, Table};")
    print()
    print("const fn k(scan: u8, vk: u8, caps: u8, chars: [char; 4], dead: u8, sg: [char; 2]) -> Key {")
    print("    Key { scan, vk, caps, chars, dead, sg }")
    print("}")
    print()
    print("const N: char = '\\0';")
    print()
    # Name tables are shared where they are the same.
    name_consts = {}
    for dll in DLLS:
        t = layouts[dll]
        key = (tuple(t["names"]), tuple(t["ext"]), tuple(t["dead_names"]))
        if key in name_consts:
            continue
        const = dll.upper() + "_NAMES"
        name_consts[key] = const
        print(f"const {const}: KeyNames = KeyNames {{")
        print("    plain: &[" + ", ".join(f"(0x{s:02x}, {rust_str(n)})" for s, n in t["names"]) + "],")
        print("    ext: &[" + ", ".join(f"(0x{s:02x}, {rust_str(n)})" for s, n in t["ext"]) + "],")
        print("    dead: &[" + ", ".join(f"({rust_char(c)}, {rust_str(n)})" for c, n in t["dead_names"]) + "],")
        print("};")
        print()
    for dll in DLLS:
        t = layouts[dll]
        up = dll.upper()
        print(f"pub const {up}: Table = Table {{")
        print(f"    altgr: {'true' if t['altgr'] else 'false'},")
        print(f"    decimal: {rust_char(t['decimal'])},")
        print("    keys: &[")
        for key in t["keys"]:
            chars = ", ".join("N" if c is None else rust_char(c) for c in key["chars"])
            sg = ", ".join("N" if c is None else rust_char(c) for c in key["sg"])
            print(f"        k(0x{key['scan']:02x}, 0x{key['vk']:02x}, {key['caps']}, [{chars}], {key['dead']}, [{sg}]),")
        print("    ],")
        print("    dead: &[")
        for accent, pairs in t["dead"]:
            body = ", ".join(f"({rust_char(b)}, {rust_char(c)})" for b, c in pairs)
            print(f"        ({rust_char(accent)}, &[{body}]),")
        print("    ],")
        key = (tuple(t["names"]), tuple(t["ext"]), tuple(t["dead_names"]))
        print(f"    names: &{name_consts[key]},")
        print("};")
        print()


if __name__ == "__main__":
    main()
