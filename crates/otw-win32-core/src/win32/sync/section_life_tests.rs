//! A section goes with its last handle in any process, and its memory
//! with its last view (#1504): its views outlive its handles (each holds
//! the section's memory), its name does not (`sec1504-windows.txt`, as
//! measured on Windows: OpenFileMapping of the name fails with
//! ERROR_FILE_NOT_FOUND while a view is left, and CreateFileMapping makes
//! a new section). It was kept for good, with its memory, its name and
//! (a file's mapping given to another process) its host file.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::host_files_tests::{folder, open_in, parent_and_child, Proc};
use crate::kernel::memory::GuestMemory;
use crate::win32::kobj::{self, Object};

const NAME: u32 = 0x6E00;
/// The name in the ANSI code page, as `sec1504.c`'s A calls pass it.
const NAME_A: u32 = 0x6F00;
const PATH: u32 = 0x6C00;
const PAGE_READWRITE: u64 = 4;
const SEC_RESERVE: u64 = 0x0400_0000;
const FILE_MAP_WRITE: u64 = 2;
const ME: u64 = u64::MAX;
const SIZE: u64 = 0x1_0000;

/// What Windows printed (`scripts/windows-oracle/sec1504.c`, Server 2025
/// and 2022, x64 and x86 alike).
const WINDOWS: &str = include_str!("../testdata/sec1504-windows.txt");

fn result(p: &Proc, ok: bool) -> String {
    if ok {
        "ok".into()
    } else {
        format!("err{}", p.ctx.shared.borrow().last_error)
    }
}

fn set_name(p: &mut Proc, name: &str) {
    let wide: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    p.m.write_bytes(NAME, &wide).unwrap();
    p.m.write_bytes(NAME_A, &[name.as_bytes(), &[0]].concat()).unwrap();
}

/// A paging-file section of 64 KiB named as `set_name` left it (0: none).
fn make(p: &mut Proc, protect: u64, named: bool) -> u64 {
    p.k32("CreateFileMappingW", &[ME, 0, protect, 0, SIZE, if named { u64::from(NAME) } else { 0 }])
}

/// `sec1504.c`'s `make`: CreateFileMappingA of 64 KiB named as `set_name`
/// left it, of the paging file or (`file`) of a new 64 KiB file whose
/// handle is closed after.
fn make_a(p: &mut Proc, protect: u64, file: bool) -> u64 {
    let mut f = ME;
    if file {
        p.m.write_bytes(PATH, b"C:\\Host1493\\s1504.bin\0").unwrap();
        // GENERIC_READ | GENERIC_WRITE, every sharing, CREATE_ALWAYS.
        f = p.k32("CreateFileA", &[u64::from(PATH), 0xC000_0000, 7, 0, 2, 0x80, 0]);
        assert_ne!(f as u32, u32::MAX, "CreateFileA");
        p.k32("SetFilePointer", &[f, SIZE, 0, 0]);
        assert_eq!(p.k32("SetEndOfFile", &[f]), 1);
    }
    let section = p.k32("CreateFileMappingA", &[f, 0, protect, 0, SIZE, u64::from(NAME_A)]);
    if file {
        p.k32("CloseHandle", &[f]);
    }
    section
}

/// A writable view of all of it, its first page committed (a
/// SEC_RESERVE section's are not).
fn map(p: &mut Proc, section: u64) -> u32 {
    let view = p.k32("MapViewOfFile", &[section, FILE_MAP_WRITE, 0, 0, SIZE]) as u32;
    assert_ne!(view, 0, "MapViewOfFile {section:#x}: error {}", p.ctx.shared.borrow().last_error);
    // MEM_COMMIT, PAGE_READWRITE.
    p.k32("VirtualAlloc", &[u64::from(view), 0x1000, 0x1000, PAGE_READWRITE]);
    view
}

fn byte(p: &mut Proc, at: u32) -> u8 {
    p.m.read_bytes(at, 1).unwrap()[0]
}

