//! The journal of the kept security descriptors (#3047): what changed
//! since the table (`kept`) was last written whole.
//!
//! Each change to a DACL, a label or an owner used to write the whole
//! table and wait for the disk, with the lock of everything kept held and
//! the caller's process's lock too: 522 ms in one start of OBS Studio, and
//! an installer that sets thousands of lists wrote thousands of ever
//! longer tables. Now a change is one line added to
//! `C:\WINDOWS\system32\config\DESCRIPTORS.LOG`:
//!
//! ```text
//! change <generation> <n> dacl  <F|K> <flags> <hex ACL or null> <path parts...> <sum>
//! change <generation> <n> label <F|K> <integrity RID> <policy> <path parts...>  <sum>
//! change <generation> <n> owner <F|K> <SID> <path parts...>                     <sum>
//! change <generation> <n> unlabel <F|K> <path parts...>                         <sum>
//! change <generation> <n> forget  <F|K> <path parts...>                         <sum>
//! change <generation> <n> prune   <F|K> <path parts...>                         <sum>
//! change <generation> <n> move <fields of the old name> <F|K> <old...> <F|K> <new...> <sum>
//! ```
//!
//! (tabs between fields, as in the table; `<sum>` the SHA-256 of the line
//! before it). `<generation>` is the table's the line was added to, `<n>`
//! counts from 1. The lines of one write but its last begin `more`
//! instead of `change`: the changes of one write (a rename's: what was at
//! the new name forgotten, what is kept moved, the list it inherited
//! where it was) count together or not at all. What a drive keeps is its
//! table with the journal's lines done to it in their order
//! ([`Table::apply`], the same code that changes the table in memory):
//! the lines of the table's generation, numbered 1, 2, 3…, up to the last
//! `change` before the first line that is not whole, not of that
//! generation or out of turn.
//!
//! What a crash leaves:
//! - in a line being added (cut anywhere, or its sectors not written):
//!   the line fails its checksum, so the table is as it was before the
//!   change, and the lines before it stand. A journal found with such an
//!   end is not added to: the next change writes the table whole.
//! - in the table being written whole (when the journal has grown longer
//!   than [`LOG_LIMIT`] and than the table): `DESCRIPTORS.NEW` is torn and
//!   the old table and its journal stand; once NEW is whole it is the
//!   table of the next generation, the journal's lines are of the one
//!   before and are passed over; NEW is renamed over `DESCRIPTORS`, the
//!   journal emptied. A NEW found whole at the start is renamed first, and
//!   is never written over while it is the table in use.
//!
//! The journal is added to with all the changes waiting at once, and the
//! table written whole only when the journal has outgrown it, so n changes
//! cost in the order of n lines written, not n tables.
//!
//! When it is written is `object_acl`'s business ([`Kept::take`],
//! [`Job::run`], [`Kept::done`]: the disk work is done with no lock on the
//! table).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::kept;
use super::object_acl::{Label, Object, Stored, Table};
use super::sha256;
use super::sid::Sid;

/// The journal is left to grow this long (and as long as the table it
/// belongs to) before the table is written whole.
pub const LOG_LIMIT: u64 = 256 * 1024;

/// A change to a table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    /// The object's DACL is this one.
    Dacl(Object, Stored),
    /// Its mandatory label is this one.
    Label(Object, Label),
    /// Its owner is this one.
    Owner(Object, Sid),
    /// It has no label of its own any more.
    Unlabel(Object),
    /// Its DACL, label and owner are forgotten.
    Forget(Object),
    /// What is kept for it and everything below it is forgotten.
    Prune(Object),
    /// What is kept for the first and below it is the second's and below
    /// it.
    Move(Object, Object),
}

impl Table {
    /// Do `op`. Whether a DACL or a label changed (not only owners).
    pub(super) fn apply(&mut self, op: &Op) -> bool {
        match op {
            Op::Dacl(object, stored) => {
                self.stored.insert(object.clone(), stored.clone());
                true
            }
            Op::Label(object, label) => {
                self.labels.insert(object.clone(), *label);
                true
            }
            Op::Owner(object, owner) => {
                self.owners.insert(object.clone(), owner.clone());
                false
            }
            Op::Unlabel(object) => self.labels.remove(object).is_some(),
            Op::Forget(object) => {
                let security = self.stored.remove(object).is_some() | self.labels.remove(object).is_some();
                self.owners.remove(object);
                security
            }
            Op::Prune(object) => self.forget_tree(object),
            Op::Move(from, to) => self.move_tree(from, to),
        }
    }
}

impl Op {
    /// Whether it is about an object kept on the drive.
    fn kept(&self) -> bool {
        let (Op::Dacl(object, _) | Op::Label(object, _) | Op::Owner(object, _) | Op::Unlabel(object) | Op::Forget(object) | Op::Prune(object) | Op::Move(object, _)) = self;
        kept::persists(object)
    }

