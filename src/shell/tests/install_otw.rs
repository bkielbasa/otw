//! The Install OTW page of Settings (#15): its steps, with a host that
//! writes to nothing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::*;
use crate::install::gpt::{Backup, Entry, Layout, Table, BASIC_DATA_TYPE, ESP_TYPE};
use crate::install::plan::{Disk, Mode, Needs, Plan, Refusal};
use crate::install::run::Stage;
use crate::shell::install_page::{Host, Outcome, Page, Status, Step, Survey, NOT_HERE};

const GIB: u64 = 1 << 21; // sectors

/// What the fake kernel was asked, and what it answers.
#[derive(Default)]
struct Kernel {
    disks: RefCell<Vec<Disk>>,
    unavailable: RefCell<Option<String>>,
    status: RefCell<Option<Status>>,
    started: RefCell<Vec<Plan>>,
    refuse_start: RefCell<Option<String>>,
    stops: Cell<u32>,
    guids: Cell<u8>,
}

#[derive(Clone)]
struct FakeHost(Rc<Kernel>);

impl Host for FakeHost {
    fn survey(&self) -> Result<Survey, String> {
        match self.0.unavailable.borrow().clone() {
            Some(why) => Err(why),
            None => Ok(Survey { disks: self.0.disks.borrow().clone(), needs: Needs { esp_bytes: 40 << 20, drive_c_bytes: 600 << 20 } }),
        }
    }

    fn guid(&self) -> [u8; 16] {
        self.0.guids.set(self.0.guids.get() + 1);
        [0x80 + self.0.guids.get(); 16]
    }

    fn start(&self, plan: Plan) -> Result<(), String> {
        if let Some(why) = self.0.refuse_start.borrow().clone() {
            return Err(why);
        }
        self.0.started.borrow_mut().push(plan);
        *self.0.status.borrow_mut() = Some(Status::Running { stage: Stage::Checking, done: 0, total: 0 });
        Ok(())
    }

    fn status(&self) -> Status {
        self.0.status.borrow().clone().unwrap_or(Status::Idle)
    }

    fn stop(&self) {
        self.0.stops.set(self.0.stops.get() + 1);
    }
}

fn table(sectors: u64, parts: &[([u8; 16], u64, u64, &str)]) -> Layout {
    let mut table = Table::empty([0x11; 16], sectors, 512);
    for (slot, &(type_guid, first, last, name)) in parts.iter().enumerate() {
        table.set(slot, &Entry { type_guid, unique_guid: [0x20 + slot as u8; 16], first, last, attributes: 0, name: name.into() });
    }
    Layout::Gpt(table, Backup::Sound)
}

/// The stick OTW runs from, an empty internal disk, and one with
/// Windows on its first 100 GiB of 238.
fn computer() -> Vec<Disk> {
    let disk = |model: &str, sectors: u64, removable: bool, runs_otw: bool, layout: Layout| Disk { model: model.into(), sectors, sector_size: 512, removable, runs_otw, drives: Vec::new(), layout };
    vec![
        disk("USB Flash 16GB", 15 * GIB, true, true, table(15 * GIB, &[(ESP_TYPE, 2048, 526335, "OTW"), (BASIC_DATA_TYPE, 526336, 14 * GIB - 1, "OTW-C")])),
        disk("Spare SSD 64GB", 64 * GIB, false, false, Layout::Empty),
        disk("Laptop NVMe 256GB", 238 * GIB, false, false, table(238 * GIB, &[(ESP_TYPE, 2048, 206847, "EFI system partition"), (BASIC_DATA_TYPE, 206848, 100 * GIB - 1, "Windows")])),
    ]
}

fn host() -> (FakeHost, Rc<Kernel>) {
    let kernel = Rc::new(Kernel::default());
    *kernel.disks.borrow_mut() = computer();
    (FakeHost(kernel.clone()), kernel)
}

fn page(host: &FakeHost) -> Page {
    Page::new(Rect::new(200, 30, 840, 560), Some(host))
}

fn press_main(page: &mut Page, host: &FakeHost) -> Outcome {
    let at = page.main_rect();
    page.click(at.left + 2, at.top + 2, Some(host))
}

fn choose(page: &mut Page, host: &FakeHost, disk: usize, mode: Mode) {
    let row = page.disk_rect(disk);
    page.click(row.left + 2, row.top + 2, Some(host));
    let choice = page.mode_rect(mode);
    page.click(choice.left + 2, choice.top + 2, Some(host));
    assert_eq!((page.disk, page.mode), (disk, mode));
}

