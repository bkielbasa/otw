"""DejaVu Sans with a feature added to the GSUB `hebr` script and its family
renamed, for uspprobe's `r949` round (#949): does a Hebrew `rlig` (or `dlig`)
feature make Windows shape Hebrew points without dotted circles, as it does
in Tahoma and Arial? The new feature has the lookups of the script's `ccmp`.
Usage: python rlig949.py DejaVuSans.ttf TAG FAMILY out.ttf"""
import copy
import sys

from fontTools.ttLib import TTFont
from fontTools.ttLib.tables import otTables

font = TTFont(sys.argv[1])
tag, family = sys.argv[2], sys.argv[3]
gsub = font["GSUB"].table
for script in gsub.ScriptList.ScriptRecord:
    if script.ScriptTag != "hebr":
        continue
    langsys = script.Script.DefaultLangSys
    ccmp = next(gsub.FeatureList.FeatureRecord[i] for i in langsys.FeatureIndex if gsub.FeatureList.FeatureRecord[i].FeatureTag == "ccmp")
    record = otTables.FeatureRecord()
    record.FeatureTag = tag
    record.Feature = copy.deepcopy(ccmp.Feature)
    gsub.FeatureList.FeatureRecord.append(record)
    gsub.FeatureList.FeatureCount = len(gsub.FeatureList.FeatureRecord)
    langsys.FeatureIndex.append(gsub.FeatureList.FeatureCount - 1)
    langsys.FeatureCount = len(langsys.FeatureIndex)
# The feature list in tag order, as the OpenType spec wants it.
records = gsub.FeatureList.FeatureRecord
order = sorted(range(len(records)), key=lambda i: records[i].FeatureTag)
where = {old: new for new, old in enumerate(order)}
gsub.FeatureList.FeatureRecord = [records[i] for i in order]
for script in gsub.ScriptList.ScriptRecord:
    for langsys in [script.Script.DefaultLangSys] + [r.LangSys for r in script.Script.LangSysRecord]:
        if langsys is not None:
            langsys.FeatureIndex = sorted(where[i] for i in langsys.FeatureIndex)
for record in font["name"].names:
    if record.nameID in (1, 4, 16):
        record.string = family
    elif record.nameID == 6:
        record.string = family.replace(" ", "")
font.save(sys.argv[4])
