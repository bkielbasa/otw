//! GetOpenFileNameA/W and GetSaveFileNameA/W of a 64-bit program whose
//! OPENFILENAME, strings and buffers are above 4 GiB and whose hook is a
//! function above 4 GiB (#2143): the structure read in its 152-byte
//! layout at its whole address, the strings read and the choice written
//! where they are, the hook called through a thunk with the
//! OPENFILENAME whole (WM_INITDIALOG, OFNOTIFY.lpOFN, FILEOKSTRING), and
//! nothing written in the low 64 KiB, where the cut addresses would be.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::GuestMemoryAt;

const OFN: u64 = 0x8_0000_1000;
const STRINGS: u64 = 0x8_0000_4000;
const FILE: u64 = 0x8_0001_0000;
const TITLE: u64 = 0x8_0001_2000;
const CUSTOM: u64 = 0x8_0001_3000;
const BUFFER: u64 = 0x8_0002_0000;
/// The program's hook: code above 4 GiB (a 64-bit EXE's).
const HOOK: u64 = 0x1_4000_1230;
const CUST_DATA: u64 = 0x8_1234_5678;

/// A hook procedure of the test's: (hwnd, message, wParam, lParam), its
/// answer.
type Hook = Box<dyn FnMut(&mut Memory, [u64; 4]) -> u64>;

/// A 64-bit process's memory anywhere, made as it is written; a call of
/// the hook's thunk goes to `hook`.
struct Memory {
    bytes: std::collections::BTreeMap<u64, u8>,
    thunk: u32,
    hook: Option<Hook>,
    next_region: u32,
}

impl Memory {
    fn new() -> Self {
        Memory { bytes: Default::default(), thunk: 0, hook: None, next_region: 0x3000_0000 }
    }
}

impl GuestMemory for Memory {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.read_bytes_at(u64::from(va), len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.write_bytes_at(u64::from(va), bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u64).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va + i as u64, b);
        }
        Some(())
    }
    fn map_region(&mut self, _preferred: u32, size: u32) -> Option<u32> {
        let at = self.next_region;
        self.next_region += (size + 0xFFFF) & !0xFFFF;
        Some(at)
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        if func != self.thunk || args.len() < 4 {
            return None;
        }
        let mut hook = self.hook.take()?;
        let answer = hook(self, [args[0], args[1], args[2], args[3]]);
        self.hook = Some(hook);
        Some(answer)
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.call_guest_wide(u32::try_from(func).ok()?, args)
    }
}

/// The built-in window procedures and classes, a screen, a 64-bit
/// process, and drive C: a folder of the test's own with C:\Dokumenty's
/// a.txt and b.txt.
fn context() -> (ApiContext, crate::win32::crt::TestDir) {
    let drive = crate::win32::crt::TestDir::drive("filedlg_high");
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    ctx.shared.borrow_mut().current_dir = b"C:\\".to_vec();
    ctx.shared.borrow_mut().x64 = true;
    std::fs::create_dir_all(drive.join("Dokumenty")).unwrap();
    for name in ["a.txt", "b.txt"] {
        std::fs::write(drive.join("Dokumenty").join(name), b"x").unwrap();
    }
    (ctx, drive)
}

