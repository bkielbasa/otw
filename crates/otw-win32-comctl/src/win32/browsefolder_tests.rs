//! The measured testdata/shl2264-browse-windows.txt (#2264) replayed: the
//! dialog's controls, what its callback hears, what OK and Cancel give; a
//! 32-bit program and a 64-bit one with everything of its own above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::crt::TestDir;
use crate::win32::nt6::testing::{High, Sparse};

const MEASURED: &str = include_str!("testdata/shl2264-browse-windows.txt");
const DATA: u64 = 64;
/// Where a 64-bit program's things are.
const H: u64 = 0x2_F000_0000;
const SHELL32: &str = "SHELL32.dll";

/// What the callback does with BFFM_INITIALIZED, after it chose a path.
#[derive(Clone, Copy, PartialEq)]
enum Then {
    Nothing,
    Press(u32),
}

/// A program: its callback notes what it hears as the probe printed it.
struct Program {
    ctx: ApiContext,
    memory: Box<dyn GuestMemory>,
    base: u64,
    wide: bool,
    select: Option<String>,
    then: Then,
    /// What it answers BFFM_VALIDATEFAILED.
    stay: u64,
    heard: Vec<String>,
}

impl GuestMemory for Program {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes_at(va, len)
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes_at(va, bytes)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn has_host(&self) -> bool {
        true
    }
    fn call_guest_at(&mut self, function: u64, args: &[u64]) -> Option<u64> {
        if function != self.callback() {
            return None;
        }
        assert_eq!((args.len(), args[3]), (4, DATA));
        let ctx = self.ctx.clone();
        let (dialog, value) = (args[0] as u32, args[2]);
        match args[1] {
            BFFM_INITIALIZED => {
                assert_eq!(value, 0);
                let shown = shown(&ctx, dialog);
                self.heard.extend(shown);
                if let Some(path) = self.select.clone() {
                    self.select(dialog, &path);
                }
                if let Then::Press(id) = self.then {
                    assert!(command(&ctx, self, dialog, id, 0));
                }
            }
            BFFM_SELCHANGED => {
                let path = path_of(self, value);
                self.heard.push(format!("selchanged {path} ok {}", u8::from(enabled(&ctx, dialog, IDOK))));
            }
            BFFM_VALIDATEFAILEDA | BFFM_VALIDATEFAILEDW => {
                let typed = text_at(self, value, args[1] == BFFM_VALIDATEFAILEDW);
                self.heard.push(format!("validatefailed {} \"{}\"", args[1], String::from_utf16_lossy(&typed)));
                return Some(self.stay);
            }
            other => panic!("message {other}"),
        }
        Some(0)
    }
    fn call_guest_wide(&mut self, function: u32, args: &[u64]) -> Option<u64> {
        self.call_guest_at(function.into(), args)
    }
}

impl Program {
    fn callback(&self) -> u64 {
        self.base + 0x40_9000
    }

    /// `text` at `offset`, as an A or W function takes it.
    fn put(&mut self, offset: u64, text: &str, wide: bool) -> u64 {
        let at = self.base + 0x3_0000 + offset;
        write_text(self, at, &text.encode_utf16().collect::<Vec<_>>(), wide);
        at
    }

    /// BFFM_SETSELECTION as the program sends it, its pointer whole.
    fn select(&mut self, dialog: u32, path: &str) {
        let (wide, ctx) = (self.wide, self.ctx.clone());
        let at = self.put(0x2000, path, wide);
        let setting = if wide { BFFM_SETSELECTIONW } else { BFFM_SETSELECTIONA };
        assert_eq!(message(&ctx, self, dialog, setting, 1, at), Some(0));
    }

    fn state(&self, flags: u32) -> State {
        State { wide: self.wide, flags, callback: self.callback(), data: DATA, ..State::default() }
    }

    fn open(&mut self, flags: u32, root: Place) -> u32 {
        let (ctx, state) = (self.ctx.clone(), self.state(flags));
        open(&ctx, self, 0, state, root, &"a title".encode_utf16().collect::<Vec<_>>()).unwrap()
    }

