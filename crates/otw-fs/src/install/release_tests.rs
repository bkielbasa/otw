//! Letting go of a disk's drives before the disk is erased (#2275): what
//! is refused, the order of what is done, and that a closed drive's
//! volume is neither read nor written again.

use std::cell::RefCell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use super::gpt::{Backup, Layout};
use super::plan::{drives_text, plan, Disk, Mode};
use super::plan_tests::{counting, disk, windows_table, NEEDS};
use super::release::*;
use crate::fat32::{self, Fat32FileSystem, MemoryVolume, Volume};

/// A kernel that writes down what it is asked, in order.
#[derive(Default)]
struct Fake {
    done: RefCell<Vec<String>>,
    /// The files open, by drive.
    open: Vec<(u8, InUse)>,
    fail_flush: bool,
}

impl Fake {
    fn done(&self) -> Vec<String> {
        self.done.borrow().clone()
    }

    fn say(&self, what: String) {
        self.done.borrow_mut().push(what);
    }
}

impl Drives for Fake {
    fn write_back(&self) {
        self.say("write back".into());
    }

    fn hide(&self, letter: u8, hidden: bool) {
        self.say(format!("{} {}", if hidden { "hide" } else { "show" }, letter as char));
    }

    fn in_use(&self, letter: u8) -> Vec<InUse> {
        self.say(format!("ask {}", letter as char));
        self.open.iter().filter(|(l, _)| *l == letter).map(|(_, open)| open.clone()).collect()
    }

    fn close(&self, letter: u8) {
        self.say(format!("close {}", letter as char));
    }

    fn flush(&self) -> Result<(), &'static str> {
        self.say("flush".into());
        if self.fail_flush {
            Err("the disk did not answer")
        } else {
            Ok(())
        }
    }
}

fn open(program: &str, file: &str) -> InUse {
    InUse { program: program.into(), file: file.into() }
}

#[test]
fn drives_nobody_uses_are_written_out_hidden_asked_about_flushed_and_closed_in_that_order() {
    let kernel = Fake::default();
    assert_eq!(release(&kernel, b"DE", b"DE"), Ok(()));
    assert_eq!(kernel.done(), ["write back", "hide D", "hide E", "ask D", "ask E", "flush", "close D", "close E", "flush"]);
}

#[test]
fn a_disk_without_drives_asks_nothing_of_the_kernel() {
    let kernel = Fake::default();
    assert_eq!(release(&kernel, b"", b""), Ok(()));
    assert_eq!(release(&kernel, b"", b"D"), Ok(()));
    assert!(kernel.done().is_empty());
}

#[test]
fn a_file_a_program_has_open_refuses_by_name_and_the_drives_are_shown_again() {
    let kernel = Fake { open: vec![(b'E', open("NOTEPAD.EXE", "E:\\Notes\\todo.txt")), (b'E', open("OTW", "E:\\pagefile.sys")), (b'E', open("WINWORD.EXE", "E:\\a.docx"))], ..Fake::default() };
    let kept = release(&kernel, b"DE", b"DE").unwrap_err();
    assert_eq!(kept, Kept::InUse { letter: b'E', first: open("NOTEPAD.EXE", "E:\\Notes\\todo.txt"), more: 2 });
    // Hidden while asked (no file opens meanwhile), shown again; no
    // drive closed, nothing flushed.
    assert_eq!(kernel.done(), ["write back", "hide D", "hide E", "ask D", "ask E", "show D", "show E"]);
    assert_eq!(
        kept.text(),
        "NOTEPAD.EXE has E:\\Notes\\todo.txt open and 2 more files, so drive E: cannot be closed. Nothing was written and the drive is still there: close the program, then install again."
    );
    let one = Fake { open: vec![(b'D', open("OTW", "D:\\x"))], ..Fake::default() };
    assert!(release(&one, b"D", b"D").unwrap_err().text().starts_with("OTW has D:\\x open, so drive D: cannot be closed."));
}

#[test]
fn a_drive_the_user_was_not_asked_about_stops_everything_before_anything_is_done() {
    let kernel = Fake::default();
    let kept = release(&kernel, b"DEF", b"E").unwrap_err();
    assert_eq!(kept, Kept::NotAgreed(b"DF".to_vec()));
    assert!(kernel.done().is_empty());
    assert_eq!(kept.text(), "This disk holds drives D: and F: of the running OTW, which the summary did not say. Nothing was written: choose the disk again.");
    assert_eq!(release(&kernel, b"D", b"").unwrap_err(), Kept::NotAgreed(b"D".to_vec()));
}

#[test]
fn an_install_beside_the_drives_leaves_them_open_and_one_of_the_whole_disk_closes_them() {
    // (#15: the install into the free space of a disk with an NTFS
    // volume was refused, as the plan rightly named no drive to close.)
    let sectors = 64 << 21;
    let mounted = Disk { drives: b"D".to_vec(), ..disk(sectors, Layout::Gpt(windows_table(sectors, 20 << 21), Backup::Sound)) };
    let planned = |mode| plan(&[mounted.clone()], 0, mode, &NEEDS, &mut counting()).unwrap();
    let kernel = Fake { open: vec![(b'D', open("NOTEPAD.EXE", "D:\\todo.txt"))], ..Fake::default() };
    assert_eq!(release_for(&planned(Mode::FreeSpace), &kernel, b"D"), Ok(()));
    assert!(kernel.done().is_empty(), "nothing is hidden, asked or closed");
    let kernel = Fake::default();
    assert_eq!(release_for(&planned(Mode::WholeDisk), &kernel, b"D"), Ok(()));
    assert_eq!(kernel.done(), ["write back", "hide D", "ask D", "flush", "close D", "flush"]);
    // A drive that came after the plan was made is not the user's word.
    assert_eq!(release_for(&planned(Mode::WholeDisk), &Fake::default(), b"DE"), Err(Kept::NotAgreed(b"E".to_vec())));
}