/// `sec1504.c`'s `probe`: what the name gives now, `old` a view of the
/// first section left (its first byte 'A').
fn probe(p: &mut Proc, label: &str, protect: u64, old: Option<u32>) -> String {
    let opened = p.k32("OpenFileMappingA", &[0xF_001F, 0, u64::from(NAME_A)]);
    let open = result(p, opened != 0);
    if opened != 0 {
        p.k32("CloseHandle", &[opened]);
    }
    // (Of the paging file for a file's section too, as `sec1504.c` makes it.)
    let made = make_a(p, protect, false);
    let error = p.ctx.shared.borrow().last_error;
    let (mut first, mut old_first) = (0xFF, 0xFF);
    if made != 0 {
        let view = map(p, made);
        first = byte(p, view);
        p.m.write_bytes(view, b"B").unwrap();
        if let Some(old) = old {
            old_first = byte(p, old);
        }
        p.k32("UnmapViewOfFile", &[u64::from(view)]);
        p.k32("CloseHandle", &[made]);
    }
    format!("{label} open={open} create={}/err{error} byte={first:02x} old={old_first:02x}", if made != 0 { "ok" } else { "fail" })
}

/// `sec1504.c`'s `run` for paging-file sections (`page`), SEC_RESERVE
/// ones (`reserve`) and a file's (`file`, #1507): its lines.
fn run(parent: &mut Proc, child: &mut Proc, kind: &str, protect: u64, file: bool) -> Vec<String> {
    let tag = format!("{}-{kind}", parent.pid());
    let mut lines = Vec::new();

    // The handle closed, a view left.
    set_name(parent, &format!("Local\\otw1504-{tag}-a"));
    let section = make_a(parent, protect, file);
    let view = map(parent, section);
    parent.m.write_bytes(view, b"A").unwrap();
    let closed = parent.k32("CloseHandle", &[section]) == 1;
    lines.push(format!("{kind}-view-left close={}", result(parent, closed)));
    lines.push(probe(parent, &format!("{kind}-view-left"), protect, Some(view)));
    set_name(child, &format!("Local\\otw1504-{tag}-a"));
    let opened = child.k32("OpenFileMappingA", &[0xF_001F, 0, u64::from(NAME_A)]);
    lines.push(format!("{kind}-view-left-child open={}", result(child, opened != 0)));
    parent.k32("UnmapViewOfFile", &[u64::from(view)]);
    lines.push(probe(parent, &format!("{kind}-view-left-then-unmapped"), protect, None));

    // No view, the handle closed.
    set_name(parent, &format!("Local\\otw1504-{tag}-b"));
    let section = make_a(parent, protect, file);
    let view = map(parent, section);
    parent.m.write_bytes(view, b"A").unwrap();
    parent.k32("UnmapViewOfFile", &[u64::from(view)]);
    parent.k32("CloseHandle", &[section]);
    lines.push(probe(parent, &format!("{kind}-all-gone"), protect, None));

    // Two handles, one closed, the view unmapped.
    set_name(parent, &format!("Local\\otw1504-{tag}-c"));
    let section = make_a(parent, protect, file);
    let second = parent.k32("OpenFileMappingA", &[0xF_001F, 0, u64::from(NAME_A)]);
    let view = map(parent, section);
    parent.m.write_bytes(view, b"A").unwrap();
    parent.k32("UnmapViewOfFile", &[u64::from(view)]);
    parent.k32("CloseHandle", &[section]);
    let again = map(parent, second);
    let first = byte(parent, again);
    parent.k32("UnmapViewOfFile", &[u64::from(again)]);
    lines.push(probe(parent, &format!("{kind}-second-handle byte={first:02x}"), protect, None));
    parent.k32("CloseHandle", &[second]);

    // A duplicate of the handle left.
    set_name(parent, &format!("Local\\otw1504-{tag}-d"));
    let section = make_a(parent, protect, file);
    let copy = parent.dup(ME, section, ME);
    let view = map(parent, section);
    parent.m.write_bytes(view, b"A").unwrap();
    parent.k32("CloseHandle", &[section]);
    lines.push(probe(parent, &format!("{kind}-duplicate-left"), protect, Some(view)));
    parent.k32("UnmapViewOfFile", &[u64::from(view)]);
    parent.k32("CloseHandle", &[copy]);
    lines
}

