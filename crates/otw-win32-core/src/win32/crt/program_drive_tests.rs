//! Which host folder the runner shows as the drive of a program it starts (#2205).

use super::*;
use ::std::path::{Path, PathBuf};

/// #2205: Audacity 4's 7z has `bin\Audacity4.exe` with `bin\qt.conf`
/// saying `Prefix = ..` and its QML modules in `qml\` beside `bin`. The
/// drive shows the folder above `bin`, so `D:\bin\..\qml` is there as on
/// Windows; with `bin` as the drive's root QML found no QtQuick.Window
/// and the program never left its splash screen.
#[test]
fn a_program_in_a_bin_folder_sees_the_folder_above_it() {
    assert_eq!(program_drive_folder(Path::new("/runs/aud/bin")), PathBuf::from("/runs/aud"));
    // (Windows' names: any case.)
    assert_eq!(program_drive_folder(Path::new("/runs/gimp/BIN")), PathBuf::from("/runs/gimp"));
    assert_eq!(program_drive_folder(Path::new("/runs/x/Bin")), PathBuf::from("/runs/x"));
}

/// Any other folder is the drive's root itself, as before: an installer
/// in a download folder starts as `D:\setup.exe`.
#[test]
fn a_program_in_another_folder_has_its_own_folder_as_the_drive() {
    assert_eq!(program_drive_folder(Path::new("/runs/installers")), PathBuf::from("/runs/installers"));
    assert_eq!(program_drive_folder(Path::new("/runs/bin2")), PathBuf::from("/runs/bin2"));
    assert_eq!(program_drive_folder(Path::new("/runs/binaries")), PathBuf::from("/runs/binaries"));
    assert_eq!(program_drive_folder(Path::new("/runs/bin/tools")), PathBuf::from("/runs/bin/tools"));
}

/// A `bin` right under the disk's root keeps itself: the whole host disk
/// is never shown.
#[test]
fn a_bin_folder_at_the_disks_root_is_not_widened_to_the_disk() {
    assert_eq!(program_drive_folder(Path::new("/bin")), PathBuf::from("/bin"));
}
