//! Why an update of the kernel did not finish, kept on the boot partition
//! (`EFI\OTW\FAILED.TXT`, #2189) for the desktop to show: a kernel on trial
//! that could not make itself the installed version, and the installed
//! kernel's boot path that could not try, read, check or start a staged
//! one. The log says it too, but on a machine started from a USB stick
//! nobody reads the log.
//!
//! One record, the last failure: the version, the step that failed, the
//! file system's (or the firmware's) error and, when known, the bytes free.
//! It is written where the failure is (a kernel on trial: [`super::boot::install_or_record`];
//! the installed kernel: once its disks are up), and stays until an
//! update installs (`install` and `finish` remove it) or the next start on
//! trial (which tries again) removes it. A boot partition that cannot be
//! written keeps no record: the kernel then keeps it in memory
//! ([`remember`]) for its own desktop.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::boot::{Files, BOOT_FILE};

/// The record.
pub const FILE: &str = "EFI/OTW/FAILED.TXT";

/// What was being done when the update failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    // A kernel on trial installing itself.
    /// `STAGED.TXT` read (none: nothing staged, or another version).
    Marker,
    /// `STAGED.EFI` read.
    Staged,
    /// The staged kernel checked against its marker (size and SHA-256).
    Check,
    /// The installed kernel kept as `PREVIOUS.EFI` (and its symbols).
    Previous,
    /// The staged kernel made `BOOTX64.EFI`.
    Install,
    /// `BOOTX64.EFI` read back and checked.
    ReadBack,
    /// The symbol file made `KERNEL.SYM`.
    Symbols,
    /// The update noted for the desktop (`NOTICE.TXT`).
    Confirm,
    /// The staging's files removed.
    CleanUp,
    /// The boot partition found at all (no record then: memory only).
    Esp,
    // The installed kernel's boot path, before it starts a staged kernel
    // (the firmware's file access).
    /// The boot partition opened through the firmware.
    BootFiles,
    /// `STAGED.TXT` read through the firmware.
    BootMarker,
    /// The attempt counted in `TRIAL.TXT`.
    Trial,
    /// `STAGED.EFI` read through the firmware.
    Load,
    /// The staged kernel checked before it is started.
    Checksum,
    /// The staged kernel started (UEFI LoadImage and StartImage).
    Start,
}

const STEPS: [(Step, &str); 16] = [
    (Step::Marker, "marker"),
    (Step::Staged, "staged"),
    (Step::Check, "check"),
    (Step::Previous, "previous"),
    (Step::Install, "install"),
    (Step::ReadBack, "readback"),
    (Step::Symbols, "symbols"),
    (Step::Confirm, "confirm"),
    (Step::CleanUp, "cleanup"),
    (Step::Esp, "esp"),
    (Step::BootFiles, "bootfiles"),
    (Step::BootMarker, "bootmarker"),
    (Step::Trial, "trial"),
    (Step::Load, "load"),
    (Step::Checksum, "checksum"),
    (Step::Start, "start"),
];

/// A path on the boot partition as people see it: `EFI\OTW\STAGED.EFI`.
fn shown(path: &str) -> String {
    path.replace('/', "\\")
}

impl Step {
    /// Its name in the record.
    pub fn key(self) -> &'static str {
        STEPS.iter().find(|(s, _)| *s == self).map_or("", |(_, k)| k)
    }

    /// Whether it is a step of a kernel on trial installing itself (not of
    /// the installed kernel's boot path).
    pub fn on_trial(self) -> bool {
        !matches!(self, Self::BootFiles | Self::BootMarker | Self::Trial | Self::Load | Self::Checksum | Self::Start)
    }

    pub fn from_key(key: &str) -> Option<Self> {
        STEPS.iter().find(|(_, k)| *k == key).map(|(s, _)| *s)
    }

    /// What was being done, in words: "making the new kernel
    /// EFI\BOOT\BOOTX64.EFI".
    pub fn words(self) -> String {
        match self {
            Self::Marker => String::from("reading the update's marker EFI\\OTW\\STAGED.TXT"),
            Self::Staged => String::from("reading the staged kernel EFI\\OTW\\STAGED.EFI"),
            Self::Check => String::from("checking the staged kernel against EFI\\OTW\\STAGED.TXT"),
            Self::Previous => String::from("keeping the kernel installed before as EFI\\OTW\\PREVIOUS.EFI"),
            Self::Install => format!("making the new kernel {}", shown(BOOT_FILE)),
            Self::ReadBack => format!("reading the new {} back", shown(BOOT_FILE)),
            Self::Symbols => String::from("installing its symbol file EFI\\OTW\\KERNEL.SYM"),
            Self::Confirm => String::from("noting the update in EFI\\OTW\\NOTICE.TXT"),
            Self::CleanUp => String::from("removing the update's files from EFI\\OTW"),
            Self::Esp => String::from("finding the boot partition"),
            Self::BootFiles => String::from("opening the boot partition through the firmware at the start"),
            Self::BootMarker => String::from("reading EFI\\OTW\\STAGED.TXT through the firmware at the start"),
            Self::Trial => String::from("counting the attempt in EFI\\OTW\\TRIAL.TXT at the start"),
            Self::Load => String::from("reading the staged kernel through the firmware at the start"),
            Self::Checksum => String::from("checking the staged kernel before starting it"),
            Self::Start => String::from("starting the staged kernel (UEFI LoadImage and StartImage)"),
        }
    }
}

