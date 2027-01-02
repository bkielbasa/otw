//! The journal of the kept security descriptors (#3047): what a drive
//! keeps after a write stopped at every step of it, what many changes
//! cost, and that tables written before there was a journal are read.
//! The files are in memory here ([`Memory`]), and stop where told.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::acl::{self, Ace, ACCESS_ALLOWED};
use super::kept;
use super::kept_log::{Files, Kept, Op, Which, LOG_LIMIT};
use super::object_acl::{self, default_control, Label, Object, Stored, Table};
use super::sid::Sid;

/// The three files in memory. A write is a number of steps (making or
/// emptying a file, each byte, the flush, a rename, a removal); with
/// `left` steps to go everything stops, as at a crash or a power cut:
/// what was done stays, the step and all after it fail.
#[derive(Clone, Default)]
struct Memory {
    file: Option<Vec<u8>>,
    new: Option<Vec<u8>>,
    log: Option<Vec<u8>>,
    left: Option<usize>,
    stopped: bool,
    /// Stop the whole caller (`panic_any(Crash)`), as a power cut does.
    crash: bool,
    /// A file system whose rename does not replace.
    no_replace: bool,
    /// Journal writes, whole tables, bytes.
    wrote: (u32, u32, u64),
}

struct Crash;

impl Memory {
    fn step(&mut self) -> Result<(), String> {
        match &mut self.left {
            Some(0) => {
                self.stopped = true;
                if self.crash {
                    std::panic::panic_any(Crash);
                }
                Err("stopped".into())
            }
            Some(left) => {
                *left -= 1;
                Ok(())
            }
            None => Ok(()),
        }
    }

    fn of(&mut self, which: Which) -> &mut Option<Vec<u8>> {
        match which {
            Which::File => &mut self.file,
            Which::New => &mut self.new,
            Which::Log => &mut self.log,
        }
    }

    fn put(&mut self, which: Which, text: &[u8]) -> Result<(), String> {
        for byte in text {
            self.step()?;
            self.of(which).as_mut().ok_or("no file")?.push(*byte);
        }
        // The flush.
        self.step()
    }
}

impl Files for Memory {
    fn read(&self, which: Which) -> Option<Vec<u8>> {
        match which {
            Which::File => self.file.clone(),
            Which::New => self.new.clone(),
            Which::Log => self.log.clone(),
        }
    }

    fn write_new(&mut self, text: &[u8]) -> Result<(), String> {
        self.step()?;
        self.new = Some(Vec::new());
        self.put(Which::New, text)?;
        self.wrote = (self.wrote.0, self.wrote.1 + 1, self.wrote.2 + text.len() as u64);
        Ok(())
    }

    fn promote(&mut self) -> Result<(), String> {
        if self.new.is_none() {
            return Err("no NEW".into());
        }
        if self.no_replace && self.file.is_some() {
            self.step()?;
            self.file = None;
        }
        self.step()?;
        self.file = self.new.take();
        Ok(())
    }

    fn write_log(&mut self, text: &[u8], afresh: bool) -> Result<(), String> {
        if afresh {
            self.step()?;
            self.log = Some(Vec::new());
        }
        self.put(Which::Log, text)?;
        self.wrote = (self.wrote.0 + 1, self.wrote.1, self.wrote.2 + text.len() as u64);
        Ok(())
    }
}

fn file(path: &str) -> Object {
    object_acl::file(path).unwrap()
}

fn admins() -> Sid {
    Sid::parse("S-1-5-32-544").unwrap()
}

fn list(flags: u8, protected: bool) -> Stored {
    Stored { dacl: Some(acl::build(&[Ace::new(ACCESS_ALLOWED, flags, 0x1F_01FF, admins())])), protected, control: default_control(protected) }
}

/// What the files keep, read as at a start (on a copy: reading may rename
/// NEW).
fn read(files: &Memory) -> Table {
    let mut copy = Memory { left: None, stopped: false, ..files.clone() };
    Kept::load(Some(&mut copy)).table
}

/// `ops` made and written as one write (the table whole, or not) to the
/// drive `files`, stopped at every step of it in turn. However it is
/// stopped the drive keeps the table as it was or as it is with all of
/// `ops`; a write that only failed is made good by the next one; a drive
/// read after a stop takes a further change. The files after the write
/// run to its end.
fn written(files: &Memory, ops: &[Op], whole: bool) -> Memory {
    let old = read(files);
    let run = |disk: &mut Memory, left: Option<usize>| {
        let mut kept = Kept::load(Some(disk));
        disk.left = left;
        for op in ops {
            kept.change(op.clone());
        }
        let job = kept.take_as(whole).expect("changes wait");
        let result = job.run(disk);
        (kept, job, result)
    };
    let mut done = files.clone();
    let (mut kept, job, result) = run(&mut done, None);
    assert!(result.is_ok());
    kept.done(job, result);
    assert!(!kept.waiting() && !kept.urgent());
    let new = kept.table.clone();
    assert_eq!(read(&done), new, "what was written is what is in memory");
    let further = Op::Owner(file(r"C:\Otw3047\further.txt"), admins());
    let mut cuts = 0;
    for cut in 0.. {
        assert!(cut < 100_000, "a write of so many steps");
        let mut disk = files.clone();
        let (mut kept, job, result) = run(&mut disk, Some(cut));
        if !disk.stopped {
            assert!(result.is_ok());
            break;
        }
        cuts += 1;
        // A crash there: the old table or the new one, nothing between.
        let after = read(&disk);
        assert!(after == old || after == new, "stopped after {cut} steps of {ops:?}: {after:?}");
        if result.is_ok() {
            assert_eq!(after, new, "said written at step {cut}");
        }
        // The drive read then takes the next change.
        let mut restarted = Memory { left: None, stopped: false, ..disk.clone() };
        let mut again = Kept::load(Some(&mut restarted));
        again.change(further.clone());
        let next = again.take().unwrap();
        let went = next.run(&mut restarted);
        assert!(went.is_ok(), "after a stop at step {cut}");
        let mut expected = after.clone();
        expected.apply(&further);
        assert_eq!(read(&restarted), expected, "a change after a stop at step {cut}");
        // No crash, only a write that failed: the changes wait, and the
        // next write takes them.
        let failed = result.is_err();
        kept.done(job, result);
        assert_eq!(kept.waiting(), failed, "step {cut}");
        assert_eq!(kept.table, new, "in force in memory whatever the drive does");
        disk.left = None;
        disk.stopped = false;
        if let Some(retry) = kept.take() {
            let went = retry.run(&mut disk);
            assert!(went.is_ok(), "retried after step {cut}");
            kept.done(retry, went);
        }
        assert_eq!(read(&disk), new, "made good after a failure at step {cut}");
    }
    assert!(cuts > 0);
    done
}

