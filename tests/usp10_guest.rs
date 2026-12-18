//! Uniscribe (#718), in the headless runner: `USP.EXE` and `USP32.EXE`
//! (scripts/guests/usp10.c, built by scripts/build-usp10-guest.sh) draw
//! Polish, Japanese and emoji through ScriptStringAnalyse(SSA_GLYPHS |
//! SSA_FALLBACK) and ScriptStringOut, and through ScriptItemize,
//! ScriptShape, ScriptPlace and ScriptTextOut; then OpenType shaping
//! (#794): Arabic, a Latin ligature and kerning, combining acutes. A string's width must be
//! GetTextExtentPoint32W's, its logical widths and CPtoX edges must add
//! up to it, XtoCP past its end must be its length, and ScriptStringOut
//! (ScriptTextOut for text the font has) must draw TextOutW's very
//! pixels. Then (#795) an "&File" menu string in each SSA_HOTKEY mode
//! against DrawTextW, SSA_FIT, piDx, SSA_DZWG, the item chain's
//! SCRIPT_CONTROL and SCRIPT_STATE, and the System raster font against
//! TextOutW. Then (#799) items through bidi embeddings, overrides and
//! isolates and SCRIPT_CONTROL's overrides and bounds, ScriptShape's
//! SCRIPT_STATE flags, ScriptBreak by script, pbInClass, SSA_METAFILE
//! (on a metafile DC too), the item chain on the System raster font and
//! Arabic-Indic digits in DejaVu Sans. Then (#798) GDI's own TextOutW,
//! GetTextExtentPoint32W and DrawTextW of Arabic and Hebrew against
//! ScriptStringOut, and (#806, #807) bracket pairs (rule N0) against
//! fUseStandardBidi, and fArabicNumContext. Then (#809) DrawTextW's
//! DT_RTLREADING against TextOutW with TA_RTLREADING,
//! GetCharacterPlacementW's reordered and shaped glyphs drawn against
//! TextOutW, ETO_PDY against lpDx, and (#810) ScriptStringOut of Arabic
//! on the System raster font against TextOutW. Then (#819)
//! GetCharacterPlacementW's GCP_CLASSIN against pbInClass, GCP_GLYPHSHAPE
//! of display-order text, GCP_JUSTIFY and GCP_DIACRITIC, and (#820)
//! DrawTextW's prefix underline in a right-to-left line and ETO_PDY's
//! rises on the System font; (#816, #817) bidi controls in TextOutW and a
//! right-to-left paragraph of Latin text. Every check is what Windows
//! does (#829: scripts/windows-oracle/guests.py runs the same programs
//! there, with the same two font files beside them). Exit code: the
//! number of failed checks; each prints a FAIL line.

#[path = "common/test_dir.rs"]
mod test_dir;

const USP_EXE: &[u8] = include_bytes!("../binaries/guests/USP.EXE");
const USP32_EXE: &[u8] = include_bytes!("../binaries/guests/USP32.EXE");
/// The fonts the guest loads from beside itself (AddFontResourceExW), on
/// Windows too (scripts/windows-oracle/guests.py), so both shape the same
/// font files.
const FONTS: [(&str, &[u8]); 2] = [("DejaVuSans.ttf", include_bytes!("../fonts/DejaVuSans.ttf")), ("Carlito-Regular.ttf", include_bytes!("../fonts/Carlito-Regular.ttf"))];

