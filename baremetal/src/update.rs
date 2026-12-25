//! OTW's updates, the kernel's side (the logic is `otw_vm::update::boot`):
//!
//! - before ExitBootServices, with the firmware's file access and no heap
//!   ([`at_boot`]): a staged kernel is tried — the attempt counted first,
//!   then the staged file checked against its marker and started on trial
//!   (UEFI LoadImage/StartImage with the load options `OTW-TRIAL`); once
//!   the attempts are used up it is rolled back instead;
//! - once the disks are found, with OTW's own FAT32 on the ESP
//!   ([`after_disks`]): the rollback or the clean-up decided at boot;
//! - once the desktop is up ([`desktop_up`]): a kernel on trial installs
//!   itself (`EFI\BOOT\BOOTX64.EFI`, the old one kept as `PREVIOUS.EFI`)
//!   and the symbol file it came with (`KERNEL.SYM`, the old one kept as
//!   `PREVIOUS.SYM`);
//! - a kernel on trial that stops restarts the machine after a few seconds
//!   ([`on_trial`], used by `fatal`), so that the rollback needs nobody.

use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use otw_vm::update::boot::{self, Decision, MarkerRef};
use otw_vm::update::VERSION;

use crate::{log, uefi};

static ON_TRIAL: AtomicBool = AtomicBool::new(false);
static INSTALLED: AtomicBool = AtomicBool::new(false);
/// What is left for after the disks are found.
static AFTER: AtomicU8 = AtomicU8::new(NOTHING);
const NOTHING: u8 = 0;
const ROLL_BACK: u8 = 1;
const CLEAN_UP: u8 = 2;
/// The largest kernel started.
const LARGEST: usize = 64 << 20;

/// `OTW-TRIAL` in UTF-16 with its NUL, the load options of a kernel on
/// trial.
static TRIAL_OPTIONS: [u16; 10] = {
    let text = boot::TRIAL_OPTION.as_bytes();
    let mut units = [0u16; 10];
    let mut i = 0;
    while i < text.len() {
        units[i] = text[i] as u16;
        i += 1;
    }
    units
};

/// Whether this kernel runs on trial (another kernel started it to see
/// that it reaches its desktop).
pub fn on_trial() -> bool {
    ON_TRIAL.load(Ordering::SeqCst)
}

/// Before ExitBootServices: try a staged kernel, or note what is left to
/// do about one. Allocates nothing. Returns only to boot this kernel.
pub unsafe fn at_boot(image: uefi::Handle, system: *mut uefi::SystemTable) {
    if uefi::load_options_are(image, system, boot::TRIAL_OPTION) {
        ON_TRIAL.store(true, Ordering::SeqCst);
        log!("OTW kernel: {VERSION}, started on trial by the kernel installed");
        return;
    }
    let mut marker_text = [0u8; 256];
    let marker = uefi::read_boot_file(image, system, boot::MARKER_UEFI, &mut marker_text).and_then(|n| MarkerRef::parse(&marker_text[..n]));
    let mut trial_text = [0u8; 32];
    let attempts = uefi::read_boot_file(image, system, boot::TRIAL_UEFI, &mut trial_text).map(|n| boot::parse_attempts(&trial_text[..n])).unwrap_or(0);
    match (boot::decide(VERSION, false, marker.as_ref().map(|m| m.version), attempts), marker) {
        (Decision::Boot, _) => {}
        (Decision::CleanUp, _) => {
            log!("OTW kernel: {VERSION}: the update to it is finished");
            AFTER.store(CLEAN_UP, Ordering::SeqCst);
        }
        (Decision::RollBack, Some(marker)) => {
            log!("OTW kernel: the staged kernel {} did not reach its desktop in {attempts} starts: going back to {VERSION}", marker.version);
            AFTER.store(ROLL_BACK, Ordering::SeqCst);
        }
        (Decision::Try { attempts }, Some(marker)) => try_staged(image, system, &marker, attempts),
        _ => {}
    }
}

