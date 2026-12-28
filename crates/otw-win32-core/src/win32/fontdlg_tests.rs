//! The Font dialog against what Windows' printed (#2466): the lines of
//! `testdata/font2466-windows.txt` (scripts/windows-oracle/font2466.c)
//! replayed on OTW's dialog, here in a 32-bit process and for callers of
//! OTW's own; `fontdlg_high_tests` has the 64-bit one.
//!
//! Where OTW's fonts differ from Windows' the comparison says so: the
//! faces' count and indices (OTW lists the families it has), Arial's
//! styles (Windows' has Black and Black Oblique too), a face's scripts'
//! count, and nFontType's TRUETYPE_FONTTYPE bit (Windows set it for
//! Arial and Segoe UI and not for Courier New, Symbol and Tahoma; OTW
//! sets it for every TrueType face).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

pub(super) const KEPT: &str = include_str!("testdata/font2466-windows.txt");

pub(super) const CF: u32 = 0x1_0000;
pub(super) const LF: u32 = 0x2_0000;
pub(super) const BUFFER: u32 = 0x4_0000;
pub(super) const HOOK: u32 = 0x5000_0000;

/// A hook procedure of the test's: (hwnd, message, wParam, lParam), its
/// answer.
pub(super) type Hook = Box<dyn FnMut(&mut Memory, [u32; 4]) -> u32>;

/// A 32-bit process's memory, made as it is written; a call of HOOK
/// goes to `hook`.
pub(super) struct Memory {
    bytes: std::collections::BTreeMap<u32, u8>,
    pub(super) hook: Option<Hook>,
}

impl Memory {
    pub(super) fn new() -> Self {
        Memory { bytes: Default::default(), hook: None }
    }
}

impl GuestMemory for Memory {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        4
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        if func != HOOK || args.len() < 4 {
            return None;
        }
        let mut hook = self.hook.take()?;
        let answer = hook(self, [args[0], args[1], args[2], args[3]]);
        self.hook = Some(hook);
        Some(answer)
    }
}

/// The built-in window procedures and classes and a screen.
pub(super) fn context() -> ApiContext {
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    ctx
}

/// Keys the keyboard gives: each character a unit, `\n` Enter, `\x1b`
/// Escape; a script step keeps the dialog waiting for them.
pub(super) fn keys(ctx: &ApiContext, text: &str) {
    let mut shared = ctx.shared.borrow_mut();
    for unit in text.encode_utf16() {
        let (vk, ch) = match unit {
            0x0A => (0x0D, 13),
            0x1B => (0x1B, 0x1B),
            _ => (0, u32::from(unit)),
        };
        shared.gui.input.push_back(crate::win32::RawInput::Key { vk, down: true, ch: Some(ch), origin: None, given: None });
        shared.gui.input.push_back(crate::win32::RawInput::Key { vk, down: false, ch: None, origin: None, given: None });
    }
    shared.gui.script = Some(["t 30"].map(String::from).into());
}

// ── The kept lines ───────────────────────────────────────────────────────

/// The lines Windows printed for a case of the probe.
pub(super) fn case(name: &str) -> Vec<&'static str> {
    let header = format!("case {name}: ");
    let lines: Vec<&str> = KEPT.lines().skip_while(|line| !line.starts_with(&header)).skip(1).take_while(|line| !line.starts_with("case ")).collect();
    assert!(!lines.is_empty(), "no case {name}");
    lines
}

/// Flags of a case.
pub(super) fn flags_of(name: &str) -> u32 {
    let header = KEPT.lines().find(|line| line.starts_with(&format!("case {name}: "))).unwrap_or_else(|| panic!("no case {name}"));
    u32::from_str_radix(header.split("flags=").nth(1).unwrap().split(' ').next().unwrap(), 16).unwrap()
}

/// A case's first line that starts with `start`.
pub(super) fn kept_line(name: &str, start: &str) -> &'static str {
    case(name).into_iter().find(|line| line.starts_with(start)).unwrap_or_else(|| panic!("case {name} has no line {start:?}"))
}

fn has_line(name: &str, start: &str) -> bool {
    case(name).iter().any(|line| line.starts_with(start))
}

/// "PREFIX combo ID: count=N cursel=I text=[T]" of a case: N, I, T.
fn kept_combo(name: &str, prefix: &str, id: u32) -> (usize, i32, String) {
    let line = kept_line(name, &format!("{prefix} combo {id:x}: "));
    let field = |key: &str| line.split(key).nth(1).unwrap().split(' ').next().unwrap();
    let text = line.split("text=[").nth(1).unwrap().strip_suffix(']').unwrap();
    (field("count=").parse().unwrap(), field("cursel=").parse().unwrap(), text.to_string())
}

/// "PREFIX combo ID item N: [T]" of a case, in order.
fn kept_items(name: &str, prefix: &str, id: u32) -> Vec<String> {
    let start = format!("{prefix} combo {id:x} item ");
    case(name).iter().filter(|line| line.starts_with(&start)).map(|line| line.split('[').nth(1).unwrap().trim_end_matches(']').to_string()).collect()
}

/// A LOGFONT as the probe prints it.
pub(super) fn lf_line(font: &Font) -> String {
    format!(
        "h={} w={} esc={} ori={} weight={} it={} ul={} so={} cs={} op={} cp={} q={} pf={} face=[{}]",
        font.height, font.width, font.escapement, font.orientation, font.weight, font.italic, font.underline, font.strike, font.charset, font.out_precision, font.clip_precision, font.quality, font.pitch, font.face
    )
}

