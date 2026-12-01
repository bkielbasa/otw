---
title: "Fonts that measure like Windows': choosing free stand-ins by their numbers"
date: 2026-12-01
issue: [101]
tags: [gdi, directwrite, unicode, registry, testing]
description: "OTW's images got whatever fonts the build machine had. Picking a fixed set of free fonts for Windows programs meant reading their tables: which ones have Calibri's or Segoe UI's advance widths, why Droid Sans Fallback is not enough for Korean, and why Inconsolata needs DirectWrite's USE_TYPO_METRICS."
---

A Windows program does not ask for "a sans-serif font". It asks for
**Calibri** at 11 points, lays out a dialog for **Segoe UI** or **MS Shell
Dlg 2**, and lines up a log viewer in **Consolas**. If the font it gets is
wider, labels are cut off and lines wrap where they did not on Windows; if
it is a different font for Symbol or Wingdings, a check mark turns into the
letter "ü".

OTW's disk images used to get their fonts from the machine that built them:
the build script copied whatever DejaVu and Liberation `.ttf` files were in
`/usr/share/fonts`, and the release workflow `apt-get install`ed them first.
An image built on NixOS had different fonts from a release image, and a
program asking for Calibri got DejaVu Sans, whose letters have other widths (its "a" is 1255 units of 2048, Calibri's 981).

Issue #101 replaced that with a pinned set: a manifest of upstream URLs and
SHA-256 sums, a fetch script with a cache, and the licenses on drive C:.
Choosing what goes into it turned out to be a matter of reading font tables.

## What "stands in" means

Windows programs measure text in two ways, and a stand-in has to agree with
the original in both:

* **Advance widths**: how far each character moves the pen. They decide
  where lines wrap and whether "Cancel" fits its button.
* **Vertical metrics**: GDI's cell is the OS/2 table's `usWinAscent +
  usWinDescent`. A program that asks for a 16-pixel *cell* (a positive
  `lfHeight`) gets an em of `16 × unitsPerEm / (winAscent + winDescent)`,
  so a font with a taller cell draws smaller.

A *metric-compatible* font has the same advance for every character and the
same cell. Some exist because someone needed them: Red Hat's Liberation
fonts for Arial, Times New Roman and Courier New, Google's Carlito and
Caladea for Calibri and Cambria (made for Chrome OS so Office documents keep
their pagination), Gelasio for Georgia, and Microsoft's own **Selawik**, an
open-source font made to the metrics of Segoe UI so that web apps can fall
back to it.

The numbers were checked with fontTools, not taken from READMEs:

| Font | units/em | winAscent | winDescent | 'a' advance | for |
|---|---|---|---|---|---|
| Liberation Sans 2.1.5 | 2048 | 1854 | 434 | 1139 | Arial |
| Carlito 1.104 | 2048 | 1950 | 550 | 981 | Calibri |
| Selawik 1.01 | 2048 | 2210 | 514 | 1042 | Segoe UI (2210/514) |
| Wine's Tahoma | 2048 | 2049 | 423 | 1075 | Tahoma (2049/423) |
| Gelasio 1.008 | 2048 | **2600** | **800** | 1032 | Georgia |

Gelasio keeps Georgia's widths, but its current release has a much deeper
Windows descent, so its GDI cell is 1.66 em. It is still the closest free
font for Georgia; it is listed as "widths only".

## Where nothing is metric-compatible

For Verdana, Trebuchet MS and Consolas there is no free metric clone. For
those the question becomes: which free font is closest on the dimension that
matters most? For a monospace font that is the one advance width every
character shares, since it decides the columns:

```mermaid
xychart-beta
    title "Monospace advance width (em)"
    x-axis ["Inconsolata", "Consolas", "Inconsolata SemiExp.", "Cascadia Mono", "DejaVu Sans Mono", "Courier New"]
    y-axis "em" 0.45 --> 0.62
    bar [0.500, 0.550, 0.550, 0.586, 0.602, 0.600]
```

Inconsolata is a variable font with a width axis. Its regular width is
0.500 em, but its **SemiExpanded** static instance is 550 units of 1000:
exactly Consolas' 1126 of 2048. Microsoft's Cascadia Mono, the obvious
candidate, is 0.586 em, and its static TTFs are only in a 25 MB archive.
So Consolas maps to Inconsolata SemiExpanded, and Lucida Console (1234/2048)
to DejaVu Sans Mono (1233/2048).

### DirectWrite and USE_TYPO_METRICS

Inconsolata has a catch. Its Windows ascent and descent are 1004 and 454:
a line of 1.46 em, because the Windows metrics must cover the tallest
accented glyph or GDI clips it. Its *typographic* metrics are 859 and 190, a
line of 1.05 em, and it sets bit 7 of `fsSelection`, **USE_TYPO_METRICS**,
which tells layout engines to use them.

GDI ignores the bit, as on Windows. DirectWrite honours it, but OTW's
DirectWrite and its console (which draws with the first of Cascadia Mono,
Consolas, DejaVu Sans Mono...) used the Windows metrics for every font. With
Consolas now resolving to Inconsolata, the console's 15-pixel em would have
had 22-pixel lines instead of Windows' 16. OTW's font database now reads the
bit: DirectWrite's ascent and descent are the typographic ones when a font
asks for them, and the Windows ones stay for GDI and GDI+.

## CJK: one font is not enough

OTW draws TrueType outlines (`glyf`), not CFF, which rules out Noto Sans CJK
and Source Han Sans. Droid Sans Fallback (Apache 2.0, from Android) is
TrueType, and the brief named it as the CJK fallback. Counting its cmap
showed what it was for on Android:

| Range | Droid Sans Fallback Full | NanumGothic |
|---|---|---|
| CJK Unified Ideographs (20,992) | 20,902 | 0 |
| Hiragana, Katakana (192) | 181 | 0 |
| Hangul syllables (11,172) | **3** | 11,172 |

Android shipped Korean in a separate font. So Japanese and Chinese names (MS
Gothic, Meiryo, SimSun, Microsoft YaHei, PMingLiU, also as "ＭＳ ゴシック",
"宋体", ...) go to Droid Sans Fallback, and Korean ones (Malgun Gothic,
Gulim, "맑은 고딕") to Nanum Gothic (OFL, 2 MB).

## Symbol and Wingdings: code points, not looks

A program that writes "a" in the Symbol font means α. Symbol fonts have a
(3,0) "symbol" cmap whose characters sit at U+F020-U+F0FF; Windows maps a
code 0x61 to U+F061. A stand-in therefore needs the *same assignments*, not
just similar pictures. LibreOffice's OpenSymbol maps its symbols to Unicode
and the private use area, so "a" would not be α. Wine's own Symbol has
all 189 of Symbol's glyphs at the right codes, and Wine's Wingdings has 49 of
224: bullets, check marks, boxes and arrows, the ones Word bullets and
installer pages use. Both are LGPL 2.1, as is Wine's Tahoma.

## One table, three APIs, and the registry

```mermaid
flowchart LR
    P[Program asks for<br/>'MS Shell Dlg 2'] --> S{SUBSTITUTES<br/>Windows' FontSubstitutes}
    S -->|Tahoma| F{a font named Tahoma?}
    F -->|yes: Wine's| T[tahoma.ttf]
    F -->|no: Linux host| A{ALIASES<br/>first that is there}
    A --> D[DejaVu Sans]
    P2[Program asks for 'Calibri'] --> S
    S -->|unchanged| F2{a font named Calibri?}
    F2 -->|no| A2{ALIASES}
    A2 --> C[Carlito]
    R[(HKLM\...\FontSubstitutes<br/>Calibri = Carlito<br/>MS Shell Dlg 2 = Tahoma)] -.written from.- S
    R -.- A2
```

GDI's `CreateFont`, DirectWrite's `FindFamilyName` and GDI+'s font families
all go through `FontDb::family_index`, which applies the substitutes and the
aliases. GDI+ used fixed Segoe UI design units for every family; it now
reports the stand-in's (Calibri's cell is Carlito's 1950 + 550). The same
mapping is written into `FontSubstitutes` in the registry for programs that
read it, without overwriting values a user changed.

A Windows name can also be one *face* of a family: Segoe UI Semibold is a
GDI family of its own on Windows, but in Selawik it is a style of "Selawik".
An alias target therefore matches a family, else faces by their Windows
family or full name ("Selawik Semibold" alone, "Inconsolata SemiExpanded"
with its Bold).

## Pinning and fetching

```mermaid
sequenceDiagram
    participant B as build-os-image.sh / release.yml
    participant F as fetch-fonts.py
    participant C as ~/.cache/otw/fonts/<sha256>/
    participant U as upstream (GitHub, Wine, AOSP)
    B->>F: --dest EXTRA/WINDOWS/FONTS
    loop each source of fonts.manifest
        F->>C: file with this sum?
        alt cached
            C-->>F: bytes
        else not cached (and not --offline)
            F->>U: GET url
            U-->>F: bytes
            F->>F: SHA-256 = manifest's? else stop, naming the source
            F->>C: keep
        end
    end
    F->>B: 50 .ttf (21.2 MiB) + LICENSES/ + FONTS.TXT
```

Archives (Liberation, DejaVu, Selawik) are pinned by the archive's sum;
single files from repositories by a commit hash in the URL and the file's
sum. A changed upstream file or a broken download stops the build with the
source's name rather than producing an image with a font missing.

## Checking it

Unit tests build font databases from synthetic faces and check every name
(Calibri → Carlito, Segoe UI Semibold → only Selawik Semibold, MS Shell
Dlg → Microsoft Sans Serif → Tahoma, 宋体 → Droid Sans Fallback), that every
alias's first choice is in the manifest, and that a synthetic font with
USE_TYPO_METRICS gets its typographic metrics. Under `make test-real`, every
fetched font is parsed by OTW's own TrueType code and selected through GDI,
and a small test program, FONTS.EXE, draws a line in each Windows name with
`ExtTextOutW(ETO_GLYPH_INDEX)` after `GetGlyphIndicesW(...,
GGI_MARK_NONEXISTING_GLYPHS)`, ending with the number of characters no font
had. On bare metal (QEMU, the image built by `build-os-image.sh` with the
fetched set), FONTS.EXE started from the Run dialog draws all 22 lines:
Carlito, Caladea and Gelasio for the Office fonts, Selawik's Regular,
Semibold and Light for the three Segoe UI names, Wine's Tahoma for MS
Shell Dlg 2, Inconsolata for Consolas, α β γ from Symbol's "abg", check
marks and arrows from Wingdings, Japanese, Chinese and Korean, and the
monochrome emoji.

## What it teaches

* "Metric-compatible" is checkable: `hmtx` and the OS/2 table say it, and
  sometimes say less than the README (Gelasio's cell).
* For a monospace stand-in, one number matters most, and a width instance of
  a variable font can hit it exactly.
* A fallback font's name says little about its coverage: count the cmap.
* GDI and DirectWrite measure lines differently, and fonts made for the web
  rely on DirectWrite's reading of USE_TYPO_METRICS.
