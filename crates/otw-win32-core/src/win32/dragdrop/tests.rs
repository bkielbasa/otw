//! Tests of OLE drag and drop.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use std::{cell::RefCell, rc::Rc};

#[derive(Default)]
struct Bytes(std::collections::BTreeMap<u32, u8>, u32);

impl GuestMemory for Bytes {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.0.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        self.1
    }
}

type Code = Box<dyn FnMut(&mut Bytes, u64, &[u64]) -> u64>;

/// A process's memory whose guest code is `code` (COM methods by
/// address).
struct Guest {
    bytes: Bytes,
    code: Code,
    /// A desktop is there (the drag loop's timer runs).
    host: bool,
    /// What runs while the program waits (the desktop meanwhile).
    on_pump: Option<Box<dyn FnMut()>>,
}

impl GuestMemory for Guest {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.bytes.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.bytes.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.bytes.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.bytes.1
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        Some((self.code)(&mut self.bytes, u64::from(func), &wide) as u32)
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        Some((self.code)(&mut self.bytes, func, args))
    }
    fn has_host(&self) -> bool {
        self.host
    }
    fn pump(&mut self, _block: bool) {
        if let Some(f) = self.on_pump.as_mut() {
            f();
        }
    }
}

// The objects: an IDropSource, an IDropTarget and an IDataObject, each
// with its vtable after it; method i of each at BASE + i.
const SOURCE: u32 = 0x5000;
const TARGET: u32 = 0x6000;
const DATA: u32 = 0x7000;
const ENUM: u32 = 0x7800;
const STREAM: u32 = 0x7C00;
const SOURCE_CODE: u64 = 0x9000;
const TARGET_CODE: u64 = 0x9100;
const DATA_CODE: u64 = 0x9200;
const ENUM_CODE: u64 = 0x9300;
const STREAM_CODE: u64 = 0x9400;

fn objects(memory: &mut dyn GuestMemory) {
    let size = memory.ptr_size();
    for (object, base) in [(SOURCE, SOURCE_CODE), (TARGET, TARGET_CODE), (DATA, DATA_CODE), (ENUM, ENUM_CODE), (STREAM, STREAM_CODE)] {
        memory.write_ptr(object, u64::from(object + 0x40)).unwrap();
        for index in 0..12 {
            memory.write_ptr(object + 0x40 + size * index, base + u64::from(index)).unwrap();
        }
    }
}

/// A process with a 100 x 100 window 0x40 at (0, 0) whose input is
/// `input` (no script, no host), the pointer at (50, 50) with the left
/// button down.
fn process(input: &[RawInput]) -> ApiContext {
    // (No desktop: what an earlier test on this thread published goes.)
    with_screen(|s| *s = None);
    take_shell_drops();
    // OTW's own COM methods at addresses of their own.
    let builtin = DATA_METHODS.iter().enumerate().map(|(i, name)| (name.to_string(), 0x7F00_0000 + 0x10 * i as u32)).collect();
    let ctx = ApiContext { builtin: Rc::new(builtin), ..ApiContext::default() };
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x40, x: 0, y: 0, width: 100, height: 100, visible: true, ..Default::default() });
        shared.gui.script = Some(Default::default());
        shared.gui.cursor = (50, 50);
        shared.gui.keys[0x01] = 0x80;
        for event in input {
            shared.gui.push_input(*event);
        }
    }
    ctx
}

