"""Variants of a font, each with one thing changed and its family renamed,
for uspprobe's `r1002` round (#949): which part of Tahoma (or Arial) makes
Windows shape a Hebrew point with no letter without a dotted circle, and
which part of DejaVu Sans makes it draw one? Prints what each source font
has (tables, OS/2 fields, GSUB and GPOS scripts, the GDEF classes of its
Hebrew points) as `info1002` lines on stderr, writes the variants to OUTDIR
and prints their "FAMILY=PATH" lines on stdout (uspprobe's `r1002` list);
with ONLY1002=NAME,NAME... in the environment only those variants. The
`hebr` script's GSUB lookups of each source font go to OUTDIR as XML, for
reading only.
Usage: python circle1002.py OUTDIR TAG=FONT.ttf..."""
import os
import sys

from fontTools.ttLib import TTFont

POINTS = list(range(0x0591, 0x05C8))


def info(tag, font):
    def say(*parts):
        print("info1002", tag, *parts, file=sys.stderr)

    say("tables", " ".join(sorted(font.keys())))
    os2 = font["OS/2"]
    say("os2 version %d vendor %r cp1 %08x cp2 %08x ur1 %08x ur2 %08x ur3 %08x ur4 %08x fsType %04x fsSelection %04x" % (
        os2.version, os2.achVendID, getattr(os2, "ulCodePageRange1", 0), getattr(os2, "ulCodePageRange2", 0),
        os2.ulUnicodeRange1, os2.ulUnicodeRange2, os2.ulUnicodeRange3, os2.ulUnicodeRange4, os2.fsType, os2.fsSelection))
    say("head flags %04x version %s" % (font["head"].flags, font["head"].fontRevision))
    cmap = font.getBestCmap()
    say("cmap 25cc %s 05d0 %s 05b0 %s" % (cmap.get(0x25CC), cmap.get(0x05D0), cmap.get(0x05B0)))
    say("cmap subtables", " ".join("%d/%d/%d" % (t.platformID, t.platEncID, t.format) for t in font["cmap"].tables))
    for name in ("GSUB", "GPOS"):
        if name not in font:
            continue
        table = font[name].table
        for script in table.ScriptList.ScriptRecord:
            systems = [("dflt", script.Script.DefaultLangSys)] + [(r.LangSysTag, r.LangSys) for r in script.Script.LangSysRecord]
            for lang, system in systems:
                if system is None:
                    continue
                features = [table.FeatureList.FeatureRecord[i] for i in system.FeatureIndex]
                say(name, script.ScriptTag, lang, " ".join("%s(%s)" % (f.FeatureTag, ",".join(str(x) for x in f.Feature.LookupListIndex)) for f in features))
        kinds = [(i, lookup.LookupType, lookup.LookupFlag) for i, lookup in enumerate(table.LookupList.Lookup)]
        say(name, "lookups", " ".join("%d:%d/%x" % k for k in kinds))
    if "GDEF" in font:
        gdef = font["GDEF"].table
        classes = gdef.GlyphClassDef.classDefs if gdef.GlyphClassDef else {}
        marks = gdef.MarkAttachClassDef.classDefs if gdef.MarkAttachClassDef else {}
        say("gdef version %08x" % gdef.Version, "points", " ".join("%04x:%s:%s:%s" % (u, cmap[u], classes.get(cmap[u], 0), marks.get(cmap[u], 0)) for u in POINTS if u in cmap))
        say("gdef circle class %s space class %s" % (classes.get(cmap.get(0x25CC), 0), classes.get(cmap.get(0x20), 0)))


def dump_hebrew_gsub(tag, font, out):
    """The GSUB lookups of the `hebr` script's features as XML, to OUTDIR
    (raw, for reading only)."""
    from fontTools.misc.xmlWriter import XMLWriter
    if "GSUB" not in font:
        return
    table = font["GSUB"].table
    wanted = set()
    for script in table.ScriptList.ScriptRecord:
        if script.ScriptTag == "hebr" and script.Script.DefaultLangSys:
            for i in script.Script.DefaultLangSys.FeatureIndex:
                wanted.update(table.FeatureList.FeatureRecord[i].Feature.LookupListIndex)
    with open(os.path.join(out, "%s-hebr-gsub.xml" % tag), "w", encoding="utf-8") as f:
        writer = XMLWriter(f)
        for i in sorted(wanted):
            writer.comment("lookup %d" % i)
            writer.newline()
            table.LookupList.Lookup[i].toXML(writer, font)
        writer.close()


def circle_ligatures(font, keep):
    """Ligatures (in any GSUB lookup) whose first glyph is the dotted
    circle: dropped unless `keep`."""
    circle = font.getBestCmap()[0x25CC]
    for lookup in font["GSUB"].table.LookupList.Lookup:
        for sub in lookup.SubTable:
            sub = sub.ExtSubTable if lookup.LookupType == 7 else sub
            if hasattr(sub, "ligatures") and not keep:
                sub.ligatures.pop(circle, None)