#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn uniscribe_measures_and_draws_text_as_gdi_does() {
    for (exe, bytes, pointer) in [("USP.EXE", USP_EXE, 8), ("USP32.EXE", USP32_EXE, 4)] {
        let drive = test_dir::TestDir::new(&format!("usp10-{exe}"));
        std::fs::create_dir_all(drive.join("OTW")).unwrap();
        std::fs::write(drive.join("OTW").join(exe), bytes).unwrap();
        for (name, font) in FONTS {
            std::fs::write(drive.join("OTW").join(name), font).unwrap();
        }
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
            .arg("--run")
            .arg(drive.join("OTW").join(exe))
            .env("OTW_DRIVE_C", &drive)
            .env("OTW_HOST_CLIPBOARD", "0")
            .env_remove("OTW_STUB_MISSING")
            .env_remove("OTW_IDLE_EXIT")
            .output()
            .expect("otw-vm starts");
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        println!("{exe}:\n{stdout}\n{}", String::from_utf8_lossy(&output.stderr));
        assert!(stdout.contains(&format!("pointer size {pointer}")), "{exe} ran:\n{stdout}");
        // Every line drawn through both paths.
        for line in 0..4 {
            assert!(stdout.contains(&format!("line {line}: ScriptStringOut draws as TextOutW")), "{exe} line {line}:\n{stdout}");
            assert!(stdout.contains(&format!("line {line}: chain glyphs")), "{exe} line {line}:\n{stdout}");
        }
        // What the guest prints is what Windows prints (#829: the oracle's
        // run 50343763129 passes every one of its checks (470 then; 494 in run 50375896949), and the lines below with
        // glyph numbers are the same there: DejaVu Sans and Carlito are
        // loaded from beside the program on both). Lines with pixel
        // widths are OTW's own rasterizer's (Windows hints DejaVu Sans'
        // advances a pixel or two narrower) and its fallback fonts'.
        //
        // OpenType (#794): salam's joining forms and lam-alef in DejaVu
        // Sans (meem, lam-alef, seen.init from the right); Carlito's ffi
        // ligature and kerned AV (18 against 19 unkerned); a letter and
        // its combining acute the precomposed glyph. Segoe UI alone:
        // OTW's stand-in has no Arabic (Windows' has).
        for want in [
            "salam DejaVu Sans item 0: rtl ScriptShape hr=00000000 glyphs 1390 5366 5293 clusters 2 1 1 0",
            "salam Segoe UI ScriptShape hr=80040200",
            "latin Carlito item 0: ScriptShape hr=00000000 glyphs 111 76 49 59 2 3 40 clusters 0 1 1 1 2 3 4 5 6 advances 17 26 14 16 7 18 18",
            "acute DejaVu Sans item 0: ScriptShape hr=00000000 glyphs 163 3 131 clusters 0 0 1 2 2",
            "DejaVu Sans seen 1377 init -> 5293",
            "office ScriptShapeOpenType with no script tag hr=80070057",
            "office ScriptShapeOpenType hr=00000000 glyphs 4",
            "office ScriptShapeOpenType liga off hr=00000000 glyphs 6",
            "office ScriptShapeOpenType with a range of no features hr=00000000 glyphs 6",
            "AV ScriptPlaceOpenType hr=00000000 advances 18 18, kern off 19 18",
            "AV ScriptPlaceOpenType with no script tag hr=80070057",
        ] {
            assert!(stdout.contains(want), "{exe}: no {want:?}:\n{stdout}");
        }
        // #795: the hotkey modes, SSA_FIT, piDx and the System raster font.
        for line in [
            "hotkey SSA_HOTKEY draws as DrawTextW",
            // The hidden '&' shares F's cell.
            "hotkey SSA_HOTKEY: F at 5-10",
            "hotkey SSA_HIDEHOTKEY draws as TextOutW of File",
            "hotkey SSA_HOTKEYONLY: 1 inked rows",
            "piDx 20 30 40: hr=00000000 size 90x",
            "System font: ScriptStringOut draws as TextOutW",
            "System font SSA_HOTKEY draws as DrawTextW",
            // #799, as Windows answers (#829): the embedding codes are
            // items of their own, the isolates letters.
            "items of a RLE b PDF c: hr=00000000 [0 level 0 rtl 0 override 0 linkb 0 linka 0] [1 level 0 rtl 1 override 0 linkb 0 linka 0] [2 level 2",
            "items of RLO abc PDF: hr=00000000 [0 level 0 rtl 1 override 0 linkb 0 linka 0] [1 level 1 rtl 1 override 1",
            "items of a RLI b PDI c: hr=00000000 [0 level 0 rtl 0 override 0 linkb 0 linka 0]",
            "Hebrew bracket fInhibitSymSwap: glyphs 3: 1320 12 1319",
            "right-to-left bracket item: at 1 rtl 1 glyph 12, with fInhibitSymSwap 11",
            "ZWJ: zero width 1, with fDisplayZWG 0",
            "salam DejaVu Sans: 3 glyphs, fInhibitLigate 3",
            "ksha ScriptBreak char stops 100",
            "Thai vowel ScriptBreak fInvalid: after a space 0, alone 1, a second one 001",
            "DejaVu Arabic digits: glyphs 1410 1411 1412, cmap U+0661.. 1410 1411 1412, of 1 2 3 20 21 22",
            "SSA_METAFILE draws as TextOutW",
            "Raster chain: fNoGlyphIndex 0, width 82 (GetTextExtentPoint32W 82), height 16 (16), ScriptTextOut draws as TextOutW",
            // #798: GDI's own text of complex scripts, shaped as
            // Uniscribe shapes it.
            "salam: TextOutW draws as ScriptStringOut",
            "shalom: TextOutW draws as ScriptStringOut",
            "salam alaykum: TextOutW draws as ScriptStringOut",
            "ab shalom cd: TextOutW draws as ScriptStringOut",
            "salam: DrawTextW draws as TextOutW",
            "salam: TextOutW differs from ExtTextOutW(ETO_IGNORELANGUAGE)",
            // #806: rule N0 pairs the brackets; fUseStandardBidi does not.
            "alef bet xy (abc) gimel: character 10 at level 2",
            "alef bet xy (abc) gimel (fUseStandardBidi): character 10 at level 1",
            "alef ab [x(y)z] bet: character 11 at level 2",
            "alef ab [x(y)z] bet (fUseStandardBidi): character 11 at level 1",
            "HEBREW book(s): character 13 at level 2",
            // #807: fArabicNumContext (the digits stay European with it).
            "12$: '$' at level 2, with fArabicNumContext 1",
            "12 ab 34 context 1: first digits' glyphs 20 21",
            "12 ab 34 context 0: first digits' glyphs 20 21",
            // #809: DrawTextW's DT_RTLREADING, GetCharacterPlacementW's
            // reordering; ExtTextOutW's ETO_PDY draws unshaped.
            "ab shalom: DrawTextW(DT_RTLREADING) draws as TextOutW(TA_RTLREADING)",
            "salam alaykum 12: DrawTextW(DT_RTLREADING) draws as TextOutW(TA_RTLREADING)",
            "salam GetCharacterPlacementW: width 49 height 28 nGlyphs 3 nMaxFit 4 glyphs 1390 5366 5293 dx 15 14 20 order 2 1 1 0 carets 48 28 28 14 classes 2 2 2 2 out 0645 0627 0644 0633",
            "salam: ExtTextOutW(ETO_GLYPH_INDEX) of GetCharacterPlacementW's glyphs draws as TextOutW",
            "salam GetCharacterPlacementW(GCP_REORDER): nGlyphs 4 order 2 1 1 0",
            "salam: ExtTextOutW(ETO_PDY) draws as ExtTextOutW(ETO_IGNORELANGUAGE, lpDx)",
            // #810: Arabic on the System raster font shaped.
            "System salam: ScriptStringOut draws as TextOutW",
            "System ab salam.txt: ScriptStringOut draws as TextOutW",
            // #819: GetCharacterPlacementW's preset classes, display-order
            // shaping, justification (the trailing space kept) and
            // diacritics (GCP_DIACRITIC changes nothing).
            "nGlyphs 5 nMaxFit 5 order 4 3 2 1 0",
            "(GetCharacterPlacementW's lpCaretPos the same)",
            "'!' at 0, with GCPCLASS_PREBOUNDRTL at 3",
            "nGlyphs 4 nMaxFit 4 order 3 2 1 0",
            "classes 2 2 2 2 glyphs 1331 1344 3 4 out 05dc 05e9 0020 0021",
            "salam GCP_GLYPHSHAPE without GCP_REORDER: glyphs are the reordered call's, out is the input",
            "salam display order: ExtTextOutW(ETO_GLYPH_INDEX) of GCP_GLYPHSHAPE's glyphs draws as TextOutW",
            "JUSTIFY shalom olam: target 135, lpDx sum 135, width 135, nMaxFit 10",
            "JUSTIFY ab cd ef: target 110, lpDx sum 110, width 110, nMaxFit 9",
            "dagesh's lpDx 17, with GCP_DIACRITIC 17",
            // #820: DrawTextW's prefix underline under shin, a pixel to
            // the right of its cell; ETO_PDY's rises on the System font.
            "DejaVu Sans &shalom: underline 48..64, shin 47..63",
            "DejaVu Sans &shalom DT_RTLREADING: underline 48..64, shin 47..63",
            "System &shalom: underline 35..45, shin 34..44",
            "System abcd: ExtTextOutW(ETO_PDY) with a rise draws as TextOutW of the pieces",
            "System ab zhe zhe: ExtTextOutW(ETO_PDY) with a rise draws as TextOutW of the pieces",
            // #817, #816.
            "DejaVu Sans: a right-to-left paragraph of abc. (abc) 12. .abc draws as .abc (abc) .12 abc.",
            "System: a right-to-left paragraph of abc. (abc) 12. .abc draws as .abc (abc) .12 abc.",
            "DejaVu Sans: a ALM LRM LRE PDF b draws as ab, width 30 (ab 30); a RLI b is wider: 1",
            "System: a ALM LRM LRE PDF b draws as ab, width 16 (ab 16); a RLI b is wider: 1",
            // #853: DrawTextW's line is Uniscribe's, kerned and ligated;
            // a hidden prefix is one more character of the cluster after
            // it. #850: the edges and the underline inside a ligature
            // and a marked cluster, the far edge of a right-to-left
            // line, a mark's fZeroWidth and fDiacritic.
            "DrawTextW of File, AV, To, office draws as ScriptStringOut",
            "DrawTextW of File, AV, To, office differs from TextOutW",
            "&salam: edges 49..39 39..29 29..22 22..15 15..0",
            "s&alam: edges 49..29 29..24 24..19 19..15 15..0",
            "s&alam: underline 30..39, the prefix's and the letter's edges 30..39",
            "sa&lam (lam &alef): underline 26..34, the prefix's and the letter's edges 26..34",
            "&beh fatha beh: edges 31..28 28..26 26..24 24..0",
            "beh &fatha beh: underline 35..38, the prefix's and the letter's edges 35..38",
            "salam: x 0 is 4/0",
            "shin dagesh lamed: x 0 is 2/1",
            "shin dagesh lamed: 1 item(s), glyphs 1331(zw 0 dia 0 cs 1) 1309(zw 1 dia 1 cs 0) 1344(zw 0 dia 0 cs 1)",
            "beh fatha beh: 1 item(s), glyphs 5258(zw 0 dia 0 cs 1) 1399(zw 1 dia 1 cs 0) 5259(zw 0 dia 0 cs 1)",
            "x acute: 1 item(s), glyphs 91(zw 0 dia 0 cs 1) 690(zw 1 dia 1 cs 0)",
            // #852: GetCharacterPlacementW on the System font (Windows'
            // very lines).
            "System a zhe b: width 16 nGlyphs 3 nMaxFit 3 order 0 1 2 dx 8 0 8 carets 0 8 8 classes 1 1 1 glyphs 97 32 98 out 0061 0416 0062",
            "System ab shalom cd REORDER: width 39 nGlyphs 10 nMaxFit 10 order 0 1 2 6 5 4 3 7 8 9 dx 8 8 4 0 0 0 0 4 7 8 carets 0 8 16 19 19 19 19 20 24 31 classes 1 1 1 2 2 2 2 1 1 1 glyphs 97 98 32 32 32 32 32 32 99 100",
            "System shin lamed 12 REORDER: width 20 nGlyphs 5 nMaxFit 5 order 4 3 2 0 1 dx 8 8 4 0 0 carets 20 20 19 7 15 classes 2 2 2 4 4 glyphs 49 50 32 32 32 out 0031 0032 0020 05dc 05e9",
            "System shalom JUSTIFY to 70: width 70 nGlyphs 4 nMaxFit 4 order 3 2 1 0 dx 23 23 24 0 carets 69 69 45 22 classes 2 2 2 2 glyphs 32 32 32 32",
            "System abc JUSTIFY +40: width 63 nGlyphs 3 nMaxFit 3 order 0 1 2 dx 28 28 7 carets 0 28 56 classes 1 1 1 glyphs 97 98 99",
            // #851: signs beside numbers, fDigitSubstitute's digits.
            "items of $12 in a right-to-left paragraph: hr=00000000 [0 level 2 rtl 0 override 0 linkb 0 linka 0]\n",
            "items of 123 abc with fDigitSubstitute: hr=00000000 [0 level 2 rtl 0 override 0 linkb 0 linka 0] [3 level 0 rtl 0 override 0 linkb 0 linka 0]",
            "items of 12 34 with fDigitSubstitute: hr=00000000 [0 level 2 rtl 0 override 0 linkb 0 linka 0] [2 level 0 rtl 0 override 0 linkb 0 linka 0] [3 level 2 rtl 0 override 0 linkb 0 linka 0]",
            "items of 12.5 with fDigitSubstitute: hr=00000000 [0 level 2 rtl 0 override 0 linkb 0 linka 0]\n",
        ] {
            assert!(stdout.contains(line), "{exe}: no {line:?}:\n{stdout}");
        }
        let failed: Vec<&str> = stdout.lines().filter(|l| l.starts_with("FAIL")).collect();
        assert!(failed.is_empty(), "{exe}: {failed:#?}");
        assert!(stdout.contains("checks, 0 failed"), "{exe} finished:\n{stdout}");
        assert_eq!(output.status.code(), Some(0), "{exe}");
    }
}
