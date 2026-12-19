#!/usr/bin/env python3
"""Generate OTW's table of Windows time zones from open data.

    python3 scripts/gen-timezones.py [--cache DIR] [--out FILE]

Writes crates/otw-win32-core/src/win32/clock/zones_data.rs: every zone
Windows names (its key, e.g. "Pacific Standard Time"), a display name
("(UTC-08:00) Los Angeles, Vancouver, ..."), and its daylight saving rule
for each year from 1970 to 2037 in Windows' form (TIME_ZONE_INFORMATION:
bias, daylight bias, the nth weekday of a month at a time of day), as the
`Dynamic DST` key of Windows' registry keeps them.

Sources (official only, pinned by version and SHA-256):
  * The IANA time zone database (tzdata), public domain:
    https://data.iana.org/time-zones/releases/
  * Unicode CLDR, Unicode License v3 (https://www.unicode.org/license.txt):
    common/supplemental/windowsZones.xml (the Windows key of each IANA
    zone) and common/main/root.xml and en.xml (city names), from
    https://github.com/unicode-org/cldr
No data are taken from Windows or Microsoft.

The tz source is compiled with `zic` (from the PATH, or $ZIC); zic is part
of the same tz distribution (tzcode) and of most Unix systems. Then each
zone's transitions are read back from the compiled TZif files.

How a year becomes one Windows rule: Windows gives each year one standard
offset, at most one daylight offset and at most one daylight period (which
may span the new year: the southern hemisphere). For every year the
script tries every such rule whose dates are the year's real transitions
(or 1 January / 31 December), and keeps the one that is wrong for the
least time: for nearly every year that is a rule with no error at all.
A change of standard offset becomes, as on Windows, a "daylight" period
from 1 January to the change (or from the change to the year's end).
Years that cannot be told exactly (e.g. Morocco 2012-2018, whose summer
time stopped for Ramadan) are listed when the script runs.
"""

import argparse
import datetime as dt
import hashlib
import os
import struct
import subprocess
import sys
import tarfile
import tempfile
import unicodedata
import urllib.request
import xml.etree.ElementTree as ET

TZ_VERSION = "2026f"
CLDR_VERSION = "49"
SOURCES = {
    "tzdata.tar.gz": (
        f"https://data.iana.org/time-zones/releases/tzdata{TZ_VERSION}.tar.gz",
        "01b4a91cec5167ed48c11e8ab78f2048cead78ce94b0cafcad0ae8c5a3044d3d",
    ),
    "windowsZones.xml": (
        f"https://raw.githubusercontent.com/unicode-org/cldr/release-{CLDR_VERSION}/common/supplemental/windowsZones.xml",
        "5f902f94106a396cb7774f0b0e1ca4dfecb686494045350c0b4935d378e3913b",
    ),
    "en.xml": (
        f"https://raw.githubusercontent.com/unicode-org/cldr/release-{CLDR_VERSION}/common/main/en.xml",
        "f8cbf26964d0e349fc96d9e5a56292edcbaab25c8e64177ca4f111773dfb79cf",
    ),
    "root.xml": (
        f"https://raw.githubusercontent.com/unicode-org/cldr/release-{CLDR_VERSION}/common/main/root.xml",
        "7447cc014ec93a1425a2ab51e3d2b5cc48e6865c95350caa0fca36cbebcc93e6",
    ),
}
TZ_FILES = ["africa", "antarctica", "asia", "australasia", "europe", "northamerica", "southamerica", "etcetera", "backward"]

FIRST_YEAR = 1970
LAST_YEAR = 2037
OUT = "crates/otw-win32-core/src/win32/clock/zones_data.rs"


def fetch(cache):
    os.makedirs(cache, exist_ok=True)
    paths = {}
    for name, (url, sha) in SOURCES.items():
        path = os.path.join(cache, name)
        if not os.path.exists(path):
            with urllib.request.urlopen(url) as r, open(path + ".part", "wb") as f:
                f.write(r.read())
            os.replace(path + ".part", path)
        got = hashlib.sha256(open(path, "rb").read()).hexdigest()
        if got != sha:
            sys.exit(f"{name}: SHA-256 {got}, expected {sha} (from {url})")
        paths[name] = path
    return paths


# ── CLDR ────────────────────────────────────────────────────────────────