def add_circle_ligatures(font):
    """A `ccmp` lookup in the `hebr` script: the dotted circle and a Hebrew
    point is the point alone (what Tahoma's lookups are thought to do)."""
    from fontTools.ttLib.tables import otTables as ot
    cmap = font.getBestCmap()
    circle = cmap[0x25CC]
    table = font["GSUB"].table
    sub = ot.LigatureSubst()
    sub.Format = 1
    sub.ligatures = {circle: []}
    for u in POINTS:
        if u in cmap:
            lig = ot.Ligature()
            lig.Component = [cmap[u]]
            lig.LigGlyph = cmap[u]
            lig.CompCount = 2
            sub.ligatures[circle].append(lig)
    lookup = ot.Lookup()
    lookup.LookupType = 4
    lookup.LookupFlag = 0
    lookup.SubTable = [sub]
    lookup.SubTableCount = 1
    table.LookupList.Lookup.append(lookup)
    table.LookupList.LookupCount = len(table.LookupList.Lookup)
    index = len(table.LookupList.Lookup) - 1
    for script in table.ScriptList.ScriptRecord:
        if script.ScriptTag != "hebr":
            continue
        for i in script.Script.DefaultLangSys.FeatureIndex:
            record = table.FeatureList.FeatureRecord[i]
            if record.FeatureTag == "ccmp":
                record.Feature.LookupListIndex.insert(0, index)
                record.Feature.LookupCount = len(record.Feature.LookupListIndex)


def rename(font, family):
    for record in font["name"].names:
        if record.nameID in (1, 4, 16, 21):
            record.string = family
        elif record.nameID == 6:
            record.string = family.replace(" ", "")


def drop_script(font, table_name, script_tag):
    if table_name not in font:
        return
    records = font[table_name].table.ScriptList.ScriptRecord
    font[table_name].table.ScriptList.ScriptRecord = [r for r in records if r.ScriptTag != script_tag]
    font[table_name].table.ScriptList.ScriptCount = len(font[table_name].table.ScriptList.ScriptRecord)


def set_point_classes(font, value):
    cmap = font.getBestCmap()
    if "GDEF" not in font or font["GDEF"].table.GlyphClassDef is None:
        return
    classes = font["GDEF"].table.GlyphClassDef.classDefs
    for u in POINTS:
        if u in cmap:
            if value:
                classes[cmap[u]] = value
            else:
                classes.pop(cmap[u], None)


def hebrew_code_page(font, on):
    os2 = font["OS/2"]
    if on:
        os2.ulCodePageRange1 |= 1 << 5
        os2.ulUnicodeRange1 |= 1 << 11
    else:
        os2.ulCodePageRange1 &= ~(1 << 5)
        os2.ulUnicodeRange1 &= ~(1 << 11)


def variants():
    return {
        "base": lambda f: None,
        "nogsub": lambda f: f.__delitem__("GSUB") if "GSUB" in f else None,
        "nogpos": lambda f: f.__delitem__("GPOS") if "GPOS" in f else None,
        "nogdef": lambda f: f.__delitem__("GDEF") if "GDEF" in f else None,
        "nokern": lambda f: f.__delitem__("kern") if "kern" in f else None,
        "nodsig": lambda f: f.__delitem__("DSIG") if "DSIG" in f else None,
        "nocircle": lambda f: [t.cmap.pop(0x25CC, None) for t in f["cmap"].tables],
        "nohebrgsub": lambda f: drop_script(f, "GSUB", "hebr"),
        "nohebrgpos": lambda f: drop_script(f, "GPOS", "hebr"),
        "nodfltgsub": lambda f: drop_script(f, "GSUB", "DFLT"),
        "nodfltgpos": lambda f: drop_script(f, "GPOS", "DFLT"),
        "cpon": lambda f: hebrew_code_page(f, True),
        "cpoff": lambda f: hebrew_code_page(f, False),
        "gdef3": lambda f: set_point_classes(f, 3),
        "gdef1": lambda f: set_point_classes(f, 1),
        "gdef0": lambda f: set_point_classes(f, 0),
        "vendms": lambda f: setattr(f["OS/2"], "achVendID", "MS  "),
        "vendotw": lambda f: setattr(f["OS/2"], "achVendID", "OTW "),
        "nocirclelig": lambda f: circle_ligatures(f, False),
        "circlelig": add_circle_ligatures,
    }


def main():
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    for arg in sys.argv[2:]:
        tag, path = arg.split("=", 1)
        info(tag, TTFont(path))
        dump_hebrew_gsub(tag, TTFont(path), out)
        for name, change in variants().items():
            if os.environ.get("ONLY1002") and name not in os.environ["ONLY1002"].split(","):
                continue
            font = TTFont(path)
            try:
                change(font)
            except Exception as e:  # a variant that does not apply to this font
                print("info1002", tag, name, "failed", repr(e), file=sys.stderr)
                continue
            family = "OTW1002 %s %s" % (tag, name)
            rename(font, family)
            file = os.path.join(out, "%s-%s.ttf" % (tag, name))
            font.save(file)
            print("%s=%s" % (family, os.path.abspath(file)))


main()
