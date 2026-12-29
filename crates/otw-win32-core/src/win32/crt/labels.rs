//! The volume labels programs set (SetVolumeLabel, #2694), for every
//! process of the session: what [`super::drive_file_system`], and so
//! GetVolumeInformation, answers from then on. The volume itself is not
//! written: the label it was made with is back at the next start.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

type Labels = Vec<(u8, String)>;

static SET: std::sync::Mutex<Labels> = std::sync::Mutex::new(Vec::new());

#[cfg(any(test, feature = "testing"))]
thread_local! {
    /// A unit test's own (this thread only).
    static TEST_SET: std::cell::RefCell<Labels> = const { std::cell::RefCell::new(Vec::new()) };
}

fn with<R>(f: impl FnOnce(&mut Labels) -> R) -> R {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_SET.with(|labels| f(&mut labels.borrow_mut()));
    }
    f(&mut SET.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

/// The volume of drive `letter` is called `label` from now on.
pub fn set_drive_label(letter: u8, label: String) {
    let letter = letter.to_ascii_uppercase();
    with(|labels| {
        labels.retain(|&(of, _)| of != letter);
        labels.push((letter, label));
    });
}

/// The label a program gave drive `letter`'s volume, if one did.
pub(super) fn label_set(letter: u8) -> Option<String> {
    with(|labels| labels.iter().find(|&&(of, _)| of == letter.to_ascii_uppercase()).map(|(_, label)| label.clone()))
}
