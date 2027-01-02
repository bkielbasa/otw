//! Tests of the common file dialogs (`filedlg`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

#[test]
fn names_join_their_folder_whole() {
    assert_eq!(join("C:\\", "a.txt"), "C:\\a.txt");
    assert_eq!(join("C:\\Users\\admin", "Zażółć 😀.txt"), "C:\\Users\\admin\\Zażółć 😀.txt");
    assert_eq!(join("C:\\Users\\admin", "..\\x"), "C:\\Users\\x");
    assert_eq!(join("C:\\Users", "..\\..\\.."), "C:\\");
    assert_eq!(join("C:\\Users", "\\WINDOWS"), "C:\\WINDOWS");
    assert_eq!(join("C:\\Users", "d:/x/./y"), "D:\\x\\y");
    assert_eq!(join("D:\\a", "b"), "D:\\a\\b");
}

#[test]
fn wildcards_match_without_case_and_beyond_ascii() {
    assert!(pattern_matches("*.txt", "Zażółć.TXT"));
    assert!(pattern_matches("*.*", "README"));
    assert!(pattern_matches("*", "a.b"));
    assert!(pattern_matches("Ż*.txt", "żółw.txt"));
    assert!(pattern_matches("a?c.*", "abc.d"));
    assert!(!pattern_matches("*.txt", "a.txt.bak"));
    assert!(!pattern_matches("*.bmp", "a.txt"));
}

#[test]
fn names_sort_with_their_letters_beside_the_base_letters() {
    let mut names = vec!["zwykły", "Ćma", "Dom", "cebula", "Łódź", "Lato", "ala", "Ąb"];
    names.sort_by_cached_key(|n| sort_key(n));
    assert_eq!(names, ["Ąb", "ala", "cebula", "Ćma", "Dom", "Lato", "Łódź", "zwykły"]);
}

#[test]
fn offsets_count_characters_of_the_callers_kind() {
    let units: Vec<u16> = "C:\\Zażółć 😀.txt".encode_utf16().collect();
    // The emoji is two units: the extension starts after it.
    assert_eq!(name_offsets(&units), (3, 13));
    // No extension: nFileExtension is 0, as Windows (and Wine) give it.
    assert_eq!(name_offsets(b"C:\\a\\name"), (5, 0));
    assert_eq!(name_offsets(b"C:\\a.d\\name"), (7, 0), "a dot in a folder is no extension");
}

/// File name's text as names: quoted ones each (several files), else
/// the whole text.
#[test]
fn quoted_names_are_several_files() {
    assert_eq!(typed_names("\"a b.txt\" \"Żaba.txt\""), ["a b.txt", "Żaba.txt"]);
    assert_eq!(typed_names("plain name.txt"), ["plain name.txt"]);
    assert_eq!(typed_names("\"one.txt\""), ["one.txt"]);
}

/// The extension a name typed without one gets (Wine's rules): the
/// type's first pattern's when lpstrDefExt is set at all, else
/// lpstrDefExt; a type of wildcards gives lpstrDefExt; nothing without
/// lpstrDefExt.
#[test]
fn a_name_without_an_extension_gets_the_types_or_lpstrdefexts() {
    let state = |patterns: &str, default: Option<&str>| State {
        filter: vec![("x".into(), patterns.into())],
        filter_index: 1,
        default_ext: default.map(str::to_string),
        ..State::default()
    };
    assert_eq!(extension_to_add(&state("*.abc;*.def", Some("txt"))).as_deref(), Some("abc"));
    assert_eq!(extension_to_add(&state("*.abc", Some(""))).as_deref(), Some("abc"), "an empty lpstrDefExt takes the type's");
    assert_eq!(extension_to_add(&state("*.*", Some("txt"))).as_deref(), Some("txt"));
    assert_eq!(extension_to_add(&state("*.a?c", Some("txt"))).as_deref(), Some("txt"));
    assert_eq!(extension_to_add(&state("*.*", Some(""))), None);
    assert_eq!(extension_to_add(&state("*.abc", None)), None, "no lpstrDefExt, no extension");
}

/// lpstrFile for several files: the folder, then the names, each
/// NUL-terminated, then another NUL (Explorer-style); or the folder
/// and the names separated by spaces (the old style). One file is its
/// path, with a second NUL when several could have been chosen.
#[test]
fn several_files_are_the_folder_and_their_names() {
    let several = Choice { paths: vec!["C:\\Dokumenty\\a.txt".into(), "C:\\Dokumenty\\Żaba.txt".into()], ..Choice::default() };
    assert_eq!(file_text(&several, OFN_ALLOWMULTISELECT | OFN_EXPLORER), "C:\\Dokumenty\0a.txt\0Żaba.txt\0\0");
    assert_eq!(file_text(&several, OFN_ALLOWMULTISELECT), "C:\\Dokumenty a.txt Żaba.txt\0");
    let root = Choice { paths: vec!["C:\\a.txt".into(), "C:\\b.txt".into()], ..Choice::default() };
    assert_eq!(file_text(&root, OFN_ALLOWMULTISELECT | OFN_EXPLORER), "C:\\\0a.txt\0b.txt\0\0", "a drive's root keeps its backslash");
    let one = Choice::one("C:\\a.txt", None);
    assert_eq!(file_text(&one, OFN_ALLOWMULTISELECT | OFN_EXPLORER), "C:\\a.txt\0\0");
    assert_eq!(file_text(&one, OFN_EXPLORER), "C:\\a.txt\0");
}

/// The Look in combo: the drive's root and the folders down to the
/// one shown, indented, that one current.
#[test]
fn look_in_shows_the_folders_down_to_the_current_one() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    let request = Request { wide: true, initial_dir: "C:\\Dokumenty\\Żółw".into(), ..Request::default() };
    let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
    let (entries, current) = look::entries(&ctx, dialog, "C:\\Dokumenty\\Żółw");
    assert_eq!(entries[current].1, "C:\\Dokumenty\\Żółw");
    // (Under the Desktop and This PC; the drive by the shell's name.)
    let c: Vec<(String, String)> = entries.into_iter().filter(|(_, p)| p.starts_with("C:\\D")).collect();
    assert_eq!(
        c,
        [
            ("         Dokumenty".to_string(), "C:\\Dokumenty".to_string()),
            ("            Żółw".into(), "C:\\Dokumenty\\Żółw".into())
        ]
    );
    let (entries, current_root) = look::entries(&ctx, dialog, "C:\\");
    assert_eq!(entries[current_root].1, "C:\\");
    assert_eq!(entries.len(), 5, "the root was there: {entries:?}");
}

/// What a hook procedure of the test's does (it stands for the
/// program's): told each call, its answer.
pub(super) type Hook = Box<dyn FnMut(&mut Memory, [u32; 4]) -> u32>;

/// A hook procedure's address, called through `Memory::call_guest_ex`.
pub(super) const HOOK: u32 = 0x5000_0000;

/// Memory anywhere, made as it is written, of a 32- or 64-bit process;
/// a call of HOOK goes to `hook`.
pub(super) struct Memory {
    bytes: std::collections::BTreeMap<u32, u8>,
    pub(super) ptr: u32,
    pub(super) hook: Option<Hook>,
}

impl Memory {
    pub(super) fn new(ptr: u32) -> Self {
        Memory { bytes: Default::default(), ptr, hook: None }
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
        self.ptr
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

/// The built-in window procedures and classes, a screen, and drive
/// C: a folder of the test's own.
pub(super) fn context() -> (ApiContext, crate::win32::crt::TestDir) {
    let drive = crate::win32::crt::TestDir::drive("filedlg");
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    ctx.shared.borrow_mut().current_dir = b"C:\\".to_vec();
    std::fs::create_dir_all(drive.join("Dokumenty/Żółw")).unwrap();
    // Every drive has its Windows folder. Without it here, the registry's
    // save made one when tests beside this one used enough drives for this
    // one's to be let go (`registry::take_registry`), and the root's listing
    // had it or not by the run (#2381).
    std::fs::create_dir_all(drive.join("WINDOWS")).unwrap();
    for name in ["Zażółć gęślą.txt", "notatki.TXT", "obraz.bmp", "Żaba.txt"] {
        std::fs::write(drive.join("Dokumenty").join(name), b"x").unwrap();
    }
    (ctx, drive)
}

pub(super) const OFN: u32 = 0x1_0000;
const FILE: u32 = 0x2_0000;
const TITLE: u32 = 0x2_1000;
const STRINGS: u32 = 0x3_0000;
const TEMPLATE: u32 = 0x4_0000;
const BUFFER: u32 = 0x4_8000;

/// Text in the caller's form: UTF-16 or the code page, NUL-ended.
fn encoded(text: &str, wide: bool) -> Vec<u8> {
    if wide {
        text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    } else {
        [unicode::string_to_ansi(text), vec![0]].concat()
    }
}

/// An OPENFILENAME(A or W) at OFN: a filter of text files and all
/// files, the type `index`, lpstrFile holding `file` (room for 260
/// characters), lpstrFileTitle (room for 64), `folder` as
/// lpstrInitialDir, "txt" as lpstrDefExt.
pub(super) fn ofn(memory: &mut Memory, wide: bool, file: &str, folder: &str, index: u32) {
    let view = View::new(memory, &OPENFILENAME, OFN);
    let size = OPENFILENAME.size(memory.ptr == 8);
    memory.write_bytes(OFN, &vec![0; size as usize]);
    view.set(memory, 0, size);
    let mut at = STRINGS;
    let mut put = |memory: &mut Memory, bytes: Vec<u8>| {
        let va = at;
        memory.write_bytes(va, &bytes);
        at += bytes.len() as u32 + 16;
        va
    };
    let filter: Vec<u8> = ["Pliki tekstowe — ż", "*.txt", "Wszystkie pliki", "*.*", ""].iter().flat_map(|t| encoded(t, wide)).collect();
    let filter = put(memory, filter);
    view.set(memory, 3, filter);
    view.set(memory, 6, index);
    memory.write_bytes(FILE, &encoded(file, wide));
    view.set(memory, 7, FILE);
    view.set(memory, 8, 260);
    view.set(memory, 9, TITLE);
    view.set(memory, 10, 64);
    let folder = put(memory, encoded(folder, wide));
    view.set(memory, 11, folder);
    let ext = put(memory, encoded("txt", wide));
    view.set(memory, 16, ext);
}

pub(super) fn set_flags(memory: &mut Memory, flags: u32) {
    View::new(memory, &OPENFILENAME, OFN).set(memory, 13, flags);
}

fn field(memory: &mut Memory, index: usize) -> u32 {
    View::new(memory, &OPENFILENAME, OFN).get32(memory, index)
}

fn read_back(memory: &mut Memory, va: u32, wide: bool) -> String {
    read_text(memory, va, wide)
}

/// Keys the keyboard gives: each character a unit, `\n` Enter; a
/// script step keeps the dialog waiting for them.
pub(super) fn keys(ctx: &ApiContext, text: &str) {
    let mut shared = ctx.shared.borrow_mut();
    for unit in text.encode_utf16() {
        let (vk, ch) = if unit == u16::from(b'\n') { (0x0D, 13) } else { (0, u32::from(unit)) };
        shared.gui.input.push_back(crate::win32::RawInput::Key { vk, down: true, ch: Some(ch), origin: None, given: None });
        shared.gui.input.push_back(crate::win32::RawInput::Key { vk, down: false, ch: None, origin: None, given: None });
    }
    shared.gui.script = Some(["t 30"].map(String::from).into());
}

/// Typed keys, then Enter.
fn type_and_enter(ctx: &ApiContext, text: &str) {
    keys(ctx, &format!("{text}\n"));
}

/// #714: characters past U+00FF typed into File name (€, ż, й, an
/// emoji's surrogate pair) come back whole from GetSaveFileNameW, in
/// the folder lpstrInitialDir names, with lpstrDefExt, its offsets in
/// UTF-16 units; GetSaveFileNameA gets them in the code page (€ is
/// 0x80, what it lacks '?'), its offsets in bytes. 32 and 64-bit.
#[test]
fn a_typed_name_comes_back_whole_to_a_w_caller_and_in_the_code_page_to_an_a_caller() {
    for ptr in [4, 8] {
        for wide in [true, false] {
            let (ctx, _drive) = context();
            let mut memory = Memory::new(ptr);
            ofn(&mut memory, wide, "", "C:\\Dokumenty", 1);
            type_and_enter(&ctx, "€żй😀");
            assert_eq!(get_file_name(&ctx, &mut memory, OFN, true, wide), 1, "ptr {ptr} wide {wide}");
            let path = read_back(&mut memory, FILE, wide);
            let title = read_back(&mut memory, TITLE, wide);
            let offsets = (field(&mut memory, 14), field(&mut memory, 15));
            if wide {
                assert_eq!(path, "C:\\Dokumenty\\€żй😀.txt", "ptr {ptr}");
                assert_eq!(title, "€żй😀.txt");
                assert_eq!(offsets, (13, 19), "UTF-16 units: the emoji is two");
            } else {
                // Through the code page: ż as its best fit z (#707),
                // what it lacks (й, each half of the emoji) '?', never
                // a unit's low byte (й's 0x39 '9').
                let bytes = memory.read_bytes(FILE, 23).unwrap();
                assert_eq!(bytes, [unicode::string_to_cp("C:\\Dokumenty\\€żй😀.txt"), vec![0]].concat(), "ptr {ptr}");
                assert_eq!(&bytes[14..18], b"z???", "ptr {ptr}");
                assert_eq!(offsets, (13, 19));
            }
            assert_eq!(extended_error(&ctx), 0);
        }
    }
}

/// The dialog is a Unicode window for a W caller (IsWindowUnicode),
/// its title and file types whole; it lists the folder lpstrFile
/// names (its Polish names whole, folders first, `..` above them,
/// the files of the type chosen) and shows it in Look in; File name
/// holds the name.
/// Windows 95 Notepad's Open (#740): lpstrFile "*.txt", no initial
/// folder, the current one "C:\\Dokumenty": the list is that folder's
/// files the pattern matches, File name keeps the pattern, and the
/// pattern typed again (Enter) only lists anew.
#[test]
fn a_pattern_in_lpstr_file_filters_the_current_folder() {
    let (ctx, _drive) = context();
    ctx.shared.borrow_mut().current_dir = b"C:\\Dokumenty".to_vec();
    let mut memory = Memory::new(4);
    let request = Request {
        filter: vec![("Text Documents".into(), "*.txt".into()), ("All Files (*.*)".into(), "*.*".into())],
        custom_filter: Some((String::new(), "*.txt".into())),
        filter_index: 1,
        file: "*.bmp".into(),
        ..Request::default()
    };
    let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
    let items = || -> Vec<String> {
        let list = controls::dialog_item_of(&ctx, dialog, FILE_LIST_ID);
        let window = ctx.shared.borrow().gui.window(list).cloned().unwrap();
        window.control.items.iter().map(|item| String::from_utf16_lossy(&controls::item_units(item))).collect()
    };
    assert_eq!(file_name(&ctx, dialog), "*.bmp");
    assert_eq!(items(), ["[Żółw]", "obraz.bmp"]);
    set_file_name(&ctx, dialog, "*.txt");
    accept(&ctx, &mut memory, dialog);
    assert!(with_state(&ctx, dialog, |s| s.chosen.is_none()).unwrap(), "a pattern chooses nothing");
    assert_eq!(items(), ["[Żółw]", "notatki.TXT", "Żaba.txt", "Zażółć gęślą.txt"]);
}

#[test]
fn the_dialog_lists_a_folders_unicode_names_and_shows_its_types() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    let request = Request {
        wide: true,
        caption: Some("Zapisz jako — ż".into()),
        filter: vec![("Pliki tekstowe — ż".into(), "*.txt".into()), ("Wszystkie".into(), "*.*".into())],
        filter_index: 1,
        file: "C:\\Dokumenty\\Zażółć 😀.txt".into(),
        save: true,
        ..Request::default()
    };
    let (dialog, edit) = open(&ctx, &mut memory, &request, 0).unwrap();
    let window = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).cloned().unwrap();
    assert_eq!(window(dialog).title, "Zapisz jako — ż");
    assert!(crate::win32::misc::is_window_unicode(&ctx, dialog));
    assert!(crate::win32::misc::is_window_unicode(&ctx, edit));
    assert_eq!(file_name(&ctx, dialog), "Zażółć 😀.txt");
    let items = |id: u32| -> Vec<String> {
        let list = controls::list_of(&ctx, controls::dialog_item_of(&ctx, dialog, id));
        window(list).control.items.iter().map(|item| String::from_utf16_lossy(&controls::item_units(item))).collect()
    };
    let look_in = || {
        let combo = window(controls::list_of(&ctx, controls::dialog_item_of(&ctx, dialog, LOOK_IN_ID)));
        String::from_utf16_lossy(&controls::item_units(&combo.control.items[combo.control.selected as usize])).trim().to_string()
    };
    assert_eq!(items(FILE_LIST_ID), ["[Żółw]", "notatki.TXT", "Żaba.txt", "Zażółć gęślą.txt"], "Ż beside Z, not after it");
    assert_eq!(items(TYPE_ID), ["Pliki tekstowe — ż", "Wszystkie"]);
    assert_eq!(look_in(), "Dokumenty");
    // Read only is shown without OFN_HIDEREADONLY.
    assert_ne!(controls::dialog_item_of(&ctx, dialog, READ_ONLY_ID), 0);