fn first_changes() -> Vec<Op> {
    vec![
        Op::Dacl(file(r"C:\ProgramData\Vendor"), list(3, true)),
        Op::Owner(file(r"C:\ProgramData\Vendor"), admins()),
        Op::Owner(file(r"C:\ProgramData\Vendor\a file.txt"), admins()),
        Op::Label(file(r"C:\Users\Bob\AppData\LocalLow\Odd%\tName"), Label { rid: 0x1000, policy: 1 }),
        Op::Dacl(Object::Key(vec!["HKEY_LOCAL_MACHINE".into(), "SOFTWARE".into(), "VENDOR".into()]), Stored { dacl: None, protected: false, control: default_control(false) }),
        Op::Dacl(file(r"C:\ProgramData\Vendor\Deep"), Stored { dacl: list(0, true).dacl, protected: true, control: 0 }),
    ]
}

fn later_changes() -> Vec<Op> {
    vec![
        // A rename takes what is kept below; what was at the new name goes.
        Op::Prune(file(r"C:\ProgramData\Renamed")),
        Op::Move(file(r"C:\ProgramData\Vendor"), file(r"C:\ProgramData\Renamed")),
        Op::Dacl(file(r"C:\ProgramData\Renamed"), list(0x13, true)),
        // A file deleted, a label taken away, one object forgotten.
        Op::Prune(file(r"C:\ProgramData\Renamed\a file.txt")),
        Op::Unlabel(file(r"C:\Users\Bob\AppData\LocalLow\Odd%\tName")),
        Op::Forget(Object::Key(vec!["HKEY_LOCAL_MACHINE".into(), "SOFTWARE".into(), "VENDOR".into()])),
        // A new folder where the old one was: it starts afresh.
        Op::Dacl(file(r"C:\ProgramData\Vendor"), list(3, false)),
    ]
}

#[test]
fn a_write_stopped_at_any_step_leaves_the_old_table_or_the_new_one() {
    for no_replace in [false, true] {
        let empty = Memory { no_replace, ..Memory::default() };
        // The journal made, with the first changes.
        let first = written(&empty, &first_changes(), false);
        assert!(first.file.is_none() && first.new.is_none(), "no table yet: the journal is all there is");
        assert_eq!(first.wrote, (1, 0, first.log.as_ref().unwrap().len() as u64), "one write for six changes");
        // Lines added to it.
        let second = written(&first, &later_changes(), false);
        let table = read(&second);
        assert_eq!(table.stored.get(&file(r"C:\ProgramData\Renamed\Deep")).map(|s| s.control), Some(0));
        assert!(table.stored[&file(r"C:\ProgramData\Renamed")].protected);
        assert!(!table.stored[&file(r"C:\ProgramData\Vendor")].protected, "the new folder's own");
        assert!(table.owners.contains_key(&file(r"C:\ProgramData\Renamed")) && !table.owners.contains_key(&file(r"C:\ProgramData\Vendor")));
        assert!(!table.owners.contains_key(&file(r"C:\ProgramData\Renamed\a file.txt")), "deleted");
        assert!(table.labels.is_empty() && table.stored.len() == 3);
        // The table written whole, with one more change: the journal's
        // lines are of the generation before, and it is emptied.
        let third = written(&second, &[Op::Label(file(r"C:\ProgramData\Renamed"), Label { rid: 0x3000, policy: 1 })], true);
        assert_eq!(third.log.as_deref(), Some(&b""[..]));
        assert!(third.new.is_none());
        assert!(third.file.as_ref().is_some_and(|text| text.starts_with(b"OTW security descriptors 1\ngeneration 1\n")));
        // The journal started again after it, and added to.
        let fourth = written(&third, &[Op::Prune(file(r"C:\ProgramData\Renamed\Deep"))], false);
        let fifth = written(&fourth, &[Op::Owner(file(r"C:\ProgramData\Vendor\new.txt"), admins())], false);
        // And whole again, over a table that is there.
        let sixth = written(&fifth, &[Op::Forget(file(r"C:\ProgramData\Vendor"))], true);
        assert!(sixth.file.as_ref().is_some_and(|text| text.starts_with(b"OTW security descriptors 1\ngeneration 2\n")));
        let last = read(&sixth);
        assert_eq!(last.stored.len(), 1);
        assert_eq!(last.labels.len(), 1);
        assert!(last.owners.contains_key(&file(r"C:\ProgramData\Vendor\new.txt")));
    }
}