fn type_in(page: &mut Page, host: &FakeHost, text: &str) {
    for ch in text.chars() {
        page.key(Key::Char(ch), Mods::default(), Some(host));
    }
}

#[test]
fn where_otw_runs_on_another_system_the_page_says_why_and_does_nothing() {
    let mut page = Page::new(Rect::new(200, 30, 840, 560), None);
    assert_eq!(page.step, Step::Unavailable(NOT_HERE.into()));
    assert_eq!(page.main_button(), ("", false));
    assert_eq!(page.hit(page.main_rect().left + 2, page.main_rect().top + 2), None);
    assert_eq!(page.click(300, 300, None), Outcome::Nothing);
    assert_eq!(page.key(Key::Enter, Mods::default(), None), None);
    assert!(!page.tick(None));
    // And where the kernel has nothing to install from.
    let (host, kernel) = host();
    *kernel.unavailable.borrow_mut() = Some("OTW runs without a drive C: on a disk.".into());
    assert_eq!(self::page(&host).step, Step::Unavailable("OTW runs without a drive C: on a disk.".into()));
}

#[test]
fn the_disks_are_listed_and_the_first_that_can_be_used_is_chosen() {
    let (host, _) = host();
    let mut page = page(&host);
    assert_eq!(page.step, Step::Choose);
    // The stick is refused either way; the empty disk has no free
    // space to add to, so the whole of it.
    assert_eq!((page.disk, page.mode), (1, Mode::WholeDisk));
    assert_eq!(page.disk_lines(0), ("USB Flash 16GB  -  15.0 GB, USB disk".into(), "OTW is running from this disk".into()));
    assert_eq!(page.disk_lines(1), ("Spare SSD 64GB  -  64.0 GB, internal disk".into(), "Empty".into()));
    assert_eq!(page.disk_lines(2).1, "2 partitions: EFI system partition (another system's boot files), 100 MB; data partition (Windows, or FAT/NTFS/exFAT files), 99.9 GB");
    assert_eq!(page.choice_note(), ("The disk is empty. OTW takes all of it: drive C: will be 63.7 GB.".into(), false));
    assert_eq!(page.main_button(), ("Next", true));

    // The stick: why not, and no Next.
    let row = page.disk_rect(0);
    page.click(row.left + 2, row.top + 2, Some(&host));
    assert_eq!(page.choice_note(), (Refusal::RunsOtw.text(), true));
    assert_eq!(page.main_button(), ("Next", false));
    assert_eq!(press_main(&mut page, &host), Outcome::Nothing);
    assert_eq!(page.step, Step::Choose);

    // The laptop's disk: both ways, each said.
    choose(&mut page, &host, 2, Mode::WholeDisk);
    assert_eq!(page.choice_note(), ("Everything on this disk is erased: 2 partitions and all the files in them.".into(), false));
    choose(&mut page, &host, 2, Mode::FreeSpace);
    assert_eq!(page.choice_note(), ("Nothing on the disk is erased. OTW takes its largest unallocated space: drive C: will be 137.7 GB.".into(), false));
    // From free space to a disk that has none: the way that can be taken.
    let row = page.disk_rect(1);
    page.click(row.left + 2, row.top + 2, Some(&host));
    assert_eq!((page.disk, page.mode), (1, Mode::WholeDisk));
    // The keyboard: the arrows choose.
    assert_eq!(page.key(Key::Down, Mods::default(), Some(&host)), Some(Outcome::Redraw));
    assert_eq!(page.disk, 2);
    page.key(Key::Right, Mods::default(), Some(&host));
    assert_eq!(page.mode, Mode::FreeSpace);
}