/// The probe's "out:" line; nFontType's TRUETYPE_FONTTYPE left out (see
/// the top of this file).
pub(super) fn out_line(tenths: i32, font_type: u16, colour: u32, flags: u32, style: &str) -> String {
    format!("out: iPointSize={tenths} nFontType={:04x} rgbColors={colour:06x} flags={flags:08x} style=[{style}]", font_type & !4)
}

pub(super) fn without_truetype(line: &str) -> String {
    let at = line.find("nFontType=").unwrap() + 10;
    let kind = u16::from_str_radix(&line[at..at + 4], 16).unwrap();
    format!("{}{:04x}{}", &line[..at], kind & !4, &line[at + 4..])
}

/// What the probe's CHOOSEFONT and LOGFONT hold before the call.
pub(super) fn sentinel() -> Font {
    Font { height: -999, weight: 123, face: "Sentinel".into(), ..Font::default() }
}

pub(super) fn arial(height: i32, weight: i32, italic: u8) -> Font {
    Font { height, weight, italic, face: "Arial".into(), ..Font::default() }
}

// ── A dialog of a caller of OTW's own ────────────────────────────────────

fn request(name: &str, font: Option<Font>) -> Request {
    Request { wide: true, flags: flags_of(name), font, colour: 0x12_3456, ..Request::default() }
}

fn opened(ctx: &ApiContext, m: &mut Memory, request: &Request) -> u32 {
    open(ctx, m, request, 0).expect("the dialog")
}

/// A combo box: its count, selection and field's text.
fn combo(ctx: &ApiContext, dialog: u32, id: u32) -> (usize, i32, String) {
    let hwnd = item(ctx, dialog, id);
    let count = ctx.shared.borrow().gui.window(controls::list_of(ctx, hwnd)).map_or(0, |w| w.control.items.len());
    (count, selected(ctx, hwnd).map_or(-1, |i| i as i32), text(ctx, hwnd))
}

fn items(ctx: &ApiContext, dialog: u32, id: u32) -> Vec<String> {
    let list = controls::list_of(ctx, item(ctx, dialog, id));
    ctx.shared.borrow().gui.window(list).map(|w| w.control.items.iter().map(|item| String::from_utf16_lossy(&controls::item_units(item))).collect()).unwrap_or_default()
}

/// The user picks item `index` of a combo box.
fn pick(ctx: &ApiContext, m: &mut Memory, dialog: u32, id: u32, index: usize) {
    let hwnd = item(ctx, dialog, id);
    user::send(ctx, m, hwnd, CB_SETCURSEL, index as u32, 0);
    user::send(ctx, m, dialog, 0x0111, (CBN_SELCHANGE << 16) | id, hwnd);
}

fn pick_face(ctx: &ApiContext, m: &mut Memory, dialog: u32, name: &str) {
    let index = items(ctx, dialog, CMB1).iter().position(|face| face == name).unwrap_or_else(|| panic!("no face {name}"));
    pick(ctx, m, dialog, CMB1, index);
}

/// The user types `typed` into a combo box's field.
fn type_in(ctx: &ApiContext, m: &mut Memory, dialog: u32, id: u32, typed: &str) {
    let hwnd = item(ctx, dialog, id);
    set_text(ctx, hwnd, typed);
    user::send(ctx, m, dialog, 0x0111, (CBN_EDITCHANGE << 16) | id, hwnd);
}

/// WM_CHOOSEFONT_GETLOGFONT: its answer and the font, as a line.
fn asked(ctx: &ApiContext, m: &mut Memory, dialog: u32) -> (u32, String) {
    let answer = user::send(ctx, m, dialog, WM_CHOOSEFONT_GETLOGFONT, 0, BUFFER);
    (answer, lf_line(&read_font(m, u64::from(BUFFER), true).unwrap()))
}

/// OK: what was chosen, or None when the dialog stays up.
fn ok(ctx: &ApiContext, m: &mut Memory, dialog: u32) -> Option<Choice> {
    user::send(ctx, m, dialog, 0x0111, 1, 0);
    let closed = ctx.shared.borrow().gui.window(dialog).and_then(|w| w.dlg_result) == Some(1);
    closed.then(|| finish(ctx, dialog).expect("a choice"))
}

fn out_of(request: &Request, choice: &Choice) -> String {
    let style = if request.flags & CF_USESTYLE != 0 { choice.style.as_str() } else { "" };
    out_line(choice.tenths, choice.font_type, choice.colour.unwrap_or(request.colour), request.flags | choice.flags, style)
}

/// A case's combo boxes as the dialog shows them: the styles' and
/// sizes' selection and text (the sizes' count too), the script's.
fn same_combos(ctx: &ApiContext, dialog: u32, name: &str, prefix: &str) {
    let what = format!("{name}, {prefix}");
    if has_line(name, &format!("{prefix} combo {CMB1:x}: ")) {
        assert_eq!(combo(ctx, dialog, CMB1).2, kept_combo(name, prefix, CMB1).2, "{what}: the face");
    }
    let face = combo(ctx, dialog, CMB1).2;
    let (count, cursel, text) = combo(ctx, dialog, CMB2);
    let kept = kept_combo(name, prefix, CMB2);
    assert_eq!((cursel, text), (kept.1, kept.2), "{what}: the style");
    // (6: Windows' Arial, with Black and Black Oblique.)
    if kept.0 != 6 && face != "Terminal" {
        assert_eq!(count, kept.0, "{what}: the styles");
    }
    assert_eq!(combo(ctx, dialog, CMB3), kept_combo(name, prefix, CMB3), "{what}: the size");
    if has_line(name, &format!("{prefix} combo {CMB5:x}: ")) {
        let (count, cursel, text) = combo(ctx, dialog, CMB5);
        let kept = kept_combo(name, prefix, CMB5);
        assert_eq!((cursel, text), (kept.1, kept.2), "{what}: the script");
        if kept.0 <= 1 {
            assert_eq!(count, kept.0, "{what}: the scripts");
        }
    }
}