    // Another type lists every file; choosing one puts its name in
    // File name.
    let types = controls::dialog_item_of(&ctx, dialog, TYPE_ID);
    user::send(&ctx, &mut memory, types, CB_SETCURSEL, 1, 0);
    command(&ctx, &mut memory, dialog, TYPE_ID, CBN_SELCHANGE);
    assert_eq!(items(FILE_LIST_ID), ["[Żółw]", "notatki.TXT", "obraz.bmp", "Żaba.txt", "Zażółć gęślą.txt"]);
    let list = controls::dialog_item_of(&ctx, dialog, FILE_LIST_ID);
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(list) {
        w.control.selected = 4;
    }
    command(&ctx, &mut memory, dialog, FILE_LIST_ID, LBN_SELCHANGE);
    assert_eq!(file_name(&ctx, dialog), "Zażółć gęślą.txt");

    // A folder's name typed goes into it (its list has no `..`, as
    // Windows' has none, #2408); Up goes back.
    set_file_name(&ctx, dialog, "Żółw");
    accept(&ctx, &mut memory, dialog);
    assert_eq!(look_in(), "Żółw");
    assert_eq!(items(FILE_LIST_ID), Vec::<String>::new());
    assert_eq!(file_name(&ctx, dialog), "");
    command(&ctx, &mut memory, dialog, bars::UP, 0);
    assert_eq!(look_in(), "Dokumenty");

    // Look in goes to a folder above.
    let combo = controls::dialog_item_of(&ctx, dialog, LOOK_IN_ID);
    let root = with_state(&ctx, dialog, |s| s.look_in.iter().position(|p| p == "C:\\")).flatten().unwrap();
    user::send(&ctx, &mut memory, combo, CB_SETCURSEL, root as u32, 0);
    command(&ctx, &mut memory, dialog, LOOK_IN_ID, CBN_SELCHANGE);
    assert_eq!(items(FILE_LIST_ID), ["[Dokumenty]", "[WINDOWS]"]);
    set_file_name(&ctx, dialog, "Dokumenty");
    accept(&ctx, &mut memory, dialog);

    // Wildcards list what they match.
    set_file_name(&ctx, dialog, "ż*");
    accept(&ctx, &mut memory, dialog);
    assert_eq!(items(FILE_LIST_ID), ["[Żółw]", "Żaba.txt"]);

    // A name is chosen, with the type in effect.
    set_file_name(&ctx, dialog, "Nowy plik — ł");
    accept(&ctx, &mut memory, dialog);
    assert_eq!(window(dialog).dlg_result, Some(1));
    assert_eq!(
        finish(&ctx, dialog),
        Some(Choice { patterns: "ż*".into(), ..Choice::one("C:\\Dokumenty\\Nowy plik — ł", Some(2)) }),
        "no lpstrDefExt"
    );
    assert!(!is_file_dialog(&ctx, dialog));
}

/// An A caller's strings come through the code page: its title,
/// filter and the name lpstrFile holds; the dialog's windows are
/// ANSI ones.
#[test]
fn an_a_callers_request_is_read_through_the_code_page() {
    let ctx = ApiContext::default();
    for ptr in [4, 8] {
        let mut memory = Memory::new(ptr);
        ofn(&mut memory, false, "C:\\Dokumenty\\caf\u{e9}.txt", "C:\\", 2);
        let request = read_request(&ctx, &mut memory, OFN, false, false);
        assert_eq!(request.file, "C:\\Dokumenty\\café.txt");
        assert_eq!(request.filter, [("Pliki tekstowe — ?".to_string(), "*.txt".to_string()), ("Wszystkie pliki".into(), "*.*".into())]);
        assert_eq!((request.filter_index, request.default_ext.as_deref(), request.wide), (2, Some("txt"), false));
        let mut memory = Memory::new(ptr);
        ofn(&mut memory, true, "C:\\Dokumenty\\Zażółć 😀.txt", "C:\\", 1);
        let request = read_request(&ctx, &mut memory, OFN, true, true);
        assert_eq!(request.file, "C:\\Dokumenty\\Zażółć 😀.txt");
        assert_eq!(request.filter[0].0, "Pliki tekstowe — ż");
    }
}

/// #706: GetOpenFileNameA called by OTW's own code (its paths UTF-8,
/// as a W function's reach their A code) takes lpstrFile in UTF-8
/// and gives the path back in UTF-8, whole, its offsets in its bytes;
/// the program's own call keeps the code page.
#[test]
fn an_a_call_of_otws_own_takes_and_gives_its_paths_in_utf8() {
    let ctx = ApiContext::default();
    for ptr in [4, 8] {
        let mut memory = Memory::new(ptr);
        ofn(&mut memory, false, "", "", 1);
        let view = View::new(&memory, &OPENFILENAME, OFN);
        let _ = crate::win32::write_cstr(&mut memory, FILE, "C:\\Żółw\\漢字.txt".as_bytes());
        let thread = memory.current_thread();
        let path = "C:\\Dokumenty\\Zażółć 🐢.txt";
        {
            let _utf8 = crate::win32::crt::PathText::utf8(&ctx, thread);
            assert_eq!(read_request(&ctx, &mut memory, OFN, false, false).file, "C:\\Żółw\\漢字.txt");
            assert_eq!(write_choice(&ctx, &mut memory, OFN, false, &Choice::one(path, Some(1))), Ok(()));
            assert_eq!(read_cstr(&mut memory, FILE), path.as_bytes());
            let name = path.len() - "Zażółć 🐢.txt".len();
            assert_eq!((view.get32(&mut memory, 14), view.get32(&mut memory, 15)), (name as u32, path.len() as u32 - 3), "offsets in its bytes");
        }
        assert_eq!(write_choice(&ctx, &mut memory, OFN, false, &Choice::one(path, Some(1))), Ok(()));
        assert_eq!(read_cstr(&mut memory, FILE), unicode::string_to_cp(path), "the program's call: the code page");
    }
}

/// #706 with #740: several files chosen by OTW's own A call come back
/// as the folder and the names in UTF-8, nFileOffset past the folder
/// in its bytes; the program's own call has them in the code page,
/// the offset in its bytes; a W call in UTF-16 units.
#[test]
fn several_files_chosen_by_an_a_call_of_otws_own_are_utf8() {
    let ctx = ApiContext::default();
    let choice = Choice { paths: vec!["C:\\Żółw\\a ę.txt".into(), "C:\\Żółw\\漢字.txt".into()], filter_index: Some(1), ..Choice::default() };
    for ptr in [4, 8] {
        let mut memory = Memory::new(ptr);
        ofn(&mut memory, false, "", "", 1);
        set_flags(&mut memory, OFN_ALLOWMULTISELECT | OFN_EXPLORER);
        let view = View::new(&memory, &OPENFILENAME, OFN);
        let thread = memory.current_thread();
        {
            let _utf8 = crate::win32::crt::PathText::utf8(&ctx, thread);
            assert_eq!(write_choice(&ctx, &mut memory, OFN, false, &choice), Ok(()));
            let expected = "C:\\Żółw\0a ę.txt\0漢字.txt\0\0";
            assert_eq!(memory.read_bytes(FILE, expected.len()).unwrap(), expected.as_bytes());
            assert_eq!(view.get32(&mut memory, 14), "C:\\Żółw".len() as u32 + 1);
        }
        assert_eq!(write_choice(&ctx, &mut memory, OFN, false, &choice), Ok(()));
        let expected = unicode::string_to_cp("C:\\Żółw\0a ę.txt\0漢字.txt\0\0");
        assert_eq!(memory.read_bytes(FILE, expected.len()).unwrap(), expected);
        assert_eq!(view.get32(&mut memory, 14), unicode::string_to_cp("C:\\Żółw").len() as u32 + 1);
        let mut memory = Memory::new(ptr);
        ofn(&mut memory, true, "", "", 1);
        set_flags(&mut memory, OFN_ALLOWMULTISELECT | OFN_EXPLORER);
        assert_eq!(write_choice(&ctx, &mut memory, OFN, true, &choice), Ok(()));
        assert_eq!(view.get32(&mut memory, 14), "C:\\Żółw".encode_utf16().count() as u32 + 1);
    }
}