/// What the guest objects were called, in order: (method, the effect
/// given or asked about).
type Log = Rc<RefCell<Vec<(&'static str, u32)>>>;

/// The guest code: the source answers QueryContinueDrag from `answers`
/// (S_OK once they run out) and GiveFeedback with the default
/// cursors; the target sets each method's effect from `sets` and Drop
/// returns `drop_result`. The data object offers `files` (CF_HDROP) if
/// given.
fn guest(ptr: u32, log: &Log, answers: Vec<u32>, sets: u32, drop_result: u32, files: Option<Vec<u8>>, handle: u32) -> Guest {
    let offered = files.map(|block| vec![(CF_HDROP, block)]).unwrap_or_default();
    let handles = vec![handle; offered.len()];
    guest_offering(ptr, log, answers, sets, drop_result, offered, Vec::new(), handles)
}

/// Global memory of the process for each of `offered`'s formats.
fn globals(ctx: &ApiContext, offered: &[(u32, Vec<u8>)]) -> Vec<u32> {
    offered.iter().map(|(_, b)| ctx.shared.borrow_mut().heap.alloc(b.len().max(1) as u32).unwrap()).collect()
}

/// As [`guest`], the data object offering `offered` (format id, its
/// bytes, each in its global memory of `handles`) and, for
/// FileContents (lindex i), a stream of `streams[i]` read 5 bytes at
/// a time.
#[allow(clippy::too_many_arguments)]
fn guest_offering(ptr: u32, log: &Log, answers: Vec<u32>, sets: u32, drop_result: u32, offered: Vec<(u32, Vec<u8>)>, streams: Vec<Vec<u8>>, handles: Vec<u32>) -> Guest {
    let log = log.clone();
    let mut answers = answers.into_iter();
    let x64 = ptr == 8;
    let layout = OleLayout { x64 };
    let mut enumerated = 0;
    let mut reading: (Vec<u8>, usize) = (Vec::new(), 0);
    let mut memory = Guest {
        host: false,
        on_pump: None,
        bytes: Bytes(Default::default(), ptr),
        code: Box::new(move |bytes, func, args| {
            let effect_at = |args: &[u64], index: usize| args[index] as u32;
            match func {
                // IUnknown of each.
                f if f & 0xFF <= 2 => 1,
                // IDropSource::QueryContinueDrag(escape, keys).
                0x9003 => {
                    log.borrow_mut().push(("QueryContinueDrag", args[2] as u32));
                    answers.next().unwrap_or(S_OK) as u64
                }
                0x9004 => {
                    log.borrow_mut().push(("GiveFeedback", args[1] as u32));
                    DRAGDROP_S_USEDEFAULTCURSORS as u64
                }
                // IDropTarget: DragEnter(data, keys, pt, &effect),
                // DragOver(keys, pt, &effect), DragLeave, Drop.
                0x9103 | 0x9104 | 0x9106 => {
                    let name = match func {
                        0x9103 => "DragEnter",
                        0x9104 => "DragOver",
                        _ => "Drop",
                    };
                    // (A 64-bit POINTL is one argument.)
                    let at = match (func, x64) {
                        (0x9104, true) => 3,
                        (0x9104, false) => 4,
                        (_, true) => 4,
                        (_, false) => 5,
                    };
                    let cell = effect_at(args, at);
                    let given = bytes.read_u32(cell).unwrap();
                    log.borrow_mut().push((name, given));
                    bytes.write_u32(cell, sets);
                    if func == 0x9106 {
                        return drop_result as u64;
                    }
                    0
                }
                0x9105 => {
                    log.borrow_mut().push(("DragLeave", 0));
                    0
                }
                // IDataObject::GetData(format, medium): FileContents
                // as a stream (lindex the file), the others in global
                // memory.
                0x9203 => {
                    let (cf, tymed) = layout.read_formatetc(bytes, args[1] as u32);
                    let lindex = read_lindex(layout, bytes, args[1]);
                    match offered.iter().position(|(f, _)| *f == cf) {
                        Some(_) if !streams.is_empty() && tymed & TYMED_ISTREAM != 0 && lindex >= 0 => {
                            let Some(content) = streams.get(lindex as usize) else { return DV_E_FORMATETC as u64 };
                            log.borrow_mut().push(("FileContents", lindex as u32));
                            reading = (content.clone(), 0);
                            layout.write_medium(bytes, args[2] as u32, TYMED_ISTREAM, STREAM);
                            0
                        }
                        Some(index) => {
                            let at = handles[index];
                            bytes.write_bytes(at, &offered[index].1);
                            layout.write_medium(bytes, args[2] as u32, 1, at);
                            0
                        }
                        None => DV_E_FORMATETC as u64,
                    }
                }
                // QueryGetData(format).
                0x9205 => {
                    let (cf, _) = layout.read_formatetc(bytes, args[1] as u32);
                    if offered.iter().any(|(f, _)| *f == cf) { 0 } else { DV_E_FORMATETC as u64 }
                }
                // IStream::Read(buffer, count, &read).
                0x9403 => {
                    let (content, at) = &mut reading;
                    let n = (args[2] as usize).min(5).min(content.len() - *at);
                    bytes.write_bytes(args[1] as u32, &content[*at..*at + n]);
                    *at += n;
                    if args[3] != 0 {
                        bytes.write_u32(args[3] as u32, n as u32);
                    }
                    if n == 0 { 1 } else { 0 }
                }
                // EnumFormatEtc(direction, &enumerator).
                0x9208 => {
                    bytes.write_ptr(args[2] as u32, u64::from(ENUM));
                    0
                }
                // IEnumFORMATETC::Next(1, format, &fetched): each
                // format offered once (FileContents as a stream).
                0x9303 => {
                    let Some((cf, _)) = offered.get(enumerated) else {
                        bytes.write_u32(args[3] as u32, 0);
                        return 1;
                    };
                    enumerated += 1;
                    let tymed = if streams.is_empty() { 1 } else { 1 | TYMED_ISTREAM };
                    bytes.write_bytes(args[2] as u32, &layout.formatetc(*cf, tymed));
                    bytes.write_u32(args[3] as u32, 1);
                    0
                }
                _ => 0x8000_4001,
            }
        }),
    };
    objects(&mut memory);
    memory
}

fn moves(n: usize) -> Vec<RawInput> {
    (0..n).map(|i| RawInput::Move { x: 50 + i as i32, y: 50 }).collect()
}

fn calls(log: &Log) -> Vec<(&'static str, u32)> {
    log.borrow().clone()
}

/// DoDragDrop over window 0x40 with the target registered: its result
/// and effect.
fn drag(ctx: &ApiContext, memory: &mut Guest, allowed: u32) -> (u32, u32) {
    assert_eq!(register(ctx, memory, 0x40, u64::from(TARGET)), S_OK);
    let result = do_drag_drop(ctx, memory, DATA, Some(SOURCE), allowed, 0x400);
    (result, memory.read_u32(0x400).unwrap())
}

const COPY: u32 = DROPEFFECT_COPY;
const MOVE: u32 = DROPEFFECT_MOVE;

#[test]
fn a_drop_at_once_enters_then_drops_as_ole32s_tests_expect() {
    // Wine's ole32 dragdrop tests, sequence 1: the first
    // QueryContinueDrag drops; the target's Drop result comes back.
    let log = Log::default();
    let ctx = process(&[]);
    let mut memory = guest(4, &log, vec![DRAGDROP_S_DROP], COPY, 0xBEEF_BEEF, None, 0);
    assert_eq!(drag(&ctx, &mut memory, COPY), (0xBEEF_BEEF, COPY));
    assert_eq!(calls(&log), [("QueryContinueDrag", MK_LBUTTON), ("DragEnter", COPY), ("GiveFeedback", COPY), ("Drop", COPY)]);
    // As above, no effects allowed: nothing dropped, the target left.
    let log = Log::default();
    let ctx = process(&[]);
    let mut memory = guest(4, &log, vec![DRAGDROP_S_DROP], COPY, 0, None, 0);
    assert_eq!(drag(&ctx, &mut memory, 0), (DRAGDROP_S_DROP, 0));
    assert_eq!(calls(&log), [("QueryContinueDrag", MK_LBUTTON), ("DragEnter", 0), ("GiveFeedback", 0), ("DragLeave", 0)]);
}

#[test]
fn a_drag_goes_over_the_target_until_the_source_drops() {
    // Sequence 4: two rounds of S_OK (an input between each), then a
    // drop.
    let log = Log::default();
    let ctx = process(&moves(2));
    let mut memory = guest(4, &log, vec![S_OK, S_OK, DRAGDROP_S_DROP], COPY, S_OK, None, 0);
    assert_eq!(drag(&ctx, &mut memory, COPY | MOVE), (DRAGDROP_S_DROP, COPY));
    assert_eq!(
        calls(&log),
        [
            ("QueryContinueDrag", MK_LBUTTON),
            ("DragEnter", COPY | MOVE),
            ("GiveFeedback", COPY),
            ("DragOver", COPY | MOVE),
            ("GiveFeedback", COPY),
            ("QueryContinueDrag", MK_LBUTTON),
            ("DragOver", COPY | MOVE),
            ("GiveFeedback", COPY),
            ("QueryContinueDrag", MK_LBUTTON),
            ("Drop", COPY | MOVE),
        ]
    );
    // While it went on the pointer was OLE's copy cursor; it is the
    // program's own again after.
    assert_eq!(ctx.shared.borrow().gui.shown.cursor(), Shape::Arrow);
    assert!(!ctx.shared.borrow().gui.shown.in_drag());
}

#[test]
fn a_cancelled_or_failed_drag_leaves_the_target() {
    for (answer, result) in [(DRAGDROP_S_CANCEL, DRAGDROP_S_CANCEL), (0x8000_4005, 0x8000_4005)] {
        let log = Log::default();
        let ctx = process(&moves(2));
        let mut memory = guest(4, &log, vec![S_OK, S_OK, answer], COPY, S_OK, None, 0);
        assert_eq!(drag(&ctx, &mut memory, COPY | MOVE), (result, 0));
        let names: Vec<&str> = calls(&log).iter().map(|c| c.0).collect();
        assert_eq!(names[names.len() - 2..], ["QueryContinueDrag", "DragLeave"]);
        assert!(!names.contains(&"Drop"));
    }
    // Cancelled at once: nothing more.
    let log = Log::default();
    let ctx = process(&[]);
    let mut memory = guest(4, &log, vec![DRAGDROP_S_CANCEL], COPY, S_OK, None, 0);
    assert_eq!(drag(&ctx, &mut memory, COPY | MOVE), (DRAGDROP_S_CANCEL, 0));
    assert_eq!(calls(&log), [("QueryContinueDrag", MK_LBUTTON)]);
}

#[test]
fn esc_and_the_released_button_reach_the_source() {
    // The source sees Esc pressed, and the key state without the
    // button once it is let go.
    let log = Log::default();
    let ctx = process(&[RawInput::Key { vk: 0x10, down: true, ch: None, origin: None, given: None }, RawInput::Key { vk: 0x1B, down: true, ch: None, origin: None, given: None }]);
    let mut memory = guest(4, &log, vec![S_OK, S_OK, DRAGDROP_S_CANCEL], COPY, S_OK, None, 0);
    drag(&ctx, &mut memory, COPY);
    let asked: Vec<u32> = calls(&log).iter().filter(|c| c.0 == "QueryContinueDrag").map(|c| c.1).collect();
    assert_eq!(asked, [MK_LBUTTON, MK_LBUTTON | MK_SHIFT, MK_LBUTTON | MK_SHIFT]);
    let log = Log::default();
    let ctx = process(&[RawInput::Button { x: 60, y: 60, button: 0, down: false }]);
    let mut memory = guest(4, &log, vec![S_OK, DRAGDROP_S_DROP], COPY, S_OK, None, 0);
    drag(&ctx, &mut memory, COPY);
    let asked: Vec<u32> = calls(&log).iter().filter(|c| c.0 == "QueryContinueDrag").map(|c| c.1).collect();
    assert_eq!(asked, [MK_LBUTTON, 0]);
}

#[test]
fn a_64_bit_target_gets_its_point_in_one_register() {
    let log = Log::default();
    let ctx = process(&[]);
    let seen = Rc::new(RefCell::new(None));
    let mut memory = guest(8, &log, vec![DRAGDROP_S_DROP], COPY, S_OK, None, 0);
    let inner = std::mem::replace(&mut memory.code, Box::new(|_, _, _| 0));
    let seen2 = seen.clone();
    let mut inner = inner;
    memory.code = Box::new(move |bytes, func, args| {
        if func == 0x9103 {
            *seen2.borrow_mut() = Some(args[3]);
        }
        inner(bytes, func, args)
    });
    assert_eq!(drag(&ctx, &mut memory, COPY), (DRAGDROP_S_DROP, COPY));
    assert_eq!(*seen.borrow(), Some(50 | (50 << 32)), "POINTL {{ 50, 50 }} packed");
}

/// What Qt 6's editor does when text is dragged inside it (NotepadNext,
/// 64-bit, #516): its source goes on (S_OK) while the button is held
/// and drops when QueryContinueDrag's keys come without it; its own
/// window's target answers each call with a move. DoDragDrop's effect
/// is then the move, by which Qt takes the text out of where it was.
#[test]
fn a_64_bit_program_dragging_inside_its_own_window_is_told_its_target_moved() {
    let log = Log::default();
    let ctx = process(&[RawInput::Move { x: 56, y: 50 }, RawInput::Move { x: 70, y: 51 }, RawInput::Button { x: 70, y: 51, button: 0, down: false }]);
    let mut memory = guest(8, &log, vec![S_OK, S_OK, S_OK, DRAGDROP_S_DROP], MOVE, S_OK, None, 0);
    assert_eq!(drag(&ctx, &mut memory, COPY | MOVE), (DRAGDROP_S_DROP, MOVE));
    assert_eq!(
        calls(&log),
        [
            ("QueryContinueDrag", MK_LBUTTON),
            ("DragEnter", COPY | MOVE),
            ("GiveFeedback", MOVE),
            ("DragOver", COPY | MOVE),
            ("GiveFeedback", MOVE),
            ("QueryContinueDrag", MK_LBUTTON),
            ("DragOver", COPY | MOVE),
            ("GiveFeedback", MOVE),
            ("QueryContinueDrag", MK_LBUTTON),
            ("DragOver", COPY | MOVE),
            ("GiveFeedback", MOVE),
            // The button let go: the source drops.
            ("QueryContinueDrag", 0),
            ("Drop", COPY | MOVE),
        ]
    );
    assert!(!ctx.shared.borrow().gui.shown.in_drag());
}

#[test]
fn a_window_that_takes_files_the_old_way_gets_them_dropped() {
    // No drop target, DragAcceptFiles: a drag carrying CF_HDROP is a
    // copy, and the drop is WM_DROPFILES with the files.
    let log = Log::default();
    let ctx = process(&[]);
    clipboard::drag_accept_files(&ctx, 0x40, true);
    let handle = ctx.shared.borrow_mut().heap.alloc(256).unwrap();
    let block = clipboard::dropfiles(&["C:\\a.txt"], (0, 0), true);
    let mut memory = guest(4, &log, vec![DRAGDROP_S_DROP], COPY, S_OK, Some(block), handle);
    let result = do_drag_drop(&ctx, &mut memory, DATA, Some(SOURCE), COPY | MOVE, 0x400);
    assert_eq!((result, memory.read_u32(0x400).unwrap()), (DRAGDROP_S_DROP, COPY));
    let posted = ctx.shared.borrow().gui.posted.iter().find(|m| m.message == clipboard::WM_DROPFILES).map(|m| (m.hwnd, m.wparam));
    let (hwnd, drop) = posted.expect("WM_DROPFILES");
    assert_eq!(hwnd, 0x40);
    assert_eq!(clipboard::drag_query_file(&ctx, &mut memory, drop, u32::MAX, 0, 0, true), 1);
    assert_eq!(clipboard::drag_query_point(&ctx, &mut memory, drop, 0x500), 1);
    assert_eq!(memory.read_bytes(0x500, 8).unwrap(), [50, 0, 0, 0, 50, 0, 0, 0]);
    // Without files to drop: no target.
    let log = Log::default();
    let ctx = process(&[]);
    clipboard::drag_accept_files(&ctx, 0x40, true);
    let mut memory = guest(4, &log, vec![DRAGDROP_S_DROP], COPY, S_OK, None, 0);
    assert_eq!(do_drag_drop(&ctx, &mut memory, DATA, Some(SOURCE), COPY, 0x400), DRAGDROP_S_DROP);
    assert_eq!(memory.read_u32(0x400), Some(0));
    assert_eq!(calls(&log), [("QueryContinueDrag", MK_LBUTTON), ("GiveFeedback", 0)]);
}

#[test]
fn a_child_window_is_dropped_on_through_its_parents_target() {
    let log = Log::default();
    let ctx = process(&[]);
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, parent: 0x40, style: crate::win32::user::WS_CHILD, x: 10, y: 10, width: 80, height: 80, visible: true, ..Default::default() });
    assert_eq!(local_at(&ctx, None, (50, 50), false), (0x20, Local::None));
    let mut memory = guest(4, &log, vec![DRAGDROP_S_DROP], COPY, S_OK, None, 0);
    assert_eq!(drag(&ctx, &mut memory, COPY), (DRAGDROP_S_DROP, COPY));
    assert_eq!(local_at(&ctx, None, (50, 50), false), (0x20, Local::Ole { hwnd: 0x40, target: u64::from(TARGET) }));
    assert!(calls(&log).iter().any(|c| c.0 == "Drop"));
    // Off every window: no target at all.
    assert_eq!(local_at(&ctx, None, (500, 500), false), (0, Local::None));
}

#[test]
fn the_shells_effect_follows_explorers_keys() {
    let all = COPY | MOVE | DROPEFFECT_LINK;
    assert_eq!(shell_effect(0, all), MOVE);
    assert_eq!(shell_effect(MK_CONTROL, all), COPY);
    assert_eq!(shell_effect(MK_SHIFT, all), MOVE);
    assert_eq!(shell_effect(MK_CONTROL | MK_SHIFT, all), DROPEFFECT_LINK);
    assert_eq!(shell_effect(MK_ALT, all), DROPEFFECT_LINK);
    // What the source allows: copy when it cannot be moved; a key
    // asking for what it does not allow, nothing.
    assert_eq!(shell_effect(0, COPY), COPY);
    assert_eq!(shell_effect(MK_SHIFT, COPY), 0);
    assert_eq!(shell_effect(0, 0), 0);
    assert_eq!(cursor_for(COPY | MOVE), Shape::DragMove);
    assert_eq!(cursor_for(COPY | DROPEFFECT_LINK), Shape::DragCopy);
    assert_eq!(cursor_for(DROPEFFECT_LINK), Shape::DragLink);
    assert_eq!(cursor_for(0), Shape::No);
    for shape in [Shape::DragMove, Shape::DragCopy, Shape::DragLink] {
        assert_eq!(Shape::of_handle(shape.handle()), shape);
        assert!(shape.image().is_some());
    }
    let mut keys = vec![0u8; 256];
    keys[0x01] = 0x80;
    keys[0x11] = 0x80;
    keys[0x12] = 0x81;
    assert_eq!(key_state(&keys), MK_LBUTTON | MK_CONTROL | MK_ALT);
}

#[test]
fn a_payload_crosses_processes_whole() {
    let payload = Payload {
        session: 7,
        at: (-3, 900),
        keys: MK_LBUTTON | MK_CONTROL,
        allowed: COPY | MOVE,
        entries: vec![(ClipFormat::Standard(13), vec![b'h', 0, b'i', 0, 0, 0]), (ClipFormat::Named("HTML Format".into()), b"<b>".to_vec())],
    };
    assert_eq!(Payload::decode(&payload.encode()), Some(payload.clone()));
    assert_eq!(Payload::decode(&payload.encode()[..20]), None, "cut short");
    assert!(is_drag_message(DRAG_ENTER) && is_drag_message(DROP_FILES) && !is_drag_message(0x0233));
}

fn view(pid: u32, windows: &[(u32, Rect)]) -> View {
    let mut gui = crate::win32::GuiState::default();
    for &(hwnd, r) in windows {
        gui.windows.push(crate::win32::GuestWindow { hwnd, x: r.left, y: r.top, width: r.width(), height: r.height(), visible: true, ..Default::default() });
    }
    let mut view = View::of(&gui, false);
    view.pid = pid;
    view
}