fn call(ctx: &ApiContext, m: &mut Memory, dll: &str, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn low_half_untouched(m: &Memory) {
    let written: Vec<u64> = m.bytes.range(..0x1_0000).map(|(&a, _)| a).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// Text in the caller's form: UTF-16 or the code page, NUL-ended.
fn encoded(text: &str, wide: bool) -> Vec<u8> {
    if wide {
        text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    } else {
        [unicode::string_to_ansi(text), vec![0]].concat()
    }
}

/// An OPENFILENAME(A or W) at OFN, all its strings and buffers above
/// 4 GiB: a filter of text files and all files, the first type, a
/// custom filter's buffer, lpstrFile (260) and lpstrFileTitle (64),
/// C:\Dokumenty as lpstrInitialDir, a title, "txt" as lpstrDefExt,
/// lCustData above 4 GiB, `flags`.
fn ofn(m: &mut Memory, wide: bool, flags: u32) -> View {
    let view = View::new_at(m, &OPENFILENAME, OFN);
    let size = OPENFILENAME.size(true);
    assert_eq!(size, 152);
    m.write_bytes_at(OFN, &vec![0; size as usize]);
    view.set(m, 0, size);
    let mut at = STRINGS;
    let mut put = |m: &mut Memory, bytes: Vec<u8>| {
        let va = at;
        m.write_bytes_at(va, &bytes);
        at += bytes.len() as u64 + 16;
        va
    };
    let filter: Vec<u8> = ["Text", "*.txt", "All", "*.*", ""].iter().flat_map(|t| encoded(t, wide)).collect();
    let filter = put(m, filter);
    view.set_wide(m, 3, filter);
    m.write_bytes_at(CUSTOM, &[encoded("Mine", wide), encoded("*.log", wide)].concat());
    view.set_wide(m, 4, CUSTOM);
    view.set(m, 5, 64);
    view.set(m, 6, 1);
    m.write_bytes_at(FILE, &encoded("", wide));
    view.set_wide(m, 7, FILE);
    view.set(m, 8, 260);
    view.set_wide(m, 9, TITLE);
    view.set(m, 10, 64);
    let folder = put(m, encoded("C:\\Dokumenty", wide));
    view.set_wide(m, 11, folder);
    let title = put(m, encoded("Pick", wide));
    view.set_wide(m, 12, title);
    view.set(m, 13, flags);
    let ext = put(m, encoded("txt", wide));
    view.set_wide(m, 16, ext);
    view.set_wide(m, 17, CUST_DATA);
    view
}

/// Keys the keyboard gives: each character a unit, `\n` Enter, `\x1b`
/// Escape; a script step keeps the dialog waiting for them.
fn keys(ctx: &ApiContext, text: &str) {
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

fn wide_text(m: &mut Memory, va: u64) -> String {
    String::from_utf16_lossy(&unicode::read_wstr_at(m, va))
}

/// GetOpenFileNameW and GetSaveFileNameA of a 64-bit program, its
/// OPENFILENAME at 0x8_0000_1000: lpstrInitialDir's folder listed,
/// lpstrDefExt added, the path, the title, the offsets, nFilterIndex and
/// the custom filter's patterns written where they are (they were read
/// and written at the low halves: the dialog saw no folder nor filter,
/// and the path landed in the low 64 KiB).
#[test]
fn a_chosen_file_is_written_into_an_openfilename_above_4_gib() {
    for (name, wide) in [("GetOpenFileNameW", true), ("GetSaveFileNameA", false)] {
        let (ctx, _drive) = context();
        let mut m = Memory::new();
        let view = ofn(&mut m, wide, OFN_EXPLORER | OFN_HIDEREADONLY);
        keys(&ctx, "a\n");
        assert_eq!(call(&ctx, &mut m, "COMDLG32.dll", name, &[OFN]), 1, "{name}");
        let (path, title) = if wide {
            (wide_text(&mut m, FILE), wide_text(&mut m, TITLE))
        } else {
            (String::from_utf8(read_cstr_at(&mut m, FILE)).unwrap(), String::from_utf8(read_cstr_at(&mut m, TITLE)).unwrap())
        };
        assert_eq!((path.as_str(), title.as_str()), ("C:\\Dokumenty\\a.txt", "a.txt"), "{name}");
        assert_eq!((view.get32(&mut m, 14), view.get32(&mut m, 15)), (13, 15), "nFileOffset, nFileExtension");
        // lpstrFilter's first type in effect (the custom filter is type
        // 0): its patterns follow "Mine".
        assert_eq!(view.get32(&mut m, 6), 1);
        assert_eq!(read_strings_at(&mut m, CUSTOM, wide, 4), ["Mine", "*.txt"], "{name}");
        assert_eq!(call(&ctx, &mut m, "COMDLG32.dll", "CommDlgExtendedError", &[]), 0);
        low_half_untouched(&m);
    }
}

/// Cancelled (Escape): FALSE, CommDlgExtendedError 0, lpstrFile as it
/// was; too small an lpstrFile above 4 GiB gets the size it needs in its
/// first two bytes there (FNERR_BUFFERTOOSMALL).
#[test]
fn a_cancelled_or_too_small_dialog_above_4_gib_leaves_the_low_half_alone() {
    for (name, wide) in [("GetSaveFileNameW", true), ("GetOpenFileNameA", false)] {
        let (ctx, _drive) = context();
        let mut m = Memory::new();
        let view = ofn(&mut m, wide, OFN_EXPLORER | OFN_HIDEREADONLY);
        m.write_bytes_at(FILE, &encoded("x", wide));
        keys(&ctx, "\x1b");
        assert_eq!(call(&ctx, &mut m, "COMDLG32.dll", name, &[OFN]), 0, "{name}");
        assert_eq!(call(&ctx, &mut m, "COMDLG32.dll", "CommDlgExtendedError", &[]), 0);
        assert_eq!(read_text_at(&mut m, FILE, wide), "x", "{name}");

        view.set(&mut m, 8, 8);
        keys(&ctx, "b\n");
        assert_eq!(call(&ctx, &mut m, "COMDLG32.dll", name, &[OFN]), 0, "{name}");
        assert_eq!(call(&ctx, &mut m, "COMDLG32.dll", "CommDlgExtendedError", &[]), u64::from(FNERR_BUFFERTOOSMALL));
        // "C:\Dokumenty\b.txt" and its NUL.
        assert_eq!(m.read_bytes_at(FILE, 2).unwrap(), [19, 0], "{name}");
        low_half_untouched(&m);
    }
}

/// An Explorer-style hook above 4 GiB (OFN_ENABLEHOOK): called through a
/// thunk; WM_INITDIALOG's lParam and each OFNOTIFY's lpOFN the
/// OPENFILENAME whole (its lCustData read there); its SendMessageW of
/// CDM_SETCONTROLTEXT and CDM_GETFILEPATH with a buffer above 4 GiB
/// read and written there; CDN_FILEOK refused once, then the name the
/// hook set is the one chosen, FILEOKSTRING's lParam the OPENFILENAME.
#[test]
fn an_explorer_hook_above_4_gib_gets_the_openfilename_whole_and_sets_the_name() {
    let (ctx, _drive) = context();
    let mut m = Memory::new();
    let view = ofn(&mut m, true, OFN_EXPLORER | OFN_ENABLEHOOK | OFN_HIDEREADONLY);
    view.set_wide(&mut m, 18, HOOK);
    m.thunk = crate::win32::x64::code(&ctx, &mut m, HOOK);
    assert!(m.thunk != 0 && m.thunk != HOOK as u32, "a thunk of its own");
    let file_ok = user::register_message(&ctx, FILEOKSTRING);
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    {
        let (ctx, seen) = (ctx.clone(), seen.clone());
        let refused = std::rc::Rc::new(std::cell::Cell::new(false));
        m.hook = Some(Box::new(move |m: &mut Memory, [hwnd, msg, _wparam, lparam]| {
            let hwnd = hwnd as u32;
            let msg = msg as u32;
            let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
            let user32 = |m: &mut Memory, msg: u32, wparam: u32, buffer: u64| {
                call(&ctx, m, "USER32.dll", "SendMessageW", &[u64::from(parent), u64::from(msg), u64::from(wparam), buffer])
            };
            if msg == user::WM_INITDIALOG {
                let data = View::new_at(m, &OPENFILENAME, lparam).get(m, 17);
                seen.borrow_mut().push(format!("init {lparam:#x} {data:#x}"));
            } else if msg == file_ok {
                seen.borrow_mut().push(format!("fileok-string {lparam:#x}"));
            } else if msg == WM_NOTIFY {
                let code = m.read_u32_at(lparam + 16).unwrap();
                let lp_ofn = m.read_u64_at(lparam + 24).unwrap();
                if code == CDN_INITDONE {
                    seen.borrow_mut().push(format!("initdone {lp_ofn:#x}"));
                    m.write_bytes_at(BUFFER, &encoded("b.txt", true));
                    user32(m, CDM_SETCONTROLTEXT, FILE_EDIT_ID, BUFFER);
                }
                if code == CDN_FILEOK {
                    let size = user32(m, CDM_GETFILEPATH, 260, BUFFER + 0x1000);
                    seen.borrow_mut().push(format!("fileok {lp_ofn:#x} {} {size}", wide_text(m, BUFFER + 0x1000)));
                    if !refused.replace(true) {
                        controls::set_msg_result(&ctx, hwnd, 1);
                        return 1;
                    }
                }
            }
            0
        }));
    }
    // Enter: refused; Enter again: taken.
    keys(&ctx, "\n\n");
    assert_eq!(call(&ctx, &mut m, "COMDLG32.dll", "GetOpenFileNameW", &[OFN]), 1);
    assert_eq!(
        *seen.borrow(),
        [
            "init 0x800001000 0x812345678",
            "initdone 0x800001000",
            "fileok 0x800001000 C:\\Dokumenty\\b.txt 19",
            "fileok 0x800001000 C:\\Dokumenty\\b.txt 19",
            "fileok-string 0x800001000",
        ]
    );
    assert_eq!(wide_text(&mut m, FILE), "C:\\Dokumenty\\b.txt");
    low_half_untouched(&m);
}

/// An old-style hook above 4 GiB (OFN_ENABLEHOOK without OFN_EXPLORER):
/// the dialog's own procedure, through a thunk; WM_INITDIALOG's and
/// FILEOKSTRING's lParam the OPENFILENAME whole; FILEOKSTRING refused
/// once (the dialog stays), then the name typed is taken.
#[test]
fn an_old_style_hook_above_4_gib_gets_the_openfilename_whole() {
    let (ctx, _drive) = context();
    let mut m = Memory::new();
    let view = ofn(&mut m, false, OFN_ENABLEHOOK | OFN_HIDEREADONLY);
    view.set_wide(&mut m, 18, HOOK);
    m.thunk = crate::win32::x64::code(&ctx, &mut m, HOOK);
    let file_ok = user::register_message(&ctx, FILEOKSTRING);
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    {
        let seen = seen.clone();
        let refused = std::rc::Rc::new(std::cell::Cell::new(false));
        m.hook = Some(Box::new(move |_m: &mut Memory, [_hwnd, msg, _wparam, lparam]| {
            let msg = msg as u32;
            if msg == user::WM_INITDIALOG {
                seen.borrow_mut().push(format!("init {lparam:#x}"));
                return 1;
            }
            if msg == file_ok {
                seen.borrow_mut().push(format!("fileok {lparam:#x}"));
                return u64::from(!refused.replace(true));
            }
            0
        }));
    }
    keys(&ctx, "b\n\n");
    assert_eq!(call(&ctx, &mut m, "COMDLG32.dll", "GetSaveFileNameA", &[OFN]), 1);
    assert_eq!(*seen.borrow(), ["init 0x800001000", "fileok 0x800001000", "fileok 0x800001000"]);
    assert_eq!(read_cstr_at(&mut m, FILE), b"C:\\Dokumenty\\b.txt");
    low_half_untouched(&m);
}

/// OFN_ENABLETEMPLATEHANDLE with hInstance a DLGTEMPLATE the program
/// built in its memory above 4 GiB (#2161): the template is parsed
/// there, its dialog made inside the file dialog with its control
/// ("Podgląd", id 0x480), and the hook gets that dialog's WM_INITDIALOG
/// with the OPENFILENAME whole (the template was parsed at its low half,
/// an empty one).
#[test]
fn a_template_handle_above_4_gib_is_the_dialog_inside_the_file_dialog() {
    const TEMPLATE: u64 = 0x8_0003_0000;
    let (ctx, _drive) = context();
    let mut m = Memory::new();
    let view = ofn(&mut m, true, OFN_EXPLORER | OFN_ENABLETEMPLATEHANDLE | OFN_ENABLEHOOK | OFN_HIDEREADONLY);
    // A DLGTEMPLATE: WS_CHILD | DS_CONTROL | DS_3DLOOK, 100 x 40, a
    // static at (5, 5).
    let mut t = Vec::new();
    let words = |t: &mut Vec<u8>, values: &[u16]| values.iter().for_each(|v| t.extend_from_slice(&v.to_le_bytes()));
    t.extend(0x4000_0404u32.to_le_bytes());
    t.extend(0u32.to_le_bytes());
    words(&mut t, &[1, 0, 0, 100, 40, 0, 0, 0]);
    t.extend(0x5000_0000u32.to_le_bytes());
    t.extend(0u32.to_le_bytes());
    words(&mut t, &[5, 5, 60, 8, 0x480, 0xFFFF, 0x0082]);
    t.extend(encoded("Podgląd", true));
    words(&mut t, &[0]);
    m.write_bytes_at(TEMPLATE, &t);
    view.set_wide(&mut m, 2, TEMPLATE);
    view.set_wide(&mut m, 18, HOOK);
    m.thunk = crate::win32::x64::code(&ctx, &mut m, HOOK);
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    {
        let (ctx, seen) = (ctx.clone(), seen.clone());
        m.hook = Some(Box::new(move |_m: &mut Memory, [hwnd, msg, _wparam, lparam]| {
            if msg as u32 == user::WM_INITDIALOG {
                let shared = ctx.shared.borrow();
                let controls: Vec<String> = shared.gui.windows.iter().filter(|w| w.parent == hwnd as u32).map(|w| format!("{} {:#x}", w.title, w.id)).collect();
                seen.borrow_mut().push(format!("init {lparam:#x} {controls:?}"));
            }
            0
        }));
    }
    keys(&ctx, "a\n");
    assert_eq!(call(&ctx, &mut m, "COMDLG32.dll", "GetOpenFileNameW", &[OFN]), 1);
    assert_eq!(*seen.borrow(), ["init 0x800001000 [\"Podgląd 0x480\"]"]);
    assert_eq!(wide_text(&mut m, FILE), "C:\\Dokumenty\\a.txt");
    low_half_untouched(&m);
}