/// #706 (#714): a name typed with characters past the code page is the
/// dialog's answer whole, not its '?'s or its low bytes; a name picked
/// from the list is the file's own, whole, whoever asked.
#[test]
fn the_file_dialog_answers_the_name_typed_or_picked_whole() {
    for wide in [true, false] {
        let (ctx, _drive) = context();
        let mut memory = Memory::new(4);
        let request = Request {
            wide,
            filter: vec![("Wszystkie".into(), "*.*".into())],
            filter_index: 1,
            initial_dir: "C:\\Dokumenty".into(),
            ..Request::default()
        };
        let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
        set_file_name(&ctx, dialog, "Zażółć 漢字.txt");
        accept(&ctx, &mut memory, dialog);
        assert_eq!(finish(&ctx, dialog).map(|c| c.paths), Some(vec!["C:\\Dokumenty\\Zażółć 漢字.txt".to_string()]), "wide {wide}");

        let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
        let list = controls::dialog_item_of(&ctx, dialog, FILE_LIST_ID);
        let at = with_state(&ctx, dialog, |s| s.entries.iter().position(|(n, _)| n == "Zażółć gęślą.txt")).flatten().unwrap();
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(list) {
            w.control.selected = at as i32;
        }
        command(&ctx, &mut memory, dialog, FILE_LIST_ID, LBN_DBLCLK);
        assert_eq!(finish(&ctx, dialog).map(|c| c.paths), Some(vec!["C:\\Dokumenty\\Zażółć gęślą.txt".to_string()]), "wide {wide}");
    }
}

/// #706: nFileOffset and nFileExtension count characters of the W
/// path (an emoji two), not its UTF-8 bytes.
#[test]
fn a_file_dialog_names_offsets_are_in_utf16_units() {
    let path = crate::win32::crt::path_wide("C:\\Zażółć 🐢\\漢字.txt".as_bytes());
    assert_eq!(name_offsets(&path), (13, 16));
    // No extension: 0, as Wine gives it (#740).
    assert_eq!(name_offsets(&crate::win32::crt::path_wide(b"C:\\a.b\\name")), (7, 0));
}

/// #706: the folder lpstrInitialDir names is found in any case of its
/// letters, Polish ones too (as kernel32 finds a path), and listed
/// with its names whole.
#[test]
fn a_folder_named_in_other_capitals_is_listed() {
    let (ctx, drive) = context();
    std::fs::write(drive.join("Dokumenty/Żółw/Ślimak.txt"), b"x").unwrap();
    let mut memory = Memory::new(4);
    let request = Request { wide: true, initial_dir: "C:\\DOKUMENTY\\ŻÓŁW".into(), ..Request::default() };
    let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
    let list = controls::dialog_item_of(&ctx, dialog, FILE_LIST_ID);
    let items: Vec<String> = ctx.shared.borrow().gui.window(list).unwrap().control.items.iter().map(|item| String::from_utf16_lossy(&controls::item_units(item))).collect();
    assert_eq!(items, ["Ślimak.txt"]);
}

/// lpstrFile too small: Err with the size it needs (in its
/// characters, a second NUL for several), nothing written.
#[test]
fn a_path_longer_than_lpstr_file_is_not_written() {
    let ctx = ApiContext::default();
    for wide in [true, false] {
        let mut memory = Memory::new(4);
        ofn(&mut memory, wide, "", "", 1);
        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 8, 10);
        assert_eq!(write_choice(&ctx, &mut memory, OFN, wide, &Choice::one("C:\\Dokumenty\\x.txt", Some(1))), Err(19));
        assert_eq!(read_back(&mut memory, FILE, wide), "");
        set_flags(&mut memory, OFN_ALLOWMULTISELECT | OFN_EXPLORER);
        assert_eq!(write_choice(&ctx, &mut memory, OFN, wide, &Choice::one("C:\\Dokumenty\\x.txt", Some(1))), Err(20));
    }
}

/// GetSaveFileName with too small an lpstrFile: FALSE,
/// CommDlgExtendedError FNERR_BUFFERTOOSMALL and the size needed in
/// lpstrFile's first two bytes (Wine's tests, MSDN). A struct of
/// another size: CDERR_STRUCTSIZE, no dialog.
#[test]
fn too_small_an_lpstr_file_says_the_size_it_needs() {
    for wide in [true, false] {
        let (ctx, _drive) = context();
        let mut memory = Memory::new(4);
        ofn(&mut memory, wide, "", "C:\\Dokumenty", 1);
        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 8, 8);
        type_and_enter(&ctx, "długa nazwa");
        assert_eq!(get_file_name(&ctx, &mut memory, OFN, true, wide), 0);
        assert_eq!(extended_error(&ctx), FNERR_BUFFERTOOSMALL);
        // "C:\Dokumenty\długa nazwa.txt" and its NUL.
        assert_eq!(memory.read_bytes(FILE, 2).unwrap(), [29, 0], "wide {wide}");

        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 0, 60);
        assert_eq!(get_file_name(&ctx, &mut memory, OFN, true, wide), 0);
        assert_eq!(extended_error(&ctx), CDERR_STRUCTSIZE);
    }
}

/// OFN_FILEMUSTEXIST: an Open of a name that is not there says "File
/// not found" and the dialog stays; then a name that is. The flag
/// sets OFN_PATHMUSTEXIST too (Windows writes it back).
#[test]
fn a_file_that_must_exist_is_looked_for() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    ofn(&mut memory, true, "", "C:\\Dokumenty", 2);
    set_flags(&mut memory, OFN_FILEMUSTEXIST | OFN_EXPLORER);
    // The name, Enter; Enter on the box; another name, Enter.
    keys(&ctx, "brak.bmp\n\nobraz.bmp\n");
    assert_eq!(get_file_name(&ctx, &mut memory, OFN, false, true), 1);
    assert_eq!(read_back(&mut memory, FILE, true), "C:\\Dokumenty\\obraz.bmp");
    assert_eq!(field(&mut memory, 13) & OFN_PATHMUSTEXIST, OFN_PATHMUSTEXIST);
}

/// The same checks without typing: a missing file or folder keeps the
/// dialog up (a message box said why), OFN_NOVALIDATE takes any name,
/// a typed name without an extension finds the file with the type's
/// extension, OFN_CREATEPROMPT asks (no one to ask: Yes).
#[test]
fn missing_files_and_folders_keep_the_dialog_up() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    let request = |flags: u32| Request {
        wide: true,
        filter: vec![("Tekst".into(), "*.txt".into())],
        filter_index: 1,
        file: "C:\\Dokumenty\\".into(),
        default_ext: Some("txt".into()),
        flags,
        ..Request::default()
    };
    let try_name = |memory: &mut Memory, flags: u32, name: &str| -> Option<String> {
        let (dialog, _) = open(&ctx, memory, &request(flags), 0).unwrap();
        set_file_name(&ctx, dialog, name);
        accept(&ctx, memory, dialog);
        let chosen = finish(&ctx, dialog);
        user::destroy_window(&ctx, memory, dialog);
        chosen.map(|c| c.paths.join("|"))
    };
    let path = |c: Option<String>| c;
    let must = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_EXPLORER;
    assert_eq!(path(try_name(&mut memory, must, "brak")), None);
    assert_eq!(path(try_name(&mut memory, must, "Żaba")).as_deref(), Some("C:\\Dokumenty\\Żaba.txt"), "found with the type's extension");
    assert_eq!(path(try_name(&mut memory, must, "nie ma\\x.txt")), None, "no such folder");
    assert_eq!(path(try_name(&mut memory, OFN_PATHMUSTEXIST | OFN_EXPLORER, "nowy")).as_deref(), Some("C:\\Dokumenty\\nowy.txt"));
    assert_eq!(path(try_name(&mut memory, must | OFN_NOVALIDATE, "brak")).as_deref(), Some("C:\\Dokumenty\\brak.txt"));
    assert_eq!(path(try_name(&mut memory, OFN_CREATEPROMPT | OFN_EXPLORER, "nowy")).as_deref(), Some("C:\\Dokumenty\\nowy.txt"));
}

/// OFN_OVERWRITEPROMPT: Save As over a file there asks "… already
/// exists. Do you want to replace it?"; No keeps the dialog up (File
/// name selected, to type another over it), Yes chooses it.
/// OFN_CREATEPROMPT on Open asks before a new name.
#[test]
fn save_as_over_a_file_asks_to_replace_it() {
    for (save, flags, name, other) in [(true, OFN_OVERWRITEPROMPT, "Żaba.txt", "nowy.txt"), (false, OFN_CREATEPROMPT, "nowy.txt", "Żaba.txt")] {
        for yes in [false, true] {
            let (ctx, _drive) = context();
            let mut memory = Memory::new(4);
            ofn(&mut memory, true, "", "C:\\Dokumenty", 1);
            set_flags(&mut memory, flags | OFN_EXPLORER);
            // The name, Enter; Yes (Enter), or No ('n') and another
            // name (no question for it).
            keys(&ctx, &if yes { format!("{name}\n\n") } else { format!("{name}\nn{other}\n") });
            assert_eq!(get_file_name(&ctx, &mut memory, OFN, save, true), 1, "{name}");
            let chosen = if yes { name } else { other };
            assert_eq!(read_back(&mut memory, FILE, true), format!("C:\\Dokumenty\\{chosen}"), "yes {yes}");
        }
    }
}

/// The current directory moves to the chosen file's folder, unless
/// OFN_NOCHANGEDIR; a dialog with no lpstrFile folder nor
/// lpstrInitialDir opens in the current directory.
#[test]
fn the_current_directory_follows_the_choice_unless_nochangedir() {
    for (flags, after) in [(OFN_EXPLORER, "C:\\Dokumenty"), (OFN_EXPLORER | OFN_NOCHANGEDIR, "C:\\")] {
        let (ctx, _drive) = context();
        let mut memory = Memory::new(4);
        ofn(&mut memory, true, "", "C:\\Dokumenty", 1);
        set_flags(&mut memory, flags);
        type_and_enter(&ctx, "x");
        assert_eq!(get_file_name(&ctx, &mut memory, OFN, true, true), 1);
        assert_eq!(ctx.shared.borrow().current_dir, after.as_bytes());
    }
    let (ctx, _drive) = context();
    ctx.shared.borrow_mut().current_dir = "C:\\Dokumenty\\Żółw".as_bytes().to_vec();
    // (An old-style dialog's folder; an Explorer-style one's:
    // `filedlg_folder_tests`.)
    assert_eq!(first_folder(&ctx, &Request::default(), &[], None, None), "C:\\Dokumenty\\Żółw");
    assert_eq!(first_folder(&ctx, &Request { initial_dir: "..".into(), ..Request::default() }, &[], None, None), "C:\\Dokumenty");
}

/// The "Open as read-only" box: there unless OFN_HIDEREADONLY, ticked
/// by OFN_READONLY, its state OFN_READONLY on return.
#[test]
fn the_read_only_box_is_returned_in_the_flags() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    ofn(&mut memory, true, "", "C:\\Dokumenty", 1);
    set_flags(&mut memory, OFN_READONLY | OFN_EXPLORER);
    let request = read_request(&ctx, &mut memory, OFN, false, true);
    let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
    let check = controls::dialog_item_of(&ctx, dialog, READ_ONLY_ID);
    assert_eq!(user::send(&ctx, &mut memory, check, BM_GETCHECK, 0, 0), 1, "ticked by OFN_READONLY");
    set_file_name(&ctx, dialog, "Żaba.txt");
    accept(&ctx, &mut memory, dialog);
    assert_eq!(field(&mut memory, 13) & OFN_READONLY, OFN_READONLY);
    finish(&ctx, dialog);

    let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
    let check = controls::dialog_item_of(&ctx, dialog, READ_ONLY_ID);
    user::send(&ctx, &mut memory, check, BM_SETCHECK, 0, 0);
    set_file_name(&ctx, dialog, "Żaba.txt");
    accept(&ctx, &mut memory, dialog);
    assert_eq!(field(&mut memory, 13) & OFN_READONLY, 0, "unticked: cleared");
    finish(&ctx, dialog);

    let hidden = Request { flags: OFN_HIDEREADONLY | OFN_EXPLORER, ..request };
    let (dialog, _) = open(&ctx, &mut memory, &hidden, 0).unwrap();
    // Hidden, the box is still there (as on Windows, #2316), not ticked.
    let check = controls::dialog_item_of(&ctx, dialog, READ_ONLY_ID);
    assert!(check != 0 && !ctx.shared.borrow().gui.window(check).unwrap().visible);
    let hidden = Request { flags: OFN_HIDEREADONLY | OFN_EXPLORER | OFN_READONLY, ..hidden };
    let (dialog, _) = open(&ctx, &mut memory, &hidden, 0).unwrap();
    let check = controls::dialog_item_of(&ctx, dialog, READ_ONLY_ID);
    assert_eq!(user::send(&ctx, &mut memory, check, BM_GETCHECK, 0, 0), 0, "not ticked while hidden by OFN_HIDEREADONLY");
}