#[test]
fn what_is_under_the_pointer_comes_from_the_desktops_screen() {
    let screen = Screen {
        // Program 1 behind program 2, which has two windows.
        views: vec![view(1, &[(0x40, Rect::new(0, 0, 300, 300))]), view(2, &[(0x20, Rect::new(100, 100, 200, 200)), (0x30, Rect::new(150, 150, 250, 250))])],
        shell: ShellPlaces {
            over: vec![(Rect::new(0, 700, 1000, 730), false), (Rect::new(250, 0, 400, 50), true)],
            under: vec![(Rect::new(500, 0, 700, 300), true)],
            desktop: true,
        },
    };
    assert_eq!(locate(&screen, 50, 50), Over::Program { pid: 1, hwnd: 0x40 });
    assert_eq!(locate(&screen, 120, 120), Over::Program { pid: 2, hwnd: 0x20 });
    assert_eq!(locate(&screen, 160, 160), Over::Program { pid: 2, hwnd: 0x30 });
    assert_eq!(locate(&screen, 260, 20), Over::Shell, "the folder window in front");
    assert_eq!(locate(&screen, 10, 710), Over::Nothing, "the taskbar");
    assert_eq!(locate(&screen, 600, 100), Over::Shell, "the folder window behind, no program over it");
    assert_eq!(locate(&screen, 900, 500), Over::Shell, "the desktop");
    let screen = Screen { shell: ShellPlaces { desktop: false, ..screen.shell.clone() }, ..screen };
    assert_eq!(locate(&screen, 900, 500), Over::Nothing);
}

#[test]
fn files_dragged_onto_the_shell_are_handed_to_it() {
    // A program's drag of files over the desktop: the shell's effect,
    // and on the drop the files go to the desktop's queue.
    let log = Log::default();
    let ctx = process(&moves(1));
    publish_screen(Screen { views: Vec::new(), shell: ShellPlaces { desktop: true, ..Default::default() } });
    let handle = ctx.shared.borrow_mut().heap.alloc(256).unwrap();
    let block = clipboard::dropfiles(&["C:\\a.txt"], (0, 0), true);
    let mut memory = guest(4, &log, vec![S_OK, DRAGDROP_S_DROP], COPY, S_OK, Some(block), handle);
    let result = do_drag_drop(&ctx, &mut memory, DATA, Some(SOURCE), COPY | MOVE, 0x400);
    assert_eq!((result, memory.read_u32(0x400).unwrap()), (DRAGDROP_S_DROP, MOVE));
    let drops = take_shell_drops();
    assert_eq!(drops.len(), 1);
    assert_eq!((drops[0].at, drops[0].effect), ((50, 50), MOVE));
    assert_eq!(files_of(&drops[0].entries), ["C:\\a.txt"]);
    // The source heard the move it would be.
    assert!(calls(&log).contains(&("GiveFeedback", MOVE)));
    // Nothing the shell takes (a format of the program's own): no drop.
    let log = Log::default();
    let ctx = process(&[]);
    publish_screen(Screen { views: Vec::new(), shell: ShellPlaces { desktop: true, ..Default::default() } });
    let own = clipboard::id_of(&ctx, &ClipFormat::Named("application/x-qt-image".into()));
    let offered = vec![(own, b"x".to_vec())];
    let handles = globals(&ctx, &offered);
    let mut memory = guest_offering(4, &log, vec![DRAGDROP_S_DROP], COPY, S_OK, offered, Vec::new(), handles);
    assert_eq!(do_drag_drop(&ctx, &mut memory, DATA, Some(SOURCE), COPY | MOVE, 0x400), DRAGDROP_S_DROP);
    assert_eq!(memory.read_u32(0x400), Some(0));
    assert!(take_shell_drops().is_empty());
}

#[test]
fn another_programs_drag_runs_this_ones_target_with_a_copy_of_the_data() {
    // The target's side: DRAG_ENTER with what the source offers, OVER,
    // DROP; its target gets a data object answering with the copy.
    let log = Log::default();
    let ctx = process(&[]);
    let mut memory = guest(4, &log, vec![], COPY, S_OK, None, 0);
    assert_eq!(register(&ctx, &mut memory, 0x40, u64::from(TARGET)), S_OK);
    let text: Vec<u8> = "hi".encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
    let message = |memory: &mut Guest, message: u32, payload: &Payload| {
        let bytes = payload.encode();
        memory.write_bytes(0x3000, &bytes).unwrap();
        serve(&ctx, memory, 0x40, message, bytes.len() as u32, 0x3000)
    };
    let enter = Payload { session: 9, at: (40, 40), keys: MK_LBUTTON, allowed: COPY | MOVE, entries: vec![(ClipFormat::Standard(13), text)] };
    assert_eq!(message(&mut memory, DRAG_ENTER, &enter), COPY);
    let object = ctx.shared.borrow_mut().ext.get_mut::<Served>().object;
    assert_ne!(object, 0);
    // Its vtable: IDataObject's twelve methods, each one OTW's (Qt's
    // drop target called past an empty one and crashed at 0x1).
    let vtable = memory.read_u32(object).unwrap();
    let slots: Vec<u32> = (0..12).map(|i| memory.read_u32(vtable + 4 * i).unwrap()).collect();
    let names: Vec<u32> = DATA_METHODS.iter().map(|name| ctx.builtin_proc(name)).collect();
    assert!(names.iter().all(|&n| n != 0));
    assert_eq!(slots, names);
    // The copy answers as the source would, CF_TEXT made from Unicode.
    memory.write_bytes(0x3800, &OleLayout { x64: false }.formatetc(1, 1)).unwrap();
    assert_eq!(data_method(&ctx, &mut memory, "GetData", &[object, 0x3800, 0x3900]), S_OK);
    let handle = memory.read_u32(0x3904).unwrap();
    assert_eq!(memory.read_bytes(handle, 3).unwrap(), b"hi\0");
    memory.write_bytes(0x3800, &OleLayout { x64: false }.formatetc(CF_HDROP, 1)).unwrap();
    assert_eq!(data_method(&ctx, &mut memory, "QueryGetData", &[object, 0x3800]), DV_E_FORMATETC);
    let over = Payload { entries: Vec::new(), at: (45, 45), ..enter.clone() };
    assert_eq!(message(&mut memory, DRAG_OVER, &over), COPY);
    assert_eq!(message(&mut memory, DRAG_OVER, &Payload { session: 8, ..over.clone() }), NO_TARGET, "another drag");
    assert_eq!(message(&mut memory, DRAG_DROP, &over), COPY);
    assert_eq!(calls(&log).iter().map(|c| c.0).collect::<Vec<_>>(), ["DragEnter", "DragOver", "Drop"]);
    assert_eq!(ctx.shared.borrow_mut().ext.get_mut::<Served>().object, 0, "let go of");
    // Off its windows: no target.
    assert_eq!(message(&mut memory, DRAG_ENTER, &Payload { at: (500, 500), ..enter }), NO_TARGET);
}

#[test]
fn the_shells_files_dropped_on_an_old_style_window_arrive_as_wm_dropfiles() {
    let ctx = process(&[]);
    ctx.shared.borrow_mut().gui.windows.iter_mut().find(|w| w.hwnd == 0x40).unwrap().x = 100;
    clipboard::drag_accept_files(&ctx, 0x40, true);
    let mut memory = Bytes(Default::default(), 4);
    let payload = Payload { session: 0, at: (130, 20), keys: 0, allowed: COPY | MOVE, entries: file_entries(&["C:\\My Documents\\Zażółć.txt"]) }.encode();
    memory.write_bytes(0x3000, &payload).unwrap();
    assert_eq!(serve(&ctx, &mut memory, 0x40, DROP_FILES, payload.len() as u32, 0x3000), COPY);
    let drop = ctx.shared.borrow().gui.posted.iter().find(|m| m.message == clipboard::WM_DROPFILES).map(|m| m.wparam).expect("WM_DROPFILES");
    let size = ctx.shared.borrow().heap.size_of(drop).unwrap();
    let (names, point) = clipboard::dropped_files(&memory.read_bytes(drop, size as usize).unwrap());
    assert_eq!(String::from_utf16_lossy(&names[0]), "C:\\My Documents\\Zażółć.txt");
    assert_eq!(point, (30, 20), "in its client area");
}

/// The formats Firefox 146 offered for its logo dragged in a VM
/// (#662): its picture, the file it makes for it (CF_HDROP), and the
/// same as a file that is not on a disk.
fn firefox_picture(ctx: &ApiContext, with_file: bool) -> Vec<(ClipFormat, Vec<u8>)> {
    let png = Virtual { name: "logo.png".into(), dir: false, size: Some(9), written: None };
    let mut entries = vec![
        (ClipFormat::Named("text/x-moz-url".into()), "about:logo".encode_utf16().flat_map(u16::to_le_bytes).collect()),
        (ClipFormat::Named(FILE_DESCRIPTOR_W.into()), file_group_descriptor(&[png])),
        (ClipFormat::Named("UniformResourceLocatorW".into()), "about:logo\0".encode_utf16().flat_map(u16::to_le_bytes).collect()),
        (ClipFormat::Named("HTML Format".into()), b"Version:0.9".to_vec()),
        (ClipFormat::Standard(clipboard::CF_UNICODETEXT), "about:logo\0".encode_utf16().flat_map(u16::to_le_bytes).collect()),
        (ClipFormat::Named("PNG".into()), b"\x89PNG....".to_vec()),
        (ClipFormat::Standard(clipboard::CF_DIB), vec![0; 48]),
    ];
    if with_file {
        entries.push((ClipFormat::Standard(CF_HDROP), clipboard::dropfiles(&["C:\\Users\\a\\AppData\\Local\\Temp\\logo.png"], (0, 0), true)));
        entries.push((ClipFormat::Named("Preferred DropEffect".into()), DROPEFFECT_MOVE.to_le_bytes().to_vec()));
    }
    let _ = ctx;
    entries
}

#[test]
fn the_shell_takes_files_then_files_not_on_a_disk_then_a_picture_then_text() {
    let ctx = process(&[]);
    let all = COPY | MOVE | DROPEFFECT_LINK;
    // Firefox's picture: its file first, moved from where Firefox
    // made it (as Explorer takes it).
    let takes = shell_takes(&firefox_picture(&ctx, true));
    assert_eq!(takes, ShellTakes::Files(vec!["C:\\Users\\a\\AppData\\Local\\Temp\\logo.png".into()]));
    assert_eq!(shell_drop_effect(&takes, 0, all), MOVE);
    // Without it: the file that is not on a disk, copied (the source
    // keeps it), whatever the keys.
    let takes = shell_takes(&firefox_picture(&ctx, false));
    assert_eq!(takes, ShellTakes::Virtual(vec![Virtual { name: "logo.png".into(), dir: false, size: Some(9), written: None }]));
    assert_eq!(shell_drop_effect(&takes, 0, all), COPY);
    assert_eq!(shell_drop_effect(&takes, MK_SHIFT, all), COPY);
    assert_eq!(shell_drop_effect(&takes, 0, MOVE), 0, "a source that only lets it be moved");
    // A picture alone.
    let dib = vec![(ClipFormat::Standard(clipboard::CF_DIB), vec![0; 48])];
    assert_eq!(shell_takes(&dib), ShellTakes::Picture);
    // Firefox's selected text: its Unicode text (not the HTML).
    let text: Vec<u8> = "The Beast continued its studies\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let selection = vec![
        (ClipFormat::Named("text/_moz_htmlcontext".into()), b"<html>".to_vec()),
        (ClipFormat::Named("HTML Format".into()), b"Version:0.9".to_vec()),
        (ClipFormat::Standard(clipboard::CF_UNICODETEXT), text),
        (ClipFormat::Standard(clipboard::CF_TEXT), b"The Beast continued its studies\0".to_vec()),
    ];
    let takes = shell_takes(&selection);
    assert_eq!(takes, ShellTakes::Text("The Beast continued its studies".into()));
    assert_eq!(shell_drop_effect(&takes, 0, COPY | MOVE), COPY, "copied: the program keeps its text");
    // ANSI text alone; blank text is nothing.
    assert_eq!(shell_takes(&[(ClipFormat::Standard(clipboard::CF_TEXT), b"caf\xe9\0".to_vec())]), ShellTakes::Text("caf\u{e9}".into()));
    assert_eq!(shell_takes(&[(ClipFormat::Standard(clipboard::CF_TEXT), b"  \r\n\0".to_vec())]), ShellTakes::Nothing);
    assert_eq!(shell_drop_effect(&ShellTakes::Nothing, 0, all), 0);
}