// ── The tests ────────────────────────────────────────────────────────────

/// CHOOSEFONT's size and field offsets in a 32-bit and a 64-bit process.
#[test]
fn the_structure_is_laid_out_as_windows_does() {
    for (arch, x64) in [("arch x86", false), ("arch amd64", true)] {
        let lines: Vec<&str> = KEPT.lines().skip_while(|line| *line != arch).skip(1).take(2).collect();
        let (offsets, size) = CHOOSEFONT.offsets(x64);
        assert!(lines[0].contains(&format!("CHOOSEFONTW={size} CHOOSEFONTA={size} LOGFONTW=92 LOGFONTA=60")), "{arch}: {}", lines[0]);
        let names = ["hwndOwner", "hDC", "lpLogFont", "iPointSize", "Flags", "rgbColors", "lCustData", "lpfnHook", "lpTemplateName", "hInstance", "lpszStyle", "nFontType"];
        let mut ours: Vec<String> = names.iter().enumerate().map(|(i, name)| format!("{name}={}", offsets[i + 1])).collect();
        ours.push(format!("nSizeMin={}", offsets[14]));
        ours.push(format!("nSizeMax={}", offsets[15]));
        assert_eq!(format!("layout: {}", ours.join(" ")), lines[1], "{arch}");
    }
}

/// The dialog as it comes up, and what OK gives of it untouched: with
/// and without CF_INITTOLOGFONTSTRUCT, the faces, styles and sizes
/// Flags leave unselected, lfHeight as a cell, an unknown face, a
/// script, a light italic, CF_USESTYLE's style.
#[test]
fn the_dialog_comes_up_and_closes_as_windows_does() {
    let bold_italic = || arial(-16, 700, 1);
    let cases: [(&str, Option<Font>, Option<&str>); 17] = [
        ("hookonly", None, None),
        ("init", Some(bold_italic()), None),
        ("init-cell", Some(arial(20, 400, 0)), None),
        ("init-unknown", Some(Font { face: "Nosuchface".into(), ..arial(-16, 400, 0) }), None),
        ("init-zero", Some(Font::default()), None),
        ("init-greek", Some(Font { charset: 161, ..arial(-16, 400, 0) }), None),
        ("init-h0", Some(arial(0, 400, 0)), None),
        ("init-light", Some(Font { face: "Tahoma".into(), ..arial(-16, 300, 1) }), None),
        ("nofacesel", Some(bold_italic()), None),
        ("nostylesel", Some(bold_italic()), None),
        ("nosizesel", Some(bold_italic()), None),
        ("noallsel", Some(bold_italic()), None),
        ("noscriptsel", Some(bold_italic()), None),
        ("usestyle", Some(bold_italic()), Some("Bold Italic")),
        ("usestyle-odd", Some(bold_italic()), Some("Nosuchstyle")),
        ("usestyle-noinit", Some(sentinel()), Some("Bold Italic")),
        ("effects-odd", Some(arial(-16, 400, 0)), None),
    ];
    for (name, font, style) in cases {
        let ctx = context();
        let mut m = Memory::new();
        let mut request = request(name, font);
        request.style = style.map(String::from);
        if name == "effects-odd" {
            request.colour = 0x03_0201;
            // (Windows' answer keeps the sentinel's colour's place.)
        }
        let dialog = opened(&ctx, &mut m, &request);
        same_combos(&ctx, dialog, name, "init");
        let (answer, line) = asked(&ctx, &mut m, dialog);
        assert_eq!(answer == 1, has_line(name, "init getlogfont: answer=1"), "{name}: whether the font is whole");
        if has_line(name, "init: ") {
            assert_eq!(format!("init: {line}"), kept_line(name, "init: "), "{name}");
        }
        if name == "effects-odd" {
            assert_eq!(combo(&ctx, dialog, CMB4), kept_combo(name, "init", CMB4), "another colour is Custom, after the sixteen");
        }
        if name == "usestyle" {
            // (The probe picked Italic before OK: the name comes back.)
            pick(&ctx, &mut m, dialog, CMB2, 1);
        }
        let choice = ok(&ctx, &mut m, dialog).unwrap_or_else(|| panic!("{name}: OK closes it"));
        assert_eq!(format!("lf: {}", lf_line(&choice.font)), kept_line(name, "lf: "), "{name}");
        assert_eq!(out_of(&request, &choice), without_truetype(kept_line(name, "out: ")), "{name}");
    }
    // TRUETYPE_FONTTYPE of a TrueType face (Windows: Arial's 6304).
    assert!(kept_line("init", "out: ").contains("nFontType=6304"));
    let ctx = context();
    let mut m = Memory::new();
    let dialog = opened(&ctx, &mut m, &request("init", Some(bold_italic())));
    assert_eq!(ok(&ctx, &mut m, dialog).unwrap().font_type, 0x6304);
}