#[test]
fn a_whole_new_table_found_at_the_start_is_renamed_and_never_written_over() {
    for no_replace in [false, true] {
        let first = written(&Memory { no_replace, ..Memory::default() }, &first_changes(), true);
        let old = read(&first);
        // The next whole write stopped once NEW was whole, before the
        // rename: NEW is the table, the old journal's lines are not its.
        let mut kept = Kept::load(Some(&mut first.clone()));
        for op in later_changes() {
            kept.change(op);
        }
        let new = kept.table.clone();
        let text = kept::format(&new, kept.disk().generation + 1);
        let crashed = Memory { new: Some(text.into_bytes()), ..first.clone() };
        assert_ne!(old, new);
        assert_eq!(read(&crashed), new);
        // The rename at the start stopped at each of its steps.
        for cut in 0..3 {
            let mut disk = Memory { left: Some(cut), ..crashed.clone() };
            let found = Kept::load(Some(&mut disk));
            assert_eq!(found.table, new, "stopped after {cut} steps");
            assert_eq!(found.disk().in_new, disk.stopped, "{cut}");
            assert_eq!(read(&disk), new, "and read again after {cut} steps");
            // Still NEW (the rename failed, the machine went on): changes
            // go to the journal, and the next whole table is not written
            // over the one in use.
            let mut found = found;
            disk.left = None;
            disk.stopped = false;
            let more = [Op::Owner(file(r"C:\Otw3047\x"), admins())];
            found.change(more[0].clone());
            let job = found.take_as(false).unwrap();
            let went = job.run(&mut disk);
            assert!(went.is_ok());
            found.done(job, went);
            found.change(Op::Owner(file(r"C:\Otw3047\y"), admins()));
            let job = found.take_as(true).unwrap();
            let went = job.run(&mut disk);
            assert_eq!(went.map(|disk| (disk.generation, disk.in_new)), Ok((3, false)));
            assert!(disk.new.is_none());
            assert!(disk.file.as_ref().is_some_and(|text| text.starts_with(b"OTW security descriptors 1\ngeneration 3\n")));
            let after = read(&disk);
            assert!(after.owners.contains_key(&file(r"C:\Otw3047\x")) && after.owners.contains_key(&file(r"C:\Otw3047\y")));
            assert_eq!(after.stored, new.stored);
        }
    }
}

#[test]
fn a_line_whose_bytes_did_not_reach_the_disk_is_not_counted() {
    let first = written(&Memory::default(), &first_changes(), false);
    let second = written(&first, &later_changes(), false);
    let (old, new) = (read(&first), read(&second));
    let (before, whole) = (first.log.clone().unwrap(), second.log.clone().unwrap());
    // The file grown, the sectors not written (zeros), or not these
    // (something else): none of that write's changes counts, though some
    // of its lines are whole (a rename without the list that goes with it
    // would leave the file open).
    assert_ne!(old, new);
    for cut in before.len()..whole.len() {
        for fill in [0u8, 0xFF, b'\n', b'\t'] {
            let mut log = whole[..cut].to_vec();
            log.resize(whole.len(), fill);
            if log == whole {
                continue;
            }
            assert_eq!(read(&Memory { log: Some(log), ..second.clone() }), old, "cut at {cut}, filled with {fill}");
        }
    }
    // A byte changed in a line: it and the lines after it are not counted.
    let mut changed = whole.clone();
    changed[before.len() + 20] ^= 1;
    assert_eq!(read(&Memory { log: Some(changed), ..second.clone() }), read(&first));
    // A journal with such an end is not added to: the table is written
    // whole by the next change.
    let mut torn = Memory { log: Some([&whole[..], b"change\t0\t99\tgarb"].concat()), ..second.clone() };
    let mut kept = Kept::load(Some(&mut torn));
    assert!(kept.disk().torn);
    assert_eq!(kept.table, new);
    kept.change(Op::Owner(file(r"C:\Otw3047\x"), admins()));
    let job = kept.take().unwrap();
    let went = job.run(&mut torn);
    assert_eq!(went.map(|disk| (disk.generation, disk.lines, disk.torn)), Ok((1, 0, false)));
    assert!(read(&torn).owners.contains_key(&file(r"C:\Otw3047\x")));
}

#[test]
fn lines_of_another_generation_or_out_of_turn_are_passed_over() {
    // Each change a write of its own.
    let mut first = Memory::default();
    let mut kept = Kept::load(Some(&mut first));
    for op in first_changes() {
        kept.change(op);
        let job = kept.take().unwrap();
        let went = job.run(&mut first);
        kept.done(job, went);
    }
    let table = read(&first);
    assert_eq!(table, kept.table);
    let log = first.log.clone().unwrap();
    let lines: Vec<&[u8]> = log.split_inclusive(|byte| *byte == b'\n').collect();
    assert_eq!(lines.len(), first_changes().len());
    assert!(lines.iter().all(|line| line.starts_with(b"change\t0\t")));
    // The same changes in one write: lines that say more follow, and none
    // counts without the last.
    let together = written(&Memory::default(), &first_changes(), false).log.unwrap();
    let all: Vec<&[u8]> = together.split_inclusive(|byte| *byte == b'\n').collect();
    assert!(all[..5].iter().all(|line| line.starts_with(b"more\t0\t")) && all[5].starts_with(b"change\t0\t6\t"));
    assert_eq!(read(&Memory { log: Some(all[..5].concat()), ..Memory::default() }), Table::default());
    // A line missing: those after it are not done (they were made to a
    // table that had it).
    let without: Vec<u8> = [lines[0], lines[2], lines[3]].concat();
    let mut partial = Table::default();
    partial.apply(&first_changes()[0]);
    assert_eq!(read(&Memory { log: Some(without), ..Memory::default() }), partial);
    // The same line twice: once.
    let twice: Vec<u8> = [lines[0], lines[0], lines[1]].concat();
    assert_eq!(read(&Memory { log: Some(twice), ..Memory::default() }), partial);
    // A table of a later generation: none of them is its.
    let later = kept::format(&Table::default(), 1).into_bytes();
    assert_eq!(read(&Memory { file: Some(later), log: Some(log.clone()), ..Memory::default() }), Table::default());
    assert_eq!(read(&first), table);
}

#[test]
fn a_table_written_before_there_was_a_journal_is_read_and_added_to() {
    // As the kernels before #3047 left a drive: the table alone, written
    // whole at each change (here its seventh).
    let mut table = Table::default();
    for op in first_changes() {
        table.apply(&op);
    }
    let old = Memory { file: Some(kept::format(&table, 7).into_bytes()), ..Memory::default() };
    let mut kept = Kept::load(Some(&mut old.clone()));
    assert_eq!(kept.table, table);
    assert_eq!((kept.disk().generation, kept.disk().lines, kept.disk().torn), (7, 0, false));
    assert!(kept.take().is_none(), "nothing to write for a drive only read");
    // A change: one line, the table left as it is.
    let after = written(&old, &later_changes(), false);
    assert_eq!(after.file, old.file);
    assert_eq!(after.wrote, (1, 0, after.log.as_ref().unwrap().len() as u64));
    assert!(after.log.as_ref().unwrap().starts_with(b"more\t7\t1\tprune\tF\tC:\tPROGRAMDATA\tRENAMED\t"));
    // With a NEW a crash tore, as then: the table stands.
    let torn = Memory { new: Some(kept::format(&Table::default(), 8).into_bytes()[..40].to_vec()), ..old.clone() };
    assert_eq!(read(&torn), table);
    kept.change(Op::Owner(file(r"D:\elsewhere"), admins()));
    kept.change(Op::Dacl(Object::Kernel(7), list(0, false)));
    assert!(!kept.waiting(), "what is not drive C:'s stays in memory");
}

