//! Why an update did not finish, as it is recorded (#2189): each step of
//! a kernel on trial installing itself, each thing the installed kernel's
//! boot path can see go wrong, the words the desktop shows for them, and
//! when the record goes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::sync::Arc;

use super::*;
use crate::fat32::{Fat32FileSystem, MemoryVolume};
use crate::update::boot::tests::{kernel, symbols, Memory};
use crate::update::boot::{self, install_or_record, stage, stage_with_symbols, Files, Notice, BOOT_FILE, KERNEL_SYM, MARKER, NOTICE, PREVIOUS, STAGED, TRIAL};

const OLD: &[u8] = b"old kernel, version 0.5.0+dev.900.g0000000";
const NEW: &[u8] = b"new kernel, version 0.5.0+dev.915.g1228ef80";
const OLD_VERSION: &str = "0.5.0+dev.900.g0000000";
const NEW_VERSION: &str = "0.5.0+dev.915.g1228ef80";

fn staged_esp() -> Memory {
    let files = Memory::with(&[(BOOT_FILE, OLD)]);
    stage(&files, NEW, NEW_VERSION).unwrap();
    files
}

/// `inner`, with one operation on one path failing with `error` (a read
/// of it giving other bytes).
struct Failing<'a> {
    inner: &'a dyn Files,
    op: &'static str,
    path: &'static str,
    error: &'static str,
}

impl Failing<'_> {
    fn fails(&self, op: &str, path: &str) -> Result<(), String> {
        if self.op == op && self.path == path {
            return Err(format!("{path}: {}", self.error));
        }
        Ok(())
    }
}

impl Files for Failing<'_> {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        if self.fails("read", path).is_err() {
            return Some(b"damaged".to_vec());
        }
        self.inner.read(path)
    }
    fn write(&self, path: &str, data: &[u8]) -> Result<(), String> {
        self.fails("write", path)?;
        self.inner.write(path, data)
    }
    fn rename(&self, from: &str, to: &str) -> Result<(), String> {
        self.fails("rename", to)?;
        self.inner.rename(from, to)
    }
    fn remove(&self, path: &str) -> Result<(), String> {
        self.fails("remove", path)?;
        self.inner.remove(path)
    }
    fn link(&self, from: &str, to: &str) -> Result<(), String> {
        self.fails("link", to)?;
        self.inner.link(from, to)
    }
    fn make_dir(&self, path: &str) {
        self.inner.make_dir(path)
    }
    fn free_bytes(&self) -> Option<u64> {
        self.inner.free_bytes()
    }
    fn allocated(&self, len: u64) -> u64 {
        self.inner.allocated(len)
    }
    fn size(&self, path: &str) -> Option<u64> {
        self.inner.size(path)
    }
    fn same_data(&self, a: &str, b: &str) -> bool {
        self.inner.same_data(a, b)
    }
}

/// Install `NEW_VERSION` on `files` with `op` on `path` failing: the
/// record returned, which is the one kept on `files`.
fn failing(files: &Memory, op: &'static str, path: &'static str, error: &'static str) -> Failed {
    let record = install_or_record(&Failing { inner: files, op, path, error }, NEW_VERSION).unwrap_err();
    assert_eq!(recorded(files, NEW_VERSION).as_ref(), Some(&record), "kept on the boot partition");
    record
}

#[test]
fn a_record_round_trips_and_keeps_one_line() {
    for (step, _) in STEPS {
        assert_eq!(Step::from_key(step.key()), Some(step));
        let record = Failed::new(NEW_VERSION, step, "EFI/OTW/NOTICE.TXT: Full", Some(12_345));
        assert_eq!(Failed::parse(record.text().as_bytes()), Some(record));
    }
    let record = Failed::new(NEW_VERSION, Step::Install, "a=b\nsecond line", None);
    assert_eq!(record.error, "a=b second line");
    assert_eq!(record.text(), format!("version={NEW_VERSION}\nstep=install\nerror=a=b second line\n"));
    assert_eq!(Failed::parse(record.text().as_bytes()), Some(record));
    assert_eq!(Failed::new(NEW_VERSION, Step::Install, &"é".repeat(400), None).error.len(), 300);
    assert_eq!(Failed::parse(b"version=0.2.0\nstep=nonsense\nerror=x\n"), None);
    assert_eq!(Failed::parse(b"version=\nstep=install\n"), None);
    assert_eq!(Step::from_key("nonsense"), None);
}

