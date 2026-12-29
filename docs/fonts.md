# Fonts

OTW's drive C: has a fixed set of openly licensed fonts in
`C:\WINDOWS\FONTS`, standing in for the fonts Windows ships. Programs ask
for fonts by Windows' names (Arial, Calibri, Segoe UI, Consolas, MS Gothic);
OTW gives them the font of its set that is drawn the same size, so that
text wraps, fits its buttons and lines up in columns as it does on Windows.

The set is pinned in [`scripts/fonts.manifest`](../scripts/fonts.manifest):
each source's version, upstream URL (a release, or a file at a fixed commit),
SHA-256 and license. The installed set is committed in [`fonts/`](../fonts),
exactly as `C:\WINDOWS\FONTS` gets it, with the licenses in `LICENSES`
(and an index, `LICENSES\FONTS.TXT`), so builds, tests and the release
workflow need no network: `scripts/build-os-image.sh` copies `fonts/` into
every image. [`scripts/fetch-fonts.py`](../scripts/fetch-fonts.py)
re-creates `fonts/` from the manifest: it downloads each source, checks its
sum and installs the fonts and licenses.

Every font is under a licence that allows redistributing it (SIL OFL 1.1,
Apache 2.0, the Bitstream Vera license, and LGPL 2.1 or later for Wine's
Tahoma, Symbol and Wingdings, whose sources are Wine's `fonts/*.sfd` at the
pinned tag, `wine-10.0`).

## The set

Of the 55 files 50 are TrueType (`glyf` outlines) and five, Source Sans 3,
OpenType with CFF outlines; none is a variable font except Noto Emoji, of
which OTW draws the default instance. 22.6 MiB in all.

