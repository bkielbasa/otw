//! Which language's resource LoadMenu, CreateDialogParam,
//! LoadAccelerators, LoadBitmap, LoadIcon, LoadCursor, LoadImage,
//! LoadString, FormatMessage and GetFileVersionInfo give, through a
//! `.mui` satellite too, and SetThreadLocale (#2483, #2482), against what
//! Windows printed (`testdata/resuse2483-windows.txt`, the probe
//! `scripts/windows-oracle/resuse2483.c`): the kept lines are replayed in
//! 64- and 32-bit processes on files built here with the probe's
//! variants.
//!
//! Not replayed: DialogBoxParam of a dialog that is there (the same
//! lookup as CreateDialogParam's; a modal dialog needs a user), and a
//! message of the system asked for in a language (Windows has it in the
//! system's language alone and says ERROR_MUI_FILE_NOT_FOUND; OTW gives
//! its one text) or by a number the system has none of.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::resources2450::{dll, file, mui_resource, strings, Res, K};
use super::Proc;
use crate::kernel::memory::GuestMemory;
use crate::win32::gdi::dib_view_tests::Views;

const WINDOWS: &str = include_str!("testdata/resuse2483-windows.txt");

/// Where the tests keep a call's wide text, its buffer, three words and
/// a list of languages.
const WIDE: u32 = 0x11_2000;
const BUFFER: u32 = 0x11_4000;
const WORD: u32 = 0x11_5000;
const LIST: u32 = 0x11_6000;
/// The dialog procedure, which answers 0 to everything.
const DIALOG_PROC: u64 = 0x7720_0000;

fn guest(_: &mut Views, _: u64, _: &[u64]) -> u64 {
    0
}

/// The kept lines: (what is before the colon, what Windows said).
fn lines() -> impl Iterator<Item = (&'static str, &'static str)> {
    WINDOWS.lines().filter(|line| !line.starts_with('#')).filter_map(|line| line.split_once(": "))
}

fn hex(text: &str) -> u64 {
    u64::from_str_radix(text.trim_start_matches("0x"), 16).unwrap_or_else(|_| panic!("{text:?}"))
}

// ── The probe's files ────────────────────────────────────────────────

/// A variant of the probe's resources: its language, its text and its
/// number (the bitmap's width, the cursor's hot spot, the file version,
/// which colour the icon has).
#[derive(Clone, Copy)]
struct V {
    lang: u16,
    text: &'static str,
    n: u32,
}

const EN: V = V { lang: 0x409, text: "en", n: 1 };
const PL: V = V { lang: 0x415, text: "pl", n: 2 };
const DE: V = V { lang: 0x407, text: "de", n: 3 };
const NN: V = V { lang: 0, text: "nn", n: 4 };
const COLOURS: [u32; 4] = [0xFF_0000, 0x00_FF00, 0x00_00FF, 0xFF_FFFF];