#[test]
fn erasing_a_disk_with_partitions_needs_the_word_typed() {
    let (host, kernel) = host();
    let mut page = page(&host);
    choose(&mut page, &host, 2, Mode::WholeDisk);
    assert_eq!(press_main(&mut page, &host), Outcome::Redraw);
    assert_eq!(page.step, Step::Summary);
    let lines = page.summary_lines();
    let text: Vec<&str> = lines.iter().map(|(line, _)| line.as_str()).collect();
    assert_eq!(text[0], "Disk: Laptop NVMe 256GB (238.0 GB, internal disk)");
    assert_eq!(text[2..5], ["ERASED - everything on the disk:", "  Partition 1 \"EFI system partition\": EFI system partition (another system's boot files), 100 MB", "  Partition 2 \"Windows\": data partition (Windows, or FAT/NTFS/exFAT files), 99.9 GB"]);
    assert!(lines[2..5].iter().all(|(_, lost)| *lost), "what is lost is marked");
    assert!(text.contains(&"  OTW's boot partition \"OTW\" (EFI system partition, FAT32), 256 MB"));
    assert!(text.last().unwrap().starts_with("After the restart the computer starts OTW from this disk by itself."));

    // Install waits for ERASE, exactly.
    assert_eq!(page.main_button(), ("Install", false));
    assert!(page.text_box().is_some());
    assert_eq!(press_main(&mut page, &host), Outcome::Nothing);
    assert_eq!(page.key(Key::Enter, Mods::default(), Some(&host)), Some(Outcome::Nothing));
    type_in(&mut page, &host, "erase");
    assert_eq!(page.main_button(), ("Install", false));
    for _ in 0..5 {
        page.key(Key::Backspace, Mods::default(), Some(&host));
    }
    type_in(&mut page, &host, "ERASE");
    assert_eq!(page.main_button(), ("Install", true));
    assert!(kernel.started.borrow().is_empty(), "nothing started before Install");

    assert_eq!(press_main(&mut page, &host), Outcome::Redraw);
    assert_eq!(page.step, Step::Running);
    let started = kernel.started.borrow();
    assert_eq!(started.len(), 1);
    assert_eq!((started[0].disk, started[0].mode, started[0].typed_confirmation), (2, Mode::WholeDisk, true));
    // The table's identifiers are the kernel's random ones.
    assert_eq!(started[0].table.disk_guid, [0x81; 16]);
    assert_eq!(page.confirm.text, "", "the word is not kept");
}

#[test]
fn a_disk_an_install_was_cut_off_on_is_listed_as_that_and_taken_again() {
    use crate::install::half::HalfInstall;
    let (host, kernel) = host();
    let Layout::Gpt(windows, _) = kernel.disks.borrow()[2].layout.clone() else { panic!() };
    kernel.disks.borrow_mut()[2].layout = Layout::HalfInstall(HalfInstall { table: windows.clone(), beside: true, mbr: Vec::new() });
    kernel.disks.borrow_mut()[1].layout = Layout::HalfInstall(HalfInstall { table: windows, beside: false, mbr: Vec::new() });
    let mut page = page(&host);
    assert_eq!(page.disk_lines(2).1, "2 partitions beside an install of OTW that was cut off: they are as they were");
    assert_eq!(page.disk_lines(1).1, "An install of OTW onto the whole of this disk that was cut off, and whatever else is on it");
    // Beside Windows: again, and nothing is erased.
    choose(&mut page, &host, 2, Mode::FreeSpace);
    press_main(&mut page, &host);
    assert_eq!((page.step.clone(), page.main_button()), (Step::Summary, ("Install", true)));
    page.key(Key::Escape, Mods::default(), Some(&host));
    // The whole disk: with the word.
    choose(&mut page, &host, 1, Mode::WholeDisk);
    press_main(&mut page, &host);
    assert_eq!(page.main_button(), ("Install", false));
}

#[test]
fn free_space_erases_nothing_and_asks_for_no_word() {
    let (host, kernel) = host();
    let mut page = page(&host);
    choose(&mut page, &host, 2, Mode::FreeSpace);
    press_main(&mut page, &host);
    let lines = page.summary_lines();
    let text: Vec<&str> = lines.iter().map(|(line, _)| line.as_str()).collect();
    assert_eq!(text[2..4], ["Erased: nothing.", "Stays as it is:"]);
    assert!(lines.iter().all(|(_, lost)| !lost));
    assert!(text.iter().any(|line| line.contains("keeps starting first")) && text.iter().any(|line| line.contains("\\EFI\\BOOT\\BOOTX64.EFI")));
    assert!(page.text_box().is_none());
    assert_eq!(page.main_button(), ("Install", true));
    // Enter is the button.
    assert_eq!(page.key(Key::Enter, Mods::default(), Some(&host)), Some(Outcome::Redraw));
    let started = kernel.started.borrow();
    assert_eq!((started[0].mode, started[0].erased.len(), started[0].kept.len()), (Mode::FreeSpace, 0, 2));
    assert_eq!(started[0].esp.first, 100 * GIB);
}

