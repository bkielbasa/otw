#!/usr/bin/env python3
"""Make crates/otw-win32-core/src/win32/uxtheme/metrics.rs from what
theme488.c measured on Windows Server 2022 (#488): for each class
OpenThemeData opens and each part IsThemePartDefined has (and part 0, the
class's own), GetThemePartSize's minimum, true and drawn sizes,
GetThemeMargins' sizing and content margins and GetThemeFont's font, and
the role of the part's text and fill colours in the classes that are new
to OTW's style (OTW draws its own colours; the role says which of them). A state gets a row of its own where any of
these differs from state 1's. Sub-application classes (Explorer::...) are
left out.

    python3 scripts/windows-oracle/theme488-metrics.py
"""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SOURCE = ROOT / "crates/otw-win32-core/src/win32/testdata/theme488-windows.txt"
TARGET = ROOT / "crates/otw-win32-core/src/win32/uxtheme/metrics.rs"

LINE = re.compile(
    r"\s*(?:part (?P<cls>\S+) (?P<part>\d+) def=(?P<def>\d)|state (?P<state>\d+)) min=(?P<min>\S+) true=(?P<true>\S+) "
    r"draw=(?P<draw>\S+) sizing=(?P<sizing>\S+) content=(?P<content>\S+) font=(?P<font>.+?) text=(?P<text>\S+) "
    r"fill=(?P<fill>\S+) border=\S+ glyph=\S+ bsize=\S+ bg=\S+$"
)


def size(text):
    w, h = text.split("x")
    return f"({w}, {h})"


def margins(text):
    return "None" if text == "-" else f"Some([{text.replace(',', ', ')}])"


def font(text):
    if text == "-":
        return "None"
    face, height, weight, italic = text.split("/")
    assert face == "Segoe UI", face
    return f"Some(({height}, {weight}, {'true' if italic != '0' else 'false'}))"


def channels(text):
    return int(text[1:3], 16), int(text[3:5], 16), int(text[5:7], 16)


def ink(text):
    if text == "-":
        return "Ink::None"
    r, g, b = channels(text)
    if (r, g, b) == (0, 0, 0):
        return "Ink::Text"
    if min(r, g, b) >= 0xF0:
        return "Ink::OnDark"
    if b - r >= 0x30:
        return "Ink::Accent"
    return "Ink::Dim"


def fill(text):
    if text == "-":
        return "Fill::None"
    return "Fill::Field" if text == "#FFFFFF" else "Fill::Face"


def draw(m):
    if m["draw"].startswith("8"):
        return "Draw::Fails"
    if m["draw"] == "100x40":
        return "Draw::Rect"
    assert m["draw"] == m["true"], m.group(0)
    return "Draw::True"


# The classes OTW's style had before #488: they keep OTW's own looks, so
# their colours' roles are not kept.
OWN_LOOKS = {"BUTTON", "EDIT", "SCROLLBAR", "TAB", "PROGRESS", "TOOLBAR", "REBAR", "HEADER", "LISTVIEW", "TREEVIEW",
             "COMBOBOX", "STATUS", "SPIN", "TRACKBAR", "WINDOW", "TOOLTIP", "LISTBOX"}


def row(cls, part, state, defined, m):
    if cls in OWN_LOOKS:
        roles = "Ink::None, Fill::None"
    else:
        roles = f"{ink(m['text'])}, {fill(m['fill'])}"
    return (
        f'    r("{cls}", {part}, {state}, {"true" if defined else "false"}, {size(m["min"])}, {size(m["true"])}, {draw(m)}, '
        f'{margins(m["sizing"])}, {margins(m["content"])}, {font(m["font"])}, {roles}),'
    )


def main():
    text = SOURCE.read_text().split("== dark")[0]
    classes, rows = [], []
    cls = part = defined = first = None
    for line in text.splitlines():
        if line.startswith("class "):
            name = line.split()[1]
            cls = None if "::" in name or "open=1" not in line else name
            if cls:
                classes.append(cls)
            continue
        m = LINE.match(line)
        if not m or cls is None:
            continue
        if m["cls"]:
            part, defined = int(m["part"]), m["def"] == "1"
            first = row(cls, part, 0, defined, m)
            rows.append(first)
        else:
            mine = row(cls, part, int(m["state"]), defined, m)
            if mine.replace(f", {m['state']}, ", ", 0, ", 1) != first:
                rows.append(mine)
    out = [
        "//! What Windows' visual style measures for each class, part and state",
        "//! (Windows Server 2022, scripts/windows-oracle/theme488.c, #488): the",
        "//! classes OpenThemeData opens, the parts IsThemePartDefined has, their",
        "//! sizes, margins and fonts, and the role of their text and fill colours",
        "//! (OTW draws in its own). Made by scripts/windows-oracle/theme488-metrics.py",
        "//! from testdata/theme488-windows.txt: do not edit by hand.",
        "",
        "use super::parts::{r, Draw, Fill, Ink, Row};",
        "",
        "/// The classes Windows' style has (OpenThemeData gives a handle).",
        f"pub const CLASSES: [&str; {len(classes)}] = [",
    ]
    out += [f'    "{c}",' for c in classes]
    out += [
        "];",
        "",
        "/// Each part (state 0) and each state that differs from its part.",
        "#[rustfmt::skip]",
        "pub const ROWS: &[Row] = &[",
    ]
    out += rows
    out += ["];", ""]
    TARGET.write_text("\n".join(out))
    print(f"{len(classes)} classes, {len(rows)} rows", file=sys.stderr)


main()