/// Several files chosen in the list (OFN_ALLOWMULTISELECT, a list of
/// several selected): File name holds them in quotes; lpstrFile gets
/// the folder and the names, NUL-separated with OFN_EXPLORER (and
/// nFileOffset just past the folder), space-separated without. 32 and
/// 64-bit, W and A.
#[test]
fn several_files_chosen_come_back_as_the_folder_and_their_names() {
    for ptr in [4, 8] {
        for wide in [true, false] {
            for explorer in [true, false] {
                let (ctx, _drive) = context();
                let mut memory = Memory::new(ptr);
                ofn(&mut memory, wide, "", "C:\\Dokumenty", 2);
                set_flags(&mut memory, OFN_ALLOWMULTISELECT | OFN_HIDEREADONLY | if explorer { OFN_EXPLORER } else { 0 });
                let request = read_request(&ctx, &mut memory, OFN, false, wide);
                let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
                let list = controls::dialog_item_of(&ctx, dialog, FILE_LIST_ID);
                assert!(controls::lb_multi(&ctx.shared.borrow().gui.window(list).cloned().unwrap()));
                // [Żółw] notatki.TXT obraz.bmp Żaba.txt Zażółć gęślą.txt
                // (after [..] in the old-style dialog): obraz.bmp and
                // Żaba.txt.
                let first = if explorer { 2 } else { 3 };
                user::send(&ctx, &mut memory, list, 0x0185, 1, first);
                user::send(&ctx, &mut memory, list, 0x0185, 1, first + 1);
                command(&ctx, &mut memory, dialog, FILE_LIST_ID, LBN_SELCHANGE);
                assert_eq!(file_name(&ctx, dialog), "\"obraz.bmp\" \"Żaba.txt\"");
                accept(&ctx, &mut memory, dialog);
                assert_eq!(finish(&ctx, dialog).map(|c| c.paths.len()), Some(2));
                let bytes = memory.read_bytes(FILE, 80).unwrap();
                let text = if wide {
                    String::from_utf16_lossy(&bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
                } else {
                    unicode::ansi_to_string(&bytes)
                };
                let expected = if explorer { "C:\\Dokumenty\0obraz.bmp\0Żaba.txt\0\0" } else { "C:\\Dokumenty obraz.bmp Żaba.txt\0" };
                let expected = if wide { expected.to_string() } else { unicode::ansi_to_string(&unicode::string_to_cp(expected)) };
                let got: String = text.chars().take(expected.chars().count()).collect();
                assert_eq!(got, expected, "ptr {ptr} wide {wide} explorer {explorer}");
                assert_eq!((field(&mut memory, 14), field(&mut memory, 15)), (13, 0));
            }
        }
    }
}

/// Names typed in quotes are several files too; with OFN_FILEMUSTEXIST
/// each must be there.
#[test]
fn several_names_typed_in_quotes_are_several_files() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    let request = Request {
        wide: true,
        file: "C:\\Dokumenty\\".into(),
        flags: OFN_ALLOWMULTISELECT | OFN_EXPLORER | OFN_FILEMUSTEXIST,
        ..Request::default()
    };
    let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
    set_file_name(&ctx, dialog, "\"obraz.bmp\" \"brak.txt\"");
    accept(&ctx, &mut memory, dialog);
    assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result, None, "brak.txt is not there");
    set_file_name(&ctx, dialog, "\"obraz.bmp\" \"Żaba.txt\"");
    accept(&ctx, &mut memory, dialog);
    assert_eq!(finish(&ctx, dialog).unwrap().paths, ["C:\\Dokumenty\\obraz.bmp", "C:\\Dokumenty\\Żaba.txt"]);
}

/// lpstrCustomFilter's patterns are the first type (nFilterIndex 0),
/// and get the patterns in effect back.
#[test]
fn the_custom_filter_is_the_first_type() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    ofn(&mut memory, true, "", "C:\\Dokumenty", 0);
    memory.write_bytes(BUFFER, &[encoded("Moje", true), encoded("*.bmp", true), vec![0; 40]].concat());
    let view = View::new(&memory, &OPENFILENAME, OFN);
    view.set(&mut memory, 4, BUFFER);
    view.set(&mut memory, 5, 40);
    set_flags(&mut memory, OFN_EXPLORER);
    let request = read_request(&ctx, &mut memory, OFN, false, true);
    assert_eq!(request.custom_filter, Some(("Moje".into(), "*.bmp".into())));
    let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
    let list = controls::dialog_item_of(&ctx, dialog, FILE_LIST_ID);
    let names: Vec<String> = ctx.shared.borrow().gui.window(list).unwrap().control.items.iter().map(|i| String::from_utf16_lossy(&controls::item_units(i))).collect();
    assert_eq!(names, ["[Żółw]", "obraz.bmp"]);
    set_file_name(&ctx, dialog, "*.txt");
    accept(&ctx, &mut memory, dialog);
    set_file_name(&ctx, dialog, "Żaba.txt");
    accept(&ctx, &mut memory, dialog);
    assert_eq!(field(&mut memory, 6), 0, "the custom filter");
    assert_eq!(read_back(&mut memory, BUFFER + 10, true), "*.txt", "the patterns in effect");
}

/// A hook's calls, as (message, WM_NOTIFY's code or 0).
fn notifications(calls: &std::rc::Rc<std::cell::RefCell<Vec<(u32, u32)>>>) -> Vec<(u32, u32)> {
    calls.borrow().clone()
}

/// The code of a WM_NOTIFY's NMHDR.
fn notify_code(memory: &mut Memory, lparam: u32) -> u32 {
    let ptr = memory.ptr;
    memory.read_u32(lparam + 2 * ptr).unwrap()
}

/// OFN_ENABLEHOOK (Explorer-style): the hook is the procedure of a
/// dialog inside the file dialog: WM_INITDIALOG with the
/// OPENFILENAME, then CDN_INITDONE, CDN_FOLDERCHANGE, CDN_SELCHANGE;
/// CDN_TYPECHANGE (nFilterIndex already the new type), CDN_SELCHANGE,
/// CDN_FOLDERCHANGE as the user goes; CDN_FILEOK with lpstrFile
/// already written, refused once (DWL_MSGRESULT 1) and the dialog
/// stays; then FILEOKSTRING. The hook asks CDM_GETFILEPATH,
/// CDM_GETFOLDERPATH and CDM_GETSPEC of the dialog (its parent). 32
/// and 64-bit.
#[test]
fn a_hook_gets_the_notifications_and_asks_the_dialog() {
    for ptr in [4, 8] {
        let (ctx, _drive) = context();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        let mut memory = Memory::new(ptr);
        ofn(&mut memory, true, "", "C:\\Dokumenty", 1);
        set_flags(&mut memory, OFN_EXPLORER | OFN_ENABLEHOOK | OFN_HIDEREADONLY);
        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
        let calls = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let refuse = std::rc::Rc::new(std::cell::Cell::new(true));
        let file_ok = user::register_message(&ctx, FILEOKSTRING);
        {
            let (ctx, calls, asked, refuse) = (ctx.clone(), calls.clone(), asked.clone(), refuse.clone());
            memory.hook = Some(Box::new(move |memory: &mut Memory, [hwnd, msg, _wparam, lparam]| {
                let code = if msg == WM_NOTIFY { notify_code(memory, lparam) } else { 0 };
                if msg == user::WM_INITDIALOG {
                    assert_eq!(lparam, OFN, "WM_INITDIALOG's lParam is the OPENFILENAME");
                }
                if msg == WM_NOTIFY || msg == user::WM_INITDIALOG || msg == file_ok {
                    calls.borrow_mut().push((msg, code));
                }
                let parent = ctx.shared.borrow().gui.window(hwnd).map(|w| w.parent).unwrap();
                if msg == WM_NOTIFY {
                    let ofn_at = if memory.ptr == 8 { 24 } else { 12 };
                    assert_eq!(memory.read_u32(lparam + ofn_at), Some(OFN), "OFNOTIFY.lpOFN");
                    assert_eq!(memory.read_u32(lparam), Some(parent), "hwndFrom is the file dialog");
                }
                if code == CDN_SELCHANGE || code == CDN_FILEOK {
                    let mut answer = |message: u32| {
                        let size = custom_message(&ctx, memory, parent, message, 100, BUFFER).unwrap();
                        let text = read_text(memory, BUFFER, true);
                        assert_eq!(text.encode_utf16().count() as u32 + 1, size);
                        text
                    };
                    let got = (answer(CDM_GETFILEPATH), answer(CDM_GETFOLDERPATH), answer(CDM_GETSPEC));
                    asked.borrow_mut().push(got);
                }
                if code == CDN_TYPECHANGE {
                    assert_eq!(View::new(memory, &OPENFILENAME, OFN).get32(memory, 6), 2, "nFilterIndex is the new type");
                }
                if code == CDN_FILEOK {
                    assert_eq!(read_text(memory, FILE, true), "C:\\Dokumenty\\Żaba.txt", "lpstrFile written before CDN_FILEOK");
                    if refuse.replace(false) {
                        controls::set_msg_result(&ctx, hwnd, 1);
                        return 1;
                    }
                }
                0
            }));
        }
        let request = read_request(&ctx, &mut memory, OFN, false, true);
        let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
        assert_eq!(
            notifications(&calls),
            [(user::WM_INITDIALOG, 0), (WM_NOTIFY, CDN_INITDONE), (WM_NOTIFY, CDN_FOLDERCHANGE), (WM_NOTIFY, CDN_SELCHANGE)],
            "ptr {ptr}"
        );
        assert_eq!(asked.borrow()[0], ("C:\\Dokumenty".into(), "C:\\Dokumenty".into(), String::new()));
        calls.borrow_mut().clear();

        let types = controls::dialog_item_of(&ctx, dialog, TYPE_ID);
        user::send(&ctx, &mut memory, types, CB_SETCURSEL, 1, 0);
        command(&ctx, &mut memory, dialog, TYPE_ID, CBN_SELCHANGE);
        let list = controls::dialog_item_of(&ctx, dialog, FILE_LIST_ID);
        user::send(&ctx, &mut memory, list, 0x0186, 3, 0);
        command(&ctx, &mut memory, dialog, FILE_LIST_ID, LBN_SELCHANGE);
        assert_eq!(asked.borrow()[1], ("C:\\Dokumenty\\Żaba.txt".into(), "C:\\Dokumenty".into(), "Żaba.txt".into()));
        accept(&ctx, &mut memory, dialog);
        assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result, None, "CDN_FILEOK refused it");
        accept(&ctx, &mut memory, dialog);
        assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result, Some(1));
        assert_eq!(
            notifications(&calls),
            [(WM_NOTIFY, CDN_TYPECHANGE), (WM_NOTIFY, CDN_SELCHANGE), (WM_NOTIFY, CDN_FILEOK), (WM_NOTIFY, CDN_FILEOK), (file_ok, 0)]
        );
    }
}

/// CDM_SETCONTROLTEXT sets a control's text (File name's too),
/// CDM_HIDECONTROL hides one, CDM_SETDEFEXT the default extension;
/// CDM_GETFILEPATH and CDM_HIDECONTROL fail in an old-style dialog.
/// Text goes in the dialog's kind: the code page for an A caller.
#[test]
fn a_hook_changes_the_dialogs_controls() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    let request = Request { wide: false, file: "C:\\Dokumenty\\".into(), flags: OFN_EXPLORER, ..Request::default() };
    let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
    memory.write_bytes(BUFFER, &encoded("Plik:", false));
    assert_eq!(custom_message(&ctx, &mut memory, dialog, CDM_SETCONTROLTEXT, FILE_LABEL_ID, BUFFER), Some(1));
    let label = controls::dialog_item_of(&ctx, dialog, FILE_LABEL_ID);
    assert_eq!(ctx.shared.borrow().gui.window(label).unwrap().title, "Plik:");
    memory.write_bytes(BUFFER, &encoded("caf\u{e9}", false));
    custom_message(&ctx, &mut memory, dialog, CDM_SETCONTROLTEXT, FILE_EDIT_ID, BUFFER);
    assert_eq!(file_name(&ctx, dialog), "café");
    assert_eq!(custom_message(&ctx, &mut memory, dialog, CDM_GETSPEC, 3, BUFFER), Some(5), "the size it needs");
    assert_eq!(memory.read_bytes(BUFFER, 3).unwrap(), b"ca\0", "as much as fits");
    assert_eq!(custom_message(&ctx, &mut memory, dialog, CDM_HIDECONTROL, TYPE_ID, 0), Some(1));
    let types = controls::dialog_item_of(&ctx, dialog, TYPE_ID);
    assert!(!ctx.shared.borrow().gui.window(types).unwrap().visible);
    memory.write_bytes(BUFFER, &encoded("log", false));
    custom_message(&ctx, &mut memory, dialog, CDM_SETDEFEXT, 0, BUFFER);
    set_file_name(&ctx, dialog, "dziennik");
    accept(&ctx, &mut memory, dialog);
    assert_eq!(finish(&ctx, dialog).unwrap().paths, ["C:\\Dokumenty\\dziennik.log"]);

    let old = Request { flags: OFN_ENABLEHOOK, ..request };
    let (dialog, _) = open(&ctx, &mut memory, &old, 0).unwrap();
    assert_eq!(custom_message(&ctx, &mut memory, dialog, CDM_GETFILEPATH, 100, BUFFER), Some(u32::MAX));
    assert_eq!(custom_message(&ctx, &mut memory, dialog, CDM_HIDECONTROL, TYPE_ID, 0), Some(0));
    assert_eq!(custom_message(&ctx, &mut memory, dialog, WM_NOTIFY, 0, 0), None);
}