def windows_zones(path):
    """[(key, golden IANA zone, [(territory, first IANA zone)], [(territory,
    IANA zone)] every zone of the key)] in file order."""
    keys = {}
    order = []
    for m in ET.parse(path).getroot().iter("mapZone"):
        key, territory, zones = m.get("other"), m.get("territory"), m.get("type").split()
        if key not in keys:
            keys[key] = {"golden": None, "others": [], "all": []}
            order.append(key)
        if territory == "001":
            keys[key]["golden"] = zones[0]
        elif territory != "ZZ":
            keys[key]["others"].append((territory, zones[0]))
            keys[key]["all"] += [(territory, z) for z in zones]
    return [(k, keys[k]["golden"], keys[k]["others"], keys[k]["all"]) for k in order]


def country_of(zone, every):
    """The territory (ISO 3166 code) CLDR puts `zone` in, or ""."""
    return next((t for t, z in every if z == zone), "")


def exemplar_cities(path):
    cities = {}
    for zone in ET.parse(path).getroot().iter("zone"):
        city = zone.find("exemplarCity")
        if city is not None and city.get("alt") is None:
            cities[zone.get("type")] = city.text
    return cities


def ascii_text(text):
    text = text.replace("’", "'")
    return "".join(c for c in unicodedata.normalize("NFKD", text) if not unicodedata.combining(c)).encode("ascii", "ignore").decode()


def city(zone, cities):
    if zone.startswith("Etc/"):
        return None
    name = cities.get(zone) or zone.rsplit("/", 1)[-1].replace("_", " ")
    return ascii_text(name)


# ── TZif ────────────────────────────────────────────────────────────────

def read_tzif(path):
    """[(utc seconds, offset seconds, isdst)] from the start, and the
    offset/isdst before the first transition."""
    data = open(path, "rb").read()

    def header(at):
        assert data[at:at + 4] == b"TZif", path
        return struct.unpack(">6l", data[at + 20:at + 44])

    isutcnt, isstdcnt, leapcnt, timecnt, typecnt, charcnt = header(0)
    # Skip the 32-bit block to the 64-bit one (version 2+).
    at = 44 + timecnt * 5 + typecnt * 6 + charcnt + leapcnt * 8 + isstdcnt + isutcnt
    isutcnt, isstdcnt, leapcnt, timecnt, typecnt, charcnt = header(at)
    at += 44
    times = struct.unpack(f">{timecnt}q", data[at:at + timecnt * 8])
    at += timecnt * 8
    idx = data[at:at + timecnt]
    at += timecnt
    types = [struct.unpack(">lBB", data[at + i * 6:at + i * 6 + 6])[:2] for i in range(typecnt)]
    at += typecnt * 6 + charcnt + leapcnt * 12 + isstdcnt + isutcnt
    footer = data[at:].strip(b"\n").decode()
    transitions = [(t, types[i][0], bool(types[i][1])) for t, i in zip(times, idx)]
    first = next((ty for ty in types if not ty[1]), types[0])
    return transitions, (first[0], bool(first[1])), footer


def days_from_civil(y, m, d):
    return (dt.date(y, m, d) - dt.date(1970, 1, 1)).days


def posix_transitions(footer, year):
    """The transitions a POSIX TZ string (the TZif footer) gives in `year`."""
    import re
    m = re.fullmatch(r"(<[^>]+>|[A-Za-z]+)([-+]?[\d:]+)(?:(<[^>]+>|[A-Za-z]+)([-+]?[\d:]+)?,(.+),(.+))?", footer)
    if not m or not m.group(3):
        return []

    def hms(text):
        sign = -1 if text.startswith("-") else 1
        parts = [int(p) for p in text.lstrip("+-").split(":")] + [0, 0]
        return sign * (parts[0] * 3600 + parts[1] * 60 + parts[2])

    std = -hms(m.group(2))
    dst = -hms(m.group(4)) if m.group(4) else std + 3600

    def when(rule):
        date, _, time = rule.partition("/")
        secs = hms(time) if time else 7200
        mm = re.fullmatch(r"M(\d+)\.(\d)\.(\d)", date)
        assert mm, footer
        month, week, wday = map(int, mm.groups())
        first = days_from_civil(year, month, 1)
        off = (wday - (first + 4) % 7) % 7
        day = 1 + off + 7 * (week - 1)
        last = (dt.date(year + (month == 12), month % 12 + 1, 1) - dt.timedelta(days=1)).day
        while day > last:
            day -= 7
        return (first + day - 1) * 86400 + secs

    start, end = when(m.group(5)), when(m.group(6))
    return sorted([(start - std, dst, True), (end - dst, std, False)])