#[test]
fn many_changes_cost_their_lines_and_not_a_table_each() {
    // An installer that sets the list of each of 4,000 files, one call
    // (one write) each.
    let mut disk = Memory::default();
    let mut kept = Kept::load(Some(&mut disk));
    let mut lines = 0u64;
    for n in 0..4000 {
        kept.change(Op::Dacl(file(&format!(r"C:\Program Files\Vendor\Component {}\file{n}.dll", n % 40)), list(0, n % 2 == 0)));
        assert!(kept.urgent());
        let job = kept.take().unwrap();
        let before = disk.wrote;
        let went = job.run(&mut disk);
        assert!(went.is_ok());
        kept.done(job, went);
        if disk.wrote.1 == before.1 {
            lines += disk.wrote.2 - before.2;
        }
    }
    let (journal, tables, bytes) = disk.wrote;
    let table = kept::format(&kept.table, 0).len() as u64;
    assert!(lines > 2 * LOG_LIMIT, "{lines}");
    // Whole tables: one each time the journal outgrew its limit and the
    // table, so their bytes together stay within a few times the lines'.
    assert!((1..=3).contains(&tables), "{tables} whole tables for 4,000 changes");
    assert!(bytes < lines + 2 * table, "{bytes} bytes for {lines} of lines and a table of {table}");
    assert_eq!(journal, 4000, "a write for each call's change (a line, or the journal emptied after the table)");
    assert_eq!(read(&disk), kept.table);
    assert_eq!(kept.table.stored.len(), 4000);
    // Twice the changes, about twice the bytes: not four times.
    let half = {
        let mut disk = Memory::default();
        let mut kept = Kept::load(Some(&mut disk));
        for n in 0..2000 {
            kept.change(Op::Dacl(file(&format!(r"C:\Program Files\Vendor\Component {}\file{n}.dll", n % 40)), list(0, n % 2 == 0)));
            let job = kept.take().unwrap();
            let went = job.run(&mut disk);
            kept.done(job, went);
        }
        disk.wrote.2
    };
    assert!(bytes < 3 * half, "{bytes} for 4,000, {half} for 2,000");
    // Changes made in a row before a write go in one.
    let before = disk.wrote;
    for n in 0..200 {
        kept.change(Op::Owner(file(&format!(r"C:\ProgramData\Vendor\{n}")), admins()));
    }
    assert!(kept.waiting() && !kept.urgent(), "owners alone wait");
    let job = kept.take_as(false).unwrap();
    let went = job.run(&mut disk);
    kept.done(job, went);
    assert_eq!((disk.wrote.0 - before.0, disk.wrote.1 - before.1), (1, 0));
}

#[test]
fn what_is_read_is_what_was_in_memory_whatever_the_order_of_changes() {
    // Renames, deletes and new objects under old names, written in
    // batches of all sizes, the table whole now and then.
    let names = [r"C:\A", r"C:\A\B", r"C:\A\B\C", r"C:\D", r"C:\D\B", r"C:\E"];
    let mut seed = 0x3047u32;
    let mut next = |below: u32| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 16) % below
    };
    let mut disk = Memory::default();
    let mut kept = Kept::load(Some(&mut disk));
    for round in 0..300 {
        for _ in 0..=next(5) {
            let (one, other) = (file(names[next(6) as usize]), file(names[next(6) as usize]));
            kept.change(match next(7) {
                0 => Op::Dacl(one, list(next(4) as u8, next(2) == 0)),
                1 => Op::Label(one, Label { rid: 0x1000 * next(4), policy: 1 }),
                2 => Op::Owner(one, admins()),
                3 => Op::Unlabel(one),
                4 => Op::Forget(one),
                5 => Op::Prune(one),
                // (Onto itself, into itself and onto its own folder too:
                // done again from the journal, it comes to the same.)
                _ => Op::Move(one, other),
            });
        }
        let job = kept.take_as(next(9) == 0).unwrap();
        let went = job.run(&mut disk);
        assert!(went.is_ok());
        kept.done(job, went);
        assert_eq!(read(&disk), kept.table, "round {round}");
    }
    assert!(disk.wrote.1 > 5 && disk.wrote.0 > 200);
}

#[derive(Clone)]
struct SharedMemory(std::rc::Rc<core::cell::RefCell<Memory>>);

impl Files for SharedMemory {
    fn read(&self, which: Which) -> Option<Vec<u8>> {
        self.0.borrow().read(which)
    }

    fn write_new(&mut self, text: &[u8]) -> Result<(), String> {
        self.0.borrow_mut().write_new(text)
    }

    fn promote(&mut self) -> Result<(), String> {
        self.0.borrow_mut().promote()
    }

    fn write_log(&mut self, text: &[u8], afresh: bool) -> Result<(), String> {
        self.0.borrow_mut().write_log(text, afresh)
    }
}

/// Run `f` with `disk` as `drive`'s descriptor files (`kept::MEMORY`); a
/// stop (`Crash`) leaves the files and the drive where it stopped.
fn run_with_memory(drive: &std::path::Path, disk: &mut Memory, f: impl FnOnce()) {
    let shared = std::rc::Rc::new(core::cell::RefCell::new(disk.clone()));
    kept::MEMORY.with(|slot| *slot.borrow_mut() = Some((drive.to_path_buf(), Box::new(SharedMemory(shared.clone())))));
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    kept::MEMORY.with(|slot| *slot.borrow_mut() = None);
    *disk = shared.borrow().clone();
    if let Err(payload) = ran {
        if !payload.is::<Crash>() {
            std::panic::resume_unwind(payload);
        }
    }
}