#[test]
fn back_from_the_summary_forgets_the_plan_and_what_was_typed() {
    let (host, kernel) = host();
    let mut page = page(&host);
    choose(&mut page, &host, 2, Mode::WholeDisk);
    press_main(&mut page, &host);
    type_in(&mut page, &host, "ERASE");
    let back = page.back_rect();
    assert_eq!(page.click(back.left + 2, back.top + 2, Some(&host)), Outcome::Redraw);
    assert_eq!((page.step.clone(), page.plan.is_none(), page.confirm.text.as_str()), (Step::Choose, true, ""));
    // Escape does the same; and the word must be typed again.
    press_main(&mut page, &host);
    assert_eq!(page.main_button(), ("Install", false));
    assert_eq!(page.key(Key::Escape, Mods::default(), Some(&host)), Some(Outcome::Redraw));
    assert_eq!(page.step, Step::Choose);
    assert_eq!(page.key(Key::Escape, Mods::default(), Some(&host)), None, "Escape on the list is the window's");
    assert!(kernel.started.borrow().is_empty());
}

#[test]
fn a_disk_that_changed_since_it_was_listed_is_not_planned_for() {
    let (host, kernel) = host();
    let mut page = page(&host);
    choose(&mut page, &host, 2, Mode::FreeSpace);
    // Windows grew over the free space meanwhile.
    kernel.disks.borrow_mut()[2].layout = table(238 * GIB, &[(ESP_TYPE, 2048, 206847, "EFI system partition"), (BASIC_DATA_TYPE, 206848, 237 * GIB, "Windows")]);
    press_main(&mut page, &host);
    assert_eq!(page.step, Step::Choose);
    assert!(page.plan.is_none());
    let (note, refused) = page.choice_note();
    assert!(refused && note.contains("not enough unallocated space") && note.contains("does not make another system's partition smaller"), "{note}");
    // And the kernel having nothing to install from any more.
    *kernel.unavailable.borrow_mut() = Some("An update of OTW is being tried. Restart OTW first.".into());
    choose(&mut page, &host, 1, Mode::WholeDisk);
    press_main(&mut page, &host);
    assert_eq!(page.step, Step::Failed("An update of OTW is being tried. Restart OTW first.".into()));
}

#[test]
fn the_install_is_followed_to_its_end_and_then_restarts() {
    let (host, kernel) = host();
    let mut page = page(&host);
    press_main(&mut page, &host); // the empty disk: no word to type
    assert_eq!(page.main_button(), ("Install", true));
    press_main(&mut page, &host);
    assert_eq!((page.step.clone(), page.main_button()), (Step::Running, ("Stop", true)));
    assert_eq!(page.progress(), (0, "Checking the disk...".into()));
    // Stop is not said to bring an erased disk back.
    assert!(crate::shell::install_page::RUNNING_NOTE.contains("what was on it is lost all the same"));

    *kernel.status.borrow_mut() = Some(Status::Running { stage: Stage::CopyingDriveC, done: 1 << 30, total: 4 << 30 });
    assert!(page.tick(Some(&host)));
    assert!(!page.tick(Some(&host)), "nothing new: no repaint");
    assert_eq!(page.progress(), (250, "Copying drive C: (1.0 GB of 4.0 GB)".into()));
    // Stop asks the kernel; the page waits for what it says.
    press_main(&mut page, &host);
    assert_eq!((kernel.stops.get(), page.step.clone()), (1, Step::Running));
    // Once the table is being written there is no stopping.
    *kernel.status.borrow_mut() = Some(Status::Running { stage: Stage::WritingTable, done: 0, total: 0 });
    page.tick(Some(&host));
    assert_eq!(page.main_button(), ("Stop", false));
    press_main(&mut page, &host);
    assert_eq!(kernel.stops.get(), 1);

    *kernel.status.borrow_mut() = Some(Status::Done { files: 1234, bytes: 3 << 30, disk: "Spare SSD 64GB".into(), mode: Mode::WholeDisk, start_first: true, asked_here: true });
    assert!(page.tick(Some(&host)));
    assert_eq!(page.step, Step::Done);
    let lines: Vec<String> = page.done_lines().into_iter().map(|(line, _)| line).collect();
    assert_eq!(lines[..2], ["OTW is installed on Spare SSD 64GB.", "1234 files (3.0 GB) were copied and read back from the disk."]);
    assert!(lines[3].contains("take out the USB disk"));
    assert_eq!(page.main_button(), ("Restart now", true));
    assert_eq!(press_main(&mut page, &host), Outcome::Restart);
    // The page made again (the window closed and opened) is still there.
    assert_eq!(self::page(&host).step, Step::Done);
}

