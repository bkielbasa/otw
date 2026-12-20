---
program: textanalyzer.cpp
issues: [818, 439]
prints: "what DirectWrite's IDWriteTextAnalyzer(1) answers for a few strings and fonts/LiberationSans-Regular.ttf ..."
kept_as:
  - crates/otw-win32-dwrite/src/win32/dwrite/analyzer.rs
---

# textanalyzer: `textanalyzer.cpp`

| Program | Prints | Kept as |
| --- | --- | --- |
| `textanalyzer.cpp` | what DirectWrite's IDWriteTextAnalyzer(1) answers for a few strings and `fonts/LiberationSans-Regular.ttf`: AnalyzeScript's runs and script numbers, AnalyzeBidi's explicit and resolved levels (with marks, embeddings, overrides, an isolate and paired brackets: #818), AnalyzeLineBreakpoints' conditions (of a whole text and a part of one), AnalyzeNumberSubstitution's sink calls, GetGlyphs' clusters, glyphs and shaping properties, the advances of GetGlyphPlacements and GetGdiCompatibleGlyphPlacements, GetScriptProperties, GetTextComplexity (#439) | inline, in `crates/otw-win32-dwrite/src/win32/dwrite/analyzer.rs`'s tests |

Run 49656817041 (2026-12-15, Windows 10.0.26100, `cl /EHsc textanalyzer.cpp
dwrite.lib`, run as `textanalyzer.exe PATH\fonts\LiberationSans-Regular.ttf`,
from `ci.yml` on branch `ci-439`): DirectWrite's text analyzer, #439.