#[test]
fn a_file_group_descriptor_names_files_and_folders_in_either_form() {
    let files = vec![
        Virtual { name: "Album".into(), dir: true, size: None, written: None },
        Virtual { name: "Album\\Zażółć.png".into(), dir: false, size: Some(5_000_000_000), written: Some(0x01DB_0000_1234_5678) },
    ];
    let bytes = file_group_descriptor(&files);
    assert_eq!(bytes.len(), 4 + 2 * 592);
    assert_eq!(virtual_files(&[(ClipFormat::Named(FILE_DESCRIPTOR_W.into()), bytes)]), files);
    // FILEGROUPDESCRIPTORA: FD_FILESIZE alone, the name in the code page.
    let mut ansi = 1u32.to_le_bytes().to_vec();
    let mut d = vec![0u8; 332];
    d[0..4].copy_from_slice(&FD_FILESIZE.to_le_bytes());
    d[68..72].copy_from_slice(&42u32.to_le_bytes());
    d[72..80].copy_from_slice(b"note.txt");
    ansi.extend_from_slice(&d);
    assert_eq!(virtual_files(&[(ClipFormat::Named(FILE_DESCRIPTOR_A.into()), ansi)]), [Virtual { name: "note.txt".into(), dir: false, size: Some(42), written: None }]);
    // Cut short: the files that are whole.
    let short = file_group_descriptor(&files)[..4 + 592 + 10].to_vec();
    assert_eq!(virtual_files(&[(ClipFormat::Named(FILE_DESCRIPTOR_W.into()), short)]).len(), 1);
    assert!(virtual_files(&[]).is_empty());
}

#[test]
fn text_dragged_onto_the_shell_is_copied_there() {
    // Text selected in a program and dragged over the desktop: the
    // copy pointer, and the text handed to the shell.
    let log = Log::default();
    let ctx = process(&moves(1));
    publish_screen(Screen { views: Vec::new(), shell: ShellPlaces { desktop: true, ..Default::default() } });
    let text: Vec<u8> = "hello\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let offered = vec![(clipboard::CF_UNICODETEXT, text)];
    let handles = globals(&ctx, &offered);
    let mut memory = guest_offering(4, &log, vec![S_OK, DRAGDROP_S_DROP], COPY, S_OK, offered, Vec::new(), handles);
    assert_eq!(do_drag_drop(&ctx, &mut memory, DATA, Some(SOURCE), COPY | MOVE, 0x400), DRAGDROP_S_DROP);
    assert_eq!(memory.read_u32(0x400), Some(COPY));
    assert!(calls(&log).contains(&("GiveFeedback", COPY)));
    let drops = take_shell_drops();
    assert_eq!(drops.len(), 1);
    assert_eq!(shell_takes(&drops[0].entries), ShellTakes::Text("hello".into()));
    assert_eq!(drops[0].effect, COPY);
}

/// A drag image of 2 x 2 for the drags of DATA (as the source
/// helper's InitializeFromBitmap gives one).
fn with_drag_image(ctx: &ApiContext) {
    let image = crate::win32::cursor::PointerImage { width: 2, height: 2, hot: (1, 1), pixels: vec![0xFFFF_0000; 4] };
    ctx.shared.borrow_mut().ext.get_mut::<DragImages>().0.insert(DATA.into(), std::sync::Arc::new(image));
}

#[test]
fn the_drag_image_goes_before_the_shell_asks_about_a_drop() {
    // #722: Firefox's picture dropped on the desktop where the file
    // already is: while the shell asks to replace or skip it (the
    // source waits for it), the pointer is the program's own, with no
    // drag image, and the desktop's mouse is its own again.
    let log = Log::default();
    let ctx = process(&moves(1));
    publish_screen(Screen { views: Vec::new(), shell: ShellPlaces { desktop: true, ..Default::default() } });
    with_drag_image(&ctx);
    ctx.shared.borrow().gui.shown.set_cursor_handle(Shape::Hand.handle());
    let text: Vec<u8> = "hello\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let offered = vec![(clipboard::CF_UNICODETEXT, text)];
    let handles = globals(&ctx, &offered);
    let mut memory = guest_offering(4, &log, vec![S_OK, S_OK, DRAGDROP_S_DROP], COPY, S_OK, offered, Vec::new(), handles);
    memory.host = true;
    let shown = ctx.shared.borrow().gui.shown.share();
    // The desktop meanwhile: what the pointer shows while the drag
    // goes on, and while the shell has the drop.
    let seen: Rc<RefCell<Vec<(bool, bool, Shape)>>> = Rc::default();
    let (watch, record) = (shown.clone(), seen.clone());
    memory.on_pump = Some(Box::new(move || {
        let pointer = watch.pointer();
        let drops = take_shell_drops();
        record.borrow_mut().push((drops.is_empty(), pointer.drag.is_some(), pointer.shape));
        for drop in drops {
            record.borrow_mut().push((false, watch.in_drag(), watch.cursor()));
            shell_drop_done(drop.id);
        }
    }));
    assert_eq!(do_drag_drop(&ctx, &mut memory, DATA, Some(SOURCE), COPY | MOVE, 0x400), DRAGDROP_S_DROP);
    let seen = seen.borrow();
    let asked = seen.iter().position(|s| !s.0).expect("the shell had the drop while the source waited");
    assert!(seen[..asked].iter().any(|s| s.1), "the image went along before the drop: {seen:?}");
    assert_eq!(seen[asked], (false, false, Shape::Hand), "while the shell asks: no drag image, the program's pointer");
    assert_eq!(seen[asked + 1], (false, false, Shape::Hand), "and the mouse is not the drag's");
    assert!(shown.pointer().drag.is_none());
    assert_eq!(shown.cursor(), Shape::Hand);
}