#[test]
fn a_failed_install_says_why_and_goes_back_to_the_disks() {
    let (host, kernel) = host();
    let mut page = page(&host);
    press_main(&mut page, &host);
    press_main(&mut page, &host);
    *kernel.status.borrow_mut() = Some(Status::Failed("The disk failed: a sector cannot be written.".into()));
    page.tick(Some(&host));
    assert_eq!(page.step, Step::Failed("The disk failed: a sector cannot be written.".into()));
    assert_eq!(page.main_button(), ("Back", true));
    press_main(&mut page, &host);
    assert_eq!(page.step, Step::Choose);

    // The kernel refusing to start at all.
    *kernel.refuse_start.borrow_mut() = Some("OTW is running from this disk.".into());
    press_main(&mut page, &host);
    press_main(&mut page, &host);
    assert_eq!(page.step, Step::Failed("OTW is running from this disk.".into()));
    // Opened while an install runs: it is shown, not the list.
    *kernel.status.borrow_mut() = Some(Status::Running { stage: Stage::CheckingCopy, done: 5, total: 10 });
    assert_eq!(self::page(&host).step, Step::Running);
}

#[test]
fn a_switch_says_whether_otw_starts_first_on_for_the_whole_disk_off_beside_another_system() {
    // (#2274)
    let (host, kernel) = host();
    let mut page = page(&host);
    let flip = |page: &mut Page| {
        let at = page.start_first_rect();
        page.click(at.left + 2, at.top + 2, Some(&host))
    };
    // Beside Windows: off, and the summary says who starts first.
    choose(&mut page, &host, 2, Mode::FreeSpace);
    press_main(&mut page, &host);
    assert!(!page.plan.as_ref().unwrap().start_first);
    let says = |page: &Page, what: &str| page.summary_lines().iter().any(|(line, _)| line.contains(what));
    assert!(says(&page, "as \"OTW\", after the ones that are there") && says(&page, "The other system keeps starting first"));
    assert_eq!(flip(&mut page), Outcome::Redraw);
    assert!(page.plan.as_ref().unwrap().start_first);
    assert!(says(&page, "as \"OTW\", first in it") && says(&page, "The computer then starts OTW") && !says(&page, "keeps starting first"));
    press_main(&mut page, &host);
    assert!(kernel.started.borrow()[0].start_first, "the kernel is given what was chosen");
    // What is said at the end follows it.
    *kernel.status.borrow_mut() = Some(Status::Done { files: 9, bytes: 1 << 30, disk: "Laptop NVMe 256GB".into(), mode: Mode::FreeSpace, start_first: true, asked_here: true });
    page.tick(Some(&host));
    let lines: Vec<String> = page.done_lines().into_iter().map(|(line, _)| line).collect();
    assert!(lines[3].contains("with the USB disk left in") && lines[4].ends_with("The computer then starts OTW by itself."), "{lines:?}");

    // The whole disk: on; it can be turned off, above the box for the
    // word, which still has the keyboard.
    let (host, kernel) = self::host();
    let mut page = self::page(&host);
    choose(&mut page, &host, 2, Mode::WholeDisk);
    press_main(&mut page, &host);
    assert!(page.plan.as_ref().unwrap().start_first);
    assert!(page.start_first_rect().bottom <= page.confirm_rect().top);
    let at = page.start_first_rect();
    page.click(at.left + 2, at.top + 2, Some(&host));
    assert!(!page.plan.as_ref().unwrap().start_first);
    type_in(&mut page, &host, "ERASE");
    press_main(&mut page, &host);
    assert!(!kernel.started.borrow()[0].start_first);
    // Not a switch of any other step.
    assert_eq!(page.hit(at.left + 2, at.top + 2), None);
}

/// The laptop's Windows partition is open as D: of the running OTW.
fn host_with_drive_d() -> (FakeHost, Rc<Kernel>) {
    let (host, kernel) = host();
    kernel.disks.borrow_mut()[2].drives = b"D".to_vec();
    (host, kernel)
}