/// Each face's styles, sizes and script, the font it gives, and what
/// stays as the face changes: the style wanted (a face without it shows
/// its nearest), the size's text, the script when the face has it.
#[test]
fn another_face_lists_its_styles_sizes_and_scripts() {
    let ctx = context();
    let mut m = Memory::new();
    let dialog = opened(&ctx, &mut m, &request("screen", None));
    for face in ["Arial", "Courier New", "MS Sans Serif", "Courier", "System", "Symbol", "Terminal", "Fixedsys", "Tahoma"] {
        pick_face(&ctx, &mut m, dialog, face);
        same_combos(&ctx, dialog, "screen", face);
        let styles = kept_items("screen", face, CMB2);
        if face != "Arial" && face != "Terminal" && !styles.is_empty() {
            assert_eq!(items(&ctx, dialog, CMB2), styles, "{face}'s styles");
        }
        let sizes = kept_items("screen", face, CMB3);
        if !sizes.is_empty() {
            assert_eq!(items(&ctx, dialog, CMB3), sizes, "{face}'s sizes");
        }
        assert_eq!(format!("{face}: {}", asked(&ctx, &mut m, dialog).1), kept_line("screen", &format!("{face}: ")), "{face}");
    }
    // Arial's styles and sizes, each as a LOGFONT.
    pick_face(&ctx, &mut m, dialog, "Arial");
    assert_eq!(items(&ctx, dialog, CMB2), kept_items("screen", "Arial", CMB2)[..4]);
    assert_eq!(items(&ctx, dialog, CMB5), kept_items("screen", "Arial", CMB5));
    let styles: Vec<&str> = case("screen").into_iter().filter(|line| line.starts_with("style: ")).collect();
    for (index, kept) in styles.iter().enumerate() {
        pick(&ctx, &mut m, dialog, CMB2, index);
        assert_eq!(format!("style: {}", asked(&ctx, &mut m, dialog).1), *kept);
    }
    pick(&ctx, &mut m, dialog, CMB2, 0);
    let sizes: Vec<&str> = case("screen").into_iter().filter(|line| line.starts_with("size: ")).collect();
    assert_eq!(sizes.len(), 16);
    for (index, kept) in sizes.iter().enumerate() {
        pick(&ctx, &mut m, dialog, CMB3, index);
        assert_eq!(format!("size: {}", asked(&ctx, &mut m, dialog).1), *kept);
    }

    // Bold Italic 12 kept from face to face, and the script.
    let request = request("keep", Some(arial(-16, 700, 1)));
    let dialog = opened(&ctx, &mut m, &request);
    for face in ["Courier New", "Tahoma", "System", "Courier", "Symbol", "Arial"] {
        pick_face(&ctx, &mut m, dialog, face);
        same_combos(&ctx, dialog, "keep", face);
        assert_eq!(format!("{face}: {}", asked(&ctx, &mut m, dialog).1), kept_line("keep", &format!("{face}: ")), "{face}");
    }
    pick(&ctx, &mut m, dialog, CMB5, 3);
    assert_eq!(format!("script 3: {}", asked(&ctx, &mut m, dialog).1), kept_line("keep", "script 3: "));
    pick_face(&ctx, &mut m, dialog, "Times New Roman");
    same_combos(&ctx, dialog, "keep", "then Times New Roman");
    assert_eq!(format!("then Times New Roman: {}", asked(&ctx, &mut m, dialog).1), kept_line("keep", "then Times New Roman: "));
    pick_face(&ctx, &mut m, dialog, "Symbol");
    pick_face(&ctx, &mut m, dialog, "Arial");
    same_combos(&ctx, dialog, "keep", "then Symbol, Arial");
    let choice = ok(&ctx, &mut m, dialog).unwrap();
    assert_eq!(format!("lf: {}", lf_line(&choice.font)), kept_line("keep", "lf: "));
    assert_eq!(out_of(&request, &choice), without_truetype(kept_line("keep", "out: ")));
}

/// What was picked or typed, as OK gives it: nFontType of each style and
/// of a raster font, a typed size, no size, 0, and one that is no
/// number (a message, the dialog stays).
#[test]
fn what_is_picked_or_typed_is_what_ok_gives() {
    let picks: [(&str, &str, Option<usize>, &str); 12] = [
        ("pick-regular", "Arial", Some(0), "12"),
        ("pick-italic", "Arial", Some(1), "12"),
        ("pick-bold", "Arial", Some(2), "12"),
        ("pick-bolditalic", "Arial", Some(3), "12"),
        ("pick-couriernew", "Courier New", None, "10"),
        ("pick-raster", "MS Sans Serif", None, "8"),
        ("pick-raster-bold", "MS Sans Serif", Some(2), "10"),
        ("pick-symbol", "Symbol", None, "12"),
        ("pick-typed13", "Arial", None, "13"),
        ("pick-typednone", "Arial", None, ""),
        ("pick-typedbig", "Arial", None, "2000"),
        ("pick-typedzero", "Arial", None, "0"),
    ];
    for (name, face, style, size) in picks {
        let ctx = context();
        let mut m = Memory::new();
        let request = request(name, None);
        let dialog = opened(&ctx, &mut m, &request);
        pick_face(&ctx, &mut m, dialog, face);
        if let Some(style) = style {
            pick(&ctx, &mut m, dialog, CMB2, style);
        }
        match items(&ctx, dialog, CMB3).iter().position(|listed| listed == size) {
            Some(index) => pick(&ctx, &mut m, dialog, CMB3, index),
            None => type_in(&ctx, &mut m, dialog, CMB3, size),
        }
        if has_line(name, "picked: ") {
            assert_eq!(format!("picked: {}", asked(&ctx, &mut m, dialog).1), kept_line(name, "picked: "), "{name}");
        }
        let choice = ok(&ctx, &mut m, dialog).unwrap_or_else(|| panic!("{name}: OK closes it"));
        assert_eq!(format!("lf: {}", lf_line(&choice.font)), kept_line(name, "lf: "), "{name}");
        assert_eq!(out_of(&request, &choice), without_truetype(kept_line(name, "out: ")), "{name}");
    }
    // "10.5": a message box, the dialog still up ("after ok: dialog
    // up=1"), nothing chosen.
    let ctx = context();
    let mut m = Memory::new();
    let dialog = opened(&ctx, &mut m, &request("pick-typedfrac", None));
    pick_face(&ctx, &mut m, dialog, "Arial");
    type_in(&ctx, &mut m, dialog, CMB3, "10.5");
    assert_eq!(asked(&ctx, &mut m, dialog), (1, kept_line("pick-typedfrac", "picked: ").strip_prefix("picked: ").unwrap().to_string()));
    assert!(has_line("pick-typedfrac", "after ok: dialog up=1"));
    assert_eq!(ok(&ctx, &mut m, dialog), None);
    assert!(user::is_window(&ctx, dialog) && finish(&ctx, dialog).is_none());
}