impl V {
    /// The menu item's and the dialog control's ID, the accelerator's
    /// command, the version's translation.
    fn mark(self) -> u16 {
        if self.lang == 0 { 0xAAA } else { self.lang }
    }
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

fn words(list: &[u32]) -> Vec<u8> {
    list.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// A BITMAPINFOHEADER.
fn header(width: u32, height: u32, bits: u32) -> Vec<u8> {
    words(&[40, width, height, 1 | bits << 16, 0, 0, 0, 0, 0, 0])
}

fn menu(v: V) -> Vec<u8> {
    [&[0u8, 0, 0, 0, 0x80, 0][..], &v.mark().to_le_bytes(), &wide(v.text)].concat()
}

fn dialog(v: V) -> Vec<u8> {
    // WS_POPUP | WS_CAPTION, one control; no menu, the dialog class.
    let mut t = words(&[0x80C8_0000, 0]);
    t.extend([1u16, 10, 10, 120, 60, 0, 0].into_iter().flat_map(u16::to_le_bytes));
    t.extend(wide(v.text));
    t.resize(t.len().next_multiple_of(4), 0);
    // A static: WS_CHILD | WS_VISIBLE.
    t.extend(words(&[0x5000_0000, 0]));
    t.extend([5u16, 5, 50, 10, v.mark(), 0xFFFF, 0x0082].into_iter().flat_map(u16::to_le_bytes));
    t.extend(wide(v.text));
    t.extend([0, 0]);
    t
}

fn accelerators(v: V) -> Vec<u8> {
    // FVIRTKEY, the last one: 'N'.
    [&[0x81u8, 0, b'N', 0][..], &v.mark().to_le_bytes(), &[0, 0]].concat()
}

fn bitmap(v: V) -> Vec<u8> {
    let mut b = header(v.n, 1, 24);
    b.resize(40 + (v.n as usize * 3).next_multiple_of(4), 0);
    b
}

fn icon(v: V) -> Vec<u8> {
    let mut b = header(32, 64, 32);
    for _ in 0..32 * 32 {
        b.extend((0xFF00_0000 | COLOURS[v.n as usize - 1]).to_le_bytes());
    }
    b.resize(b.len() + 32 * 4, 0);
    b
}

fn icon_group(v: V) -> Vec<u8> {
    let mut g: Vec<u8> = [0u16, 1, 1].into_iter().flat_map(u16::to_le_bytes).collect();
    g.extend([32u8, 32, 0, 0, 1, 0, 32, 0]);
    g.extend((icon(v).len() as u32).to_le_bytes());
    g.extend((v.n as u16).to_le_bytes());
    g
}

fn cursor(v: V) -> Vec<u8> {
    let mut b: Vec<u8> = [v.n as u16, v.n as u16].into_iter().flat_map(u16::to_le_bytes).collect();
    b.extend(header(32, 64, 1));
    b.extend(words(&[0, 0x00FF_FFFF]));
    b.resize(b.len() + 2 * 32 * 4, 0);
    b
}

fn cursor_group(v: V) -> Vec<u8> {
    let mut g: Vec<u8> = [0u16, 2, 1, 32, 64, 1, 1].into_iter().flat_map(u16::to_le_bytes).collect();
    g.extend((cursor(v).len() as u32).to_le_bytes());
    g.extend((v.n as u16).to_le_bytes());
    g
}

/// A message table with the messages 1.. `texts`.
fn messages(texts: &[&str]) -> Vec<u8> {
    let mut table = words(&[1, 1, texts.len() as u32, 16]);
    for text in texts {
        let mut units = wide(text);
        units.resize(units.len().next_multiple_of(4), 0);
        table.extend((4 + units.len() as u16).to_le_bytes());
        table.extend(1u16.to_le_bytes());
        table.extend(units);
    }
    table
}

fn version(v: V) -> Vec<u8> {
    use crate::win32::version::node;
    let fixed = words(&[0xFEEF_04BD, 0x1_0000, v.n << 16, 0, v.n << 16, 0, 0x3F, 0, 4, 2, 0, 0, 0]);
    let text = wide(v.text);
    let string = node("FileDescription", &text, (text.len() / 2) as u16, true, &[]);
    let table = node(&format!("{:04X}04B0", v.lang), &[], 0, true, &[string]);
    let translation = node("Translation", &[v.mark().to_le_bytes(), 1200u16.to_le_bytes()].concat(), 4, false, &[]);
    node("VS_VERSION_INFO", &fixed, 52, false, &[node("StringFileInfo", &[], 0, true, &[table]), node("VarFileInfo", &[], 0, true, &[translation])])
}

/// The variant `v` of the resource type `kind` (an icon or a cursor is
/// the variant's number, the others are 1).
fn resource(kind: u32, v: V) -> Res {
    let (name, bytes) = match kind {
        1 => (v.n, cursor(v)),
        2 => (1, bitmap(v)),
        3 => (v.n, icon(v)),
        4 => (1, menu(v)),
        5 => (1, dialog(v)),
        6 => (1, strings(v.text, "")),
        9 => (1, accelerators(v)),
        10 => (1, v.text.as_bytes().to_vec()),
        11 => (1, messages(&[v.text, "two"][..if v.lang == 0x409 { 2 } else { 1 }])),
        12 => (1, cursor_group(v)),
        14 => (1, icon_group(v)),
        16 => (1, version(v)),
        _ => unreachable!(),
    };
    (K::I(kind), K::I(name), v.lang, bytes)
}

const EVERY: [u32; 12] = [1, 2, 3, 4, 5, 6, 9, 10, 11, 12, 14, 16];

/// A file with the types `kinds` in the variants `variants`; with `mui`,
/// the "MUI" resource of a main file (true) or of a satellite.
fn built(wide: bool, mui: Option<bool>, kinds: &[u32], variants: &[V]) -> Vec<u8> {
    let mut list: Vec<Res> = mui.map(|main| (K::N("MUI"), K::I(1), variants[0].lang, mui_resource(main))).into_iter().collect();
    // (A name's languages in order, as the resource compiler's linker
    // writes them: "the first there is" is the lowest.)
    let mut variants = variants.to_vec();
    variants.sort_by_key(|v| v.lang);
    for &kind in kinds {
        list.extend(variants.iter().map(|&v| resource(kind, v)));
    }
    dll(wide, &list)
}

/// The probe's files in `folder`, as its "types" lines list them.
fn files(wide: bool, folder: &str) {
    let put = |name: &str, bytes: &[u8]| file(&format!("{folder}\\{name}"), bytes);
    put("seta.dll", &built(wide, None, &EVERY, &[EN, PL, DE]));
    put("setb.dll", &built(wide, None, &EVERY, &[PL, DE]));
    put("setc.dll", &built(wide, None, &EVERY, &[NN, PL, DE]));
    let (in_main, in_satellite) = ([1, 2, 10, 12, 16], [3, 4, 5, 6, 9, 11, 14]);
    for (name, satellites) in [("sata", &[EN, PL][..]), ("alone", &[]), ("plonly", &[PL])] {
        put(&format!("{name}.dll"), &built(wide, Some(true), &in_main, &[EN]));
        for &v in satellites {
            put(&format!("{}\\{name}.dll.mui", folder_of(v)), &built(wide, Some(false), &in_satellite, &[v]));
        }
    }
    put("satb.dll", &built(wide, Some(true), &[3, 4, 5, 9, 10, 11, 14], &[EN]));
    put("satc.dll", &built(wide, Some(true), &in_main, &[EN]));
    for v in [EN, PL] {
        put(&format!("{}\\satb.dll.mui", folder_of(v)), &built(wide, Some(false), &[1, 2, 6, 12, 16], &[v]));
        put(&format!("{}\\satc.dll.mui", folder_of(v)), &built(wide, Some(false), &[3, 4, 5, 6, 9, 11, 14, 16], &[v]));
    }
}

fn folder_of(v: V) -> &'static str {
    if v.lang == 0x415 { "pl-PL" } else { "en-US" }
}

#[test]
fn the_files_have_the_types_the_probes_files_have() {
    let _drive = crate::win32::crt::TestDir::drive("resuse2483-types");
    files(true, "C:\\w");
    let mut seen = 0;
    for (label, windows) in lines() {
        let Some(name) = label.strip_prefix("types ") else { continue };
        let path = match name.split_once(' ') {
            None => format!("w/{name}.dll"),
            Some((name, rest)) => format!("w/{}/{name}.dll.mui", rest.trim_end_matches(" satellite")),
        };
        let image = crate::kernel::pe::PeImage::parse(::std::fs::read(crate::win32::crt::drive_root().join(path)).unwrap()).unwrap();
        let mut ours: Vec<String> = crate::kernel::resources::find_named(&image, "MUI", Some(1)).map(|_| "\"MUI\"".to_string()).into_iter().collect();
        ours.extend(EVERY.iter().filter(|&&kind| (1..=4).any(|name| !crate::kernel::resources::languages(&image, kind, name).is_empty())).map(|kind| format!("#{kind}")));
        assert_eq!(ours.join(" "), windows, "{label}");
        seen += 1;
    }
    assert_eq!(seen, 12);
}

// ── The states ───────────────────────────────────────────────────────

/// The probe's state `state`: the thread's preferred UI languages and
/// its locale, as the "state" line says them after.
fn set_state(p: &mut Proc, state: &str) {
    let (mut locale, mut names) = (0x409, "");
    for part in state.split('+') {
        match part.strip_prefix("locale-") {
            Some(lcid) => locale = hex(lcid),
            None if part != "none" => names = part,
            None => {}
        }
    }
    let list: Vec<u8> = names.split(' ').filter(|name| !name.is_empty()).flat_map(|name| name.encode_utf16().chain([0])).chain([0, 0]).flat_map(u16::to_le_bytes).collect();
    p.m.write_bytes(LIST, &list).unwrap();
    assert_eq!(p.k32("SetThreadPreferredUILanguages", &[8, if names.is_empty() { 0 } else { u64::from(LIST) }, u64::from(WORD)]), 1, "{state}");
    assert_eq!(p.k32("SetThreadLocale", &[locale]), 1, "{state}");
    let windows = lines().find_map(|(label, said)| (label == format!("state {state}")).then_some(said)).unwrap();
    let ours = format!("thread UI 0x{:X}; thread locale 0x{:X};", p.k32("GetThreadUILanguage", &[]), p.k32("GetThreadLocale", &[]));
    assert!(windows.starts_with(&ours), "{state}: {windows}, ours {ours}");
}

/// The file at `path` as a module: its image, in the list of modules.
fn module(p: &mut Proc, path: &str) -> u64 {
    let text = p.text(path);
    let (handle, error) = p.call("kernel32.dll", "LoadLibraryExA", &[text, 0, 0x20]);
    assert_ne!(handle, 0, "{path}: {error}");
    let bytes = ::std::fs::read(crate::win32::crt::drive_root().join(path[3..].replace('\\', "/"))).unwrap();
    let pe = u32::from_le_bytes(bytes[0x3C..0x40].try_into().unwrap()) as usize;
    let size = u32::from_le_bytes(bytes[pe + 80..pe + 84].try_into().unwrap());
    let base = (handle & !3) as u32;
    let name = path.rsplit('\\').next().unwrap().to_string();
    p.ctx.modules.borrow_mut().push(crate::win32::LoadedModule { name, image_base: base, size, path: path.as_bytes().to_vec(), ..Default::default() });
    u64::from(base)
}

// ── What the probe prints ────────────────────────────────────────────

fn text_at(p: &mut Proc) -> String {
    String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(&mut p.m, u64::from(BUFFER)))
}

