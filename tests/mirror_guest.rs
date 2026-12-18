//! Mirrored device contexts (#805), in the headless runner: `MIRROR.EXE`
//! and `MIRROR32.EXE` (scripts/guests/mirror.c, built by
//! scripts/build-mirror-guest.sh) draw on a SetLayout(LAYOUT_RTL) memory
//! DC and a WS_EX_LAYOUTRTL window's DC and read the pixels back: x is
//! mirrored in the DC's width, rectangles and clipping are the mirror
//! image, BitBlt and StretchBlt reflect the picture unless
//! LAYOUT_BITMAPORIENTATIONPRESERVED, text is drawn left to right where
//! the mirrored run lies, a child inherits WS_EX_LAYOUTRTL, and
//! Uniscribe's SSA_LAYOUTRTL turns SSA_RTL's meaning round. The picture
//! it saves (MIRROR.BMP) is copied to CARGO_TARGET_TMPDIR to look at.
//!
//! Then mirrored windows (#811): a WS_EX_LAYOUTRTL form at (100, 100),
//! 300 x 200, whose button (x 10, 80 wide) the script clicks where
//! Windows shows it, at the form's right (350, 120), then its edit (330,
//! 160) and the form itself at (120, 280), which gets x 280 from its right
//! edge; MapWindowPoints and the rest; SetProcessDefaultLayout; an RTL
//! dialog (screenshot, Escape) and an MB_RTLREADING message box
//! (screenshot, Enter). The screenshots are copied to
//! CARGO_TARGET_TMPDIR too.
//! Exit code: the number of failed checks; each prints a FAIL line.
//!
//! #828, #821, #822: the guest's checks are what Windows does. It was run
//! on Windows Server 2022 and 2025 (scripts/windows-oracle, runs
//! 50309224593, 50310332519, 50311576625 and the last one named in
//! scripts/windows-oracle/README.md), where every check passes; the
//! lines asserted below are lines Windows printed too. It then goes on
//! to the controls of a mirrored window (edits, scroll bars, a combo
//! box, the common controls), the messages a child of one gets when it
//! moves, the mouse hooks' points, popup menus, a framed mirrored window
//! with a menu bar, and property sheets; it clicks there itself
//! (SendInput).

#[path = "common/test_dir.rs"]
mod test_dir;

const MIRROR_EXE: &[u8] = include_bytes!("../binaries/guests/MIRROR.EXE");