/// CF_EFFECTS: Strikeout and Underline from the LOGFONT, the sixteen
/// colours with rgbColors' selected; what is checked and the colour
/// picked are what OK gives. CF_LIMITSIZE: the sizes within the range,
/// a typed one outside it refused. CF_FORCEFONTEXIST: a typed face that
/// is not listed refused; without it the face selected and
/// CF_NOFACESEL. CF_NOSIMULATIONS: the styles the face has.
#[test]
fn effects_limits_and_flags_are_windows() {
    let ctx = context();
    let mut m = Memory::new();
    let mut request = request("effects", Some(Font { underline: 1, strike: 1, ..arial(-16, 400, 0) }));
    request.colour = 0xFF;
    let dialog = opened(&ctx, &mut m, &request);
    assert_eq!(combo(&ctx, dialog, CMB4), kept_combo("effects", "init", CMB4));
    let colours: Vec<String> = lists::COLOURS.iter().enumerate().map(|(i, (colour, name))| format!("init combo 473 item {i}: data={colour:08x} [{name}]")).collect();
    assert_eq!(colours, case("effects").into_iter().filter(|line| line.starts_with("init combo 473 item ")).collect::<Vec<_>>());
    assert_eq!(format!("init: {}", asked(&ctx, &mut m, dialog).1), kept_line("effects", "init: "));
    // Strikeout off, Olive.
    assert_eq!(kept_line("effects", "effects: chx1="), "effects: chx1=0 chx2=1");
    user::send(&ctx, &mut m, item(&ctx, dialog, CHX1), BM_SETCHECK, 0, 0);
    pick(&ctx, &mut m, dialog, CMB4, 3);
    assert_eq!(format!("changed: {}", asked(&ctx, &mut m, dialog).1), kept_line("effects", "changed: "));
    let choice = ok(&ctx, &mut m, dialog).unwrap();
    assert_eq!(format!("lf: {}", lf_line(&choice.font)), kept_line("effects", "lf: "));
    assert_eq!(out_of(&request, &choice), without_truetype(kept_line("effects", "out: ")));

    // Sizes 10 to 14.
    let mut request = self::request("limit", Some(arial(-16, 400, 0)));
    request.limits = (10, 14);
    let dialog = opened(&ctx, &mut m, &request);
    same_combos(&ctx, dialog, "limit", "init");
    assert_eq!(items(&ctx, dialog, CMB3), kept_items("limit", "init", CMB3));
    for (typed, kept) in [("20", "after ok of 20: dialog up=1"), ("9", "after ok of 9: dialog up=1")] {
        assert!(has_line("limit", kept));
        type_in(&ctx, &mut m, dialog, CMB3, typed);
        assert_eq!(ok(&ctx, &mut m, dialog), None, "{typed} points");
    }
    pick(&ctx, &mut m, dialog, CMB3, 2);
    let choice = ok(&ctx, &mut m, dialog).unwrap();
    assert_eq!(out_of(&request, &choice), without_truetype(kept_line("limit", "out: ")));
    // The LOGFONT's own size outside the range: shown, refused at OK.
    let mut request = self::request("limit-out", Some(arial(-40, 400, 0)));
    request.limits = (10, 14);
    let dialog = opened(&ctx, &mut m, &request);
    same_combos(&ctx, dialog, "limit-out", "init");
    assert_eq!(format!("init: {}", asked(&ctx, &mut m, dialog).1), kept_line("limit-out", "init: "));
    assert_eq!(ok(&ctx, &mut m, dialog), None);
    finish(&ctx, dialog);

    for name in ["force", "noforce"] {
        let request = self::request(name, Some(arial(-16, 700, 1)));
        let dialog = opened(&ctx, &mut m, &request);
        type_in(&ctx, &mut m, dialog, CMB1, "Nosuchface");
        same_combos(&ctx, dialog, name, "typed");
        assert_eq!(asked(&ctx, &mut m, dialog), (1, kept_line(name, "typed: ").strip_prefix("typed: ").unwrap().to_string()), "{name}");
        match ok(&ctx, &mut m, dialog) {
            None => {
                assert_eq!(name, "force");
                assert!(has_line(name, "after ok: dialog up=1"));
                finish(&ctx, dialog);
            }
            Some(choice) => {
                assert_eq!(name, "noforce");
                assert_eq!(format!("lf: {}", lf_line(&choice.font)), kept_line(name, "lf: "));
                assert_eq!(out_of(&request, &choice), without_truetype(kept_line(name, "out: ")));
            }
        }
    }

    // (Windows' Arial: its four and Black; OTW's stand-in has the four.)
    let dialog = opened(&ctx, &mut m, &self::request("nosimulations", Some(arial(-16, 700, 1))));
    assert_eq!(items(&ctx, dialog, CMB2), kept_items("nosimulations", "list", CMB2)[..4]);
    pick_face(&ctx, &mut m, dialog, "Tahoma");
    assert_eq!(items(&ctx, dialog, CMB2), ["Regular", "Bold"]);
}