/// The ends of the harness's two processes.
fn end(parent: Proc, child: Proc) {
    let (child_pid, parent_pid) = (child.pid(), parent.pid());
    drop(child);
    kobj::with(|k| k.close_all(child_pid));
    drop(parent);
    kobj::with(|k| k.close_all(parent_pid));
}

#[test]
fn a_named_sections_name_goes_with_its_last_handle_while_its_views_stay_as_on_windows() {
    let _drive = folder("sec1504");
    let (mut parent, mut child, _, process) = parent_and_child(0);
    for (kind, protect, file) in [("page", PAGE_READWRITE, false), ("reserve", PAGE_READWRITE | SEC_RESERVE, false), ("file", PAGE_READWRITE, true)] {
        let want: Vec<&str> = WINDOWS.lines().filter(|line| line.starts_with(&format!("{kind}-"))).collect();
        assert_eq!(want.len(), 7, "{kind}: the testdata's lines");
        assert_eq!(run(&mut parent, &mut child, kind, protect, file), want, "{kind}");
    }
    parent.k32("CloseHandle", &[process]);
    end(parent, child);
}

/// The section's memory, to see when it goes (whether anything holds it
/// still), and the object.
struct Memory(Box<dyn Fn() -> bool>);

impl Memory {
    fn of(p: &Proc, handle: u64) -> (Memory, u64) {
        kobj::with(|k| {
            let alive: Box<dyn Fn() -> bool> = match k.get(p.pid(), handle as u32) {
                Some(Object::Section { memory, .. }) => {
                    let memory = std::sync::Arc::downgrade(memory);
                    Box::new(move || memory.strong_count() > 0)
                }
                // (Its first 64 KiB piece, made as it was first mapped.)
                Some(Object::ReservedSection { pieces, .. }) => {
                    let piece = pieces.lock().unwrap_or_else(|p| p.into_inner()).get(&0).map(std::sync::Arc::downgrade).expect("mapped");
                    Box::new(move || piece.strong_count() > 0)
                }
                other => panic!("no section: {other:?}"),
            };
            (Memory(alive), k.object_id(p.pid(), handle as u32).unwrap())
        })
    }

    fn alive(&self) -> bool {
        (self.0)()
    }
}

/// Firefox's, .NET's and LibreOffice's way with shared memory: a section
/// made in one process, given to another (DuplicateHandle into it), mapped
/// in both, the handles closed at once. Their views stay the same memory
/// both ways until the last is unmapped; then the memory goes. The object
/// went with the last handle.
#[test]
fn a_sections_views_in_two_processes_share_its_memory_after_its_handles_and_free_it_after_the_last() {
    let (mut parent, mut child, _, process) = parent_and_child(0);
    for (named, protect) in [(false, PAGE_READWRITE), (true, PAGE_READWRITE), (false, PAGE_READWRITE | SEC_RESERVE), (true, PAGE_READWRITE | SEC_RESERVE)] {
        let what = format!("named {named}, protect {protect:#x}");
        let name = format!("Local\\otw1504-views-{}-{named}-{protect:x}", parent.pid());
        set_name(&mut parent, &name);
        let section = make(&mut parent, protect, named);
        assert_ne!(section, 0);
        let theirs = parent.dup(ME, section, process);
        let mine = map(&mut parent, section);
        let there = map(&mut child, theirs);
        let (memory, id) = Memory::of(&parent, section);
        assert_eq!(child.k32("CloseHandle", &[theirs]), 1);
        assert_eq!(parent.k32("CloseHandle", &[section]), 1);
        assert!(!kobj::with(|k| k.has_object(id)), "{what}: the section outlived its handles");
        assert!(memory.alive(), "{what}: its memory went with views left");
        parent.m.write_bytes(mine + 0x10, b"parent").unwrap();
        assert_eq!(child.m.read_bytes(there + 0x10, 6).unwrap(), b"parent", "{what}");
        child.m.write_bytes(there + 0x20, b"child").unwrap();
        assert_eq!(parent.m.read_bytes(mine + 0x20, 5).unwrap(), b"child", "{what}");
        if named {
            let opened = child.k32("OpenFileMappingW", &[0xF_001F, 0, u64::from(NAME)]);
            assert_eq!((opened, child.ctx.shared.borrow().last_error), (0, 2), "{what}: the name outlived the handles");
        }
        assert_eq!(parent.k32("UnmapViewOfFile", &[u64::from(mine)]), 1);
        assert!(memory.alive(), "{what}: the child's view is left");
        assert_eq!(child.m.read_bytes(there + 0x10, 6).unwrap(), b"parent", "{what}");
        assert_eq!(child.k32("UnmapViewOfFile", &[u64::from(there)]), 1);
        assert!(!memory.alive(), "{what}: the memory outlived the last view");
    }
    parent.k32("CloseHandle", &[process]);
    end(parent, child);
}