#[test]
fn the_whole_of_a_disk_with_a_drive_of_this_otw_is_asked_about_once_more_by_name() {
    // (#2275: it was refused outright.)
    let (host, kernel) = host_with_drive_d();
    let mut page = page(&host);
    assert!(page.disk_lines(2).1.ends_with("open here as drive D:"));
    choose(&mut page, &host, 2, Mode::WholeDisk);
    assert_eq!(page.choice_note(), ("Everything on this disk is erased: 2 partitions and all the files in them. Drive D: of this OTW is closed first.".into(), false));
    press_main(&mut page, &host);
    assert_eq!(page.step, Step::Summary);
    let lines = page.summary_lines();
    assert_eq!(lines[3], ("  Drive D: of this OTW, with every file on it: closed first, and gone from OTW".into(), true));
    assert_eq!(lines.iter().filter(|(_, lost)| *lost).count(), 4, "the heading, the drive and the two partitions");

    // The word first, as for any disk that is not empty.
    assert_eq!(page.main_button(), ("Install", false));
    type_in(&mut page, &host, "ERASE");
    // Enter, as after typing the word: asked again, nothing started.
    assert_eq!(page.key(Key::Enter, Mods::default(), Some(&host)), Some(Outcome::Redraw));
    assert_eq!(page.step, Step::CloseDrives);
    assert!(kernel.started.borrow().is_empty());
    assert!(page.text_box().is_none() && page.confirm.text.is_empty());
    let asked: Vec<String> = page.close_lines().into_iter().map(|(line, _)| line).collect();
    assert_eq!(asked[0], "This OTW has drive D: open. It is on the disk you are about to erase.");
    assert!(asked[2].starts_with("If you go on, OTW closes drive D: now. It disappears from the file manager and from every program"));
    assert!(asked[4].starts_with("A program that still has a file open on drive D: stops this, and then nothing is erased"));
    assert!(page.close_lines()[2].1, "what is lost is marked");
    assert_eq!(page.main_button(), ("Close and install", true));
    // A second Enter does not close a drive: the button is pressed for.
    assert_eq!(page.key(Key::Enter, Mods::default(), Some(&host)), Some(Outcome::Nothing));
    assert_eq!(page.step, Step::CloseDrives);
    assert!(kernel.started.borrow().is_empty());

    // Back (or Escape) forgets the plan.
    assert_eq!(page.key(Key::Escape, Mods::default(), Some(&host)), Some(Outcome::Redraw));
    assert_eq!((page.step.clone(), page.plan.is_none()), (Step::Choose, true));
    assert!(page.close_lines().is_empty());

    // Again, and through: the kernel is given the plan that names D:.
    press_main(&mut page, &host);
    type_in(&mut page, &host, "ERASE");
    press_main(&mut page, &host);
    assert_eq!(page.step, Step::CloseDrives);
    assert_eq!(press_main(&mut page, &host), Outcome::Redraw);
    assert_eq!(page.step, Step::Running);
    let started = kernel.started.borrow();
    assert_eq!((started.len(), started[0].disk, started[0].mode, started[0].closes.clone()), (1, 2, Mode::WholeDisk, b"D".to_vec()));
}

#[test]
fn a_program_with_a_file_open_on_the_drive_is_named_and_nothing_starts() {
    let (host, kernel) = host_with_drive_d();
    let why = "NOTEPAD.EXE has D:\\Notes\\todo.txt open, so drive D: cannot be closed. Nothing was written and the drive is still there: close the program, then install again.";
    *kernel.refuse_start.borrow_mut() = Some(why.into());
    let mut page = page(&host);
    choose(&mut page, &host, 2, Mode::WholeDisk);
    press_main(&mut page, &host);
    type_in(&mut page, &host, "ERASE");
    press_main(&mut page, &host);
    press_main(&mut page, &host);
    assert_eq!(page.step, Step::Failed(why.into()));
    assert!(kernel.started.borrow().is_empty());
    // Back: the disks again, the drive still listed.
    press_main(&mut page, &host);
    assert_eq!(page.step, Step::Choose);
    assert!(page.disk_lines(2).1.ends_with("open here as drive D:"));
}