#[test]
fn file_system_errors_are_said_in_words() {
    assert_eq!(plain("EFI/OTW/NOTICE.TXT: Full", Some(1_250_000)), "the boot partition is full (1.3 MB free)");
    assert_eq!(plain("EFI/OTW/NOTICE.TXT: Full", None), "the boot partition is full");
    assert_eq!(plain("EFI/BOOT/BOOTX64.EFI: ReadOnly", None), "the boot partition is read-only (OTW cannot write to it)");
    assert_eq!(plain("EFI/OTW/KERNEL.SYM: Io(\"timeout\")", None), "the disk reported an error writing EFI\\OTW\\KERNEL.SYM (timeout)");
    assert_eq!(plain("nothing is staged", None), "nothing is staged");
    assert_eq!(plain("", None), "no reason was given");
}

#[test]
fn nothing_staged_or_another_version_is_the_marker_step() {
    let record = install_or_record(&Memory::with(&[(BOOT_FILE, OLD)]), NEW_VERSION).unwrap_err();
    assert_eq!(record.reason(), "reading the update's marker EFI\\OTW\\STAGED.TXT failed: nothing is staged");
    let garbage = Memory::with(&[(BOOT_FILE, OLD), (MARKER, b"garbage")]);
    assert_eq!(install_or_record(&garbage, NEW_VERSION).unwrap_err().reason(), "reading the update's marker EFI\\OTW\\STAGED.TXT failed: it is not a marker OTW understands");
    let other = install_or_record(&staged_esp(), OLD_VERSION).unwrap_err();
    assert_eq!((other.step, other.error.as_str()), (Step::Marker, "the staged kernel is 0.5.0+dev.915.g1228ef80, this is 0.5.0+dev.900.g0000000"));
}

#[test]
fn a_missing_or_damaged_staged_kernel_is_said() {
    let files = staged_esp();
    files.remove(STAGED).unwrap();
    assert_eq!(install_or_record(&files, NEW_VERSION).unwrap_err().reason(), "reading the staged kernel EFI\\OTW\\STAGED.EFI failed: the file is missing or cannot be read");
    let files = staged_esp();
    let mut damaged = NEW.to_vec();
    damaged[0] ^= 1;
    files.write(STAGED, &damaged).unwrap();
    assert_eq!(
        install_or_record(&files, NEW_VERSION).unwrap_err().reason(),
        "checking the staged kernel against EFI\\OTW\\STAGED.TXT failed: its SHA-256 is not the one in EFI\\OTW\\STAGED.TXT (it was changed or damaged on the boot partition)"
    );
    files.write(STAGED, b"short").unwrap();
    assert_eq!(install_or_record(&files, NEW_VERSION).unwrap_err().error, format!("it is 5 bytes, EFI\\OTW\\STAGED.TXT says {} (it was changed or damaged on the boot partition)", NEW.len()));
    assert_eq!(files.get(BOOT_FILE).unwrap(), OLD, "nothing installed");
    assert_eq!(recorded(&files, NEW_VERSION).unwrap().step, Step::Check);
}

#[test]
fn each_step_of_the_install_that_fails_is_recorded() {
    let previous = failing(&staged_esp(), "link", PREVIOUS, "cut");
    assert_eq!(previous.reason(), "keeping the kernel installed before as EFI\\OTW\\PREVIOUS.EFI failed: EFI/OTW/PREVIOUS.EFI: cut");
    let files = staged_esp();
    let install = failing(&files, "link", BOOT_FILE, "ReadOnly");
    assert_eq!(install.reason(), "making the new kernel EFI\\BOOT\\BOOTX64.EFI failed: the boot partition is read-only (OTW cannot write to it)");
    assert_eq!(files.get(BOOT_FILE).unwrap(), OLD, "the old kernel stays");
    let read_back = failing(&staged_esp(), "read", BOOT_FILE, "");
    assert_eq!(read_back.reason(), "reading the new EFI\\BOOT\\BOOTX64.EFI back failed: the new kernel did not read back as written");
    // The confirm marker, on a partition with no room left for it.
    let mut full = staged_esp();
    full.capacity = Some(full.used() + 1024);
    let confirm = failing(&full, "write", NOTICE, "Full");
    // The bytes free when it failed (the record then took a cluster).
    assert_eq!((confirm.step, confirm.free), (Step::Confirm, Some(1024)));
    assert_eq!(confirm.reason(), "noting the update in EFI\\OTW\\NOTICE.TXT failed: the boot partition is full (0.0 MB free)");
    let clean_up = failing(&staged_esp(), "remove", TRIAL, "Io(\"timeout\")");
    assert_eq!(clean_up.reason(), "removing the update's files from EFI\\OTW failed: the disk reported an error writing EFI\\OTW\\TRIAL.TXT (timeout)");
}