/// A 64-bit process calling Win32 and NTDLL as a program does
/// (`SystemCalls::call`, so `kept_writer::settle` runs at each call's end).
struct Caller {
    ctx: crate::win32::ApiContext,
    m: crate::win32::nt6::testing::Sparse,
}

impl Caller {
    fn admin() -> Self {
        let ctx = crate::win32::ApiContext::default();
        let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = true;
            shared.pid = pid;
            shared.token = super::token::Token::user("Alice", Sid::parse("S-1-5-21-7-8-9-1000").unwrap(), true, "C:\\Users\\Alice", true);
        }
        Self { ctx, m: crate::win32::nt6::testing::Sparse::new(8) }
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        use crate::kernel::pe::ImportName;
        use crate::kernel::syscall::{Args, SystemCalls};
        use crate::win32::GuestMemory;
        self.ctx.shared.borrow_mut().last_error = 0;
        let teb = self.m.current_tib();
        self.m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, 0).unwrap();
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &ImportName::ByName(name.into()), &Args::from_wide(args, true), 0)
            .unwrap_or_else(|| panic!("{dll}!{name}"));
        (outcome.wide.unwrap_or(u64::from(outcome.value)), self.ctx.shared.borrow().last_error)
    }

    fn wide(&mut self, at: u32, text: &str) -> u64 {
        use crate::win32::GuestMemory;
        let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes(at, &bytes).unwrap();
        u64::from(at)
    }

    fn attributes(&mut self, at: u32, sd_at: u32, sddl: &str) -> u64 {
        use crate::win32::GuestMemory;
        let bytes = super::descriptor::from_sddl(sddl).unwrap();
        self.m.write_bytes(sd_at, &bytes).unwrap();
        self.m.write_u32(at, 24).unwrap();
        self.m.write_u64(at + 8, u64::from(sd_at)).unwrap();
        self.m.write_u32(at + 16, 0).unwrap();
        u64::from(at)
    }
}

impl Drop for Caller {
    fn drop(&mut self) {
        super::handles::process_ended(self.ctx.shared.borrow().pid);
    }
}

#[test]
fn a_file_or_folder_made_with_a_descriptor_has_its_line_written_before_it_is_made() {
    let drive = crate::win32::crt::TestDir::drive("kept-order-create-3067");
    std::fs::create_dir_all(drive.join("ProgramData")).unwrap();
    let sddl = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)S:(ML;OICI;NW;;;LW)";
    let bob = super::token::Token::user("Bob", Sid::parse("S-1-5-21-7-8-9-1001").unwrap(), false, "C:\\Users\\Bob", false);

    // 1. CreateDirectoryW, CreateFileW and NtCreateFile stopped at every
    // step of the journal write.
    for kind in ["dir", "file", "nt"] {
        let guest = match kind {
            "dir" => r"C:\ProgramData\Otw3067Dir",
            "file" => r"C:\ProgramData\Otw3067File.bin",
            _ => r"C:\ProgramData\Otw3067Nt.bin",
        };
        let host = drive.join(guest.strip_prefix("C:\\").unwrap().replace('\\', "/"));
        let target = file(guest);
        let mut between = false;
        for cut in 0.. {
            assert!(cut < 10_000, "{kind}: too many steps");
            let _ = if host.is_dir() { std::fs::remove_dir_all(&host) } else { std::fs::remove_file(&host) };
            object_acl::forget_drive();
            let mut disk = Memory { crash: true, left: Some(cut), ..Memory::default() };
            run_with_memory(&drive, &mut disk, || {
                let mut p = Caller::admin();
                let sa = p.attributes(0x4_0000, 0x4_1000, sddl);
                match kind {
                    "dir" => {
                        let name = p.wide(0x2_0000, guest);
                        assert_eq!(p.call("KERNEL32.dll", "CreateDirectoryW", &[name, sa]), (1, 0));
                    }
                    "file" => {
                        let name = p.wide(0x2_0000, guest);
                        let (h, err) = p.call("KERNEL32.dll", "CreateFileW", &[name, 0x4000_0000, 0, sa, 1, 0x80, 0]);
                        assert_ne!(h, u64::MAX, "{err}");
                        assert_eq!(p.call("KERNEL32.dll", "CloseHandle", &[h]).0, 1);
                    }
                    _ => {
                        use crate::win32::GuestMemory;
                        let nt = format!(r"\??\{guest}");
                        let units: Vec<u8> = nt.encode_utf16().flat_map(u16::to_le_bytes).collect();
                        p.m.write_bytes(0x2_1000, &units).unwrap();
                        p.m.write_bytes(0x2_0000, &[(units.len() as u16).to_le_bytes(), (units.len() as u16 + 2).to_le_bytes()].concat()).unwrap();
                        p.m.write_u64(0x2_0008, 0x2_1000).unwrap();
                        p.m.write_u32(0x2_0040, 48).unwrap();
                        for (at, v) in [(0x2_0048, 0), (0x2_0050, 0x2_0000), (0x2_0058, 0x40), (0x2_0060, 0x4_1000), (0x2_0068, 0)] {
                            p.m.write_u64(at, v).unwrap();
                        }
                        assert_eq!(p.call("ntdll.dll", "NtCreateFile", &[0x3_0000, 0xC010_0000, 0x2_0040, 0x3_0010, 0, 0x80, 0, 2, 0x20, 0, 0]).0, 0);
                        let h = p.m.read_u64(0x3_0000).unwrap();
                        assert_eq!(p.call("KERNEL32.dll", "CloseHandle", &[h]).0, 1);
                    }
                }
            });
            let table = read(&disk);
            let covered = table.stored.get(&target).is_some_and(|s| s.protected && s.dacl.is_some())
                && table.labels.get(&target).map(|l| l.rid) == Some(0x1000)
                && table.owners.get(&target) == Some(&admins());
            if host.exists() {
                assert!(covered, "{kind} at step {cut}: on the drive before its kept entry ({table:?})");
            } else if covered {
                between = true;
                // A stop between the steps: the entry is in the journal,
                // the object is not on the drive. Making an object there
                // without a descriptor after a restart forgets it.
                object_acl::forget_drive();
                let mut restarted = Memory { crash: false, left: None, ..disk.clone() };
                run_with_memory(&drive, &mut restarted, || {
                    let mut p = Caller::admin();
                    let name = p.wide(0x2_0000, guest);
                    if kind == "dir" {
                        assert_eq!(p.call("KERNEL32.dll", "CreateDirectoryW", &[name, 0]), (1, 0));
                    } else {
                        let (h, _) = p.call("KERNEL32.dll", "CreateFileW", &[name, 0x4000_0000, 0, 0, 1, 0x80, 0]);
                        assert_ne!(h, u64::MAX);
                        let _ = p.call("KERNEL32.dll", "CloseHandle", &[h]);
                    }
                });
                let after_plain = read(&restarted);
                assert!(!after_plain.stored.contains_key(&target) && !after_plain.labels.contains_key(&target), "{kind}: stale entry kept after plain create");
                let _ = if host.is_dir() { std::fs::remove_dir_all(&host) } else { std::fs::remove_file(&host) };
            }
            if !disk.stopped {
                assert!(host.exists() && covered, "{kind}: finished");
                assert_eq!(disk.wrote.0, 1, "{kind}: one journal write");
                // Read from the journal after a crash: shut to Bob.
                object_acl::forget_drive();
                let mut check = Memory { crash: false, left: None, ..disk.clone() };
                run_with_memory(&drive, &mut check, || {
                    let probe = if kind == "dir" { format!(r"{guest}\evil.exe") } else { guest.to_string() };
                    let decision = super::access::file(&bob, super::access::FileOp::Write, &probe, &|p| p.eq_ignore_ascii_case(guest));
                    assert_eq!(decision, super::access::Decision::Deny, "{kind}");
                });
                break;
            }
        }
        assert!(between, "{kind}: never stopped with the line written before the object was made");
    }

    // 2. Failed creates leave an existing protected object's entry alone,
    // and leave nothing for a path whose parent is missing.
    object_acl::forget_drive();
    let mut disk = Memory::default();
    run_with_memory(&drive, &mut disk, || {
        let mut p = Caller::admin();
        let shut = p.attributes(0x4_0000, 0x4_1000, sddl);
        let dir_name = p.wide(0x2_0000, r"C:\ProgramData\Otw3067Kept");
        assert_eq!(p.call("KERNEL32.dll", "CreateDirectoryW", &[dir_name, shut]), (1, 0));
        let file_name = p.wide(0x2_2000, r"C:\ProgramData\Otw3067Kept.bin");
        let (h, _) = p.call("KERNEL32.dll", "CreateFileW", &[file_name, 0x4000_0000, 0, shut, 1, 0x80, 0]);
        assert_eq!(p.call("KERNEL32.dll", "CloseHandle", &[h]).0, 1);

        let open = p.attributes(0x5_0000, 0x5_1000, "D:NO_ACCESS_CONTROL");
        assert_eq!(p.call("KERNEL32.dll", "CreateDirectoryW", &[dir_name, open]), (0, 183));
        assert_eq!(p.call("KERNEL32.dll", "CreateFileW", &[file_name, 0x4000_0000, 0, open, 1, 0x80, 0]), (u64::MAX, 80));
        let missing = p.wide(0x2_4000, r"C:\ProgramData\NoSuch3067\Child");
        assert_eq!(p.call("KERNEL32.dll", "CreateDirectoryW", &[missing, open]), (0, 3));
        assert_eq!(p.call("KERNEL32.dll", "CreateFileW", &[missing, 0x4000_0000, 0, open, 1, 0x80, 0]), (u64::MAX, 3));
    });
    let table = read(&disk);
    assert!(table.stored[&file(r"C:\ProgramData\Otw3067Kept")].dacl.is_some());
    assert!(table.stored[&file(r"C:\ProgramData\Otw3067Kept.bin")].dacl.is_some());
    assert!(!table.stored.contains_key(&file(r"C:\ProgramData\NoSuch3067\Child")));
    object_acl::forget_drive();
}