/// The probe's `own`: one of its texts, or "other".
fn own(text: &str) -> String {
    let text = text.trim_end_matches(['\r', '\n']);
    if ["en", "pl", "de", "nn", "two"].contains(&text) { text.to_string() } else { "other".to_string() }
}

/// A call that gives a handle, or "errN".
fn handle(p: &mut Proc, dll: &str, name: &str, args: &[u64]) -> Result<u64, String> {
    match p.call(dll, name, args) {
        (0, error) => Err(format!("err{error}")),
        (handle, _) => Ok(handle),
    }
}

/// FormatMessage of the message `key` ("1/0x415", "sys1/0x0") of `h`.
fn formatted(p: &mut Proc, h: u64, key: &str) -> String {
    let (system, rest) = key.strip_prefix("sys").map_or((0, key), |rest| (0x1000, rest));
    let (id, lang) = rest.split_once('/').unwrap();
    p.m.write_bytes(BUFFER, &[0; 64]).unwrap();
    // FORMAT_MESSAGE_FROM_HMODULE | FORMAT_MESSAGE_IGNORE_INSERTS.
    match p.call("kernel32.dll", "FormatMessageW", &[0x800 | 0x200 | system, h, id.parse().unwrap(), hex(lang), u64::from(BUFFER), 512, 0]) {
        (0, error) => format!("err{error}"),
        _ => own(&text_at(p)),
    }
}