/// 120 sections made, given, mapped in two processes, unmapped and
/// closed: none is left, nor its memory, nor a handle (the table stays as
/// it was). 120 is ten times each combination of the cases below (named or
/// not, which handle goes first, which of four names): the least that runs
/// every one of them.
#[test]
fn sections_made_and_let_go_across_two_processes_leave_nothing() {
    let (mut parent, mut child, _, process) = parent_and_child(0);
    let handles = |p: &Proc| kobj::with(|k| k.handle_count(p.pid()));
    let before = (handles(&parent), handles(&child));
    let mut left = Vec::new();
    for n in 0..120u32 {
        let named = n % 2 == 0;
        if named {
            let name = format!("Local\\otw1504-many-{}-{}", parent.pid(), n % 4);
            set_name(&mut parent, &name);
        }
        let section = make(&mut parent, PAGE_READWRITE, named);
        assert_ne!(section, 0, "cycle {n}");
        // (Each name made anew: the last cycle's section of that name went.)
        assert_eq!(parent.ctx.shared.borrow().last_error, 0, "cycle {n}");
        let (memory, id) = Memory::of(&parent, section);
        let theirs = parent.dup(ME, section, process);
        let mine = map(&mut parent, section);
        let there = map(&mut child, theirs);
        parent.m.write_bytes(mine, &n.to_le_bytes()).unwrap();
        assert_eq!(child.m.read_u32(there), Some(n));
        // Handles and views let go in either order.
        if n % 3 == 0 {
            parent.k32("CloseHandle", &[section]);
            child.k32("UnmapViewOfFile", &[u64::from(there)]);
            child.k32("CloseHandle", &[theirs]);
            parent.k32("UnmapViewOfFile", &[u64::from(mine)]);
        } else {
            parent.k32("UnmapViewOfFile", &[u64::from(mine)]);
            child.k32("UnmapViewOfFile", &[u64::from(there)]);
            child.k32("CloseHandle", &[theirs]);
            parent.k32("CloseHandle", &[section]);
        }
        left.push((memory, id));
    }
    assert_eq!((handles(&parent), handles(&child)), before, "handles left");
    assert_eq!(left.iter().filter(|(_, id)| kobj::with(|k| k.has_object(*id))).count(), 0, "sections left");
    assert_eq!(left.iter().filter(|(memory, _)| memory.alive()).count(), 0, "memory left");
    parent.k32("CloseHandle", &[process]);
    end(parent, child);
}

