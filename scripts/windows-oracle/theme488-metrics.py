#!/usr/bin/env python3
"""Make crates/otw-win32-controls/src/win32/uxtheme/metrics.rs from what
theme488.c measured on Windows Server 2022 (#488, #2768, #3112): for each class
OpenThemeData opens and each part IsThemePartDefined has (and part 0, the
class's own), GetThemePartSize's minimum, true and drawn sizes,
GetThemeMargins' sizing and content margins, GetThemeFont's font, the
roles of the part's text, fill and border colours (OTW draws in its own
colours; the roles say which properties Windows' style has and which of
OTW's colours they take), and TMT_BORDERSIZE where TMT_BGTYPE is
BT_BORDERFILL without TMT_CONTENTMARGINS. A state gets a row of its own
where any of these differs from state 1's. Sub-application classes
(Explorer::...) are left out there.

It also makes uxtheme/subapps.rs (#1047) from what theme488b.c measured of
the sub-application classes that differ from their base class
(testdata/theme488b-subapps-windows.txt, Server 2022, and the classes
only Server 2025 has from theme488b-subapps-windows2025.txt): the same
rows, with the roles of every part's colours (a part drawn dark, or with
light text, is drawn in OTW's dark look).

    python3 scripts/windows-oracle/theme488-metrics.py
"""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SOURCE = ROOT / "crates/otw-win32-core/src/win32/testdata/theme488-windows.txt"
TARGET = ROOT / "crates/otw-win32-controls/src/win32/uxtheme/metrics.rs"
SUBAPPS = [ROOT / "crates/otw-win32-controls/src/win32/testdata/theme488b-subapps-windows.txt",
           ROOT / "crates/otw-win32-controls/src/win32/testdata/theme488b-subapps-windows2025.txt"]
SUBAPPS_TARGET = ROOT / "crates/otw-win32-controls/src/win32/uxtheme/subapps.rs"

LINE = re.compile(
    r"\s*(?:part (?P<cls>\S+) (?P<part>\d+) def=(?P<def>\d)|state (?P<state>\d+)) min=(?P<min>\S+) true=(?P<true>\S+) "
    r"draw=(?P<draw>\S+) sizing=(?P<sizing>\S+) content=(?P<content>\S+) font=(?P<font>.+?) text=(?P<text>\S+) "
    r"fill=(?P<fill>\S+) border=(?P<border>\S+) glyph=\S+ bsize=(?P<bsize>\S+) bg=(?P<bg>\S+)(?: drawn=(?P<drawn>\S+))?$"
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


def fill(cls, text):
    if text == "-":
        return "Fill::None"
    if cls.startswith("DarkMode") and luminance(text) < 0x80:
        return "Fill::Dark"
    return "Fill::Field" if text == "#FFFFFF" else "Fill::Face"


def border(text):
    return "false" if text == "-" else "true"


def border_inset(m):
    return max(0, int(m["bsize"])) if m["bg"] == "1" and m["content"] == "-" else 0


def draw(m):
    if m["draw"].startswith("8"):
        return "Draw::Fails"
    if m["draw"] == "100x40":
        return "Draw::Rect"
    assert m["draw"] == m["true"], m.group(0)
    return "Draw::True"


def luminance(text):
    r, g, b = channels(text)
    return (r * 299 + g * 587 + b * 114) // 1000


def drawn_dark(cls, m):
    """Whether a dark-mode sub-application's part is drawn dark in the
    middle (on magenta: a see-through overlay is not dark), else has a
    dark fill colour."""
    if not cls.startswith("DarkMode"):
        return "false"
    centre = (m["drawn"] or "").split("/")[1:2]
    colour = centre[0] if centre and centre[0].startswith("#") else m["fill"]
    if colour == "-":
        return "false"
    r, g, b = channels(colour)
    if r - g > 0x40 and b - g > 0x40:
        return "false"
    return "true" if luminance(colour) < 0x80 else "false"


def variant_row(cls, part, state, defined, m):
    kind = draw(m) if m["draw"].startswith("8") or m["draw"] == "100x40" or m["draw"] == m["true"] else "Draw::True"
    return (
        f'    r("{cls}", {part}, {state}, {"true" if defined else "false"}, {size(m["min"])}, {size(m["true"])}, {kind}, '
        f'{margins(m["sizing"])}, {margins(m["content"])}, {font(m["font"])}, {ink(m["text"])}, {fill(cls, m["fill"])}, '
        f'{border(m["border"])}, {drawn_dark(cls, m)}, {border_inset(m)}),'
    )


def subapps():
    classes, rows = [], []
    for source in SUBAPPS:
        cls = part = defined = first = None
        for line in source.read_text().splitlines():
            if line.startswith("class "):
                name = line.split()[1]
                cls = name if "differs" in line and name not in classes else None
                if cls:
                    classes.append(cls)
                continue
            m = LINE.match(line)
            if not m or cls is None:
                continue
            if m["cls"]:
                part, defined = int(m["part"]), m["def"] == "1"
                first = variant_row(cls, part, 0, defined, m)
                rows.append(first)
            else:
                mine = variant_row(cls, part, int(m["state"]), defined, m)
                if mine.replace(f", {m['state']}, ", ", 0, ", 1) != first:
                    rows.append(mine)
    out = [
        "//! The sub-application classes of Windows' visual style that differ from",
        "//! their base class (#1047): `Explorer::TREEVIEW`, `DarkMode_Explorer::BUTTON`",
        "//! and the rest, what OpenThemeData opens for a class list naming one or",
        "//! for a window SetWindowTheme gave the sub-application. Their parts,",
        "//! sizes, margins and fonts as Windows measures them (Server 2022,",
        "//! scripts/windows-oracle/theme488b.c; the classes only Server 2025 has",
        "//! from it), and the roles of their colours: a dark-mode application's",
        "//! part Windows draws dark, or with light text, OTW draws in its own dark",
        "//! look. Made by",
        "//! scripts/windows-oracle/theme488-metrics.py from",
        "//! testdata/theme488b-subapps-windows*.txt: do not edit by hand.",
        "",
        "use super::parts::{r, Draw, Fill, Ink, Row};",
        "",
        "/// The sub-application classes, application and class as Windows names them.",
        f"pub const VARIANTS: [&str; {len(classes)}] = [",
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
    SUBAPPS_TARGET.write_text("\n".join(out))
    print(f"{len(classes)} sub-application classes, {len(rows)} rows", file=sys.stderr)


def row(cls, part, state, defined, m):
    return (
        f'    r("{cls}", {part}, {state}, {"true" if defined else "false"}, {size(m["min"])}, {size(m["true"])}, {draw(m)}, '
        f'{margins(m["sizing"])}, {margins(m["content"])}, {font(m["font"])}, {ink(m["text"])}, {fill(cls, m["fill"])}, '
        f'{border(m["border"])}, false, {border_inset(m)}),'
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
subapps()
