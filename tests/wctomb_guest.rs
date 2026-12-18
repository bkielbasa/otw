//! What a program gets in a code page for characters the code page lacks
//! (#707), in the headless runner: `WCTOMB.EXE` and `WCTOMB32.EXE`
//! (scripts/guests/wctomb.c, built by scripts/build-wctomb-guest.sh) call
//! WideCharToMultiByte with a table of characters, code pages, flags and
//! default characters, then read a CreateWindowExW title with
//! GetWindowTextA and CF_UNICODETEXT as CF_TEXT. As Windows: a character
//! the code page lacks is its best fit from Microsoft's tables (ż as 'z',
//! ∞ as '8' in 1252), unless WC_NO_BEST_FIT_CHARS; lpUsedDefaultChar says
//! whether the default character was put in; UTF-8 takes only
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
            "1252-composite-sepchars ret=3 err=0 used=1 bytes=7a 3f 78",
            "1252-composite-discardns ret=2 err=0 used=0 bytes=7a 78",
            "1252-composite-defaultchar ret=2 err=0 used=1 bytes=23 78",
            "1252-surrogates ret=2 err=0 used=1 bytes=3f 3f",
            "1252-size ret=7 err=0 used=0 bytes=",
            "1252-small ret=0 err=122 used=0 bytes=5a 61 7a",
            "1252-badflag ret=0 err=1004 used=- bytes=",
            "1252-errinvalid ret=7 err=0 used=- bytes=5a 61 7a f3 6c 63 00",
            "utf8 ret=11 err=0 used=- bytes=5a 61 c5 bc c3 b3 c5 82 c4 87 00",
            "utf8-lone ret=5 err=0 used=- bytes=61 ef bf bd 62",
            "utf8-lone-err ret=0 err=1113 used=- bytes=",
            "utf8-nobestfit ret=0 err=1004 used=- bytes=",
            "utf8-used ret=5 err=0 used=1 bytes=61 ef bf bd 62",
            "utf8-small ret=0 err=122 used=- bytes=5a 61 00",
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
            // What Windows converts for an ANSI program on its own.
            "getwindowtexta ret=6 err=0 used=- bytes=5a 61 7a f3 6c 63",
            "cf_text ret=6 err=0 used=- bytes=5a 61 7a f3 6c 63",
            // #716: C:\OTW\Zólw\WCTOMB.EXE and its folder, best fits.
            &format!("module-a ret={} err=0 used=- bytes={}", 12 + exe.len(), hex(&format!("C:\\OTW\\Zólw\\{exe}"))),
            &format!("image-a ret={} err=0 used=- bytes={}", 12 + exe.len(), hex(&format!("C:\\OTW\\Zólw\\{exe}"))),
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
            // WM_SETTEXT: the best fit and the UTF-16 text, sent here, the
            // result 1; none for a dispatched message, four for a sent one;
            // a hook unhooking itself inside still hands on.
            "cwp-a-settext ret=1 err=0 used=- bytes=5a f3 6c 77",
            "cwp-w-settext ret=1 err=0 used=- bytes=7b 01 f3 00 42 01 77 00",
            "cwp-sent-here ret=1 err=0 used=- bytes=",
            "cwpret-a-settext ret=1 err=0 used=- bytes=5a f3 6c 77",
            "cwpret-w-settext ret=1 err=0 used=- bytes=7b 01 f3 00 42 01 77 00",
            "cwpret-result ret=1 err=0 used=- bytes=",
            "cwp-dispatched ret=0 err=0 used=- bytes=",
            "cwp-sent ret=4 err=0 used=- bytes=",
            "cwp-unhooked-inside ret=1 err=0 used=- bytes=",
            "cwp-next-after-unhook ret=2 err=0 used=- bytes=",
            "done",
        ];
        assert_eq!(lines, expected, "{context}");
        assert!(stdout.contains("guest exited with status 0x00000000"), "{context}");
    }
}