    /// Its fields in a journal's line; None for an object that is not kept
    /// on the drive.
    fn line(&self) -> Option<String> {
        match self {
            Op::Dacl(object, stored) => kept::dacl_line(object, stored),
            Op::Label(object, label) => kept::label_line(object, label),
            Op::Owner(object, owner) => kept::owner_line(object, owner),
            Op::Unlabel(object) => Some(format!("unlabel\t{}", kept::named(object)?)),
            Op::Forget(object) => Some(format!("forget\t{}", kept::named(object)?)),
            Op::Prune(object) => Some(format!("prune\t{}", kept::named(object)?)),
            Op::Move(from, to) => {
                let from = kept::named(from)?;
                Some(format!("move\t{}\t{from}\t{}", from.split('\t').count(), kept::named(to)?))
            }
        }
    }

    /// The change a line's fields say.
    fn parse(fields: &[&str]) -> Option<Op> {
        let rest = fields.get(1..)?;
        match *fields.first()? {
            "unlabel" => Some(Op::Unlabel(kept::object_named(rest)?)),
            "forget" => Some(Op::Forget(kept::object_named(rest)?)),
            "prune" => Some(Op::Prune(kept::object_named(rest)?)),
            "move" => {
                let count: usize = rest.first()?.parse().ok()?;
                let from = rest.get(1..1 + count)?;
                Some(Op::Move(kept::object_named(from)?, kept::object_named(rest.get(1 + count..)?)?))
            }
            _ => kept::entry(fields),
        }
    }
}

/// A journal's line: change `n` to the table of `generation`, the last
/// of its write (`last`) or one more follows.
fn record(last: bool, generation: u64, n: u64, fields: &str) -> String {
    let body = format!("{}\t{generation}\t{n}\t{fields}", if last { "change" } else { "more" });
    let sum = sha256::hex(&sha256::sha256(body.as_bytes()));
    format!("{body}\t{sum}\n")
}

/// What a whole line (without its end) says: whether it is the last of
/// its write, the generation, the number and the change.
fn parse_record(line: &str) -> Option<(bool, u64, u64, Op)> {
    let (body, sum) = line.rsplit_once('\t')?;
    if !sha256::equal(sha256::hex(&sha256::sha256(body.as_bytes())).as_bytes(), sum.as_bytes()) {
        return None;
    }
    let fields: Vec<&str> = body.split('\t').collect();
    let last = match *fields.first()? {
        "change" => true,
        "more" => false,
        _ => return None,
    };
    Some((last, fields.get(1)?.parse().ok()?, fields.get(2)?.parse().ok()?, Op::parse(fields.get(3..)?)?))
}

/// One of the three files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    File,
    New,
    Log,
}

/// The three files, as the journal and the table are read and written
/// (`kept::Host`: the drive's; the tests': one that stops anywhere).
pub trait Files {
    /// All of one; None when it is not there.
    fn read(&self, which: Which) -> Option<Vec<u8>>;
    /// NEW made, `text` written to it, and on the medium when it returns.
    fn write_new(&mut self, text: &[u8]) -> Result<(), String>;
    /// NEW is FILE now (FILE as it was is gone).
    fn promote(&mut self) -> Result<(), String>;
    /// `text` added to the journal's end, or, `afresh`, all there is in
    /// it; on the medium when it returns.
    fn write_log(&mut self, text: &[u8], afresh: bool) -> Result<(), String>;
}

/// How what is in memory stands with the files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Disk {
    /// The generation of the table last read or written whole.
    pub generation: u64,
    /// How many of the journal's lines belong to it.
    pub lines: u64,
    /// How long the journal is with them (0: it is written afresh).
    pub log_len: u64,
    /// How long the table's text was.
    pub table_len: u64,
    /// The table is NEW (whole): it could not be renamed.
    pub in_new: bool,
    /// The journal cannot be added to (something follows its last whole
    /// line, or a write to it failed): the table is written whole next.
    pub torn: bool,
}

impl Disk {
    /// Whether the next write is the table whole.
    fn compacts(&self) -> bool {
        self.torn || self.log_len > LOG_LIMIT.max(self.table_len)
    }
}

/// A drive's table, and what of it is not on the drive yet.
#[derive(Default)]
pub struct Kept {
    pub table: Table,
    disk: Disk,
    /// The changes made and not yet in the journal, oldest first.
    waiting: Vec<Op>,
    /// One of them changed a DACL or a label.
    urgent: bool,
}

/// What one write takes to the drive ([`Kept::take`]).
pub struct Job {
    ops: Vec<Op>,
    disk: Disk,
    /// The table's text as the next generation, when it is due whole.
    table: Option<String>,
}