/// A file's mapping given to another process (#1400) holds a host file
/// of its own there (`Object::FileMapping`), which went with nothing: it
/// goes now with the last handle, and the view's with the view.
#[test]
fn a_files_mapping_given_to_another_process_lets_go_of_its_host_file_with_its_handle_and_view() {
    let drive = folder("map1504");
    let measured = crate::host_fds::open_in(&drive.join("Host1493")).is_some();
    let (mut parent, mut child, files, process) = parent_and_child(1);
    let file = files[0];
    // PAGE_READWRITE, the file's size (4 bytes, "abcd").
    let mapping = parent.k32("CreateFileMappingA", &[file, 0, PAGE_READWRITE, 0, 0, 0]);
    assert_ne!(mapping, 0);
    let theirs = parent.dup(ME, mapping, process);
    let id = kobj::with(|k| k.object_id(child.pid(), theirs as u32)).unwrap();
    assert!(matches!(kobj::with(|k| k.get(child.pid(), theirs as u32).cloned()), Some(Object::FileMapping { .. })));
    assert_eq!(parent.k32("CloseHandle", &[mapping]), 1);
    assert_eq!(parent.k32("CloseHandle", &[file]), 1);
    let view = child.k32("MapViewOfFile", &[theirs, FILE_MAP_WRITE, 0, 0, 0]) as u32;
    assert_ne!(view, 0, "error {}", child.ctx.shared.borrow().last_error);
    assert_eq!(child.m.read_bytes(view, 4).unwrap(), b"abcd");
    assert_eq!(child.k32("CloseHandle", &[theirs]), 1);
    assert!(!kobj::with(|k| k.has_object(id)), "the given mapping outlived its handle");
    child.m.write_bytes(view, b"Z").unwrap();
    assert_eq!(child.m.read_bytes(view, 4).unwrap(), b"Zbcd", "the view is left");
    assert_eq!(child.k32("UnmapViewOfFile", &[u64::from(view)]), 1);
    if measured {
        assert_eq!(open_in(&drive), 0, "host files left");
    }
    // What the view wrote reached the file.
    parent.m.write_bytes(PATH, b"C:\\Host1493\\x0.data\0").unwrap();
    // GENERIC_READ, every sharing, OPEN_EXISTING.
    let again = parent.k32("CreateFileA", &[u64::from(PATH), 0x8000_0000, 7, 0, 3, 0x80, 0]);
    assert_ne!(again as u32, u32::MAX);
    parent.m.write_bytes(0x6A00, &[0; 4]).unwrap();
    assert_eq!(parent.k32("ReadFile", &[again, 0x6A00, 4, 0x6B08, 0]), 1);
    assert_eq!(parent.m.read_bytes(0x6A00, 4).unwrap(), b"Zbcd");
    parent.k32("CloseHandle", &[again]);
    parent.k32("CloseHandle", &[process]);
    end(parent, child);
    if measured {
        assert_eq!(open_in(&drive), 0, "host files left at the end");
    }
}