#[test]
fn a_disk_that_cannot_be_flushed_keeps_its_drives() {
    let kernel = Fake { fail_flush: true, ..Fake::default() };
    assert_eq!(release(&kernel, b"D", b"D"), Err(Kept::Disk("the disk did not answer")));
    assert_eq!(kernel.done(), ["write back", "hide D", "ask D", "flush", "show D"]);
}

#[test]
fn drives_are_named_as_a_sentence_names_them() {
    assert_eq!(drives_text(b"D"), "drive D:");
    assert_eq!(drives_text(b"DE"), "drives D: and E:");
    assert_eq!(drives_text(b"DEG"), "drives D:, E: and G:");
}

#[test]
fn what_is_in_use_on_a_drive_is_each_file_once_with_the_program_that_has_it() {
    let text = |s: &str| s.to_string();
    let handles = [
        (text("NOTEPAD.EXE"), text("/D/Notes/todo.txt")),
        (text("NOTEPAD.EXE"), text("/D/Notes/TODO.txt")), // a second handle of the same file
        (text("WINWORD.EXE"), text("/D/Notes/todo.txt")),
        (text("NOTEPAD.EXE"), text("/C/Users/a/x.txt")),
        (text("CMD.EXE"), text("/d")), // the drive's own folder
    ];
    let programs = [(text("GAME.EXE"), vec![text("D:\\Games\\GAME.EXE"), text("C:\\Windows\\System32\\kernel32.dll"), text("\\??\\d:\\Games\\engine.dll")]), (text("NOTEPAD.EXE"), vec![text("C:\\Windows\\notepad.exe")])];
    // What OTW has open: the programs' files (in lower case, as it keeps
    // them) and one of its own.
    let system = [text("/d/notes/todo.txt"), text("/d/games/game.exe"), text("/d/$recycle.bin/info"), text("/c/otw.log"), text("/e/elsewhere")];
    let found = in_use(b'D', &handles, &programs, &system);
    let pairs: Vec<(&str, &str)> = found.iter().map(|open| (open.program.as_str(), open.file.as_str())).collect();
    assert_eq!(
        pairs,
        [
            ("NOTEPAD.EXE", "D:\\Notes\\todo.txt"),
            ("WINWORD.EXE", "D:\\Notes\\todo.txt"),
            ("CMD.EXE", "D:\\"),
            ("GAME.EXE", "D:\\Games\\GAME.EXE"),
            ("GAME.EXE", "D:\\Games\\engine.dll"),
            ("OTW", "D:\\$recycle.bin\\info"),
        ]
    );
    // Another drive's letter is not a prefix of this one's paths.
    assert!(in_use(b'E', &handles, &programs, &[text("/eD/x"), text("ED:\\x")]).is_empty());
    assert_eq!(in_use(b'E', &[], &[], &system), [open("OTW", "E:\\elsewhere")]);
    assert!(in_use(b'F', &handles, &programs, &system).is_empty());
}

/// A volume in memory that counts what reaches it.
struct Watched {
    volume: MemoryVolume,
    calls: AtomicUsize,
}

struct Shared(Arc<Watched>);

impl Volume for Shared {
    fn size(&self) -> u64 {
        self.0.volume.size()
    }

    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<(), fat32::Fat32Error> {
        self.0.calls.fetch_add(1, Ordering::SeqCst);
        self.0.volume.read_at(offset, buffer)
    }

    fn writable(&self) -> bool {
        true
    }

    fn write_at(&self, offset: u64, data: &[u8]) -> Result<(), fat32::Fat32Error> {
        self.0.calls.fetch_add(1, Ordering::SeqCst);
        self.0.volume.write_at(offset, data)
    }

    fn flush(&self) -> Result<(), fat32::Fat32Error> {
        self.0.calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn prefetch(&self, _offset: u64, _length: u64) {
        self.0.calls.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn a_closed_drives_volume_is_neither_read_nor_written_again() {
    let watched = Arc::new(Watched { volume: MemoryVolume::new(fat32::format(40 * 2048, 1, "DATA")), calls: AtomicUsize::new(0) });
    let gate = Gate::new();
    let gated: Arc<dyn Volume> = Arc::new(Gated::new(Shared(watched.clone()), gate.clone()));
    let drive = Fat32FileSystem::from_volume(gated.clone()).unwrap();
    drive.write_file("kept.txt", b"written while the drive was open").unwrap();
    assert_eq!(drive.read_file("kept.txt").unwrap(), b"written while the drive was open");
    assert!(gated.writable() && !gate.is_shut());

    gate.shut();
    let (image, calls) = (watched.volume.image(), watched.calls.load(Ordering::SeqCst));
    assert!(!gated.writable());
    // Through the file system: nothing new is written or removed.
    assert!(drive.write_file("late.txt", b"after the drive was closed").is_err());
    assert!(drive.remove("kept.txt").is_err());
    assert!(drive.create_dir("Late").is_err());
    // And straight at the volume: every call is refused before it.
    let mut sector = [0u8; 512];
    assert!(gated.read_at(0, &mut sector).is_err());
    assert!(gated.write_at(0, &sector).is_err());
    assert!(gated.flush().is_err());
    assert!(gated.sync().is_err());
    gated.prefetch(0, 4096);
    assert_eq!(watched.calls.load(Ordering::SeqCst), calls, "a call reached the closed volume");
    assert_eq!(watched.volume.image(), image, "the closed volume changed");
}