#[test]
fn a_target_in_the_program_drops_with_the_drag_image_gone() {
    // As ole32 releases the mouse before IDropTarget::Drop (and the
    // target helper's Drop hides the image): a Drop that asks the user
    // something does it with no drag image under the pointer (#722).
    let log = Log::default();
    let ctx = process(&moves(1));
    with_drag_image(&ctx);
    let mut memory = guest(4, &log, vec![S_OK, DRAGDROP_S_DROP], COPY, S_OK, None, 0);
    let shown = ctx.shared.borrow().gui.shown.share();
    let seen: Rc<RefCell<Vec<(&'static str, bool, bool)>>> = Rc::default();
    let (watch, record) = (shown.clone(), seen.clone());
    let mut code = std::mem::replace(&mut memory.code, Box::new(|_, _, _| 0));
    memory.code = Box::new(move |bytes, func, args| {
        match func {
            0x9104 => record.borrow_mut().push(("DragOver", watch.in_drag(), watch.pointer().drag.is_some())),
            0x9106 => record.borrow_mut().push(("Drop", watch.in_drag(), watch.pointer().drag.is_some())),
            _ => {}
        }
        code(bytes, func, args)
    });
    assert_eq!(drag(&ctx, &mut memory, COPY), (DRAGDROP_S_DROP, COPY));
    assert_eq!(*seen.borrow(), [("DragOver", true, true), ("Drop", false, false)]);
}

#[test]
fn no_drag_image_is_left_however_the_drag_ends() {
    // #722: Esc, a target that refuses, a source that cancels, and
    // a program whose input ends (it is exiting): the drag image and
    // the drag's pointer go, and the program's own pointer is back.
    let ends: [(&str, Vec<RawInput>, Vec<u32>, u32); 4] = [
        ("Esc", vec![RawInput::Key { vk: 0x1B, down: true, ch: None, origin: None, given: None }], vec![S_OK, DRAGDROP_S_CANCEL], COPY),
        ("a target that refuses", moves(1), vec![S_OK, DRAGDROP_S_DROP], DROPEFFECT_NONE),
        ("the source cancels", moves(1), vec![S_OK, DRAGDROP_S_CANCEL], COPY),
        ("no more input", Vec::new(), Vec::new(), COPY),
    ];
    for (why, input, answers, sets) in ends {
        let ctx = process(&input);
        with_drag_image(&ctx);
        ctx.shared.borrow().gui.shown.set_cursor_handle(Shape::IBeam.handle());
        let mut memory = guest(4, &Log::default(), answers, sets, S_OK, None, 0);
        let _ = drag(&ctx, &mut memory, COPY);
        let shown = ctx.shared.borrow().gui.shown.share();
        assert!(!shown.in_drag(), "{why}");
        assert!(shown.pointer().drag.is_none(), "{why}");
        assert_eq!(shown.cursor(), Shape::IBeam, "{why}");
    }
}

#[test]
fn files_not_on_a_disk_are_read_from_the_sources_streams_when_dropped() {
    // FileGroupDescriptorW and FileContents (a stream for each file, as
    // Firefox gives a picture): at the drop each file's bytes are read
    // (a folder has none), in the descriptor's order.
    let log = Log::default();
    let ctx = process(&moves(1));
    publish_screen(Screen { views: Vec::new(), shell: ShellPlaces { desktop: true, ..Default::default() } });
    let files = vec![
        Virtual { name: "a.png".into(), dir: false, size: Some(12), written: None },
        Virtual { name: "Album".into(), dir: true, size: None, written: None },
        Virtual { name: "Album\\b.txt".into(), dir: false, size: None, written: None },
    ];
    let descriptor = clipboard::id_of(&ctx, &ClipFormat::Named(FILE_DESCRIPTOR_W.into()));
    let contents = clipboard::id_of(&ctx, &ClipFormat::Named(FILE_CONTENTS.into()));
    let offered = vec![(descriptor, file_group_descriptor(&files)), (contents, b"nothing".to_vec())];
    let streams = vec![b"PNG bytes and more past its size".to_vec(), Vec::new(), b"text in b".to_vec()];
    let handles = globals(&ctx, &offered);
    let mut memory = guest_offering(4, &log, vec![S_OK, DRAGDROP_S_DROP], COPY, S_OK, offered, streams, handles);
    assert_eq!(do_drag_drop(&ctx, &mut memory, DATA, Some(SOURCE), COPY | MOVE, 0x400), DRAGDROP_S_DROP);
    assert_eq!(memory.read_u32(0x400), Some(COPY));
    let drops = take_shell_drops();
    assert_eq!(drops.len(), 1);
    assert_eq!(contents_of(&drops[0].entries), [&b"PNG bytes an"[..], b"", b"text in b"], "as long as the descriptor says");
    let asked: Vec<u32> = calls(&log).iter().filter(|c| c.0 == "FileContents").map(|c| c.1).collect();
    assert_eq!(asked, [0, 2], "not asked for the folder");
    // A target in another program gets each file by its index.
    let object = snapshot_object(&ctx, &mut memory, drops[0].entries.clone());
    let layout = OleLayout { x64: false };
    let mut format = layout.formatetc(contents, TYMED_HGLOBAL);
    format[12..16].copy_from_slice(&2u32.to_le_bytes());
    memory.write_bytes(0x3800, &format).unwrap();
    assert_eq!(data_method(&ctx, &mut memory, "GetData", &[object, 0x3800, 0x3900]), S_OK);
    let handle = memory.read_u32(0x3904).unwrap();
    assert_eq!(memory.read_bytes(handle, 9).unwrap(), b"text in b");
    format[12..16].copy_from_slice(&7u32.to_le_bytes());
    memory.write_bytes(0x3800, &format).unwrap();
    assert_eq!(data_method(&ctx, &mut memory, "GetData", &[object, 0x3800, 0x3900]), DV_E_FORMATETC);
}

#[test]
fn the_shell_says_when_it_is_done_with_a_drop() {
    assert!(!take_shell_done(41));
    shell_drop_done(41);
    assert!(take_shell_done(41));
    assert!(!take_shell_done(41), "taken once");
    // Without a desktop the source does not wait for it.
    let ctx = process(&[]);
    let mut memory = guest(4, &Log::default(), vec![], COPY, S_OK, None, 0);
    let since = crate::win32::clock::uptime_us();
    wait_for_shell(&ctx, &mut memory, 42);
    assert!(crate::win32::clock::uptime_us() - since < 1_000_000);
}

#[test]
fn while_the_pointer_rests_the_drag_goes_on_every_50_ms() {
    // With a desktop and no input, ole32's timer: each tick asks the
    // source and tells the target DragOver again.
    let log = Log::default();
    let ctx = process(&[]);
    let mut memory = guest(4, &log, vec![S_OK, S_OK, S_OK, DRAGDROP_S_DROP], COPY, S_OK, None, 0);
    memory.host = true;
    let since = crate::win32::clock::uptime_us();
    assert_eq!(drag(&ctx, &mut memory, COPY), (DRAGDROP_S_DROP, COPY));
    let took = crate::win32::clock::uptime_us() - since;
    let names: Vec<&str> = calls(&log).iter().map(|c| c.0).collect();
    assert_eq!(names.iter().filter(|n| **n == "QueryContinueDrag").count(), 4);
    assert_eq!(names.iter().filter(|n| **n == "DragOver").count(), 3);
    assert_eq!(names.last(), Some(&"Drop"));
    assert!(took >= 3 * DRAG_TICK_US - 5_000, "three ticks: {took} us");
}

/// The wire as a test sees it: what was sent, the answers to give.
#[derive(Default)]
struct FakeWire {
    sent: Vec<(u32, u32, u32, Payload, bool)>,
    answers: std::collections::HashMap<u64, u32>,
    abandoned: Vec<u64>,
    dead: Vec<u32>,
}

impl Wire for FakeWire {
    fn send(&mut self, pid: u32, hwnd: u32, message: u32, payload: &Payload, answered: bool) -> u64 {
        self.sent.push((pid, hwnd, message, payload.clone(), answered));
        self.sent.len() as u64
    }
    fn answer(&mut self, id: u64) -> Option<u32> {
        self.answers.remove(&id)
    }
    fn alive(&mut self, pid: u32) -> bool {
        !self.dead.contains(&pid)
    }
    fn abandon(&mut self, _pid: u32, id: u64) {
        self.abandoned.push(id);
    }
}

impl FakeWire {
    fn messages(&self) -> Vec<(u32, u32)> {
        self.sent.iter().map(|s| (s.1, s.2)).collect()
    }
    /// The last message sent is answered `effect`.
    fn answer_last(&mut self, effect: u32) {
        self.answers.insert(self.sent.len() as u64, effect);
    }
}

#[test]
fn the_shells_drag_tells_the_program_under_the_pointer_and_shows_its_answer() {
    let mut wire = FakeWire::default();
    let entries = file_entries(&["C:\\a.txt"]);
    let mut out = Outgoing::new(entries.clone(), COPY | MOVE | DROPEFFECT_LINK);
    let program = Some((7, 0x40));
    // Over the program: DragEnter with the files; not known yet.
    assert!(!out.step(&mut wire, (10, 10), MK_LBUTTON, program, 0));
    assert_eq!(wire.messages(), [(0x40, DRAG_ENTER)]);
    assert_eq!(wire.sent[0].3.entries, entries);
    assert!(wire.sent[0].4, "answered");
    assert_eq!(out.effect(), None);
    // Moves while it has not answered: nothing more sent.
    out.step(&mut wire, (12, 10), MK_LBUTTON, program, 1_000);
    assert_eq!(wire.sent.len(), 1);
    // It answers copy: the effect, and the move told with DragOver.
    wire.answer_last(COPY);
    assert!(out.step(&mut wire, (14, 10), MK_LBUTTON, program, 2_000));
    assert_eq!(out.effect(), Some(COPY));
    assert_eq!(wire.messages()[1], (0x40, DRAG_OVER));
    assert_eq!((wire.sent[1].3.at, wire.sent[1].3.entries.len()), ((14, 10), 0));
    // It answers that it takes nothing there now (NO_TARGET): none.
    wire.answer_last(NO_TARGET);
    assert!(out.step(&mut wire, (14, 10), MK_LBUTTON, program, 3_000));
    assert_eq!(out.effect(), Some(DROPEFFECT_NONE));
    assert_eq!(wire.sent.len(), 2, "the pointer rests: nothing until the timer");
    // The pointer rests: DragOver again after 50 ms; Ctrl pressed: at once.
    out.step(&mut wire, (14, 10), MK_LBUTTON, program, 2_000 + DRAG_TICK_US);
    assert_eq!(wire.messages()[2], (0x40, DRAG_OVER));
    wire.answer_last(MOVE);
    out.step(&mut wire, (14, 10), MK_LBUTTON | MK_CONTROL, program, 2_000 + DRAG_TICK_US + 10);
    assert_eq!(out.effect(), Some(MOVE));
    assert_eq!((wire.messages()[3], wire.sent[3].3.keys), ((0x40, DRAG_OVER), MK_LBUTTON | MK_CONTROL));
    // Off to another program's window: DragLeave (not waited for), the
    // DragOver awaited given up, DragEnter there.
    assert!(out.step(&mut wire, (300, 10), MK_LBUTTON, Some((8, 0x80)), 200_000));
    assert_eq!(wire.messages()[4..], [(0x40, DRAG_LEAVE), (0x80, DRAG_ENTER)]);
    assert!(!wire.sent[4].4);
    assert_eq!(wire.abandoned, [4]);
    assert_eq!(out.target(), Some((8, 0x80)));
    // Dropped there once it said copy: Drop.
    wire.answer_last(COPY);
    out.step(&mut wire, (300, 10), MK_LBUTTON, Some((8, 0x80)), 201_000);
    assert!(out.drop(&mut wire, (300, 10), 0));
    assert_eq!(wire.messages().last(), Some(&(0x80, DRAG_DROP)));
}

#[test]
fn a_program_that_refuses_or_does_not_answer_takes_nothing() {
    let entries = file_entries(&["C:\\a.txt"]);
    // It refused: let go of with DragLeave, no Drop.
    let mut wire = FakeWire::default();
    let mut out = Outgoing::new(entries.clone(), COPY);
    out.step(&mut wire, (10, 10), MK_LBUTTON, Some((7, 0x40)), 0);
    wire.answer_last(NO_TARGET);
    out.step(&mut wire, (10, 10), MK_LBUTTON, Some((7, 0x40)), 1_000);
    assert_eq!(out.effect(), Some(DROPEFFECT_NONE));
    assert!(!out.drop(&mut wire, (10, 10), 0));
    assert_eq!(wire.messages(), [(0x40, DRAG_ENTER), (0x40, DRAG_LEAVE)]);
    // Dropped before it answered DragEnter: that is taken back and the
    // files arrive all at once.
    let mut wire = FakeWire::default();
    let mut out = Outgoing::new(entries.clone(), COPY);
    out.step(&mut wire, (10, 10), MK_LBUTTON, Some((7, 0x40)), 0);
    assert!(out.drop(&mut wire, (10, 10), 0));
    assert_eq!(wire.messages(), [(0x40, DRAG_ENTER), (0x40, DROP_FILES)]);
    assert_eq!((wire.abandoned.clone(), wire.sent[1].3.entries.clone()), (vec![1], entries.clone()));
    // A program that ended, or did not answer in time: nothing.
    let mut wire = FakeWire::default();
    let mut out = Outgoing::new(entries.clone(), COPY);
    out.step(&mut wire, (10, 10), MK_LBUTTON, Some((7, 0x40)), 0);
    wire.dead.push(7);
    assert!(out.step(&mut wire, (10, 10), MK_LBUTTON, Some((7, 0x40)), 1_000));
    assert_eq!((out.effect(), wire.abandoned.clone()), (Some(DROPEFFECT_NONE), vec![1]));
    let mut wire = FakeWire::default();
    let mut out = Outgoing::new(entries, COPY);
    out.step(&mut wire, (10, 10), MK_LBUTTON, Some((7, 0x40)), 0);
    out.step(&mut wire, (10, 10), MK_LBUTTON, Some((7, 0x40)), REMOTE_WAIT_MS * 1000 - 1);
    assert_eq!(out.effect(), None, "still waiting");
    out.step(&mut wire, (10, 10), MK_LBUTTON, Some((7, 0x40)), REMOTE_WAIT_MS * 1000);
    assert_eq!(out.effect(), Some(DROPEFFECT_NONE));
    // Off every program: it left, and no effect to show.
    out.step(&mut wire, (10, 10), MK_LBUTTON, None, REMOTE_WAIT_MS * 1000 + 1);
    assert_eq!((out.effect(), out.target()), (None, None));
    assert_eq!(wire.messages().last(), Some(&(0x40, DRAG_LEAVE)));
}

#[test]
fn the_shells_drag_as_the_program_hears_it_runs_its_target() {
    // The target's side of an Outgoing drag: DragEnter, DragOver,
    // Drop of the shell's files on a registered target.
    let log = Log::default();
    let ctx = process(&[]);
    let mut memory = guest(4, &log, vec![], COPY, S_OK, None, 0);
    assert_eq!(register(&ctx, &mut memory, 0x40, u64::from(TARGET)), S_OK);
    let mut wire = FakeWire::default();
    let mut out = Outgoing::new(file_entries(&["C:\\a.txt"]), COPY | MOVE);
    let serve_last = |wire: &mut FakeWire, memory: &mut Guest| {
        let (_, hwnd, message, payload, _) = wire.sent.last().unwrap().clone();
        let bytes = payload.encode();
        memory.write_bytes(0x3000, &bytes).unwrap();
        serve(&ctx, memory, hwnd, message, bytes.len() as u32, 0x3000)
    };
    out.step(&mut wire, (40, 40), MK_LBUTTON, Some((7, 0x40)), 0);
    let answer = serve_last(&mut wire, &mut memory);
    wire.answer_last(answer);
    out.step(&mut wire, (45, 45), MK_LBUTTON, Some((7, 0x40)), 1_000);
    assert_eq!(out.effect(), Some(COPY));
    let answer = serve_last(&mut wire, &mut memory);
    wire.answer_last(answer);
    out.step(&mut wire, (45, 45), MK_LBUTTON, Some((7, 0x40)), 2_000);
    assert!(out.drop(&mut wire, (45, 45), 0));
    serve_last(&mut wire, &mut memory);
    assert_eq!(calls(&log).iter().map(|c| c.0).collect::<Vec<_>>(), ["DragEnter", "DragOver", "Drop"]);
}

#[test]
fn a_picture_offered_as_a_file_too_is_not_read_from_its_stream() {
    // Firefox gives its picture both as a file it made (CF_HDROP) and
    // as one not on a disk: the shell takes the file, so its stream is
    // not read.
    let log = Log::default();
    let ctx = process(&moves(1));
    publish_screen(Screen { views: Vec::new(), shell: ShellPlaces { desktop: true, ..Default::default() } });
    let files = vec![Virtual { name: "Untitled.png".into(), dir: false, size: Some(4), written: None }];
    let descriptor = clipboard::id_of(&ctx, &ClipFormat::Named(FILE_DESCRIPTOR_W.into()));
    let contents = clipboard::id_of(&ctx, &ClipFormat::Named(FILE_CONTENTS.into()));
    let temp = "C:\\Users\\a\\AppData\\Local\\Temp\\Untitled.png";
    let offered = vec![(descriptor, file_group_descriptor(&files)), (contents, Vec::new()), (CF_HDROP, clipboard::dropfiles(&[temp], (0, 0), true))];
    let handles = globals(&ctx, &offered);
    let mut memory = guest_offering(4, &log, vec![S_OK, DRAGDROP_S_DROP], COPY, S_OK, offered, vec![b"\x89PNG".to_vec()], handles);
    assert_eq!(do_drag_drop(&ctx, &mut memory, DATA, Some(SOURCE), COPY | MOVE, 0x400), DRAGDROP_S_DROP);
    let drops = take_shell_drops();
    assert_eq!(shell_takes(&drops[0].entries), ShellTakes::Files(vec![temp.into()]));
    assert!(!calls(&log).iter().any(|c| c.0 == "FileContents"));
}

/// A source offering three files not on a disk (a picture of 12
/// bytes, a folder, a text file), each one's FileContents a stream.
fn virtual_source(log: &Log, answers: Vec<u32>) -> (ApiContext, Guest, Vec<Virtual>, Vec<(ClipFormat, Vec<u8>)>) {
    let ctx = process(&moves(1));
    let files = vec![
        Virtual { name: "a.png".into(), dir: false, size: Some(12), written: None },
        Virtual { name: "Album".into(), dir: true, size: None, written: None },
        Virtual { name: "Album\\b.txt".into(), dir: false, size: None, written: None },
    ];
    let descriptor = clipboard::id_of(&ctx, &ClipFormat::Named(FILE_DESCRIPTOR_W.into()));
    let contents = clipboard::id_of(&ctx, &ClipFormat::Named(FILE_CONTENTS.into()));
    let offered = vec![(descriptor, file_group_descriptor(&files)), (contents, b"nothing".to_vec())];
    let streams = vec![b"PNG bytes and more past its size".to_vec(), Vec::new(), b"text in b".to_vec()];
    let handles = globals(&ctx, &offered);
    let memory = guest_offering(4, log, answers, COPY, S_OK, offered, streams, handles);
    // What a copy of it holds: the descriptor, and FileContents read
    // without an index (no file's).
    let copy = vec![(ClipFormat::Named(FILE_DESCRIPTOR_W.into()), file_group_descriptor(&files)), (ClipFormat::Named(FILE_CONTENTS.into()), b"nothing".to_vec())];
    (ctx, memory, files, copy)
}

/// GetData of FileContents file `index` from data object `object`:
/// its HRESULT and bytes.
fn file_contents(ctx: &ApiContext, memory: &mut Guest, object: u32, index: u32, method: &str) -> (u32, Vec<u8>) {
    let contents = clipboard::id_of(ctx, &ClipFormat::Named(FILE_CONTENTS.into()));
    let mut format = OleLayout { x64: false }.formatetc(contents, TYMED_HGLOBAL);
    format[12..16].copy_from_slice(&index.to_le_bytes());
    memory.write_bytes(0x3800, &format).unwrap();
    let hr = data_method(ctx, memory, method, &[object, 0x3800, 0x3900]);
    if hr != S_OK || method != "GetData" {
        return (hr, Vec::new());
    }
    let handle = memory.read_u32(0x3904).unwrap();
    let size = ctx.shared.borrow().heap.size_of(handle).unwrap_or(0) as usize;
    (hr, memory.read_bytes(handle, size).unwrap())
}

#[test]
fn a_target_in_another_program_gets_each_file_from_the_source_while_the_drag_goes_on() {
    // #680: Firefox's picture (FileGroupDescriptorW + FileContents)
    // dragged over another program: its target's GetData(FileContents,
    // lindex) is read from the source's own data object, then and
    // there, as cross-process COM gives it on Windows.
    let source_log = Log::default();
    let (source_ctx, mut source_memory, files, copy) = virtual_source(&source_log, vec![]);
    with_asks(|asks| asks.live.push((77, 5)));
    TEST_SOURCE.with(|s| {
        *s.borrow_mut() = Some(Box::new(move || {
            answer_asks(&source_ctx, &mut source_memory, 77, DATA, &files);
        }))
    });
    // The target's program: a copy of what the source offers, of drag 77.
    let ctx = process(&[]);
    let mut memory = guest(4, &Log::default(), vec![], COPY, S_OK, None, 0);
    let object = snapshot_object(&ctx, &mut memory, copy);
    snapshot_live(&ctx, object, 77);
    assert_eq!(file_contents(&ctx, &mut memory, object, 2, "GetData"), (S_OK, b"text in b".to_vec()));
    assert_eq!(file_contents(&ctx, &mut memory, object, 0, "GetData"), (S_OK, b"PNG bytes and more past its size".to_vec()), "all the source gives, whatever size the descriptor names");
    assert_eq!(file_contents(&ctx, &mut memory, object, 1, "GetData").0, DV_E_FORMATETC, "a folder has no bytes");
    assert_eq!(file_contents(&ctx, &mut memory, object, 9, "GetData").0, DV_E_FORMATETC, "no such file");
    let asked: Vec<u32> = calls(&source_log).iter().filter(|c| c.0 == "FileContents").map(|c| c.1).collect();
    assert_eq!(asked, [2, 0], "read from the source when asked (not the folder, not a file it lacks)");
    // QueryGetData says it is offered without reading a file.
    assert_eq!(file_contents(&ctx, &mut memory, object, 0, "QueryGetData").0, S_OK);
    assert_eq!(calls(&source_log).iter().filter(|c| c.0 == "FileContents").count(), 2);
    // Once the drag is over the source is not asked, and what the copy
    // took without an index is no file's.
    drag_over(77);
    assert_eq!(file_contents(&ctx, &mut memory, object, 2, "GetData").0, DV_E_FORMATETC);
    assert_eq!(file_contents(&ctx, &mut memory, object, 0, "GetData").0, DV_E_FORMATETC);
    assert_eq!(calls(&source_log).iter().filter(|c| c.0 == "FileContents").count(), 2);
    TEST_SOURCE.with(|s| s.borrow_mut().take());
}

#[test]
fn the_drag_loop_answers_what_targets_ask_until_it_ends() {
    // The source's side: while DoDragDrop goes on its loop reads the
    // files targets in other programs ask for; when it ends, what is
    // still asked is answered with nothing and the drag is asked no more.
    let log = Log::default();
    let (ctx, mut memory, _, _) = virtual_source(&log, vec![S_OK, S_OK, DRAGDROP_S_DROP]);
    let mut inner = std::mem::replace(&mut memory.code, Box::new(|_, _, _| 0));
    let asked = Rc::new(RefCell::new(Vec::new()));
    let seen = asked.clone();
    let mut queries = 0;
    memory.code = Box::new(move |bytes, func, args| {
        if func == 0x9003 {
            queries += 1;
            // (Each QueryContinueDrag: what a target asks meanwhile.)
            let session = with_asks(|asks| asks.live.last().map(|l| l.0)).expect("the drag is going on");
            // (No copy was taken, nor sizes read, for a target of
            // this program: each file whole.)
            let index = match queries {
                1 => 2,
                _ => 0,
            };
            with_asks(|asks| {
                asks.next += 1;
                asks.asked.push((asks.next, session, index));
                seen.borrow_mut().push((asks.next, session));
            });
        }
        inner(bytes, func, args)
    });
    assert_eq!(register(&ctx, &mut memory, 0x40, u64::from(TARGET)), S_OK);
    assert_eq!(do_drag_drop(&ctx, &mut memory, DATA, Some(SOURCE), COPY, 0x400), DRAGDROP_S_DROP);
    let asked = asked.borrow().clone();
    assert_eq!(asked.len(), 3);
    let session = asked[0].1;
    let answer = |id: u64| with_asks(|asks| asks.answered.iter().find(|a| a.0 == id).map(|a| a.1.clone()));
    assert_eq!(answer(asked[0].0), Some(Some(b"text in b".to_vec())));
    assert_eq!(answer(asked[1].0), Some(Some(b"PNG bytes and more past its size".to_vec())));
    // Asked as the source dropped: answered with nothing.
    assert_eq!(answer(asked[2].0), Some(None));
    assert!(!drag_going_on(session));
    with_asks(|asks| asks.answered.clear());
}

#[test]
fn the_drag_image_the_source_helper_is_given_goes_along_under_the_pointer() {
    // #666: Firefox makes CLSID_DragDropHelper, gives its
    // IDragSourceHelper the picture of what it drags
    // (InitializeFromBitmap) and calls DoDragDrop: the image is shown
    // under the pointer while the drag goes on. Qt asks the same object
    // for IDropTargetHelper in its drop target.
    let log = Log::default();
    let ctx = process(&moves(2));
    let shown = ctx.shared.borrow().gui.shown.share();
    let mut memory = guest(4, &log, vec![S_OK, S_OK, DRAGDROP_S_DROP], COPY, S_OK, None, 0);
    memory.write_bytes(0x3000, &IID_IDRAGSOURCEHELPER).unwrap();
    assert_eq!(create_helper(&ctx, &mut memory, 0x99, 0x3000, 0x3100), CLASS_E_NOAGGREGATION);
    assert_eq!(create_helper(&ctx, &mut memory, 0, 0x3000, 0x3100), S_OK);
    let source = memory.read_u32(0x3100).unwrap();
    assert_ne!(source, 0);
    memory.write_bytes(0x3000, &IID_IDROPTARGETHELPER).unwrap();
    assert_eq!(helper_method(&ctx, &mut memory, "DragSrcHelper_QueryInterface", &[source, 0x3000, 0x3104]), S_OK);
    let target = memory.read_u32(0x3104).unwrap();
    assert_eq!(target, source + 4, "its second interface");
    assert_ne!(memory.read_u32(target).unwrap(), memory.read_u32(source).unwrap(), "with its own vtable");
    memory.write_bytes(0x3000, &IID_IDRAGSOURCEHELPER2).unwrap();
    assert_eq!(helper_method(&ctx, &mut memory, "DropTgtHelper_QueryInterface", &[target, 0x3000, 0x3108]), S_OK);
    assert_eq!(memory.read_u32(0x3108), Some(source));
    memory.write_bytes(0x3000, &IID_IDATAOBJECT).unwrap();
    assert_eq!(helper_method(&ctx, &mut memory, "DropTgtHelper_QueryInterface", &[target, 0x3000, 0x310C]), E_NOINTERFACE);
    assert_eq!(memory.read_u32(0x310C), Some(0));
    // The target's calls are taken.
    assert_eq!(helper_method(&ctx, &mut memory, "DropTgtHelper_DragEnter", &[target, 0x40, DATA, 0x3000, COPY]), S_OK);
    assert_eq!(helper_method(&ctx, &mut memory, "DropTgtHelper_DragLeave", &[target]), S_OK);
    // SHDRAGIMAGE { 2 x 2, picked up at (1, 1), a 32-bit bitmap with
    // alpha, no colour key }.
    let mut surface = crate::win32::gfx::Surface::new(2, 2, 32);
    surface.alpha = true;
    surface.pixels.copy_from_slice(&[0xFFFF_0000, 0x8040_0000, 0, 0xFF00_00FF]);
    let bitmap = crate::win32::gdi::insert_bitmap(&ctx, surface);
    for (at, value) in [(0, 2), (4, 2), (8, 1), (12, 1), (16, bitmap), (20, 0)] {
        memory.write_u32(0x3200 + at, value).unwrap();
    }
    assert_eq!(helper_method(&ctx, &mut memory, "DragSrcHelper_InitializeFromBitmap", &[source, 0x3200, 0]), E_INVALIDARG);
    assert_eq!(helper_method(&ctx, &mut memory, "DragSrcHelper_InitializeFromBitmap", &[source, 0x3200, DATA]), S_OK);
    assert!(crate::win32::gdi::bitmap_argb(&ctx, &mut memory, bitmap).is_none(), "the helper owns the bitmap and let it go");
    let image = drag_image_of(&ctx, DATA).unwrap();
    assert_eq!((image.width, image.height, image.hot), (2, 2, (1, 1)));
    assert_eq!(image.pixels, [0xFFFF_0000, 0x807F_0000, 0, 0xFF00_00FF]);
    assert_eq!(helper_method(&ctx, &mut memory, "DragSrcHelper_SetFlags", &[source, 1]), S_OK);
    // While the drag goes on the desktop draws it under the pointer.
    let mut inner = std::mem::replace(&mut memory.code, Box::new(|_, _, _| 0));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let during = seen.clone();
    let watching = shown.clone();
    memory.code = Box::new(move |bytes, func, args| {
        if func == 0x9003 {
            during.borrow_mut().push(watching.pointer().drag.map(|d| (d.width, d.hot)));
        }
        inner(bytes, func, args)
    });
    assert_eq!(drag(&ctx, &mut memory, COPY), (DRAGDROP_S_DROP, COPY));
    assert_eq!(seen.borrow().as_slice(), [Some((2, (1, 1))); 3]);
    assert!(shown.pointer().drag.is_none(), "gone with the drag");
    assert!(drag_image_of(&ctx, DATA).is_none());
    // Its references: two more were taken (the second interface, the
    // first again); the last Release frees it.
    assert_eq!(helper_method(&ctx, &mut memory, "DropTgtHelper_Release", &[target]), 2);
    assert_eq!(helper_method(&ctx, &mut memory, "DragSrcHelper_Release", &[source]), 1);
    assert_eq!(helper_method(&ctx, &mut memory, "DragSrcHelper_Release", &[source]), 0);
    assert_eq!(helper_arg_count("DropTgtHelper_DragEnter"), Some(5));
    assert_eq!(helper_arg_count("DragSrcHelper_InitializeFromWindow"), Some(4));
    assert!(HELPER_METHODS.iter().all(|m| helper_arg_count(m).is_some()));
}

/// A DROPDESCRIPTION's bytes.
fn description_bytes(kind: i32, message: &str, insert: &str) -> Vec<u8> {
    let mut bytes = kind.to_le_bytes().to_vec();
    for text in [message, insert] {
        let mut units: Vec<u16> = text.encode_utf16().collect();
        units.resize(260, 0);
        bytes.extend(units.iter().flat_map(|u| u.to_le_bytes()));
    }
    bytes
}

#[test]
fn a_drop_description_reads_as_windows_keeps_it() {
    // #710: DROPDESCRIPTION { type, szMessage[260], szInsert[260] }; %1
    // is where the insert goes; DROPIMAGE_INVALID or no text shows none.
    let copy = DropDescription::parse(&description_bytes(1, "Copy to %1", "DROPTGT")).unwrap();
    assert_eq!(copy, DropDescription { kind: 1, message: "Copy to %1".into(), insert: "DROPTGT".into() });
    assert!(copy.shows());
    assert_eq!(copy.parts(), [("Copy to ".to_string(), false), ("DROPTGT".to_string(), true)]);
    let both = DropDescription { kind: 6, message: "%1 and %1!".into(), insert: "x".into() };
    assert_eq!(both.parts(), [("x".to_string(), true), (" and ".to_string(), false), ("x".to_string(), true), ("!".to_string(), false)]);
    assert!(!DropDescription::parse(&description_bytes(-1, "Copy to %1", "x")).unwrap().shows());
    assert!(!DropDescription::parse(&description_bytes(1, "", "")).unwrap().shows());
    assert_eq!(DropDescription::parse(&[1, 0]), None);
    // The desktop's own, as Explorer's.
    assert_eq!(shell_description(COPY).map(|d| d.parts()), Some(vec![("Copy to ".to_string(), false), ("Desktop".to_string(), true)]));
    assert_eq!(shell_description(MOVE).map(|d| d.kind), Some(crate::win32::cursor::DROPIMAGE_MOVE));
    assert_eq!(shell_description(DROPEFFECT_LINK).map(|d| d.message), Some("Create link in %1".to_string()));
    assert_eq!(shell_description(DROPEFFECT_NONE), None);
}

#[test]
fn a_target_in_another_program_describes_the_drop_to_its_source() {
    // #710: the target's SetData(DropDescription) on its copy of the
    // data object reaches the source's drag; set again it replaces it.
    let ctx = process(&[]);
    let mut memory = guest(4, &Log::default(), vec![], COPY, S_OK, None, 0);
    let object = snapshot_object(&ctx, &mut memory, vec![(ClipFormat::Standard(13), b"h\0i\0\0\0".to_vec())]);
    snapshot_live(&ctx, object, 31);
    let cf = clipboard::id_of(&ctx, &ClipFormat::Named(DROP_DESCRIPTION.into()));
    let set = |memory: &mut Guest, kind: i32| {
        let bytes = description_bytes(kind, "Copy to %1", "DROPTGT");
        let handle = crate::win32::kernel32::global_alloc(&ctx, memory, true, 0x42, bytes.len() as u32);
        let (data, _) = ctx.shared.borrow().heap.global_data(handle).unwrap();
        memory.write_bytes(data, &bytes).unwrap();
        memory.write_bytes(0x3800, &OleLayout { x64: false }.formatetc(cf, TYMED_HGLOBAL)).unwrap();
        OleLayout { x64: false }.write_medium(memory, 0x3900, TYMED_HGLOBAL, handle);
        data_method(&ctx, memory, "SetData", &[object, 0x3800, 0x3900, 1])
    };
    assert_eq!(set(&mut memory, 1), S_OK);
    assert_eq!(description_of(31).map(|d| (d.kind, d.insert)), Some((1, "DROPTGT".to_string())));
    assert_eq!(set(&mut memory, -1), S_OK);
    assert_eq!(description_of(31).map(|d| d.kind), Some(-1));
    // Its drag over: forgotten.
    drag_over(31);
    assert_eq!(description_of(31), None);
    // A copy of no program's drag (the shell's files) tells nobody.
    let other = snapshot_object(&ctx, &mut memory, Vec::new());
    assert_eq!(data_method(&ctx, &mut memory, "Release", &[object]), 0);
    let _ = other;
}

/// A drag of this program's, as DoDragDrop's loop has it, over
/// `current`.
fn drag_state(ctx: &ApiContext, current: Current, image: Option<crate::win32::cursor::PointerImage>, describes: bool) -> Drag {
    let cell = ctx.shared.borrow_mut().heap.alloc(4).unwrap();
    Drag {
        data: DATA.into(),
        source: Some(SOURCE.into()),
        allowed: COPY,
        effect: COPY,
        calls: Calls { cell },
        escape: false,
        keys: MK_LBUTTON,
        at: (50, 50),
        under: Under::None,
        current,
        copy: Some(file_entries(&["C:\\a.txt", "C:\\b.txt"])),
        session: 41,
        result: DRAGDROP_S_CANCEL,
        done: false,
        image: image.map(std::sync::Arc::new),
        describes,
        described: None,
        cursor: Shape::Arrow.handle(),
        fed: false,
    }
}

#[test]
fn the_source_shows_the_drop_description_its_target_gives_if_it_lets_it() {
    // #710: a source whose helper was told DSH_ALLOWDROPDESCRIPTIONTEXT
    // shows the description under the pointer, beside its image; over
    // the desktop, the shell's "Copy to Desktop"; without the flag,
    // the image alone.
    let ctx = process(&[]);
    let mut memory = guest(4, &Log::default(), vec![], COPY, S_OK, None, 0);
    let shown = ctx.shared.borrow().gui.shown.share();
    ctx.shared.borrow().gui.shown.set_in_drag(true);
    let base = crate::win32::cursor::PointerImage { width: 2, height: 2, hot: (1, 1), pixels: vec![0xFFFF_0000; 4] };
    let mut drag = drag_state(&ctx, Current::Remote { pid: 9, hwnd: 0x99 }, Some(base.clone()), true);
    ctx.shared.borrow().gui.shown.set_drag_image(drag.image.clone());
    set_description(41, Some(DropDescription { kind: 1, message: "Copy to %1".into(), insert: "DROPTGT".into() }));
    drag.show_image(&ctx, &mut memory);
    let image = shown.pointer().drag.expect("an image");
    let (lx, ly) = crate::win32::cursor::DESCRIPTION_AT;
    assert_eq!(image.pixel_at((0, 0), lx, ly), Some(0xFF7D_A2CE), "the label's border at its place");
    assert_eq!(image.pixel_at((0, 0), -1, -1), Some(0xFFFF_0000), "the image where it was");
    assert!(image.width > 60, "with its text: {}", image.width);
    // Taken back: the image alone again.
    set_description(41, None);
    drag.show_image(&ctx, &mut memory);
    assert_eq!(shown.pointer().drag.as_deref(), Some(&base));
    // Over the desktop: the shell's description.
    drag.current = Current::Shell;
    drag.show_image(&ctx, &mut memory);
    assert_eq!(drag.described.as_ref().map(|d| d.insert.as_str()), Some("Desktop"));
    // A source that did not allow it: never.
    let mut plain = drag_state(&ctx, Current::Shell, Some(base.clone()), false);
    ctx.shared.borrow().gui.shown.set_drag_image(plain.image.clone());
    plain.show_image(&ctx, &mut memory);
    assert_eq!(plain.described, None);
    assert_eq!(shown.pointer().drag.as_deref(), Some(&base));
    ctx.shared.borrow().gui.shown.set_in_drag(false);
}

#[test]
fn a_drag_without_an_image_shows_the_default_one_a_target_helper_asks_for() {
    // #710: IDropTargetHelper::DragEnter of a drag whose source gave
    // no image: the default one, of what it offers (two files).
    let ctx = process(&[]);
    let mut memory = guest(4, &Log::default(), vec![], COPY, S_OK, None, 0);
    let shown = ctx.shared.borrow().gui.shown.share();
    ctx.shared.borrow().gui.shown.set_in_drag(true);
    let mut drag = drag_state(&ctx, Current::Remote { pid: 9, hwnd: 0x99 }, None, false);
    drag.show_image(&ctx, &mut memory);
    assert!(shown.pointer().drag.is_none(), "not asked for: none");
    // The target's helper, in another program: its copy is of drag 41.
    let object = snapshot_object(&ctx, &mut memory, Vec::new());
    snapshot_live(&ctx, object, 41);
    assert_eq!(drag_session_of(&ctx, object), Some(41));
    assert_eq!(helper_method(&ctx, &mut memory, "DropTgtHelper_DragEnter", &[0x3104, 0x40, object, 0x3000, COPY]), S_OK);
    drag.show_image(&ctx, &mut memory);
    let image = shown.pointer().drag.expect("the default image");
    assert_eq!((image.width, image.height), (35, 35), "two pages");
    assert_eq!(image.hot, (19, 16));
    // A target of this program asks with the source's own object.
    with_asks(|asks| asks.live.push((42, ctx.shared.borrow().pid)));
    assert_eq!(drag_session_of(&ctx, DATA), Some(42));
    drag_over(42);
    drag_over(41);
    ctx.shared.borrow().gui.shown.set_in_drag(false);
}

#[test]
fn the_default_drag_image_is_a_page_for_each_file() {
    assert_eq!(default_image(&[]), None);
    let one = default_image(&file_entries(&["C:\\a.txt"])).unwrap();
    assert_eq!((one.width, one.height, one.hot), (32, 32, (16, 16)));
    assert_eq!(one.pixels[0], 0, "see-through around the page");
    assert_eq!(one.pixels[(15 * 32 + 16) as usize], 0xFFFF_FFFF, "white in the middle");
    assert_eq!(one.pixels[(16 * 32 + 16) as usize], 0xFFA0_B4C8, "a line of text");
    let five = default_image(&file_entries(&["C:\\1", "C:\\2", "C:\\3", "C:\\4", "C:\\5"])).unwrap();
    assert_eq!((five.width, five.height), (38, 38), "three pages at most");
    assert_eq!(five.pixels[(37 * 38 + 37) as usize], 0xFF2F_7ED8, "the number's badge");
}

#[test]
fn initialize_from_window_without_an_answer_gives_the_default_image() {
    // #710: a window that does not answer DI_GETDRAGIMAGE (a plain
    // one, here 0x40 with no window procedure): the default image of
    // what the data object offers; the drag shows descriptions when
    // the flag was set first.
    let ctx = process(&[]);
    let text: Vec<u8> = "hello\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let offered = vec![(clipboard::CF_UNICODETEXT, text)];
    let handles = globals(&ctx, &offered);
    let mut memory = guest_offering(4, &Log::default(), vec![], COPY, S_OK, offered, Vec::new(), handles);
    memory.write_bytes(0x3000, &IID_IDRAGSOURCEHELPER2).unwrap();
    assert_eq!(create_helper(&ctx, &mut memory, 0, 0x3000, 0x3100), S_OK);
    let source = memory.read_u32(0x3100).unwrap();
    assert_eq!(helper_method(&ctx, &mut memory, "DragSrcHelper_SetFlags", &[source, 1]), S_OK);
    memory.write_u32(0x3300, 5).unwrap();
    let hr = helper_method(&ctx, &mut memory, "DragSrcHelper_InitializeFromWindow", &[source, 0x40, 0x3300, DATA]);
    assert_eq!(hr, S_OK);
    assert!(drag_image_of(&ctx, DATA).is_some());
    assert!(ctx.shared.borrow_mut().ext.get_mut::<Describable>().0.contains(&u64::from(DATA)));
    assert_eq!(helper_method(&ctx, &mut memory, "DragSrcHelper_InitializeFromWindow", &[source, 0x1234, 0x3300, DATA]), E_FAIL, "no such window");
}

#[test]
fn the_drag_image_helper_is_made_by_cocreateinstance() {
    assert_eq!(crate::win32::shell::guid_text(&CLSID_DRAG_DROP_HELPER), "{4657278A-411B-11D2-839A-00C04FD918D0}");
    assert_eq!(crate::win32::shell::guid_text(&IID_IDROPTARGETHELPER), "{4657278B-411B-11D2-839A-00C04FD918D0}");
    assert_eq!(crate::win32::shell::guid_text(&IID_IDRAGSOURCEHELPER), "{DE5BF786-477A-11D2-839D-00C04FD918D0}");
    let ctx = process(&[]);
    let mut memory = guest(4, &Log::default(), vec![], COPY, S_OK, None, 0);
    memory.write_bytes(0x3000, &CLSID_DRAG_DROP_HELPER).unwrap();
    memory.write_bytes(0x3010, &IID_IDROPTARGETHELPER).unwrap();
    let made = crate::win32::com::dispatch(&ctx, &mut memory, "CoCreateInstance", &[0x3000, 0, 1, 0x3010, 0x3020]).unwrap().value;
    assert_eq!(made, S_OK);
    let target = memory.read_u32(0x3020).unwrap();
    assert_ne!(target, 0);
    assert_eq!(helper_method(&ctx, &mut memory, "DropTgtHelper_Show", &[target, 0]), S_OK);
}

/// A 64-bit program's drop target on its own heap above 4 GiB (#1648):
/// kept at its whole address, held and let go of, and each of its calls
/// made through its whole vtable and method addresses.
#[test]
fn a_64_bit_drop_target_above_4_gib_is_kept_and_called_whole() {
    use crate::win32::nt6::testing::High;
    const HIGH_TARGET: u64 = 0x2_0000_6000;
    const VTABLE: u64 = 0x2_0000_7000;
    // QueryInterface, AddRef, Release, DragEnter, DragOver, DragLeave, Drop.
    let methods: Vec<u64> = (0..7).map(|i| 0x3_0000_0000 + 0x10 * i).collect();
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x40, ..Default::default() });
    let mut memory = High::new();
    memory.object(HIGH_TARGET, VTABLE, &methods);
    assert_eq!(register(&ctx, &mut memory, 0x40, HIGH_TARGET), S_OK);
    assert_eq!(memory.take_calls(), [(methods[1], vec![HIGH_TARGET])], "AddRef");
    assert_eq!(ctx.shared.borrow().clipboard.drop_targets.get(&0x40), Some(&HIGH_TARGET));
    let local = Local::Ole { hwnd: 0x40, target: HIGH_TARGET };
    let calls = super::target::Calls { cell: 0x500 };
    // DragOver(keys, POINTL in one register, &effect), then DragLeave.
    calls.over(&mut memory, local, MK_LBUTTON, (50, 60), COPY);
    calls.leave(&mut memory, local);
    assert_eq!(memory.take_calls(), [(methods[4], vec![HIGH_TARGET, u64::from(MK_LBUTTON), 50 | (60 << 32), 0x500]), (methods[5], vec![HIGH_TARGET])]);
    assert_eq!(revoke(&ctx, &mut memory, 0x40), S_OK);
    assert_eq!(memory.take_calls(), [(methods[2], vec![HIGH_TARGET])], "Release");
}