/// The lists Flags narrow: no raster fonts with CF_SCALABLEONLY, the
/// TrueType ones with CF_TTONLY, the fixed-pitch ones with
/// CF_FIXEDPITCHONLY, no `@` faces with CF_NOVERTFONTS, and fewer each
/// time as on Windows.
#[test]
fn flags_narrow_the_faces() {
    let ctx = context();
    let count = |name: &str| kept_combo(name, "list", CMB1).0;
    let all = kept_combo("hookonly", "init", CMB1).0;
    assert!(count("fixed") < count("novert") && count("novert") < count("ttonly") && count("ttonly") < count("scalable") && count("scalable") < all);
    let faces = |flags: u32| lists::families(&ctx, flags, 0);
    let everything = faces(0);
    let names = |families: &[Family]| families.iter().map(|family| family.name.clone()).collect::<Vec<_>>();
    assert!(names(&everything).windows(2).all(|pair| pair[0].to_lowercase() < pair[1].to_lowercase()), "sorted, each once");
    for (flag, keeps) in [
        (lists::CF_FIXEDPITCHONLY, Box::new(|family: &Family| family.pitch & 3 == 1) as Box<dyn Fn(&Family) -> bool>),
        (lists::CF_TTONLY, Box::new(|family: &Family| family.kind == 4)),
        (lists::CF_SCALABLEONLY, Box::new(|family: &Family| family.kind != 1)),
        (lists::CF_NOVECTORFONTS, Box::new(|family: &Family| family.kind != 0)),
    ] {
        let expected: Vec<String> = everything.iter().filter(|family| keeps(family)).map(|family| family.name.clone()).collect();
        assert_eq!(names(&faces(flag)), expected, "flag {flag:#x}");
        assert!(!expected.is_empty() && expected.len() < everything.len(), "flag {flag:#x} narrows the list");
    }
    // (OTW has no `@` faces: CF_NOVERTFONTS drops none; `listed` is
    // tested with one in `fontdlg_lists_tests`.)
    assert_eq!(names(&faces(lists::CF_NOVERTFONTS)), names(&everything));
    for (name, kind) in [("Courier New", 4), ("Courier", 1), ("Modern", 0)] {
        assert_eq!(everything.iter().find(|family| family.name == name).map(|family| family.kind), Some(kind), "{name}");
    }
    assert!(!names(&faces(lists::CF_FIXEDPITCHONLY)).contains(&"Arial".to_string()) && names(&faces(lists::CF_FIXEDPITCHONLY)).contains(&"Courier New".to_string()));
    assert!(!names(&faces(lists::CF_SCRIPTSONLY)).contains(&"Symbol".to_string()) && names(&faces(lists::CF_SCRIPTSONLY)).contains(&"Arial".to_string()));
}

/// WM_CHOOSEFONT_SETLOGFONT copies the LOGFONT into lpLogFont and picks
/// its style, the face and size as they were; WM_CHOOSEFONT_SETFLAGS
/// stores Flags and answers the old ones, the controls as they were;
/// WM_CHOOSEFONT_GETLOGFONT of an ANSI dialog writes the fields and the
/// face up to its NUL.
#[test]
fn a_hooks_messages_are_answered_as_windows_does() {
    let ctx = context();
    let mut m = Memory::new();
    let mut request = request("msgs", Some(arial(-16, 700, 1)));
    put_font(&mut m, u64::from(LF), &arial(-16, 700, 1), true);
    request.lf = u64::from(LF);
    let dialog = opened(&ctx, &mut m, &request);
    let fonts = [
        ("setlogfont", Font { face: "Courier New".into(), ..arial(-24, 400, 0) }),
        ("setlogfont unknown", Font { face: "Nosuchface".into(), ..arial(20, 400, 0) }),
        ("setlogfont times", Font { face: "Times New Roman".into(), underline: 1, charset: 161, ..arial(-32, 400, 0) }),
    ];
    for (what, font) in fonts {
        put_font(&mut m, u64::from(BUFFER) + 0x100, &font, true);
        assert_eq!(format!("{what}: answer={}", user::send(&ctx, &mut m, dialog, WM_CHOOSEFONT_SETLOGFONT, 0, BUFFER + 0x100)), kept_line("msgs", &format!("{what}: ")));
        same_combos(&ctx, dialog, "msgs", &format!("after {what}"));
        assert_eq!(format!("after {what}: {}", asked(&ctx, &mut m, dialog).1), kept_line("msgs", &format!("after {what}: ")));
        assert_eq!(format!("lpLogFont after {what}: {}", lf_line(&read_font(&mut m, u64::from(LF), true).unwrap())), kept_line("msgs", &format!("lpLogFont after {what}: ")));
    }
    let choice = ok(&ctx, &mut m, dialog).unwrap();
    assert_eq!(format!("lf: {}", lf_line(&choice.font)), kept_line("msgs", "lf: "));

    // Flags 0x49, then 0x4030d: the answer the old ones, effects, Apply
    // and Help still hidden, the lists as they were.
    let request = self::request("setflags", Some(arial(-16, 700, 1)));
    let dialog = opened(&ctx, &mut m, &request);
    assert_eq!(kept_line("setflags", "setflags: "), "setflags: answer=73 flags=0004030d");
    assert_eq!(user::send(&ctx, &mut m, dialog, WM_CHOOSEFONT_SETFLAGS, 0, 0x0004_030D), 73);
    same_combos(&ctx, dialog, "setflags", "after setflags");
    assert_eq!(combo(&ctx, dialog, CMB4), kept_combo("setflags", "after setflags", CMB4));
    let style_of = |id: u32| ctx.shared.borrow().gui.window(item(&ctx, dialog, id)).unwrap().style;
    assert_eq!(format!("after setflags: chx1 style={:08x} psh3 style={:08x} help style={:08x}", style_of(CHX1), style_of(PSH3), style_of(PSH_HELP)), kept_line("setflags", "after setflags: chx1"));
    assert_eq!(kept_line("setflags", "setflags fixed: "), "setflags fixed: answer=262925 flags=00004049");
    assert_eq!(user::send(&ctx, &mut m, dialog, WM_CHOOSEFONT_SETFLAGS, 0, 0x4049), 262925);
    assert_eq!(format!("after setflags fixed: {}", asked(&ctx, &mut m, dialog).1), kept_line("setflags", "after setflags fixed: "));
    finish(&ctx, dialog);

    // An ANSI dialog: bytes 0 to 33 written ("written-to=33"), LOGFONTA.
    assert!(has_line("ansi", "init getlogfont: answer=1 written-to=33"));
    let mut request = self::request("ansi", Some(Font { underline: 1, strike: 1, ..arial(-16, 400, 0) }));
    request.wide = false;
    request.style = Some("Nosuchstyle".into());
    let dialog = opened(&ctx, &mut m, &request);
    m.write_bytes(BUFFER, &[0xEE; 64]);
    assert_eq!(user::send(&ctx, &mut m, dialog, WM_CHOOSEFONT_GETLOGFONT, 0, BUFFER), 1);
    let written = m.read_bytes(BUFFER, 64).unwrap();
    assert_eq!(&written[28..34], b"Arial\0");
    assert!(written[34..].iter().all(|b| *b == 0xEE), "nothing after the face's NUL");
    assert_eq!(format!("init: {}", lf_line(&read_font(&mut m, u64::from(BUFFER), false).unwrap())), kept_line("ansi", "init: "));
}

