"""DejaVu Sans with U+0640 (the tatweel) taken out of its cmap and its family
renamed "OTW NoKashida": an Arabic font with no kashida glyph for uspprobe's
`r945` round (#946). Usage: python nokashida945.py DejaVuSans.ttf out.ttf"""
import sys

from fontTools.ttLib import TTFont

font = TTFont(sys.argv[1])
for table in font["cmap"].tables:
    table.cmap.pop(0x0640, None)
for record in font["name"].names:
    if record.nameID in (1, 4, 16):
        record.string = "OTW NoKashida"
    elif record.nameID == 6:
        record.string = "OTWNoKashida"
font.save(sys.argv[2])