/// A 64-bit program's DoDragDrop of a data object and an IDropSource on
/// its heap above 4 GiB, its `&effect` up there too (#1652): the source's
/// QueryContinueDrag and GiveFeedback through its whole vtable and method
/// addresses, a target's DragEnter given the whole data object, the data
/// object asked through its own, the effect written whole.
#[test]
fn a_64_bit_drag_s_source_and_data_object_above_4_gib_are_called_whole() {
    use crate::kernel::pe::ImportName;
    use crate::win32::nt6::testing::High;
    const HIGH_DATA: u64 = 0x2_0000_6000;
    const HIGH_SOURCE: u64 = 0x2_0000_6100;
    const HIGH_TARGET: u64 = 0x2_0000_6200;
    const EFFECT: u64 = 0x2_0000_8000;
    let data: Vec<u64> = (0..12).map(|i| 0x3_0000_0000 + 0x10 * i).collect();
    let source: Vec<u64> = (0..5).map(|i| 0x3_0000_1000 + 0x10 * i).collect();
    let target: Vec<u64> = (0..7).map(|i| 0x3_0000_2000 + 0x10 * i).collect();
    // No window under the pointer, the left button held, no more input.
    with_screen(|s| *s = None);
    take_shell_drops();
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.script = Some(Default::default());
        shared.gui.cursor = (50, 50);
        shared.gui.keys[0x01] = 0x80;
    }
    let mut memory = High::new();
    memory.object(HIGH_DATA, 0x2_0000_7000, &data);
    memory.object(HIGH_SOURCE, 0x2_0000_7100, &source);
    memory.object(HIGH_TARGET, 0x2_0000_7200, &target);
    let _ = memory.write_bytes_at(EFFECT, &[0xAA; 4]);
    let wide = [HIGH_DATA, HIGH_SOURCE, u64::from(COPY), EFFECT];
    let narrow: Vec<u32> = wide.iter().map(|&value| value as u32).collect();
    let result = crate::win32::x64::with_whole(&ctx, &wide, || crate::win32::ole::dispatch(&ctx, &mut memory, "ole32.dll", &ImportName::ByName("DoDragDrop".into()), &narrow)).unwrap().value;
    assert_eq!(result, DRAGDROP_S_CANCEL, "no more input: cancelled");
    let calls = memory.take_calls();
    assert_eq!(calls[..2], [(source[3], vec![HIGH_SOURCE, 0, u64::from(MK_LBUTTON)]), (source[4], vec![HIGH_SOURCE, 0])], "QueryContinueDrag, GiveFeedback");
    assert!(calls.iter().all(|(method, args)| source.contains(method) && args[0] == HIGH_SOURCE), "{calls:x?}");
    assert_eq!(memory.read_bytes_at(EFFECT, 4), Some(vec![0; 4]), "DROPEFFECT_NONE, at the whole address");
    // Over a target of the program: DragEnter(data object, keys, point,
    // &effect), the data object whole; QueryGetData(CF_HDROP) asked of it.
    let local = Local::Ole { hwnd: 0x40, target: HIGH_TARGET };
    let calls = super::target::Calls { cell: 0x500 };
    calls.enter(&ctx, &mut memory, local, HIGH_DATA, MK_LBUTTON, (50, 60), COPY);
    assert_eq!(memory.take_calls(), [(target[3], vec![HIGH_TARGET, HIGH_DATA, u64::from(MK_LBUTTON), 50 | (60 << 32), 0x500])]);
    assert!(object_has_files(&ctx, &mut memory, HIGH_DATA), "the fake answers S_OK");
    let calls = memory.take_calls();
    assert_eq!((calls.len(), calls[0].0, calls[0].1[0]), (1, data[5], HIGH_DATA), "{calls:x?}");
}