    fn press(&mut self, dialog: u32, id: u32) {
        let ctx = self.ctx.clone();
        assert!(command(&ctx, self, dialog, id, 0));
    }

    /// The path and name the dialog ended with, None while it is open.
    fn end(&mut self, dialog: u32) -> Option<Option<(Option<String>, String)>> {
        let ctx = self.ctx.clone();
        let result = ctx.shared.borrow().gui.window(dialog)?.dlg_result?;
        let chosen = close(&ctx, self, dialog, 0, result);
        assert!(!is_dialog(&ctx, dialog) && !user::is_window(&ctx, dialog));
        Some(chosen.map(|(place, name, _)| (place.path().map(str::to_string), name)))
    }

    fn type_name(&mut self, dialog: u32, name: &str) {
        let ctx = self.ctx.clone();
        let edit = item(&ctx, dialog, NAME);
        set_text(&ctx, self, edit, &name.encode_utf16().collect::<Vec<_>>());
    }
}

fn programs(wide: bool) -> [Program; 2] {
    [false, true].map(|x64| {
        let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
        let ctx = ApiContext {
            procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
            builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
            ..ApiContext::default()
        };
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = x64;
            shared.gui.screen = (1024, 768);
        }
        let memory: Box<dyn GuestMemory> = if x64 { Box::new(High::new()) } else { Box::new(Sparse::new(4)) };
        Program { ctx, memory, base: if x64 { H } else { 0 }, wide, select: None, then: Then::Nothing, stay: 0, heard: Vec::new() }
    })
}

/// The probe's folder on a drive C: of the test's own.
fn drive(name: &str) -> TestDir {
    let drive = TestDir::drive(name);
    std::fs::create_dir_all(drive.join("r64/sub/deep")).unwrap();
    std::fs::write(drive.join("r64/file.txt"), b"x").unwrap();
    drive
}

fn work() -> Place {
    Place::Path("C:\\r64".into())
}

fn enabled(ctx: &ApiContext, dialog: u32, id: u32) -> bool {
    ctx.shared.borrow().gui.window(item(ctx, dialog, id)).is_some_and(|w| !w.disabled)
}

fn path_of(memory: &mut dyn GuestMemory, list: u64) -> String {
    match Place::of_list(memory, list) {
        Some(Place::Path(path)) => format!("\"{path}\""),
        _ => "no path".into(),
    }
}

/// The dialog and its controls as the file has them. (A scroll bar of the
/// tree's comes and goes with its items; the tree of the new style without
/// the border that stands for the window around it.)
fn shown(ctx: &ApiContext, dialog: u32) -> Vec<String> {
    const WS_BORDER: u32 = 0x0080_0000;
    let flags = with_state(ctx, dialog, |state| state.flags).unwrap();
    let shared = ctx.shared.borrow();
    let window = shared.gui.window(dialog).unwrap();
    let (l, t, r, b) = user::frame_metrics(&shared.gui).nc_insets_for(window.style, window.ex_style, false);
    let mut lines = vec![format!("initialized client {}x{} style {:X}", window.width - l - r, window.height - t - b, window.style)];
    for (id, ..) in controls_of(flags) {
        let control = shared.gui.windows.iter().find(|w| w.parent == dialog && w.id == id).unwrap();
        let mut style = control.style & !(DISABLED | VISIBLE);
        if control.disabled {
            style |= DISABLED;
        }
        if control.visible {
            style |= VISIBLE;
        }
        let edge = i32::from(id == NEW_STYLE_TREE);
        if id == NEW_STYLE_TREE {
            assert_ne!(style & WS_BORDER, 0);
            style &= !WS_BORDER;
        }
        let place = (control.x + edge, control.y + edge, control.width - 2 * edge, control.height - 2 * edge);
        lines.push(format!("{id} {} {:X} {},{} {}x{}", control.class, style & !0x0020_0000, place.0, place.1, place.2, place.3));
    }
    lines
}