/// The CHOOSEFONT's wrong fields fail as on Windows, the LOGFONT
/// untouched: lStructSize, CF_ENABLEHOOK without a hook, a template
/// that is not there, a NULL template handle, nSizeMax below nSizeMin
/// (only with CF_LIMITSIZE).
#[test]
fn wrong_requests_fail_with_windows_codes() {
    for name in ["structsize", "nohook", "template", "templatehandle", "maxlessmin", "maxlessmin-nolimit"] {
        let ctx = context();
        let mut m = Memory::new();
        let view = View::new(&m, &CHOOSEFONT, CF);
        view.set(&mut m, 0, if name == "structsize" { 0 } else { 60 });
        view.set(&mut m, 3, LF);
        view.set(&mut m, 4, -7i32 as u32);
        view.set(&mut m, 5, flags_of(name));
        view.set(&mut m, 6, 0x12_3456);
        view.set(&mut m, 8, if name == "nohook" { 0 } else { HOOK });
        view.set(&mut m, 9, if name == "template" { 77 } else { 0 });
        view.set(&mut m, 12, 0x7777);
        if name.starts_with("maxlessmin") {
            view.set(&mut m, 14, 20);
            view.set(&mut m, 15, 10);
        }
        put_font(&mut m, u64::from(LF), &sentinel(), true);
        m.hook = Some(Box::new(|_m: &mut Memory, _| 0));
        let answer = choose_font_at(&ctx, &mut m, u64::from(CF), true);
        assert_eq!(format!("returned {answer} error={:04x}", filedlg::extended_error(&ctx)), kept_line(name, "returned "), "{name}");
        // (No one to ask: as if cancelled, which is what the probe did
        // to the last one. Its LOGFONT is the dialog's from the start.)
        assert_eq!(format!("lf: {}", lf_line(&read_font(&mut m, u64::from(LF), true).unwrap())), kept_line(name, "lf: "), "{name}");
        assert_eq!(out_line(view.get32(&mut m, 4) as i32, view.get32(&mut m, 12) as u16, view.get32(&mut m, 6), view.get32(&mut m, 5), ""), without_truetype(kept_line(name, "out: ")), "{name}");
    }
}