/// A 64-bit target's FORMATETC, STGMEDIUM, IID and out pointer above
/// 4 GiB, given to the copy of another program's data object (#1652):
/// read and written at their whole addresses.
#[test]
fn a_64_bit_target_s_pointers_above_4_gib_reach_the_copied_data_object_whole() {
    use crate::win32::nt6::testing::High;
    const FORMAT: u64 = 0x2_0000_3800;
    const MEDIUM: u64 = 0x2_0000_3900;
    const OUT: u64 = 0x2_0000_3A00;
    let ctx = process(&[]);
    let mut memory = High::new();
    let text: Vec<u8> = "hi".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let object = snapshot_object(&ctx, &mut memory, vec![(ClipFormat::Standard(13), text.clone())]);
    assert_ne!(object, 0);
    let layout = OleLayout { x64: true };
    let _ = memory.write_bytes_at(FORMAT, &layout.formatetc(13, TYMED_HGLOBAL));
    let call = |memory: &mut High, method: &str, wide: &[u64]| {
        let narrow: Vec<u32> = wide.iter().map(|&value| value as u32).collect();
        crate::win32::x64::with_whole(&ctx, wide, || data_method(&ctx, memory, method, &narrow))
    };
    assert_eq!(call(&mut memory, "QueryGetData", &[object.into(), FORMAT]), S_OK);
    assert_eq!(call(&mut memory, "GetData", &[object.into(), FORMAT, MEDIUM]), S_OK);
    let (tymed, handle, release) = layout.read_medium_at(&mut memory, MEDIUM);
    assert_eq!((tymed, release), (TYMED_HGLOBAL, 0));
    assert_eq!(memory.read_bytes(handle, text.len()), Some(text));
    assert_ne!(memory.read_u32(MEDIUM as u32), Some(TYMED_HGLOBAL), "nothing at the low half");
    let _ = memory.write_bytes_at(FORMAT, &IID_IDATAOBJECT);
    assert_eq!(call(&mut memory, "QueryInterface", &[object.into(), FORMAT, OUT]), S_OK);
    assert_eq!(memory.read_bytes_at(OUT, 8), Some(u64::from(object).to_le_bytes().to_vec()));
}

