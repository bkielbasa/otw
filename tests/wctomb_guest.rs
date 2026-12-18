//! What a program gets in a code page for characters the code page lacks
//! (#707), in the headless runner: `WCTOMB.EXE` and `WCTOMB32.EXE`
//! (scripts/guests/wctomb.c, built by scripts/build-wctomb-guest.sh) call
//! WideCharToMultiByte with a table of characters, code pages, flags and
//! default characters, then read a CreateWindowExW title with
//! GetWindowTextA and CF_UNICODETEXT as CF_TEXT. As Windows: a character
//! the code page lacks is its best fit from Microsoft's tables (ż as 'z',
//! ∞ as '8' in 1252), unless WC_NO_BEST_FIT_CHARS; lpUsedDefaultChar says
//! whether the default character was put in; UTF-8 heeds only
//! WC_ERR_INVALID_CHARS; too small a buffer is ERROR_INSUFFICIENT_BUFFER.
//! The program runs from C:\OTW\Żółw, with a file zażółć.txt there: the A
//! file functions give their names in the code page, Żółw as Zólw and
//! zażółć as zazólc, as Windows does; FindFirstFileW the name whole (#716).
//! The A environment functions read and give text in the code page with
//! best fits (#783); GetLocaleInfoA converts in the locale's own code page
//! (#782). Text a W function hands an ANSI program's procedure or hook
//! is its best fit too (#788). The OEM code pages (437, 850, 852, 866,
//! CP_OEMCP as 437) convert with their own tables, CharToOem and
//! OemToChar between the code pages (#787); what they lack is its best
//! fit as measured on Windows, CharToOem's default '_' (#781). A Unicode
//! WH_CBT hook gets CREATESTRUCTW's names in UTF-16 and the other CBT codes;
//! WH_CALLWNDPROC(RET) hooks are called around a sent message, the text in
//! each hook's form (#793).
//!
//! Every line expected here is what the same two programs printed on real
//! Windows: Windows Server 2025 Datacenter 24H2, build 10.0.26100.34034
//! (GitHub's windows-latest runner, scripts/windows-oracle/guests.py),
//! run https://github.com/bkielbasa/otw/actions/runs/50309333321; the
//! lines that were there before it the same in run 50305170450 and on
//! Server 2022 (10.0.20348.6019, run 50303745427). That is where #823
//! (WideCharToMultiByte's flags), #824 (QueryFullProcessImageNameA
//! without best fit), #825 (the hooks SetWindowsHookEx refuses, the text
//! converted along a hook chain, the hooks' wParam) and #826 (the OEM
//! code page's glyph characters) come from.

#[path = "common/test_dir.rs"]
mod test_dir;

const WCTOMB_EXE: &[u8] = include_bytes!("../binaries/guests/WCTOMB.EXE");
const WCTOMB32_EXE: &[u8] = include_bytes!("../binaries/guests/WCTOMB32.EXE");