/// Count the attempt, check the staged kernel, start it. Back here only
/// when it could not be started: then it is rolled back.
unsafe fn try_staged(image: uefi::Handle, system: *mut uefi::SystemTable, marker: &MarkerRef<'_>, attempts: u32) {
    // Counted before anything else: a kernel that hangs or stops is
    // counted too.
    if !uefi::write_boot_file(image, system, boot::TRIAL_UEFI, &boot::attempts_text(attempts)) {
        log!("OTW kernel: the attempt cannot be counted on the boot partition: the staged kernel {} is not tried", marker.version);
        return;
    }
    let Some(file) = uefi::read_whole_boot_file(image, system, boot::STAGED_UEFI, LARGEST) else {
        log!("OTW kernel: the staged kernel {} cannot be read: going back", marker.version);
        AFTER.store(ROLL_BACK, Ordering::SeqCst);
        return;
    };
    if !marker.matches(core::slice::from_raw_parts(file.0, file.1)) {
        log!("OTW kernel: the staged kernel {} is not the one checked (its SHA-256 differs): going back", marker.version);
        uefi::free(system, file.0);
        AFTER.store(ROLL_BACK, Ordering::SeqCst);
        return;
    }
    log!("OTW kernel: starting the staged kernel {} on trial (attempt {attempts} of {})", marker.version, boot::MAX_ATTEMPTS);
    let status = uefi::start_kernel(image, system, file, boot::STAGED_UEFI, &TRIAL_OPTIONS);
    log!("OTW kernel: the staged kernel {} could not be started ({status:#x}): going back", marker.version);
    uefi::free(system, file.0);
    AFTER.store(ROLL_BACK, Ordering::SeqCst);
}

/// The disks are found (the ESP among them): do what the boot path left.
pub fn after_disks() {
    let what = AFTER.swap(NOTHING, Ordering::SeqCst);
    if what == NOTHING {
        // A kernel of another version staged, and the boot path did not
        // try it (it could not read the marker or count the attempt):
        // every start would boot this one and the desktop say "restart to
        // finish" for ever (#2178). Refused, and the desktop says why.
        if !on_trial() {
            match crate::vga::esp().map(|esp| boot::refuse_untried(&esp, VERSION)) {
                Some(Ok(Some(version))) => log!("OTW kernel: the staged kernel {version} was not tried at this start (the firmware did not read EFI\\OTW\\STAGED.TXT or could not count the attempt): refused"),
                Some(Err(why)) => log!("OTW kernel: the staged kernel was not tried, and could not be refused: {why}"),
                _ => {}
            }
        }
        // PREVIOUS.EFI left a second name of BOOTX64.EFI's clusters by a
        // cut and an older kernel's rollback (#1792); the clean-up and
        // the rollback below do this themselves.
        match crate::vga::esp().map(|esp| boot::untangle(&esp)) {
            Some(Ok(true)) => log!("OTW kernel: EFI\\OTW\\PREVIOUS.EFI was a second name of the installed kernel: removed"),
            Some(Err(why)) => log!("OTW kernel: the kernel files' names could not be tidied: {why}"),
            _ => {}
        }
        return;
    }
    let Some(esp) = crate::vga::esp() else {
        log!("OTW kernel: the boot partition was not found: the update's files stay");
        return;
    };
    let result = match what {
        ROLL_BACK => match boot::staged(&esp) {
            Some(marker) => boot::roll_back(&esp, &marker.version),
            None => boot::clean_up(&esp),
        },
        // An install cut short may have left the symbol file to put in place.
        _ => boot::finish(&esp, VERSION),
    };
    if let Err(why) = result {
        log!("OTW kernel: the update's files could not be tidied: {why}");
    }
}

/// The desktop is up: a kernel on trial has shown it works, and becomes
/// the one installed.
pub fn desktop_up() {
    if !on_trial() || INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    let Some(esp) = crate::vga::esp() else {
        log!("OTW kernel: the boot partition was not found: {VERSION} stays on trial");
        return;
    };
    match boot::install(&esp, VERSION) {
        Ok(()) => log!("OTW kernel: {VERSION} reached its desktop: installed (the kernel before is EFI\\OTW\\PREVIOUS.EFI)"),
        Err(why) => log!("OTW kernel: {VERSION} could not be installed: {why}"),
    }
}