/// What the probe prints after `key=` of the resource `id` of `h`; None
/// for what is not replayed.
fn used(p: &mut Proc, h: u64, key: &str, id: u64, windows: &str) -> Option<String> {
    let answer = |answer: Result<String, String>| Some(answer.unwrap_or_else(|error| error));
    if key.contains('/') {
        // (A message of the system in a language: see the file's start.)
        // (And a number the system has no message of: OTW, which has few
        // of the system's, gives "Error N." where Windows has
        // ERROR_MR_MID_NOT_FOUND.)
        let skipped = key.starts_with("sys") && (key.starts_with("sys612574339/") || !key.ends_with("/0x0") && windows.starts_with("err151"));
        return (!skipped).then(|| formatted(p, h, key));
    }
    answer(match key {
        "find" => handle(p, "kernel32.dll", "FindResourceW", &[h, id, 10]).map(|found| {
            let size = p.k32("SizeofResource", &[h, found]) as usize;
            let at = p.k32("LoadResource", &[h, found]);
            String::from_utf8_lossy(&p.m.read_bytes(at as u32, size).unwrap()).into_owned()
        }),
        "string" => handle(p, "user32.dll", "LoadStringW", &[h, id, u64::from(BUFFER), 32]).map(|_| text_at(p)),
        "menu" => handle(p, "user32.dll", "LoadMenuW", &[h, id]).map(|menu| {
            // MF_BYPOSITION.
            p.call("user32.dll", "GetMenuStringW", &[menu, 0, u64::from(BUFFER), 32, 0x400]);
            format!("{}/0x{:X}", text_at(p), p.call("user32.dll", "GetMenuItemID", &[menu, 0]).0 as u32)
        }),
        "dialog" => handle(p, "user32.dll", "CreateDialogParamW", &[h, id, 0, DIALOG_PROC, 0]).map(|dialog| {
            p.call("user32.dll", "GetWindowTextW", &[dialog, u64::from(BUFFER), 32]);
            let caption = text_at(p);
            let control = [EN, PL, DE, NN].into_iter().map(V::mark).find(|&mark| p.call("user32.dll", "GetDlgItem", &[dialog, u64::from(mark)]).0 != 0).unwrap_or(0);
            p.call("user32.dll", "DestroyWindow", &[dialog]);
            format!("{caption}/0x{control:X}")
        }),
        "dialogbox" => {
            if !windows.starts_with("ret-1/") {
                return None;
            }
            let (ret, error) = p.call("user32.dll", "DialogBoxParamW", &[h, id, 0, DIALOG_PROC, 0]);
            Ok(format!("ret{}/err{error}", ret as u32 as i32))
        }
        "accel" => handle(p, "user32.dll", "LoadAcceleratorsW", &[h, id]).map(|table| {
            assert_eq!(p.call("user32.dll", "CopyAcceleratorTableW", &[table, u64::from(BUFFER), 1]).0, 1);
            format!("0x{:X}", u16::from_le_bytes(p.m.read_bytes(BUFFER + 4, 2).unwrap().try_into().unwrap()))
        }),
        "bitmap" | "image-bitmap" => {
            let loaded = if key == "bitmap" { handle(p, "user32.dll", "LoadBitmapW", &[h, id]) } else { handle(p, "user32.dll", "LoadImageW", &[h, id, 0, 0, 0, 0]) };
            loaded.map(|bitmap| {
                assert_ne!(p.call("gdi32.dll", "GetObjectW", &[bitmap, if p.wide { 32 } else { 24 }, u64::from(BUFFER)]).0, 0);
                p.m.read_u32(BUFFER + 4).unwrap().to_string()
            })
        }
        "icon" | "image-icon" => {
            let loaded = if key == "icon" { handle(p, "user32.dll", "LoadIconW", &[h, id]) } else { handle(p, "user32.dll", "LoadImageW", &[h, id, 1, 0, 0, 0]) };
            loaded.map(|icon| {
                let image = crate::win32::icon::icon_image(&p.ctx, icon as u32, 32).expect("the icon's image");
                format!("0x{:06X}", image.pixels[(16 * image.width + 16) as usize].expect("a pixel of the icon") & 0xFF_FFFF)
            })
        }
        "cursor" | "image-cursor" => {
            let loaded = if key == "cursor" { handle(p, "user32.dll", "LoadCursorW", &[h, id]) } else { handle(p, "user32.dll", "LoadImageW", &[h, id, 2, 0, 0, 0]) };
            loaded.map(|cursor| format!("hot{}", crate::win32::user::cursor_image(&p.ctx, cursor as u32).expect("the cursor's image").hot.0))
        }
        _ => panic!("{key}"),
    })
}

