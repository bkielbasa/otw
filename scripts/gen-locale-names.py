#!/usr/bin/env python3
"""Generate crates/otw-win32-core/src/win32/nt6/locale_names.rs: the locales
Windows knows by name and by identifier (LCID), with the values that say
which locale each is (#114, #2298).

    scripts/gen-locale-names.py TABLE LCIDS [--run RUN] [--out FILE]

TABLE and LCIDS are what OTW's own probe scripts/windows-oracle/locale2298.c
printed on a Windows runner (its sections `table` and `lcids`; see
scripts/windows-oracle/notes/locale2298.md): for every locale
EnumSystemLocalesEx lists, the identifier LocaleNameToLCID gives its name,
what ResolveLocaleName makes of it and the GetLocaleInfoEx values kept
below; and for every identifier LCIDToLocaleName has a name for, that name,
the name with LOCALE_ALLOW_NEUTRAL_NAMES and what IsValidLocale says.

The probe's output is not kept in the repository; the generated table is
what is kept of it. Only names, codes, numbers and the languages' and
countries' names are taken; the date, time and number formats the probe
also prints are not.
"""

import argparse
import json
import os
import sys

# The probe's columns after the fixed ones (their LCTYPE in hex), and the
# ones the table keeps as text, in the order `locales::Field` names them.
TEXT_FIELDS = ["6D", "59", "5A", "67", "68", "3", "7", "5", "5B", "15", "14", "6E", "1001", "1002", "4", "8", "72", "73"]
FIELD_NAMES = [
    "Parent", "Iso639", "Iso3166", "Iso639Three", "Iso3166Three", "AbbrevLanguage", "AbbrevCountry", "CountryCode",
    "GeoId", "IntlSymbol", "Currency", "SortLocale", "EnglishLanguage", "EnglishCountry", "NativeLanguage",
    "NativeCountry", "EnglishDisplay", "NativeDisplay",
]


def rows(path):
    with open(path, encoding="utf-8") as f:
        return [line.rstrip("\n").split("\t") for line in f if line.strip() and not line.startswith("exit ")]


def value(text):
    """A GetLocaleInfoEx value as printed: `!ERROR` is no value."""
    return "" if text.startswith("!") else text