/// The file's cases: the first line's words, the lines below it, a
/// selection told a second time left out (#2264: OTW tells it once).
fn cases() -> Vec<(Vec<&'static str>, Vec<String>)> {
    let mut cases: Vec<(Vec<&str>, Vec<String>)> = Vec::new();
    let mut last = "";
    for line in MEASURED.lines().filter(|line| !line.starts_with('#')) {
        let Some(told) = line.strip_prefix("  ") else {
            cases.push((line.split(' ').collect(), Vec::new()));
            last = "";
            continue;
        };
        if told.starts_with("selchanged") {
            if told == last {
                continue;
            }
            last = told;
        }
        cases.last_mut().unwrap().1.push(told.replace("SysTreeView32 502", "SysTreeView32 500"));
    }
    assert_eq!(cases.len(), 11);
    cases
}

#[test]
fn every_measured_dialog_is_made_and_tells_its_callback_as_on_windows() {
    let _drive = drive("browse2264");
    for (asked, mut expected) in cases() {
        let gives = expected.pop().unwrap();
        let [_, kind, _, flags, _, root, _, select, _, end] = asked[..] else { panic!("{asked:?}") };
        for mut p in programs(kind == "W") {
            p.select = select.strip_prefix('"').map(|path| path.trim_end_matches('"').to_string());
            p.stay = 1;
            let dialog = p.open(u32::from_str_radix(flags, 16).unwrap(), if root == "work" { work() } else { Place::Desktop });
            let ctx = p.ctx.clone();
            match end {
                "3" => {
                    p.type_name(dialog, "no such name");
                    p.press(dialog, IDOK);
                    assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result, None, "the callback keeps it");
                }
                "4" => {
                    message(&ctx, &mut p, dialog, BFFM_ENABLEOK, 0, 0);
                    p.heard.push(format!("ok enabled {}", u8::from(enabled(&ctx, dialog, IDOK))));
                    p.press(dialog, IDOK);
                    assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result, None, "OK does nothing");
                }
                _ => {}
            }
            p.press(dialog, if end == "1" { IDOK } else { IDCANCEL });
            let chosen = p.end(dialog).unwrap();
            assert_eq!(p.heard, expected, "{asked:?} {}", p.ptr_size());
            match chosen {
                Some((Some(path), name)) => assert!(gives.starts_with(&format!("gives \"{path}\" display \"{name}\" ")), "{asked:?}: {path} {name}"),
                other => assert!(other.is_none() && gives.starts_with("gives NULL"), "{asked:?}: {other:?}"),
            }
        }
    }
}

/// The function itself, all three names in both kinds of program: the item
/// list, pszDisplayName and iImage, as `gives` has them.
#[test]
fn the_function_gives_the_item_list_the_name_and_the_icon() {
    let _drive = drive("browse2264-call");
    for name in ["SHBrowseForFolder", "SHBrowseForFolderA", "SHBrowseForFolderW"] {
        let wide = name.ends_with('W');
        for (flags, press) in [(0x1, IDOK), (0x1, IDCANCEL), (0x41, IDOK), (0x41, IDCANCEL)] {
            for mut p in programs(wide) {
                p.select = Some("C:\\r64\\sub".into());
                p.then = Then::Press(press);
                let ctx = p.ctx.clone();
                let title = p.put(0, "a title", wide);
                let display = p.put(0x1000, "kept", wide);
                let at = p.base + 0x3_4000;
                let info = View::new_at(&p, &BROWSEINFO, at);
                let callback = p.callback();
                p.write_bytes_at(at, &[0; 64]).unwrap();
                info.set(&mut p, 4, flags);
                for (field, value) in [(2, display), (3, title), (5, callback), (6, DATA)] {
                    info.set_wide(&mut p, field, value);
                }
                info.set(&mut p, 7, u32::MAX);
                let import = ImportName::ByName(name.into());
                let list = if p.ptr_size() == 8 {
                    let args = Args::new(vec![at], true);
                    crate::win32::x64::call(&ctx, &mut p, SHELL32, &import, &args, 0).unwrap().value
                } else {
                    assert_eq!(SystemCalls::arg_count(&ctx, SHELL32, &import), Some(1));
                    SystemCalls::call(&ctx, &mut p, SHELL32, &import, &Args::narrow(&[at as u32]), 0).unwrap().value
                };
                let shown = String::from_utf16_lossy(&text_at(&mut p, display, wide));
                let image = info.get32(&mut p, 7);
                if press == IDOK {
                    assert_eq!((path_of(&mut p, list.into()).as_str(), shown.as_str()), ("\"C:\\r64\\sub\"", "sub"), "{name}");
                    assert_eq!(image == u32::MAX, flags & BIF_NEWDIALOGSTYLE != 0, "{name} {flags:x}: iImage {image:x}");
                } else {
                    assert_eq!((list, shown.as_str(), image), (0, "kept", u32::MAX), "{name}");
                }
                assert!(ctx.shared.borrow().gui.windows.is_empty(), "nothing is left");
            }
        }
    }
}