/// ChooseFontW of a 32-bit program with a hook: the hook is the
/// dialog's procedure (WM_INITDIALOG with cmb1 and the CHOOSEFONT), a
/// WM_COMMAND of IDOK it answers itself keeps the dialog up, Enter
/// chooses and Escape cancels; the CHOOSEFONT and LOGFONT are written at
/// OK alone.
#[test]
fn a_32_bit_programs_hook_is_the_dialogs_procedure() {
    let set_up = |m: &mut Memory, name: &str| {
        let view = View::new(&*m, &CHOOSEFONT, CF);
        view.set(m, 0, 60);
        view.set(m, 3, LF);
        view.set(m, 4, -7i32 as u32);
        view.set(m, 5, flags_of(name));
        view.set(m, 6, 0x12_3456);
        view.set(m, 8, HOOK);
        view.set(m, 12, 0x7777);
        put_font(m, u64::from(LF), &arial(-16, 700, 1), true);
        view
    };
    let out = |m: &mut Memory, view: &View| out_line(view.get32(m, 4) as i32, view.get32(m, 12) as u16, view.get32(m, 6), view.get32(m, 5), "");
    let lf = |m: &mut Memory| format!("lf: {}", lf_line(&read_font(m, u64::from(LF), true).unwrap()));

    // OK.
    let ctx = context();
    let mut m = Memory::new();
    let view = set_up(&mut m, "init");
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    {
        let seen = seen.clone();
        m.hook = Some(Box::new(move |_m: &mut Memory, [hwnd, msg, wparam, lparam]| {
            if msg == user::WM_INITDIALOG {
                seen.borrow_mut().push((hwnd, wparam, lparam));
            }
            0
        }));
    }
    keys(&ctx, "\n");
    assert_eq!(choose_font_at(&ctx, &mut m, u64::from(CF), true), 1);
    assert_eq!(kept_line("hookonly", "hook WM_INITDIALOG"), "hook WM_INITDIALOG: wparam is control 470, lparam is the CHOOSEFONT=1");
    let seen = seen.borrow().clone();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].1 != 0 && seen[0].2 == CF, "{seen:x?}");
    assert_eq!(lf(&mut m), kept_line("init", "lf: "));
    assert_eq!(out(&mut m, &view), without_truetype(kept_line("init", "out: ")));
    assert_eq!(filedlg::extended_error(&ctx), 0);

    // Cancelled: nothing written.
    let ctx = context();
    let mut m = Memory::new();
    let view = set_up(&mut m, "cancel");
    m.hook = Some(Box::new(|_m: &mut Memory, _| 0));
    keys(&ctx, "\x1b");
    assert_eq!(format!("returned {} error={:04x}", choose_font_at(&ctx, &mut m, u64::from(CF), true), filedlg::extended_error(&ctx)), kept_line("cancel", "returned "));
    assert_eq!(lf(&mut m), kept_line("cancel", "lf: "));
    assert_eq!(out(&mut m, &view), without_truetype(kept_line("cancel", "out: ")));

    // The hook takes the first IDOK itself: the dialog stays, the second
    // closes it.
    assert!(has_line("swallow", "after swallowed ok: dialog up=1"));
    let ctx = context();
    let mut m = Memory::new();
    set_up(&mut m, "swallow");
    let swallowed = std::rc::Rc::new(std::cell::Cell::new(0));
    {
        let swallowed = swallowed.clone();
        m.hook = Some(Box::new(move |_m: &mut Memory, [_hwnd, msg, wparam, _lparam]| {
            if msg == 0x0111 && wparam & 0xFFFF == 1 {
                swallowed.set(swallowed.get() + 1);
                return u32::from(swallowed.get() == 1);
            }
            0
        }));
    }
    keys(&ctx, "\n\n");
    assert_eq!(choose_font_at(&ctx, &mut m, u64::from(CF), true), 1);
    assert_eq!(swallowed.get(), 2);
}

/// CF_APPLY shows Apply, which the dialog leaves to the hook (the
/// LOGFONT and iPointSize untouched); CF_SHOWHELP shows Help, which
/// sends the owner HELPMSGSTRING with the dialog and the CHOOSEFONT.
#[test]
fn apply_and_help_are_the_hooks_and_the_owners() {
    let ctx = context();
    let mut m = Memory::new();
    // The owner: a window whose procedure is the test's.
    let owner = user::create_window(&ctx, &mut m, user::CreateParams { class: "Static".into(), style: 0x8000_0000, width: 200, height: 100, ..user::CreateParams::default() });
    ctx.shared.borrow_mut().gui.window_mut(owner).unwrap().wndproc = HOOK;
    let help = user::register_message(&ctx, "commdlg_help");
    let told = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    {
        let told = told.clone();
        m.hook = Some(Box::new(move |_m: &mut Memory, [_hwnd, msg, wparam, lparam]| {
            if msg == help {
                told.borrow_mut().push((wparam, lparam));
            }
            0
        }));
    }
    let mut request = request("help", Some(arial(-16, 700, 1)));
    request.owner = owner;
    request.cf = u64::from(CF);
    let dialog = opened(&ctx, &mut m, &request);
    let shown = |id: u32| ctx.shared.borrow().gui.window(item(&ctx, dialog, id)).is_some_and(|w| w.visible && !w.disabled);
    assert!(shown(PSH_HELP) && !shown(PSH3) && !shown(CHX1));
    user::send(&ctx, &mut m, dialog, 0x0111, PSH_HELP, item(&ctx, dialog, PSH_HELP));
    assert_eq!(kept_line("help", "owner: "), "owner: the help message, wparam is the dialog=1 lparam is the CHOOSEFONT=1");
    assert_eq!(*told.borrow(), [(dialog, CF)]);
    assert!(user::is_window(&ctx, dialog) && ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result.is_none(), "after help: dialog up=1");
    finish(&ctx, dialog);

    let mut request = self::request("apply", Some(arial(-16, 700, 1)));
    put_font(&mut m, u64::from(LF), &arial(-16, 700, 1), true);
    request.lf = u64::from(LF);
    let dialog = opened(&ctx, &mut m, &request);
    let shown = |id: u32| ctx.shared.borrow().gui.window(item(&ctx, dialog, id)).is_some_and(|w| w.visible && !w.disabled);
    assert!(shown(PSH3) && !shown(PSH_HELP));
    pick_face(&ctx, &mut m, dialog, "Courier New");
    user::send(&ctx, &mut m, dialog, 0x0111, PSH3, item(&ctx, dialog, PSH3));
    assert_eq!(format!("in apply: {}", asked(&ctx, &mut m, dialog).1), kept_line("apply", "in apply: "));
    assert_eq!(format!("lf after apply: {}", lf_line(&read_font(&mut m, u64::from(LF), true).unwrap())), kept_line("apply", "lf after apply: "));
    assert!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result.is_none(), "after apply: dialog up=1");
}