#[test]
fn a_rename_writes_the_new_names_entries_before_moving_and_forgets_the_old_after() {
    let drive = crate::win32::crt::TestDir::drive("kept-order-rename-3067");
    let sddl = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)S:(ML;OICI;NW;;;LW)";
    let bob = super::token::Token::user("Bob", Sid::parse("S-1-5-21-7-8-9-1001").unwrap(), false, "C:\\Users\\Bob", false);

    // 1. A protected folder (with a child that has its own list) renamed:
    // covered under both names before the rename and until the old name's
    // prune finishes after it.
    let setup_folder = |drive: &std::path::Path| {
        let _ = std::fs::remove_dir_all(drive.join("ProgramData"));
        std::fs::create_dir_all(drive.join("ProgramData")).unwrap();
        object_acl::forget_drive();
        let mut disk = Memory::default();
        run_with_memory(drive, &mut disk, || {
            let mut p = Caller::admin();
            let sa = p.attributes(0x4_0000, 0x4_1000, sddl);
            let vendor = p.wide(0x2_0000, r"C:\ProgramData\Vendor");
            assert_eq!(p.call("KERNEL32.dll", "CreateDirectoryW", &[vendor, sa]), (1, 0));
            let deep = p.wide(0x2_2000, r"C:\ProgramData\Vendor\Deep");
            let sub = p.attributes(0x4_2000, 0x4_3000, "D:P(A;;FA;;;BA)");
            assert_eq!(p.call("KERNEL32.dll", "CreateDirectoryW", &[deep, sub]), (1, 0));
        });
        disk
    };
    let base = setup_folder(&drive);
    assert!(read(&base).stored.contains_key(&file(r"C:\ProgramData\Vendor\Deep")));

    let (mut both_before, mut both_after) = (false, false);
    for cut in 0.. {
        assert!(cut < 10_000, "folder rename: too many steps");
        let mut disk = setup_folder(&drive);
        disk.crash = true;
        disk.left = Some(cut);
        run_with_memory(&drive, &mut disk, || {
            let mut p = Caller::admin();
            let from = p.wide(0x2_0000, r"C:\ProgramData\Vendor");
            let to = p.wide(0x2_2000, r"C:\ProgramData\Renamed");
            assert_eq!(p.call("KERNEL32.dll", "MoveFileExW", &[from, to, 0]), (1, 0));
        });
        let (old_there, new_there) = (drive.join("ProgramData/Vendor").exists(), drive.join("ProgramData/Renamed").exists());
        assert_ne!(old_there, new_there, "step {cut}");
        let table = read(&disk);
        let covers = |root: &str| {
            table.stored.get(&file(root)).is_some_and(|s| s.protected && s.dacl.is_some())
                && table.labels.get(&file(root)).map(|l| l.rid) == Some(0x1000)
                && table.owners.get(&file(root)) == Some(&admins())
                && table.stored.get(&file(&format!(r"{root}\Deep"))).is_some_and(|s| s.protected && s.dacl.is_some())
        };
        let (old_covered, new_covered) = (covers(r"C:\ProgramData\Vendor"), covers(r"C:\ProgramData\Renamed"));
        if old_there {
            assert!(old_covered, "step {cut}: old folder on drive without its entries ({table:?})");
            if new_covered {
                both_before = true;
            }
        }
        if new_there {
            assert!(new_covered, "step {cut}: new folder on drive without its entries ({table:?})");
            if old_covered {
                both_after = true;
            }
        }
        // Whichever name is on the drive after a crash, Bob is refused.
        object_acl::forget_drive();
        let mut check = Memory { crash: false, left: None, ..disk.clone() };
        run_with_memory(&drive, &mut check, || {
            let live = if new_there { r"C:\ProgramData\Renamed" } else { r"C:\ProgramData\Vendor" };
            let decision = super::access::file(&bob, super::access::FileOp::Write, &format!(r"{live}\evil.exe"), &|_| true);
            assert_eq!(decision, super::access::Decision::Deny, "step {cut} ({live})");
        });
        if !disk.stopped {
            assert!(new_there && new_covered && !old_covered, "old name forgotten once done");
            assert!(!table.stored.contains_key(&file(r"C:\ProgramData\Vendor\Deep")));
            assert!(!table.owners.contains_key(&file(r"C:\ProgramData\Vendor")));
            break;
        }
    }
    assert!(both_before, "never saw both names kept before the rename");
    assert!(both_after, "never saw both names kept right after the rename");

    // 2. A file that only inherited its folder's list (carried on move),
    // and SetFileInformationByHandle's FileRenameInfo replacing a target.
    for by_handle in [false, true] {
        let setup = |drive: &std::path::Path| {
            let _ = std::fs::remove_dir_all(drive.join("Safe"));
            let _ = std::fs::remove_dir_all(drive.join("Public"));
            std::fs::create_dir_all(drive.join("Public")).unwrap();
            object_acl::forget_drive();
            let mut disk = Memory::default();
            run_with_memory(drive, &mut disk, || {
                let mut p = Caller::admin();
                let sa = p.attributes(0x4_0000, 0x4_1000, sddl);
                let safe = p.wide(0x2_0000, r"C:\Safe");
                assert_eq!(p.call("KERNEL32.dll", "CreateDirectoryW", &[safe, sa]), (1, 0));
                let src = p.wide(0x2_2000, r"C:\Safe\setup.exe");
                let (h, _) = p.call("KERNEL32.dll", "CreateFileW", &[src, 0x4000_0000, 0, 0, 2, 0x80, 0]);
                let _ = p.call("KERNEL32.dll", "CloseHandle", &[h]);
                if by_handle {
                    let dst = p.wide(0x2_4000, r"C:\Public\setup.exe");
                    let open = p.attributes(0x4_2000, 0x4_3000, "D:NO_ACCESS_CONTROL");
                    let (h, _) = p.call("KERNEL32.dll", "CreateFileW", &[dst, 0x4000_0000, 0, open, 2, 0x80, 0]);
                    let _ = p.call("KERNEL32.dll", "CloseHandle", &[h]);
                }
            });
            disk
        };
        let mut saw_before = false;
        for cut in 0.. {
            assert!(cut < 10_000);
            let mut disk = setup(&drive);
            disk.crash = true;
            disk.left = Some(cut);
            run_with_memory(&drive, &mut disk, || {
                let mut p = Caller::admin();
                if by_handle {
                    use crate::win32::GuestMemory;
                    let src = p.wide(0x2_0000, r"C:\Safe\setup.exe");
                    // DELETE | GENERIC_READ
                    let (h, _) = p.call("KERNEL32.dll", "CreateFileW", &[src, 0x8001_0000, 7, 0, 3, 0, 0]);
                    let target = r"C:\Public\setup.exe";
                    let units: Vec<u8> = target.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                    p.m.write_u32(0x5_0000, 1).unwrap(); // ReplaceIfExists = TRUE
                    p.m.write_u64(0x5_0008, 0).unwrap();
                    p.m.write_u32(0x5_0010, (units.len() - 2) as u32).unwrap();
                    p.m.write_bytes(0x5_0014, &units).unwrap();
                    let size = 20 + units.len() as u32;
                    assert_eq!(p.call("KERNEL32.dll", "SetFileInformationByHandle", &[h, 3, 0x5_0000, u64::from(size)]), (1, 0));
                    let _ = p.call("KERNEL32.dll", "CloseHandle", &[h]);
                } else {
                    let from = p.wide(0x2_0000, r"C:\Safe\setup.exe");
                    let to = p.wide(0x2_2000, r"C:\Public\setup.exe");
                    assert_eq!(p.call("KERNEL32.dll", "MoveFileExW", &[from, to, 0]), (1, 0));
                }
            });
            let src_there = drive.join("Safe/setup.exe").exists();
            let dst_there = drive.join("Public/setup.exe").exists();
            let table = read(&disk);
            let dst_shut = table.stored.get(&file(r"C:\Public\setup.exe")).is_some_and(|s| s.protected && s.dacl.is_some());
            if src_there && dst_shut {
                saw_before = true;
            }
            if !src_there {
                assert!(dst_there && dst_shut, "by_handle={by_handle} step {cut}: moved file open on drive ({table:?})");
            }
            if !disk.stopped {
                assert!(dst_shut);
                break;
            }
        }
        assert!(saw_before, "by_handle={by_handle}: carried DACL not written before move");
    }

    // 3. Case-only rename keeps the list; failed renames leave an existing
    // target's list and an ancestor's list untouched.
    let mut disk = setup_folder(&drive);
    run_with_memory(&drive, &mut disk, || {
        let mut p = Caller::admin();
        let from = p.wide(0x2_0000, r"C:\ProgramData\Vendor");
        let same_case = p.wide(0x2_2000, r"C:\ProgramData\VENDOR");
        assert_eq!(p.call("KERNEL32.dll", "MoveFileExW", &[from, same_case, 0]), (1, 0));

        // Plain source onto existing protected target without replace, and
        // with replace (refused because target is a folder); and child
        // onto its own parent.
        let plain = p.wide(0x2_4000, r"C:\ProgramData\Plain.txt");
        let (h, _) = p.call("KERNEL32.dll", "CreateFileW", &[plain, 0x4000_0000, 0, 0, 2, 0x80, 0]);
        let _ = p.call("KERNEL32.dll", "CloseHandle", &[h]);
        assert_eq!(p.call("KERNEL32.dll", "MoveFileExW", &[plain, same_case, 0]), (0, 183));
        assert_eq!(p.call("KERNEL32.dll", "MoveFileExW", &[plain, same_case, 1]), (0, 5));
        let child = p.wide(0x2_6000, r"C:\ProgramData\VENDOR\Deep");
        assert_eq!(p.call("KERNEL32.dll", "MoveFileExW", &[child, same_case, 1]).0, 0);
    });
    let table = read(&disk);
    assert!(table.stored.get(&file(r"C:\ProgramData\Vendor")).is_some_and(|s| s.dacl.is_some()));
    assert!(table.stored.get(&file(r"C:\ProgramData\Vendor\Deep")).is_some_and(|s| s.dacl.is_some()));

    // 4. A host rename that fails after covering `to` rolls `to` back (to
    // its old list when `to` is still there, or to nothing when `to` was
    // never made).
    run_with_memory(&drive, &mut disk, || {
        let mut p = Caller::admin();
        let other = p.wide(0x2_0000, r"C:\ProgramData\NonEmpty");
        let other_sa = p.attributes(0x4_0000, 0x4_1000, "D:P(A;OICI;FA;;;BA)");
        assert_eq!(p.call("KERNEL32.dll", "CreateDirectoryW", &[other, other_sa]), (1, 0));
        let inside = p.wide(0x2_2000, r"C:\ProgramData\NonEmpty\keep.txt");
        let (h, _) = p.call("KERNEL32.dll", "CreateFileW", &[inside, 0x4000_0000, 0, 0, 2, 0x80, 0]);
        assert_ne!(h, u64::MAX);
        let _ = p.call("KERNEL32.dll", "CloseHandle", &[h]);
        super::kept_writer::flush();
    });
    let before_failed = read(&disk);
    run_with_memory(&drive, &mut disk, || {
        // Rename onto a non-empty folder: `to` stays on the drive.
        assert!(crate::win32::crt::move_host(&drive.join("ProgramData/Vendor"), &drive.join("ProgramData/NonEmpty")).is_err());
        // Rename under a missing folder: `to` is not on the drive.
        assert!(crate::win32::crt::move_host(&drive.join("ProgramData/Vendor"), &drive.join("ProgramData/Missing3067/Vendor")).is_err());
    });
    assert_eq!(read(&disk), before_failed, "rolled back on failed rename");

    // 5. ReplaceFileW on an open protected file: covered under every
    // temporary and final name on the drive at every step.
    let setup_replace = |drive: &std::path::Path| {
        let _ = std::fs::remove_dir_all(drive.join("Replace3067"));
        std::fs::create_dir_all(drive.join("Replace3067")).unwrap();
        object_acl::forget_drive();
        let mut disk = Memory::default();
        run_with_memory(drive, &mut disk, || {
            let mut p = Caller::admin();
            let sa = p.attributes(0x4_0000, 0x4_1000, sddl);
            for name in [r"C:\Replace3067\app.dll", r"C:\Replace3067\new.dll"] {
                let at = p.wide(0x2_0000, name);
                let (h, _) = p.call("KERNEL32.dll", "CreateFileW", &[at, 0x4000_0000, 0, sa, 2, 0x80, 0]);
                let _ = p.call("KERNEL32.dll", "CloseHandle", &[h]);
            }
        });
        disk
    };
    for cut in 0.. {
        assert!(cut < 10_000);
        let mut disk = setup_replace(&drive);
        disk.crash = true;
        disk.left = Some(cut);
        let mut held = (Caller::admin(), u64::MAX);
        run_with_memory(&drive, &mut disk, || {
            let old = held.0.wide(0x2_0000, r"C:\Replace3067\app.dll");
            // Open with FILE_SHARE_READ | FILE_SHARE_DELETE so ReplaceFileW
            // moves it aside first.
            let (h, _) = held.0.call("KERNEL32.dll", "CreateFileW", &[old, 0x8000_0000, 5, 0, 3, 0, 0]);
            held.1 = h;
            let new = held.0.wide(0x2_2000, r"C:\Replace3067\new.dll");
            assert_eq!(held.0.call("KERNEL32.dll", "ReplaceFileW", &[old, new, 0, 0, 0, 0]), (1, 0));
        });
        if held.1 != u64::MAX {
            let _ = held.0.call("KERNEL32.dll", "CloseHandle", &[held.1]);
        }
        let table = read(&disk);
        for entry in std::fs::read_dir(drive.join("Replace3067")).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let obj = file(&format!(r"C:\Replace3067\{name}"));
            assert!(table.stored.get(&obj).is_some_and(|s| s.protected && s.dacl.is_some()), "step {cut}: {name} open on drive ({table:?})");
        }
        if !disk.stopped {
            assert!(table.stored.contains_key(&file(r"C:\Replace3067\app.dll")));
            assert_eq!(table.stored.len(), 1, "temporary and source forgotten: {table:?}");
            break;
        }
    }
    object_acl::forget_drive();
}