#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn wide_char_to_multi_byte_best_fits_as_windows_does() {
    for (exe, bytes) in [("WCTOMB.EXE", WCTOMB_EXE), ("WCTOMB32.EXE", WCTOMB32_EXE)] {
        let drive = test_dir::TestDir::new(&format!("wctomb-{exe}"));
        let folder = drive.join("OTW").join("Żółw");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(exe), bytes).unwrap();
        std::fs::write(folder.join("zażółć.txt"), b"x").unwrap();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
            .arg("--run")
            .arg(folder.join(exe))
            .env("OTW_DRIVE_C", &drive)
            .env("OTW_HOST_CLIPBOARD", "0")
            .output()
            .expect("otw-vm runs");
        let _ = std::fs::remove_dir_all(&drive);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let context = format!("{exe}\nstdout:\n{stdout}\nstderr:\n{}", String::from_utf8_lossy(&output.stderr));
        let lines: Vec<&str> = stdout.lines().map(str::trim).filter(|l| l.contains(" ret=") || *l == "done").collect();
        // Windows-1252 bytes in hex, as the program reports them.
        let hex = |text: &str| text.chars().map(|c| format!("{:02x}", c as u32)).collect::<Vec<_>>().join(" ");
        let expected = [
            // Zażółć in the ANSI code page: ż ł ć as their best fits.
            "acp ret=7 err=0 used=0 bytes=5a 61 7a f3 6c 63 00",
            // ą ∞ ＂ р 中: best fits for the first three, '?' for the rest.
            "1252 ret=6 err=0 used=1 bytes=61 38 22 3f 3f 00",
            "1252-nobestfit ret=6 err=0 used=1 bytes=3f 3f 3f 3f 3f 00",
            "1252-default ret=6 err=0 used=1 bytes=2a 2a 2a 2a 2a 00",
            "1252-fit-default ret=6 err=0 used=1 bytes=61 38 22 2a 2a 00",
            "1252-fit-only ret=6 err=0 used=0 bytes=5a 61 7a f3 6c 63",
            "1252-question ret=1 err=0 used=0 bytes=3f",
            "1250 ret=7 err=0 used=0 bytes=5a 61 bf f3 b3 e6 00",
            // 1250's ¿ best-fits to '?', the default character.
            "1250-inverted ret=1 err=0 used=1 bytes=3f",
            "1250-inverted-default ret=1 err=0 used=1 bytes=23",
            "1251 ret=2 err=0 used=0 bytes=61 f0",
            "1252-sep ret=2 err=0 used=0 bytes=65 b4",
            "1252-composite ret=1 err=0 used=0 bytes=e9",
            "1252-composite-fit ret=2 err=0 used=0 bytes=7a 78",
            // #823: ż composed has no byte without best fits: the default
            // character, whatever WC_SEPCHARS and WC_DISCARDNS say.
            "1252-composite-sepchars ret=2 err=0 used=1 bytes=3f 78",
            "1252-composite-discardns ret=2 err=0 used=1 bytes=3f 78",
            "1252-composite-defaultchar ret=2 err=0 used=1 bytes=23 78",
            "1252-surrogates ret=2 err=0 used=1 bytes=3f 3f",
            "1252-size ret=7 err=0 used=0 bytes=",
            "1252-small ret=0 err=122 used=0 bytes=5a 61 7a",
            "1252-badflag ret=0 err=1004 used=- bytes=",
            // #823: WC_ERR_INVALID_CHARS is UTF-8's (ERROR_INVALID_FLAGS).
            "1252-errinvalid ret=0 err=1004 used=- bytes=",
            "utf8 ret=11 err=0 used=- bytes=5a 61 c5 bc c3 b3 c5 82 c4 87 00",
            "utf8-lone ret=5 err=0 used=- bytes=61 ef bf bd 62",
            "utf8-lone-err ret=0 err=1113 used=- bytes=",
            // #823: UTF-8 takes WC_NO_BEST_FIT_CHARS.
            "utf8-nobestfit ret=11 err=0 used=- bytes=5a 61 c5 bc c3 b3 c5 82 c4 87 00",
            "utf8-used ret=5 err=0 used=1 bytes=61 ef bf bd 62",
            "utf8-small ret=0 err=122 used=- bytes=5a 61 00",
            // #823: WC_COMPOSITECHECK (default character '#'), without best
            // fits and with them, with no flag more, WC_SEPCHARS,
            // WC_DISCARDNS and WC_DEFAULTCHAR: é, ż, й, q and an acute, e
            // and two marks, a mark alone, й in 1251, ż in 437, a and two
            // marks, two marks alone, a digit and two marks.
            "cc-eacute-nobestfit ret=2 err=0 used=0 bytes=e9 78",
            "cc-eacute-nobestfit-sepchars ret=2 err=0 used=0 bytes=e9 78",
            "cc-eacute-nobestfit-discardns ret=2 err=0 used=0 bytes=e9 78",
            "cc-eacute-nobestfit-defaultchar ret=2 err=0 used=0 bytes=e9 78",
            "cc-eacute ret=2 err=0 used=0 bytes=e9 78",
            "cc-eacute-sepchars ret=2 err=0 used=0 bytes=e9 78",
            "cc-eacute-discardns ret=2 err=0 used=0 bytes=e9 78",
            "cc-eacute-defaultchar ret=2 err=0 used=0 bytes=e9 78",
            "cc-zdot-nobestfit ret=2 err=0 used=1 bytes=23 78",
            "cc-zdot-nobestfit-sepchars ret=2 err=0 used=1 bytes=23 78",
            "cc-zdot-nobestfit-discardns ret=2 err=0 used=1 bytes=23 78",
            "cc-zdot-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
            "cc-zdot ret=2 err=0 used=0 bytes=7a 78",
            "cc-zdot-sepchars ret=2 err=0 used=0 bytes=7a 78",
            "cc-zdot-discardns ret=2 err=0 used=0 bytes=7a 78",
            "cc-zdot-defaultchar ret=2 err=0 used=0 bytes=7a 78",
            "cc-ibreve-nobestfit ret=2 err=0 used=1 bytes=23 78",
            "cc-ibreve-nobestfit-sepchars ret=2 err=0 used=1 bytes=23 78",
            "cc-ibreve-nobestfit-discardns ret=2 err=0 used=1 bytes=23 78",
            "cc-ibreve-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
            "cc-ibreve ret=2 err=0 used=1 bytes=23 78",
            "cc-ibreve-sepchars ret=2 err=0 used=1 bytes=23 78",
            "cc-ibreve-discardns ret=2 err=0 used=1 bytes=23 78",
            "cc-ibreve-defaultchar ret=2 err=0 used=1 bytes=23 78",
            "cc-qacute-nobestfit ret=3 err=0 used=1 bytes=71 23 78",
            "cc-qacute-nobestfit-sepchars ret=3 err=0 used=1 bytes=71 23 78",
            "cc-qacute-nobestfit-discardns ret=2 err=0 used=0 bytes=71 78",
            "cc-qacute-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
            "cc-qacute ret=3 err=0 used=0 bytes=71 b4 78",
            "cc-qacute-sepchars ret=3 err=0 used=0 bytes=71 b4 78",
            "cc-qacute-discardns ret=2 err=0 used=0 bytes=71 78",
            "cc-qacute-defaultchar ret=2 err=0 used=1 bytes=23 78",
            "cc-two-nobestfit ret=3 err=0 used=1 bytes=e9 23 78",
            "cc-two-nobestfit-sepchars ret=3 err=0 used=1 bytes=e9 23 78",
            "cc-two-nobestfit-discardns ret=2 err=0 used=0 bytes=e9 78",
            "cc-two-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
            "cc-two ret=3 err=0 used=0 bytes=e9 5e 78",
            "cc-two-sepchars ret=3 err=0 used=0 bytes=e9 5e 78",
            "cc-two-discardns ret=2 err=0 used=0 bytes=e9 78",
            "cc-two-defaultchar ret=2 err=0 used=1 bytes=23 78",
            "cc-lone-nobestfit ret=2 err=0 used=1 bytes=23 78",
            "cc-lone-nobestfit-sepchars ret=2 err=0 used=1 bytes=23 78",
            "cc-lone-nobestfit-discardns ret=1 err=0 used=0 bytes=78",
            "cc-lone-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
            "cc-lone ret=2 err=0 used=0 bytes=b4 78",
            "cc-lone-sepchars ret=2 err=0 used=0 bytes=b4 78",
            "cc-lone-discardns ret=1 err=0 used=0 bytes=78",
            "cc-lone-defaultchar ret=2 err=0 used=1 bytes=23 78",
            "cc-ibreve-1251-nobestfit ret=2 err=0 used=0 bytes=e9 78",
            "cc-ibreve-1251-nobestfit-sepchars ret=2 err=0 used=0 bytes=e9 78",
            "cc-ibreve-1251-nobestfit-discardns ret=2 err=0 used=0 bytes=e9 78",
            "cc-ibreve-1251-nobestfit-defaultchar ret=2 err=0 used=0 bytes=e9 78",
            "cc-ibreve-1251 ret=2 err=0 used=0 bytes=e9 78",
            "cc-ibreve-1251-sepchars ret=2 err=0 used=0 bytes=e9 78",
            "cc-ibreve-1251-discardns ret=2 err=0 used=0 bytes=e9 78",
            "cc-ibreve-1251-defaultchar ret=2 err=0 used=0 bytes=e9 78",
            "cc-zdot-437-nobestfit ret=2 err=0 used=1 bytes=23 78",
            "cc-zdot-437-nobestfit-sepchars ret=2 err=0 used=1 bytes=23 78",
            "cc-zdot-437-nobestfit-discardns ret=2 err=0 used=1 bytes=23 78",
            "cc-zdot-437-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
            "cc-zdot-437 ret=2 err=0 used=0 bytes=7a 78",
            "cc-zdot-437-sepchars ret=2 err=0 used=0 bytes=7a 78",
            "cc-zdot-437-discardns ret=2 err=0 used=0 bytes=7a 78",
            "cc-zdot-437-defaultchar ret=2 err=0 used=0 bytes=7a 78",
            "cc-atwo-nobestfit ret=3 err=0 used=1 bytes=e2 23 78",
            "cc-atwo-nobestfit-sepchars ret=3 err=0 used=1 bytes=e2 23 78",
            "cc-atwo-nobestfit-discardns ret=2 err=0 used=0 bytes=e2 78",
            "cc-atwo-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
            "cc-atwo ret=3 err=0 used=0 bytes=e2 b4 78",
            "cc-atwo-sepchars ret=3 err=0 used=0 bytes=e2 b4 78",
            "cc-atwo-discardns ret=2 err=0 used=0 bytes=e2 78",
            "cc-atwo-defaultchar ret=2 err=0 used=1 bytes=23 78",
            "cc-twolone-nobestfit ret=3 err=0 used=1 bytes=23 23 78",
            "cc-twolone-nobestfit-sepchars ret=3 err=0 used=1 bytes=23 23 78",
            "cc-twolone-nobestfit-discardns ret=1 err=0 used=0 bytes=78",
            "cc-twolone-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
            "cc-twolone ret=3 err=0 used=0 bytes=b4 5e 78",
            "cc-twolone-sepchars ret=3 err=0 used=0 bytes=b4 5e 78",
            "cc-twolone-discardns ret=1 err=0 used=0 bytes=78",
            "cc-twolone-defaultchar ret=2 err=0 used=1 bytes=23 78",
            "cc-digit-nobestfit ret=4 err=0 used=1 bytes=31 23 23 78",
            "cc-digit-nobestfit-sepchars ret=4 err=0 used=1 bytes=31 23 23 78",
            "cc-digit-nobestfit-discardns ret=2 err=0 used=0 bytes=31 78",
            "cc-digit-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
            "cc-digit ret=4 err=0 used=0 bytes=31 b4 b4 78",
            "cc-digit-sepchars ret=4 err=0 used=0 bytes=31 b4 b4 78",
            "cc-digit-discardns ret=2 err=0 used=0 bytes=31 78",
            "cc-digit-defaultchar ret=2 err=0 used=1 bytes=23 78",
            // The three without WC_COMPOSITECHECK, WC_ERR_INVALID_CHARS in a
            // code page: ERROR_INVALID_FLAGS. UTF-8 takes them all and
            // composes nothing.
            "1252-sepchars-alone ret=0 err=1004 used=7 bytes=",
            "1252-discardns-alone ret=0 err=1004 used=7 bytes=",
            "1252-defaultchar-alone ret=0 err=1004 used=7 bytes=",
            "1252-sep-discard ret=2 err=0 used=0 bytes=7a 78",
            "437-errinvalid ret=0 err=1004 used=- bytes=",
            "1250-errinvalid ret=0 err=1004 used=- bytes=",
            "acp-errinvalid ret=0 err=1004 used=- bytes=",
            "oemcp-errinvalid ret=0 err=1004 used=- bytes=",
            "1252-errinvalid-nobestfit ret=0 err=1004 used=- bytes=",
            "utf8-errinvalid ret=11 err=0 used=- bytes=5a 61 c5 bc c3 b3 c5 82 c4 87 00",
            "utf8-composite ret=3 err=0 used=- bytes=65 cc 81",
            "utf8-sepchars ret=3 err=0 used=- bytes=65 cc 81",
            "utf8-discardns ret=3 err=0 used=- bytes=65 cc 81",
            "utf8-defaultchar ret=3 err=0 used=- bytes=65 cc 81",
            "utf8-composite-discardns ret=3 err=0 used=- bytes=65 cc 81",
            "utf8-badflag ret=0 err=1004 used=- bytes=",
            "utf8-nobestfit-lone ret=5 err=0 used=- bytes=61 ef bf bd 62",
            "utf8-nobestfit-lone-err ret=0 err=1113 used=- bytes=",
            "utf8-default ret=5 err=0 used=1 bytes=61 ef bf bd 62",
            // #787: the OEM code pages' own tables, CP_OEMCP as 437.
            "437 ret=4 err=0 used=0 bytes=82 c9 cd bb",
            "oemcp ret=4 err=0 used=0 bytes=82 c9 cd bb",
            "850 ret=1 err=0 used=0 bytes=9d",
            "852 ret=4 err=0 used=0 bytes=bd a2 88 77",
            "437-missing ret=1 err=0 used=1 bytes=3f",
            // #781: best fits as measured on Windows.
            "437-fit ret=4 err=0 used=0 bytes=5a a2 6c 77",
            "866-fit ret=4 err=0 used=0 bytes=5a 6f 6c 77",
            "850-fit ret=3 err=0 used=0 bytes=38 01 27",
            "437-nobestfit ret=4 err=0 used=1 bytes=3f a2 3f 77",
            // é ╔ ═ ╗; ¥ ╡ │ █ in 437, Ø Á │ █ in 850; Żół; При.
            "mb-oemcp ret=4 err=0 used=- bytes=e9 00 54 25 50 25 57 25",
            "mb-437 ret=4 err=0 used=- bytes=a5 00 61 25 02 25 88 25",
            "mb-850 ret=4 err=0 used=- bytes=d8 00 c1 00 02 25 88 25",
            "mb-852 ret=3 err=0 used=- bytes=7b 01 f3 00 42 01",
            "mb-866 ret=3 err=0 used=- bytes=1f 04 40 04 38 04",
            "getoemcp ret=437 err=0 used=- bytes=",
            "chartooem ret=4 err=0 used=- bytes=63 61 66 82",
            "oemtochar ret=4 err=0 used=- bytes=63 61 66 e9",
            // € š ¿ and Ż € 中 ?: best fits, '_' where none.
            "chartooem-fit ret=3 err=0 used=- bytes=5f 73 a8",
            "chartooemw ret=4 err=0 used=- bytes=5a 5f 5f 3f",
            // #826: the bytes 01 07 0F 14 15 1F 7F 80 from the OEM code page:
            // OemToCharA keeps the control bytes but ☼ ¶ § (¤ ¶ §),
            // OemToCharW and MB_USEGLYPHCHARS give the characters they are
            // drawn as (☺ • ☼ ¶ § ▼ ⌂); the flags MultiByteToWideChar takes.
            "oemtochar-glyphs ret=8 err=0 used=- bytes=01 07 a4 b6 a7 1f 7f c7",
            "oemtocharw-glyphs ret=8 err=0 used=- bytes=3a 26 22 20 3c 26 b6 00 a7 00 bc 25 02 23 c7 00",
            "chartooem-controls ret=8 err=0 used=- bytes=01 07 0f 14 15 1f 7f 5f",
            "mb-437-glyphs ret=7 err=0 used=- bytes=3a 26 22 20 3c 26 b6 00 a7 00 bc 25 02 23",
            "mb-oemcp-glyphs ret=7 err=0 used=- bytes=3a 26 22 20 3c 26 b6 00 a7 00 bc 25 02 23",
            "mb-850-glyphs ret=7 err=0 used=- bytes=3a 26 22 20 3c 26 b6 00 a7 00 bc 25 02 23",
            "mb-1252-glyphs ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
            "mb-437-glyphs-precomposed ret=7 err=0 used=- bytes=3a 26 22 20 3c 26 b6 00 a7 00 bc 25 02 23",
            "mb-437-glyphs-errinvalid ret=7 err=0 used=- bytes=3a 26 22 20 3c 26 b6 00 a7 00 bc 25 02 23",
            "mb-utf8-glyphs ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
            "mb-utf8-precomposed ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
            "mb-utf8-composite ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
            "mb-utf8-both ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
            "mb-utf8-badflag ret=0 err=1004 used=- bytes=",
            "mb-utf8-errinvalid ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
            "mb-1252-precomposed ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
            "mb-1252-composite ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
            "mb-1252-both ret=0 err=1004 used=- bytes=",
            "mb-1252-badflag ret=0 err=1004 used=- bytes=",
            "mb-1252-errinvalid ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
            // What Windows converts for an ANSI program on its own.
            "getwindowtexta ret=6 err=0 used=- bytes=5a 61 7a f3 6c 63",
            "cf_text ret=6 err=0 used=- bytes=5a 61 7a f3 6c 63",
            // #716: C:\OTW\Zólw\WCTOMB.EXE and its folder, best fits.
            &format!("module-a ret={} err=0 used=- bytes={}", 12 + exe.len(), hex(&format!("C:\\OTW\\Zólw\\{exe}"))),
            // #824: QueryFullProcessImageNameA alone without best fit:
            // C:\OTW\?ó?w\WCTOMB.EXE.
            &format!("image-a ret={} err=0 used=- bytes={}", 12 + exe.len(), hex(&format!("C:\\OTW\\?ó?w\\{exe}"))),
            &format!("curdir-a ret=11 err=0 used=- bytes={}", hex("C:\\OTW\\Zólw")),
            &format!("fullpath-a ret=17 err=0 used=- bytes={}", hex("C:\\OTW\\Zólw\\a.txt")),
            &format!("find-a ret=1 err=0 used=- bytes={}", hex("zazólc.txt")),
            &format!("find-w ret=1 err=0 used=- bytes={}", "zażółć.txt".encode_utf16().flat_map(u16::to_le_bytes).map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")),
            // #783: OTWÉ=café set in 1252 bytes, read whole by the W
            // function and as the bytes by the A one; Żółw set by the W
            // function, its best fit to the A one and in an expansion.
            "setenv-a ret=1 err=0 used=- bytes=",
            "getenv-w ret=4 err=0 used=- bytes=63 00 61 00 66 00 e9 00",
            "getenv-a ret=4 err=0 used=- bytes=63 61 66 e9",
            "getenv-a-fit ret=4 err=0 used=- bytes=5a f3 6c 77",
            "expand-a ret=10 err=0 used=- bytes=63 61 66 e9 2d 5a f3 6c 77",
            // #782: zł in 1250, its best fit in 1252; русский in 1251,
            // '?' in 1252.
            "locale-pl-currency ret=3 err=0 used=- bytes=7a b3",
            "locale-pl-currency-acp ret=3 err=0 used=- bytes=7a 6c",
            "locale-pl-acp ret=5 err=0 used=- bytes=31 32 35 30",
            "locale-ru-name ret=8 err=0 used=- bytes=f0 f3 f1 f1 ea e8 e9",
            "locale-ru-name-acp ret=8 err=0 used=- bytes=3f 3f 3f 3f 3f 3f 3f",
            "locale-ru-acp ret=5 err=0 used=- bytes=31 32 35 31",
            // #787: the OEM code page of each.
            "locale-us-oem ret=4 err=0 used=- bytes=34 33 37",
            "locale-de-oem ret=4 err=0 used=- bytes=38 35 30",
            "locale-pl-oem ret=4 err=0 used=- bytes=38 35 32",
            "locale-ru-oem ret=4 err=0 used=- bytes=38 36 36",
            // #788: Żółw from a W function to an ANSI program's code: an
            // ANSI subclass's WM_SETTEXT and LB_ADDSTRING, an ANSI WH_CBT
            // hook's and an ANSI class's CREATESTRUCTA name, best fits.
            "subclass-settext ret=4 err=0 used=- bytes=5a f3 6c 77",
            "subclass-addstring ret=4 err=0 used=- bytes=5a f3 6c 77",
            "cbt-createwnd ret=4 err=0 used=- bytes=5a f3 6c 77",
            "ansi-nccreate ret=4 err=0 used=- bytes=5a f3 6c 77",
            "ansi-create ret=4 err=0 used=- bytes=5a f3 6c 77",
            // The ANSI procedure's "\x92o\x0Ek" to GetWindowTextW, through
            // the code page: U+2019 o U+000E k.
            "ansi-gettext-w ret=4 err=0 used=- bytes=19 20 6f 00 0e 00 6b 00",
            // #793: a Unicode WH_CBT hook's CREATESTRUCTW, UTF-16 names:
            // CreateWindowExW's Żółw whole, CreateWindowExA's café through
            // the code page.
            "cbt-w-name ret=8 err=0 used=- bytes=7b 01 f3 00 42 01 77 00",
            "cbt-w-class ret=12 err=0 used=- bytes=53 00 74 00 61 00 74 00 69 00 63 00",
            "cbt-w-name-a ret=8 err=0 used=- bytes=63 00 61 00 66 00 e9 00",
            "cbt-w-class-a ret=12 err=0 used=- bytes=53 00 74 00 61 00 74 00 69 00 63 00",
            // The other codes: HCBT_SYSCOMMAND then HCBT_MINMAX for
            // SC_MINIMIZE, HCBT_SETFOCUS, HCBT_DESTROYWND (refused: the
            // window stays), and HCBT_CREATEWND refused.
            "cbt-w-syscommand ret=2 err=0 used=- bytes=08 01",
            "cbt-w-setfocus ret=1 err=0 used=- bytes=09",
            "cbt-w-destroy-refused ret=0 err=0 used=- bytes=04",
            "cbt-w-still-there ret=1 err=0 used=- bytes=",
            "cbt-w-destroy ret=1 err=0 used=- bytes=04",
            "cbt-w-create-refused ret=0 err=0 used=- bytes=",
            // WH_CALLWNDPROC(RET), ANSI and Unicode, around SendMessageW's
            // WM_SETTEXT. #825: the ANSI hook, called first, gets the best
            // fit and the Unicode one after it that text in UTF-16; wParam is
            // 0 for the thread's own message; the ANSI WH_CALLWNDPROCRET hook
            // (for every thread, no module) was refused, so only the Unicode
            // one is called, with the text whole. None for a dispatched
            // message, three for a sent one; a hook unhooking itself inside
            // still hands on.
            "cwp-a-settext ret=1 err=0 used=- bytes=5a f3 6c 77",
            "cwp-w-settext ret=1 err=0 used=- bytes=5a 00 f3 00 6c 00 77 00",
            "cwp-sent-here ret=0 err=0 used=- bytes=",
            "cwpret-a-settext ret=0 err=0 used=- bytes=",
            "cwpret-w-settext ret=1 err=0 used=- bytes=7b 01 f3 00 42 01 77 00",
            "cwpret-result ret=0 err=0 used=- bytes=",
            "cwp-dispatched ret=0 err=0 used=- bytes=",
            "cwp-sent ret=3 err=0 used=- bytes=",
            "cwp-unhooked-inside ret=1 err=0 used=- bytes=",
            "cwp-next-after-unhook ret=2 err=0 used=- bytes=",
            // #825: UnhookWindowsHookEx of the hook that was not made
            // (ERROR_INVALID_HOOK_HANDLE); it was refused with
            // ERROR_HOOK_NEEDS_HMOD. Each kind of hook (WH_MSGFILTER,
            // WH_KEYBOARD, WH_GETMESSAGE, WH_CALLWNDPROC, WH_CBT,
            // WH_SYSMSGFILTER, WH_MOUSE, WH_DEBUG, WH_SHELL,
            // WH_FOREGROUNDIDLE, WH_CALLWNDPROCRET, WH_KEYBOARD_LL,
            // WH_MOUSE_LL) for every thread with no module (1428 but the
            // low-level ones), for this thread without and with a module
            // (1429 for WH_SYSMSGFILTER and the low-level ones), for a
            // thread there is not (87): its error, two bytes each.
            "cwpret-a-unhook ret=0 err=1404 used=- bytes=",
            "hook-global-nomodule ret=0 err=1428 used=- bytes=",
            "hooks-global-nomodule ret=2 err=0 used=- bytes=94 05 94 05 94 05 94 05 94 05 94 05 94 05 94 05 94 05 94 05 94 05 00 00 00 00",
            "hooks-thread-nomodule ret=10 err=0 used=- bytes=00 00 00 00 00 00 00 00 00 00 95 05 00 00 00 00 00 00 00 00 00 00 95 05 95 05",
            "hooks-thread-module ret=10 err=0 used=- bytes=00 00 00 00 00 00 00 00 00 00 95 05 00 00 00 00 00 00 00 00 00 00 95 05 95 05",
            "hooks-no-such-thread ret=0 err=0 used=- bytes=57 00 57 00 57 00 57 00 57 00 57 00 57 00 57 00 57 00 57 00 57 00 57 00 57 00",
            // #825: the hooks for this thread, the Unicode ones called first
            // then the ANSI ones called first: the order each was called in
            // and its text (converted along the chain: after an ANSI hook a
            // Unicode one gets Zólw), wParam 0, the result 1, the window's
            // title whole; SendMessageA's café to each.
            "cwp-w-first-a ret=2 err=0 used=- bytes=5a f3 6c 77",
            "cwp-w-first-w ret=1 err=0 used=- bytes=7b 01 f3 00 42 01 77 00",
            "cwpret-w-first-a ret=4 err=0 used=- bytes=5a f3 6c 77",
            "cwpret-w-first-w ret=3 err=0 used=- bytes=7b 01 f3 00 42 01 77 00",
            "cwp-w-first-wparam ret=0 err=0 used=- bytes=",
            "cwpret-w-first-wparam ret=0 err=0 used=- bytes=",
            "cwpret-w-first-result ret=1 err=0 used=- bytes=",
            "cwp-w-first-title ret=4 err=0 used=- bytes=7b 01 f3 00 42 01 77 00",
            "cwp-w-first-a-sent-a ret=2 err=0 used=- bytes=63 61 66 e9",
            "cwp-w-first-w-sent-a ret=1 err=0 used=- bytes=63 00 61 00 66 00 e9 00",
            "cwp-a-first-a ret=1 err=0 used=- bytes=5a f3 6c 77",
            "cwp-a-first-w ret=2 err=0 used=- bytes=5a 00 f3 00 6c 00 77 00",
            "cwpret-a-first-a ret=3 err=0 used=- bytes=5a f3 6c 77",
            "cwpret-a-first-w ret=4 err=0 used=- bytes=5a 00 f3 00 6c 00 77 00",
            "cwp-a-first-wparam ret=0 err=0 used=- bytes=",
            "cwpret-a-first-wparam ret=0 err=0 used=- bytes=",
            "cwpret-a-first-result ret=1 err=0 used=- bytes=",
            "cwp-a-first-title ret=4 err=0 used=- bytes=7b 01 f3 00 42 01 77 00",
            "cwp-a-first-a-sent-a ret=1 err=0 used=- bytes=63 61 66 e9",
            "cwp-a-first-w-sent-a ret=2 err=0 used=- bytes=63 00 61 00 66 00 e9 00",
            // Another thread's SendMessageW: wParam 1.
            "cwp-other-thread ret=1 err=0 used=- bytes=",
            "cwp-other-thread-wparam ret=1 err=0 used=- bytes=",
            "cwpret-other-thread-wparam ret=1 err=0 used=- bytes=",
            "done",
        ];
        // Not Windows' lines, #839: in a 64-bit program OTW's sender calls
        // another thread's window procedure itself, on its own thread,
        // so the window's thread's hooks are not called (0 calls, no
        // wParam seen). Windows printed the three lines above for both.
        let mut expected = expected.map(str::to_string);
        if exe == "WCTOMB.EXE" {
            for (name, value) in [("cwp-other-thread", 0), ("cwp-other-thread-wparam", -1), ("cwpret-other-thread-wparam", -1)] {
                let line = expected.iter_mut().find(|line| line.starts_with(&format!("{name} "))).expect(name);
                *line = format!("{name} ret={value} err=0 used=- bytes=");
            }
        }
        assert_eq!(lines, expected, "{context}");
        assert!(stdout.contains("guest exited with status 0x00000000"), "{context}");
    }
}