#[test]
fn nothing_is_asked_without_a_browseinfo() {
    for mut p in programs(true) {
        let ctx = p.ctx.clone();
        assert_eq!(call(&ctx, &mut p, "SHBrowseForFolderW", &[0]), Some(0));
        assert_eq!(call(&ctx, &mut p, "SHBrowseForFolderEx", &[0]), None);
    }
}

/// BFFM_SETSTATUSTEXT in both kinds of text, BFFM_SETOKTEXT, which is
/// always wide, and BFFM_ENABLEOK.
#[test]
fn the_dialogs_texts_and_ok_are_changed_by_its_messages() {
    let _drive = drive("browse2264-texts");
    for mut p in programs(false) {
        let dialog = p.open(BIF_STATUSTEXT, work());
        let ctx = p.ctx.clone();
        let text = |id: u32| ctx.shared.borrow().gui.window(item(&ctx, dialog, id)).unwrap().title.clone();
        assert_eq!((text(TITLE).as_str(), text(IDOK).as_str()), ("a title", "OK"));
        for (setting, id, wide, new) in [(BFFM_SETSTATUSTEXTA, STATUS, false, "status a"), (BFFM_SETSTATUSTEXTW, STATUS, true, "status w"), (BFFM_SETOKTEXT, IDOK, true, "r64 ok")] {
            let at = p.put(0, new, wide);
            assert_eq!(message(&ctx, &mut p, dialog, setting, 0, at), Some(0));
            assert_eq!(text(id), new);
        }
        for on in [0, 1] {
            message(&ctx, &mut p, dialog, BFFM_ENABLEOK, 0, on);
            assert_eq!(enabled(&ctx, dialog, IDOK), on == 1);
        }
        assert_eq!(message(&ctx, &mut p, dialog, 0x0400, 0, 0), None, "another message");
        assert_eq!(message(&ctx, &mut p, dialog + 1, BFFM_ENABLEOK, 0, 0), None, "another window");
        assert!(!command(&ctx, &mut p, dialog + 1, IDOK, 0));
    }
}

