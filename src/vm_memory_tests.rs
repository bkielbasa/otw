//! What a running program keeps of the files it was loaded from (#2208).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use std::sync::Arc;

/// A running program has its image in its own memory: the file's bytes and
/// the image laid out for it are let go once it is loaded, and it runs.
#[test]
fn a_running_program_does_not_keep_its_file_or_its_laid_out_image() {
    let image = PeImage::parse(crate::win32::spawn::stub_program_for("ExitProcess", 2)).unwrap();
    let file = Arc::downgrade(&image.bytes);
    let shared = Rc::new(RefCell::new(SharedState::default()));
    let vm = Vm::with_modules_shared(vec![("stub.exe".to_owned(), image)], shared, "stub.exe".to_owned()).unwrap();
    assert!(file.upgrade().is_some(), "the loader reads the file");
    let mut process = vm.into_process().unwrap();
    assert!(file.upgrade().is_none(), "no copy of the file is left once the process has its own");
    let result = loop {
        if let Some(result) = process.resume().unwrap() {
            break result;
        }
    };
    assert_eq!(result.api_calls, 1, "it runs to its ExitProcess");
}
