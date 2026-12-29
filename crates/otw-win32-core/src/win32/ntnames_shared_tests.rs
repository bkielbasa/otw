//! Directory and link handles in another process, and a directory in a
//! directory that went (#2369): what `obj2369.c`'s "dirs" part did on
//! Windows, done by a 32-bit and a 64-bit process of the test's own and
//! the child it starts, printed the same way, against the lines it
//! printed there.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::syscall::SystemCalls;
use crate::win32::LaunchOptions;

/// `scripts/windows-oracle/obj2369.c`'s "dirs" lines (runs in its notes).
const WINDOWS: &str = include_str!("testdata/obj2369-dirs-windows.txt");
/// The lines about the probe's child process itself.
const THE_PROBES: &[&str] = &["child started ", "child's turn ", "child over ", "child ended 0x"];
/// The directories the child holds a handle to, or none (`plain`).
const HELD: [&str; 6] = ["inh", "flagged", "plain", "dup", "moved", "pulled"];
const ME: u64 = u64::MAX;
/// (OBJ_CASE_INSENSITIVE | OBJ_INHERIT.)
const INHERIT: u32 = 0x42;

impl Process {
    /// The probe's `opened`.
    fn dir_at(&mut self, label: &str, attributes: u64) {
        let (status, handle) = self.open_dir(1, attributes);
        self.lines.push(format!("{label} status={status:#010x}"));
        self.shut(handle);
    }

    fn event_at(&mut self, label: &str, attributes: u64) {
        let (status, handle) = self.open_event(attributes);
        self.say(label, status);
        self.shut(handle);
    }

    fn link_at(&mut self, label: &str, attributes: u64) {
        let (status, handle) = self.open_link(attributes);
        self.say(label, status);
        self.shut(handle);
    }

    fn granted_of(&mut self, label: &str, handle: u64) {
        self.m.write_bytes(INFO, &[0; 64]).unwrap();
        self.nt("NtQueryObject", &[handle, 0, INFO.into(), 56, RET.into()]);
        self.lines.push(format!("{label} granted={:#07x}", self.m.read_u32(INFO + 4).unwrap()));
    }

    /// The probe's `target_of`.
    fn target_of(&mut self, label: &str, link: u64) {
        self.m.write_bytes(TARGET, &vec![0; 2 * self.ptr as usize]).unwrap();
        self.m.write_bytes(TARGET + 2, &128u16.to_le_bytes()).unwrap();
        self.m.write_ptr(TARGET + self.ptr, u64::from(TARGET_TEXT)).unwrap();
        let status = self.nt("NtQuerySymbolicLinkObject", &[link, TARGET.into(), RET.into()]);
        let mut line = format!("{label} target status={status:#010x}");
        if status == 0 {
            line += &format!(" {}", self.text_at(TARGET));
        }
        self.lines.push(line);
    }

    /// DuplicateHandle of `from`'s `handle` into `to` (0: nowhere): what
    /// it returned and the copy.
    fn duplicate(&mut self, from: u64, handle: u64, to: u64, options: u64) -> (u32, u64) {
        self.m.write_ptr(OUT, 0).unwrap();
        let out = if to == 0 { 0 } else { u64::from(OUT) };
        let ok = self.call("KERNEL32.dll", "DuplicateHandle", &[from, handle, to, out, 0, 0, options]);
        (ok, self.m.read_ptr(OUT).unwrap())
    }

    /// A handle to the process `other`.
    fn process(&self, other: &Process) -> u64 {
        u64::from(crate::win32::sync::process_handle(&self.ctx, other.ctx.shared.borrow().pid))
    }

    /// The child CreateProcess starts, inheriting handles.
    fn start(&self) -> Process {
        let options = LaunchOptions { inherit: true, ..Default::default() };
        let mut started = crate::win32::spawn::prepare(&self.ctx, b"C:\\OBJ2369.EXE", b"OBJ2369.EXE child", b"", options, true);
        let ctx = ApiContext { shared: started.state(), ..Default::default() };
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = self.ptr == 8;
            shared.needs_nt = true;
        }
        Process { ctx, m: Sparse::new(self.ptr), ptr: self.ptr, lines: Vec::new() }
    }
}

