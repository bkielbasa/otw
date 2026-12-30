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
    /// A file system whose rename does not replace.
    no_replace: bool,
    /// Journal writes, whole tables, bytes.
    wrote: (u32, u32, u64),
}

impl Memory {
    fn step(&mut self) -> Result<(), String> {
        match &mut self.left {
            Some(0) => {
                self.stopped = true;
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