/// A kept line's parts (`key=value`), each answered left to right as the
/// probe asked; a part that is not replayed as Windows said it.
fn replayed(windows: &str, mut answer: impl FnMut(&str, &str) -> Option<String>) -> String {
    let parts: Vec<String> = windows
        .split(' ')
        .map(|part| {
            let (key, said) = part.split_once('=').unwrap();
            format!("{key}={}", answer(key, said).unwrap_or_else(|| said.to_string()))
        })
        .collect();
    parts.join(" ")
}

fn both(name: &str, mut test: impl FnMut(&mut Proc)) {
    for wide in [true, false] {
        let _drive = crate::win32::crt::TestDir::drive(&format!("{name}-{}", if wide { 64 } else { 32 }));
        let mut p = Proc::new(wide);
        p.m.guest = Some(guest);
        // The built-in window procedures and classes and a screen, for
        // the dialogs.
        let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
        p.ctx.procs = std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect());
        p.ctx.builtin = std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect());
        p.ctx.shared.borrow_mut().gui.screen = (1024, 768);
        crate::win32::user::ensure_builtin_classes(&p.ctx);
        test(&mut p);
        p.end();
    }
}

// ── The tests ────────────────────────────────────────────────────────

#[test]
fn every_loader_and_formatmessage_give_the_language_findresource_finds_as_on_windows() {
    both("resuse2483-use", |p| {
        let bits = if p.wide { 64 } else { 32 };
        let (mut state, mut folder, mut loaded): (&str, String, Vec<(&str, u64)>) = ("", String::new(), Vec::new());
        let mut counts = [0; 4];
        for (label, windows) in lines() {
            let parts: Vec<&str> = label.split(' ').collect();
            let &[kind, name, "module", of] = &parts[..] else { continue };
            let Some(which) = ["use", "msg", "sys", "missing"].iter().position(|known| *known == kind) else { continue };
            // (Each state has a fresh copy of every file, which stays
            // loaded, as in the probe.)
            if of != state {
                state = of;
                set_state(p, state);
                folder = format!("C:\\w\\s{}", counts[0]);
                files(p.wide, &folder);
                loaded.clear();
            }
            let h = match loaded.iter().find(|(known, _)| *known == name) {
                Some(&(_, h)) => h,
                None => {
                    let h = module(p, &format!("{folder}\\{name}.dll"));
                    loaded.push((name, h));
                    h
                }
            };
            let id = if kind == "missing" { 99 } else { 1 };
            let ours = replayed(windows, |key, said| used(p, h, key, id, said));
            assert_eq!(ours, windows, "{label}, {bits} bits");
            counts[which] += 1;
        }
        assert_eq!(counts, [24, 24, 6, 6], "the kept lines");
        set_state(p, "none");
    });
}