/// The probe's `dirs`.
fn probe(ptr: u32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut me = Process::new(ptr);
    let base = format!("\\BaseNamedObjects\\otw-obj2369-{}", ptr * 8);
    let a = me.attr(0, &base);
    let (status, dir) = me.make_dir(a);
    me.say("create", status);
    let a = me.attr_flags(dir, Some("inh"), INHERIT);
    let (status, inh) = me.make_dir(a);
    me.say("inh", status);
    me.granted_of("inh", inh);
    let a = me.attr(inh, "inside");
    let (status, inside) = me.make_event(a);
    me.say("inh event", status);
    let a = me.attr_flags(dir, Some("inh.link"), INHERIT);
    let (status, inh_link) = me.make_link(a, "target-inh");
    me.say("inh.link", status);
    let a = me.attr(dir, "flagged");
    let (status, flagged) = me.make_dir(a);
    me.say("flagged", status);
    let set = me.call("KERNEL32.dll", "SetHandleInformation", &[flagged, 1, 1]);
    me.lines.push(format!("flagged set inherit {set}"));
    let a = me.attr(dir, "plain");
    let (status, plain) = me.make_dir(a);
    me.say("plain", status);
    let a = me.attr(dir, "dup");
    let (status, dup) = me.make_dir(a);
    me.say("dup", status);
    let a = me.attr(dup, "inside");
    let (status, dup_inside) = me.make_event(a);
    me.say("dup event", status);
    let a = me.attr(dir, "dup.link");
    let (status, dup_link) = me.make_link(a, "target-dup");
    me.say("dup.link", status);
    let a = me.attr(dir, "moved");
    let (status, moved) = me.make_dir(a);
    me.say("moved", status);
    let a = me.attr(dir, "pulled");
    let (status, pulled) = me.make_dir(a);
    me.say("pulled", status);
    let a = me.attr(dir, "taken");
    let (status, taken) = me.make_dir(a);
    me.say("taken", status);

    let mut child = me.start();
    let to_child = me.process(&child);
    let (ok, childs_dup) = me.duplicate(ME, dup, to_child, 2);
    me.lines.push(format!("dup given {ok}"));
    let (ok, childs_dup_link) = me.duplicate(ME, dup_link, to_child, 2);
    me.lines.push(format!("dup.link given {ok}"));
    // (DUPLICATE_SAME_ACCESS | DUPLICATE_CLOSE_SOURCE.)
    let (ok, childs_moved) = me.duplicate(ME, moved, to_child, 3);
    me.lines.push(format!("moved given {ok}"));
    lines.append(&mut me.lines);

    child.granted_of("child inherited dir", inh);
    let a = child.attr(inh, "inside");
    child.event_at("child event by inherited root", a);
    child.list("child inherited dir", inh);
    child.target_of("child inherited link", inh_link);
    child.list("child dir inherited by flag", flagged);
    child.granted_of("child duplicated dir", childs_dup);
    let a = child.attr(childs_dup, "inside");
    child.event_at("child event by duplicated root", a);
    child.list("child duplicated dir", childs_dup);
    child.target_of("child duplicated link", childs_dup_link);
    child.list("child moved dir", childs_moved);
    let parent = child.process(&me);
    let (ok, childs_pulled) = child.duplicate(parent, pulled, ME, 2);
    child.lines.push(format!("child pulls {ok}"));
    child.list("child pulled dir", childs_pulled);
    // (DUPLICATE_CLOSE_SOURCE, to nowhere.)
    let (ok, _) = child.duplicate(parent, taken, 0, 1);
    child.lines.push(format!("child takes {ok}"));
    lines.append(&mut child.lines);

    // The child closed `taken`; the rest the parent closes.
    let a = me.attr(dir, "taken");
    me.dir_at("taken, closed by the child", a);
    let status = me.nt("NtClose", &[taken]);
    me.say("taken's handle closed here", status);
    let status = me.nt("NtClose", &[moved]);
    me.say("moved's handle closed here", status);
    for handle in [inh, inh_link, flagged, plain, dup, dup_link, pulled] {
        me.shut(handle);
    }
    for name in HELD {
        let a = me.attr(dir, name);
        me.dir_at(&format!("{name}, the child's handle"), a);
    }
    let a = me.attr(dir, "inh.link");
    me.link_at("inh.link, the child's handle", a);
    let a = me.attr(dir, "dup.link");
    me.link_at("dup.link, the child's handle", a);
    let a = me.attr(dir, "inh\\inside");
    me.event_at("inh's event by path", a);
    let a = me.attr(dir, "dup\\inside");
    me.event_at("dup's event by path", a);
    me.list("the child's handles", dir);
    lines.append(&mut me.lines);

    let a = child.attr(inh, "by.child");
    let (status, _made) = child.make_event(a);
    child.say("child event in inherited dir", status);
    let a = child.attr(inh, "inside");
    child.event_at("child event by inherited root, parent's closed", a);
    child.list("child inherited dir, parent's closed", inh);
    let status = child.nt("NtClose", &[childs_moved]);
    child.say("child closes moved", status);
    let status = child.nt("NtClose", &[childs_dup_link]);
    child.say("child closes duplicated link", status);
    lines.append(&mut child.lines);

    let a = me.attr(dir, "inh\\by.child");
    me.event_at("the child's event by path", a);
    let a = me.attr(dir, "moved");
    me.dir_at("moved, closed by the child", a);
    let a = me.attr(dir, "dup.link");
    me.link_at("dup.link, closed by the child", a);
    me.list("the child closed two", dir);
    SystemCalls::ended(&child.ctx);

    for name in HELD {
        let a = me.attr(dir, name);
        me.dir_at(&format!("{name}, child ended"), a);
    }
    let a = me.attr(dir, "inh.link");
    me.link_at("inh.link, child ended", a);
    let a = me.attr(dir, "inh\\inside");
    me.event_at("inh's event by path, child ended", a);
    let a = me.attr(dir, "inh\\by.child");
    me.event_at("the child's event by path, child ended", a);
    me.list("child ended", dir);
    me.shut(inside);
    me.shut(dup_inside);

    // A directory in a directory whose last handle closed.
    let a = me.attr(dir, "outer");
    let (status, outer) = me.make_dir(a);
    me.say("outer", status);
    let a = me.attr(outer, "nested");
    let (status, nested) = me.make_dir(a);
    me.say("nested", status);
    let a = me.attr(nested, "deep");
    let (status, deep) = me.make_event(a);
    me.say("deep", status);
    me.shut(outer);
    let a = me.attr(dir, "outer\\nested");
    me.dir_at("nested by path, outer closed", a);
    let a = me.attr(dir, "outer\\nested\\deep");
    me.event_at("deep by path, outer closed", a);
    let a = me.attr(nested, "deep");
    me.event_at("deep by nested's handle, outer closed", a);
    let a = me.attr(nested, "fresh");
    let (status, fresh) = me.make_event(a);
    me.say("an event in nested, outer closed", status);
    let a = me.attr(nested, "fresh");
    me.event_at("the event by nested's handle", a);
    me.list("nested, outer closed", nested);
    let a = me.attr(nested, "below");
    let (status, below) = me.make_dir(a);
    me.say("a directory in nested, outer closed", status);
    me.shut(below);
    let a = me.attr(dir, "outer");
    let (status, outer) = me.make_dir(a);
    me.say("outer anew", status);
    let a = me.attr(dir, "outer\\nested");
    me.dir_at("nested by path, outer anew", a);
    me.list("outer anew", outer);
    let a = me.attr(outer, "nested");
    let (status, again) = me.make_dir(a);
    me.say("nested anew", status);
    let a = me.attr(dir, "outer\\nested\\deep");
    me.event_at("deep by path, both anew", a);
    me.list("nested anew", again);
    me.list("nested of old", nested);
    for handle in [again, outer, fresh, deep, nested] {
        me.shut(handle);
    }
    me.list("at the end", dir);
    me.shut(dir);
    lines.append(&mut me.lines);
    lines
}