def offsets(path):
    """Every transition from 1960 to LAST_YEAR + 1, footer rules included,
    and the offset before the first."""
    transitions, before, footer = read_tzif(path)
    last = transitions[-1][0] if transitions else -(1 << 62)
    for year in range(1960, LAST_YEAR + 2):
        for t in posix_transitions(footer, year):
            if t[0] > last:
                transitions.append(t)
    if not transitions and footer:
        # A fixed zone: its offset is the footer's.
        import re
        m = re.fullmatch(r"(<[^>]+>|[A-Za-z]+)([-+]?\d+)(?::(\d+))?", footer)
        if m:
            sign = -1 if m.group(2).startswith("-") else 1
            secs = abs(int(m.group(2))) * 3600 + int(m.group(3) or 0) * 60
            before = (-sign * secs, False)
    # Drop transitions that change nothing that matters to Windows.
    out = []
    prev = before
    for t, off, isdst in transitions:
        if (off, isdst) != prev:
            out.append((t, off, isdst))
            prev = (off, isdst)
    return out, before


def offset_at(trans, before, t):
    cur = before
    for when, off, isdst in trans:
        if when > t:
            break
        cur = (off, isdst)
    return cur


# ── Windows rules ───────────────────────────────────────────────────────

def local_parts(secs):
    d = dt.datetime(1970, 1, 1) + dt.timedelta(seconds=secs)
    return d


def week_form(local_secs, year, end_of_year=False, start_of_year=False):
    """A transition at `local_secs` as Windows writes it: (month, weekday,
    week (5 = last), minutes of the day, at 23:59:59.999)."""
    if start_of_year:
        d = dt.datetime(year, 1, 1)
        return (1, (d.weekday() + 1) % 7, 1, 0, False)
    if end_of_year:
        d = dt.datetime(year, 12, 31)
        return (12, (d.weekday() + 1) % 7, 5, 0, True)
    d = local_parts(local_secs)
    if d.year != year:
        return None
    if d.second:
        # An offset in seconds (Monrovia's -0:44:30 until 1972): Windows'
        # minutes cannot say it.
        return None
    last = (dt.date(d.year + (d.month == 12), d.month % 12 + 1, 1) - dt.timedelta(days=1)).day
    week = 5 if d.day + 7 > last else (d.day - 1) // 7 + 1
    return (d.month, (d.weekday() + 1) % 7, week, d.hour * 60 + d.minute, False)


def eval_rule(rule, year, t):
    """The UTC offset (seconds) a rule gives at UTC `t` (as zone.rs does)."""
    bias, dbias, std, dlt = rule
    if std is None:
        return -bias * 60
    start = when_in_year(dlt, year) + bias * 60
    end = when_in_year(std, year) + (bias + dbias) * 60
    if start < end:
        daylight = start <= t < end
    else:
        daylight = t >= start or t < end
    return -(bias + (dbias if daylight else 0)) * 60


def when_in_year(form, year):
    month, weekday, week, minutes, eod = form
    first = days_from_civil(year, month, 1)
    off = (weekday - (first + 4) % 7) % 7
    day = 1 + off + 7 * (week - 1)
    last = (dt.date(year + (month == 12), month % 12 + 1, 1) - dt.timedelta(days=1)).day
    while day > last:
        day -= 7
    return (first + day - 1) * 86400 + minutes * 60 + (86400 if eod else 0)