/// "file=N translation=0xL/1200 040904B0=…", or "size=0 errN".
fn version_seen(p: &mut Proc, path: &str, flags: Option<u64>) -> String {
    let name = WIDE + 0x800;
    p.m.write_bytes(name, &wide(path)).unwrap();
    let (name, block) = (u64::from(name), u64::from(LIST) + 0x1000);
    let (size, error) = match flags {
        None => p.call("version.dll", "GetFileVersionInfoSizeW", &[name, u64::from(WORD)]),
        Some(flags) => p.call("version.dll", "GetFileVersionInfoSizeExW", &[flags, name, u64::from(WORD)]),
    };
    if size == 0 {
        return format!("size=0 err{error}");
    }
    let got = match flags {
        None => p.call("version.dll", "GetFileVersionInfoW", &[name, 0, size, block]),
        Some(flags) => p.call("version.dll", "GetFileVersionInfoExW", &[flags, name, 0, size, block]),
    };
    assert_eq!(got.0, 1, "{path}: {got:?}");
    let query = |p: &mut Proc, what: &str| {
        p.m.write_bytes(WIDE, &wide(what)).unwrap();
        let (found, _) = p.call("version.dll", "VerQueryValueW", &[block, u64::from(WIDE), u64::from(WORD), u64::from(WORD) + 8]);
        (found != 0).then(|| p.word(WORD) as u32)
    };
    let fixed = query(p, "\\").unwrap();
    let mut seen = format!("file={}", p.m.read_u32(fixed + 8).unwrap() >> 16);
    let translation = query(p, "\\VarFileInfo\\Translation").unwrap();
    seen += &format!(" translation=0x{:X}/{}", p.m.read_u32(translation).unwrap() & 0xFFFF, p.m.read_u32(translation).unwrap() >> 16);
    for table in ["040904B0", "041504B0", "040704B0", "000004B0"] {
        let text = query(p, &format!("\\StringFileInfo\\{table}\\FileDescription")).map_or("none".to_string(), |at| String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(&mut p.m, u64::from(at))));
        seen += &format!(" {table}={text}");
    }
    seen
}