#[test]
fn a_symbol_file_that_cannot_be_installed_is_recorded() {
    let (old, new) = (kernel(1, b"old"), kernel(2, b"new"));
    let files = Memory::with(&[(BOOT_FILE, &old), (KERNEL_SYM, &symbols(1))]);
    assert!(stage_with_symbols(&files, &new, Some(&symbols(2)), NEW_VERSION).unwrap());
    let record = failing(&files, "link", KERNEL_SYM, "Io(\"timeout\")");
    assert_eq!(record.reason(), "installing its symbol file EFI\\OTW\\KERNEL.SYM failed: the disk reported an error writing EFI\\OTW\\KERNEL.SYM (timeout)");
}

#[test]
fn a_partition_that_takes_no_record_still_returns_the_reason() {
    // No room for the confirm marker, nor for the record: the kernel keeps
    // what is returned in memory.
    let mut full = staged_esp();
    full.capacity = Some(full.used());
    let record = install_or_record(&Failing { inner: &full, op: "write", path: NOTICE, error: "Full" }, NEW_VERSION).unwrap_err();
    assert_eq!(record.reason(), "noting the update in EFI\\OTW\\NOTICE.TXT failed: the boot partition is full (0.0 MB free)");
    assert_eq!(recorded(&full, NEW_VERSION), None);
    // A record that cannot be removed does not stop an install.
    let files = staged_esp();
    assert_eq!(install_or_record(&Failing { inner: &files, op: "remove", path: FILE, error: "ReadOnly" }, NEW_VERSION), Ok(()));
    assert_eq!(files.get(BOOT_FILE).unwrap(), NEW);
}

#[test]
fn a_later_install_or_finish_removes_the_record() {
    let files = staged_esp();
    failing(&files, "link", BOOT_FILE, "ReadOnly");
    install_or_record(&files, NEW_VERSION).unwrap();
    assert_eq!(recorded(&files, NEW_VERSION), None);
    assert_eq!(Notice::take(&files, NEW_VERSION), Some(Notice::Updated(NEW_VERSION.into())));
    // An install cut after BOOTX64.EFI was replaced, finished at the next
    // start.
    let files = staged_esp();
    record(&files, &Failed::new(NEW_VERSION, Step::Confirm, "EFI/OTW/NOTICE.TXT: Full", None)).unwrap();
    files.link(STAGED, BOOT_FILE).unwrap();
    boot::finish(&files, NEW_VERSION).unwrap();
    assert_eq!(recorded(&files, NEW_VERSION), None);
    // A record of another version is not this one's.
    record(&files, &Failed::new(OLD_VERSION, Step::Install, "x", None)).unwrap();
    assert_eq!(recorded(&files, NEW_VERSION), None);
    clear(&files).unwrap();
    assert!(!files.has(FILE));
}

/// A FAT32 boot partition with `NEW_VERSION` staged over `OLD`.
fn fat32_staged() -> Arc<MemoryVolume> {
    let volume = Arc::new(MemoryVolume::new(crate::fat32::format(2048, 1, "OTW")));
    let esp = Fat32FileSystem::from_volume(volume.clone()).unwrap();
    esp.create_dir("EFI").unwrap();
    esp.create_dir("EFI/BOOT").unwrap();
    esp.write_file(BOOT_FILE, OLD).unwrap();
    stage(&esp, NEW, NEW_VERSION).unwrap();
    volume
}

#[test]
fn on_a_read_only_fat32_partition_the_reason_is_returned_and_nothing_written() {
    let read_only = Fat32FileSystem::new(fat32_staged().image()).unwrap();
    let record = install_or_record(&read_only, NEW_VERSION).unwrap_err();
    assert_eq!(record.step, Step::Previous);
    assert!(record.reason().ends_with("failed: the boot partition is read-only (OTW cannot write to it)"), "{}", record.reason());
    assert_eq!(recorded(&read_only, NEW_VERSION), None);
    assert_eq!(read_only.read_file(BOOT_FILE).unwrap(), OLD);
}