/// The tree below its root: This PC and the drives, folders in Explorer's
/// order, each filled when it is expanded; files only when asked for.
#[test]
fn the_tree_is_filled_as_it_is_expanded() {
    let drive = drive("browse2264-tree");
    std::fs::create_dir_all(drive.join("r64/Folder 10")).unwrap();
    std::fs::create_dir_all(drive.join("r64/folder 9")).unwrap();
    for mut p in programs(true) {
        let ctx = p.ctx.clone();
        let names = |dialog: u32, of: u32| {
            with_state(&ctx, dialog, |state| {
                let children = state.nodes[&of].children.iter();
                children.map(|child| state.nodes[child].name.clone()).collect::<Vec<_>>()
            })
            .unwrap()
        };
        let folders = below(&ctx, &work(), false);
        assert_eq!(folders.len(), 3, "folders only: {folders:?}");
        assert_eq!(below(&ctx, &work(), true).last(), Some(&Place::Path("C:\\r64\\file.txt".into())), "files after them");
        let dialog = p.open(0, work());
        let root = with_state(&ctx, dialog, |state| state.root).unwrap();
        let shown = names(dialog, root);
        assert_eq!(shown.len(), 3);
        let sub = with_state(&ctx, dialog, |state| state.nodes[&root].children[2]).unwrap();
        assert_eq!((shown[2].as_str(), names(dialog, sub).len()), ("sub", 0), "not yet");
        user::send(&ctx, &mut p, tree_of(&ctx, dialog), TVM_EXPAND, 2, sub);
        assert_eq!(names(dialog, sub), ["deep"], "TVN_ITEMEXPANDING fills it");
        let dialog = p.open(0, Place::Desktop);
        let root = with_state(&ctx, dialog, |state| state.root).unwrap();
        assert_eq!(names(dialog, root)[0], "This PC");
        // An item list chooses too, and BFFM_SETEXPANDED only expands.
        let list = shellfolder::alloc_list(&ctx, &mut p, &Place::Path("C:\\r64\\sub".into()).list());
        let selected = |dialog: u32| with_state(&ctx, dialog, |state| state.nodes[&state.selected].place.clone()).unwrap();
        assert_eq!(message(&ctx, &mut p, dialog, BFFM_SETEXPANDED, 0, list.into()), Some(0));
        assert_eq!(selected(dialog), Place::Desktop);
        assert_eq!(message(&ctx, &mut p, dialog, BFFM_SETSELECTIONW, 0, list.into()), Some(0));
        assert_eq!(selected(dialog), Place::Path("C:\\r64\\sub".into()));
        let computer = shellfolder::alloc_list(&ctx, &mut p, &Place::Computer.list());
        message(&ctx, &mut p, dialog, BFFM_SETSELECTIONW, 0, computer.into());
        assert_eq!(selected(dialog), Place::Computer);
        p.press(dialog, IDOK);
        assert_eq!(p.end(dialog), Some(Some((None, "This PC".into()))));
    }
}

/// Make New Folder: one in the folder chosen, chosen in its turn.
#[test]
fn a_new_folder_is_made_and_chosen() {
    for wide in [false, true] {
        let drive = drive("browse2264-new");
        for (n, mut p) in programs(wide).into_iter().enumerate() {
            std::fs::create_dir_all(drive.join(format!("r64/{n}"))).unwrap();
            let folder = format!("C:\\r64\\{n}");
            let dialog = p.open(BIF_NEWDIALOGSTYLE, Place::Path(folder.clone()));
            p.press(dialog, NEW_FOLDER);
            assert!(drive.join(format!("r64/{n}/New folder")).is_dir());
            p.select(dialog, &folder);
            p.press(dialog, NEW_FOLDER);
            assert!(drive.join(format!("r64/{n}/New folder (2)")).is_dir());
            p.press(dialog, IDOK);
            assert_eq!(p.end(dialog), Some(Some((Some(format!("{folder}\\New folder (2)")), "New folder (2)".into()))));
        }
    }
}

/// BIF_EDITBOX: the name typed goes before the item chosen; one that is
/// nothing gives the item, or with BIF_VALIDATE what the callback says.
#[test]
fn a_typed_name_is_a_folder_below_the_one_chosen_or_a_whole_path() {
    let _drive = drive("browse2264-typed");
    let sub = Some((Some("C:\\r64\\sub".to_string()), "sub".to_string()));
    let itself = Some((Some("C:\\r64".to_string()), "r64".to_string()));
    for (flags, typed, expected) in [
        (BIF_EDITBOX, "sub", &sub),
        (BIF_EDITBOX, "C:\\r64\\sub", &sub),
        (BIF_EDITBOX, "", &itself),
        (BIF_EDITBOX, "none", &itself),
        (BIF_EDITBOX, "file.txt", &itself),
        (BIF_EDITBOX | BIF_VALIDATE, "sub", &sub),
        (BIF_EDITBOX | BIF_VALIDATE, "none", &None),
        (BIF_EDITBOX | BIF_NEWDIALOGSTYLE, "sub", &sub),
    ] {
        for mut p in programs(true) {
            p.select = Some("C:\\r64".into());
            let dialog = p.open(flags, work());
            p.type_name(dialog, typed);
            p.press(dialog, IDOK);
            assert_eq!(p.end(dialog).as_ref(), Some(expected), "{flags:x} {typed}");
            assert_eq!(p.heard.iter().filter(|line| line.starts_with("validatefailed")).count(), usize::from(expected.is_none()));
        }
    }
}