/// An old-style hook (OFN_ENABLEHOOK without OFN_EXPLORER) is the
/// dialog's own procedure: WM_INITDIALOG with the OPENFILENAME, every
/// message first (answering IDOK itself keeps the dialog from
/// acting), LBSELCHSTRING as the list's selection changes, and
/// FILEOKSTRING before the dialog closes (an answer other than 0
/// keeps it up).
#[test]
fn an_old_style_hook_is_the_dialogs_own_procedure() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    ofn(&mut memory, false, "", "C:\\Dokumenty", 2);
    set_flags(&mut memory, OFN_ENABLEHOOK | OFN_HIDEREADONLY);
    View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
    let file_ok = user::register_message(&ctx, FILEOKSTRING);
    let sel_change = user::register_message(&ctx, LBSELCHSTRING);
    let calls = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let refuse = std::rc::Rc::new(std::cell::Cell::new(2u32));
    {
        let (calls, refuse) = (calls.clone(), refuse.clone());
        memory.hook = Some(Box::new(move |_memory: &mut Memory, [_hwnd, msg, wparam, lparam]| {
            if [user::WM_INITDIALOG, file_ok, sel_change].contains(&msg) || (msg == 0x0111 && wparam & 0xFFFF == 1) {
                calls.borrow_mut().push((msg, lparam));
            }
            match msg {
                // The first OK the hook takes itself.
                0x0111 if wparam & 0xFFFF == 1 && refuse.get() == 2 => {
                    refuse.set(1);
                    1
                }
                m if m == file_ok && refuse.replace(0) == 1 => 1,
                _ => 0,
            }
        }));
    }
    let request = read_request(&ctx, &mut memory, OFN, false, false);
    assert!(!request.explorer());
    let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
    assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_proc, HOOK);
    let list = controls::dialog_item_of(&ctx, dialog, FILE_LIST_ID);
    user::send(&ctx, &mut memory, list, 0x0186, 3, 0);
    user::send(&ctx, &mut memory, dialog, 0x0111, (LBN_SELCHANGE << 16) | FILE_LIST_ID, list);
    for _ in 0..3 {
        user::send(&ctx, &mut memory, dialog, 0x0111, 1, 0);
    }
    assert_eq!(
        *calls.borrow(),
        [(user::WM_INITDIALOG, OFN), (sel_change, 3), (0x0111, 0), (0x0111, 0), (file_ok, OFN), (0x0111, 0), (file_ok, OFN)]
    );
    assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result, Some(1));
    assert_eq!(read_back(&mut memory, FILE, false), "C:\\Dokumenty\\obraz.bmp");
}

/// A DLGTEMPLATE at TEMPLATE: WS_CHILD | DS_CONTROL, `size` in dialog
/// units, a static control (id 0x500) at (x, y), and stc32 at
/// `stc32` (x, y, cx, cy) if given.
fn template(memory: &mut Memory, size: (i16, i16), x: i16, y: i16, stc32: Option<(i16, i16, i16, i16)>) {
    let mut bytes = Vec::new();
    let count = 1 + u16::from(stc32.is_some());
    bytes.extend((WS_CHILD | DS_CONTROL).to_le_bytes());
    bytes.extend(0u32.to_le_bytes());
    bytes.extend(count.to_le_bytes());
    for v in [0, 0, size.0, size.1] {
        bytes.extend(v.to_le_bytes());
    }
    bytes.extend([0u8; 6]); // menu, class, title
    let item = |bytes: &mut Vec<u8>, (x, y, cx, cy): (i16, i16, i16, i16), id: u16| {
        while bytes.len() % 4 != 0 {
            bytes.push(0);
        }
        bytes.extend((WS_CHILD | WS_VISIBLE).to_le_bytes());
        bytes.extend(0u32.to_le_bytes());
        for v in [x, y, cx, cy] {
            bytes.extend(v.to_le_bytes());
        }
        bytes.extend(id.to_le_bytes());
        bytes.extend([0xFF, 0xFF, 0x82, 0x00]); // Static
        bytes.extend([b'P', 0, b'p', 0, 0, 0]);
        bytes.extend([0, 0]);
    };
    item(&mut bytes, (x, y, 40, 10), 0x500);
    if let Some(rect) = stc32 {
        item(&mut bytes, rect, STC32 as u16);
    }
    memory.write_bytes(TEMPLATE, &bytes);
}

/// OFN_ENABLETEMPLATEHANDLE: the program's template is a dialog
/// inside the file dialog, its controls placed as Windows places
/// them. Without stc32 they go below the standard controls and the
/// dialog grows by the template's height; with stc32 the standard
/// controls go where it is and the template's controls right of it
/// move right by as much as they need. Its dialog covers the whole
/// file dialog, under the standard controls.
#[test]
fn a_template_goes_below_the_standard_controls_or_around_stc32() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    let px = controls::dialog_units_to_pixels;
    let request = Request {
        wide: true,
        file: "C:\\Dokumenty\\".into(),
        flags: OFN_EXPLORER | OFN_ENABLETEMPLATEHANDLE | OFN_HIDEREADONLY,
        instance: TEMPLATE,
        template: u64::from(TEMPLATE),
        ..Request::default()
    };
    // (OFN_ENABLEHOOK with no hook: the Explorer-style dialog as it is;
    // without it the item dialog, #2346.)
    let plain = open(&ctx, &mut memory, &Request { flags: OFN_EXPLORER | OFN_ENABLEHOOK | OFN_HIDEREADONLY, ..request.clone() }, 0).unwrap().0;
    let (plain_w, plain_h) = client(&ctx, plain);
    let plain_edit = place(&ctx, controls::dialog_item_of(&ctx, plain, FILE_COMBO_ID));

    template(&mut memory, (100, 40), 10, 5, None);
    let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
    let custom = with_state(&ctx, dialog, |s| s.custom).unwrap();
    let (_, template_h) = px(100, 40);
    assert_eq!(client(&ctx, dialog), (plain_w, plain_h + template_h), "taller by the template");
    let ours = place(&ctx, controls::dialog_item_of(&ctx, custom, 0x500));
    let (x, y) = px(10, 5);
    assert_eq!((ours.0, ours.1), (x, y + plain_h), "below the standard controls");
    assert_eq!(place(&ctx, controls::dialog_item_of(&ctx, dialog, FILE_COMBO_ID)), plain_edit, "the standard controls stay");
    assert_eq!(client(&ctx, custom), client(&ctx, dialog), "the template's dialog covers it");
    assert_eq!(user::children(&ctx.shared.borrow().gui, dialog).first(), Some(&custom), "under the standard controls");
    assert!(ctx.shared.borrow().gui.window(custom).unwrap().visible);

    // stc32 at (8, 4), 20 x 10 units; the static right of it.
    template(&mut memory, (300, 200), 40, 5, Some((8, 4, 20, 10)));
    let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
    let custom = with_state(&ctx, dialog, |s| s.custom).unwrap();
    let (sx, sy) = px(8, 4);
    let (sw, sh) = px(20, 10);
    let (tw, th) = px(300, 200);
    let edit = place(&ctx, controls::dialog_item_of(&ctx, dialog, FILE_COMBO_ID));
    assert_eq!((edit.0, edit.1), (plain_edit.0 + sx, plain_edit.1 + sy), "the standard controls where stc32 is");
    let ours = place(&ctx, controls::dialog_item_of(&ctx, custom, 0x500));
    let (x, _) = px(40, 5);
    assert_eq!(ours.0, x + plain_w - (sx + sw), "right of the standard controls");
    assert_eq!(client(&ctx, dialog), (plain_w + tw - sw, plain_h + th - sh));
}

/// OFN_ENABLESIZING (IrfanView's Open, which sets the dialog's size
/// from its last use): a sizing border; made larger, the list grows
/// with it, the controls below move down (File name widening, the
/// buttons moving right too), the template's controls below move
/// down, and the template's dialog covers the whole dialog again.
#[test]
fn a_sizable_dialog_places_its_controls_for_its_new_size() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    template(&mut memory, (100, 40), 10, 5, None);
    let request = Request {
        wide: true,
        file: "C:\\Dokumenty\\".into(),
        flags: OFN_EXPLORER | OFN_ENABLETEMPLATEHANDLE | OFN_HIDEREADONLY | OFN_ENABLESIZING,
        instance: TEMPLATE,
        template: u64::from(TEMPLATE),
        ..Request::default()
    };
    let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
    assert_ne!(ctx.shared.borrow().gui.window(dialog).unwrap().style & user::WS_THICKFRAME, 0);
    let custom = with_state(&ctx, dialog, |s| s.custom).unwrap();
    let item = |id: u32| place(&ctx, controls::dialog_item_of(&ctx, dialog, id));
    // (The list that grows is the folder view; lst1, hidden, stays.)
    let (list, lst1, edit, ok) = (item(view::VIEW_ID), item(FILE_LIST_ID), item(FILE_COMBO_ID), item(1));
    let ours = place(&ctx, controls::dialog_item_of(&ctx, custom, 0x500));
    let (x, y, w, h) = place(&ctx, dialog);
    user::set_window_pos(&ctx, &mut memory, dialog, 0, x, y, w + 100, h + 60, SWP_NOZORDER | SWP_NOACTIVATE);
    assert_eq!(item(view::VIEW_ID), (list.0, list.1, list.2 + 100, list.3 + 60), "the list grows");
    assert_eq!(item(FILE_LIST_ID), lst1, "lst1 stays");
    assert_eq!(item(FILE_COMBO_ID), (edit.0, edit.1 + 60, edit.2 + 100, edit.3), "File name widens");
    assert_eq!(item(1), (ok.0 + 100, ok.1 + 60, ok.2, ok.3), "Open moves out of the way");
    let moved = place(&ctx, controls::dialog_item_of(&ctx, custom, 0x500));
    assert_eq!((moved.0, moved.1), (ours.0, ours.1 + 60), "the template's control below moves down");
    assert_eq!(client(&ctx, custom), client(&ctx, dialog), "the template's dialog covers it");
    // The same size again: nothing moves.
    user::set_window_pos(&ctx, &mut memory, dialog, 0, x, y, w + 100, h + 60, SWP_NOZORDER | SWP_NOACTIVATE);
    assert_eq!(item(1), (ok.0 + 100, ok.1 + 60, ok.2, ok.3));
}

/// A template OFN_ENABLETEMPLATE names that the module does not have:
/// FALSE, CDERR_FINDRESFAILURE.
#[test]
fn a_missing_template_fails_the_call() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    let request = Request { flags: OFN_EXPLORER | OFN_ENABLETEMPLATE, template: 1234, instance: 0x40_0000, ..Request::default() };
    assert_eq!(open(&ctx, &mut memory, &request, 0), None);
    assert_eq!(extended_error(&ctx), CDERR_FINDRESFAILURE);
}

/// Whether the dialog is still up (no EndDialog yet).
fn still_up(ctx: &ApiContext, dialog: u32) -> bool {
    ctx.shared.borrow().gui.window(dialog).unwrap().dlg_result.is_none()
}