def rust(text):
    return json.dumps(text, ensure_ascii=False)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("table")
    parser.add_argument("lcids")
    parser.add_argument("--run", default="", help="the GitHub Actions run the files are from, for the attribution line")
    parser.add_argument("--out", default=os.path.join(os.path.dirname(__file__), "..", "crates", "otw-win32-core", "src", "win32", "nt6", "locale_names.rs"))
    args = parser.parse_args()

    table = rows(args.table)
    header = table[0]
    assert header[0] == "# section", header
    column = {name: index for index, name in enumerate(header)}
    locales = {}
    # (The `lcids` section's `id` rows are the same rows for the names its
    # identifiers have: the ones EnumSystemLocalesEx does not list too.)
    listed = rows(args.lcids)
    for row in table[1:] + [row for row in listed if row[0] == "id"]:
        name = row[column["name"]]
        if name in locales:
            continue
        lcid = int(row[column["lcid"]], 16)
        allowed = int(row[column["lcid-neutral"]], 16)
        neutral = value(row[column["71"]]) == "1"
        fields = {key: value(row[column[key]]) for key in TEXT_FIELDS}
        # LOCALE_ILANGUAGE is the identifier's language part: not kept.
        assert int(value(row[column["1"]]) or "0", 16) == lcid & 0xFFFF, row[:5]
        # The display names are "language (country)" (a neutral locale's:
        # "language") for most: kept only where they are not.
        for display, language, country in (("72", "1001", "1002"), ("73", "4", "8")):
            composed = fields[language] if neutral or not fields[country] else f"{fields[language]} ({fields[country]})"
            if fields[display] == composed:
                fields[display] = ""
        locales[name] = {
            "lcid": lcid,
            "allowed": allowed,
            "neutral": neutral,
            "ansi": int(value(row[column["1004"]]) or "0"),
            "oem": int(value(row[column["B"]]) or "0"),
            "resolved": row[column["resolved"]],
            "fields": [fields[key] for key in TEXT_FIELDS],
        }
    names = sorted(locales, key=str.lower)
    index = {name: at for at, name in enumerate(names)}
    for name in names:
        assert locales[name]["resolved"] in index, (name, locales[name]["resolved"])

    identifiers = []
    for row in listed:
        if row[0] != "lcid":
            continue
        lcid = int(row[1], 16)
        plain, neutral = row[2], row[3]
        if plain == "!" and neutral == "!":
            continue
        plain = neutral if plain == "!" else plain
        neutral = plain if neutral == "!" else neutral
        # The identifiers that stand for the user's locale (the probe's
        # `edge` section: en-US on the runner). 0x1000 is also the locale
        # without an identifier that was asked for last, which the
        # `lcids` pass shows after its `id` rows: not that.
        if lcid in (0, 0x400, 0x800, 0xC00, 0x1000, 0x2000):
            plain = neutral = "en-US"
        assert plain in index and neutral in index, row
        assert row[4] == row[5], row
        identifiers.append((lcid, index[plain], index[neutral], row[4] == "1"))
    identifiers.sort()

    run = f", GitHub Actions run {args.run}" if args.run else ""
    lines = [
        "// Generated by scripts/gen-locale-names.py; do not edit.",
        "//",
        f"// What Windows Server 2025 answered scripts/windows-oracle/locale2298.c{run}",
        "// (OTW's own measurement, scripts/windows-oracle/notes/locale2298.md): the names",
        "// EnumSystemLocalesEx lists, the identifiers LocaleNameToLCID and LCIDToLocaleName",
        "// pair them with, and the names, codes and numbers GetLocaleInfoEx gives for each.",
        "",
        "/// A locale Windows knows by name.",
        "pub struct LocaleRow {",
        "    /// Its name as Windows spells it (\"\" is the invariant locale).",
        "    pub name: &'static str,",
        "    /// LocaleNameToLCID(name, 0): 0x1000 for a locale with no",
        "    /// identifier of its own, a specific locale's for a neutral name.",
        "    pub lcid: u32,",
        "    /// LocaleNameToLCID(name, LOCALE_ALLOW_NEUTRAL_NAMES).",
        "    pub neutral_lcid: u32,",
        "    /// LOCALE_INEUTRAL.",
        "    pub neutral: bool,",
        "    /// LOCALE_IDEFAULTANSICODEPAGE (0: none) and LOCALE_IDEFAULTCODEPAGE.",
        "    pub ansi: u16,",
        "    pub oem: u16,",
        "    /// The row (in `LOCALES`) ResolveLocaleName gives for the name.",
        "    pub resolved: u16,",
        "    /// The `Field` values, each ended by a tab.",
        "    pub text: &'static str,",
        "}",
        "",
        "/// The values of `LocaleRow::text`, in its order. A display name that is",
        "/// \"language (country)\" (a neutral locale's: \"language\") is left empty.",
        "#[derive(Clone, Copy, PartialEq, Eq, Debug)]",
        "pub enum Field {",
        *[f"    {name}," for name in FIELD_NAMES],
        "}",
        "",
        "/// The locales, sorted by name without case.",
        "pub const LOCALES: &[LocaleRow] = &[",
    ]
    for name in names:
        row = locales[name]
        text = "".join(field + "\t" for field in row["fields"])
        assert all("\t" not in field for field in row["fields"])
        lines.append(
            f"    LocaleRow {{ name: {rust(name)}, lcid: {row['lcid']:#x}, neutral_lcid: {row['allowed']:#x}, "
            f"neutral: {str(row['neutral']).lower()}, ansi: {row['ansi']}, oem: {row['oem']}, "
            f"resolved: {index[row['resolved']]}, text: {rust(text)} }},"
        )
    lines += [
        "];",
        "",
        "/// Every identifier LCIDToLocaleName has a name for, in order: the",
        "/// identifier, its name's row, its name's row with",
        "/// LOCALE_ALLOW_NEUTRAL_NAMES, and whether IsValidLocale says it is",
        "/// installed. (0, 0x400, 0x800, 0xC00, 0x1000 and 0x2000 are the user's",
        "/// locale: en-US on the system measured, as in OTW.)",
        "pub const LCIDS: &[(u32, u16, u16, bool)] = &[",
    ]
    line = "   "
    for lcid, plain, neutral, valid in identifiers:
        item = f" ({lcid:#x}, {plain}, {neutral}, {str(valid).lower()}),"
        if len(line) + len(item) > 118:
            lines.append(line)
            line = "   "
        line += item
    lines += [line, "];"]
    with open(args.out, "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")
    print(f"{len(names)} locales, {len(identifiers)} identifiers to {args.out}", file=sys.stderr)


if __name__ == "__main__":
    main()