/// The record: why the update to `version` did not finish.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failed {
    pub version: String,
    pub step: Step,
    /// The error as the file system or the firmware gave it (one line).
    pub error: String,
    /// The bytes free on the boot partition then, when known.
    pub free: Option<u64>,
}

/// The longest error kept (the record is read whole by the desktop).
const LONGEST_ERROR: usize = 300;

impl Failed {
    pub fn new(version: &str, step: Step, error: &str, free: Option<u64>) -> Self {
        let mut error: String = error.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        if error.len() > LONGEST_ERROR {
            let mut end = LONGEST_ERROR;
            while !error.is_char_boundary(end) {
                end -= 1;
            }
            error.truncate(end);
        }
        Self { version: version.into(), step, error: error.trim().into(), free }
    }

    /// The file's text (the error last: it may hold `=`).
    pub fn text(&self) -> String {
        let mut text = format!("version={}\nstep={}\n", self.version, self.step.key());
        if let Some(free) = self.free {
            text.push_str(&format!("free={free}\n"));
        }
        text.push_str(&format!("error={}\n", self.error));
        text
    }

    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let text = core::str::from_utf8(bytes).ok()?;
        let field = |key: &str| text.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix('=').map(str::trim));
        let version = field("version")?;
        if !super::version::safe_version(version) {
            return None;
        }
        let step = Step::from_key(field("step")?)?;
        let free = field("free").and_then(|n| n.parse().ok());
        Some(Self::new(version, step, field("error").unwrap_or(""), free))
    }

    /// Why, in words for the Updates page and its toast: "making the new
    /// kernel EFI\BOOT\BOOTX64.EFI failed: the boot partition is
    /// read-only".
    pub fn reason(&self) -> String {
        format!("{} failed: {}", self.step.words(), plain(&self.error, self.free))
    }
}

/// Megabytes, for people: "17.4 MB".
fn megabytes(bytes: u64) -> String {
    let tenths = (bytes + 50_000) / 100_000;
    format!("{}.{} MB", tenths / 10, tenths % 10)
}

/// A file system's error in words: OTW's FAT32 driver says `<path>:
/// Full`, `<path>: ReadOnly`, `<path>: Io("...")`; anything else is
/// already words (the update's own, or the firmware's).
pub fn plain(error: &str, free: Option<u64>) -> String {
    if error.ends_with(": Full") || error == "Full" {
        return match free {
            Some(free) => format!("the boot partition is full ({} free)", megabytes(free)),
            None => String::from("the boot partition is full"),
        };
    }
    if error.ends_with(": ReadOnly") || error == "ReadOnly" {
        return String::from("the boot partition is read-only (OTW cannot write to it)");
    }
    if let Some(at) = error.find(": Io(") {
        let inner = error[at + 5..].trim_end_matches(')').trim_matches('"');
        return format!("the disk reported an error writing {} ({inner})", shown(&error[..at]));
    }
    if error.is_empty() {
        return String::from("no reason was given");
    }
    error.into()
}