/// #748: OFN_NOREADONLYRETURN refuses a read-only file ("This file is
/// set to read-only.") and the dialog stays up, Open and Save As;
/// without it the file is chosen.
#[test]
fn a_read_only_file_is_refused_with_noreadonlyreturn() {
    let (ctx, drive) = context();
    let mut memory = Memory::new(4);
    let file = drive.join("Dokumenty").join("Żaba.txt");
    let mut permissions = std::fs::metadata(&file).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&file, permissions).unwrap();
    assert!(read_only(&ctx, "C:\\Dokumenty\\Żaba.txt"));
    assert!(!read_only(&ctx, "C:\\Dokumenty\\obraz.bmp"));
    for save in [false, true] {
        for (flags, chosen) in [(OFN_NOREADONLYRETURN, false), (0, true)] {
            let request = Request { wide: true, save, file: "C:\\Dokumenty\\".into(), flags: flags | OFN_EXPLORER, ..Request::default() };
            let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
            set_file_name(&ctx, dialog, "Żaba.txt");
            accept(&ctx, &mut memory, dialog);
            assert_eq!(!still_up(&ctx, dialog), chosen, "save {save} flags {flags:#x}");
            // Another file is taken.
            if !chosen {
                set_file_name(&ctx, dialog, "obraz.bmp");
                accept(&ctx, &mut memory, dialog);
                assert_eq!(finish(&ctx, dialog).unwrap().paths, ["C:\\Dokumenty\\obraz.bmp"]);
            }
        }
    }
    let mut permissions = std::fs::metadata(&file).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    std::fs::set_permissions(&file, permissions).unwrap();
}

/// #748: a file another handle has open without sharing (a sharing
/// violation) is "in use" and the dialog stays up, unless
/// OFN_SHAREAWARE; an Explorer-style hook is asked first
/// (CDN_SHAREVIOLATION, OFNOTIFY.pszFile the file) and takes it with
/// OFN_SHARENOWARN; an old-style hook gets SHAREVISTRING, lpstrFile
/// the file, and takes it with OFN_SHAREFALLTHROUGH.
#[test]
fn a_file_open_elsewhere_is_in_use_unless_shareaware() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    let host = host_folder(&ctx, "C:\\Dokumenty\\Żaba.txt").unwrap().to_string_lossy().into_owned();
    // Another process has it open, sharing nothing.
    let owner = (0x7_1748, 0x44);
    crate::win32::shares::with(|s| s.open(&host, owner, crate::win32::shares::FILE_SHARE_READ, 0)).unwrap();
    assert!(in_use(&ctx, "C:\\Dokumenty\\Żaba.txt", false));
    assert!(!in_use(&ctx, "C:\\Dokumenty\\obraz.bmp", false));
    for (flags, chosen) in [(0, false), (OFN_SHAREAWARE, true)] {
        let request = Request { wide: true, file: "C:\\Dokumenty\\".into(), flags: flags | OFN_EXPLORER, ..Request::default() };
        let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
        set_file_name(&ctx, dialog, "Żaba.txt");
        accept(&ctx, &mut memory, dialog);
        assert_eq!(!still_up(&ctx, dialog), chosen, "flags {flags:#x}");
    }

    // An Explorer-style hook: refuses (OFN_SHAREWARN) once, then
    // takes it (OFN_SHARENOWARN).
    ofn(&mut memory, true, "", "C:\\Dokumenty", 1);
    set_flags(&mut memory, OFN_EXPLORER | OFN_ENABLEHOOK | OFN_HIDEREADONLY);
    View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    {
        let (ctx, seen) = (ctx.clone(), seen.clone());
        memory.hook = Some(Box::new(move |memory: &mut Memory, [hwnd, msg, _wparam, lparam]| {
            if msg != WM_NOTIFY || notify_code(memory, lparam) != CDN_SHAREVIOLATION {
                return 0;
            }
            let file = memory.read_u32(lparam + 16).unwrap();
            seen.borrow_mut().push(read_text(memory, file, true));
            let answer = if seen.borrow().len() == 1 { OFN_SHAREWARN } else { 1 };
            controls::set_msg_result(&ctx, hwnd, answer);
            1
        }));
    }
    let request = read_request(&ctx, &mut memory, OFN, false, true);
    let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
    set_file_name(&ctx, dialog, "Żaba.txt");
    accept(&ctx, &mut memory, dialog);
    assert!(still_up(&ctx, dialog), "OFN_SHAREWARN: the warning, the dialog stays");
    accept(&ctx, &mut memory, dialog);
    assert_eq!(finish(&ctx, dialog).unwrap().paths, ["C:\\Dokumenty\\Żaba.txt"], "OFN_SHARENOWARN takes it");
    assert_eq!(*seen.borrow(), ["C:\\Dokumenty\\Żaba.txt", "C:\\Dokumenty\\Żaba.txt"]);

    // An old-style hook: SHAREVISTRING, lpstrFile the file.
    ofn(&mut memory, false, "", "C:\\Dokumenty", 1);
    set_flags(&mut memory, OFN_ENABLEHOOK | OFN_HIDEREADONLY);
    View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
    let share = user::register_message(&ctx, SHAREVISTRING);
    let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    {
        let heard = heard.clone();
        memory.hook = Some(Box::new(move |memory: &mut Memory, [_hwnd, msg, _wparam, lparam]| {
            if msg != share {
                return 0;
            }
            heard.borrow_mut().push((lparam, read_text(memory, FILE, false)));
            2
        }));
    }
    let request = read_request(&ctx, &mut memory, OFN, false, false);
    let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
    set_file_name(&ctx, dialog, "Żaba.txt");
    accept(&ctx, &mut memory, dialog);
    assert_eq!(finish(&ctx, dialog).unwrap().paths, ["C:\\Dokumenty\\Żaba.txt"], "OFN_SHAREFALLTHROUGH takes it");
    let named = unicode::ansi_to_string(&crate::win32::crt::path_out(&ctx, &memory, "C:\\Dokumenty\\Żaba.txt".as_bytes()));
    assert_eq!(*heard.borrow(), [(OFN, named)]);
    crate::win32::shares::with(|s| s.release(owner.0, None));
}

/// #748: CDM_GETFOLDERIDLIST gives the folder's item ID list (the
/// shell's, which SHGetPathFromIDList reads back), its size, copied
/// only when it fits.
#[test]
fn a_hook_gets_the_folders_item_id_list() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    let request = Request { wide: true, file: "C:\\Dokumenty\\Żółw\\".into(), flags: OFN_EXPLORER, ..Request::default() };
    let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
    let size = custom_message(&ctx, &mut memory, dialog, CDM_GETFOLDERIDLIST, 0, BUFFER).unwrap();
    assert!(size > 2);
    assert_eq!(memory.read_bytes(BUFFER, 4).unwrap(), [0; 4], "too small: nothing copied");
    assert_eq!(custom_message(&ctx, &mut memory, dialog, CDM_GETFOLDERIDLIST, size, BUFFER), Some(size));
    assert_eq!(crate::win32::shellfolder::pidl_path(&mut memory, BUFFER).as_deref(), Some("C:\\Dokumenty\\Żółw"));
}

/// An old-style DLGTEMPLATE at TEMPLATE (a popup, Windows 3.1's
/// controls by their ids): edt1, lst1 and lst2 owner-drawn as
/// Windows' own, stc1, cmb1, cmb2, OK, Cancel, chx1, and a static of
/// the program's (0x500).
fn old_template(memory: &mut Memory) {
    let items: [(u16, u16, u32, (i16, i16, i16, i16)); 10] = [
        (0x81, FILE_EDIT_ID as u16, WS_TABSTOP, (6, 16, 90, 12)),
        (0x83, FILE_LIST_ID as u16, LBS_NOTIFY | 0x10 | 0x40 | user::WS_VSCROLL, (6, 32, 90, 68)),
        (0x82, FOLDER_TEXT_ID as u16, 0, (110, 18, 92, 9)),
        (0x83, FOLDER_LIST_ID as u16, LBS_NOTIFY | 0x10 | 0x40 | user::WS_VSCROLL, (110, 32, 92, 68)),
        (0x85, TYPE_ID as u16, 0x3 | user::WS_VSCROLL, (6, 114, 90, 36)),
        (0x85, LOOK_IN_ID as u16, 0x3 | 0x10 | 0x200 | user::WS_VSCROLL, (110, 114, 92, 68)),
        (0x80, 1, WS_TABSTOP | 1, (208, 6, 50, 14)),
        (0x80, 2, WS_TABSTOP, (208, 24, 50, 14)),
        (0x80, READ_ONLY_ID as u16, 0x3, (208, 68, 50, 12)),
        (0x82, 0x500, 0, (6, 140, 60, 10)),
    ];
    let mut bytes = Vec::new();
    bytes.extend((WS_POPUP | user::WS_CAPTION | user::WS_SYSMENU).to_le_bytes());
    bytes.extend(0u32.to_le_bytes());
    bytes.extend((items.len() as u16).to_le_bytes());
    for v in [0i16, 0, 264, 160] {
        bytes.extend(v.to_le_bytes());
    }
    bytes.extend([0u8; 6]); // menu, class, title
    for (class, id, style, (x, y, cx, cy)) in items {
        while bytes.len() % 4 != 0 {
            bytes.push(0);
        }
        bytes.extend((WS_CHILD | WS_VISIBLE | style).to_le_bytes());
        bytes.extend(0u32.to_le_bytes());
        for v in [x, y, cx, cy] {
            bytes.extend(v.to_le_bytes());
        }
        bytes.extend(id.to_le_bytes());
        bytes.extend([0xFF, 0xFF]);
        bytes.extend(class.to_le_bytes());
        bytes.extend([0, 0, 0, 0]); // no text, no creation data
    }
    memory.write_bytes(TEMPLATE, &bytes);
}

/// The items of the list or combo `id` of `dialog`.
fn items_of(ctx: &ApiContext, dialog: u32, id: u32) -> Vec<String> {
    let list = controls::list_of(ctx, controls::dialog_item_of(ctx, dialog, id));
    ctx.shared.borrow().gui.window(list).unwrap().control.items.iter().map(|i| String::from_utf16_lossy(&controls::item_units(i))).collect()
}

/// #748: an old-style template (OFN_ENABLETEMPLATEHANDLE and a hook
/// without OFN_EXPLORER) is the whole dialog, as on Windows 3.1 and in Wine's
/// filedlg31.c: its controls found by their ids, lst1 the files, lst2
/// the folders and drives, cmb2 the drives, stc1 the folder, edt1 the
/// type's patterns; owner-drawn lists show their text; a folder
/// double-clicked in lst2 is gone into; a file picked in lst1 is
/// chosen. The old-style hook is its procedure as before.
#[test]
fn an_old_style_template_is_the_whole_dialog() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    old_template(&mut memory);
    ofn(&mut memory, true, "", "C:\\Dokumenty", 2);
    // (A template handle is old style with a hook, as in Wine's
    // is_win16_looks.)
    set_flags(&mut memory, OFN_ENABLETEMPLATEHANDLE | OFN_ENABLEHOOK | OFN_HIDEREADONLY);
    View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 2, TEMPLATE);
    View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
    let inits = std::rc::Rc::new(std::cell::Cell::new(0));
    {
        let inits = inits.clone();
        memory.hook = Some(Box::new(move |_memory: &mut Memory, [_hwnd, msg, _wparam, lparam]| {
            if msg == user::WM_INITDIALOG && lparam == OFN {
                inits.set(inits.get() + 1);
            }
            0
        }));
    }
    let request = read_request(&ctx, &mut memory, OFN, false, true);
    assert!(!request.explorer());
    let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
    assert_ne!(controls::dialog_item_of(&ctx, dialog, 0x500), 0, "the template's own static is the dialog's");
    assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().dlg_proc, HOOK, "the hook is its procedure");
    assert_eq!(inits.get(), 1, "WM_INITDIALOG once, with the OPENFILENAME");
    assert_eq!(ctx.shared.borrow().gui.window(dialog).unwrap().title, "Open");
    assert_eq!(items_of(&ctx, dialog, FILE_LIST_ID), ["notatki.TXT", "obraz.bmp", "Żaba.txt", "Zażółć gęślą.txt"]);
    let folders = items_of(&ctx, dialog, FOLDER_LIST_ID);
    assert_eq!(folders[..3], ["[..]", "[Żółw]", "[-c-]"]);
    assert!(items_of(&ctx, dialog, LOOK_IN_ID).contains(&"c:".to_string()));
    assert_eq!(items_of(&ctx, dialog, TYPE_ID), ["Pliki tekstowe — ż", "Wszystkie pliki"]);
    assert_eq!(file_name(&ctx, dialog), "*.*", "File name shows the type's patterns");
    let text = controls::dialog_item_of(&ctx, dialog, FOLDER_TEXT_ID);
    assert_eq!(ctx.shared.borrow().gui.window(text).unwrap().title, "c:\\dokumenty");
    let list = controls::dialog_item_of(&ctx, dialog, FILE_LIST_ID);
    assert_eq!(ctx.shared.borrow().gui.window(list).unwrap().style & OWNER_DRAWN, 0, "drawn as text");
    let check = controls::dialog_item_of(&ctx, dialog, READ_ONLY_ID);
    assert!(!ctx.shared.borrow().gui.window(check).unwrap().visible, "OFN_HIDEREADONLY hides chx1");

    // Into [Żółw] and back up.
    let folder_list = controls::dialog_item_of(&ctx, dialog, FOLDER_LIST_ID);
    user::send(&ctx, &mut memory, folder_list, 0x0186, 1, 0);
    command(&ctx, &mut memory, dialog, FOLDER_LIST_ID, LBN_DBLCLK);
    assert_eq!(folder(&ctx, dialog).as_deref(), Some("C:\\Dokumenty\\Żółw"));
    assert!(items_of(&ctx, dialog, FILE_LIST_ID).is_empty());
    user::send(&ctx, &mut memory, folder_list, 0x0186, 0, 0);
    command(&ctx, &mut memory, dialog, FOLDER_LIST_ID, LBN_DBLCLK);
    assert_eq!(folder(&ctx, dialog).as_deref(), Some("C:\\Dokumenty"));

    // Żaba.txt picked in lst1.
    user::send(&ctx, &mut memory, list, 0x0186, 2, 0);
    command(&ctx, &mut memory, dialog, FILE_LIST_ID, LBN_SELCHANGE);
    assert_eq!(file_name(&ctx, dialog), "Żaba.txt");
    accept(&ctx, &mut memory, dialog);
    assert_eq!(finish(&ctx, dialog).unwrap().paths, ["C:\\Dokumenty\\Żaba.txt"]);
    assert_eq!(read_back(&mut memory, FILE, true), "C:\\Dokumenty\\Żaba.txt");
}