/// A named file's mapping is the session's section of that name (#1507):
/// another process opens it by the A or the W call, CreateFileMapping of
/// the name (of the paging file or of the file) gives it with
/// ERROR_ALREADY_EXISTS, and every view of it in either process is the
/// file's pages (#1401's cache): what one writes the other reads at once.
/// Its name goes with its last handle while the views stay; an event's
/// name is no file's section (ERROR_INVALID_HANDLE).
#[test]
fn a_named_files_mapping_is_the_sessions_section_shared_by_another_process() {
    let _drive = folder("named1507");
    let (mut parent, mut child, files, process) = parent_and_child(2);
    let name = format!("Local\\otw1507-{}", parent.pid());
    set_name(&mut parent, &name);
    set_name(&mut child, &name);
    // PAGE_READWRITE, the file's size (4 bytes, "abcd").
    let mapping = parent.k32("CreateFileMappingW", &[files[0], 0, PAGE_READWRITE, 0, 0, u64::from(NAME)]);
    assert_ne!(mapping, 0, "error {}", parent.ctx.shared.borrow().last_error);
    assert_eq!(parent.ctx.shared.borrow().last_error, 0);
    let opened = child.k32("OpenFileMappingA", &[0xF_001F, 0, u64::from(NAME_A)]);
    assert_ne!(opened, 0, "OpenFileMappingA: error {}", child.ctx.shared.borrow().last_error);
    let by_w = child.k32("OpenFileMappingW", &[0xF_001F, 0, u64::from(NAME)]);
    assert_ne!(by_w, 0, "OpenFileMappingW");
    // Made again, of the paging file or of another file: the same section.
    let again = child.k32("CreateFileMappingW", &[ME, 0, PAGE_READWRITE, 0, SIZE, u64::from(NAME)]);
    assert_eq!((again != 0, child.ctx.shared.borrow().last_error), (true, 183));
    let other_file = parent.k32("CreateFileMappingA", &[files[1], 0, PAGE_READWRITE, 0, 0, u64::from(NAME_A)]);
    assert_eq!((other_file != 0, parent.ctx.shared.borrow().last_error), (true, 183));
    let id = kobj::with(|k| k.object_id(parent.pid(), mapping as u32)).unwrap();
    for (p, handle) in [(&child, opened), (&child, by_w), (&child, again), (&parent, other_file)] {
        assert_eq!(kobj::with(|k| k.object_id(p.pid(), handle as u32)), Some(id), "{handle:#x}");
    }

    let mine = parent.k32("MapViewOfFile", &[mapping, FILE_MAP_WRITE, 0, 0, 0]) as u32;
    let there = child.k32("MapViewOfFile", &[opened, FILE_MAP_WRITE, 0, 0, 0]) as u32;
    assert!(mine != 0 && there != 0, "views {mine:#x} {there:#x}");
    assert_eq!(child.m.read_bytes(there, 4).unwrap(), b"abcd");
    parent.m.write_bytes(mine, b"P").unwrap();
    assert_eq!(child.m.read_bytes(there, 1).unwrap(), b"P", "the parent's write in the child's view");
    child.m.write_bytes(there + 1, b"C").unwrap();
    assert_eq!(parent.m.read_bytes(mine, 4).unwrap(), b"PCcd", "the child's write in the parent's view");
    let also = child.k32("MapViewOfFile", &[again, FILE_MAP_WRITE, 0, 0, 0]) as u32;
    assert_ne!(also, 0);
    assert_eq!(child.m.read_bytes(also, 4).unwrap(), b"PCcd");
    assert_eq!(child.k32("UnmapViewOfFile", &[u64::from(also)]), 1);

    // Every handle closed, the views left: the name is gone, in either
    // process, and the views are the file's still.
    for handle in [opened, by_w, again] {
        assert_eq!(child.k32("CloseHandle", &[handle]), 1);
    }
    for handle in [mapping, other_file] {
        assert_eq!(parent.k32("CloseHandle", &[handle]), 1);
    }
    assert!(!kobj::with(|k| k.has_object(id)), "the section outlived its handles");
    for p in [&mut parent, &mut child] {
        assert_eq!((p.k32("OpenFileMappingA", &[0xF_001F, 0, u64::from(NAME_A)]), p.ctx.shared.borrow().last_error), (0, 2));
    }
    parent.m.write_bytes(mine + 2, b"Q").unwrap();
    assert_eq!(child.m.read_bytes(there, 4).unwrap(), b"PCQd");
    assert_eq!(parent.k32("UnmapViewOfFile", &[u64::from(mine)]), 1);
    assert_eq!(child.k32("UnmapViewOfFile", &[u64::from(there)]), 1);
    // What the views wrote is the file's.
    parent.m.write_bytes(0x6A00, &[0; 4]).unwrap();
    parent.k32("SetFilePointer", &[files[0], 0, 0, 0]);
    assert_eq!(parent.k32("ReadFile", &[files[0], 0x6A00, 4, 0x6B08, 0]), 1);
    assert_eq!(parent.m.read_bytes(0x6A00, 4).unwrap(), b"PCQd");

    // An event's name: no file's section is made or opened by it.
    let event_name = format!("Local\\otw1507-event-{}", parent.pid());
    set_name(&mut parent, &event_name);
    let event = parent.k32("CreateEventW", &[0, 1, 0, u64::from(NAME)]);
    assert_ne!(event, 0);
    for function in ["CreateFileMappingW", "CreateFileMappingA"] {
        let at = if function.ends_with('W') { NAME } else { NAME_A };
        let made = parent.k32(function, &[files[0], 0, PAGE_READWRITE, 0, 0, u64::from(at)]);
        assert_eq!((made, parent.ctx.shared.borrow().last_error), (0, 6), "{function} of an event's name");
    }
    parent.k32("CloseHandle", &[event]);
    for file in files {
        parent.k32("CloseHandle", &[file]);
    }
    parent.k32("CloseHandle", &[process]);
    end(parent, child);
}