/// CoCreateInstance(CLSID_DragDropHelper) from a 64-bit program whose IID
/// and out pointer are on its heap above 4 GiB (#1653): the helper written
/// whole at the out pointer, its QueryInterface answering at a whole out
/// pointer too.
#[test]
fn a_64_bit_program_makes_the_drag_image_helper_with_pointers_above_4_gib() {
    use crate::win32::nt6::testing::High;
    const CLSID_AT: u64 = 0x2_0000_3000;
    const IID_AT: u64 = 0x2_0000_3010;
    const OUT: u64 = 0x2_0000_3100;
    let ctx = process(&[]);
    ctx.shared.borrow_mut().x64 = true;
    let mut memory = High::new();
    let _ = memory.write_bytes_at(CLSID_AT, &CLSID_DRAG_DROP_HELPER);
    let _ = memory.write_bytes_at(IID_AT, &IID_IDROPTARGETHELPER);
    let _ = memory.write_bytes_at(OUT, &[0xAA; 16]);
    let wide = [CLSID_AT, 0, 1, IID_AT, OUT];
    let narrow: Vec<u32> = wide.iter().map(|&value| value as u32).collect();
    let made = crate::win32::x64::with_whole(&ctx, &wide, || crate::win32::com::dispatch(&ctx, &mut memory, "CoCreateInstance", &narrow)).unwrap().value;
    assert_eq!(made, S_OK);
    let target = crate::win32::nt6::typeinfo::read_ptr(&mut memory, OUT);
    assert!(target != 0 && target < 1 << 32, "OTW's own helper, written whole: {target:#x}");
    assert_eq!(memory.read_u32(OUT as u32), Some(0), "nothing at the low half");
    // Its QueryInterface(IID_IDragSourceHelper, &out) with the out
    // pointer above 4 GiB.
    let _ = memory.write_bytes_at(IID_AT, &IID_IDRAGSOURCEHELPER);
    let wide = [target, IID_AT, OUT + 8];
    let narrow: Vec<u32> = wide.iter().map(|&value| value as u32).collect();
    let hr = crate::win32::x64::with_whole(&ctx, &wide, || helper_method(&ctx, &mut memory, "DropTgtHelper_QueryInterface", &narrow));
    assert_eq!(hr, S_OK);
    assert_eq!(crate::win32::nt6::typeinfo::read_ptr(&mut memory, OUT + 8), target - 8, "the source helper's interface, before the target's");
}