/// #748: several files in the old style come back space-separated
/// with a name (or folder) that has a space as its 8.3 name, as
/// Windows gives them; the program opens them by those names.
#[test]
fn several_files_in_the_old_style_have_8_3_names_for_names_with_spaces() {
    let (ctx, drive) = context();
    std::fs::create_dir_all(drive.join("Moje pliki")).unwrap();
    for name in ["a b.txt", "c.txt"] {
        std::fs::write(drive.join("Moje pliki").join(name), b"x").unwrap();
    }
    for (wide, folder, names, expected) in [
        (true, "C:\\Dokumenty", ["obraz.bmp", "Zażółć gęślą.txt"], "C:\\Dokumenty obraz.bmp ZAZOLC~1.TXT"),
        (false, "C:\\Moje pliki", ["a b.txt", "c.txt"], "C:\\MOJEPL~1 AB~1.TXT c.txt"),
    ] {
        let mut memory = Memory::new(4);
        ofn(&mut memory, wide, "", folder, 2);
        set_flags(&mut memory, OFN_ALLOWMULTISELECT | OFN_HIDEREADONLY);
        let request = read_request(&ctx, &mut memory, OFN, false, wide);
        let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
        set_file_name(&ctx, dialog, &names.map(|n| format!("\"{n}\"")).join(" "));
        accept(&ctx, &mut memory, dialog);
        assert_eq!(finish(&ctx, dialog).map(|c| c.paths.len()), Some(2), "the choice keeps the long names");
        assert_eq!(read_back(&mut memory, FILE, wide), expected);
        assert_eq!(field(&mut memory, 14) as usize, expected.find(' ').unwrap() + 1, "nFileOffset past the short folder");
        // Each name, short, is the file.
        let mut parts = expected.split(' ');
        let short_folder = parts.next().unwrap();
        for (part, long) in parts.zip(names) {
            let host = crate::win32::crt::host_path_in(&ctx, format!("{short_folder}\\{part}").as_bytes()).unwrap();
            assert_eq!(host.file_name().unwrap().to_string_lossy(), long);
            assert!(host.is_file());
        }
    }
}

thread_local! {
    /// What the test's listener heard, and how it answers.
    static HEARD: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    static ANSWERS: std::cell::RefCell<Vec<(&'static str, u32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A listener (an item dialog's) that notes each event, answering as
/// ANSWERS says for its kind (once each), else 0.
fn listener(_ctx: &ApiContext, _memory: &mut dyn GuestMemory, key: u32, _dialog: u32, event: &Event<'_>) -> u32 {
    let (kind, said) = match event {
        Event::FolderChanging(folder) => ("FolderChanging", format!("FolderChanging {folder}")),
        Event::FolderChange => ("FolderChange", "FolderChange".to_string()),
        Event::SelectionChange => ("SelectionChange", "SelectionChange".to_string()),
        Event::TypeChange => ("TypeChange", "TypeChange".to_string()),
        Event::FileOk(choice) => ("FileOk", format!("FileOk {}", choice.paths.join("|"))),
        Event::Overwrite(path) => ("Overwrite", format!("Overwrite {path}")),
        Event::ShareViolation(path) => ("ShareViolation", format!("ShareViolation {path}")),
    };
    HEARD.with(|h| h.borrow_mut().push(format!("{key} {said}")));
    ANSWERS.with(|a| {
        let mut answers = a.borrow_mut();
        answers.iter().position(|(k, _)| *k == kind).map_or(0, |i| answers.remove(i).1)
    })
}

fn heard() -> Vec<String> {
    HEARD.with(|h| std::mem::take(&mut *h.borrow_mut()))
}

/// #749: the item dialog's listener hears the dialog while it is up:
/// its folder and type as it comes up, a type chosen, a selection, a
/// folder it may refuse to go into (OnFolderChanging), and the files
/// chosen, refusing them once (OnFileOk not S_OK): the dialog stays up
/// for another choice.
#[test]
fn an_item_dialogs_listener_hears_the_dialog_while_it_is_up() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    ofn(&mut memory, true, "", "C:\\Dokumenty", 1);
    set_flags(&mut memory, OFN_EXPLORER | OFN_HIDEREADONLY);
    heard();
    listen(&ctx, OFN, listener, 7);
    let request = read_request(&ctx, &mut memory, OFN, false, true);
    let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
    announce(&ctx, &mut memory, dialog);
    assert_eq!(heard(), ["7 FolderChanging C:\\Dokumenty", "7 FolderChange", "7 TypeChange"]);

    let types = controls::dialog_item_of(&ctx, dialog, TYPE_ID);
    user::send(&ctx, &mut memory, types, CB_SETCURSEL, 1, 0);
    command(&ctx, &mut memory, dialog, TYPE_ID, CBN_SELCHANGE);
    assert_eq!(type_index(&ctx, dialog), Some(2));
    let list = controls::dialog_item_of(&ctx, dialog, FILE_LIST_ID);
    user::send(&ctx, &mut memory, list, 0x0186, 4, 0);
    command(&ctx, &mut memory, dialog, FILE_LIST_ID, LBN_SELCHANGE);
    assert_eq!(heard(), ["7 TypeChange", "7 SelectionChange"]);

    // Into Żółw: refused once, then gone into.
    ANSWERS.with(|a| a.borrow_mut().push(("FolderChanging", 1)));
    set_file_name(&ctx, dialog, "Żółw");
    accept(&ctx, &mut memory, dialog);
    assert_eq!(folder(&ctx, dialog).as_deref(), Some("C:\\Dokumenty"), "OnFolderChanging refused it");
    set_file_name(&ctx, dialog, "Żółw");
    accept(&ctx, &mut memory, dialog);
    assert_eq!(folder(&ctx, dialog).as_deref(), Some("C:\\Dokumenty\\Żółw"));
    set_file_name(&ctx, dialog, "..");
    accept(&ctx, &mut memory, dialog);
    assert_eq!(
        heard(),
        [
            "7 FolderChanging C:\\Dokumenty\\Żółw",
            "7 FolderChanging C:\\Dokumenty\\Żółw",
            "7 FolderChange",
            "7 FolderChanging C:\\Dokumenty",
            "7 FolderChange"
        ]
    );

    // OnFileOk refuses once: the dialog stays up, lpstrFile already
    // written; then it is chosen.
    ANSWERS.with(|a| a.borrow_mut().push(("FileOk", 1)));
    set_file_name(&ctx, dialog, "Żaba.txt");
    accept(&ctx, &mut memory, dialog);
    assert!(still_up(&ctx, dialog), "OnFileOk refused it");
    assert_eq!(read_back(&mut memory, FILE, true), "C:\\Dokumenty\\Żaba.txt");
    set_file_name(&ctx, dialog, "obraz.bmp");
    accept(&ctx, &mut memory, dialog);
    assert_eq!(finish(&ctx, dialog).unwrap().paths, ["C:\\Dokumenty\\obraz.bmp"]);
    assert_eq!(heard(), ["7 FileOk C:\\Dokumenty\\Żaba.txt", "7 FileOk C:\\Dokumenty\\obraz.bmp"]);
}

/// #749: a name a sink gives while the dialog is up (Notepad++'s
/// OnTypeChange calls SetFileName as Save As comes up) is all
/// selected, so the name typed next replaces it rather than going in
/// front of it ("C:\\TEMP\\x.txtnew 2.txt").
#[test]
fn a_name_given_while_the_dialog_is_up_is_selected() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    ofn(&mut memory, true, "", "C:\\Dokumenty", 1);
    set_flags(&mut memory, OFN_EXPLORER | OFN_HIDEREADONLY);
    let request = read_request(&ctx, &mut memory, OFN, true, true);
    let (dialog, edit) = open(&ctx, &mut memory, &request, 0).unwrap();
    name_file(&ctx, &mut memory, dialog, "new 2.txt");
    let selection = user::send(&ctx, &mut memory, edit, 0x00B0, 0, 0);
    assert_eq!((selection & 0xFFFF, selection >> 16), (0, 9), "all of it selected");
}

/// #749: Save As over a file asks the listener first (OnOverwrite):
/// FDEOR_REFUSE keeps the dialog up, FDEOR_ACCEPT takes it without
/// asking, FDEOR_DEFAULT asks as usual; a file in use asks it too
/// (OnShareViolation): FDESVR_REFUSE keeps the dialog up without a
/// word, FDESVR_ACCEPT takes it.
#[test]
fn an_item_dialogs_listener_answers_for_overwriting_and_sharing() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    let host = host_folder(&ctx, "C:\\Dokumenty\\notatki.TXT").unwrap().to_string_lossy().into_owned();
    let owner = (0x7_1749, 0x48);
    crate::win32::shares::with(|s| s.open(&host, owner, crate::win32::shares::FILE_SHARE_READ, 0)).unwrap();
    for (kind, answer, name, up) in [
        ("Overwrite", 2, "Żaba.txt", true),
        ("Overwrite", 1, "Żaba.txt", false),
        ("Overwrite", 0, "Żaba.txt", false),
        ("ShareViolation", 2, "notatki.TXT", true),
        ("ShareViolation", 1, "notatki.TXT", false),
    ] {
        ofn(&mut memory, true, "", "C:\\Dokumenty", 2);
        set_flags(&mut memory, OFN_EXPLORER | OFN_HIDEREADONLY | OFN_OVERWRITEPROMPT);
        heard();
        listen(&ctx, OFN, listener, 9);
        ANSWERS.with(|a| *a.borrow_mut() = vec![(kind, answer)]);
        let request = read_request(&ctx, &mut memory, OFN, kind == "Overwrite", true);
        let (dialog, _) = open(&ctx, &mut memory, &request, 0).unwrap();
        set_file_name(&ctx, dialog, name);
        accept(&ctx, &mut memory, dialog);
        assert_eq!(still_up(&ctx, dialog), up, "{kind} {answer}");
        let path = format!("C:\\Dokumenty\\{name}");
        let mut expected = vec![format!("9 {kind} {path}")];
        if !up {
            expected.push(format!("9 FileOk {path}"));
        }
        assert_eq!(heard(), expected, "{kind} {answer}");
        finish(&ctx, dialog);
    }
    crate::win32::shares::with(|s| s.release(owner.0, None));
}