#[test]
fn on_fat32_a_damaged_staged_kernel_is_recorded_and_read_back() {
    let esp = Fat32FileSystem::from_volume(fat32_staged()).unwrap();
    esp.write_file(STAGED, b"damaged").unwrap();
    let record = install_or_record(&esp, NEW_VERSION).unwrap_err();
    assert_eq!(record.step, Step::Check);
    assert!(record.free.is_some());
    assert_eq!(recorded(&esp, NEW_VERSION), Some(record));
    assert_eq!(esp.read_file(BOOT_FILE).unwrap(), OLD);
    // Then the update installs: the record goes.
    esp.write_file(STAGED, NEW).unwrap();
    install_or_record(&esp, NEW_VERSION).unwrap();
    assert_eq!(recorded(&esp, NEW_VERSION), None);
    assert_eq!(esp.read_file(BOOT_FILE).unwrap(), NEW);
}

#[test]
fn what_the_boot_path_saw_is_said_in_words() {
    let said = |seen: BootPath, detail: u64| seen.failed(NEW_VERSION, detail, 12).unwrap().reason();
    assert_eq!(BootPath::Nothing.failed(NEW_VERSION, 0, 12), None);
    assert_eq!(said(BootPath::NoFiles, 0), "opening the boot partition through the firmware at the start failed: the firmware gives this kernel no file access to the partition it was started from");
    assert_eq!(said(BootPath::MarkerUnread, 0), "reading EFI\\OTW\\STAGED.TXT through the firmware at the start failed: the firmware could not read the file");
    assert_eq!(said(BootPath::MarkerNotUnderstood, 0), "reading EFI\\OTW\\STAGED.TXT through the firmware at the start failed: the file was read, but its first 256 bytes are not a marker this kernel understands");
    assert_eq!(said(BootPath::TrialNotWritten, 0), "counting the attempt in EFI\\OTW\\TRIAL.TXT at the start failed: the firmware did not write the file, so the staged kernel was not tried");
    assert_eq!(said(BootPath::StagedUnread, 0), "reading the staged kernel through the firmware at the start failed: the firmware could not read EFI\\OTW\\STAGED.EFI (missing, empty, over 64 MB, or no memory for it)");
    assert_eq!(said(BootPath::Checksum, 10), "checking the staged kernel before starting it failed: it is 10 bytes, EFI\\OTW\\STAGED.TXT says 12 (it was changed or damaged on the boot partition)");
    assert_eq!(
        said(BootPath::Start, (1 << 63) | 26),
        "starting the staged kernel (UEFI LoadImage and StartImage) failed: the firmware answered EFI_SECURITY_VIOLATION (Secure Boot refused it), status 0x800000000000001a"
    );
    assert_eq!(uefi_status((1 << 63) | 99), "status 0x8000000000000063");
    assert_eq!(uefi_status(5), "status 0x5");
    for seen in [BootPath::NoFiles, BootPath::MarkerUnread, BootPath::MarkerNotUnderstood, BootPath::TrialNotWritten, BootPath::StagedUnread, BootPath::Checksum, BootPath::Start] {
        assert_eq!(BootPath::from_code(seen as u8), seen);
        assert!(!seen.failed(NEW_VERSION, 0, 0).unwrap().step.on_trial());
    }
    assert_eq!(BootPath::from_code(200), BootPath::Nothing);
    assert!(Step::Install.on_trial() && Step::Esp.on_trial());
}

#[test]
fn a_staged_kernel_not_tried_keeps_why_beside_its_notice() {
    // What `after_disks` does: refuse it, then record what the boot path saw.
    let files = staged_esp();
    let marker = boot::staged(&files).unwrap();
    assert_eq!(boot::refuse_untried(&files, OLD_VERSION), Ok(Some(NEW_VERSION.into())));
    record(&files, &BootPath::TrialNotWritten.failed(&marker.version, 0, marker.size).unwrap()).unwrap();
    assert_eq!(Notice::take(&files, OLD_VERSION), Some(Notice::NotTried(NEW_VERSION.into())));
    assert_eq!(recorded(&files, NEW_VERSION).unwrap().step, Step::Trial);
    // A rollback keeps it too (it removes the staging, not the record).
    let files = staged_esp();
    record(&files, &BootPath::Start.failed(NEW_VERSION, 1 << 63 | 1, 0).unwrap()).unwrap();
    boot::roll_back(&files, NEW_VERSION).unwrap();
    assert_eq!(recorded(&files, NEW_VERSION).unwrap().step, Step::Start);
}

#[test]
fn the_kernel_keeps_the_last_failure_in_memory() {
    let record = Failed::new(NEW_VERSION, Step::Esp, "the boot partition was not found", None);
    remember(&record);
    assert_eq!(remembered(), Some(record));
}