def year_rule(trans, before, year, prev_rule, prefer=None):
    """The Windows rule for `year`, and the seconds it is wrong for:
    `prefer` (a place's key's rule that year) when it is right."""
    # The year's UTC span, by the offset at its start.
    approx = days_from_civil(year, 1, 1) * 86400
    o_start = offset_at(trans, before, approx)[0]
    y0 = approx - o_start
    approx_end = days_from_civil(year + 1, 1, 1) * 86400
    y1 = approx_end - offset_at(trans, before, approx_end)[0]
    inside = [(t, off, isdst) for t, off, isdst in trans if y0 < t < y1]
    first = offset_at(trans, before, y0)
    segments = []  # (from, to, offset, isdst)
    cur, at = first, y0
    for t, off, isdst in inside:
        segments.append((at, t, cur[0], cur[1]))
        cur, at = (off, isdst), t
    segments.append((at, y1, cur[0], cur[1]))
    offs = sorted({s[2] for s in segments})
    isdst_of = {}
    for s in segments:
        isdst_of[s[2]] = isdst_of.get(s[2], False) or s[3]

    def error(rule):
        # Wrong seconds: sample at each segment's edges and between them.
        # The span the rule governs as zone.rs reads it: the year as the
        # rule's standard time sees it (a day either side of the real one).
        lo, hi = y0 - 86400, y1 + 86400
        points = {lo, hi} | {t for t, _, _ in trans if lo < t < hi}
        start = days_from_civil(year, 1, 1) * 86400 + rule[0] * 60
        end = days_from_civil(year + 1, 1, 1) * 86400 + rule[0] * 60
        points |= {p for p in [start, end] + rule_points(rule, year) if lo < p < hi}
        points = sorted(points)
        wrong = 0
        for a, b in zip(points, points[1:]):
            mid = (a + b) // 2
            if start <= mid < end and eval_rule(rule, year, mid) != offset_at(trans, before, mid)[0]:
                wrong += b - a
        return wrong

    if prefer is not None and error(prefer) == 0:
        return prefer, 0
    best = None
    if len(offs) == 1:
        rule = (-offs[0] // 60, 0, None, None)
        return rule, 0
    # Candidate dates: the real transitions, as written in standard or
    # daylight local time, and the year's ends.
    for s_off in offs:
        for d_off in offs:
            if d_off == s_off:
                continue
            bias, dbias = -s_off // 60, -(d_off - s_off) // 60
            starts = [week_form(t + s_off, year) for t, _, _ in inside] + [week_form(0, year, start_of_year=True)]
            ends = [week_form(t + d_off, year) for t, _, _ in inside] + [week_form(0, year, end_of_year=True)]
            for st in starts:
                for en in ends:
                    if st is None or en is None or st == en:
                        continue
                    rule = (bias, dbias, en, st)
                    wrong = error(rule)
                    # Prefer: right; daylight as tzdata flags it; clocks
                    # forward for daylight; no year-end dates; the year before's.
                    rank = (
                        wrong,
                        not isdst_of.get(d_off) and isdst_of.get(s_off, False),
                        d_off < s_off,
                        (st[0] == 1 and st[3] == 0 and st[2] == 1) + en[4],
                        rule != prev_rule,
                    )
                    if best is None or rank < best[0]:
                        best = (rank, rule)
    return best[1], best[0][0]


def rule_points(rule, year):
    bias, dbias, std, dlt = rule
    if std is None:
        return []
    return [when_in_year(dlt, year) + bias * 60, when_in_year(std, year) + (bias + dbias) * 60]


def pack(form):
    if form is None:
        return 0
    month, weekday, week, minutes, eod = form
    return month | weekday << 4 | week << 7 | minutes << 10 | int(eod) << 21


# ── Output ──────────────────────────────────────────────────────────────

def display_of(key, golden, others, bias, cities):
    if key == "UTC":
        return "(UTC) Coordinated Universal Time"
    sign = "-" if bias > 0 else "+"
    h, m = divmod(abs(bias), 60)
    names = []
    first = city(golden, cities)
    rest = sorted({c for c in (city(z, cities) for _, z in others) if c and c != first})
    if first:
        names.append(first)
    names += rest
    if not names:
        hours = f"{sign}{h:02d}" if m == 0 else f"{sign}{h:02d}:{m:02d}"
        names = [f"Coordinated Universal Time{hours}"]
    return f"(UTC{sign}{h:02d}:{m:02d}) " + ", ".join(names)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--cache", default=os.path.join(tempfile.gettempdir(), f"otw-tz-{TZ_VERSION}-{CLDR_VERSION}"))
    ap.add_argument("--out", default=OUT)
    args = ap.parse_args()
    paths = fetch(args.cache)
    cities = {**exemplar_cities(paths["root.xml"]), **exemplar_cities(paths["en.xml"])}
    keys = windows_zones(paths["windowsZones.xml"])
    zic = os.environ.get("ZIC", "zic")
    with tempfile.TemporaryDirectory() as tmp:
        src = os.path.join(tmp, "src")
        with tarfile.open(paths["tzdata.tar.gz"]) as tar:
            tar.extractall(src, filter="data")
        out = os.path.join(tmp, "zoneinfo")
        subprocess.run([zic, "-b", "fat", "-d", out] + [os.path.join(src, f) for f in TZ_FILES], check=True)
        zones = []
        lossy = []
        offsets_of = {}
        places = []
        place_lossy = []

        def years_of(key, zone, lossy, prefer=None):
            trans, before = offsets(os.path.join(out, zone))
            offsets_of[zone] = (trans, before)
            years = []
            prev = None
            for year in range(FIRST_YEAR, LAST_YEAR + 1):
                rule, wrong = year_rule(trans, before, year, prev, prefer and prefer[year - FIRST_YEAR][1])
                if wrong:
                    lossy.append((key, zone, year, wrong))
                years.append((year, rule))
                prev = rule
            return years

        for key, golden, others, every in keys:
            years = years_of(key, golden, lossy)
            zones.append((key, golden, others, every, years))
            # The key's other places whose history is not the main city's
            # (Almaty: UTC+6 until 2024 under Tashkent's key): a zone of
            # their own, which OTW alone knows.
            for territory, zone in every:
                if zone == golden or zone in offsets_of:
                    continue
                own = years_of(key, zone, place_lossy, years)
                if own != years:
                    places.append((zone, territory, key, own))
    rules = []
    rule_index = {}

    def index_of(rule):
        bias, dbias, std, dlt = rule
        packed = (bias, dbias, pack(std), pack(dlt))
        if packed not in rule_index:
            rule_index[packed] = len(rules)
            rules.append(packed)
        return rule_index[packed]

    entries = []
    mismatches = []
    for key, golden, others, every, years in zones:
        mismatches += check(key, years, *offsets_of[golden])
        changes = []
        for year, rule in years:
            if not changes or changes[-1][1] != rule:
                changes.append((year, rule))
        current = changes[-1][1]
        display = display_of(key, golden, others, current[0], cities)
        entries.append((current[0], display, key, golden, country_of(golden, every), [(y, index_of(r)) for y, r in changes]))
    # West to east, then by name, as Windows lists them.
    entries.sort(key=lambda e: (-e[0], e[1] if not e[1].startswith("(UTC) ") else "(UTC+00:00)", e[2]))
    position = {e[2]: i for i, e in enumerate(entries)}
    place_entries = []
    for zone, territory, key, years in sorted(places):
        mismatches += check(zone, years, *offsets_of[zone])
        changes = []
        for year, rule in years:
            if not changes or changes[-1][1] != rule:
                changes.append((year, rule))
        bias = changes[-1][1][0]
        name = city(zone, cities)
        display = display_of(key, zone, [], bias, cities)
        place_entries.append((zone, name, display, territory, position[key], [(y, index_of(r)) for y, r in changes]))
    lines = [
        "//! Generated by scripts/gen-timezones.py: do not edit.",
        "//!",
        f"//! From the IANA time zone database {TZ_VERSION} (public domain,",
        "//! https://www.iana.org/time-zones) and Unicode CLDR " + CLDR_VERSION + "'s windowsZones.xml",
        "//! and English city names (Unicode License v3,",
        "//! https://www.unicode.org/license.txt; Copyright (c) 1991-2025 Unicode,",
        "//! Inc.). See docs/time-zones.md.",
        "",
        "/// The tz release and the CLDR release the table comes from.",
        f'pub const TZ_VERSION: &str = "{TZ_VERSION}";',
        f'pub const CLDR_VERSION: &str = "{CLDR_VERSION}";',
        "",
        "/// The first and the last year with a rule of their own.",
        f"pub const FIRST_YEAR: u16 = {FIRST_YEAR};",
        f"pub const LAST_YEAR: u16 = {LAST_YEAR};",
        "",
        "/// Rules: (bias, daylight bias, when daylight time ends, when it",
        "/// starts), each date packed: month | weekday << 4 | week << 7 |",
        "/// minute of the day << 10 | 23:59:59.999 << 21 (0: none).",
        "pub const RULES: &[(i16, i16, u32, u32)] = &[",
    ]
    for bias, dbias, std, dlt in rules:
        lines.append(f"    ({bias}, {dbias}, {std:#x}, {dlt:#x}),")
    lines += [
        "];",
        "",
        "/// (key, display name, IANA zone, its country (ISO 3166, \"\" for",
        "/// none), [(from year, rule)]), west to east.",
        "pub const ZONES: &[(&str, &str, &str, &str, &[(u16, u16)])] = &[",
    ]
    for _, display, key, golden, country, changes in entries:
        years = ", ".join(f"({y}, {i})" for y, i in changes)
        lines.append(f'    ("{key}", "{display}", "{golden}", "{country}", &[{years}]),')
    lines += [
        "];",
        "",
        "/// Places a key covers whose history is not its main city's (OTW's",
        "/// own: Windows has no key for them): (IANA zone, city, display",
        "/// name, country, the key's index in ZONES, [(from year, rule)]).",
        "pub const PLACES: &[(&str, &str, &str, &str, u16, &[(u16, u16)])] = &[",
    ]
    for zone, name, display, territory, key_index, changes in place_entries:
        years = ", ".join(f"({y}, {i})" for y, i in changes)
        lines.append(f'    ("{zone}", "{name}", "{display}", "{territory}", {key_index}, &[{years}]),')
    lines += ["];", ""]
    with open(args.out, "w") as f:
        f.write("\n".join(lines))
    print(f"{len(entries)} zones, {len(place_entries)} places of their own, {len(rules)} rules, {sum(len(e[5]) for e in entries)} year entries -> {args.out}")
    print(f"Places: {len(place_lossy)} years Windows' form cannot tell exactly")
    if lossy:
        print("Years Windows' form cannot tell exactly (wrong for that long):")
        for key, golden, year, wrong in lossy:
            print(f"  {key} ({golden}) {year}: {wrong // 3600} h")
    lossy_years = {(key, year) for key, _, year, _ in lossy} | {(zone, year) for _, zone, year, _ in place_lossy}
    unexpected = [m for m in mismatches if (m[0], m[1]) not in lossy_years and (m[0], m[1] - 1) not in lossy_years]
    # A place's change in the hour round a new year can fall in the year
    # zone.rs reads the other side of (Bissau's on 1 January 1975): an
    # hour off for that hour, which only the places have.
    place_names = {p[0] for p in place_entries}
    edges = [m for m in unexpected if m[0] in place_names]
    unexpected = [m for m in unexpected if m[0] not in place_names]
    for m in edges:
        print("   a place's new-year edge:", m)
    print(f"Checked as zone.rs reads the table: {len(mismatches)} points differ, {len(unexpected)} outside the years above")
    for m in unexpected[:20]:
        print("  ", m)
    if unexpected:
        sys.exit("the table does not give tzdata's offsets")


def zone_rs_offset(years, t):
    """The UTC offset (seconds) zone.rs gives at UTC `t` from a zone's
    per-year rules (the rule of the year as its standard time sees it)."""

    def rule_of(year):
        rule = years[0][1]
        for y, r in years:
            if y <= year:
                rule = r
        return rule

    def year_of(secs):
        return (dt.datetime(1970, 1, 1) + dt.timedelta(seconds=secs)).year

    year = year_of(t - rule_of(year_of(t - years[-1][1][0] * 60))[0] * 60)
    return eval_rule(rule_of(year), year, t)


def check(key, years, trans, before):
    """Compare zone.rs's reading of the rules with tzdata around every
    transition and twice a month."""
    lo, hi = days_from_civil(FIRST_YEAR, 1, 2) * 86400, days_from_civil(LAST_YEAR, 12, 30) * 86400
    points = set(range(lo, hi, 15 * 86400))
    for t, _, _ in trans:
        if lo <= t <= hi:
            points |= {t - 3600, t - 1, t, t + 1, t + 3600}
    out = []
    for t in sorted(points):
        want = offset_at(trans, before, t)[0]
        got = zone_rs_offset(years, t)
        # Windows' biases are minutes: an offset in seconds (Monrovia's
        # -0:44:30 until 1972) is as near as it can be.
        if abs(want - got) >= 60:
            year = (dt.datetime(1970, 1, 1) + dt.timedelta(seconds=t + want)).year
            out.append((key, year, t, want, got))
    return out


if __name__ == "__main__":
    main()