#[test]
fn a_files_version_is_the_threads_languages_and_its_satellites_as_on_windows() {
    both("resuse2483-version", |p| {
        files(p.wide, "C:\\w");
        let (mut state, mut seen) = ("", 0);
        for (label, windows) in lines() {
            let parts: Vec<&str> = label.splitn(5, ' ').collect();
            let &["ver", name, "module", of, how] = &parts[..] else { continue };
            if of != state {
                state = of;
                set_state(p, state);
            }
            let flags = how.strip_prefix("flags ").map(hex);
            assert_eq!(version_seen(p, &format!("C:\\w\\{name}.dll"), flags), windows, "{label}, {} bits", if p.wide { 64 } else { 32 });
            seen += 1;
        }
        assert_eq!(seen, 3 * (4 * 4 + 1), "the kept lines");
        // The flags 0 are FILE_VER_GET_NEUTRAL's, 3 the plain call's (the
        // probe printed them the same in every state).
        set_state(p, "locale-0x415");
        for (flags, as_flags) in [(0, Some(2)), (3, None)] {
            assert_eq!(version_seen(p, "C:\\w\\setb.dll", Some(flags)), version_seen(p, "C:\\w\\setb.dll", as_flags), "flags {flags}");
        }
        set_state(p, "none");
    });
}

#[test]
fn setthreadlocale_keeps_a_locale_per_thread_and_refuses_what_windows_refuses() {
    both("resuse2483-locale", |p| {
        let first = lines().find_map(|(label, said)| (label == "locale first").then_some(said)).unwrap();
        assert!(first.starts_with(&format!("thread 0x{:X} ", p.k32("GetThreadLocale", &[]))), "{first}");
        let mut seen = 0;
        for (label, windows) in lines() {
            let Some(lcid) = label.strip_prefix("locale set ") else { continue };
            // (The probe set 0x409 before each.)
            assert_eq!(p.k32("SetThreadLocale", &[0x409]), 1);
            let (ret, error) = p.call("kernel32.dll", "SetThreadLocale", &[hex(lcid)]);
            let ours = format!("ret {ret} err {error} thread 0x{:X} thread-ui 0x{:X}", p.k32("GetThreadLocale", &[]), p.k32("GetThreadUILanguage", &[]));
            assert_eq!(ours, windows, "{label}");
            seen += 1;
        }
        assert_eq!(seen, 17);
        // "this one set 0x415; a new one starts 0x409 sets 0x407 ret 1
        // has 0x407; this one after 0x415".
        let windows = lines().find_map(|(label, said)| (label == "locale other thread").then_some(said)).unwrap();
        p.k32("SetThreadLocale", &[0x415]);
        let own = p.m.thread;
        p.m.thread = own + 1;
        let starts = p.k32("GetThreadLocale", &[]);
        let ret = p.k32("SetThreadLocale", &[0x407]);
        let has = p.k32("GetThreadLocale", &[]);
        p.m.thread = own;
        let ours = format!("this one set 0x415; a new one starts 0x{starts:X} sets 0x407 ret {ret} has 0x{has:X}; this one after 0x{:X}", p.k32("GetThreadLocale", &[]));
        assert_eq!(ours, windows);
        p.k32("SetThreadLocale", &[0x409]);
    });
}