OTW also reads and draws OpenType fonts with CFF outlines (`.otf`, `.otc`;
`win32::fonts::cff`, #2443): Source Sans 3 of the set, a font a program
brings or installs, or one put in `C:\Windows\Fonts`. GDI and DirectWrite answer for such a face as Windows
does (measured: `scripts/windows-oracle/notes/cff2443.md`); its stem hints
are read and not applied, so small sizes are drawn from the unfitted
outline, and of a CFF2 variable font the default instance is drawn.

| Font | Version | Stands in for | Why | License |
|---|---|---|---|---|
| Liberation Sans, Serif, Mono (4 styles each) | 2.1.5 | Arial, Times New Roman, Courier New (and Helvetica, Times, Courier); Sans: Microsoft Sans Serif, MS Shell Dlg, MS Sans Serif where not a raster font | Metric-compatible: every advance width is Arial's, Times New Roman's, Courier New's; 90 of the 95 ASCII ones are Microsoft Sans Serif's too (Tahoma has none of them), and GDI takes the rest, the hinted widths and the cells from a table measured on Windows (`ttfont/measured_data_sans.rs`, #1261). | OFL-1.1 |
| Carlito (4 styles) | 1.104 | Calibri, Calibri Light | Metric-compatible with Calibri (Office's default since 2007). | OFL-1.1 |
| Caladea (4 styles) | 1.001 | Cambria, Cambria Math | Metric-compatible with Cambria. | OFL-1.1 |
| Gelasio (4 styles) | 1.008 | Georgia | Georgia's advance widths; its line spacing is taller (Windows ascent + descent 1.66 em). | OFL-1.1 |
| Selawik (Regular, Bold, Light, Semilight, Semibold) | 1.01 | Segoe UI, Segoe UI Light/Semilight/Semibold/Black | Microsoft's own open stand-in for Segoe UI, with its metrics (Windows ascent 2210, descent 514 of 2048). Latin only. | OFL-1.1 |
| Tahoma, Tahoma Bold (Wine's) | wine-10.0 | Tahoma, MS Shell Dlg 2 | Wine made it with Tahoma's metrics (Windows ascent 2049 and descent 423 of 2048); Tahoma is the dialog font of Windows 2000 and later. | LGPL-2.1-or-later (based on Bitstream Vera) |
| Symbol (Wine's) | wine-10.0 | Symbol | The same characters at the same codes (U+F020-U+F0FF, symbol cmap): a program writing "a" in Symbol gets alpha. | LGPL-2.1-or-later |
| Wingdings (Wine's) | wine-10.0 | Wingdings | Same codes as Windows'; 49 of its 224 glyphs, the ones programs use most: bullets, check marks and boxes, arrows. | LGPL-2.1-or-later |
| Inconsolata SemiExpanded, Bold | 3.000 | Consolas | The closest free monospace: its advance is 0.550 em, Consolas' 0.550 (1126/2048). Not metric-compatible: its Windows line (GDI's cell) is 1.46 em; DirectWrite uses its typographic line, 1.05 em. Static instances of the variable font. | OFL-1.1 |
| DejaVu Sans, Serif, Sans Mono (4 styles each) | 2.37 | Verdana, Trebuchet MS, Lucida Sans Unicode, Lucida Console, Segoe UI Symbol | Wide Unicode coverage (Latin, Greek, Cyrillic, Armenian, Georgian, Hebrew, Arabic, maths, box drawing, symbols). Not metric-compatible with anything: DejaVu Sans (from Bitstream Vera) is, like Verdana, a wide sans with a large x-height, and DejaVu Sans Mono's advance (1233/2048) is within a unit of Lucida Console's (1234/2048). | Bitstream Vera license + public domain changes |
| Droid Sans Fallback | android-14.0.0_r1 | MS Gothic, MS PGothic, MS UI Gothic, MS Mincho, Meiryo, Yu Gothic, SimSun, NSimSun, SimHei, Microsoft YaHei, DengXian, PMingLiU, MingLiU, Microsoft JhengHei (and their Japanese/Chinese names) | Chinese and Japanese in TrueType outlines: 20,902 of the 20,992 CJK Unified Ideographs, all of Hiragana and Katakana, in 3.8 MiB. | Apache-2.0 |
| NanumGothic | 3.020 | Malgun Gothic, Gulim, Dotum, Batang (and their Korean names) | Droid Sans Fallback has 3 of the 11,172 Hangul syllables; Nanum Gothic has all of them, in TrueType outlines. | OFL-1.1 |
| Noto Emoji | 3.002 | Segoe UI Emoji | Monochrome emoji in TrueType outlines (OTW draws no colour fonts: COLR, CBDT, sbix). | OFL-1.1 |
| Source Sans 3 (Regular, Italic, Semibold, Bold, Bold Italic) | 3.052R | none | The first font of the set with CFF outlines: `.otf` text can be seen and checked on a real system (#2478). Adobe's own static files. Unhinted for now (#2467). | OFL-1.1 |

Source Sans 3 is the one font here that stands in for no Windows font. It
keeps its own name, nothing links to it or falls back to it, and a program
gets it only by asking for "Source Sans 3" (or, in GDI, "Source Sans 3
Semibold"). So that a font picker offers it, GDI's list of every family ends
with those two (`SHIPPED` in `gdi/enum_fonts.rs`): the stand-ins are listed
under the Windows names alone. Its other weights (Extra Light, Light, Medium,
Black) and its variable fonts are left out: five files, 1.4 MiB, show every
style a program's Bold and Italic buttons ask for and one family of a weight
of its own. The release's archives hold no license file, so its text comes
from the archive of an earlier release (3.042R); the font files name the
license too.

### What was looked at and left out

* **Verdana, Trebuchet MS, Consolas**: no free metric-compatible font
  exists. DejaVu Sans and Inconsolata SemiExpanded are the closest.
* **Cascadia Mono** (Microsoft, OFL): a Windows 11 font itself, but its
  advance is 0.586 em, further from Consolas' than Inconsolata
  SemiExpanded's; its static TTFs come only in a 25 MB release archive.
* **OpenSymbol** (LibreOffice): maps its symbols to Unicode and the private
  use area, not to Symbol's codes, so a program writing "a" in Symbol would
  not get alpha. Wine's Symbol does.
* **Webdings** (Wine's): 7 glyphs of 224.
* **Noto Sans CJK, Source Han Sans**: CFF outlines, which OTW did not draw
  when the set was chosen (it does since #2443, without their hints), and
  16 MiB or more a file.
* **Noto Color Emoji, Twemoji**: colour formats (CBDT, COLR, SVG).

## How a name finds a font

The same tables serve GDI (`CreateFont`, `EnumFontFamilies`), DirectWrite
(`FindFamilyName`, `CreateFontFromLOGFONT`) and GDI+ (`GdipCreateFontFamilyFromName`, whose
family metrics are the stand-in's), all in
[`src/win32/fonts.rs`](../src/win32/fonts.rs):

1. `SUBSTITUTES`: names that stand for other names, as Windows' own
   FontSubstitutes (MS Shell Dlg 2 is Tahoma, Helv is MS Sans Serif) and
   its raster fonts, which OTW has no form of (MS Sans Serif is Microsoft
   Sans Serif).
2. A font with the name itself (Wine's Tahoma is Tahoma).
3. `ALIASES`: the stand-ins for a Windows name, the first that is there. The
   first is always one of the set; the others are what a folder named in
   `OTW_FONT_DIRS` may have.

A program may check the font it was given: Chromium (VS Code, Electron)
finds "Consolas" in DirectWrite's system collection, reads the family's
file itself, hands it back through its own font file loader and keeps the
font only if a family name in its `name` table is "Consolas". So the
`name` table DirectWrite hands out (`TryGetFontTable`) of a stand-in lists
the Windows families it stands for as further family names after its own
(`fonts/names.rs`), for a face of the system collection and for a file of
the set that a program loaded itself (#2364). The files on disk are
unchanged.

Bare metal reads `C:\WINDOWS\FONTS`. The runner on a host (tests,
`otw-vm --run`) reads the same files from `fonts/`, never the host's own
fonts, so text is laid out alike everywhere and a click a test makes on a
menu or dialog lands on the same item on every host (#389). A test that
wants other fonts sets `OTW_FONT_DIRS` (folders, `:`-separated) before the
first text is drawn. `scripts/cargo.sh` and the runner itself (`otw-vm`
started on its own) drop an `OTW_FONT_DIRS` the environment set (the build
hosts' nix shell names DejaVu and Liberation only: a runner that read
those had no Droid Sans Fallback to link to, and drew Chinese and Japanese
as boxes, #774); `OTW_HOST_FONT_DIRS=1` keeps it.

Listing the fonts reads no font file whole (#1993): a face is described
from its table directory and the small tables (`name`, `OS/2`, `head`,
`hhea`, `maxp`, `fvar`, `avar`, `MVAR`, the header of `post` and `cmap`'s
encoding records), and the descriptions are kept in
`C:\WINDOWS\OTWFONTS.IDX` by path, size and write time, so a later start
reads no font file to list them. A DirectWrite font table, `HasVariations`
and a variable font's axes are read table by table; a face's file is read
whole, in one read, when its glyphs are first needed. A program's own font
file (Firefox's Twemoji Mozilla) is read once for all its processes.

OTW writes the result into
`HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\FontSubstitutes`
(Calibri = Carlito, MS Shell Dlg 2 = Tahoma, ...) for programs that read
it; values a user changed stay.

A font that asks for its typographic metrics (OS/2 `USE_TYPO_METRICS`, as
Inconsolata, Gelasio and Caladea do) gets them in DirectWrite, as on
Windows; GDI keeps the Windows ascent and descent.

## The system's fonts

What a program asks the system for is what Windows 10 gives at 96 dpi
(#493): `SystemParametersInfo(SPI_GETNONCLIENTMETRICS)` names Segoe UI 9
(an em of 12 pixels, regular) for the caption, small caption, menu,
status and message fonts, and `SPI_GETICONTITLELOGFONT` and a theme's
`GetThemeSysFont` the same; Selawik draws it. `GetStockObject(DEFAULT_GUI_FONT)`
is still "MS Shell Dlg" 8, which FontSubstitutes makes Microsoft Sans
Serif (GDI+ gives that family for it, so the .NET Framework's WinForms
default font is Microsoft Sans Serif 8.25 as on Windows). GDI draws it with
Liberation Sans, at Windows' advances and text metrics, so it grows with the
display setting: 11, 13 and 16 pixels per em at 100, 125 and 150 % (#1261).
Asked for as "MS Shell Dlg" the font has, as on Windows, no other ems between
9 and 15 than 11 and 13; "Microsoft Sans Serif" has them all. It is one face:
bold is it emboldened, italic it slanted. Since Vista a .NET 8 WinForms
program's controls (`SystemFonts.MessageBoxFont`) and a Qt program's
widgets take the message font: Segoe UI.

## Dialogs

A dialog takes the font its template names (DS_SETFONT), as on Windows
(#510): the dialog and each of its controls are sent it with WM_SETFONT,
and the template's dialog units are scaled by that font's base units, the
average width of "A-Z" and "a-z" (their advances' sum / 52, rounded) and
its cell height: what `GdiGetCharDimensions` measures and `MapDialogRect`
uses. A template's point size is an em of MulDiv(points, 96, 72) pixels;
0x7FFF points ask for the message font.

| Template | Font | Drawn with | Base units |
|---|---|---|---|
| DS_SHELLFONT, "MS Shell Dlg" 8 | MS Shell Dlg 2 = Tahoma | Wine's Tahoma | 6 x 13, as Windows' Tahoma 8 |
| "Tahoma" 8 | Tahoma | Wine's Tahoma | 6 x 13 |
| DS_SETFONT, "MS Shell Dlg" 8 | Microsoft Sans Serif | Liberation Sans, Microsoft Sans Serif's widths | 6 x 13 |
| "MS Sans Serif" 8 | MS Sans Serif | Wine's MS Sans Serif 8 | 6 x 13 |
| "Segoe UI" 9 | Segoe UI | Selawik | 7 x 16 |
| no DS_SETFONT | System | Wine's System (controls too) | 8 x 16, as GetDialogBaseUnits |

DS_SHELLFONT (DS_SETFONT | DS_FIXEDSYS) with "MS Shell Dlg" means "MS
Shell Dlg 2" since Windows 2000, which FontSubstitutes makes Tahoma (even
on Windows 10; Microsoft: "Using MS Shell Dlg and MS Shell Dlg 2"). Wine's
Tahoma has Tahoma's vertical metrics and an average letter width that
rounds to Tahoma's, so such a dialog is the size it is on Windows.

The raster MS Sans Serif 8 (and every other raster name at a 13-pixel
cell) is drawn with OTW's bitmap
face (`binaries/fonts/OTWSANS.FNT`), whose 13-pixel faces are Wine's MS
Sans Serif 8 (`sserife.fon`, LGPL-2.1-or-later, `binaries/fonts/LICENSE.Wine`):
Wine's own glyphs with the advance widths of Windows' (13 pixels, ascent
11, tmAveCharWidth 5, "A-Za-z" 323 pixels), so a dialog in it has 6 x 13
base units as on Windows (#544). Before, the face was rendered from
DejaVu Sans, a pixel wider on average (7 x 13): dialogs were a seventh
wider than on Windows and a window mixing them with Tahoma ones disagreed
about sizes. Its bold is that face emboldened as GDI does a raster font
(each glyph again a pixel to the right, a pixel wider). The 16- and
20-pixel faces are Wine's MS Sans Serif 10 and 12, the other two strikes
of `sserife.fon` (#550): "A-Za-z" 405 and 483 pixels, base units 8 x 16
and 9 x 20, as Windows' (a LOGFONT of -13 or -16 takes them). The other
sizes of the bitmap face (11, 24, 32, 40, 52 pixels) are still DejaVu
Sans. GetTextMetrics' tmAveCharWidth is each face's own average width:
the font file's dfAvgWidth for Wine's faces (5, 7 and 8 for MS Sans
Serif 8, 10 and 12, 7 for System, a pixel more emboldened), the width of
"x" for the DejaVu ones.

A dialog whose template names no font (no DS_SETFONT) is in the System
font, as on Windows (#545): it is laid out in the system font's base
units, 8 x 16 at 96 dpi (`GetDialogBaseUnits` gives them too; Wine's
`vgasys.fon`, OTW's face for the name "System" and the stock SYSTEM_FONT,
has the widths of Windows' System: "A-Za-z" 429 pixels), and neither it
nor its controls are sent WM_SETFONT. Its controls then draw in the
System font, as on Windows (#549): every button, static, edit, list box
or combo box never sent WM_SETFONT (one made with CreateWindow too) has
SYSTEM_FONT selected into its DC, its text measured and drawn in the
System face, a list box's rows and an edit control's lines 16 pixels
high; WM_GETFONT still returns 0. A
template whose font no dialog could take (no face name, or more than 72
points: IrfanView's setup builds its templates with 21,152 points and no
face) gets MS Sans Serif 8 instead. A property sheet's frame takes its
first page's font (none when the page has none), so that frame and pages
share their dialog units.

Push buttons, static text and edit controls already drew a TrueType
WM_SETFONT font with its face; check boxes, radio buttons, group boxes,
list boxes and a combo box's field do too now, so a dialog in Tahoma is
Tahoma throughout (tree and list views: #525, #533).

## Characters a face lacks: linked fonts

Several stand-ins cover less than the font they stand for: Selawik (Segoe
UI) is Latin alone, Droid Sans Fallback (MS Gothic, SimSun...) has no Latin
letters, Nanum Gothic is Korean. As on Windows, text drawn by character
takes the characters its face lacks from linked fonts
([`src/win32/fontlink.rs`](../src/win32/fontlink.rs)), the first in this
order that has each:

| Face | Linked fonts |
| --- | --- |
| Latin faces (Selawik, Carlito, Liberation, Tahoma, ...) | DejaVu Sans, Droid Sans Fallback, NanumGothic, Noto Emoji |
| Droid Sans Fallback (Chinese, Japanese) | Liberation Sans, DejaVu Sans, NanumGothic, Noto Emoji |
| NanumGothic (Korean) | Liberation Sans, DejaVu Sans, Droid Sans Fallback, Noto Emoji |
| Noto Emoji | DejaVu Sans, Liberation Sans, Droid Sans Fallback, NanumGothic |
| Symbol, Wingdings, OTW's caption icons | none |

Droid Sans Fallback's three Hangul syllables are passed over, so a Korean
word is drawn in one font. GDI uses the chain for text by character in a
TrueType font (TextOutW, ExtTextOutW, DrawTextW and the text extents). Wide
text in one of OTW's bitmap faces (the stock System font, MS Sans Serif)
keeps the face for every character it has, pixel for pixel, and
takes the others one by one from DejaVu Sans, sized to the face's cell and
set on its baseline, then from the fonts linked to it (#708,
`crates/otw-win32-core/src/win32/gdi/mixed.rs`); GetTextExtentPoint32W,
GetTextExtentExPointW, GetCharacterPlacementW and DrawTextW measure each
character in the font it is drawn in. A character no font has is a box:
the missing glyph, drawn as a box where the font leaves it empty (Selawik),
never '?'. DirectWrite's
`IDWriteFactory2::GetSystemFontFallback` and `IDWriteFontFallback::
MapCharacters` use the same chain. Text by glyph index and
`GetGlyphIndices` stay with the face's own glyphs, as on Windows. OTW writes
the chain into `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\FontLink\
SystemLink` (Segoe UI = `DEJAVUSANS.TTF,DejaVu Sans`,
`DROIDSANSFALLBACKFULL.TTF,Droid Sans Fallback`, ...).

A program that draws text itself may look a font's file up in
`HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts` by the full name
GDI enumerates it with, as Windows has it there (`Segoe UI Bold
(TrueType)` = a file of the fonts folder; measured,
`scripts/windows-oracle/notes/fontreg2803.md`). Qt's FreeType font
database does, and a face without a value is no font for it: MuseScore 4
drew its texts in one of its own music fonts (#2803). OTW writes a value
for each style it enumerates (`fonts/own_values.rs`), with the stand-in's
own file: `Segoe UI Bold (TrueType)` = `SELAWKB.TTF`. Each name has a value
of its own, where Windows has one for a collection's faces, as each of
OTW's files has one face. The icon fonts have none: their stand-in is in
no file.

## Fonts a user or a program installs

`win32/fonts/installed.rs` (#2445) is the model; what Windows writes was
measured (`scripts/windows-oracle/notes/fontinst2445.md`):

| | file | registry value |
| --- | --- | --- |
| for the user | `%LOCALAPPDATA%\Microsoft\Windows\Fonts\name.ttf` | `HKCU\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts`, `Full Name (TrueType)` = the full path |
| for everyone | `C:\WINDOWS\Fonts\name.ttf` | the same key under HKLM, = the bare file name |

The value is named after each face's full name (name 4), a collection's
joined by " & "; a file whose name another font's file has gets `_0` after
it. OTW writes ` (OpenType)` for PostScript outlines (not measured).

* **Checked before anything is copied** (`check`): at most 64 MB, an sfnt
  or a collection whose table directories lie inside the file, with
  `name`, `cmap` and `head` (its magic number, 16 to 16384 units per em),
  a family name, and a file name that is one (`.ttf`, `.ttc`, `.otf`, no
  path, no device name). What fails is a `Refusal` with a sentence for
  the user. The outlines are not checked. A font with PostScript outlines
  (`OTTO`) is drawn and previewed as a TrueType one; a font the loader
  finds nothing to draw in (`drawable`: one of bitmaps alone) is
  installed and listed, with no preview.
* **The same checks for every font read** (`limits::sound`, #2475): all of
  those but the `name` and `cmap` ones, for the fonts folder, the
  registry's fonts, `AddFontResource(Ex)`, `AddFontMemResourceEx`, GDI+'s
  private fonts and DirectWrite's loaders. A file that fails has no
  faces; one bad face refuses its whole collection. What the checks do
  not see is bounded where it is read (`fonts/limits.rs`, #2473): the
  points, components and depth of a glyph, the characters of a `cmap`,
  the steps of a font's programs and of a CFF glyph's charstrings, the
  dictionaries of a CFF font, the work of GSUB and GPOS.
* **The same font again** (a face of the same full name, or family and
  style, already installed) is `Refusal::Exists`: the page asks, and
  `replace` takes the other's file and value out first. OTW's own fonts
  (`scripts/fonts.manifest`) are never replaced or removed.
* **In use at once**: `fonts::change` builds a new database with the same
  files, faces and families at the same numbers, the new ones after them
  and a removed font's faces left nameless, and puts it in `fonts::db()`'s
  place (`fonts/live.rs`); `fonts::generation()` makes everything that
  cached a measure start anew. An installed font with a Windows name OTW
  stood in for (Arial) takes the name; removed, the stand-in has it back.
  GDI's enumeration lists the installed families after Windows' own
  (`ttfont::more_families`), DirectWrite's system collection and GDI+'s
  have them as any family of the database. A removed font's family keeps
  its number in the database and is in no count or list: DirectWrite's
  collection asked for after it is a new object without it, and one a
  program holds keeps its numbers (the family's place then gives
  `DWRITE_E_NOFONT`). Every top-level window gets `WM_FONTCHANGE`.
* **Where it is**: DirectWrite's local loader gives an installed font's own
  path (`installed::guest_path`), and that path is the same font again
  (`file_at`).
* **Read at the start and at a log-on** (`load`, from `Shell::new` and
  the log-on; `otw-vm --run` before its program starts, `load_for`): both
  keys' values, and the font files in `C:\WINDOWS\Fonts` without a value
  (a program that only copied one there).
* **A program that installs a font itself** (the file into
  `C:\WINDOWS\Fonts`, a value under HKLM, then `WM_FONTCHANGE` to
  `HWND_BROADCAST`): its broadcast (SendMessage, SendMessageTimeout,
  SendNotifyMessage, PostMessage) reads the keys and the folder again
  (`program_broadcast`). `AddFontResource` alone stays the calling
  process's, as before, and writes nothing (as measured).

Settings has a **Fonts** page (`src/shell/fonts_page.rs`): the families
with a line in the font itself (of characters it has: a font without
Latin letters shows others) and "Built in", "Installed for me" or
"Installed for everyone", a search box, a family's details (styles, files,
version and copyright from the name table, a sample the user types, at 12
to 48 pixels), "Add fonts..." (a chooser in the page: a folder's font
files, several marked), and Remove, asked first. "Install for everyone"
is for an elevated or legacy token. A font file opened in the folder
window with no program registered for it shows in the page's preview
(name, version, the sample, Install, or "Already installed");
`ms-settings:fonts` opens the page.

## Building

    scripts/fetch-fonts.py                 # re-create fonts/ (commit it)
    scripts/fetch-fonts.py --dest DIR      # elsewhere
    OTW_FONTS_OFFLINE=1 scripts/fetch-fonts.py   # from the cache only

Downloads are kept in `~/.cache/otw/fonts` (`OTW_FONT_CACHE`), one folder
per SHA-256, so a source is downloaded once; a file put into the cache by
hand (under its URL's last part) is used when its sum is right. A failed
download, a wrong sum or a missing archive member stops the build with the
source's name. `OTW_IMAGE_EXTRA_FONT_DIRS` adds more `.ttf` and `.otf` files
to an image.

To update a font, change its `source` line's version and URL, run
`scripts/fetch-fonts.py --print-sums`, put the new sum in the manifest, run
`scripts/fetch-fonts.py` and commit the manifest and `fonts/` together. A
unit test checks that `fonts/` holds exactly the manifest's files.

## Tests

* `src/win32/fonts.rs`: each Windows name finds its stand-in (Calibri:
  Carlito, Segoe UI Semibold: Selawik Semibold alone, MS Shell Dlg 2:
  Tahoma, SimSun: Droid Sans Fallback, Malgun Gothic: NanumGothic), the
  manifest pins every source and licenses every font, and each name's first
  stand-in is in the manifest.
* `ttfont/source_sans_tests.rs` and `dwrite/source_sans_tests.rs`: Source
  Sans 3 is listed, each style is its own file, its text has ink and is laid
  out with its own widths, and no other name finds it.
* `src/win32/registry.rs`: FontSubstitutes as above.
* `src/win32/ttfont/tests.rs`, `make test-real`: every font of the set as
  fetched parses in OTW's TrueType code, and GDI and DirectWrite select the
  stand-ins, with their glyphs and advance widths.
* `ttfont/tests.rs`'s FONTS.EXE tests (unit tests): each line of FONTS.EXE
  (`scripts/guests/fonts.c`) draws in its face as TrueType glyphs, and no
  character lacks a glyph; its CJK lines and a "Segoe UI" line with
  Chinese, Korean and an emoji, drawn by character, take what the face
  lacks from the linked fonts, and each such character draws as itself,
  not as the missing glyph.
* `crates/otw-win32-core/src/win32/gdi/mixed/tests.rs`: a bitmap face's
  line with Polish letters, an emoji and Han characters (each character's
  font, the face's own pixels around the linked ones, lpDx, the extents
  and DrawTextW); `mixtext_lines_measure_alike_in_every_text_function` in
  `crates/otw-win32-dwrite/src/win32/usp10/gdi_tests.rs` makes the checks
  of MIXTEXT.EXE (a program run by hand, deleted in #1048):
  every measure of such lines agrees, in a bitmap and a TrueType font.
* `crates/otw-win32-core/src/win32/fonts/installed_tests.rs`: installing,
  removing, replacing, what is refused, a damaged file never panicking,
  the registry at a restart and per user, a program's own install, the
  broadcast, and Windows' value names replayed from
  `fonts/testdata/fontinst2445-windows.txt`;
  `an_installed_font_is_enumerated_without_a_restart` (GDI) and
  `an_installed_font_is_in_the_system_collection_without_a_restart`
  (DirectWrite); `src/shell/tests/fonts.rs`: the Fonts page and the
  preview.
* `crates/otw-win32-core/src/win32/fonts/hostile_tests.rs`: fonts that lie
  about every count, offset and program, each header byte and each byte of
  a small CFF table at its worst, seeded random changes and charstrings,
  read, drawn and measured without a panic; the same checks on every way a
  font comes in.
* `src/win32/fontlink.rs`, `src/win32/ttfont/tests.rs` and
  `crates/otw-win32-dwrite/src/win32/dwrite.rs`: the font each character comes from, in GDI and in
  DirectWrite's MapCharacters; `src/win32/registry.rs`: SystemLink.