/// What the installed kernel's boot path saw go wrong with a staged
/// kernel, before ExitBootServices (no heap there: a code, kept until the
/// disks are up and the record can be written).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum BootPath {
    Nothing = 0,
    /// The firmware gave no file access to the kernel's own partition.
    NoFiles = 1,
    /// `STAGED.TXT` could not be read.
    MarkerUnread = 2,
    /// `STAGED.TXT` was read, but is not a marker (in its first 256 bytes).
    MarkerNotUnderstood = 3,
    /// `TRIAL.TXT` could not be written (the attempt comes first: no try).
    TrialNotWritten = 4,
    /// `STAGED.EFI` could not be read.
    StagedUnread = 5,
    /// `STAGED.EFI` is not the kernel the marker names (detail: its size).
    Checksum = 6,
    /// LoadImage or StartImage failed (detail: the UEFI status).
    Start = 7,
}

impl BootPath {
    pub fn from_code(code: u8) -> Self {
        [Self::NoFiles, Self::MarkerUnread, Self::MarkerNotUnderstood, Self::TrialNotWritten, Self::StagedUnread, Self::Checksum, Self::Start]
            .into_iter()
            .find(|b| *b as u8 == code)
            .unwrap_or(Self::Nothing)
    }

    /// The record for the staged kernel of `version` (whose marker says it
    /// is `expected` bytes); `detail` as [`BootPath`]'s variants say.
    pub fn failed(self, version: &str, detail: u64, expected: u64) -> Option<Failed> {
        let (step, error) = match self {
            Self::Nothing => return None,
            Self::NoFiles => (Step::BootFiles, String::from("the firmware gives this kernel no file access to the partition it was started from")),
            Self::MarkerUnread => (Step::BootMarker, String::from("the firmware could not read the file")),
            Self::MarkerNotUnderstood => (Step::BootMarker, String::from("the file was read, but its first 256 bytes are not a marker this kernel understands")),
            Self::TrialNotWritten => (Step::Trial, String::from("the firmware did not write the file, so the staged kernel was not tried")),
            Self::StagedUnread => (Step::Load, String::from("the firmware could not read EFI\\OTW\\STAGED.EFI (missing, empty, over 64 MB, or no memory for it)")),
            Self::Checksum => (Step::Checksum, super::boot::checksum_mismatch(detail, expected)),
            Self::Start => (Step::Start, format!("the firmware answered {}", uefi_status(detail))),
        };
        Some(Failed::new(version, step, &error, None))
    }
}

/// A UEFI status (an error: the top bit set) by its name in the UEFI
/// specification, with what it means for a kernel started.
pub fn uefi_status(status: u64) -> String {
    const ERROR: u64 = 1 << 63;
    let name = match status ^ ERROR {
        1 => "EFI_LOAD_ERROR (the image could not be loaded)",
        2 => "EFI_INVALID_PARAMETER",
        3 => "EFI_UNSUPPORTED (not an image this firmware starts)",
        9 => "EFI_OUT_OF_RESOURCES (not enough memory)",
        10 => "EFI_VOLUME_CORRUPTED",
        14 => "EFI_NOT_FOUND",
        15 => "EFI_ACCESS_DENIED",
        26 => "EFI_SECURITY_VIOLATION (Secure Boot refused it)",
        _ => "",
    };
    if status & ERROR != 0 && !name.is_empty() {
        format!("{name}, status {status:#x}")
    } else {
        format!("status {status:#x}")
    }
}

/// The record on `files`, if it is about `version`.
pub fn recorded(files: &dyn Files, version: &str) -> Option<Failed> {
    Failed::parse(&files.read(FILE)?).filter(|f| f.version == version)
}

/// Keep `failed` on `files`.
pub fn record(files: &dyn Files, failed: &Failed) -> Result<(), String> {
    files.make_dir(super::boot::DIR);
    files.write(FILE, failed.text().as_bytes())
}

/// Remove the record (an update installed, or a new trial).
pub fn clear(files: &dyn Files) -> Result<(), String> {
    files.remove(FILE)
}

/// This kernel's last failure, kept in memory as well: for a boot
/// partition that could not be written or was not found, its own desktop
/// still has the reason.
static REMEMBERED: std::sync::Mutex<Option<Failed>> = std::sync::Mutex::new(None);

pub fn remember(failed: &Failed) {
    *REMEMBERED.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(failed.clone());
}

/// What [`remember`] kept, if anything.
pub fn remembered() -> Option<Failed> {
    REMEMBERED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}

#[cfg(test)]
#[path = "failed_tests.rs"]
mod tests;
