//! A program run with no shell (`otw-vm --run`) has the installed fonts
//! (#2475): everyone's and its user's, read from the registry and the
//! fonts folders before it starts.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::testing::pe;
use crate::win32::fonts::{
    self,
    installed::{self, testing, Scope, User},
};

#[test]
fn a_program_run_without_a_shell_has_the_installed_fonts() {
    let _drive = crate::win32::crt::TestDir::drive("vm-fonts");
    let vm = Vm::new(PeImage::parse(pe(true, false, &[("KERNEL32.dll", &["Sleep"])], &[])).unwrap()).unwrap();
    assert!(!vm.load_installed_fonts(), "none installed");
    let local = crate::win32::env::get(vm.api_context(), "LOCALAPPDATA").expect("the program's user has one");
    let user = User { hkcu: "HKEY_CURRENT_USER".into(), local };
    let font = |family: &str| testing::font(family, "Regular", false, &[]);
    installed::install("mine.ttf", &font("Probe Mine"), Scope::User, &user, false).unwrap();
    installed::install("ours.ttf", &font("Probe Ours"), Scope::Machine, &user, false).unwrap();
    // Another run.
    fonts::forget_changes();
    let has = |family: &str| fonts::db().family_index(family).is_some();
    assert!(!has("Probe Mine") && !has("Probe Ours"));
    assert!(vm.load_installed_fonts());
    assert!(has("Probe Mine") && has("Probe Ours"));
}