impl Kept {
    /// What the files keep: the whole one of FILE and NEW with the higher
    /// generation (NEW renamed over FILE, then), and the journal's lines
    /// for it. Empty with no files.
    pub fn load(files: Option<&mut dyn Files>) -> Kept {
        let Some(files) = files else { return Kept::default() };
        let (file, new) = (files.read(Which::File), files.read(Which::New));
        let (mut table, generation, mut in_new, table_len) = kept::choose(file.as_deref(), new.as_deref()).unwrap_or_default();
        if in_new {
            in_new = files.promote().is_err();
        }
        let mut disk = Disk { generation, table_len: table_len as u64, in_new, ..Disk::default() };
        let log = files.read(Which::Log).unwrap_or_default();
        // The lines of a write whose last is not there yet, and where the
        // last whole write ends.
        let mut open = Vec::new();
        let (mut at, mut whole) = (0, 0);
        while let Some(end) = log[at..].iter().position(|byte| *byte == b'\n') {
            let Some((last, of, n, op)) = core::str::from_utf8(&log[at..at + end]).ok().and_then(parse_record) else { break };
            if of != generation || n != disk.lines + open.len() as u64 + 1 {
                break;
            }
            open.push(op);
            at += end + 1;
            if last {
                // The changes of one write count together or not at all.
                for op in open.drain(..) {
                    table.apply(&op);
                }
                disk.lines = n;
                whole = at;
            }
        }
        if disk.lines > 0 {
            disk.log_len = whole as u64;
            disk.torn = whole != log.len();
        }
        Kept { table, disk, waiting: Vec::new(), urgent: false }
    }

    /// Do `op` to the table, and keep it for the journal if it is about
    /// an object kept on the drive. Whether a DACL or a label changed.
    pub fn change(&mut self, op: Op) -> bool {
        let security = self.table.apply(&op);
        if op.kept() {
            self.urgent |= security;
            self.waiting.push(op);
        }
        security
    }

    /// Whether a change to a DACL or a label is not in the journal yet.
    pub fn urgent(&self) -> bool {
        self.urgent
    }

    /// Whether any change is not in the journal yet.
    pub fn waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// How it stands with the files.
    pub fn disk(&self) -> Disk {
        self.disk
    }

    /// The changes waiting, to be written ([`Job::run`], then
    /// [`Kept::done`]; one at a time). None when none waits.
    pub fn take(&mut self) -> Option<Job> {
        self.take_as(self.disk.compacts())
    }

    /// [`Kept::take`], the table written whole or not as `whole` says.
    pub fn take_as(&mut self, whole: bool) -> Option<Job> {
        if self.waiting.is_empty() {
            return None;
        }
        self.urgent = false;
        let ops = core::mem::take(&mut self.waiting);
        // (With the changes taken in it, and none made later: the lines
        // added after it are done to it again when read.)
        let table = whole.then(|| kept::format(&self.table, self.disk.generation + 1));
        Some(Job { ops, disk: self.disk, table })
    }

    /// `job` was run. Written, it is on the drive; not written, its
    /// changes wait again, before those made meanwhile (for the next
    /// change, flush or exit: a drive that cannot be written is not tried
    /// again by every call).
    pub fn done(&mut self, job: Job, result: Result<Disk, Disk>) {
        match result {
            Ok(disk) => self.disk = disk,
            Err(disk) => {
                self.disk = disk;
                let later = core::mem::replace(&mut self.waiting, job.ops);
                self.waiting.extend(later);
            }
        }
    }

    /// The changes waiting are let go (there is no drive to write to).
    pub fn give_up(&mut self) {
        self.waiting.clear();
        self.urgent = false;
    }
}

impl Job {
    /// Write it: the table whole when that is due (if it cannot be, the
    /// lines all the same, unless the journal cannot be added to), else
    /// its changes' lines at the journal's end. How things stand with the
    /// files then: Ok when the changes are on the drive.
    pub fn run(&self, files: &mut dyn Files) -> Result<Disk, Disk> {
        let mut disk = self.disk;
        if let Some(text) = &self.table {
            match whole(files, disk, text) {
                Ok(disk) => return Ok(disk),
                Err(now) if now.torn => return Err(now),
                Err(now) => disk = now,
            }
        }
        let mut text = String::new();
        let mut lines = disk.lines;
        let all: Vec<String> = self.ops.iter().filter_map(Op::line).collect();
        for (index, fields) in all.iter().enumerate() {
            lines += 1;
            text.push_str(&record(index + 1 == all.len(), disk.generation, lines, fields));
        }
        if text.is_empty() {
            return Ok(disk);
        }
        match files.write_log(text.as_bytes(), disk.log_len == 0) {
            Ok(()) => Ok(Disk { lines, log_len: disk.log_len + text.len() as u64, ..disk }),
            // (How much of it is there is not known.)
            Err(_) => Err(Disk { torn: true, ..disk }),
        }
    }
}

/// The table written whole as the next generation: NEW, then renamed over
/// FILE, the journal emptied (its lines are of the generation before, and
/// passed over if it is not).
fn whole(files: &mut dyn Files, mut disk: Disk, text: &str) -> Result<Disk, Disk> {
    if disk.in_new {
        // NEW is the table in use: not written over.
        if files.promote().is_err() {
            return Err(disk);
        }
        disk.in_new = false;
    }
    if files.write_new(text.as_bytes()).is_err() {
        return Err(disk);
    }
    let in_new = files.promote().is_err();
    let _ = files.write_log(b"", true);
    Ok(Disk { generation: disk.generation + 1, lines: 0, log_len: 0, table_len: text.len() as u64, in_new, torn: false })
}