/// #893: what FILEDLG.EXE and FILEDLG32.EXE (filedlg.c until #1048)
/// printed for their `multi`, `idlist`, `reject`, `small` and `old`
/// cases, the lines Windows gives too: hooks that drive the dialog
/// themselves (CDM_SETCONTROLTEXT or SetDlgItemText of File name as
/// the dialog comes up, then OK), in a folder C:\FDTEST of a.txt,
/// b.txt and c.log, 32 and 64-bit. (Its other cases: `template` is
/// a_template_goes_below_the_standard_controls_or_around_stc32,
/// `readonly` a_read_only_file_is_refused_with_noreadonlyreturn,
/// `share` and `shareaware`
/// a_file_open_elsewhere_is_in_use_unless_shareaware, `old31`
/// an_old_style_template_is_the_whole_dialog and
/// several_files_in_the_old_style_have_8_3_names_for_names_with_spaces,
/// `item` an_item_dialogs_listener_hears_the_dialog_while_it_is_up and
/// the shell crate's file dialog tests.)
#[test]
fn hooks_that_drive_the_dialogs_get_what_the_filedlg_guest_got() {
    for ptr in [4, 8] {
        let (ctx, drive) = context();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        std::fs::create_dir_all(drive.join("FDTEST")).unwrap();
        for name in ["a.txt", "b.txt", "c.log"] {
            std::fs::write(drive.join("FDTEST").join(name), b"").unwrap();
        }
        let said = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let ofn_at = if ptr == 8 { 24 } else { 12 };
        // "a|b|": a NUL-separated list up to its empty string.
        fn list(memory: &mut Memory, va: u32, wide: bool) -> String {
            read_strings(memory, va, wide, 8).iter().map(|s| format!("{s}|")).collect()
        }

        // multi: GetOpenFileNameW, Explorer-style, several files.
        let mut memory = Memory::new(ptr);
        ofn(&mut memory, true, "", "C:\\FDTEST", 1);
        set_flags(&mut memory, OFN_EXPLORER | OFN_ENABLEHOOK | OFN_ALLOWMULTISELECT | OFN_FILEMUSTEXIST | OFN_HIDEREADONLY);
        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
        {
            let (ctx, said) = (ctx.clone(), said.clone());
            memory.hook = Some(Box::new(move |memory: &mut Memory, [hwnd, msg, _wparam, lparam]| {
                let say = |line: String| said.borrow_mut().push(line);
                let parent = ctx.shared.borrow().gui.window(hwnd).map(|w| w.parent).unwrap();
                if msg == user::WM_INITDIALOG {
                    say(format!("multi init-lparam-is-ofn {}", u32::from(lparam == OFN)));
                }
                if msg != WM_NOTIFY {
                    return 0;
                }
                match notify_code(memory, lparam) {
                    CDN_INITDONE => {
                        let from_parent = memory.read_u32(lparam) == Some(parent) && memory.read_u32(lparam + ofn_at) == Some(OFN);
                        say(format!("multi initdone-from-parent {}", u32::from(from_parent)));
                        let size = custom_message(&ctx, memory, parent, CDM_GETFOLDERPATH, 260, BUFFER).unwrap();
                        say(format!("multi folder-size {size:x}"));
                        say(format!("multi folder {}", read_text(memory, BUFFER, true)));
                        let size = custom_message(&ctx, memory, parent, CDM_GETFOLDERIDLIST, 0, 0).unwrap();
                        let copied = custom_message(&ctx, memory, parent, CDM_GETFOLDERIDLIST, 512, BUFFER).unwrap();
                        say(format!("idlist same-size {}", u32::from(size > 2 && size == copied)));
                        say(format!("idlist path {}", crate::win32::shellfolder::pidl_path(memory, BUFFER).unwrap_or_default()));
                        custom_message(&ctx, memory, parent, CDM_HIDECONTROL, TYPE_ID, 0);
                        let types = controls::dialog_item_of(&ctx, parent, TYPE_ID);
                        say(format!("multi types-visible {}", u32::from(ctx.shared.borrow().gui.window(types).unwrap().visible)));
                        memory.write_bytes(BUFFER, &encoded("\"a.txt\" \"b.txt\"", true));
                        custom_message(&ctx, memory, parent, CDM_SETCONTROLTEXT, FILE_EDIT_ID, BUFFER);
                    }
                    CDN_FOLDERCHANGE => say("multi folderchange 1".into()),
                    CDN_SELCHANGE => say("multi selchange 1".into()),
                    CDN_FILEOK => {
                        custom_message(&ctx, memory, parent, CDM_GETSPEC, 260, BUFFER);
                        say(format!("multi fileok-spec {}", read_text(memory, BUFFER, true)));
                        say(format!("multi fileok-file {}", list(memory, FILE, true)));
                    }
                    _ => {}
                }
                0
            }));
        }
        // (The guest posts IDOK from its hook; here Enter is typed.)
        type_and_enter(&ctx, "");
        let chosen = get_file_name(&ctx, &mut memory, OFN, false, true);
        let mut lines = std::mem::take(&mut *said.borrow_mut());
        lines.push(format!("multi result {chosen}"));
        lines.push(format!("multi file {}", list(&mut memory, FILE, true)));
        lines.push(format!("multi offset {:x}", field(&mut memory, 14)));
        lines.push(format!("multi pathmustexist {}", u32::from(field(&mut memory, 13) & OFN_PATHMUSTEXIST != 0)));
        lines.push(format!("multi cwd {}", String::from_utf8_lossy(&ctx.shared.borrow().current_dir)));
        assert_eq!(
            lines,
            [
                "multi init-lparam-is-ofn 1",
                "multi initdone-from-parent 1",
                "multi folder-size a",
                "multi folder C:\\FDTEST",
                "idlist same-size 1",
                "idlist path C:\\FDTEST",
                "multi types-visible 0",
                "multi folderchange 1",
                "multi selchange 1",
                "multi fileok-spec \"a.txt\" \"b.txt\"",
                "multi fileok-file C:\\FDTEST|a.txt|b.txt|",
                "multi result 1",
                "multi file C:\\FDTEST|a.txt|b.txt|",
                "multi offset a",
                "multi pathmustexist 1",
                "multi cwd C:\\FDTEST",
            ],
            "ptr {ptr}"
        );

        // reject: CDN_FILEOK refused once; OFN_NOCHANGEDIR.
        ctx.shared.borrow_mut().current_dir = b"C:\\".to_vec();
        let mut memory = Memory::new(ptr);
        ofn(&mut memory, true, "", "C:\\FDTEST", 1);
        set_flags(&mut memory, OFN_EXPLORER | OFN_ENABLEHOOK | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR | OFN_HIDEREADONLY);
        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
        let file_oks = std::rc::Rc::new(std::cell::Cell::new(0u32));
        {
            let (ctx, said, file_oks) = (ctx.clone(), said.clone(), file_oks.clone());
            memory.hook = Some(Box::new(move |memory: &mut Memory, [hwnd, msg, _wparam, lparam]| {
                if msg != WM_NOTIFY {
                    return 0;
                }
                let parent = ctx.shared.borrow().gui.window(hwnd).map(|w| w.parent).unwrap();
                let code = notify_code(memory, lparam);
                if code == CDN_INITDONE {
                    memory.write_bytes(BUFFER, &encoded("a", true));
                    custom_message(&ctx, memory, parent, CDM_SETCONTROLTEXT, FILE_EDIT_ID, BUFFER);
                }
                if code == CDN_FILEOK {
                    file_oks.set(file_oks.get() + 1);
                    if file_oks.get() == 1 {
                        said.borrow_mut().push("reject refused 1".into());
                        controls::set_msg_result(&ctx, hwnd, 1);
                        return 1;
                    }
                }
                0
            }));
        }
        keys(&ctx, "\n\n");
        let chosen = get_file_name(&ctx, &mut memory, OFN, false, true);
        let mut lines = std::mem::take(&mut *said.borrow_mut());
        lines.push(format!("reject result {chosen}"));
        lines.push(format!("reject fileoks {}", file_oks.get()));
        lines.push(format!("reject file {}", read_back(&mut memory, FILE, true)));
        lines.push(format!("reject offsets {:x}", field(&mut memory, 14) << 8 | field(&mut memory, 15)));
        lines.push(format!("reject cwd {}", String::from_utf8_lossy(&ctx.shared.borrow().current_dir)));
        assert_eq!(
            lines,
            ["reject refused 1", "reject result 1", "reject fileoks 2", "reject file C:\\FDTEST\\a.txt", "reject offsets a0c", "reject cwd C:\\"],
            "ptr {ptr}"
        );

        // small: GetSaveFileNameA with an lpstrFile of 8.
        let mut memory = Memory::new(ptr);
        ofn(&mut memory, false, "", "C:\\FDTEST", 0);
        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 8, 8);
        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 16, 0);
        set_flags(&mut memory, OFN_EXPLORER | OFN_ENABLEHOOK | OFN_HIDEREADONLY);
        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
        {
            let ctx = ctx.clone();
            memory.hook = Some(Box::new(move |memory: &mut Memory, [hwnd, msg, _wparam, lparam]| {
                if msg == WM_NOTIFY && notify_code(memory, lparam) == CDN_INITDONE {
                    let parent = ctx.shared.borrow().gui.window(hwnd).map(|w| w.parent).unwrap();
                    memory.write_bytes(BUFFER, &encoded("long_name.txt", false));
                    custom_message(&ctx, memory, parent, CDM_SETCONTROLTEXT, FILE_EDIT_ID, BUFFER);
                }
                0
            }));
        }
        type_and_enter(&ctx, "");
        let chosen = get_file_name(&ctx, &mut memory, OFN, true, false);
        let needed = u16::from_le_bytes(memory.read_bytes(FILE, 2).unwrap().try_into().unwrap());
        assert_eq!(
            [format!("small result {chosen}"), format!("small error {:x}", extended_error(&ctx)), format!("small needed {needed:x}")],
            ["small result 0", "small error 3003", "small needed 18"],
            "ptr {ptr}"
        );

        // old: GetOpenFileNameA, old style, its hook the procedure.
        let mut memory = Memory::new(ptr);
        ofn(&mut memory, false, "", "C:\\FDTEST", 2);
        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 16, 0);
        set_flags(&mut memory, OFN_ENABLEHOOK | OFN_ALLOWMULTISELECT | OFN_HIDEREADONLY);
        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
        let file_ok = user::register_message(&ctx, FILEOKSTRING);
        {
            let (ctx, said) = (ctx.clone(), said.clone());
            memory.hook = Some(Box::new(move |memory: &mut Memory, [hwnd, msg, _wparam, lparam]| {
                if msg == user::WM_INITDIALOG {
                    said.borrow_mut().push(format!("old init-lparam-is-ofn {}", u32::from(lparam == OFN)));
                    let path = custom_message(&ctx, memory, hwnd, CDM_GETFILEPATH, 0, 0).unwrap();
                    said.borrow_mut().push(format!("old getfilepath {path:x}"));
                    set_file_name(&ctx, hwnd, "\"a.txt\" \"c.log\"");
                    return 1;
                }
                if msg == file_ok {
                    said.borrow_mut().push(format!("old fileokstring {}", u32::from(lparam == OFN)));
                }
                0
            }));
        }
        type_and_enter(&ctx, "");
        let chosen = get_file_name(&ctx, &mut memory, OFN, false, false);
        let mut lines = std::mem::take(&mut *said.borrow_mut());
        lines.push(format!("old result {chosen}"));
        lines.push(format!("old file {}", read_back(&mut memory, FILE, false)));
        lines.push(format!("old offset {:x}", field(&mut memory, 14)));
        assert_eq!(
            lines,
            ["old init-lparam-is-ofn 1", "old getfilepath ffffffff", "old fileokstring 1", "old result 1", "old file C:\\FDTEST a.txt c.log", "old offset a"],
            "ptr {ptr}"
        );
    }
}

/// PDFsam's case (#2976): the file dialog on a second thread, Escape typed.
#[test]
fn a_file_dialog_on_a_second_thread_is_closed_by_the_script() {
    const ENOUGH: u32 = 200;

    struct Second {
        memory: crate::win32::nt6::testing::Sparse,
        turns: u32,
    }

    impl GuestMemory for Second {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn current_thread(&self) -> u32 {
            2
        }
        fn stopping(&self) -> bool {
            self.turns >= ENOUGH
        }
        fn park_thread(&mut self) -> bool {
            self.turns += 1;
            true
        }
    }

    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (1024, 768);
        shared.gui.script = Some(["w 2", "k 27", "w 1000"].iter().map(|s| s.to_string()).collect());
    }
    let mut memory = Second { memory: crate::win32::nt6::testing::Sparse::new(4), turns: 0 };
    let request = Request { flags: 0x0008_0000, ..Default::default() };
    assert!(run(&ctx, &mut memory, &request).is_none(), "cancelled");
    assert!(memory.turns < ENOUGH, "closed by Escape, not stopped");
    assert!(ctx.shared.borrow().gui.windows.is_empty(), "the dialog is gone");

    // #2998: with `OTW_PARALLEL_THREADS=1` the second thread is a worker
    // (`is_worker`, never parked on a host stack).
    struct Worker {
        memory: crate::win32::nt6::testing::Sparse,
        pumps: u32,
    }
    impl GuestMemory for Worker {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn current_thread(&self) -> u32 {
            2
        }
        fn is_worker(&self) -> bool {
            true
        }
        fn others_running(&self) -> bool {
            true
        }
        fn stopping(&self) -> bool {
            self.pumps >= ENOUGH
        }
        fn pump(&mut self, block: bool) {
            if block {
                self.pumps += 1;
            }
        }
    }
    ctx.shared.borrow_mut().gui.script = Some(["w 2", "k 27", "w 1000"].iter().map(|s| s.to_string()).collect());
    let mut worker = Worker { memory: crate::win32::nt6::testing::Sparse::new(4), pumps: 0 };
    assert!(run(&ctx, &mut worker, &request).is_none(), "cancelled on a worker thread");
    assert!(worker.pumps < ENOUGH, "closed by Escape on a worker, not stopped");
    assert!(ctx.shared.borrow().gui.windows.is_empty(), "the dialog is gone");
}