/// A PPM screenshot: its width and its pixels (0xRRGGBB).
fn read_ppm(path: &std::path::Path) -> (usize, Vec<u32>) {
    let bytes = std::fs::read(path).expect("the screenshot");
    let mut fields = Vec::new();
    let mut at = 0;
    while fields.len() < 4 {
        while bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let start = at;
        while !bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        fields.push(String::from_utf8_lossy(&bytes[start..at]).into_owned());
    }
    let width: usize = fields[1].parse().unwrap();
    let pixels = bytes[at + 1..].chunks_exact(3).map(|c| (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32).collect();
    (width, pixels)
}
const MIRROR32_EXE: &[u8] = include_bytes!("../binaries/guests/MIRROR32.EXE");

#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn mirrored_dcs_draw_the_mirror_image() {
    for (exe, bytes, pointer) in [("MIRROR.EXE", MIRROR_EXE, 8), ("MIRROR32.EXE", MIRROR32_EXE, 4)] {
        let drive = test_dir::TestDir::new(&format!("mirror-{exe}"));
        std::fs::create_dir_all(drive.join("OTW")).unwrap();
        std::fs::write(drive.join("OTW").join(exe), bytes).unwrap();
        let shots = ["form", "dialog", "box", "controls"].map(|name| drive.join(format!("{name}.ppm")));
        let script = format!(
            "f MirrorForm 60; t 1; s {}; m 350 120; d; u; t 1; m 330 160; d; u; t 1; m 120 280; d; u; t 1; \
             f MirrorDialog 30; t 1; s {}; k 27; f MirrorBox 30; t 1; s {}; k 13; \
             f MirrorBox 30; t 1; k 13; f MirrorBox 30; t 1; k 13; f MirrorBox 30; t 1; k 13; \
             f MirrorCtl 30; t 4; s {}; t 90",
            shots[0].display(),
            shots[1].display(),
            shots[2].display(),
            shots[3].display()
        );
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
            .arg("--run")
            .arg(drive.join("OTW").join(exe))
            .env("OTW_DRIVE_C", &drive)
            .env("OTW_HOST_CLIPBOARD", "0")
            .env("OTW_INPUT", &script)
            .env_remove("OTW_STUB_MISSING")
            .env_remove("OTW_IDLE_EXIT")
            .output()
            .expect("otw-vm starts");
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        println!("{exe}:\n{stdout}\n{}", String::from_utf8_lossy(&output.stderr));
        let picture = drive.join("OTW").join("MIRROR.BMP");
        if picture.exists() {
            let kept = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{exe}.BMP"));
            let _ = std::fs::copy(&picture, &kept);
            println!("picture: {}", kept.display());
        }
        // The pictures of the screen the guest saves itself (its controls,
        // its combo box dropped, its framed window): to look at.
        for name in ["FORM", "DIALOG", "BOX", "COMBO", "CTL", "CLICKED", "FRAME"] {
            let saved = drive.join("OTW").join(format!("MIRROR-{name}.BMP"));
            if saved.exists() {
                let kept = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{exe}-{name}.BMP"));
                let _ = std::fs::copy(&saved, &kept);
                println!("picture: {}", kept.display());
            }
        }
        for shot in &shots {
            if shot.exists() {
                let kept = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{exe}-{}", shot.file_name().unwrap().to_string_lossy()));
                let _ = std::fs::copy(shot, &kept);
                println!("screenshot: {}", kept.display());
            }
        }
        assert!(stdout.contains(&format!("pointer size {pointer}")), "{exe} ran:\n{stdout}");
        // The form's WM_PAINT fills its logical [0, 8) red: at its right.
        let (width, pixels) = read_ppm(&shots[0]);
        let at = |x: usize, y: usize| pixels[y * width + x];
        assert_eq!(at(396, 104), 0xFF0000, "{exe}: logical 0 at the form's right");
        assert_ne!(at(104, 104), 0xFF0000, "{exe}: not at its left");
        // The edit (logical [10, 130), the screen's [270, 390)) and the
        // label ([10, 110), the screen's [290, 390)) draw their text at
        // their right, not off it.
        let dark = |x0: usize, x1: usize, y0: usize, y1: usize| (x0..x1).flat_map(|x| (y0..y1).map(move |y| (x, y))).filter(|&(x, y)| at(x, y) & 0xFF < 0x40).count();
        assert!(dark(340, 386, 153, 169) > 20, "{exe}: the edit's text at its right");
        assert_eq!(dark(274, 320, 153, 169), 0, "{exe}: nothing at the edit's left");
        assert!(dark(340, 390, 192, 208) > 20, "{exe}: the label's text at its right");
        // #821: the controls of the mirrored window at (100, 100), 400 x
        // 300, are drawn from its right, as Windows shows them (its
        // MIRROR-CTL.BMP of run 50316057893): the status bar's first
        // part ("Ready") at its right end, nothing at its left; the
        // edits' text (logical [10, 160), the screen's [340, 490)) at
        // their right.
        {
            let (width, pixels) = read_ppm(&shots[3]);
            let at = |x: usize, y: usize| pixels[y * width + x];
            let dark = |x0: usize, x1: usize, y0: usize, y1: usize| (x0..x1).flat_map(|x| (y0..y1).map(move |y| (x, y))).filter(|&(x, y)| at(x, y) & 0xFF < 0x40 && at(x, y) >> 16 < 0x40).count();
            assert!(dark(460, 498, 384, 398) > 10, "{exe}: the status bar's first part at its right");
            assert_eq!(dark(104, 300, 384, 398), 0, "{exe}: nothing at the status bar's left");
            assert!(dark(440, 488, 224, 240) > 20, "{exe}: the edit's text at its right");
            assert_eq!(dark(344, 420, 224, 240), 0, "{exe}: nothing at the edit's left");
        }
        for want in [
            "SetLayout old 0, GetLayout 1, GetMapMode 8",
            "LPtoDP (0,0) (5,1): (199,0) (194,1)",
            "SetPixel(0, 0): row 0 inked 199-199",
            "LineTo 0..20: row 2 inked 180-199",
            "FillRect [10, 40): row 5 inked 160-189",
            "Rectangle [50, 90): row 15 inked 110-149",
            "BitBlt to logical 0: device 196.. 000000 0000ff 00ff00 ff0000",
            "LAYOUT_BITMAPORIENTATIONPRESERVED: device 196.. 00ff00 0000ff 000000 ffffff",
            "GetClipBox after IntersectClipRect [0, 30): 0 84 30 90",
            "FillRect clipped to [0, 30): row 86 inked 170-199",
            "Arial: mirrored text is the unmirrored picture at the mirrored place: 1",
            "System: mirrored text is the unmirrored picture at the mirrored place: 1",
            "child ex style LAYOUTRTL 1, child of a plain parent 0",
            "GetDC of a WS_EX_LAYOUTRTL window: layout 1",
            "WM_PAINT: BeginPaint's DC layout 1",
            "mirrored (TA_RIGHT at 200) inked 0-",
            "button GetWindowRect: 310 110 390 134",
            "MapWindowPoints(NULL, form, rect, 2): 10 10 90 34, returned -400,-100",
            "MapWindowPoints one point (310,110): 90,10",
            "ClientToScreen (0,0): 400,100; ScreenToClient (380,105): 20,5",
            "ChildWindowFromPoint (15,15) button 1, (200,15) form 1; WindowFromPoint (350,120) button 1",
            "edit ex style LAYOUTRTL 0",
            "form: button clicks 1, edit focused 1, click at 280,180",
            "SetProcessDefaultLayout: layout 1, no parent 1, owned 0, after 0 0",
            "MB_RTLREADING | MB_RIGHT: seen 1, LAYOUTRTL 1, text SS_RIGHT 0, result 1",
            // #822: a child's WM_MOVE and WM_WINDOWPOSCHANGED in device units.
            "MirrorCtl 1: WM_MOVE 311,11",
            "MirrorCtl 1: WM_WINDOWPOSCHANGED 300,12 80x24",
            "MirrorCtl 1: WM_MOVE 301,13",
            // #821: an edit is not mirrored but right-aligned.
            "edit 4: client width 146, EM_GETRECT 1..145, EM_POSFROMCHAR 0, 3, 5: x 102, 125, 141",
            "extended styles in the mirrored window: edit 4 00007200 (style 50000082), edit 5 00007200, a WS_EX_RIGHT | WS_EX_RTLREADING edit 00004000, a multiline edit 00007000, a button 00400000, a list box 00400000",
            "MirrorCtl 2: WM_HSCROLL code 0 from its own scroll bar",
            "for a mirrored owner with TPM_RIGHTALIGN: popup #32768 at 300..",
            "PSH_RTLREADING: sheet LAYOUTRTL 0 RTLREADING 1 RIGHT 0",
            "RTL dialog: LAYOUTRTL 1, its button 1;",
            // #842 (Windows' lines of runs 50324295889 and 50333635996,
            // as all below): StretchBlt and StretchDIBits with negative
            // extents.
            "unmirrored StretchBlt x 18,-8 from 2,4: returned 1, at 11 MMCCKKBB",
            "unmirrored StretchBlt x 10,8 from 6,-4: returned 1, at 10 YYMMCCKK",
            "unmirrored StretchBlt x 14,-4 from 6,-4: returned 1, at 10 BKCM",
            "unmirrored StretchBlt x 10,4 from 6,-4: returned 1, at 10 YMCK",
            "unmirrored StretchBlt x 14,-4 from 6,-4, heights 2 from 1: at 11 KCMY",
            "unmirrored StretchBlt x 18,-8 y 13,-4 from x 2,4: rows at 10 MMMM; its first row at 11 MMCCKKBB",
            "mirrored StretchBlt x 18,-8 from 2,4: returned 1, at 181 BBKKCCMM",
            "mirrored, preserved StretchBlt x 14,-4 from 2,4: returned 1, at 186 MCKB",
            "mirrored StretchBlt x 10,8 from a mirrored source's 0,4: at 182 CCMMYY??",
            "mirrored, preserved StretchBlt x 10,8 from a mirrored source's 0,4: at 181 ??YYMMCC",
            "unmirrored StretchDIBits x 18,-8 from 6,-4: returned 1, at 11 KKCCMMYY",
            "mirrored StretchDIBits y 10,8 from 6,-4: returned 8, at 10 YYMMCCKK",
            "unmirrored StretchDIBits y 10,8 from a bottom-up DIB's 6,-4: returned 8, at 10 YYMMCCKK",
            // #843: a mirrored DC's text is a right-to-left paragraph
            // ("Hi:" in the System font: the colon at the left), lpDx's
            // cells go with their characters, and an edit that reads
            // right to left takes a point left of its text for its end.
            "mirrored TextOutW at 10: 172 4400aa1111aa0099",
            "mirrored TA_RTLREADING at 10: 172 aa1111aa00990044",
            "System mirrored ExtTextOutW \"Hi \" with 20s at 10: 150 aa1111aa00000000000099",
            "WS_EX_RTLREADING | WS_EX_RIGHT, the System font: client 146 x 20, EM_GETRECT 1 1 145 17, EM_POSFROMCHAR 0..6: 102,0 110,0 118,0 125,0 133,0 141,0 -1,-1; EM_CHARFROMPOS from x: 0:6 102:0 106:1 114:2 122:3 129:4 137:5 143:6",
            // #844: SetWindowPos and ShowWindow say what Windows says.
            "MirrorCtl 31: WM_WINDOWPOSCHANGING 0,0 0x0 flags 0057",
            "MirrorCtl 31: WM_WINDOWPOSCHANGED 10,10 80x24 flags 1857",
            "MirrorCtl 31: WM_WINDOWPOSCHANGING 0,0 0x0 flags 0097",
            "MirrorCtl 31: WM_WINDOWPOSCHANGED 10,10 80x24 flags 1897",
            "MirrorCtl 32: WM_WINDOWPOSCHANGING 10,10 0x0 flags 0005",
            "MirrorCtl 32: WM_WINDOWPOSCHANGED 12,10 80x24 flags 0805",
            "MirrorCtl 32: WM_WINDOWPOSCHANGED 12,10 90x24 flags 1006",
            "MirrorCtl 32: WM_WINDOWPOSCHANGING 0,0 0x0 flags 0027",
            "MirrorCtl 32: WM_WINDOWPOSCHANGED 12,10 90x24 flags 1827",
            "MirrorCtl 0: WM_WINDOWPOSCHANGED 520,110 200x100 flags 0815",
            // An edit's text starts at the top, a pixel down inside a
            // border that has room for it.
            "WS_EX_CLIENTEDGE, 40 high: client 146 x 36, EM_GETRECT 1 1 145 17, the caret before character 3: 24,1",
            "WS_EX_CLIENTEDGE, 21 high: client 146 x 17, EM_GETRECT 1 0 145 16, the caret before character 3: 24,0",
            "WS_EX_CLIENTEDGE, multiline, 60 high: client 146 x 56, EM_GETRECT 1 1 145 49, the caret before character 3: 24,1",
            // GetScrollBarInfo, GetComboBoxInfo, the message boxes' styles.
            "one 30 wide (at 200,60): GetScrollBarInfo 1 (error 0): bar 200 60 230 77, line button 15, thumb 11..19, states 0 0 0 0 0 0",
            "the vertical bar hidden: GetScrollBarInfo 1 (error 0): bar -100 -100 -100 -100, line button 0, thumb 0..0, states 8000 0 0 0 0 0",
            "CBS_SIMPLE: GetComboBoxInfo 1: item 3 3 147 21, button 0 0 0 0 (state 8000), hwndCombo is it 1",
            "message box plain: ex style 00010101; its text's style 50022080, ex style 00000004,",
            "message box MB_RIGHT: ex style 00011101; its text's style 50022082, ex style 00001004,",
            "message box MB_RTLREADING: ex style 00410101; its text's style 50022082, ex style 00400004,",
            // A list view's NM_CLICK names the column clicked.
            "list view NM_CLICK: item -1, subitem -1, at 198,",
            "list view NM_CLICK: item -1, subitem 1, at 98,82",
            "list view NM_CLICK: item -1, subitem 0, at 18,82",
            // #845, #844: menus walked with the keys (MN_GETHMENU,
            // GetMenuBarInfo of a popup; a submenu opens with Right, in a
            // mirrored window with Left and at the popup's left). The
            // last three are Windows' but for the popups' sizes: its
            // popup is 153 wide where OTW's is 92, the submenu over
            // its last 6 pixels (in a mirrored window, its first 3)
            // all the same.
            ": MN_GETHMENU the popup",
            "bar focused -1, focused 0",
            "after Right: popups [386..477, top 218] [300..392, top 200]; selected 611 of the submenu (flags 0080)",
            "after Left: popups [120..211, top 218] [208..300, top 200]; selected 611 of the submenu (flags 0080)",
            "after Escape: popups [300..392, top 200]; selected 1 of the popup (flags 0090)",
            // #859 (runs 50364178613, 50366315121): scroll bars are 17 thick;
            // EnableScrollBar, SIF_DISABLENOSCROLL and LBS_DISABLENOSCROLL in
            // GetScrollBarInfo; SBS_*ALIGN controls; a list box's, an edit's
            // and an up-down's.
            "a child 150 x 100 with both bars: window 10 40 160 140 (of its parent's window), client 133 x 83 at 0,0 in it, style 50300000",
            "the horizontal bar: 1, 133 x 17, line button 17, thumb 61..71, states 0 1 1 0 0 0",
            "the horizontal bar: 1, 133 x 17, line button 17, thumb 61..71, states 1 1 1 0 1 1",
            "the vertical bar after SetScrollInfo (position 20): 1, 17 x 83, line button 17, thumb 26..34, states 1 1 1 0 1 1",
            "the vertical bar 0..5, page 10, SIF_DISABLENOSCROLL: 1, 17 x 83, line button 17, thumb 16..65, states 1 1 1 0 1 1",
            "the vertical bar 0..100 again: 1, 17 x 83, line button 17, thumb 17..25, states 0 0 8000 0 0 0",
            "EnableScrollBar(SB_CTL, ESB_DISABLE_BOTH): 8, IsWindowEnabled 0",
            "EnableScrollBar(SB_CTL, ESB_ENABLE_BOTH): 1, IsWindowEnabled 1",
            "a scroll bar control SBS_VERT | SBS_RIGHTALIGN made 100 x 100 at 200,40: window 283 40 300 140",
            "a scroll bar control SBS_HORZ | SBS_BOTTOMALIGN made 100 x 100 at 200,40: window 200 123 300 140",
            "a scroll bar control SBS_SIZEGRIP | SBS_SIZEBOXBOTTOMRIGHTALIGN made 100 x 100 at 200,40: window 283 123 300 140",
            "a scroll bar control SBS_SIZEBOX | SBS_SIZEBOXTOPLEFTALIGN made 100 x 100 at 200,40: window 200 40 217 57",
            "with 20 items: window 10 150 160 250 (of its parent's window), client 129 x 96 at 2,2 in it, style 50200100",
            "LB_GETITEMRECT 0: 0 0 129 16, LB_GETITEMHEIGHT 16",
            "its vertical bar: 1, 17 x 96, line button 17, thumb 16..78, states 1 1 1 0 1 1",
            "its horizontal bar: 1, 129 x 17, line button 17, thumb 16..111, states 1 1 1 0 1 1",
            "an up-down made 0 x 0: window 10 150 27 150",
            "beside an edit 80 x 24 at 10,150: window 72 150 90 174 (of its parent's window), client 18 x 24",
            // #860 (run 50366315121): a top-level window shown without
            // activation, hidden while active, shown again above the window
            // activated in its place; the next window's own pair. (Their
            // order is the unit tests'.)
            "top: WM_WINDOWPOSCHANGING 0x0 flags 0053",
            "top: WM_WINDOWPOSCHANGED 200x100 flags 1857",
            "top: WM_WINDOWPOSCHANGING 0x0 flags 0083",
            "top: WM_WINDOWPOSCHANGED 200x100 flags 1887",
            "top: WM_WINDOWPOSCHANGED 200x100 flags 1843",
            "the window: WM_WINDOWPOSCHANGED 400x300 flags 1803",
            "child: WM_WINDOWPOSCHANGED 90x24 flags 1897",
            // #862 (runs 50366315121, 50367855888): an edit's formatting
            // rectangle by its border, its WS_BORDER in its client area, a
            // raster font's margins, a right-to-left reading edit's line.
            "no border, 150 x 24: style 50000080, ex style 00000000, client 150 x 24, EM_GETRECT 0 0 150 16, EM_GETMARGINS 0 0, characters 0 and 3 at 0,0 and 23,0;",
            "WS_BORDER, 150 x 24: style 50000080, ex style 00000000, client 150 x 24, EM_GETRECT 2 2 148 18, EM_GETMARGINS 0 0, characters 0 and 3 at 2,0 and 25,0;",
            "WS_BORDER, 150 x 19: style 50000080, ex style 00000000, client 150 x 19, EM_GETRECT 2 0 148 16,",
            "WS_BORDER, multiline, WS_VSCROLL, 150 x 60: style 50200004, ex style 00000000, client 133 x 60, EM_GETRECT 2 2 131 50,",
            "WS_BORDER | WS_EX_CLIENTEDGE, 150 x 24: style 50800080, ex style 00000200, client 144 x 18, EM_GETRECT 1 1 143 17,",
            "WS_EX_STATICEDGE, 150 x 24: style 50000080, ex style 00020000, client 148 x 22, EM_GETRECT 0 0 148 16,",
            "EM_SETMARGINS(EC_LEFTMARGIN, 5, 9): EM_GETMARGINS 5 0, EM_GETRECT 6 1 145 17",
            "EM_SETMARGINS(EC_LEFTMARGIN | EC_RIGHTMARGIN, EC_USEFONTINFO twice): EM_GETMARGINS 0 0, EM_GETRECT 1 1 145 17",
            "WS_EX_RTLREADING, the System font, \"abcde.\": client 146 x 20, EM_GETRECT 1 1 145 17, EM_POSFROMCHAR 0..6: 5,0 13,0 21,0 28,0 36,0 44,0 -1,-1; EM_CHARFROMPOS from x: 0:6 4:5 6:0 9:1 17:2 25:3 32:4 40:5 45:0",
            // #863 (run 50361996015; these lines 50333635996): BitBlt with a
            // negative width, a reflected source partly outside its bitmap,
            // shrinking in the default BLACKONWHITE mode.
            "unmirrored BitBlt x 18,-8 from 0: returned 1, nothing",
            "mirrored BitBlt x 18,-8 from 0: returned 1, at 188 R",
            "unmirrored StretchBlt x 10,3 from 2,-6: returned 1, at 11 BK",
            "unmirrored StretchBlt x 13,-3 from 2,6: returned 1, at 11 ?BK",
            "unmirrored StretchBlt x 10,16 from 8,-8: returned 1, at 10 ??YYMMCCKKBBGG",
            "mirrored StretchBlt x 10,8 from -1,4: returned 1, at 184 BBGGRR",
            "mirrored StretchBlt x 10,8 from 6,4: returned 1, at 182 ??YY",
            "mirrored StretchBlt x 10,3 from 2,-6: returned 1, at 188 RK",
            "mirrored StretchBlt x 13,-3 from 2,6: returned 1, at 186 KB?",
            "mirrored, preserved StretchBlt x 10,8 from -1,4: returned 1, at 183 RRGGBB",
            // #864 (run 50333635996): the system menu in the menu bar's
            // keyboard ring, the bar selected alone.
            "opened: popups none; selected 0 of the menu bar (flags 0090)",
            "after Right: popups none; selected 1 of the menu bar (flags 0090)",
            "after Left: popups none; selected 0 of another menu (flags 2090)",
            "after Right: popups none; selected 0 of another menu (flags 2090)",
            "after Left: popups none; selected 1 of the menu bar (flags 0090)",
            "; selected 61728 of another menu (flags 2083)",
            ", menu another menu, popup window 0, bar focused 0, focused 0",
        ] {
            assert!(stdout.contains(want), "{exe}: no {want:?}:\n{stdout}");
        }
        let failed: Vec<&str> = stdout.lines().filter(|l| l.starts_with("FAIL")).collect();
        assert!(failed.is_empty(), "{exe}: {failed:#?}");
        assert!(stdout.contains("checks, 0 failed"), "{exe} finished:\n{stdout}");
        assert_eq!(output.status.code(), Some(0), "{exe}");
    }
}