#[test]
fn free_space_beside_a_drive_of_this_otw_and_a_disk_without_one_ask_nothing_more() {
    let (host, kernel) = host_with_drive_d();
    let mut page = page(&host);
    choose(&mut page, &host, 2, Mode::FreeSpace);
    press_main(&mut page, &host);
    assert!(page.summary_lines().iter().all(|(line, lost)| !lost && !line.contains("closed first")));
    press_main(&mut page, &host);
    assert_eq!(page.step, Step::Running);
    assert!(kernel.started.borrow()[0].closes.is_empty());
}

#[test]
fn the_install_is_offered_only_from_a_usb_disk_with_a_disk_to_take_it() {
    let needs = Needs { esp_bytes: 40 << 20, drive_c_bytes: 600 << 20 };
    let offered = |disks: Vec<Disk>| install_page::worth_offering(&Survey { disks, needs });
    assert!(offered(computer()));
    // Started from an internal disk.
    let mut installed = computer();
    installed[0].removable = false;
    assert!(!offered(installed));
    // Only the stick, or the stick and another USB disk.
    assert!(!offered(computer()[..1].to_vec()));
    let mut sticks = computer()[..2].to_vec();
    sticks[1].removable = true;
    assert!(!offered(sticks));
    // An internal disk that cannot take it: too small.
    let mut small = computer()[..2].to_vec();
    small[1].sectors = GIB;
    assert!(!offered(small));
}

#[test]
fn settings_has_the_page_and_the_desktop_offers_it_once() {
    let mut f = fixture("install-otw");
    assert!(f.shell.settings_sections().contains(&settings::Section::Install));
    // No kernel under it here: the page says so.
    f.shell.open_settings(settings::Section::Install);
    assert_eq!(f.shell.install_page().unwrap().step, Step::Unavailable(NOT_HERE.into()));
    assert_eq!(f.shell.install_page().unwrap().rect, f.shell.settings().unwrap().content_rect());
    let _ = paint_top(&f.shell);
    f.shell.poll_prompts();
    assert_eq!(f.shell.notices().count(), 0, "nothing is offered without a kernel");
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.settings().is_none());

    // With one (a stick and two internal disks): offered once.
    let mut f = fixture("install-otw-offer");
    let (host, kernel) = host();
    f.shell.set_install_host(Box::new(host));
    f.shell.poll_prompts();
    // In the list (and on a card, unless it is a quiet hour).
    let titles: Vec<String> = f.shell.notices().list.iter().map(|n| n.title.clone()).collect();
    assert_eq!(titles, ["Install OTW on this computer?"]);
    assert_eq!(f.shell.notices().list[0].action, notice::Action::Settings(settings::Section::Install));
    f.shell.poll_prompts();
    assert_eq!(f.shell.notices().count(), 1);
    // Not again for a shell started later on the same drive C:.
    let mut later = Shell::new(Some(Volume::Host(f.root.join("C"))), Vec::new());
    later.set_screen(1024, 700);
    later.set_install_host(Box::new(FakeHost(kernel.clone())));
    assert!(!later.offer_install());
    later.poll_prompts();
    assert!(later.notices().banners.is_empty());

    // The page through the window: choose, Next, Install, Restart.
    f.shell.open_settings(settings::Section::Install);
    assert_eq!(f.shell.install_page().unwrap().step, Step::Choose);
    let next = center(f.shell.install_page().unwrap().main_rect());
    click(&mut f.shell, next);
    assert_eq!(f.shell.install_page().unwrap().step, Step::Summary);
    let _ = paint_top(&f.shell);
    // Another section and back: the summary is still there.
    f.shell.open_settings(settings::Section::About);
    f.shell.open_settings(settings::Section::Install);
    assert_eq!(f.shell.install_page().unwrap().step, Step::Summary);
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.install_page().unwrap().step, Step::Running);
    assert_eq!(kernel.started.borrow().len(), 1);
    *kernel.status.borrow_mut() = Some(Status::Done { files: 9, bytes: 1 << 30, disk: "Spare SSD 64GB".into(), mode: Mode::WholeDisk, start_first: true, asked_here: true });
    f.shell.poll_prompts();
    assert_eq!(f.shell.install_page().unwrap().step, Step::Done);
    let _ = paint_top(&f.shell);
    assert!(!f.shell.restart);
    let restart = center(f.shell.install_page().unwrap().main_rect());
    click(&mut f.shell, restart);
    assert!(f.shell.restart);
}