fn replay(ptr: u32) {
    let windows: Vec<&str> = WINDOWS.lines().filter(|line| !line.starts_with('#') && !THE_PROBES.iter().any(|label| line.starts_with(label))).collect();
    let otw = probe(ptr);
    let wrong: Vec<String> = windows.iter().zip(&otw).filter(|(windows, otw)| windows != otw).map(|(windows, otw)| format!("{otw} (Windows: {windows})")).collect();
    assert!(wrong.is_empty(), "{} lines differ:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(otw.len(), windows.len());
}

#[test]
fn handles_in_another_process_of_a_32_bit_one_as_on_windows() {
    replay(4);
}

#[test]
fn handles_in_another_process_of_a_64_bit_one_as_on_windows() {
    replay(8);
}

/// The issue's own case, by itself: a directory lives on by the handle
/// DuplicateHandle put into another process, until that process ends.
#[test]
fn a_handle_given_to_another_process_keeps_the_name() {
    let mut me = Process::new(8);
    let other = Process::new(8);
    let path = "\\BaseNamedObjects\\otw-obj2369-given";
    let a = me.attr(0, path);
    let (status, dir) = me.make_dir(a);
    assert_eq!(status, 0);
    let to_other = me.process(&other);
    let (ok, theirs) = me.duplicate(ME, dir, to_other, 2);
    assert_eq!(ok, 1);
    me.shut(dir);
    assert_eq!(made(path).as_deref(), Some(path), "held by the other process's handle");
    assert_eq!(directory_of(&other.ctx, theirs as u32).as_deref(), Some(path), "a directory's handle there");
    assert_eq!(directory_of(&me.ctx, theirs as u32), None, "and none here");
    SystemCalls::ended(&other.ctx);
    assert_eq!(made(path), None, "gone with the process");
    let a = me.attr(0, path);
    assert_eq!(me.open_dir(1, a).0, STATUS_OBJECT_NAME_NOT_FOUND);
}

/// #2760: processes that went without saying so (a unit test's, one given
/// up in the middle of a call) left holders kept by their states' places in
/// memory, and a child whose state was put at such a place read one as its
/// inherited handle: another process's directory or link.
#[test]
fn an_inherited_handle_is_the_parents_after_processes_went_without_a_word() {
    let mut pids = Vec::new();
    for round in 0..32 {
        let mut parent = Process::new(8);
        let path = format!("\\BaseNamedObjects\\otw-2760-{round}");
        let a = parent.attr_flags(0, Some(&path), INHERIT);
        let (status, handle) = parent.make_dir(a);
        assert_eq!(status, 0);
        let child = parent.start();
        assert_eq!(directory_of(&child.ctx, handle as u32), Some(path), "round {round}");
        pids.extend([&parent, &child].map(|p| p.ctx.shared.borrow().pid));
    }
    for pid in pids {
        crate::win32::spawn::ended_pid(pid, 0, None);
    }
}

/// #2760: a process ended by its id alone (given up, #349) holds nothing
/// more: not by the handles it made, nor by one it was given.
#[test]
fn a_process_ended_by_its_id_holds_nothing_more() {
    let mut me = Process::new(8);
    let other = Process::new(8);
    let (dir, link) = ("\\BaseNamedObjects\\otw-2760-given-up", "\\BaseNamedObjects\\otw-2760-given-up.link");
    let a = me.attr(0, dir);
    let (status, handle) = me.make_dir(a);
    assert_eq!(status, 0);
    let a = me.attr(0, link);
    assert_eq!(me.make_link(a, "target-2760").0, 0);
    let to_other = me.process(&other);
    assert_eq!(me.duplicate(ME, handle, to_other, 2).0, 1);
    crate::win32::spawn::ended_pid(me.ctx.shared.borrow().pid, 0, None);
    assert_eq!(made(dir).as_deref(), Some(dir), "held by the other process's handle");
    let key = crate::win32::ntobject::win32_name(link).to_ascii_lowercase();
    assert_eq!(link_target(&key), None, "the link only it held");
    crate::win32::spawn::ended_pid(other.ctx.shared.borrow().pid, 0, None);
    assert_eq!(made(dir), None);
}

/// #2469: what is kept by a handle's value that went unseen is not the
/// next handle's of that value: a thread's handle read as the old
/// directory's, granted 0x000F000F.
#[test]
fn what_a_handle_gone_unseen_held_is_not_the_next_ones() {
    let new = Process::new(8);
    let handle = 0x7FFC;
    let holder = Holder { owner: owner(&new.ctx), pid: crate::win32::tid::next_id(), handle, granted: DIRECTORY_ALL_ACCESS };
    names().push(Named { key: String::new(), name: "\\otw-2469".into(), target: None, holders: vec![holder] });
    assert_eq!(granted(&new.ctx, handle), None);
    assert_eq!(directory_of(&new.ctx, handle), None);
    SystemCalls::ended(&new.ctx);
    assert!(!names().iter().any(|named| named.name == "\\otw-2469"), "gone with the process");
}

#[test]
fn what_is_below_a_directory_that_went_has_no_path() {
    let mut names = vec![
        Named { key: "\\a".into(), name: "\\A".into(), target: None, holders: vec![Holder { owner: 1, pid: 1, handle: 4, granted: 1 }] },
        Named { key: "\\a\\b".into(), name: "\\A\\B".into(), target: None, holders: vec![Holder { owner: 1, pid: 1, handle: 8, granted: 1 }] },
        Named { key: "\\ab".into(), name: "\\Ab".into(), target: None, holders: vec![Holder { owner: 1, pid: 1, handle: 12, granted: 1 }] },
    ];
    let went = release(&mut names, |holder| holder.handle == 4);
    assert_eq!(went.len(), 1);
    assert_eq!(went[0].0, "\\a");
    let keys: Vec<&str> = names.iter().map(|named| named.key.as_str()).collect();
    assert_eq!(keys, [format!("{}\\b", went[0].1).as_str(), "\\ab"], "what was below it is named apart, its neighbour is not");
    assert_eq!(names[0].name, format!("{}\\B", went[0].1));
    assert!(went[0].1.starts_with("\\\u{1}gone\\"));
}
